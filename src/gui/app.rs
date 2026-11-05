//! The SatMasker window.
//!
//! ┌ header: logo · title · status pill · theme · about ─────────────────┐
//! │ settings column  │ stat cards                                      │
//! │  model           │ progress                                        │
//! │  folders         │ results table                                   │
//! │  detection       │                                                 │
//! │  watch / Start   │                                                 │
//! └──────────────────┴─────────────────────────────────────────────────┘
//!
//! The per-run log is written to satmasker_<time>.log in the output folder
//! (as in the Python app); the window shows the same information as results.

use super::config::{Config, ThemeChoice};
use super::theme::{self, Palette, bold, tint};
use super::session;
use super::viewer::{self, Viewer};
use super::worker::{self, FileResult, Job, Msg, Running};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Id, Layout, Margin, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, ThemePreference, Ui, vec2,
};
use satmasker::model::find_onnxruntime;
use satmasker::pipeline::{ExtendMode, Settings};
use satmasker::support::{default_model, model_display_name};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(PartialEq)]
enum Phase {
    Idle,
    Loading,
    Processing,
    Watching,
    Stopping,
}

pub struct SatMaskerApp {
    cfg: Config,
    icon: Option<TextureHandle>,
    /// The icon's artwork without its white frame, for the header.
    logo: Option<TextureHandle>,
    engine: String,
    run: Option<Running>,
    phase: Phase,
    results: Vec<FileResult>,
    batch_total: usize,
    batch_done: usize,
    current: Option<(String, Instant)>,
    log_file: Option<PathBuf>,
    /// A previous session opened from its file: (file name, start time).
    /// Start is off while one is shown.
    loaded: Option<(String, String)>,
    error: Option<String>,
    /// Informational message for the progress card (e.g. "no files found").
    notice: Option<String>,
    /// Where the Input / Output folder rows were drawn (drop targets).
    input_rect: Option<egui::Rect>,
    output_rect: Option<egui::Rect>,
    show_about: bool,
    /// Pop-up showing one cleaned frame (double-click in the results).
    viewer: Option<Viewer>,
    /// Test aid: press Start automatically once (SATMASKER_AUTOSTART=1).
    autostart: bool,
    /// Test aid: open this session file at launch (SATMASKER_TEST_SESSION).
    test_session: Option<String>,
    /// Test aid: open the viewer automatically (SATMASKER_TEST_VIEW=1 or review:N).
    test_view: Option<String>,
}

fn engine_preview() -> String {
    match find_onnxruntime() {
        None => "ONNX Runtime not found".into(),
        Some(_) if cfg!(windows) => "ONNX Runtime (DirectML)".into(),
        Some(_) if cfg!(target_os = "macos") => "ONNX Runtime (CoreML)".into(),
        Some(_) => "ONNX Runtime (CPU)".into(),
    }
}

/// Short form of a backend string for the status pill: "DirectML", "CPU"...
fn engine_short(engine: &str) -> String {
    engine
        .split_once('(')
        .map(|(_, r)| r.trim_end_matches(')').split(',').next().unwrap_or("").trim().to_string())
        .unwrap_or_else(|| engine.to_string())
}

