//! Format-agnostic load / clean / save, matching `clean_one_image`.

use crate::grid::{Image, Mask};
use crate::model::Model;
use crate::dark::{self, MasterDark};
use crate::destripe::destripe;
use crate::pipeline::{MaskResult, Settings, build_trail_mask, predict_probability_map};
use crate::{fits, xisf};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub enum ProvValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

/// Ordered (keyword, value, comment) provenance records.
pub type Provenance = Vec<(String, ProvValue, String)>;

pub enum Source {
    Fits(fits::FitsSource),
    Xisf(xisf::XisfSource),
}

pub const IMAGE_EXTENSIONS: &[&str] = &["fits", "fit", "fts", "xisf"];

pub fn is_xisf(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("xisf"))
}

/// Load a FITS or XISF frame as a mono float image.
pub fn load(path: &Path) -> Result<(Image, Source)> {
    if is_xisf(path) {
        let (img, src) = xisf::read(path)?;
        Ok((img, Source::Xisf(src)))
    } else {
        // Unknown extensions are tried as FITS, like the Python app.
        let (img, src) = fits::read(path)?;
        Ok((img, Source::Fits(src)))
    }
}

pub struct CleanStats {
    pub zeroed: usize,
    pub pixels: usize,
    pub n_lines: usize,
    pub n_dropped: usize,
    pub n_spikes: usize,
    pub n_curved: usize,
    /// Seconds spent in each step.
    pub timing: StepTimes,
}

/// Seconds per step of `clean_one_image`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StepTimes {
    /// Reading and decoding the input file.
    pub read: f64,
    /// Master dark and banding removal (detection copy).
    pub prepare: f64,
    /// Running the network over all tiles and scales.
    pub model: f64,
    /// Building the mask (threshold, closing, Hough, filters, extension).
    pub mask: f64,
    /// Writing the cleaned file.
    pub write: f64,
}

/// A frame read and prepared for detection (stage 1 of 4).
pub struct Prepared {
    /// What detection looks at: minus the master dark, without row / column
    /// banding (or the frame itself when neither applies).
    detect: Image,
    /// The untouched frame as stored, for writing the output.
    src: Source,
    timing: StepTimes,
}

/// A prepared frame plus its trail probability map (stage 2 of 4).
pub struct Detected {
    prepared: Prepared,
    prob: Image,
}

/// Stage 1: read `input` and build the detection copy. CPU and disk only.
pub fn prepare_frame(input: &Path, s: &Settings, master_dark: Option<&MasterDark>) -> Result<Prepared> {
    let t = Instant::now();
    let mut timing = StepTimes::default();
    let (raw, src) = load(input)?;
    timing.read = t.elapsed().as_secs_f64();
    let t = Instant::now();
    // The output is later written from the untouched frame in `src`.
    let mut detect = raw;
    if let Some(d) = master_dark {
        detect = d.subtract_from(&detect, dark::exposure(&src))?;
    }
    if s.destripe {
        detect = destripe(&detect, s.destripe_block);
    }
    timing.prepare = t.elapsed().as_secs_f64();
    Ok(Prepared { detect, src, timing })
}

/// Stage 2: run the network (the GPU part). Optionally saves the raw
/// probability map to `save_prob` (debugging).
pub fn detect_frame(model: &mut Model, mut p: Prepared, s: &Settings, save_prob: Option<&Path>) -> Result<Detected> {
    let t = Instant::now();
    let prob = predict_probability_map(model, &p.detect, s)?;
    p.timing.model = t.elapsed().as_secs_f64();
    if let Some(path) = save_prob {
        let bytes: Vec<u8> = prob.data.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, bytes)?;
    }
    Ok(Detected { prepared: p, prob })
}

/// A frame with its trail mask, ready to write (stage 3 of 4). Holds only
/// what writing needs, so queued frames stay small.
pub struct Masked {
    src: Source,
    mask: Mask,
    prov: Provenance,
    stats: CleanStats,
}

/// Stage 3: build the mask. CPU only.
pub fn mask_frame(d: Detected, s: &Settings, master_dark: Option<&MasterDark>) -> Masked {
    let Detected { prepared: Prepared { detect, src, mut timing }, prob } = d;
    let t = Instant::now();
    let r = build_trail_mask(&prob, Some(&detect), s);
    let zeroed = r.mask.count();
    timing.mask = t.elapsed().as_secs_f64();
    let mut prov = provenance(s, &r, zeroed);
    if let Some(d) = master_dark {
        let desc: String = d.description.chars().take(60).collect();
        prov.push(("TRAILDRK".into(), ProvValue::Str(desc), "Master dark used for detection".into()));
    }
    let stats = CleanStats {
        zeroed,
        pixels: detect.data.len(),
        n_lines: r.n_lines,
        n_dropped: r.n_dropped,
        n_spikes: r.n_spikes,
        n_curved: r.n_curved,
        timing,
    };
    Masked { src, mask: r.mask, prov, stats }
}

