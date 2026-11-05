//! ONNX model loading and batched inference (ONNX Runtime via the `ort` crate).
//!
//! ONNX Runtime is loaded at run time from `onnxruntime.dll` (Windows, the
//! DirectML build) or `libonnxruntime.dylib` (macOS) found next to the
//! executable, so the same binary runs on any GPU the runtime supports and
//! falls back to the CPU otherwise.

use anyhow::{Context, Result, anyhow};
use ort::{
    environment::Environment,
    ep,
    session::Session,
    value::TensorRef,
};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Side length of the square tiles the network takes.
pub const TILE: usize = 512;

pub struct Model {
    session: Session,
    input_name: String,
    /// Human-readable backend, e.g. "ONNX Runtime (DirectML)".
    pub backend: String,
    /// Lines for the log about how the backend was chosen (the macOS speed
    /// test), shown after the backend.
    pub notes: Vec<String>,
    _env: Environment,
}

fn runtime_library_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

/// Locate the ONNX Runtime library: $ORT_DYLIB_PATH, then next to the
/// executable, then `runtime/` or (inside a macOS .app) `../Frameworks/`.
pub fn find_onnxruntime() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = runtime_library_name();
    [dir.join(name), dir.join("runtime").join(name), dir.join("../Frameworks").join(name)]
        .into_iter()
        .find(|p| p.is_file())
}

/// ONNX Runtime allows only one environment per process, so it is created on
/// first use and shared by every model loaded afterward (each GUI run loads
/// the model again).
static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

fn environment() -> Result<Environment> {
    ENVIRONMENT
        .get_or_init(|| {
            let lib = find_onnxruntime()
                .ok_or_else(|| format!("{} not found next to the executable", runtime_library_name()))?;
            ort::init_from(&lib)
                .map_err(|e| format!("loading {}: {e}", lib.display()))?
                .with_name("SatMasker")
                .build()
                .map_err(|e| e.to_string())
        })
        .clone()
        .map_err(|e| anyhow!(e))
}

/// Tiles per network call, as in the pipeline (`Settings::inference_batch`);
/// the speed test times batches of this size.
const TEST_BATCH: usize = 16;

/// Session for a GPU / Neural Engine provider. ONNX Runtime's own CPU
/// threads have little to do there: keep them few and not spin-waiting, so
/// they don't take CPU time from other programs.
fn accelerated_session(env: &Environment, provider: ep::ExecutionProviderDispatch, path: &Path) -> Result<Session> {
    Session::builder(env)
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(2)
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_op_spinning(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_inter_op_spinning(false)
        .map_err(|e| anyhow!("{e}"))?
        .with_execution_providers([provider])
        .map_err(|e| anyhow!("{e}"))?
        .commit_from_file(path)
        .map_err(|e| anyhow!("{e}"))
}

fn coreml(units: ep::coreml::ComputeUnits, format: ep::coreml::ModelFormat) -> ep::ExecutionProviderDispatch {
    ep::CoreML::default()
        .with_compute_units(units)
        .with_model_format(format)
        .with_static_input_shapes(false)
        .build()
        .error_on_failure()
}

fn first_input(session: &Session) -> Result<String> {
    session.inputs().first().map(|i| i.name().to_string()).ok_or_else(|| anyhow!("model has no inputs"))
}

/// The FP16 copy of a model for CoreML: the model itself when its name ends
/// in `_fp16`, else `<name>_fp16.onnx` next to it (the Mac build makes one
/// for the bundled model with packaging/make_fp16.py).
fn fp16_variant(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_str()?;
    if stem.ends_with("_fp16") {
        return Some(path.to_path_buf());
    }
    Some(path.with_file_name(format!("{stem}_fp16.onnx"))).filter(|p| p.is_file())
}

/// Seconds per TEST_BATCH tiles: one warm-up call (CoreML finishes setting
/// up on the first one), then the best of three.
fn time_session(session: &mut Session) -> Result<f64> {
    let name = first_input(session)?;
    // Arbitrary values in the normalized input's range; the network's
    // speed doesn't depend on the content.
    let mut x: u32 = 12345;
    let batch: Vec<f32> = (0..TEST_BATCH * TILE * TILE)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        })
        .collect();
    let mut best = f64::INFINITY;
    for i in 0..4 {
        let input = TensorRef::from_array_view(([TEST_BATCH, TILE, TILE, 1], batch.as_slice()))?;
        let t0 = std::time::Instant::now();
        session.run(ort::inputs![name.as_str() => input])?;
        if i > 0 {
            best = best.min(t0.elapsed().as_secs_f64());
        }
    }
    Ok(best)
}