impl SatMaskerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, icon_rgba: Option<(Vec<u8>, u32, u32)>) -> Self {
        theme::install(&cc.egui_ctx);
        let mut cfg = Config::load();
        // Test aid only (see `autostart`): folders for an automated run.
        if std::env::var_os("SATMASKER_AUTOSTART").is_some() {
            cfg.input_dir = std::env::var("SATMASKER_TEST_INPUT").unwrap_or_default();
            cfg.output_dir = std::env::var("SATMASKER_TEST_OUTPUT").unwrap_or_default();
        }
        cc.egui_ctx.set_theme(match cfg.theme {
            ThemeChoice::System => ThemePreference::System,
            ThemeChoice::Dark => ThemePreference::Dark,
            ThemeChoice::Light => ThemePreference::Light,
        });
        let icon = icon_rgba.map(|(rgba, w, h)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            // Mipmaps keep the 256 px icon crisp when drawn at 30-48 px.
            let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
            cc.egui_ctx.load_texture("app-icon", img, opts)
        });
        let logo = image::load_from_memory_with_format(HEADER_LOGO_PNG, image::ImageFormat::Png).ok().map(|img| {
            let img = img.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
            cc.egui_ctx.load_texture("header-logo", egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), opts)
        });
        SatMaskerApp {
            cfg,
            icon,
            logo,
            engine: engine_preview(),
            run: None,
            phase: Phase::Idle,
            results: Vec::new(),
            viewer: None,
            batch_total: 0,
            batch_done: 0,
            current: None,
            log_file: None,
            loaded: None,
            error: None,
            notice: None,
            input_rect: None,
            output_rect: None,
            // Test aid: SATMASKER_TEST_ABOUT=1 opens the About window at launch.
            show_about: std::env::var_os("SATMASKER_TEST_ABOUT").is_some(),
            autostart: std::env::var_os("SATMASKER_AUTOSTART").is_some(),
            test_view: std::env::var("SATMASKER_TEST_VIEW").ok(),
            test_session: std::env::var("SATMASKER_TEST_SESSION").ok(),
        }
    }

    fn model_path(&self) -> Option<PathBuf> {
        self.cfg.model_path.clone().or_else(default_model)
    }

    fn running(&self) -> bool {
        self.run.is_some()
    }

    /// The frames of the last run that can be shown, in results order.
    fn viewable(&self) -> Vec<viewer::Frame> {
        self.results.iter().filter_map(view_frame).collect()
    }

    /// Mark results whose cleaned file was reverted, and note it in the log.
    fn note_reverted(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if let Some(r) = self.results.iter_mut().find(|r| r.output.as_ref() == Some(&path)) {
                r.reverted = true;
                if let Some(lf) = &self.log_file {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(lf) {
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
                        let _ = writeln!(f, "{stamp} - REVERTED: {name} replaced by the original (false detection)");
                    }
                }
            }
        }
    }

    fn pick_session(&mut self) {
        let mut d = rfd::FileDialog::new().add_filter("SatMasker run log", &["log", "txt"]);
        if let Some(dir) = Some(Path::new(self.cfg.output_dir.trim())).filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        if let Some(p) = d.pick_file() {
            self.open_session(&p);
        }
    }

    /// Show a previous run from its log: results, folders.
    fn open_session(&mut self, path: &Path) {
        if self.running() {
            return;
        }
        match session::load(path) {
            Ok(s) => {
                self.error = None;
                self.notice = None;
                self.viewer = None;
                self.cfg.input_dir = s.input.map(|i| i.display().to_string()).unwrap_or_default();
                self.cfg.output_dir = s.output.display().to_string();
                self.batch_total = s.results.len();
                self.batch_done = s.results.len();
                self.results = s.results;
                // Reverts made now are appended to this same log.
                self.log_file = Some(path.to_path_buf());
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                self.loaded = Some((name, s.started));
                self.phase = Phase::Idle;
            }
            Err(e) => self.fail(&format!("Can't open the session: {e}")),
        }
    }

    fn close_session(&mut self) {
        self.loaded = None;
        self.results.clear();
        self.log_file = None;
        self.viewer = None;
        self.batch_total = 0;
        self.batch_done = 0;
    }

    /// Review is offered once a run has finished and wrote something.
    fn can_review(&self) -> bool {
        !self.running() && self.phase == Phase::Idle && self.results.iter().any(|r| r.output.is_some())
    }

    // ----- worker messages ---------------------------------------------------

    fn pump(&mut self) {
        let mut finished = false;
        let msgs: Vec<Msg> = match &self.run {
            Some(r) => r.rx.try_iter().collect(),
            None => return,
        };
        for m in msgs {
            match m {
                Msg::Log(l) => {
                    if let Some(rest) = l.strip_prefix("ERROR: ") {
                        self.error = Some(rest.to_string());
                    } else if l.starts_with("No FITS/XISF files") {
                        self.notice = Some(l);
                    }
                }
                Msg::Engine(e) => {
                    self.engine = e;
                    if self.phase == Phase::Loading {
                        self.phase = Phase::Processing;
                    }
                }
                Msg::LogFile(p) => self.log_file = Some(p),
                Msg::Batch { total } => {
                    self.batch_total = total;
                    self.batch_done = 0;
                    if self.phase != Phase::Stopping {
                        self.phase = Phase::Processing;
                    }
                }
                Msg::FileStart { name } => self.current = Some((name, Instant::now())),
                Msg::FileDone(r) => {
                    self.batch_done += 1;
                    // With overlapping stages the next frame may already
                    // have started: only clear the frame that finished.
                    if self.current.as_ref().is_some_and(|(n, _)| *n == r.name) {
                        self.current = None;
                    }
                    self.results.push(r);
                }
                Msg::Watching => {
                    if self.phase != Phase::Stopping {
                        self.phase = Phase::Watching;
                    }
                }
                Msg::Finished => finished = true,
            }
        }
        if finished {
            if let Some(mut r) = self.run.take() {
                if let Some(h) = r.handle.take() {
                    let _ = h.join();
                }
            }
            self.phase = Phase::Idle;
            self.current = None;
        }
    }

    // ----- actions -----------------------------------------------------------

    fn start(&mut self, ctx: &egui::Context) {
        self.error = None;
        let Some(model) = self.model_path().filter(|p| p.is_file()) else {
            return self.fail("Model file not found. Pick one with Change.");
        };
        let input = PathBuf::from(self.cfg.input_dir.trim());
        if self.cfg.input_dir.trim().is_empty() || !input.is_dir() {
            return self.fail("Input folder not found. Choose the folder with your frames.");
        }
        if self.cfg.output_dir.trim().is_empty() {
            return self.fail("Choose an output folder for the cleaned frames.");
        }
        let output = PathBuf::from(self.cfg.output_dir.trim());
        let dark_text = self.cfg.master_dark.trim();
        let dark = (!dark_text.is_empty()).then(|| PathBuf::from(dark_text));
        if dark.as_ref().is_some_and(|d| !d.exists()) {
            return self.fail("Master dark not found. Choose a file or folder, or clear it.");
        }
        if let Err(e) = std::fs::create_dir_all(&output) {
            return self.fail(&format!("Can't create the output folder: {e}"));
        }
        self.cfg.save();
        let settings = Settings { extend_mode: self.cfg.extend, ..Settings::default() };
        self.loaded = None;
        self.results.clear();
        self.batch_total = 0;
        self.batch_done = 0;
        self.log_file = None;
        self.notice = None;
        self.run = Some(worker::spawn(
            Job {
                model_path: model,
                input_dir: input,
                output_dir: output,
                settings,
                watch: self.cfg.watch,
                master_dark: dark,
            },
            ctx.clone(),
        ));
        self.phase = Phase::Loading;
    }

    fn fail(&mut self, msg: &str) {
        self.error = Some(msg.to_string());
    }

    fn stop(&mut self) {
        if let Some(r) = &self.run {
            r.request_stop();
            self.phase = Phase::Stopping;
        }
    }

    fn pick_folder(current: &str) -> Option<String> {
        let mut d = rfd::FileDialog::new();
        if Path::new(current).is_dir() {
            d = d.set_directory(current);
        }
        d.pick_folder().map(|p| p.display().to_string())
    }

    fn pick_model(&mut self) {
        let mut d = rfd::FileDialog::new().add_filter("ONNX model", &["onnx"]);
        if let Some(dir) = self.model_path().and_then(|p| p.parent().map(Path::to_path_buf)) {
            d = d.set_directory(dir);
        }
        if let Some(p) = d.pick_file() {
            self.set_model(p);
        }
    }

    fn set_model(&mut self, p: PathBuf) {
        let bundled = default_model();
        let same = bundled.as_ref().and_then(|b| b.canonicalize().ok()) == p.canonicalize().ok();
        self.cfg.model_path = if same { None } else { Some(p.clone()) };
        self.cfg.save();
    }

    /// Which folder row a drop at `pos` lands on: Some(true) = Output,
    /// Some(false) = Input, None = neither.
    fn drop_target(&self, pos: Option<egui::Pos2>) -> Option<bool> {
        let pos = pos?;
        let hit = |r: Option<egui::Rect>| r.is_some_and(|r| r.expand(8.0).contains(pos));
        if hit(self.output_rect) {
            Some(true)
        } else if hit(self.input_rect) {
            Some(false)
        } else {
            None
        }
    }

    /// Set the input folder only; the output folder is always the user's choice.
    fn set_input(&mut self, p: &Path) {
        self.cfg.input_dir = p.display().to_string();
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if dropped.is_empty() || self.running() {
            return;
        }
        let target = self.drop_target(drop_position(ctx));
        for p in dropped {
            if p.is_dir() {
                match target {
                    Some(true) => self.cfg.output_dir = p.display().to_string(),
                    // On Input, or anywhere else in the window: input.
                    _ => self.set_input(&p),
                }
            } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("onnx")) {
                self.set_model(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt"))
            {
                self.open_session(&p);
            }
        }
    }

    fn cycle_theme(&mut self, ctx: &egui::Context) {
        self.cfg.theme = match self.cfg.theme {
            ThemeChoice::System => ThemeChoice::Dark,
            ThemeChoice::Dark => ThemeChoice::Light,
            ThemeChoice::Light => ThemeChoice::System,
        };
        ctx.set_theme(match self.cfg.theme {
            ThemeChoice::System => ThemePreference::System,
            ThemeChoice::Dark => ThemePreference::Dark,
            ThemeChoice::Light => ThemePreference::Light,
        });
        self.cfg.save();
    }

    // ----- drawing helpers ---------------------------------------------------

    fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
        egui::Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui)
            })
            .inner
    }

    fn section(ui: &mut Ui, p: &Palette, title: &str) {
        ui.label(RichText::new(title.to_uppercase()).font(bold(11.5)).color(p.muted).extra_letter_spacing(0.8));
        ui.add_space(2.0);
    }

    /// Rounded tinted label, e.g. "Trail" / "Clean" / "Failed".
    fn chip(ui: &mut Ui, text: &str, color: Color32) {
        theme::chip(ui, text, color);
    }

    fn dot(ui: &mut Ui, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color);
    }

    /// iOS-style switch.
    fn toggle(ui: &mut Ui, p: &Palette, on: &mut bool, enabled: bool) -> egui::Response {
        let size = vec2(42.0, 24.0);
        let (rect, mut resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        let t = ui.ctx().animate_bool(resp.id, *on);
        let off = p.border;
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
        let mut bg = Color32::from_rgb(mix(off.r(), p.accent.r()), mix(off.g(), p.accent.g()), mix(off.b(), p.accent.b()));
        if !enabled {
            bg = tint(bg, 120);
        }
        let r = rect.height() / 2.0;
        ui.painter().rect_filled(rect, CornerRadius::same(r as u8), bg);
        let x = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
        ui.painter().circle_filled(egui::pos2(x, rect.center().y), r - 3.0, Color32::WHITE);
        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp
    }

    /// Big full-width primary button.
    /// Master dark for detection: a file or a folder of darks, optional.
    fn master_dark_row(&mut self, ui: &mut Ui, p: &Palette, idle: bool) {
        ui.label(RichText::new("Master dark").color(p.text).strong());
        let full = self.cfg.master_dark.trim().to_string();
        let field = ui.add_enabled(
            idle,
            egui::TextEdit::singleline(&mut self.cfg.master_dark)
                .hint_text("None (optional)")
                .desired_width(ui.available_width()),
        );
        if !full.is_empty() {
            field.on_hover_text(full);
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(idle, egui::Button::new("File…")).on_hover_text("A master dark (FITS or XISF)").clicked() {
                let mut d = rfd::FileDialog::new().add_filter("FITS / XISF", &["fits", "fit", "fts", "xisf"]);
                if let Some(dir) = Path::new(self.cfg.master_dark.trim()).parent().filter(|d| d.is_dir()) {
                    d = d.set_directory(dir);
                }
                if let Some(f) = d.pick_file() {
                    self.cfg.master_dark = f.display().to_string();
                }
            }
            if ui
                .add_enabled(idle, egui::Button::new("Folder…"))
                .on_hover_text("A folder of dark frames; SatMasker combines them into a master")
                .clicked()
            {
                if let Some(d) = Self::pick_folder(&self.cfg.master_dark) {
                    self.cfg.master_dark = d;
                }
            }
            if !self.cfg.master_dark.trim().is_empty() && ui.add_enabled(idle, egui::Button::new("Clear")).clicked() {
                self.cfg.master_dark.clear();
            }
        });
        ui.label(
            RichText::new("Used for detection only, to ignore amp glow and hot pixels. Your frames are not dark-subtracted.")
                .size(12.0)
                .color(p.muted),
        );
    }

    /// A setting with a title, a one-line explanation and a switch on the
    /// right. Returns true when the switch was clicked.
    fn switch_row(ui: &mut Ui, p: &Palette, title: &str, hint: &str, on: &mut bool, enabled: bool) -> bool {
        let before = *on;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).color(p.text).strong());
                ui.label(RichText::new(hint).size(12.0).color(p.muted));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Self::toggle(ui, p, on, enabled);
            });
        });
        *on != before
    }

    fn primary_button(ui: &mut Ui, label: &str, fill: Color32, hover: Color32, enabled: bool) -> bool {
        let size = vec2(ui.available_width(), 46.0);
        let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
        let color = if !enabled { tint(fill, 110) } else if resp.hovered() { hover } else { fill };
        ui.painter().rect_filled(rect, CornerRadius::same(10), color);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, bold(16.0), Color32::WHITE);
        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        enabled && resp.clicked()
    }

    /// Label + text field + Browse. Returns (Browse clicked, area of the row).
    fn path_row(ui: &mut Ui, p: &Palette, label: &str, value: &mut String, hint: &str, enabled: bool) -> (bool, egui::Rect) {
        let top = ui.cursor().min;
        ui.label(RichText::new(label).color(p.text).strong());
        let mut browse = false;
        let row = ui.horizontal(|ui| {
            let w = ui.available_width() - 92.0;
            ui.add_enabled(
                enabled,
                egui::TextEdit::singleline(value)
                    .hint_text(RichText::new(hint).color(p.muted))
                    .desired_width(w)
                    .margin(Margin::symmetric(8, 6)),
            );
            browse = ui.add_enabled(enabled, egui::Button::new("Browse…").min_size(vec2(84.0, 30.0))).clicked();
        });
        (browse, egui::Rect::from_min_max(top, row.response.rect.max))
    }

    // ----- panels ------------------------------------------------------------

    fn header(&mut self, ui: &mut Ui, p: &Palette) {
        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(p.header)
                    .inner_margin(Margin::symmetric(18, 8))
                    .stroke(Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // The logo fills the header's height: the title and
                    // subtitle beside it plus 8 px, with 8 px above and below.
                    if let Some(logo) = &self.logo {
                        let text = ui.fonts_mut(|f| f.row_height(&bold(19.0)) + f.row_height(&egui::FontId::proportional(12.0)));
                        let side = text + 8.0;
                        ui.add(
                            egui::Image::from_texture(egui::load::SizedTexture::new(logo.id(), vec2(side, side)))
                                .corner_radius(CornerRadius::same(6)),
                        );
                    }
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("SatMasker").font(bold(19.0)).color(p.text));
                        ui.label(RichText::new("Satellite trail masking for FITS & XISF").size(12.0).color(p.muted));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("ℹ").size(16.0)).min_size(vec2(34.0, 30.0))).on_hover_text("About SatMasker").clicked() {
                            self.show_about = true;
                        }
                        let (glyph, tip) = match self.cfg.theme {
                            ThemeChoice::System => ("🌓", "Theme: follow system (click for dark)"),
                            ThemeChoice::Dark => ("🌙", "Theme: dark (click for light)"),
                            ThemeChoice::Light => ("☀", "Theme: light (click to follow system)"),
                        };
                        if ui.add(egui::Button::new(RichText::new(glyph).size(15.0)).min_size(vec2(34.0, 30.0))).on_hover_text(tip).clicked() {
                            self.cycle_theme(ui.ctx());
                        }
                        ui.add_space(6.0);
                        self.status_pill(ui, p);
                    });
                });
            });
    }

    fn status_pill(&self, ui: &mut Ui, p: &Palette) {
        let (text, color) = match self.phase {
            Phase::Idle => (format!("Ready · {}", engine_short(&self.engine)), p.success),
            Phase::Loading => ("Loading…".to_string(), p.accent),
            Phase::Processing => (format!("Processing · {}", engine_short(&self.engine)), p.accent),
            Phase::Watching => ("Watching for new frames".to_string(), p.warning),
            Phase::Stopping => ("Stopping…".to_string(), p.danger),
        };
        let galley = ui.painter().layout_no_wrap(text, bold(12.5), p.text);
        let size = galley.size() + vec2(34.0, 12.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same((size.y / 2.0) as u8), tint(color, 34));
        ui.painter().rect_stroke(rect, CornerRadius::same((size.y / 2.0) as u8), Stroke::new(1.0, tint(color, 110)), StrokeKind::Inside);
        let pulse = if self.phase == Phase::Idle {
            1.0
        } else {
            let t = ui.input(|i| i.time) as f32;
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            0.55 + 0.45 * (t * 3.0).sin().abs()
        };
        ui.painter().circle_filled(egui::pos2(rect.left() + 13.0, rect.center().y), 4.5, tint(color, (255.0 * pulse) as u8));
        ui.painter().galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    }

    fn settings_panel(&mut self, ui: &mut Ui, p: &Palette) {
        egui::Panel::left("settings")
            .resizable(false)
            .exact_size(360.0)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 16, right: 8, top: 16, bottom: 16 }))
            .show(ui, |ui| {
                let idle = !self.running();
                // Start / Stop stays pinned at the bottom of the column.
                egui::Panel::bottom("start-area")
                    .show_separator_line(false)
                    .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 0, right: 0, top: 12, bottom: 0 }))
                    .show(ui, |ui| {
                        if let Some(err) = self.error.clone() {
                            egui::Frame::new()
                                .fill(tint(p.danger, 30))
                                .stroke(Stroke::new(1.0, tint(p.danger, 120)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(format!("⚠  {err}")).color(p.danger));
                                });
                            ui.add_space(10.0);
                        }
                        Self::card(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(RichText::new("Watch input folder").color(p.text).strong());
                                    ui.label(RichText::new("Clean frames as they arrive").size(12.0).color(p.muted));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    Self::toggle(ui, p, &mut self.cfg.watch, idle);
                                });
                            });
                        });
                        ui.add_space(10.0);
                        let ctx = ui.ctx().clone();
                        match self.phase {
                            Phase::Idle => {
                                // Off while a previous session is shown (Close session to run again).
                                if self.loaded.is_none() {
                                    if Self::primary_button(ui, "▶   Start", p.accent, p.accent_hover, true) {
                                        self.start(&ctx);
                                    }
                                } else {
                                    Self::primary_button(ui, "▶   Start", p.muted, p.muted, false);
                                }
                            }
                            Phase::Stopping => {
                                Self::primary_button(ui, "Stopping…", p.danger, p.danger, false);
                            }
                            _ => {
                                if Self::primary_button(ui, "⏹   Stop", p.danger, tint(p.danger, 220), true) {
                                    self.stop();
                                }
                            }
                        }
                    });
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Model
                    Self::card(ui, p, |ui| {
                        Self::section(ui, p, "Model");
                        ui.horizontal(|ui| {
                            let name = self.model_path().map(|m| model_display_name(&m)).unwrap_or_else(|| "(no model)".into());
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.label(RichText::new(name).font(bold(15.0)).color(p.text));
                                let src = if self.cfg.model_path.is_some() { "your choice" } else { "bundled default" };
                                ui.label(RichText::new(src).size(12.0).color(p.muted));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.add_enabled(idle, egui::Button::new("Change…").min_size(vec2(84.0, 30.0))).clicked() {
                                    self.pick_model();
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                    // Folders
                    Self::card(ui, p, |ui| {
                        Self::section(ui, p, "Folders");
                        let (browse_in, rect_in) =
                            Self::path_row(ui, p, "Input", &mut self.cfg.input_dir, "Folder with your frames", idle);
                        self.input_rect = Some(rect_in);
                        if browse_in {
                            if let Some(d) = Self::pick_folder(&self.cfg.input_dir) {
                                self.set_input(Path::new(&d));
                            }
                        }
                        ui.add_space(4.0);
                        let (browse_out, rect_out) =
                            Self::path_row(ui, p, "Output", &mut self.cfg.output_dir, "Where cleaned frames go", idle);
                        self.output_rect = Some(rect_out);
                        if browse_out {
                            if let Some(d) = Self::pick_folder(&self.cfg.output_dir) {
                                self.cfg.output_dir = d;
                            }
                        }
                        ui.label(RichText::new("Tip: you can drop a folder onto Input or Output.").size(12.0).color(p.muted));
                    });
                    ui.add_space(10.0);
                    // Detection
                    Self::card(ui, p, |ui| {
                        Self::section(ui, p, "Detection");
                        // Follows each trail as far as the frame still shows it
                        // (verified extension). "Extend to the edge" is CLI-only.
                        let mut enhance = self.cfg.extend == ExtendMode::Verified;
                        if Self::switch_row(ui, p, "Enhance faint trails", "May increase false positives", &mut enhance, idle) {
                            self.cfg.extend = if enhance { ExtendMode::Verified } else { ExtendMode::Off };
                        }
                        ui.add_space(8.0);
                        self.master_dark_row(ui, p, idle);
                    });
                });
            });
    }

    fn stats_row(&self, ui: &mut Ui, p: &Palette) {
        let done: Vec<&FileResult> = self.results.iter().filter(|r| r.error.is_none()).collect();
        let failed = self.results.len() - done.len();
        let trails = done.iter().filter(|r| r.zeroed > 0).count();
        let masked: usize = done.iter().map(|r| r.zeroed).sum();
        let avg = if done.is_empty() { None } else { Some(done.iter().map(|r| r.secs).sum::<f32>() / done.len() as f32) };
        let cards: [(&str, String, String, Color32); 4] = [
            ("Frames inspected", done.len().to_string(), if failed > 0 { format!("{failed} failed") } else { "this run".into() }, p.accent),
            (
                "Frames with trails",
                trails.to_string(),
                if done.is_empty() { "—".into() } else { format!("{:.0}% of frames", 100.0 * trails as f32 / done.len() as f32) },
                p.warning,
            ),
            ("Pixels masked", human(masked), "zeroed in total".into(), p.success),
            ("Avg time / frame", avg.map(|a| format!("{a:.1}s")).unwrap_or_else(|| "—".into()), engine_short(&self.engine), p.muted),
        ];
        ui.columns(4, |cols| {
            for (col, (label, value, sub, accent)) in cols.iter_mut().zip(cards) {
                Self::card(col, p, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(4.0, 40.0), Sense::hover());
                        ui.painter().rect_filled(r, CornerRadius::same(2), accent);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(label).size(12.0).color(p.muted));
                            ui.label(RichText::new(value).font(bold(24.0)).color(p.text));
                            ui.label(RichText::new(sub).size(11.5).color(p.muted));
                        });
                    });
                });
            }
        });
    }

    fn progress(&mut self, ui: &mut Ui, p: &Palette) {
        Self::card(ui, p, |ui| {
            if self.phase == Phase::Idle {
                if let Some((name, started)) = self.loaded.clone() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Previous session").font(bold(14.5)).color(p.accent));
                        ui.label(RichText::new(format!("·  {name}")).color(p.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Close session").on_hover_text("Clear these results and turn Start back on").clicked() {
                                self.close_session();
                            }
                        });
                    });
                    let when = if started.is_empty() { String::new() } else { format!("Run started {started}. ") };
                    ui.label(
                        RichText::new(format!("{when}Review and revert its frames; close the session to start a new run."))
                            .color(p.muted),
                    );
                    return;
                }
            }
            match self.phase {
                Phase::Idle if self.results.is_empty() && self.notice.is_some() => {
                    ui.label(RichText::new("No frames to clean").font(bold(14.5)).color(p.warning));
                    ui.label(RichText::new(self.notice.clone().unwrap_or_default()).color(p.muted));
                }
                Phase::Idle if self.results.is_empty() => {
                    ui.label(RichText::new("Nothing running").font(bold(14.5)).color(p.text));
                    ui.label(RichText::new("Choose your folders and press Start. Cleaned copies are saved as sat_<name> in the output folder; your originals are never changed.").color(p.muted));
                }
                Phase::Idle => {
                    ui.label(RichText::new("Run complete").font(bold(14.5)).color(p.success));
                    ui.add(egui::ProgressBar::new(1.0).fill(p.success).desired_height(8.0).corner_radius(CornerRadius::same(4)));
                }
                Phase::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let what = if self.cfg.master_dark.trim().is_empty() {
                            "Loading model…"
                        } else {
                            "Loading model and master dark…"
                        };
                        ui.label(RichText::new(what).font(bold(14.5)).color(p.text));
                    });
                }
                Phase::Watching if self.current.is_none() => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Watching the input folder for new frames…").font(bold(14.5)).color(p.text));
                    });
                    ui.label(RichText::new("New files are cleaned once they've finished writing. Press Stop to end the session.").color(p.muted));
                }
                _ => {
                    let frac = if self.batch_total == 0 { 0.0 } else { self.batch_done as f32 / self.batch_total as f32 };
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Frame {} of {}", (self.batch_done + 1).min(self.batch_total.max(1)), self.batch_total.max(1)))
                                .font(bold(14.5))
                                .color(p.text),
                        );
                        if let Some((name, t0)) = &self.current {
                            ui.label(RichText::new(format!("·  {}  ·  {:.0}s", short_name(name, 60), t0.elapsed().as_secs_f32())).color(p.muted));
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                        }
                    });
                    ui.add(egui::ProgressBar::new(frac).fill(p.accent).desired_height(8.0).corner_radius(CornerRadius::same(4)).animate(true));
                }
            }
        });
    }

    fn results_table(&mut self, ui: &mut Ui, p: &Palette) {
        Self::card(ui, p, |ui| {
            ui.set_min_height(ui.available_height());
            ui.horizontal(|ui| {
                Self::section(ui, p, "Results");
                if self.can_review() {
                    ui.add_space(6.0);
                    let review = egui::Button::new(RichText::new("Review").font(bold(12.5)).color(p.text))
                        .fill(tint(p.accent, 60))
                        .stroke(Stroke::new(1.0, tint(p.accent, 160)))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(64.0, 24.0));
                    if ui
                        .add(review)
                        .on_hover_text("Step through the cleaned frames of this run (\u{2190} / \u{2192} keys) and revert false detections")
                        .clicked()
                    {
                        self.viewer = Some(Viewer::open(ui.ctx(), self.viewable(), 0));
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.running()
                        && ui
                            .small_button("Open session…")
                            .on_hover_text("Load the results of an earlier run from its log, satmasker_<time>.log in the output folder (or drop the log onto the window)")
                            .clicked()
                    {
                        self.pick_session();
                    }
                    if let Some(lf) = &self.log_file {
                        if ui.small_button("Open log file").on_hover_text(lf.display().to_string()).clicked() {
                            open_path(lf);
                        }
                    }
                    let out = self.cfg.output_dir.trim();
                    if !out.is_empty() && Path::new(out).is_dir() && ui.small_button("Open output folder").clicked() {
                        open_path(Path::new(out));
                    }
                });
            });
            if self.results.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("🔭").size(34.0).color(tint(p.muted, 160)));
                    ui.label(RichText::new("Cleaned frames will appear here").color(p.muted));
                });
                ui.add_space(18.0);
                return;
            }
            let row_h = 26.0;
            let mut view: Option<usize> = None;
            egui::ScrollArea::vertical().auto_shrink([false, true]).stick_to_bottom(true).max_height(ui.available_height().max(120.0)).show(ui, |ui| {
                egui::Grid::new("results").num_columns(5).spacing(vec2(18.0, 4.0)).min_row_height(row_h).striped(true).show(ui, |ui| {
                    for h in ["File", "Result", "Masked", "Share", "Time"] {
                        ui.label(RichText::new(h).size(12.0).color(p.muted).strong());
                    }
                    ui.end_row();
                    for (i, r) in self.results.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let c = if r.error.is_some() {
                                p.danger
                            } else if r.reverted {
                                p.accent
                            } else if r.zeroed > 0 {
                                p.warning
                            } else {
                                p.success
                            };
                            Self::dot(ui, c);
                            let name = ui.add(egui::Label::new(RichText::new(short_name(&r.name, 56)).color(p.text)).sense(Sense::click()));
                            if r.output.is_some() {
                                if name.double_clicked() {
                                    view = Some(i);
                                }
                                name.on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(format!("{}
Double-click to view", r.name));
                            } else {
                                name.on_hover_text(&r.name);
                            }
                        });
                        match &r.error {
                            Some(e) => {
                                ui.horizontal(|ui| Self::chip(ui, "Failed", p.danger)).response.on_hover_text(e);
                                ui.label("");
                                ui.label("");
                            }
                            None => {
                                if r.reverted {
                                    Self::chip(ui, "Reverted", p.accent);
                                } else if r.zeroed > 0 {
                                    Self::chip(ui, "Trail masked", p.warning);
                                } else {
                                    Self::chip(ui, "Clean", p.success);
                                }
                                ui.label(RichText::new(format!("{} px", human(r.zeroed))).color(p.text));
                                let share = if r.pixels == 0 { "—".to_string() } else { format!("{:.2}%", 100.0 * r.zeroed as f64 / r.pixels as f64) };
                                ui.label(RichText::new(share).color(p.muted));
                            }
                        }
                        ui.label(RichText::new(format!("{:.1}s", r.secs)).color(p.muted));
                        ui.end_row();
                    }
                });
            });
            if let Some(r) = view.map(|i| &self.results[i]) {
                if let Some(frame) = view_frame(r) {
                    self.viewer = Some(Viewer::open(ui.ctx(), vec![frame], 0));
                }
            }
        });
    }

    fn about(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.show_about {
            return;
        }
        let resp = egui::Modal::new(Id::unique("about")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.vertical_centered(|ui| {
                if let Some(icon) = &self.icon {
                    ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(icon.id(), vec2(48.0, 48.0))));
                }
                ui.label(RichText::new("SatMasker").font(bold(22.0)).color(p.text));
                ui.label(RichText::new("Satellite Trail Masker").color(p.muted));
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(p.text));
                ui.label(RichText::new(&self.engine).size(12.5).color(p.muted));
                if let Some(m) = self.model_path() {
                    ui.label(RichText::new(format!("Model: {}", model_display_name(&m))).size(12.5).color(p.muted));
                }
                ui.add_space(8.0);
                ui.label(RichText::new("© 2026 Loran Hughes · WestwoodAstro.net").size(12.5).color(p.muted));
                ui.add_space(8.0);
                ui.label(RichText::new("Released under the MIT License.").size(12.5).color(p.text));
                ui.label(
                    RichText::new(
                        "Uses ONNX Runtime (MIT License), egui and other open-source libraries. \
                         Their licenses are in the licenses folder installed with SatMasker.",
                    )
                    .size(12.0)
                    .color(p.muted),
                );
                if let Some(dir) = licenses_dir() {
                    if ui.small_button("Open licenses folder").clicked() {
                        open_path(&dir);
                    }
                }
                ui.add_space(12.0);
                if ui.add(egui::Button::new("Close").min_size(vec2(120.0, 32.0))).clicked() {
                    self.show_about = false;
                }
            });
        });
        if resp.should_close() {
            self.show_about = false;
        }
    }

    fn drop_overlay(&self, ctx: &egui::Context, p: &Palette) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering || self.running() {
            return;
        }
        // The OS sends no mouse moves during a file drag: keep redrawing so
        // the highlight follows the cursor.
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("drop-overlay")));
        let target = self.drop_target(drop_position(ctx));
        for (rect, is_output, label) in [(self.input_rect, false, "Drop to set Input"), (self.output_rect, true, "Drop to set Output")] {
            let Some(rect) = rect else { continue };
            let rect = rect.expand(6.0);
            let active = target == Some(is_output);
            painter.rect_filled(rect, CornerRadius::same(10), tint(p.accent, if active { 70 } else { 22 }));
            painter.rect_stroke(
                rect,
                CornerRadius::same(10),
                Stroke::new(if active { 2.0 } else { 1.0 }, tint(p.accent, if active { 255 } else { 140 })),
                StrokeKind::Outside,
            );
            if active {
                painter.text(rect.center(), Align2::CENTER_CENTER, label, bold(15.0), p.text);
            }
        }
    }
}

