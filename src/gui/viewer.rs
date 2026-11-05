//! Frame viewer: a pop-up showing cleaned frames. Double-clicking a file in
//! the results table opens it on that one frame; the Review button opens it
//! on every frame of the finished run, with back / forward navigation
//! (buttons or the arrow keys). Revert replaces a cleaned frame with its
//! original, for detections that weren't trails. On frames with a mask, a
//! before / after slider compares the original with the cleaned frame.
//! Frames are read and
//! stretched on background threads, and the neighbors of the current frame
//! are loaded ahead, so neither the window nor a running clean waits and
//! stepping through stays quick.

use super::theme::{Palette, bold, chip, tint};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Id, Margin, RichText, Sense, Stroke, TextureHandle, TextureOptions, Ui,
    pos2, vec2,
};
use satmasker::io;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Longest side of the displayed image; larger frames are binned down.
const MAX_SIDE: usize = 2400;
/// Frames loaded ahead of / behind the current one.
const AHEAD: usize = 2;
const BEHIND: usize = 1;
/// Loaded frames further than this from the current one are freed.
const KEEP: usize = 4;
const LOADER_THREADS: usize = 2;

/// One cleaned frame to show.
#[derive(Clone)]
pub struct Frame {
    pub name: String,
    /// The cleaned file (what is shown).
    pub path: PathBuf,
    /// The original frame, copied over `path` by Revert.
    pub input: PathBuf,
    pub zeroed: usize,
    pub reverted: bool,
}

/// A display-ready, binned and stretched frame.
struct Preview {
    w: usize,
    h: usize,
    full: (usize, usize),
    gray: Vec<u8>,
    /// Share of masked (zero) pixels per display pixel, 0-255.
    masked: Vec<u8>,
    /// The original frame with the same binning and stretch, for the
    /// before / after slider (frames with a mask only).
    before: Option<Vec<u8>>,
}

enum Slot {
    Loading,
    Ready {
        image: TextureHandle,
        mask: TextureHandle,
        before: Option<TextureHandle>,
        size: (usize, usize),
        full: (usize, usize),
    },
    Failed(String),
}

pub struct Viewer {
    frames: Vec<Frame>,
    index: usize,
    /// Last frame that was on screen, kept up while the next one loads.
    shown: Option<usize>,
    slots: HashMap<usize, Slot>,
    show_mask: bool,
    /// Before / after slider on frames with a mask, and the divider position
    /// (0 = all after, 1 = all before).
    compare: bool,
    split: f32,
    current: Arc<AtomicUsize>,
    requests: Sender<usize>,
    results: Receiver<(usize, Result<Preview, String>)>,
    /// Reverts in progress, their results, and the last failure.
    reverting: HashSet<usize>,
    revert_tx: Sender<(usize, Result<(), String>)>,
    revert_rx: Receiver<(usize, Result<(), String>)>,
    revert_error: Option<(usize, String)>,
    /// Cleaned files reverted since the app last asked (`take_reverted`).
    newly_reverted: Vec<PathBuf>,
}

