//! SatMasker command-line interface.
//!
//!     satmasker -o cleaned/ frames/          # every FITS/XISF in frames/
//!     satmasker -o cleaned/ a.xisf b.fits    # specific files
//!
//! Output files keep the input format and are named sat_<input name>.

use anyhow::{Context, Result, bail};
use clap::Parser;
use satmasker::io::{BatchEvent, FrameJob, clean_batch, clean_one_image};
use satmasker::support::{default_model, scan_input_dir};
use satmasker::model::Model;
use satmasker::pipeline::{ExtendMode, Settings};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(name = "satmasker", version, about = "Mask satellite trails in FITS / XISF frames")]
struct Args {
    /// Input frames: FITS / XISF files, or folders (all FITS / XISF inside, not recursive)
    #[arg(required = true)]
    inputs: Vec<PathBuf>,

    /// Folder for the cleaned files (created if missing)
    #[arg(short, long)]
    output: PathBuf,

    /// ONNX model (default: the bundled model)
    #[arg(short, long)]
    model: Option<PathBuf>,

    /// Probability cutoff for "is trail"; lower catches fainter trails and more false positives
    #[arg(short, long, default_value_t = 0.5)]
    threshold: f32,

    /// Binning factors to run the model at, e.g. 1,2,4 or 1
    #[arg(long, value_delimiter = ',', default_values_t = vec![1usize, 2, 4])]
    scales: Vec<usize>,

    /// Mask dilation iterations (expands the mask over the trail's halo)
    #[arg(long, default_value_t = 2)]
    dilation: usize,

    /// Let the binned passes detect on their own (no native-scale seed needed)
    #[arg(long)]
    no_gate: bool,

    /// Disable the diffraction-spike filter
    #[arg(long)]
    no_spike_filter: bool,

    /// Disable the straight-line filter (keeps curved detections such as nebula filaments)
    #[arg(long)]
    no_line_filter: bool,

    /// Don't remove row / column banding before detection
    #[arg(long)]
    no_destripe: bool,

    /// Master dark for detection only (removes amp glow, hot pixels): a
    /// FITS / XISF master, or a folder of dark frames to combine
    #[arg(long)]
    dark: Option<PathBuf>,

    /// Extend trails toward the frame edges: off, edge (always to the edges)
    /// or verified (as far as the image still shows the trail)
    #[arg(long, default_value = "off", value_parser = parse_extend)]
    extend: ExtendMode,

    /// Disable Hough line bridging
    #[arg(long)]
    no_hough: bool,

    /// Also write each probability map as raw little-endian float32 (<output>.prob.f32)
    #[arg(long, hide = true)]
    save_prob: bool,

    /// One frame at a time, without overlapping reading / detection /
    /// writing (for timing comparisons)
    #[arg(long, hide = true)]
    sequential: bool,

    /// CPU threads to use (default: half the logical cores, at most 6); they run at
    /// below-normal priority
    #[arg(long)]
    threads: Option<usize>,
}

fn parse_extend(s: &str) -> Result<ExtendMode, String> {
    ExtendMode::parse(s).ok_or_else(|| format!("'{s}' is not off, edge or verified"))
}