/// Cursor position in window coordinates while files are dragged over the
/// window. winit reports no position for drops, and Windows sends no mouse
/// moves during a drag, so ask the OS directly.
#[cfg(windows)]
fn drop_position(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut pt = Point { x: 0, y: 0 };
    // SAFETY: GetCursorPos only writes the POINT we pass it.
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    let ppp = ctx.pixels_per_point();
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    Some(egui::pos2(pt.x as f32 / ppp, pt.y as f32 / ppp) - inner.min.to_vec2())
}

/// macOS: AppKit's mouse location (points, origin at the bottom-left of the
/// primary screen) flipped to egui's top-left screen coordinates.
#[cfg(target_os = "macos")]
fn drop_position(ctx: &egui::Context) -> Option<egui::Pos2> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    let mtm = MainThreadMarker::new()?;
    let primary = NSScreen::screens(mtm).firstObject()?;
    let screen_h = primary.frame().size.height;
    let p = NSEvent::mouseLocation();
    let zoom = ctx.zoom_factor();
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    Some(egui::pos2(p.x as f32 / zoom, (screen_h - p.y) as f32 / zoom) - inner.min.to_vec2())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn drop_position(ctx: &egui::Context) -> Option<egui::Pos2> {
    ctx.input(|i| i.pointer.latest_pos())
}

