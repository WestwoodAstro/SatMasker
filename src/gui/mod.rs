//! Desktop GUI (eframe / egui).

mod app;
mod config;
mod session;
mod theme;
mod viewer;
mod worker;

use eframe::egui;

/// 256 px app icon, made from Sat_Icon.png (also the source of assets/Sat_Icon.ico).
const ICON_PNG: &[u8] = include_bytes!("../../assets/icon-256.png");

fn icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

pub fn run() -> eframe::Result {
    let icon = icon_rgba();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("SatMasker")
        .with_app_id("satmasker")
        .with_inner_size([1200.0, 820.0])
        .with_min_inner_size([980.0, 640.0]);
    if let Some((rgba, w, h)) = icon.clone() {
        viewport = viewport.with_icon(egui::IconData { rgba, width: w, height: h });
    }
    let options = eframe::NativeOptions { viewport, centered: true, ..Default::default() };
    eframe::run_native("SatMasker", options, Box::new(move |cc| Ok(Box::new(app::SatMaskerApp::new(cc, icon)))))
}
