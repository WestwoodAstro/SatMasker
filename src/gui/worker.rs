//! Background run: load the model, clean every frame in the input folder,
//! then (in watch mode) keep polling for new frames. Mirrors the Python
//! GUI's `_worker`, including its log lines and per-run log file.

use eframe::egui;
use satmasker::dark::MasterDark;
use satmasker::io::{BatchEvent, CleanStats, FrameJob, clean_batch};
use satmasker::model::Model;
use satmasker::pipeline::{ExtendMode, Settings};
use satmasker::support::{OUTPUT_PREFIX, scan_input_dir};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// Seconds between scans of the input folder in watch mode.
const WATCH_POLL_INTERVAL: Duration = Duration::from_secs(5);

pub struct Job {
    pub model_path: PathBuf,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    pub settings: Settings,
    pub watch: bool,
    /// Master dark file, or folder of darks, for detection.
    pub master_dark: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct FileResult {
    pub name: String,
    /// The original frame.
    pub input: PathBuf,
    /// The cleaned file, when it was written.
    pub output: Option<PathBuf>,
    /// The cleaned file was replaced by the original (Revert in the viewer).
    pub reverted: bool,
    pub zeroed: usize,
    pub pixels: usize,
    pub secs: f32,
    pub error: Option<String>,
}

pub enum Msg {
    Log(String),
    Engine(String),
    LogFile(PathBuf),
    /// A batch of `total` frames is about to be processed.
    Batch { total: usize },
    FileStart { name: String },
    FileDone(FileResult),
    Watching,
    Finished,
}

pub struct Running {
    pub rx: Receiver<Msg>,
    pub stop: Arc<AtomicBool>,
    pub handle: Option<JoinHandle<()>>,
}

impl Running {
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

struct Ctx {
    tx: Sender<Msg>,
    ui: egui::Context,
    log_file: Option<File>,
    stop: Arc<AtomicBool>,
    durations: Vec<f32>,
    detections: usize,
}

impl Ctx {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ui.request_repaint();
    }