/// 1234567 -> "1.23 M", 12345 -> "12.3 k".
fn human(n: usize) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1} k", n as f64 / 1e3),
        _ => format!("{:.2} M", n as f64 / 1e6),
    }
}

/// Middle-ellipsis for long file names.
fn short_name(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max {
        return name.to_string();
    }
    let keep = (max - 1) / 2;
    let head: String = chars[..keep].iter().collect();
    let tail: String = chars[chars.len() - keep..].iter().collect();
    format!("{head}…{tail}")
}

/// A result as a viewer frame (only results whose cleaned file was written).
fn view_frame(r: &FileResult) -> Option<viewer::Frame> {
    r.output.as_ref().map(|path| viewer::Frame {
        name: r.name.clone(),
        path: path.clone(),
        input: r.input.clone(),
        zeroed: r.zeroed,
        reverted: r.reverted,
    })
}

/// The licenses folder installed next to the app (Windows) or in the app
/// bundle's Resources (macOS), if present.
fn licenses_dir() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [exe_dir.join("licenses"), exe_dir.join("../Resources/licenses")].into_iter().find(|d| d.is_dir())
}

/// The header logo: the icon's artwork cropped inside its white frame.
const HEADER_LOGO_PNG: &[u8] = include_bytes!("../../assets/header-logo.png");