impl Viewer {
    /// Show `frames`, starting at `start`. With more than one frame the
    /// header gets back / forward navigation.
    pub fn open(ctx: &egui::Context, frames: Vec<Frame>, start: usize) -> Self {
        let (req_tx, req_rx) = channel::<usize>();
        let (res_tx, res_rx) = channel();
        let current = Arc::new(AtomicUsize::new(start));
        let req_rx = Arc::new(Mutex::new(req_rx));
        // Each frame's cleaned file, and its original when something was
        // masked (for the before / after slider).
        let paths: Arc<Vec<(PathBuf, Option<PathBuf>)>> = Arc::new(
            frames
                .iter()
                .map(|f| (f.path.clone(), (f.zeroed > 0 && !f.reverted).then(|| f.input.clone())))
                .collect(),
        );
        for _ in 0..LOADER_THREADS {
            let (req_rx, res_tx, current, paths, ctx) =
                (req_rx.clone(), res_tx.clone(), current.clone(), paths.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let next = req_rx.lock().map(|r| r.recv());
                    let Ok(Ok(i)) = next else { break };
                    // Skip frames the user has already moved away from.
                    if i.abs_diff(current.load(Ordering::Relaxed)) > KEEP {
                        if res_tx.send((i, Err(String::new()))).is_err() {
                            break;
                        }
                        continue;
                    }
                    let (cleaned, original) = &paths[i];
                    let r = build_preview(cleaned, original.as_deref());
                    if res_tx.send((i, r)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        let (revert_tx, revert_rx) = channel();
        let mut v = Viewer {
            frames,
            index: start,
            shown: None,
            slots: HashMap::new(),
            show_mask: true,
            compare: true,
            split: 0.5,
            current,
            requests: req_tx,
            results: res_rx,
            reverting: HashSet::new(),
            revert_tx,
            revert_rx,
            revert_error: None,
            newly_reverted: Vec::new(),
        };
        v.request_around();
        v
    }

    /// Cleaned files that were reverted since the last call.
    pub fn take_reverted(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.newly_reverted)
    }

    /// Revert the frame on screen (test aid; the button calls `revert`).
    pub fn revert_current(&mut self, ctx: &egui::Context) {
        self.revert(ctx, self.index);
    }

    /// Copy the original of frame `i` over its cleaned file, in the
    /// background.
    fn revert(&mut self, ctx: &egui::Context, i: usize) {
        if !self.reverting.insert(i) {
            return;
        }
        self.revert_error = None;
        let (input, output) = (self.frames[i].input.clone(), self.frames[i].path.clone());
        let (tx, ctx) = (self.revert_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send((i, restore_original(&input, &output)));
            ctx.request_repaint();
        });
    }

    fn go(&mut self, index: usize) {
        if index < self.frames.len() && index != self.index {
            self.index = index;
            self.current.store(index, Ordering::Relaxed);
            self.request_around();
        }
    }

    /// Load the current frame first, then its neighbors; free distant ones.
    fn request_around(&mut self) {
        let i = self.index;
        let n = self.frames.len();
        let mut want = vec![i];
        want.extend((1..=AHEAD).map(|d| i + d).filter(|&j| j < n));
        want.extend((1..=BEHIND).filter_map(|d| i.checked_sub(d)));
        for j in want {
            if !self.slots.contains_key(&j) {
                self.slots.insert(j, Slot::Loading);
                let _ = self.requests.send(j);
            }
        }
        self.slots.retain(|&j, _| j.abs_diff(i) <= KEEP);
        if self.shown.is_some_and(|s| !self.slots.contains_key(&s)) {
            self.shown = None;
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((i, r)) = self.revert_rx.try_recv() {
            self.reverting.remove(&i);
            match r {
                Ok(()) => {
                    self.frames[i].reverted = true;
                    self.newly_reverted.push(self.frames[i].path.clone());
                    // Show the restored original.
                    self.slots.remove(&i);
                    if self.shown == Some(i) {
                        self.shown = None;
                    }
                    self.request_around();
                }
                Err(e) => self.revert_error = Some((i, e)),
            }
        }
        while let Ok((i, r)) = self.results.try_recv() {
            if !self.slots.contains_key(&i) {
                continue; // freed meanwhile
            }
            let slot = match r {
                Ok(pv) => {
                    let image = ctx.load_texture(
                        format!("viewer-image-{i}"),
                        ColorImage::from_gray([pv.w, pv.h], &pv.gray),
                        TextureOptions::LINEAR,
                    );
                    let rgba: Vec<u8> = pv.masked.iter().flat_map(|&a| [235, 40, 40, a]).collect();
                    let mask = ctx.load_texture(
                        format!("viewer-mask-{i}"),
                        ColorImage::from_rgba_unmultiplied([pv.w, pv.h], &rgba),
                        TextureOptions::LINEAR,
                    );
                    let before = pv.before.as_ref().map(|g| {
                        ctx.load_texture(
                            format!("viewer-before-{i}"),
                            ColorImage::from_gray([pv.w, pv.h], g),
                            TextureOptions::LINEAR,
                        )
                    });
                    Slot::Ready { image, mask, before, size: (pv.w, pv.h), full: pv.full }
                }
                // Skipped by the loader: drop it so it is asked for again.
                Err(e) if e.is_empty() => {
                    self.slots.remove(&i);
                    continue;
                }
                Err(e) => Slot::Failed(e),
            };
            self.slots.insert(i, slot);
        }
        if matches!(self.slots.get(&self.index), Some(Slot::Ready { .. })) {
            self.shown = Some(self.index);
        }
        if !self.slots.contains_key(&self.index) {
            self.request_around();
        }
    }

    /// Draw the overlay. Returns false once it has been closed.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette) -> bool {
        self.receive(ctx);
        let n = self.frames.len();
        let review = n > 1;
        let mut open = true;

        let screen = ctx.content_rect();
        let (width, height) = ((screen.width() - 80.0).max(320.0), (screen.height() - 80.0).max(240.0));
        let frame = egui::Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14));
        let resp = egui::Modal::new(Id::unique("frame-viewer")).frame(frame).show(ctx, |ui| {
            ui.set_width(width);
            ui.set_height(height);
            if review {
                let (left, right) =
                    ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
                if left && self.index > 0 {
                    self.go(self.index - 1);
                }
                if right {
                    self.go(self.index + 1);
                }
            }
            let f = self.frames[self.index].clone();
            // Right-hand controls are laid out first so a long file name
            // can't push them over; the name is shortened to what is left.
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if close_button(ui, p).clicked() {
                        open = false;
                    }
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.show_mask, "Highlight masked pixels");
                    if f.zeroed > 0 && !f.reverted {
                        ui.add_space(8.0);
                        ui.checkbox(&mut self.compare, "Before / after")
                            .on_hover_text("Compare the original frame (left) with the cleaned one (right)");
                    }
                    ui.add_space(8.0);
                    let busy = self.reverting.contains(&self.index);
                    let label = if f.reverted {
                        "Reverted"
                    } else if busy {
                        "Reverting\u{2026}"
                    } else {
                        "Revert"
                    };
                    let can = f.zeroed > 0 && !f.reverted && !busy;
                    let text_color = if can { p.text } else { p.muted };
                    let button = egui::Button::new(RichText::new(label).font(bold(12.5)).color(text_color))
                        .fill(if can { tint(p.danger, 45) } else { p.raised })
                        .stroke(Stroke::new(1.0, if can { tint(p.danger, 150) } else { p.border }))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(84.0, 26.0));
                    let hover = if f.reverted {
                        "This frame was replaced by its original".to_string()
                    } else if f.zeroed == 0 {
                        "Nothing was masked in this frame".to_string()
                    } else {
                        format!("Replace sat_{} with the original frame (for a false detection)", f.name)
                    };
                    if ui.add_enabled(can, button).on_hover_text(hover.clone()).on_disabled_hover_text(hover).clicked() {
                        self.revert(ctx, self.index);
                    }
                    if let Some((i, e)) = &self.revert_error {
                        if *i == self.index {
                            ui.label(RichText::new(format!("Revert failed: {e}")).size(12.5).color(p.danger));
                        }
                    }
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if review {
                            if arrow_button(ui, p, true, self.index > 0).on_hover_text("Previous frame (←)").clicked() {
                                self.go(self.index - 1);
                            }
                            ui.label(RichText::new(format!("{} / {n}", self.index + 1)).font(bold(13.0)).color(p.muted));
                            if arrow_button(ui, p, false, self.index + 1 < n).on_hover_text("Next frame (→)").clicked() {
                                self.go(self.index + 1);
                            }
                            ui.add_space(6.0);
                        }
                        if f.reverted {
                            chip(ui, "Reverted", p.accent);
                        } else if f.zeroed > 0 {
                            chip(ui, "Trail masked", p.warning);
                        } else {
                            chip(ui, "Clean", p.success);
                        }
                        let dims = match self.slots.get(&self.index) {
                            Some(Slot::Ready { full, .. }) => Some(format!("{} × {}", full.0, full.1)),
                            _ => None,
                        };
                        let name = format!("sat_{}", f.name);
                        ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - 110.0).max(60.0));
                            ui.add(egui::Label::new(RichText::new(&name).font(bold(15.0)).color(p.text)).truncate())
                                .on_hover_text(&name);
                        });
                        if let Some(d) = dims {
                            ui.label(RichText::new(d).size(12.5).color(p.muted));
                        } else if self.shown.is_some() {
                            ui.spinner();
                        }
                    });
                });
            });
            ui.add_space(8.0);
            let area = ui.available_rect_before_wrap();
            // The current frame, or (while it loads) the one before it.
            let on_screen_index = match self.slots.get(&self.index) {
                Some(Slot::Ready { .. }) | Some(Slot::Failed(_)) => Some(self.index),
                _ => self.shown,
            };
            let on_screen = on_screen_index.and_then(|i| self.slots.get(&i));
            match on_screen {
                Some(Slot::Ready { image, mask, before, size, .. }) => {
                    // Fit the frame into the space left, keeping its aspect.
                    let scale = (area.width() / size.0 as f32).min(area.height() / size.1 as f32);
                    let draw =
                        egui::Rect::from_center_size(area.center(), vec2(size.0 as f32 * scale, size.1 as f32 * scale));
                    let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    let painter = ui.painter_at(area);
                    painter.rect_filled(area, CornerRadius::same(6), Color32::BLACK);
                    painter.image(image.id(), draw, uv, Color32::WHITE);
                    if self.show_mask {
                        painter.image(mask.id(), draw, uv, Color32::WHITE);
                    }
                    // The frame on screen may be the previous one while the
                    // current one loads; only compare a frame with its own original.
                    let own = on_screen_index == Some(self.index);
                    let cur = &self.frames[self.index];
                    match before {
                        Some(before) if own && self.compare && cur.zeroed > 0 && !cur.reverted => {
                            let resp = ui.interact(draw, ui.scope_id().with("compare-slider"), Sense::click_and_drag());
                            if let Some(pos) = resp.interact_pointer_pos() {
                                if resp.dragged() || resp.clicked() {
                                    self.split = ((pos.x - draw.left()) / draw.width()).clamp(0.0, 1.0);
                                }
                            }
                            if resp.hovered() || resp.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            compare_overlay(&painter, before, draw, self.split);
                        }
                        _ => {
                            ui.allocate_rect(area, Sense::hover());
                        }
                    }
                }
                Some(Slot::Failed(e)) => {
                    let e = e.clone();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new(format!("Couldn't show this frame: {e}")).color(p.danger));
                        });
                    });
                }
                _ => {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.horizontal_centered(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Loading frame…").color(p.muted));
                            });
                        });
                    });
                }
            }
        });
        if resp.should_close() {
            open = false;
        }
        open
    }
}