fn collect_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for p in inputs {
        if p.is_dir() {
            files.extend(scan_input_dir(p, false));
        } else if p.is_file() {
            files.push(p.clone());
        } else {
            bail!("input not found: {}", p.display());
        }
    }
    Ok(files)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let settings = Settings {
        threshold: args.threshold,
        inference_scales: args.scales.clone(),
        dilation_iterations: args.dilation,
        coarse_needs_native_seed: !args.no_gate,
        use_spike_filter: !args.no_spike_filter,
        use_line_filter: !args.no_line_filter,
        destripe: !args.no_destripe,
        extend_mode: args.extend,
        use_hough_bridging: !args.no_hough,
        ..Settings::default()
    };
    if !(0.0..=1.0).contains(&settings.threshold) {
        bail!("threshold must be in [0, 1]");
    }
    let files = collect_inputs(&args.inputs)?;
    if files.is_empty() {
        println!("No FITS/XISF files found.");
        return Ok(());
    }
    let model_path = match &args.model {
        Some(m) => m.clone(),
        None => default_model().context("bundled model not found; pass --model")?,
    };
    let master_dark = match &args.dark {
        Some(p) => {
            println!("\nLoading master dark: {}", p.display());
            let d = satmasker::dark::MasterDark::load(p)?;
            println!(
                "Master dark: {}, {}x{}{}",
                d.description,
                d.image.w,
                d.image.h,
                d.exposure.map(|e| format!(", {e} s")).unwrap_or_default()
            );
            Some(d)
        }
        None => None,
    };
    println!("\nLoading model: {}", model_path.display());
    let mut model = Model::load(&model_path)?;
    println!("Inference backend: {}", model.backend);
    for note in &model.notes {
        println!("{note}");
    }
    std::fs::create_dir_all(&args.output)
        .with_context(|| format!("creating {}", args.output.display()))?;
    let n_xisf = files.iter().filter(|f| satmasker::io::is_xisf(f)).count();
    println!(
        "Processing {} image(s) ({} FITS, {} XISF) with threshold={}",
        files.len(),
        files.len() - n_xisf,
        n_xisf,
        settings.threshold
    );
    println!("Writing -> {}/\n", args.output.display());

    let threads = args.threads.unwrap_or_else(|| satmasker::parallel::default_threads(false)).max(1);
    println!("CPU threads: {threads} (below-normal priority)\n");
    satmasker::parallel::lower_current_thread_priority();
    let pool = satmasker::parallel::pool(threads);
    let mut failed = 0;
    let mut total = satmasker::io::StepTimes::default();
    let mut done = 0usize;
    let jobs: Vec<FrameJob> = files
        .iter()
        .map(|f| {
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let output = args.output.join(format!("sat_{name}"));
            let save_prob = args.save_prob.then(|| PathBuf::from(format!("{}.prob.f32", output.display())));
            FrameJob { input: f.clone(), output, save_prob }
        })
        .collect();
    let run_start = Instant::now();
    let mut handle = |index: usize, result: Result<satmasker::io::CleanStats>, secs: f32| {
        let job = &jobs[index];
        let name = job.input.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let out_name = job.output.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match result {
            Ok(st) => {
                let pct = 100.0 * st.zeroed as f64 / st.pixels as f64;
                println!("  {name:40} -> {out_name}   ({:>7} px zeroed, ~{pct:.2}%)  [{secs:.1}s]", st.zeroed);
                let tm = st.timing;
                println!(
                    "  {:40}    read {:.2}s  prepare {:.2}s  model {:.2}s  mask {:.2}s  write {:.2}s",
                    "", tm.read, tm.prepare, tm.model, tm.mask, tm.write
                );
                total.read += tm.read;
                total.prepare += tm.prepare;
                total.model += tm.model;
                total.mask += tm.mask;
                total.write += tm.write;
                done += 1;
            }
            Err(e) => {
                failed += 1;
                println!("  {name:40} FAILED: {e:#}");
            }
        }
    };
    if args.sequential {
        pool.install(|| {
            for (i, job) in jobs.iter().enumerate() {
                let t = Instant::now();
                let r = clean_one_image(&job.input, &job.output, &mut model, &settings, master_dark.as_ref(), job.save_prob.as_deref());
                handle(i, r, t.elapsed().as_secs_f32());
            }
        });
    } else {
        clean_batch(&jobs, &mut model, &settings, master_dark.as_ref(), &pool, &|| false, |ev| {
            if let BatchEvent::Done { index, result, secs } = ev {
                handle(index, result, secs);
            }
        });
    }
    let wall = run_start.elapsed().as_secs_f64();
    if done > 0 {
        println!(
            "\nWall time: {wall:.1}s for {done} frames = {:.2}s per frame ({})",
            wall / done as f64,
            if args.sequential { "sequential" } else { "stages overlapped" }
        );
    }
    if done > 0 {
        let all = total.read + total.prepare + total.model + total.mask + total.write;
        let pct = |v: f64| 100.0 * v / all.max(1e-9);
        let n = done as f64;
        println!(
            "\nAverage per frame ({done} frames, {:.2}s): read {:.2}s ({:.0}%)  prepare {:.2}s ({:.0}%)  \
             model {:.2}s ({:.0}%)  mask {:.2}s ({:.0}%)  write {:.2}s ({:.0}%)",
            all / n,
            total.read / n, pct(total.read),
            total.prepare / n, pct(total.prepare),
            total.model / n, pct(total.model),
            total.mask / n, pct(total.mask),
            total.write / n, pct(total.write),
        );
    }
    println!("\nDone. Cleaned files are in '{}/'.", display(&args.output));
    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn display(p: &Path) -> String {
    p.display().to_string()
}
