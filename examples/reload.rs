//! Regression check: load the model twice in one process (as two GUI runs do)
//! and run inference with both.
use satmasker::model::{Model, TILE};
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).expect("model path");
    for run in 1..=2 {
        let mut m = Model::load(Path::new(&path))?;
        let out = m.predict(&vec![0f32; TILE * TILE], 1)?;
        println!("run {run}: {} ok, {} outputs", m.backend, out.len());
    }
    Ok(())
}