/// Replace the cleaned file with an exact copy of the original. The copy
/// goes to a temporary file first and is then renamed over the cleaned
/// file, so an interrupted copy never leaves a half-written frame.
fn restore_original(input: &Path, output: &Path) -> Result<(), String> {
    if input.as_os_str().is_empty() {
        return Err("this run's log doesn't record the input folder".into());
    }
    if !input.is_file() {
        return Err(format!("original not found: {}", input.display()));
    }
    let mut tmp = output.as_os_str().to_owned();
    tmp.push(".revert-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::copy(input, &tmp).map_err(|e| format!("{e}"))?;
    std::fs::rename(&tmp, output).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{e}")
    })
}

/// The original frame over the part of `draw` left of the divider, the
/// divider with its handle, and Before / After labels.
fn compare_overlay(painter: &egui::Painter, before: &TextureHandle, draw: egui::Rect, split: f32) {
    let x = draw.left() + split * draw.width();
    let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(split, 1.0));
    let left = egui::Rect::from_min_max(draw.min, pos2(x, draw.max.y));
    painter.image(before.id(), left, uv, Color32::WHITE);
    let line = Stroke::new(2.0, Color32::WHITE);
    painter.line_segment([pos2(x, draw.top()), pos2(x, draw.bottom())], line);
    // Round handle with two small arrows.
    let c = pos2(x, draw.center().y);
    painter.circle_filled(c, 15.0, tint(Color32::BLACK, 160));
    painter.circle_stroke(c, 15.0, line);
    for d in [-1.0f32, 1.0] {
        let tip = pos2(c.x + d * 9.0, c.y);
        let back = c.x + d * 4.0;
        painter.line_segment([tip, pos2(back, c.y - 5.0)], line);
        painter.line_segment([tip, pos2(back, c.y + 5.0)], line);
    }
    // Labels in the top corners of each side.
    let label = |text: &str, at: egui::Pos2, align: egui::Align2| {
        let galley = painter.layout_no_wrap(text.to_string(), bold(12.5), Color32::WHITE);
        let rect = align.anchor_size(at, galley.size() + vec2(14.0, 6.0));
        painter.rect_filled(rect, CornerRadius::same(5), tint(Color32::BLACK, 170));
        painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    };
    if split > 0.08 {
        label("Before", pos2(draw.left() + 10.0, draw.top() + 10.0), egui::Align2::LEFT_TOP);
    }
    if split < 0.92 {
        label("After", pos2(draw.right() - 10.0, draw.top() + 10.0), egui::Align2::RIGHT_TOP);
    }
}