/// The speed test's remembered choice, in coreml_units.json next to the
/// GUI's config.json. One entry per model file; an entry only counts for the
/// same file (size and date), the same Mac (chip and macOS version) and the
/// same SatMasker version, so anything that could change the answer runs
/// the test again.
mod units_cache {
    use serde_json::{Map, Value, json};
    use std::path::{Path, PathBuf};

    fn file() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("SatMasker").join("coreml_units.json"))
    }

    fn key(model: &Path) -> String {
        std::fs::canonicalize(model).unwrap_or_else(|_| model.to_path_buf()).display().to_string()
    }

    /// Everything the entry must match besides the path.
    fn fingerprint(model: &Path) -> Value {
        let meta = std::fs::metadata(model).ok();
        let modified = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Chip name and macOS version, e.g. "Apple M1 Pro" and "15.6".
        let sysctl = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "machdep.cpu.brand_string", "kern.osproductversion"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().replace('\n', " / "))
            .unwrap_or_default();
        json!({
            "size": meta.map(|m| m.len()).unwrap_or(0),
            "modified": modified,
            "mac": sysctl,
            "app": env!("CARGO_PKG_VERSION"),
        })
    }

    fn read() -> Map<String, Value> {
        file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// The remembered winner ("gpu" or "ane") and when the test ran.
    pub fn get(model: &Path) -> Option<(String, String)> {
        let entries = read();
        let e = entries.get(&key(model))?;
        if e.get("fingerprint")? != &fingerprint(model) {
            return None;
        }
        Some((e.get("units")?.as_str()?.to_string(), e.get("tested")?.as_str().unwrap_or("").to_string()))
    }

    /// Best-effort: if it can't be saved, the test just runs again next time.
    pub fn put(model: &Path, units: &str, gpu_s: f64, ane_s: f64) {
        let Some(p) = file() else { return };
        let mut entries = read();
        entries.insert(
            key(model),
            json!({
                "units": units,
                "gpu_seconds_per_16_tiles": (gpu_s * 1000.0).round() / 1000.0,
                "ane_seconds_per_16_tiles": (ane_s * 1000.0).round() / 1000.0,
                "tested": chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                "fingerprint": fingerprint(model),
            }),
        );
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&Value::Object(entries)) {
            let _ = std::fs::write(p, text);
        }
    }
}