/// Stage 4: write the cleaned frame to `output`. Disk only.
pub fn write_frame(m: Masked, output: &Path) -> Result<CleanStats> {
    let Masked { src, mask, prov, mut stats } = m;
    let t = Instant::now();
    match &src {
        Source::Fits(f) => fits::write(output, &mask, f, &prov)?,
        Source::Xisf(x) => xisf::write(output, &mask, x, &prov)?,
    }
    stats.timing.write = t.elapsed().as_secs_f64();
    Ok(stats)
}

/// Detect trails in `input`, write the cleaned frame (same format) to
/// `output`, and return what was done. With a master dark, detection runs
/// on the dark-subtracted frame; the output is still the untouched frame
/// with only the trail pixels set to 0. One frame, no overlap: see
/// `clean_batch` for many.
pub fn clean_one_image(
    input: &Path,
    output: &Path,
    model: &mut Model,
    s: &Settings,
    master_dark: Option<&MasterDark>,
    save_prob: Option<&Path>,
) -> Result<CleanStats> {
    let p = prepare_frame(input, s, master_dark)?;
    let d = detect_frame(model, p, s, save_prob)?;
    write_frame(mask_frame(d, s, master_dark), output)
}

/// One frame for `clean_batch`.
pub struct FrameJob {
    pub input: PathBuf,
    pub output: PathBuf,
    /// Save the raw probability map here (debugging).
    pub save_prob: Option<PathBuf>,
}

/// Progress from `clean_batch`. `Done` events come in job order.
pub enum BatchEvent {
    /// Frame `index` goes to the network now.
    Started(usize),
    /// Frame `index` is done (written, or failed). `secs` is the time since
    /// the previous frame finished (or since the batch started): with the
    /// stages overlapping, that is what each frame really adds to the run.
    Done { index: usize, result: Result<CleanStats>, secs: f32 },
}

/// Frames that may wait to be written. A drive that stalls for a few
/// seconds now and then (common on a nearly full SSD or a network folder)
/// then doesn't hold up the GPU. Each waiting frame takes about the size of
/// its file plus one byte per pixel.
pub const WRITE_QUEUE: usize = 3;