/// A drawn X (no font glyph needed), highlighted on hover.
fn close_button(ui: &mut Ui, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(6), tint(p.danger, 50));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let c = if hovered { p.danger } else { p.muted };
    let r = rect.shrink(9.0);
    let stroke = Stroke::new(2.0, c);
    ui.painter().line_segment([r.left_top(), r.right_bottom()], stroke);
    ui.painter().line_segment([r.right_top(), r.left_bottom()], stroke);
    resp.on_hover_text("Close")
}

/// A drawn back (`left`) or forward chevron button.
fn arrow_button(ui: &mut Ui, p: &Palette, left: bool, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 30.0), sense);
    let hovered = enabled && resp.hovered();
    ui.painter().rect_filled(rect, CornerRadius::same(6), if hovered { tint(p.accent, 60) } else { p.raised });
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let c = if !enabled { tint(p.muted, 90) } else if hovered { p.text } else { p.muted };
    let (cx, cy) = (rect.center().x, rect.center().y);
    let dx = if left { 3.5 } else { -3.5 };
    let stroke = Stroke::new(2.2, c);
    ui.painter().line_segment([pos2(cx + dx, cy - 7.0), pos2(cx - dx, cy)], stroke);
    ui.painter().line_segment([pos2(cx - dx, cy), pos2(cx + dx, cy + 7.0)], stroke);
    resp
}