    /// On screen without a timestamp, in the log file with one (like Python).
    fn log(&mut self, line: impl Into<String>) {
        let line = line.into();
        let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        for sub in line.split('\n') {
            if let Some(f) = self.log_file.as_mut() {
                if writeln!(f, "{stamp} - {sub}").is_err() {
                    self.log_file = None;
                }
            }
            self.send(Msg::Log(sub.to_string()));
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn summary(&mut self) {
        if !self.durations.is_empty() {
            let avg = self.durations.iter().sum::<f32>() / self.durations.len() as f32;
            self.log(format!("Average Time per Image: {avg:.1}s"));
            let total = self.durations.len();
            let pct = 100.0 * self.detections as f32 / total as f32;
            self.log(format!("Trails Detected: {} of {total} images ({pct:.1}%)", self.detections));
        }
    }

    /// Clean `paths` with reading, detection and writing overlapping (see
    /// `clean_batch`); results arrive in order. Returns false if Stop was
    /// pressed before every frame was done.
    fn process_batch(
        &mut self,
        paths: &[PathBuf],
        output_dir: &Path,
        model: &mut Model,
        s: &Settings,
        dark: Option<&MasterDark>,
        pool: &rayon::ThreadPool,
    ) -> bool {
        let jobs: Vec<FrameJob> = paths
            .iter()
            .map(|p| FrameJob { input: p.clone(), output: output_dir.join(format!("{OUTPUT_PREFIX}{}", file_name(p))), save_prob: None })
            .collect();
        let stop = self.stop.clone();
        let mut finished = 0;
        clean_batch(&jobs, model, s, dark, pool, &|| stop.load(Ordering::SeqCst), |ev| match ev {
            BatchEvent::Started(i) => {
                let name = file_name(&jobs[i].input);
                self.log(format!("STARTING: {name}"));
                self.send(Msg::FileStart { name });
            }
            BatchEvent::Done { index, result, secs } => {
                finished += 1;
                self.file_done(&jobs[index], result, secs);
            }
        });
        finished == jobs.len()
    }

    fn file_done(&mut self, job: &FrameJob, result: anyhow::Result<CleanStats>, secs: f32) {
        let name = file_name(&job.input);
        let out_name = file_name(&job.output);
        match result {
            Ok(st) => {
                self.durations.push(secs);
                if st.zeroed > 0 {
                    self.detections += 1;
                }
                // Pixels and Time let Open session rebuild the results table.
                self.log(format!("SUCCESS: {out_name} | Zeroed: {}px | Pixels: {} | Time: {secs:.1}s", st.zeroed, st.pixels));
                self.done(FileResult {
                    name,
                    input: job.input.clone(),
                    output: Some(job.output.clone()),
                    reverted: false,
                    zeroed: st.zeroed,
                    pixels: st.pixels,
                    secs,
                    error: None,
                });
            }
            Err(e) => {
                self.log(format!("FAILED: {name} | {e:#}"));
                self.done(FileResult {
                    name,
                    input: job.input.clone(),
                    output: None,
                    reverted: false,
                    zeroed: 0,
                    pixels: 0,
                    secs,
                    error: Some(format!("{e:#}")),
                });
            }
        }
    }

    fn done(&mut self, r: FileResult) {
        self.send(Msg::FileDone(r));
    }

    /// Sleep in short slices so Stop stays responsive.
    fn sleep(&self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end && !self.stopped() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn open_log_file(output_dir: &Path) -> (Option<File>, Option<PathBuf>) {
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = output_dir.join(format!("satmasker_{secs}.log"));
    match File::create(&path) {
        Ok(f) => (Some(f), Some(path)),
        Err(_) => (None, None),
    }
}

pub fn spawn(job: Job, ui: egui::Context) -> Running {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle = std::thread::spawn(move || {
        let (log_file, log_path) = open_log_file(&job.output_dir);
        let mut c = Ctx { tx, ui, log_file, stop: stop2, durations: Vec::new(), detections: 0 };
        if log_path.is_none() {
            c.log("NOTE: could not create log file; continuing without an on-disk log.");
        }
        // The log doubles as the session record (Open session): folders first.
        c.log(format!("SatMasker {}", env!("CARGO_PKG_VERSION")));
        c.log(format!("Input folder: {}", job.input_dir.display()));
        c.log(format!("Output folder: {}", job.output_dir.display()));
        c.log(format!(
            "Model: {} | Enhance faint trails: {} | Master dark: {}",
            job.model_path.file_name().unwrap_or_default().to_string_lossy(),
            if job.settings.extend_mode == ExtendMode::Off { "off" } else { "on" },
            job.master_dark.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "none".into())
        ));
        // CPU work runs on a low-priority pool: at most half the cores, and
        // only a few in watch mode (frames arrive minutes apart).
        satmasker::parallel::lower_current_thread_priority();
        let threads = satmasker::parallel::default_threads(job.watch);
        let pool = satmasker::parallel::pool(threads);
        c.log(format!("CPU threads: {threads} (below-normal priority)"));
        // Not inside pool.install: the run's stages hand work to the pool
        // themselves (see clean_batch).
        if let Err(e) = run(&mut c, &job, log_path, &pool) {
            c.log(format!("ERROR: {e:#}"));
        }
        // If the run fell back to the CPU, the process was lowered: undo it.
        satmasker::parallel::restore_process_priority();
        c.send(Msg::Finished);
    });
    Running { rx, stop, handle: Some(handle) }
}

fn run(c: &mut Ctx, job: &Job, log_path: Option<PathBuf>, pool: &rayon::ThreadPool) -> anyhow::Result<()> {
    // The master dark first: a bad one should stop the run before anything
    // is written.
    let dark = match &job.master_dark {
        Some(p) => {
            let d = pool.install(|| MasterDark::load(p)).map_err(|e| anyhow::anyhow!("Master dark: {e:#}"))?;
            Some(d)
        }
        None => None,
    };
    let mut model = pool.install(|| Model::load(&job.model_path))?;
    c.send(Msg::Engine(model.backend.clone()));
    c.log(format!("Inference Engine initialized: {}", model.backend));
    for note in &model.notes {
        c.log(note.clone());
    }
    if let Some(p) = &log_path {
        c.log(format!("Log file created: {}", p.file_name().unwrap_or_default().to_string_lossy()));
        c.send(Msg::LogFile(p.clone()));
    }
    if let Some(d) = &dark {
        let exp = d.exposure.map(|e| format!(", {e} s")).unwrap_or_default();
        c.log(format!("Master dark (detection only): {}, {}x{}{exp}", d.description, d.image.w, d.image.h));
    }
    if job.watch {
        c.log("Watch mode: ON");
    }
    // Don't re-clean our own outputs when cleaning a folder into itself.
    let same_dir = same_path(&job.input_dir, &job.output_dir);

    let paths = scan_input_dir(&job.input_dir, same_dir);
    if !paths.is_empty() {
        c.log(format!("Processing {} files...", paths.len()));
        c.send(Msg::Batch { total: paths.len() });
        if !c.process_batch(&paths, &job.output_dir, &mut model, &job.settings, dark.as_ref(), pool) || c.stopped() {
            c.log("Processing Stopped by User");
            c.summary();
            return Ok(());
        }
        if !job.watch {
            c.log("All Files Processed");
            c.summary();
        }
    } else {
        c.log(format!("No FITS/XISF files in '{}'.", job.input_dir.display()));
    }
    if !job.watch {
        return Ok(());
    }

    c.log(format!("Watching '{}' for new files. Click Stop to halt.", job.input_dir.display()));
    c.send(Msg::Watching);
    let mut seen: HashSet<PathBuf> = paths.into_iter().collect();
    let mut pending: HashMap<PathBuf, (u64, Option<SystemTime>)> = HashMap::new();
    while !c.stopped() {
        let current = scan_input_dir(&job.input_dir, same_dir);
        let fresh: Vec<PathBuf> = current.iter().filter(|p| !seen.contains(*p)).cloned().collect();
        for p in &fresh {
            if c.stopped() {
                break;
            }
            let Ok(meta) = std::fs::metadata(p) else { continue };
            let snap = (meta.len(), meta.modified().ok());
            // Process a file only once its size and time stamp have stayed
            // the same for a whole poll (it may still be being written).
            if pending.get(p) != Some(&snap) {
                pending.insert(p.clone(), snap);
                continue;
            }
            c.send(Msg::Batch { total: 1 });
            c.process_batch(std::slice::from_ref(p), &job.output_dir, &mut model, &job.settings, dark.as_ref(), pool);
            seen.insert(p.clone());
            pending.remove(p);
            c.send(Msg::Watching);
        }
        let current: HashSet<&PathBuf> = current.iter().collect();
        pending.retain(|k, _| current.contains(k));
        c.sleep(WATCH_POLL_INTERVAL);
    }
    c.log("Processing Stopped by User");
    c.summary();
    Ok(())
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