/// Clean many frames with the stages overlapping: while the GPU runs frame
/// N, frame N+1 is read and prepared, frame N-1 is masked, and earlier
/// frames are written (up to `WRITE_QUEUE` may wait for the disk). Every
/// frame is computed exactly as by `clean_one_image`, so the results are
/// the same; only the timing changes. `on_event` is called on the calling
/// thread as soon as something happens. `stop` is checked before each
/// frame is read and again before it goes to the network; frames already
/// past the network are still written, so no file is left half done. CPU
/// work is split over two pools of `pool`'s size in total: one for the
/// network stage (tile preparation and merging) and one for reading and
/// masking, so a long mask step never waits behind the network's tile
/// work. Call this from outside `pool.install`.
pub fn clean_batch(
    jobs: &[FrameJob],
    model: &mut Model,
    s: &Settings,
    master_dark: Option<&MasterDark>,
    pool: &rayon::ThreadPool,
    stop: &(dyn Fn() -> bool + Sync),
    mut on_event: impl FnMut(BatchEvent),
) {
    use std::sync::mpsc::{channel, sync_channel};
    enum Ev {
        Started(usize),
        Done(usize, Result<CleanStats>),
    }
    // Capacity 0 between the large stages: each hand-over waits for the next
    // stage, so memory stays bounded. Only the small write queue buffers.
    let (prep_tx, prep_rx) = sync_channel::<(usize, Result<Prepared>)>(0);
    let (det_tx, det_rx) = sync_channel::<(usize, Result<Detected>)>(0);
    let (mask_tx, mask_rx) = sync_channel::<(usize, Result<Masked>)>(WRITE_QUEUE);
    let (ev_tx, ev_rx) = channel::<Ev>();
    let threads = pool.current_num_threads().max(2);
    let net_threads = (threads * 2).div_ceil(3).min(threads - 1);
    let net_pool = crate::parallel::pool(net_threads);
    let cpu_pool = crate::parallel::pool(threads - net_threads);
    let (net_pool, cpu_pool) = (&net_pool, &cpu_pool);
    std::thread::scope(|scope| {
        // Stage 1: read + prepare, one frame ahead of the network.
        scope.spawn(move || {
            crate::parallel::lower_current_thread_priority();
            for (i, job) in jobs.iter().enumerate() {
                if stop() {
                    break;
                }
                let p = cpu_pool.install(|| prepare_frame(&job.input, s, master_dark));
                if prep_tx.send((i, p)).is_err() {
                    break;
                }
            }
        });
        // Stage 2: the network. Ending this loop (Stop) drops prep_rx, which
        // stops the reader, and det_tx, which lets the later stages finish
        // what they already have.
        let started = ev_tx.clone();
        scope.spawn(move || {
            crate::parallel::lower_current_thread_priority();
            for (i, p) in prep_rx {
                if stop() {
                    break;
                }
                let _ = started.send(Ev::Started(i));
                let d = p.and_then(|p| net_pool.install(|| detect_frame(model, p, s, jobs[i].save_prob.as_deref())));
                if det_tx.send((i, d)).is_err() {
                    break;
                }
            }
        });
        // Stage 3: mask.
        scope.spawn(move || {
            crate::parallel::lower_current_thread_priority();
            for (i, d) in det_rx {
                let m = d.map(|d| cpu_pool.install(|| mask_frame(d, s, master_dark)));
                if mask_tx.send((i, m)).is_err() {
                    break;
                }
            }
        });
        // Stage 4: write, in order.
        let done = ev_tx;
        scope.spawn(move || {
            crate::parallel::lower_current_thread_priority();
            for (i, m) in mask_rx {
                let r = m.and_then(|m| write_frame(m, &jobs[i].output));
                if done.send(Ev::Done(i, r)).is_err() {
                    break;
                }
            }
        });
        // This thread: report as things happen. Ends when every stage is done.
        let mut last = Instant::now();
        for ev in ev_rx {
            match ev {
                Ev::Started(i) => on_event(BatchEvent::Started(i)),
                Ev::Done(index, result) => {
                    let now = Instant::now();
                    let secs = (now - last).as_secs_f32();
                    last = now;
                    on_event(BatchEvent::Done { index, result, secs });
                }
            }
        }
    });
}

fn provenance(s: &Settings, r: &MaskResult, zeroed: usize) -> Provenance {
    let scales = s.inference_scales.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
    let rec = |k: &str, v: ProvValue, c: &str| (k.to_string(), v, c.to_string());
    // Shortest decimal form of an f32 setting (0.05, not 0.0500000007...).
    let f = |v: f32| ProvValue::Float(format!("{v:?}").parse().unwrap_or(v as f64));
    vec![
        rec("TRAILCLN", ProvValue::Bool(true), "Satellite trail pixels zeroed by U-Net"),
        rec("TRAILTHR", f(s.threshold), "Probability threshold used"),
        rec("TRAILASH", f(s.asinh_softening), "asinh input softening (0 = off)"),
        rec("TRAILSCL", ProvValue::Str(scales), "Binning factors the model was run at"),
        rec("TRAILCLO", ProvValue::Int(s.closing_radius as i64), "Binary closing disk radius"),
        rec("TRAILHGH", ProvValue::Bool(s.use_hough_bridging), "Hough line bridging applied"),
        rec("TRAILNLN", ProvValue::Int(r.n_lines as i64), "Hough line segments rasterized"),
        rec("TRAILMNL", ProvValue::Int(s.min_trail_length as i64), "Min component length kept (px)"),
        rec("TRAILDRP", ProvValue::Int(r.n_dropped as i64), "Short/round components dropped"),
        rec("TRAILSPK", ProvValue::Int(r.n_spikes as i64), "Diffraction-spike pairs removed"),
        rec("TRAILLIN", ProvValue::Bool(s.use_line_filter), "Straight-line filter applied"),
        rec("TRAILCRV", ProvValue::Int(r.n_curved as i64), "Curved/short detections dropped"),
        rec("TRAILDST", ProvValue::Bool(s.destripe), "Row/column banding removed for detection"),
        rec("TRAILEXT", ProvValue::Str(s.extend_mode.as_str().into()), "Trail extension (off/edge/verified)"),
        rec("TRAILXPX", ProvValue::Int(r.n_extended as i64), "Pixels added by trail extension"),
        rec("TRAILDIL", ProvValue::Int(s.dilation_iterations as i64), "Binary dilation iterations"),
        rec("TRAILPX", ProvValue::Int(zeroed as i64), "Number of pixels zeroed"),
    ]
}
