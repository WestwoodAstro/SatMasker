//! SatMasker — satellite trail masking for FITS / XISF astrophotography frames.
//! Rust port of `infer_and_clean_interactive.py`.

pub mod dark;
pub mod destripe;
pub mod extend;
pub mod fits;
pub mod grid;
pub mod hough;
pub mod io;
pub mod lines;
pub mod model;
pub mod morph;
pub mod parallel;
pub mod pipeline;
pub mod spikes;
pub mod support;
pub mod xisf;
