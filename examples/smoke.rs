//! Inference smoke test: run a raw float32 NHWC batch written by Python and
//! write the model output back out for comparison.
//!     smoke <model.onnx> <input.f32> <n_tiles> <output.f32>
use satmasker::model::{Model, TILE};
use std::{fs, path::Path, time::Instant};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let mut model = Model::load(Path::new(&a[1]))?;
    println!("backend: {}", model.backend);
    let n: usize = a[3].parse()?;
    let bytes = fs::read(&a[2])?;
    let batch: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(batch.len(), n * TILE * TILE);
    let t = Instant::now();
    let out = model.predict(&batch, n)?;
    println!("inference {:.2}s", t.elapsed().as_secs_f32());
    fs::write(&a[4], out.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
    Ok(())
}