/// CoreML on macOS. With an FP16 model (see `fp16_variant`) the network runs
/// on the GPU or the Neural Engine, whichever a short speed test found
/// faster on this Mac: it differs by chip (M1 Pro: Neural Engine 3.3 s vs
/// GPU 6.0 s per 26 MP frame; M5 Max: GPU 1.2 s vs Neural Engine 1.8 s).
/// The test runs once per model and is remembered (units_cache). Without an
/// FP16 model it is the GPU with FP32 (the Neural Engine only computes in
/// FP16 and was 18x slower given an FP32 model).
///
/// MLProgram runs the network about 4x faster than the older NeuralNetwork
/// format (M5 Max, FP32: 1.7 s vs 6.8 s per frame; NeuralNetwork was no
/// faster than the CPU). It needs explicit `pads` on every Conv / MaxPool in
/// the .onnx (packaging/add_explicit_pads.py); a model without them falls
/// back to NeuralNetwork.
///
/// Test aid: SATMASKER_COREML_UNITS=gpu, ane (CPU + Neural Engine) or all
/// (CPU + GPU + Neural Engine) skips the speed test and uses those units.
///
/// Returns the session, its backend name and notes for the log; None if
/// CoreML can't run the model at all (the caller then uses the CPU).
fn load_coreml(env: &Environment, path: &Path) -> Option<(Session, String, Vec<String>)> {
    use ep::coreml::{ComputeUnits, ModelFormat};
    let mut notes = Vec::new();
    let fp16 = fp16_variant(path);
    let try_load = |units, format, model: &Path, name: &str| match accelerated_session(env, coreml(units, format), model) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("GPU ({name}) unavailable: {e}");
            None
        }
    };

    let forced = std::env::var("SATMASKER_COREML_UNITS").ok();
    if let Some(f) = forced.as_deref() {
        let (units, label) = match f {
            "ane" => (ComputeUnits::CPUAndNeuralEngine, "Neural Engine"),
            "all" => (ComputeUnits::All, "all units"),
            _ => (ComputeUnits::CPUAndGPU, "GPU"),
        };
        notes.push(format!("CoreML units set by SATMASKER_COREML_UNITS={f}: {label}"));
        if let Some(m) = &fp16 {
            let name = format!("CoreML, {label}, FP16");
            if let Some(s) = try_load(units, ModelFormat::MLProgram, m, &name) {
                return Some((s, name, notes));
            }
        }
        for (format, name) in [
            (ModelFormat::MLProgram, format!("CoreML, {label}")),
            (ModelFormat::NeuralNetwork, format!("CoreML, NeuralNetwork, {label}")),
        ] {
            if let Some(s) = try_load(units, format, path, &name) {
                return Some((s, name, notes));
            }
        }
        return None;
    }

    if let Some(m) = &fp16 {
        const GPU: &str = "CoreML, GPU, FP16";
        const ANE: &str = "CoreML, Neural Engine, FP16";
        let fp16_name = m.file_name().unwrap_or_default().to_string_lossy().to_string();
        if let Some((units, tested)) = units_cache::get(m) {
            let (u, name, label) = if units == "ane" {
                (ComputeUnits::CPUAndNeuralEngine, ANE, "Neural Engine")
            } else {
                (ComputeUnits::CPUAndGPU, GPU, "GPU")
            };
            if let Some(s) = try_load(u, ModelFormat::MLProgram, m, name) {
                notes.push(format!("Model on the {label} ({fp16_name}; chosen by the speed test of {tested})"));
                return Some((s, name.into(), notes));
            }
        }
        let gpu = try_load(ComputeUnits::CPUAndGPU, ModelFormat::MLProgram, m, GPU);
        let ane = try_load(ComputeUnits::CPUAndNeuralEngine, ModelFormat::MLProgram, m, ANE);
        match (gpu, ane) {
            (Some(mut g), Some(mut a)) => match (time_session(&mut g), time_session(&mut a)) {
                (Ok(tg), Ok(ta)) => {
                    let ane_wins = ta < tg;
                    units_cache::put(m, if ane_wins { "ane" } else { "gpu" }, tg, ta);
                    notes.push(format!(
                        "Speed test for {fp16_name}: GPU {tg:.2} s, Neural Engine {ta:.2} s per {TEST_BATCH} tiles; using the {} (remembered for later runs)",
                        if ane_wins { "Neural Engine" } else { "GPU" }
                    ));
                    return Some(if ane_wins { (a, ANE.into(), notes) } else { (g, GPU.into(), notes) });
                }
                (Ok(_), Err(e)) => {
                    eprintln!("Neural Engine failed the speed test: {e}");
                    return Some((g, GPU.into(), notes));
                }
                (Err(e), Ok(_)) => {
                    eprintln!("GPU failed the speed test: {e}");
                    return Some((a, ANE.into(), notes));
                }
                (Err(e), Err(_)) => eprintln!("CoreML failed the speed test: {e}"),
            },
            (Some(g), None) => return Some((g, GPU.into(), notes)),
            (None, Some(a)) => return Some((a, ANE.into(), notes)),
            (None, None) => {}
        }
    }

    for (format, name) in [(ModelFormat::MLProgram, "CoreML"), (ModelFormat::NeuralNetwork, "CoreML, NeuralNetwork")] {
        if let Some(s) = try_load(ComputeUnits::CPUAndGPU, format, path, name) {
            return Some((s, name.into(), notes));
        }
    }
    None
}