/// Read a cleaned frame, bin it to at most MAX_SIDE px, and stretch it
/// (asinh of the robust z-score, like the README's before/after image).
/// Masked pixels are the ones SatMasker set to 0. With `original`, that
/// frame is prepared the same way (same binning and stretch) for the
/// before / after slider; it is skipped if it can't be read or differs in size.
fn build_preview(path: &Path, original: Option<&Path>) -> Result<Preview, String> {
    let (img, _) = io::load(path).map_err(|e| format!("{e:#}"))?;
    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 {
        return Err("the frame is empty".into());
    }
    let f = w.max(h).div_ceil(MAX_SIDE).max(1);
    let (bw, bh) = (w.div_ceil(f), h.div_ceil(f));

    // Background level and noise from a sample of the unmasked pixels.
    let step = (w * h / 1_000_000).max(1);
    let mut sample: Vec<f32> =
        img.data.iter().step_by(step).copied().filter(|v| v.is_finite() && *v != 0.0).collect();
    if sample.is_empty() {
        sample.push(0.0);
    }
    let med = median(&mut sample);
    let mut dev: Vec<f32> = sample.iter().map(|v| (v - med).abs()).collect();
    let sigma = (1.4826 * median(&mut dev)).max(1e-12);

    let mut gray = vec![0u8; bw * bh];
    let mut masked = vec![0u8; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let (mut sum, mut n, mut zero, mut total) = (0f64, 0usize, 0usize, 0usize);
            for y in by * f..((by + 1) * f).min(h) {
                for &v in &img.row(y)[bx * f..((bx + 1) * f).min(w)] {
                    total += 1;
                    if v == 0.0 {
                        zero += 1;
                    } else if v.is_finite() {
                        sum += v as f64;
                        n += 1;
                    }
                }
            }
            let i = by * bw + bx;
            if n > 0 {
                let z = ((sum / n as f64) as f32 - med) / sigma;
                let v = (((z / 2.0).asinh() + 1.6) / 5.0).clamp(0.0, 1.0);
                gray[i] = (v * 255.0).round() as u8;
            }
            masked[i] = (220.0 * zero as f32 / total.max(1) as f32).round() as u8;
        }
    }
    let stretch = |mean: f32| {
        let z = (mean - med) / sigma;
        ((((z / 2.0).asinh() + 1.6) / 5.0).clamp(0.0, 1.0) * 255.0).round() as u8
    };
    let before = original.and_then(|o| io::load(o).ok()).filter(|(o, _)| o.w == w && o.h == h).map(|(o, _)| {
        let mut g = vec![0u8; bw * bh];
        for by in 0..bh {
            for bx in 0..bw {
                let (mut sum, mut n) = (0f64, 0usize);
                for y in by * f..((by + 1) * f).min(h) {
                    for &v in &o.row(y)[bx * f..((bx + 1) * f).min(w)] {
                        if v.is_finite() {
                            sum += v as f64;
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    g[by * bw + bx] = stretch((sum / n as f64) as f32);
                }
            }
        }
        g
    });
    Ok(Preview { w: bw, h: bh, full: (w, h), gray, masked, before })
}

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1
}