fn open_path(p: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

impl eframe::App for SatMaskerApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump();
        self.handle_drops(&ctx);
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Q)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let p = theme::palette(&ctx);
        if let Some(s) = self.test_session.take() {
            self.open_session(Path::new(&s));
        }
        if self.autostart {
            if ctx.input(|i| i.time) > 1.5 {
                self.autostart = false;
                self.start(&ctx);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }

        self.header(ui, &p);
        self.settings_panel(ui, &p);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 8, right: 16, top: 16, bottom: 16 }))
            .show(ui, |ui| {
                self.stats_row(ui, &p);
                ui.add_space(10.0);
                self.progress(ui, &p);
                ui.add_space(10.0);
                self.results_table(ui, &p);
            });
        self.about(&ctx, &p);
        // Test aid: open the viewer on the first frame with a trail, or
        // (SATMASKER_TEST_VIEW=review:N[:revert]) open Review at frame N after
        // the run, optionally reverting it.
        if let Some(mode) = self.test_view.clone() {
            // review:N:revert also reverts that frame.
            let spec = mode.strip_prefix("review:").map(|s| s.split(':').collect::<Vec<_>>());
            if let Some(n) = spec.as_ref().and_then(|s| s[0].parse::<usize>().ok()) {
                if self.can_review() {
                    let frames = self.viewable();
                    let start = n.min(frames.len() - 1);
                    let mut v = Viewer::open(&ctx, frames, start);
                    if spec.as_ref().is_some_and(|s| s.get(1) == Some(&"revert")) {
                        v.revert_current(&ctx);
                    }
                    self.viewer = Some(v);
                    self.test_view = None;
                }
            } else if let Some(frame) = self.results.iter().filter(|r| r.zeroed > 0).find_map(view_frame) {
                self.viewer = Some(Viewer::open(&ctx, vec![frame], 0));
                self.test_view = None;
            }
        }
        if let Some(v) = &mut self.viewer {
            let open = v.show(&ctx, &p);
            let reverted = v.take_reverted();
            if !open {
                self.viewer = None;
            }
            self.note_reverted(reverted);
        }
        self.drop_overlay(&ctx, &p);
    }

    fn on_exit(&mut self) {
        self.cfg.save();
        if let Some(mut r) = self.run.take() {
            // Let the current frame finish so no half-written file is left.
            r.request_stop();
            if let Some(h) = r.handle.take() {
                let _ = h.join();
            }
        }
    }
}

impl Default for Phase {
    fn default() -> Self {
        Phase::Idle
    }
}