impl Model {
    /// Load an .onnx model, preferring the GPU (DirectML on Windows; CoreML
    /// on macOS, GPU or Neural Engine) and falling back to the CPU if no
    /// accelerated provider can start.
    pub fn load(path: &Path) -> Result<Model> {
        let env = environment()?;

        // SATMASKER_FORCE_CPU=1 skips the GPU (testing and support).
        let force_cpu = std::env::var_os("SATMASKER_FORCE_CPU").is_some();
        let mut notes = Vec::new();
        let accelerated: Option<(Session, String)> = if force_cpu {
            None
        } else if cfg!(windows) {
            // The high-performance GPU, not simply the first one Windows lists:
            // on laptops that is often the much slower integrated GPU. GPUs
            // only (never an NPU). FP32: an FP16 model ran slower here.
            let dml = ep::DirectML::default()
                .with_performance_preference(ep::directml::PerformancePreference::HighPerformance)
                .with_device_filter(ep::directml::DeviceFilter::Gpu)
                .build()
                .error_on_failure();
            match accelerated_session(&env, dml, path) {
                Ok(s) => Some((s, "DirectML".into())),
                Err(e) => {
                    eprintln!("GPU (DirectML) unavailable: {e}");
                    None
                }
            }
        } else if cfg!(target_os = "macos") {
            load_coreml(&env, path).map(|(s, name, n)| {
                notes = n;
                (s, name)
            })
        } else {
            None
        };

        let (session, backend) = match accelerated {
            Some(found) => found,
            // On the CPU the network needs the cores, but like the rest of
            // SatMasker it stays within the default thread allowance.
            None => (
                Session::builder(&env)
                    .map_err(|e| anyhow!("{e}"))?
                    .with_intra_threads(crate::parallel::default_threads(false))
                    .map_err(|e| anyhow!("{e}"))?
                    .with_intra_op_spinning(false)
                    .map_err(|e| anyhow!("{e}"))?
                    .commit_from_file(path)
                    .map_err(|e| anyhow!("{e}"))
                    .with_context(|| format!("loading model {}", path.display()))?,
                "CPU".to_string(),
            ),
        };
        // On the CPU the network is the heaviest work and ONNX Runtime's own
        // threads do it: lower the whole process so other programs come
        // first. The app restores the priority when the run ends.
        let lowered = backend == "CPU" && crate::parallel::lower_process_priority();
        let input_name = first_input(&session)?;
        let backend = if lowered {
            format!("ONNX Runtime ({backend}, below-normal priority)")
        } else {
            format!("ONNX Runtime ({backend})")
        };
        Ok(Model { session, input_name, backend, notes, _env: env })
    }

    /// Run `n` normalized TILE x TILE tiles (NHWC, packed in `batch`) and
    /// return `n` probability tiles in the same layout.
    pub fn predict(&mut self, batch: &[f32], n: usize) -> Result<Vec<f32>> {
        debug_assert_eq!(batch.len(), n * TILE * TILE);
        let input = TensorRef::from_array_view(([n, TILE, TILE, 1], batch))?;
        let outputs = self.session.run(ort::inputs![self.input_name.as_str() => input])?;
        let (_shape, data) = outputs[0].try_extract_tensor::<f32>()?;
        Ok(data.to_vec())
    }
}
