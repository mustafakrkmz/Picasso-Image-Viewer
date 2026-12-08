use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontId, Id, Key, LayerId, Layout, Margin,
    Mesh, Order, PointerButton, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextureHandle,
    TextureOptions, Ui, Vec2, epaint::Vertex, pos2, vec2,
};

use crate::decoder::DecodedImage;
use crate::engine::{FullImageState, MediaEngine};
use crate::formats::{SUPPORTED_EXTENSIONS, filmstrip_badge, format_file_size};
use crate::sw_renderer::PhotoPaintParams;

const BG_DARK: Color32 = Color32::from_rgb(12, 14, 19);
const BG_BORDERLESS: Color32 = Color32::from_rgba_premultiplied(5, 7, 10, 152);
const SURFACE_GLASS: Color32 = Color32::from_rgba_premultiplied(20, 23, 31, 228);
const SURFACE_PILL: Color32 = Color32::from_rgba_premultiplied(24, 28, 38, 235);
const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 26);
const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
const ACCENT_CYAN_SOFT: Color32 = Color32::from_rgba_premultiplied(56, 189, 248, 40);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 184);

const FILMSTRIP_HEIGHT: f32 = 104.0;
const FILMSTRIP_EDGE_TRIGGER: f32 = 18.0;
const FILMSTRIP_DWELL_MS: u64 = 120;
const THUMB_CARD_W: f32 = 90.0;
const THUMB_CARD_H: f32 = 72.0;
const THUMB_GAP: f32 = 8.0;

pub enum WindowAction {
    SetTitle(String),
    SetBorderless(bool),
    SetFullscreen(bool),
    Close,
}

#[derive(Clone, Copy)]
enum PillIcon {
    Prev,
    Next,
    ZoomOut,
    ZoomIn,
    RotLeft,
    RotRight,
    Play,
    Pause,
    Grid,
    Fullscreen,
    FrameToggle,
    Close,
    ChevronUp,
}

struct ActiveTextures {
    path: PathBuf,
    image: Arc<DecodedImage>,
    radar_texture: Option<TextureHandle>,
    current_frame: usize,
    last_frame_switch: Instant,
    anim_playing: bool,
}

impl ActiveTextures {
    fn frame_size_vec2(&self) -> Vec2 {
        self.image
            .frames
            .get(self.current_frame)
            .or_else(|| self.image.frames.first())
            .map(|f| vec2(f.width as f32, f.height as f32))
            .unwrap_or(vec2(1.0, 1.0))
    }
}

pub struct PicassoApp {
    engine: MediaEngine,
    source_folder: Option<PathBuf>,
    items: Vec<PathBuf>,
    current_index: Option<usize>,

    active: Option<ActiveTextures>,
    thumb_textures: HashMap<PathBuf, Option<TextureHandle>>,

    // Viewport state
    fit_mode: bool,
    zoom: f32,
    target_zoom: f32,
    pan: Vec2,
    target_pan: Vec2,
    pan_velocity: Vec2,
    rotation_steps: i32,
    flip_h: bool,

    // UI / Auto-hide state
    last_mouse_move: Instant,
    bottom_edge_hover_since: Option<Instant>,
    filmstrip_open: bool,
    pill_hovered: bool,
    pin_filmstrip: bool,
    filmstrip_scroll_x: f32,
    filmstrip_scroll_override: Option<f32>,
    pending_center_filmstrip: bool,
    show_info: bool,
    show_checkerboard: Option<bool>,
    slideshow_active: bool,
    slideshow_interval: Duration,
    last_slideshow_tick: Instant,
    borderless_mode: bool,
    is_fullscreen: bool,
    status_toast: Option<(String, Instant)>,
    last_canvas_size: Vec2,
    prefetch_pending: bool,
    active_paint_rects: Option<(Rect, Rect)>,
    pending_actions: Vec<WindowAction>,
    last_sent_title: String,
}

impl PicassoApp {
    pub fn new(ctx: &egui::Context, engine: MediaEngine, initial_arg: Option<PathBuf>) -> Self {
        Self::configure_style(ctx);

        let mut app = Self {
            engine,
            source_folder: None,
            items: Vec::new(),
            current_index: None,
            active: None,
            thumb_textures: HashMap::new(),
            fit_mode: true,
            zoom: 1.0,
            target_zoom: 1.0,
            pan: Vec2::ZERO,
            target_pan: Vec2::ZERO,
            pan_velocity: Vec2::ZERO,
            rotation_steps: 0,
            flip_h: false,
            last_mouse_move: Instant::now(),
            bottom_edge_hover_since: None,
            filmstrip_open: false,
            pill_hovered: false,
            pin_filmstrip: false,
            filmstrip_scroll_x: 0.0,
            filmstrip_scroll_override: None,
            pending_center_filmstrip: false,
            show_info: false,
            show_checkerboard: None,
            slideshow_active: false,
            slideshow_interval: Duration::from_secs(3),
            last_slideshow_tick: Instant::now(),
            borderless_mode: true,
            is_fullscreen: false,
            status_toast: None,
            last_canvas_size: vec2(1280.0, 800.0),
            prefetch_pending: false,
            active_paint_rects: None,
            pending_actions: Vec::new(),
            last_sent_title: String::new(),
        };

        if let Some(arg) = initial_arg {
            app.open_path(&arg);
        }

        app
    }

    pub fn take_actions(&mut self) -> Vec<WindowAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn handle_dropped_paths(&mut self, paths: Vec<PathBuf>) {
        if let Some(first) = paths.first() {
            self.open_path(first);
        }
    }

    pub fn is_borderless_layered(&self) -> bool {
        self.borderless_mode && !self.is_fullscreen
    }

    pub fn backdrop_color(&self) -> Color32 {
        if self.is_borderless_layered() {
            BG_BORDERLESS
        } else {
            BG_DARK
        }
    }

    pub fn photo_paint_params(&self, pixels_per_point: f32) -> Option<PhotoPaintParams<'_>> {
        let (view_rect, img_rect) = self.active_paint_rects?;
        let act = self.active.as_ref()?;
        let frame = act.image.frames.get(act.current_frame)?;
        Some(PhotoPaintParams {
            frame,
            view_rect_px: Rect::from_min_max(
                view_rect.min * pixels_per_point,
                view_rect.max * pixels_per_point,
            ),
            img_rect_px: Rect::from_min_max(
                img_rect.min * pixels_per_point,
                img_rect.max * pixels_per_point,
            ),
            rotation_steps: self.rotation_steps,
            flip_h: self.flip_h,
            has_transparency: act.image.has_transparency,
            checkerboard: self.effective_checkerboard(),
            pixels_per_point,
        })
    }

    fn configure_style(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = Color32::from_rgb(18, 21, 29);
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(24, 28, 38);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 35, 48);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(45, 53, 72);
        visuals.widgets.active.bg_fill = Color32::from_rgb(56, 189, 248);
        visuals.selection.bg_fill = ACCENT_CYAN;
        ctx.set_visuals(visuals);
    }

    pub fn open_path(&mut self, raw_path: &Path) {
        let path = std::fs::canonicalize(raw_path).unwrap_or_else(|_| raw_path.to_path_buf());
        if path.is_dir() {
            self.source_folder = Some(path.clone());
            self.items.clear();
            self.current_index = None;
            self.active = None;
            self.thumb_textures.clear();
            self.engine.clear_thumbs();
            self.engine.scan_folder_async(path, None);
            return;
        }

        if path.is_file() {
            // Open and decode ONLY the target file immediately with zero folder-scan delay;
            // scan sibling images in the background right after.
            let parent = path.parent().map(Path::to_path_buf);
            self.source_folder = parent.clone();
            self.items = vec![path.clone()];
            self.thumb_textures.clear();
            self.engine.clear_thumbs();
            self.select_index(0);
            if let Some(folder) = parent {
                self.engine.scan_folder_async(folder, Some(path));
            }
        }
    }

    fn poll_folder_scan(&mut self) {
        let Some(scan) = self.engine.take_folder_scan() else {
            return;
        };
        if self.source_folder.as_ref() != Some(&scan.folder) {
            return;
        }

        if scan.files.is_empty() {
            if let Some(target) = scan.target_file {
                self.items = vec![target];
                self.current_index = Some(0);
            } else {
                self.items.clear();
                self.current_index = None;
                self.active = None;
                self.toast("Bu klasörde desteklenen görsel bulunamadı");
            }
            return;
        }

        let current = self.current_path().cloned().or(scan.target_file);
        let mut files = scan.files;
        let idx = if let Some(cur) = current {
            if let Some(pos) = files.iter().position(|p| same_path(p, &cur)) {
                pos
            } else {
                files.insert(0, cur);
                0
            }
        } else {
            0
        };

        let needs_load = self.current_index.is_none();
        self.items = files;
        self.current_index = Some(idx);
        self.pending_center_filmstrip = true;
        if needs_load {
            self.select_index(idx);
        } else {
            self.prefetch_pending = true;
        }
    }

    fn refresh_folder(&mut self) {
        let current_path = self.current_path().cloned();
        let Some(folder) = self.source_folder.clone() else {
            return;
        };
        for p in &self.items {
            self.engine.invalidate_full(p);
        }
        self.active = None;
        self.thumb_textures.clear();
        self.engine.clear_thumbs();
        self.engine.scan_folder_async(folder, current_path);
        self.toast("Klasör yenileniyor...");
    }

    fn select_index(&mut self, idx: usize) {
        if self.items.is_empty() {
            self.current_index = None;
            return;
        }
        let clamped = idx.min(self.items.len() - 1);
        self.current_index = Some(clamped);
        self.fit_mode = true;
        self.pan = Vec2::ZERO;
        self.target_pan = Vec2::ZERO;
        self.pan_velocity = Vec2::ZERO;
        self.rotation_steps = 0;
        self.flip_h = false;
        self.show_checkerboard = None;
        self.pending_center_filmstrip = true;
        self.last_slideshow_tick = Instant::now();
        self.prefetch_pending = true;

        if let Some(active_path) = self.items.get(clamped) {
            let _ = self.engine.get_or_request_full(active_path);
        }
    }

    fn queue_neighbor_prefetch(&mut self) {
        if !self.prefetch_pending || self.items.len() <= 1 {
            return;
        }
        let Some(clamped) = self.current_index else {
            return;
        };
        // Wait until the active image is already displayed before prefetching neighbors
        let active_ready = self
            .current_path()
            .and_then(|p| self.active.as_ref().map(|a| same_path(&a.path, p)))
            .unwrap_or(false);
        if !active_ready {
            return;
        }

        self.prefetch_pending = false;
        let mut prefetch = Vec::new();
        for offset in [1isize, -1, 2, -2] {
            let n = self.items.len() as isize;
            let ni = ((clamped as isize + offset).rem_euclid(n)) as usize;
            if ni != clamped {
                prefetch.push(self.items[ni].clone());
            }
        }
        self.engine.prefetch(&prefetch);
    }

    fn step_image(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len() as isize;
        let cur = self.current_index.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(n) as usize;
        self.select_index(next);
    }

    fn current_path(&self) -> Option<&PathBuf> {
        self.current_index.and_then(|i| self.items.get(i))
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn pick_open_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Fotoğraf Aç")
            .add_filter("Tüm Desteklenen Görseller", SUPPORTED_EXTENSIONS);
        if let Some(folder) = &self.source_folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_path(&path);
        }
    }

    fn pick_open_folder(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("Klasör Aç");
        if let Some(folder) = &self.source_folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.open_path(&folder);
        }
    }

    fn reveal_in_explorer(&mut self) {
        let Some(path) = self.current_path() else {
            return;
        };
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer")
                .arg(format!("/select,{}", path.display()))
                .spawn();
            self.toast("Gezgin'de açıldı");
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.is_fullscreen = !self.is_fullscreen;
        self.pending_actions
            .push(WindowAction::SetFullscreen(self.is_fullscreen));
    }

    fn toggle_borderless(&mut self) {
        self.borderless_mode = !self.borderless_mode;
        self.pending_actions
            .push(WindowAction::SetBorderless(self.borderless_mode));
        if self.borderless_mode {
            self.toast("Çerçevesiz Picasa modu (Esc: çerçeve)");
        } else {
            self.toast("Çerçeveli pencere modu (Esc: çerçevesiz)");
        }
    }

    fn effective_image_size(&self) -> Option<Vec2> {
        let active = self.active.as_ref()?;
        let s = active.frame_size_vec2();
        if self.rotation_steps.rem_euclid(2) == 0 {
            Some(s)
        } else {
            Some(vec2(s.y, s.x))
        }
    }

    fn compute_fit_scale(&self, canvas_size: Vec2) -> f32 {
        let Some(img_size) = self.effective_image_size() else {
            return 1.0;
        };
        let pad = if self.is_fullscreen || self.borderless_mode {
            16.0
        } else {
            36.0
        };
        let avail_w = (canvas_size.x - pad).max(64.0);
        let avail_h = (canvas_size.y - pad).max(64.0);
        (avail_w / img_size.x.max(1.0)).min(avail_h / img_size.y.max(1.0))
    }

    fn zoom_at(&mut self, new_zoom: f32, anchor: Pos2, canvas_center: Pos2) {
        let fit_s = self.compute_fit_scale(self.last_canvas_size);
        let min_zoom = (fit_s * 0.25).min(0.05);
        let clamped = new_zoom.clamp(min_zoom, 32.0);
        let old_zoom = self.target_zoom.max(0.001);
        let rel = anchor - (canvas_center + self.target_pan);
        self.target_pan = anchor - canvas_center - rel * (clamped / old_zoom);
        self.target_zoom = clamped;
        self.fit_mode = false;
        self.pan_velocity = Vec2::ZERO;
    }

    fn toggle_fit_or_actual(&mut self, anchor: Pos2, canvas_center: Pos2) {
        let fit_s = self.compute_fit_scale(self.last_canvas_size);
        if self.fit_mode || (self.target_zoom - 1.0).abs() > 0.08 && (self.target_zoom - fit_s).abs() < 0.08 {
            if (fit_s - 1.0).abs() < 0.02 {
                self.zoom_at(2.0, anchor, canvas_center);
            } else {
                self.zoom_at(1.0, anchor, canvas_center);
            }
        } else {
            self.fit_mode = true;
            self.target_zoom = fit_s;
            self.target_pan = Vec2::ZERO;
            self.pan_velocity = Vec2::ZERO;
        }
    }

    fn reset_fit(&mut self) {
        let fit_s = self.compute_fit_scale(self.last_canvas_size);
        self.fit_mode = true;
        self.target_zoom = fit_s;
        self.target_pan = Vec2::ZERO;
        self.pan_velocity = Vec2::ZERO;
    }

    fn clamp_pan(&mut self, canvas_size: Vec2) {
        let Some(img_size) = self.effective_image_size() else {
            self.pan = Vec2::ZERO;
            self.target_pan = Vec2::ZERO;
            return;
        };
        let scaled = img_size * self.zoom;
        let margin = 72.0;
        let max_x = ((scaled.x - canvas_size.x) * 0.5 + margin).max(0.0);
        let max_y = ((scaled.y - canvas_size.y) * 0.5 + margin).max(0.0);
        self.pan.x = self.pan.x.clamp(-max_x, max_x);
        self.pan.y = self.pan.y.clamp(-max_y, max_y);
        self.target_pan.x = self.target_pan.x.clamp(-max_x, max_x);
        self.target_pan.y = self.target_pan.y.clamp(-max_y, max_y);
    }

    fn sync_active_texture(&mut self, ctx: &egui::Context) {
        let Some(path) = self.current_path().cloned() else {
            self.active = None;
            return;
        };

        let (same_file, old_tex_w) = match &self.active {
            Some(act) => (same_path(&act.path, &path), act.frame_size_vec2().x),
            None => (false, 1.0),
        };

        if let FullImageState::Ready(decoded) = self.engine.get_or_request_full(&path) {
            if same_file
                && let Some(act) = &self.active
                && Arc::ptr_eq(&act.image, &decoded)
            {
                return;
            }

            let radar_texture = decoded
                .frames
                .first()
                .and_then(|f| f.radar_image.as_ref())
                .map(|ci| {
                    ctx.load_texture(
                        format!("picasso_radar_{}", path.display()),
                        ci.clone(),
                        TextureOptions::LINEAR,
                    )
                });
            let new_tex_w = decoded
                .frames
                .first()
                .map(|f| f.width as f32)
                .unwrap_or(1.0);

            self.active = Some(ActiveTextures {
                path,
                image: decoded,
                radar_texture,
                current_frame: 0,
                last_frame_switch: Instant::now(),
                anim_playing: true,
            });

            if same_file && !self.fit_mode {
                let ratio = (old_tex_w / new_tex_w.max(1.0)).max(0.01);
                self.zoom *= ratio;
                self.target_zoom *= ratio;
            } else {
                let fit_s = self.compute_fit_scale(self.last_canvas_size);
                self.fit_mode = true;
                self.zoom = fit_s;
                self.target_zoom = fit_s;
                self.pan = Vec2::ZERO;
                self.target_pan = Vec2::ZERO;
                self.pan_velocity = Vec2::ZERO;
            }
        } else if !same_file {
            self.active = None;
        }
    }

    fn update_animation_and_slideshow(&mut self, ctx: &egui::Context) {
        if let Some(act) = &mut self.active
            && act.image.frames.len() > 1
            && act.anim_playing
        {
            let frame_count = act.image.frames.len();
            let delay = act.image.frames[act.current_frame].delay;
            let elapsed = act.last_frame_switch.elapsed();
            if elapsed >= delay {
                act.current_frame = (act.current_frame + 1) % frame_count;
                act.last_frame_switch = Instant::now();
            }
            let remaining = act.image.frames[act.current_frame]
                .delay
                .saturating_sub(act.last_frame_switch.elapsed());
            ctx.request_repaint_after(remaining.max(Duration::from_millis(12)));
        }

        if self.slideshow_active && self.items.len() > 1 {
            if self.last_slideshow_tick.elapsed() >= self.slideshow_interval {
                self.step_image(1);
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let mut dropped_path: Option<PathBuf> = None;
        ctx.input(|i| {
            if let Some(file) = i.raw.dropped_files.first() {
                dropped_path = Some(file.path().to_path_buf());
            }
        });
        if let Some(p) = dropped_path {
            self.open_path(&p);
        }

        let pointer_moved = ctx.input(|i| i.pointer.delta().length_sq() > 0.25);
        if pointer_moved {
            self.last_mouse_move = Instant::now();
        }

        ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let shift = i.modifiers.shift;

            if ctrl && shift && i.key_pressed(Key::O) {
                // handled below outside closure
            }

            if i.pointer.button_pressed(PointerButton::Extra1) {
                // Mouse back button -> prev
            }

            let _ = (ctrl, shift);
        });

        let (
            open_file,
            open_folder,
            reveal,
            copy_path,
            close_win,
            refresh,
            prev,
            next,
            first,
            last,
            zoom_in,
            zoom_out,
            fit,
            actual,
            rot_l,
            rot_r,
            flip_h,
            toggle_info,
            toggle_pin,
            toggle_slide,
            toggle_check,
            toggle_fs,
            esc,
            toggle_anim,
        ) = ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let shift = i.modifiers.shift;
            (
                ctrl && !shift && i.key_pressed(Key::O),
                ctrl && shift && i.key_pressed(Key::O),
                ctrl && i.key_pressed(Key::E),
                ctrl && i.key_pressed(Key::C),
                ctrl && i.key_pressed(Key::W),
                i.key_pressed(Key::F5),
                i.key_pressed(Key::ArrowLeft)
                    || i.key_pressed(Key::A)
                    || i.key_pressed(Key::PageUp)
                    || i.key_pressed(Key::Backspace)
                    || i.pointer.button_pressed(PointerButton::Extra1),
                i.key_pressed(Key::ArrowRight)
                    || i.key_pressed(Key::D)
                    || i.key_pressed(Key::PageDown)
                    || i.key_pressed(Key::Space)
                    || i.pointer.button_pressed(PointerButton::Extra2),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                i.key_pressed(Key::Minus),
                i.key_pressed(Key::Num0) || i.key_pressed(Key::F),
                i.key_pressed(Key::Num1),
                i.key_pressed(Key::OpenBracket) || i.key_pressed(Key::Q),
                i.key_pressed(Key::CloseBracket) || i.key_pressed(Key::E) && !ctrl,
                i.key_pressed(Key::H),
                i.key_pressed(Key::I),
                i.key_pressed(Key::B),
                i.key_pressed(Key::S),
                i.key_pressed(Key::T),
                i.key_pressed(Key::F11) || (i.modifiers.alt && i.key_pressed(Key::Enter)),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::P),
            )
        });

        if close_win {
            self.pending_actions.push(WindowAction::Close);
            return;
        }
        if open_file {
            self.pick_open_file();
        }
        if open_folder {
            self.pick_open_folder();
        }
        if reveal {
            self.reveal_in_explorer();
        }
        if copy_path && let Some(p) = self.current_path() {
            ctx.copy_text(p.display().to_string());
            self.toast("Dosya yolu kopyalandı");
        }
        if refresh {
            self.refresh_folder();
        }
        if prev {
            self.step_image(-1);
        }
        if next {
            self.step_image(1);
        }
        if first && !self.items.is_empty() {
            self.select_index(0);
        }
        if last && !self.items.is_empty() {
            self.select_index(self.items.len() - 1);
        }
        if zoom_in {
            let center = Pos2::new(self.last_canvas_size.x * 0.5, self.last_canvas_size.y * 0.5);
            self.zoom_at(self.target_zoom * 1.25, center, center);
        }
        if zoom_out {
            let center = Pos2::new(self.last_canvas_size.x * 0.5, self.last_canvas_size.y * 0.5);
            self.zoom_at(self.target_zoom / 1.25, center, center);
        }
        if fit {
            self.reset_fit();
        }
        if actual {
            let center = Pos2::new(self.last_canvas_size.x * 0.5, self.last_canvas_size.y * 0.5);
            self.zoom_at(1.0, center, center);
        }
        if rot_l {
            self.rotation_steps = (self.rotation_steps - 1).rem_euclid(4);
            if self.fit_mode {
                self.reset_fit();
            }
        }
        if rot_r {
            self.rotation_steps = (self.rotation_steps + 1).rem_euclid(4);
            if self.fit_mode {
                self.reset_fit();
            }
        }
        if flip_h {
            self.flip_h = !self.flip_h;
        }
        if toggle_info {
            self.show_info = !self.show_info;
        }
        if toggle_pin {
            self.pin_filmstrip = !self.pin_filmstrip;
        }
        if toggle_slide {
            self.slideshow_active = !self.slideshow_active;
            self.last_slideshow_tick = Instant::now();
            self.toast(if self.slideshow_active {
                "Slayt gösterisi başlatıldı"
            } else {
                "Slayt gösterisi durduruldu"
            });
        }
        if toggle_check {
            let cur = self.effective_checkerboard();
            self.show_checkerboard = Some(!cur);
        }
        if toggle_fs {
            self.toggle_fullscreen();
        }
        if toggle_anim
            && let Some(act) = &mut self.active
            && act.image.frames.len() > 1
        {
            act.anim_playing = !act.anim_playing;
        }
        if esc {
            if self.is_fullscreen {
                self.toggle_fullscreen();
            } else if self.show_info {
                self.show_info = false;
            } else {
                self.toggle_borderless();
            }
        }
    }

    fn effective_checkerboard(&self) -> bool {
        if let Some(v) = self.show_checkerboard {
            return v;
        }
        self.active
            .as_ref()
            .is_some_and(|a| a.image.has_transparency)
    }

    fn update_window_title(&mut self) {
        let title = if let Some(path) = self.current_path() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Picasso");
            let idx = self.current_index.unwrap_or(0) + 1;
            let total = self.items.len();
            format!("{name} ({idx}/{total}) — Picasso")
        } else {
            "Picasso — Modern Picasa Photo Viewer".to_string()
        };
        if title != self.last_sent_title {
            self.last_sent_title = title.clone();
            self.pending_actions.push(WindowAction::SetTitle(title));
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.active_paint_rects = None;
        self.handle_shortcuts(&ctx);
        self.poll_folder_scan();
        self.sync_active_texture(&ctx);
        self.queue_neighbor_prefetch();
        self.update_animation_and_slideshow(&ctx);
        self.update_window_title();

        let full_rect = ui.max_rect();
        self.last_canvas_size = full_rect.size();

        let pointer_pos = ctx.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));

        // Bottom filmstrip triggers ONLY on the very bottom 18px edge (with brief dwell),
        // strictly below the floating control pill so buttons never jump out from under the cursor.
        let in_open_strip = self.filmstrip_open
            && pointer_pos.is_some_and(|p| {
                p.y >= full_rect.bottom() - FILMSTRIP_HEIGHT - 8.0 && full_rect.contains(p)
            });
        let at_bottom_edge = pointer_pos.is_some_and(|p| {
            p.y >= full_rect.bottom() - FILMSTRIP_EDGE_TRIGGER
                && full_rect.contains(p)
                && !self.pill_hovered
        });
        if at_bottom_edge {
            let since = self.bottom_edge_hover_since.get_or_insert_with(Instant::now);
            if since.elapsed() < Duration::from_millis(FILMSTRIP_DWELL_MS) {
                ctx.request_repaint_after(Duration::from_millis(35));
            }
        } else {
            self.bottom_edge_hover_since = None;
        }
        let edge_triggered = self
            .bottom_edge_hover_since
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(FILMSTRIP_DWELL_MS));

        let want_filmstrip =
            !self.items.is_empty() && (self.pin_filmstrip || in_open_strip || edge_triggered);
        self.filmstrip_open = want_filmstrip;

        let filmstrip_t = ctx.animate_bool_responsive(Id::unique("filmstrip_visible"), want_filmstrip);

        let ui_recently_active = self.last_mouse_move.elapsed() < Duration::from_millis(2600)
            || want_filmstrip
            || self.pill_hovered
            || self.show_info;
        let chrome_t = ctx.animate_bool_responsive(Id::unique("chrome_visible"), ui_recently_active);

        // Background canvas (uses clear_color so borderless mode keeps Picasa darkened transparency)
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if self.items.is_empty() {
                    self.draw_welcome_screen(ui, full_rect);
                    return;
                }

                // Draw main photo canvas & handle zoom/pan
                let filmstrip_occupied = filmstrip_t * FILMSTRIP_HEIGHT;
                let info_occupied = if self.show_info { 290.0 } else { 0.0 };
                let view_rect = Rect::from_min_max(
                    full_rect.min,
                    pos2(
                        (full_rect.max.x - info_occupied).max(full_rect.min.x + 200.0),
                        (full_rect.max.y - filmstrip_occupied).max(full_rect.min.y + 120.0),
                    ),
                );
                self.last_canvas_size = view_rect.size();

                self.draw_photo_canvas(ui, view_rect, pointer_pos, filmstrip_occupied);

                // Top floating header bar
                if chrome_t > 0.02 {
                    self.draw_top_bar(ui, full_rect, info_occupied, chrome_t);
                }

                // Zoom radar mini-map (classic Picasa!)
                self.draw_zoom_radar(ui, view_rect);

                // Floating Picasa action pill above filmstrip (with safe margin above bottom trigger)
                if chrome_t > 0.02 || want_filmstrip {
                    let pill_alpha = chrome_t.max(filmstrip_t);
                    self.draw_floating_pill(
                        ui,
                        full_rect,
                        info_occupied,
                        filmstrip_occupied,
                        pill_alpha,
                    );
                } else {
                    self.pill_hovered = false;
                }

                // Subtle bottom-edge handle when filmstrip is closed
                if !want_filmstrip && filmstrip_t < 0.05 && chrome_t > 0.05 {
                    self.draw_filmstrip_handle(ui, full_rect, info_occupied, chrome_t);
                }

                // Auto-hide bottom filmstrip
                if filmstrip_t > 0.01 {
                    self.draw_filmstrip(ui, full_rect, filmstrip_t);
                }

                // Right EXIF / Info Drawer
                if self.show_info {
                    self.draw_info_drawer(ui, full_rect, filmstrip_occupied);
                }

                // Status toast
                self.draw_toast(ui, view_rect);
            });
    }
}

impl PicassoApp {
    fn draw_welcome_screen(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter();
        if !self.borderless_mode {
            painter.rect_filled(rect, 0.0, BG_DARK);
        }

        if self.borderless_mode && !self.is_fullscreen {
            let ctx = ui.ctx().clone();
            egui::Area::new(Id::unique("welcome_window_controls"))
                .order(Order::Foreground)
                .anchor(egui::Align2::RIGHT_TOP, vec2(-14.0, 12.0))
                .show(&ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
                        if icon_btn(
                            ui,
                            PillIcon::FrameToggle,
                            "Çerçeveli Pencereye Geç (Esc)",
                            false,
                            1.0,
                            SURFACE_GLASS,
                        )
                        .clicked()
                        {
                            self.toggle_borderless();
                        }
                        if icon_btn(
                            ui,
                            PillIcon::Close,
                            "Kapat (Ctrl+W)",
                            false,
                            1.0,
                            Color32::from_rgba_unmultiplied(185, 45, 55, 220),
                        )
                        .clicked()
                        {
                            self.pending_actions.push(WindowAction::Close);
                        }
                    });
                });
        }

        let center = rect.center();
        let card_size = vec2(540.0_f32.min(rect.width() - 32.0), 370.0);
        let card_rect = Rect::from_center_size(center, card_size);

        painter.rect_filled(card_rect, CornerRadius::same(16), SURFACE_GLASS);
        painter.rect_stroke(
            card_rect,
            CornerRadius::same(16),
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

        let child_rect = card_rect.shrink(28.0);
        let mut child_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(child_rect)
                .layout(Layout::top_down(Align::Center)),
        );

        child_ui.add_space(6.0);
        child_ui.label(
            RichText::new("PICASSO")
                .font(FontId::proportional(28.0))
                .strong()
                .color(ACCENT_CYAN),
        );
        child_ui.add_space(4.0);
        child_ui.label(
            RichText::new("Modern Picasa Photo Viewer • Hızlı, Akıcı, Yeni Nesil")
                .size(13.5)
                .color(TEXT_MUTED),
        );
        child_ui.add_space(22.0);

        child_ui.horizontal(|ui| {
            let total_w = 292.0;
            ui.add_space(((ui.available_width() - total_w) * 0.5).max(0.0));
            if ui
                .add_sized(
                    [140.0, 38.0],
                    egui::Button::new(RichText::new("Fotoğraf Aç").strong().color(Color32::BLACK))
                        .fill(ACCENT_CYAN)
                        .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                self.pick_open_file();
            }
            ui.add_space(12.0);
            if ui
                .add_sized(
                    [140.0, 38.0],
                    egui::Button::new(RichText::new("Klasör Aç").color(TEXT_PRIMARY))
                        .fill(Color32::from_rgb(34, 40, 54))
                        .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                self.pick_open_folder();
            }
        });

        child_ui.add_space(20.0);
        child_ui.label(
            RichText::new("Herhangi bir fotoğrafı veya klasörü pencereye sürükleyip bırakabilirsiniz")
                .size(12.5)
                .color(TEXT_MUTED),
        );
        child_ui.add_space(20.0);

        let formats = [
            "HEIC", "AVIF", "JXL", "WEBP", "RAW / DNG", "SVG", "GIF", "EXR", "PNG", "JPEG",
        ];
        child_ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for fmt in formats {
                egui::Frame::NONE
                    .fill(Color32::from_rgb(28, 33, 45))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.label(RichText::new(fmt).size(11.0).color(ACCENT_CYAN));
                    });
            }
        });

        child_ui.add_space(18.0);
        child_ui.label(
            RichText::new(
                "Tekerlek: İmlece Zoom  •  Sürükle: Hızlı Pan  •  Esc: Çerçeve  •  Alt Kenar: Şerit",
            )
            .size(11.5)
            .color(Color32::from_rgb(120, 134, 156)),
        );
    }

    fn draw_photo_canvas(
        &mut self,
        ui: &mut Ui,
        view_rect: Rect,
        pointer_pos: Option<Pos2>,
        filmstrip_occupied: f32,
    ) {
        let ctx = ui.ctx().clone();
        let response = ui.interact(
            view_rect,
            Id::unique("picasso_canvas"),
            Sense::click_and_drag(),
        );

        let fit_s = self.compute_fit_scale(view_rect.size());
        if self.fit_mode {
            self.target_zoom = fit_s;
            self.target_pan = Vec2::ZERO;
        }

        // Smooth interpolation for wheel zoom & fit transitions
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        let lerp_t = 1.0 - (-22.0 * dt).exp();

        // Check pointer wheel & pinch zoom when hovering canvas (not occluded by foreground UI)
        let pointer_in_filmstrip = pointer_pos
            .is_some_and(|p| filmstrip_occupied > 2.0 && p.y >= ui.max_rect().bottom() - filmstrip_occupied);
        let pointer_in_canvas = response.hovered() && !pointer_in_filmstrip;

        if pointer_in_canvas {
            let (scroll_y, pinch_zoom) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if (pinch_zoom - 1.0).abs() > 0.001 {
                let anchor = pointer_pos.unwrap_or(view_rect.center());
                self.zoom_at(
                    self.target_zoom * pinch_zoom.clamp(0.5, 2.0),
                    anchor,
                    view_rect.center(),
                );
                self.last_mouse_move = Instant::now();
            } else if scroll_y.abs() > 0.1 {
                let factor = (1.0022_f32).powf(scroll_y).clamp(0.65, 1.55);
                let anchor = pointer_pos.unwrap_or(view_rect.center());
                self.zoom_at(self.target_zoom * factor, anchor, view_rect.center());
                self.last_mouse_move = Instant::now();
            }
        }

        // Fast 1:1 click-and-drag pan
        if response.dragged_by(PointerButton::Primary) {
            let delta = response.drag_delta();
            if delta.length_sq() > 0.0 {
                self.pan += delta;
                self.target_pan = self.pan;
                self.pan_velocity = delta / dt.max(0.008);
                self.fit_mode = false;
                self.clamp_pan(view_rect.size());
            }
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if response.hovered() && !self.fit_mode && self.zoom > fit_s * 1.02 {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }

        if response.drag_stopped_by(PointerButton::Primary) {
            // Subtle inertia clamp
            let speed = self.pan_velocity.length();
            if speed < 140.0 {
                self.pan_velocity = Vec2::ZERO;
            } else if speed > 2400.0 {
                self.pan_velocity = self.pan_velocity.normalized() * 2400.0;
            }
        }

        // Double click or middle click toggles Fit <-> 100% (1:1)
        if response.double_clicked() || response.clicked_by(PointerButton::Middle) {
            let anchor = pointer_pos.unwrap_or(view_rect.center());
            self.toggle_fit_or_actual(anchor, view_rect.center());
        }

        // Apply inertia glide when not dragging
        if !response.dragged_by(PointerButton::Primary) && self.pan_velocity.length_sq() > 4.0 {
            self.target_pan += self.pan_velocity * dt;
            self.pan = self.target_pan;
            self.pan_velocity *= (-10.0 * dt).exp();
            self.clamp_pan(view_rect.size());
            ctx.request_repaint();
        }

        // Smooth zoom & pan convergence
        if (self.zoom - self.target_zoom).abs() > 0.0005
            || (self.pan - self.target_pan).length_sq() > 0.1
        {
            self.zoom += (self.target_zoom - self.zoom) * lerp_t;
            self.pan += (self.target_pan - self.pan) * lerp_t;
            self.clamp_pan(view_rect.size());
            ctx.request_repaint();
        } else {
            self.zoom = self.target_zoom;
            self.pan = self.target_pan;
        }

        let painter = ui.painter_at(view_rect);

        // Draw photo or loading/error state
        let Some(path) = self.current_path().cloned() else {
            return;
        };

        if let Some(act) = &self.active
            && same_path(&act.path, &path)
        {
            let tex_size = act.frame_size_vec2();
            let eff_size = if self.rotation_steps.rem_euclid(2) == 0 {
                tex_size
            } else {
                vec2(tex_size.y, tex_size.x)
            };

            let display_size = eff_size * self.zoom;
            let img_center = view_rect.center() + self.pan;
            let img_rect = Rect::from_center_size(img_center, display_size);
            self.active_paint_rects = Some((view_rect, img_rect));
            return;
        }

        // Loading or Error indicator
        match self.engine.get_or_request_full(&path) {
            FullImageState::Loading => {
                // If we already have a thumbnail for this file, show a blurred-feel crisp preview while full-res decodes!
                if let Some(Some(thumb_tex)) = self.thumb_textures.get(&path) {
                    let ts = thumb_tex.size_vec2();
                    let pad = 48.0;
                    let scale = ((view_rect.width() - pad) / ts.x.max(1.0))
                        .min((view_rect.height() - pad) / ts.y.max(1.0));
                    let preview_rect = Rect::from_center_size(view_rect.center(), ts * scale);
                    let mut mesh = Mesh::with_texture(thumb_tex.id());
                    mesh.add_rect_with_uv(
                        preview_rect,
                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 190),
                    );
                    painter.add(mesh);
                }

                let pill = Rect::from_center_size(view_rect.center(), vec2(170.0, 38.0));
                painter.rect_filled(pill, CornerRadius::same(19), SURFACE_PILL);
                painter.rect_stroke(
                    pill,
                    CornerRadius::same(19),
                    Stroke::new(1.0, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    pill.center(),
                    egui::Align2::CENTER_CENTER,
                    "Yükleniyor...",
                    FontId::proportional(13.5),
                    TEXT_PRIMARY,
                );
                ctx.request_repaint_after(Duration::from_millis(40));
            }
            FullImageState::Error(err) => {
                let box_rect = Rect::from_center_size(view_rect.center(), vec2(420.0, 110.0));
                painter.rect_filled(box_rect, CornerRadius::same(12), SURFACE_GLASS);
                painter.rect_stroke(
                    box_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.0, Color32::from_rgb(239, 68, 68)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    pos2(box_rect.center().x, box_rect.top() + 34.0),
                    egui::Align2::CENTER_CENTER,
                    "Görsel açılamadı",
                    FontId::proportional(15.0),
                    Color32::from_rgb(248, 113, 113),
                );
                painter.text(
                    pos2(box_rect.center().x, box_rect.top() + 68.0),
                    egui::Align2::CENTER_CENTER,
                    truncate_str(&err, 56),
                    FontId::proportional(12.0),
                    TEXT_MUTED,
                );
            }
            FullImageState::Ready(_) => {
                ctx.request_repaint();
            }
        }
    }

    fn draw_top_bar(&mut self, ui: &mut Ui, full_rect: Rect, info_occupied: f32, alpha: f32) {
        let bar_rect = Rect::from_min_max(
            pos2(full_rect.min.x + 14.0, full_rect.min.y + 10.0),
            pos2(
                (full_rect.max.x - info_occupied - 14.0).max(full_rect.min.x + 260.0),
                full_rect.min.y + 48.0,
            ),
        );

        let a = (alpha * 225.0) as u8;
        let bg = Color32::from_rgba_unmultiplied(18, 21, 29, a);
        let stroke_col = Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 26.0) as u8);

        let area_resp = egui::Area::new(Id::unique("top_bar"))
            .order(Order::Foreground)
            .fixed_pos(bar_rect.min)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(bg)
                    .stroke(Stroke::new(1.0, stroke_col))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_width((bar_rect.width() - 24.0).max(160.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("PICASSO")
                                    .size(11.5)
                                    .strong()
                                    .color(ACCENT_CYAN.gamma_multiply(alpha)),
                            );
                            ui.separator();

                            if let Some(path) = self.current_path() {
                                let name = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("Fotoğraf");
                                ui.label(
                                    RichText::new(truncate_str(name, 46))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY.gamma_multiply(alpha)),
                                );

                                if let Some(act) = &self.active {
                                    ui.add_space(4.0);
                                    egui::Frame::NONE
                                        .fill(ACCENT_CYAN_SOFT.gamma_multiply(alpha))
                                        .corner_radius(CornerRadius::same(5))
                                        .inner_margin(Margin::symmetric(6, 2))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(&act.image.format)
                                                    .size(10.5)
                                                    .strong()
                                                    .color(ACCENT_CYAN.gamma_multiply(alpha)),
                                            );
                                        });
                                    ui.label(
                                        RichText::new(format!(
                                            "{}×{}",
                                            act.image.original_width, act.image.original_height
                                        ))
                                        .size(12.0)
                                        .color(TEXT_MUTED.gamma_multiply(alpha)),
                                    );
                                    if act.image.frames.len() > 1 {
                                        ui.label(
                                            RichText::new(format!(
                                                "• {} kare",
                                                act.image.frames.len()
                                            ))
                                            .size(11.5)
                                            .color(ACCENT_CYAN.gamma_multiply(alpha)),
                                        );
                                    }
                                }
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if self.borderless_mode
                                    && !self.is_fullscreen
                                    && icon_btn(
                                        ui,
                                        PillIcon::Close,
                                        "Kapat (Ctrl+W)",
                                        false,
                                        alpha,
                                        Color32::from_rgba_unmultiplied(
                                            180,
                                            48,
                                            58,
                                            (alpha * 220.0) as u8,
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.pending_actions.push(WindowAction::Close);
                                }

                                if !self.is_fullscreen
                                    && icon_btn(
                                        ui,
                                        PillIcon::FrameToggle,
                                        if self.borderless_mode {
                                            "Çerçeveli Pencereye Geç (Esc)"
                                        } else {
                                            "Çerçevesiz Picasa Görünümü (Esc)"
                                        },
                                        false,
                                        alpha,
                                        Color32::from_rgba_unmultiplied(
                                            38,
                                            44,
                                            58,
                                            (alpha * 220.0) as u8,
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.toggle_borderless();
                                }

                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Klasör")
                                                .size(11.5)
                                                .color(TEXT_PRIMARY.gamma_multiply(alpha)),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(
                                            38,
                                            44,
                                            58,
                                            (alpha * 220.0) as u8,
                                        ))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .on_hover_text("Klasör Aç (Ctrl+Shift+O)")
                                    .clicked()
                                {
                                    self.pick_open_folder();
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Aç")
                                                .size(11.5)
                                                .color(TEXT_PRIMARY.gamma_multiply(alpha)),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(
                                            38,
                                            44,
                                            58,
                                            (alpha * 220.0) as u8,
                                        ))
                                        .corner_radius(CornerRadius::same(6)),
                                    )
                                    .on_hover_text("Fotoğraf Aç (Ctrl+O)")
                                    .clicked()
                                {
                                    self.pick_open_file();
                                }

                                let idx = self.current_index.unwrap_or(0) + 1;
                                let total = self.items.len();
                                let zoom_pct = (self.zoom * 100.0).round() as i32;
                                ui.label(
                                    RichText::new(format!("{idx} / {total}  •  %{zoom_pct}"))
                                        .size(12.0)
                                        .color(TEXT_MUTED.gamma_multiply(alpha)),
                                );
                            });
                        });
                    });
            });

        if area_resp.response.hovered() || area_resp.response.contains_pointer() {
            self.last_mouse_move = Instant::now();
        }
    }

    fn draw_floating_pill(
        &mut self,
        ui: &mut Ui,
        full_rect: Rect,
        info_occupied: f32,
        filmstrip_occupied: f32,
        alpha: f32,
    ) {
        let center_x = (full_rect.min.x + full_rect.max.x - info_occupied) * 0.5;
        let bottom_y = if filmstrip_occupied > 2.0 {
            full_rect.max.y - filmstrip_occupied - 12.0
        } else {
            full_rect.max.y - 36.0
        };

        let bg = Color32::from_rgba_unmultiplied(20, 24, 34, (alpha * 235.0) as u8);
        let stroke = Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 30.0) as u8);

        let area_resp = egui::Area::new(Id::unique("floating_pill"))
            .order(Order::Foreground)
            .anchor(
                egui::Align2::CENTER_BOTTOM,
                vec2(center_x - full_rect.center().x, bottom_y - full_rect.max.y),
            )
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(bg)
                    .stroke(Stroke::new(1.0, stroke))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 0.0);

                            if pill_icon_btn(ui, PillIcon::Prev, "Önceki (Sol Ok)", false, alpha)
                                .clicked()
                            {
                                self.step_image(-1);
                            }
                            if pill_icon_btn(ui, PillIcon::Next, "Sonraki (Sağ Ok)", false, alpha)
                                .clicked()
                            {
                                self.step_image(1);
                            }

                            ui.separator();

                            if pill_icon_btn(ui, PillIcon::ZoomOut, "Uzaklaştır (-)", false, alpha)
                                .clicked()
                            {
                                let c = pos2(
                                    self.last_canvas_size.x * 0.5,
                                    self.last_canvas_size.y * 0.5,
                                );
                                self.zoom_at(self.target_zoom / 1.25, c, c);
                            }

                            let zoom_label = if self.fit_mode {
                                "Sığdır".to_string()
                            } else {
                                format!("%{}", (self.zoom * 100.0).round() as i32)
                            };
                            if pill_btn(
                                ui,
                                &zoom_label,
                                "Sığdır / %100 (Çift Tık veya 1 / 0)",
                                !self.fit_mode,
                                alpha,
                            )
                            .clicked()
                            {
                                let c = pos2(
                                    self.last_canvas_size.x * 0.5,
                                    self.last_canvas_size.y * 0.5,
                                );
                                self.toggle_fit_or_actual(c, c);
                            }

                            if pill_icon_btn(ui, PillIcon::ZoomIn, "Yakınlaştır (+)", false, alpha)
                                .clicked()
                            {
                                let c = pos2(
                                    self.last_canvas_size.x * 0.5,
                                    self.last_canvas_size.y * 0.5,
                                );
                                self.zoom_at(self.target_zoom * 1.25, c, c);
                            }

                            ui.separator();

                            if pill_icon_btn(ui, PillIcon::RotLeft, "Sola Döndür ([)", false, alpha)
                                .clicked()
                            {
                                self.rotation_steps = (self.rotation_steps - 1).rem_euclid(4);
                                if self.fit_mode {
                                    self.reset_fit();
                                }
                            }
                            if pill_icon_btn(
                                ui,
                                PillIcon::RotRight,
                                "Sağa Döndür (])",
                                false,
                                alpha,
                            )
                            .clicked()
                            {
                                self.rotation_steps = (self.rotation_steps + 1).rem_euclid(4);
                                if self.fit_mode {
                                    self.reset_fit();
                                }
                            }

                            ui.separator();

                            if pill_icon_btn(
                                ui,
                                if self.slideshow_active {
                                    PillIcon::Pause
                                } else {
                                    PillIcon::Play
                                },
                                "Slayt Gösterisi (S)",
                                self.slideshow_active,
                                alpha,
                            )
                            .clicked()
                            {
                                self.slideshow_active = !self.slideshow_active;
                                self.last_slideshow_tick = Instant::now();
                            }

                            if pill_icon_btn(
                                ui,
                                PillIcon::Grid,
                                "Şeffaf Dama Arka Plan (T)",
                                self.effective_checkerboard(),
                                alpha,
                            )
                            .clicked()
                            {
                                let cur = self.effective_checkerboard();
                                self.show_checkerboard = Some(!cur);
                            }

                            if pill_btn(
                                ui,
                                "i",
                                "Fotoğraf & EXIF Bilgisi (I)",
                                self.show_info,
                                alpha,
                            )
                            .clicked()
                            {
                                self.show_info = !self.show_info;
                            }

                            if pill_btn(
                                ui,
                                "Şerit",
                                "Alt Film Şeridini Sabitle (B)",
                                self.pin_filmstrip,
                                alpha,
                            )
                            .clicked()
                            {
                                self.pin_filmstrip = !self.pin_filmstrip;
                            }

                            if pill_icon_btn(
                                ui,
                                PillIcon::Fullscreen,
                                "Tam Ekran (F11)",
                                self.is_fullscreen,
                                alpha,
                            )
                            .clicked()
                            {
                                self.toggle_fullscreen();
                            }
                        });
                    });
            });

        let pill_rect = area_resp.response.rect;
        let pointer_in_pill = ui.ctx().input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|p| pill_rect.expand(4.0).contains(p))
        });
        self.pill_hovered = area_resp.response.hovered()
            || area_resp.response.contains_pointer()
            || pointer_in_pill;
        if self.pill_hovered {
            self.last_mouse_move = Instant::now();
        }
    }

    fn draw_filmstrip_handle(
        &mut self,
        ui: &mut Ui,
        full_rect: Rect,
        info_occupied: f32,
        alpha: f32,
    ) {
        let center_x = (full_rect.min.x + full_rect.max.x - info_occupied) * 0.5;
        let handle_resp = egui::Area::new(Id::unique("filmstrip_handle"))
            .order(Order::Foreground)
            .anchor(
                egui::Align2::CENTER_BOTTOM,
                vec2(center_x - full_rect.center().x, -3.0),
            )
            .show(ui.ctx(), |ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(104.0, 22.0), Sense::click());
                let fill = Color32::from_rgba_unmultiplied(18, 22, 32, (alpha * 205.0) as u8);
                let stroke_col = Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 24.0) as u8);
                let fg = if resp.hovered() {
                    TEXT_PRIMARY.gamma_multiply(alpha)
                } else {
                    TEXT_MUTED.gamma_multiply(alpha)
                };
                let painter = ui.painter();
                painter.rect_filled(rect, CornerRadius::same(7), fill);
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(7),
                    Stroke::new(1.0, stroke_col),
                    egui::StrokeKind::Inside,
                );
                draw_icon_glyph(
                    painter,
                    Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(10.0, 10.0)),
                    PillIcon::ChevronUp,
                    fg,
                );
                painter.text(
                    pos2(rect.left() + 24.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Film Şeridi",
                    FontId::proportional(10.5),
                    fg,
                );
                resp.on_hover_text("Alt film şeridini aç (B)")
            });

        if handle_resp.inner.clicked() {
            self.filmstrip_open = true;
            self.pin_filmstrip = true;
            self.last_mouse_move = Instant::now();
        }
    }

    fn draw_zoom_radar(&mut self, ui: &mut Ui, view_rect: Rect) {
        let fit_s = self.compute_fit_scale(view_rect.size());
        if self.fit_mode || self.zoom <= fit_s * 1.06 {
            return;
        }
        let (tex_id, tex_size) = {
            let Some(act) = &self.active else {
                return;
            };
            let Some(tex) = &act.radar_texture else {
                return;
            };
            (tex.id(), act.frame_size_vec2())
        };

        let eff_size = if self.rotation_steps.rem_euclid(2) == 0 {
            tex_size
        } else {
            vec2(tex_size.y, tex_size.x)
        };

        let max_radar = vec2(150.0, 108.0);
        let radar_scale =
            (max_radar.x / eff_size.x.max(1.0)).min(max_radar.y / eff_size.y.max(1.0));
        let radar_img_size = eff_size * radar_scale;

        let radar_center = pos2(
            view_rect.max.x - 16.0 - radar_img_size.x * 0.5 - 6.0,
            view_rect.max.y - 68.0 - radar_img_size.y * 0.5 - 6.0,
        );
        let radar_img_rect = Rect::from_center_size(radar_center, radar_img_size);
        let frame_rect = radar_img_rect.expand(6.0);

        let mut clicked_pos: Option<Pos2> = None;
        let rot = self.rotation_steps;
        let flip = self.flip_h;
        let full_scaled = eff_size * self.zoom;
        let vis_frac_w = (view_rect.width() / full_scaled.x.max(1.0)).min(1.0);
        let vis_frac_h = (view_rect.height() / full_scaled.y.max(1.0)).min(1.0);
        let center_norm = -self.pan / vec2(full_scaled.x.max(1.0), full_scaled.y.max(1.0));
        let box_center = radar_img_rect.center() + center_norm * radar_img_size;
        let box_size = vec2(vis_frac_w * radar_img_size.x, vis_frac_h * radar_img_size.y);
        let vp_rect = Rect::from_center_size(box_center, box_size).intersect(radar_img_rect);

        egui::Area::new(Id::unique("zoom_radar_area"))
            .order(Order::Foreground)
            .fixed_pos(frame_rect.min)
            .show(ui.ctx(), |ui| {
                let (rect, resp) =
                    ui.allocate_exact_size(frame_rect.size(), Sense::click_and_drag());
                if resp.clicked() || resp.dragged() {
                    clicked_pos = resp.interact_pointer_pos();
                }

                let painter = ui.painter();
                painter.rect_filled(rect, CornerRadius::same(8), SURFACE_PILL);
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0, BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );

                let local_img_rect = Rect::from_center_size(rect.center(), radar_img_size);
                let mesh = build_rotated_mesh(tex_id, local_img_rect, rot, flip);
                painter.add(mesh);

                painter.rect_filled(vp_rect, CornerRadius::same(2), ACCENT_CYAN_SOFT);
                painter.rect_stroke(
                    vp_rect,
                    CornerRadius::same(2),
                    Stroke::new(1.5, ACCENT_CYAN),
                    egui::StrokeKind::Inside,
                );
            });

        if let Some(pos) = clicked_pos {
            let norm = (pos - radar_img_rect.center()) / radar_img_size;
            let world_offset = norm * (eff_size * self.zoom);
            self.pan = -world_offset;
            self.target_pan = self.pan;
            self.pan_velocity = Vec2::ZERO;
            self.clamp_pan(view_rect.size());
            self.last_mouse_move = Instant::now();
        }
    }

    fn draw_filmstrip(&mut self, ui: &mut Ui, full_rect: Rect, filmstrip_t: f32) {
        let strip_h = FILMSTRIP_HEIGHT;
        let y_top = full_rect.max.y - strip_h * filmstrip_t;
        let strip_rect = Rect::from_min_max(
            pos2(full_rect.min.x, y_top),
            pos2(full_rect.max.x, y_top + strip_h),
        );

        let ctx = ui.ctx().clone();
        let mut clicked_index: Option<usize> = None;

        let item_stride = THUMB_CARD_W + THUMB_GAP;
        let total_content_w = (self.items.len() as f32) * item_stride + 24.0;
        let max_scroll = (total_content_w - strip_rect.width()).max(0.0);

        // Horizontal wheel scrolling when pointer hovers over filmstrip
        let pointer_over_strip = ctx
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| strip_rect.contains(p));
        if pointer_over_strip {
            self.last_mouse_move = Instant::now();
            let wheel_y = ctx.input(|i| i.smooth_scroll_delta.y);
            let wheel_x = ctx.input(|i| i.smooth_scroll_delta.x);
            if wheel_y.abs() > 0.1 || wheel_x.abs() > 0.1 {
                let next_x = (self.filmstrip_scroll_x - wheel_y * 1.8 - wheel_x * 1.8)
                    .clamp(0.0, max_scroll);
                self.filmstrip_scroll_x = next_x;
                self.filmstrip_scroll_override = Some(next_x);
                self.pending_center_filmstrip = false;
            }
        }

        if self.pending_center_filmstrip
            && let Some(idx) = self.current_index
        {
            let target_center = 12.0 + (idx as f32) * item_stride + THUMB_CARD_W * 0.5;
            let centered = (target_center - strip_rect.width() * 0.5).clamp(0.0, max_scroll);
            self.filmstrip_scroll_x = centered;
            self.filmstrip_scroll_override = Some(centered);
            self.pending_center_filmstrip = false;
        }

        egui::Area::new(Id::unique("bottom_filmstrip"))
            .order(Order::Foreground)
            .fixed_pos(strip_rect.min)
            .show(&ctx, |ui| {
                ui.set_clip_rect(full_rect);
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(
                        13,
                        16,
                        23,
                        (filmstrip_t * 238.0) as u8,
                    ))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(255, 255, 255, (filmstrip_t * 26.0) as u8),
                    ))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_size(vec2(full_rect.width() - 20.0, strip_h - 16.0));
                        ui.set_max_size(vec2(full_rect.width() - 20.0, strip_h - 16.0));

                        let mut sa = ScrollArea::horizontal()
                            .id_salt("filmstrip_scroll")
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                            );
                        if let Some(offset_x) = self.filmstrip_scroll_override.take() {
                            sa = sa.horizontal_scroll_offset(offset_x);
                        }
                        let sa_out = sa.show_viewport(ui, |ui, viewport| {
                                ui.set_height(THUMB_CARD_H + 8.0);
                                ui.set_width(total_content_w);

                                let first_vis = ((viewport.min.x - 12.0) / item_stride)
                                    .floor()
                                    .max(0.0) as usize;
                                let last_vis = (((viewport.max.x - 12.0) / item_stride).ceil()
                                    as usize
                                    + 2)
                                .min(self.items.len());

                                // Prioritize thumbnails near visible range
                                for idx in first_vis..last_vis {
                                    let path = self.items[idx].clone();
                                    if !self.thumb_textures.contains_key(&path) {
                                        self.engine.prioritize_thumbnail(&path);
                                    }
                                    if let Some(res) = self.engine.take_ready_thumbnail(&path) {
                                        let handle = res.ok().map(|t| {
                                            ctx.load_texture(
                                                format!("thumb_{}", path.display()),
                                                t.color_image,
                                                TextureOptions::LINEAR,
                                            )
                                        });
                                        self.thumb_textures.insert(path.clone(), handle);
                                    }
                                }

                                let base_pos = ui.min_rect().min;
                                for idx in first_vis..last_vis {
                                    let path = &self.items[idx];
                                    let is_active = self.current_index == Some(idx);
                                    let x = base_pos.x + 12.0 + (idx as f32) * item_stride;
                                    let y = base_pos.y + if is_active { 0.0 } else { 4.0 };
                                    let card_rect = Rect::from_min_size(
                                        pos2(x, y),
                                        vec2(THUMB_CARD_W, THUMB_CARD_H),
                                    );

                                    let resp = ui.interact(
                                        card_rect,
                                        Id::unique(("thumb_card", idx)),
                                        Sense::click(),
                                    );

                                    if resp.clicked() {
                                        clicked_index = Some(idx);
                                    }

                                    let painter = ui.painter();
                                    let bg = if is_active {
                                        Color32::from_rgb(30, 42, 60)
                                    } else if resp.hovered() {
                                        Color32::from_rgb(32, 37, 49)
                                    } else {
                                        Color32::from_rgb(22, 26, 35)
                                    };
                                    painter.rect_filled(card_rect, CornerRadius::same(7), bg);

                                    if let Some(Some(tex)) = self.thumb_textures.get(path) {
                                        let ts = tex.size_vec2();
                                        let inner = card_rect.shrink(3.0);
                                        let s = (inner.width() / ts.x.max(1.0))
                                            .min(inner.height() / ts.y.max(1.0));
                                        let img_rect =
                                            Rect::from_center_size(inner.center(), ts * s);
                                        let mut mesh = Mesh::with_texture(tex.id());
                                        mesh.add_rect_with_uv(
                                            img_rect,
                                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                        painter.add(mesh);
                                    } else {
                                        painter.text(
                                            card_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "...",
                                            FontId::proportional(13.0),
                                            TEXT_MUTED,
                                        );
                                    }

                                    if let Some(badge) = filmstrip_badge(path) {
                                        let badge_rect = Rect::from_min_size(
                                            pos2(card_rect.max.x - 38.0, card_rect.max.y - 18.0),
                                            vec2(34.0, 14.0),
                                        );
                                        painter.rect_filled(
                                            badge_rect,
                                            CornerRadius::same(3),
                                            Color32::from_rgba_unmultiplied(10, 12, 18, 215),
                                        );
                                        painter.text(
                                            badge_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            badge,
                                            FontId::proportional(9.0),
                                            ACCENT_CYAN,
                                        );
                                    }

                                    let border_stroke = if is_active {
                                        Stroke::new(2.5, ACCENT_CYAN)
                                    } else if resp.hovered() {
                                        Stroke::new(1.5, Color32::from_rgb(125, 211, 252))
                                    } else {
                                        Stroke::new(1.0, BORDER_SUBTLE)
                                    };
                                    painter.rect_stroke(
                                        card_rect,
                                        CornerRadius::same(7),
                                        border_stroke,
                                        egui::StrokeKind::Inside,
                                    );

                                    if resp.hovered()
                                        && let Some(fname) =
                                            path.file_name().and_then(|n| n.to_str())
                                    {
                                        resp.on_hover_text(fname);
                                    }
                                }
                            });

                        self.filmstrip_scroll_x = sa_out.state.clamped_offset().x;
                    });
            });

        if let Some(idx) = clicked_index {
            self.select_index(idx);
        }
    }

    fn draw_info_drawer(&mut self, ui: &mut Ui, full_rect: Rect, filmstrip_occupied: f32) {
        let drawer_w = 286.0;
        let drawer_rect = Rect::from_min_max(
            pos2(full_rect.max.x - drawer_w, full_rect.min.y),
            pos2(full_rect.max.x, full_rect.max.y - filmstrip_occupied),
        );

        egui::Area::new(Id::unique("info_drawer"))
            .order(Order::Foreground)
            .fixed_pos(drawer_rect.min)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(17, 20, 28, 244))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_min_size(drawer_rect.size() - vec2(32.0, 32.0));
                        ui.set_max_size(drawer_rect.size() - vec2(32.0, 32.0));

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Fotoğraf Bilgisi")
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_btn(
                                    ui,
                                    PillIcon::Close,
                                    "Kapat (I)",
                                    false,
                                    1.0,
                                    Color32::from_rgb(32, 38, 52),
                                )
                                .clicked()
                                {
                                    self.show_info = false;
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(8.0);

                        let Some(path) = self.current_path().cloned() else {
                            return;
                        };
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Bilinmiyor");

                        ScrollArea::vertical().show(ui, |ui| {
                            info_row(ui, "Dosya", name);
                            if let Some(act) = &self.active {
                                info_row(ui, "Format", &act.image.format);
                                let mp = (act.image.original_width as f64
                                    * act.image.original_height as f64)
                                    / 1_000_000.0;
                                info_row(
                                    ui,
                                    "Çözünürlük",
                                    &format!(
                                        "{} × {} ({:.1} MP)",
                                        act.image.original_width, act.image.original_height, mp
                                    ),
                                );
                                info_row(
                                    ui,
                                    "Boyut",
                                    &format_file_size(act.image.metadata.file_size),
                                );
                                info_row(
                                    ui,
                                    "Açılış Süresi",
                                    &format!("{} ms", act.image.decoded_in_ms),
                                );

                                let meta = &act.image.metadata;
                                if meta.camera.is_some()
                                    || meta.lens.is_some()
                                    || meta.exposure_summary().is_some()
                                    || meta.date_taken.is_some()
                                {
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("EXIF / KAMERA")
                                            .size(11.0)
                                            .strong()
                                            .color(ACCENT_CYAN),
                                    );
                                    ui.add_space(6.0);
                                }
                                if let Some(cam) = &meta.camera {
                                    info_row(ui, "Kamera", cam);
                                }
                                if let Some(lens) = &meta.lens {
                                    info_row(ui, "Lens", lens);
                                }
                                if let Some(exp) = meta.exposure_summary() {
                                    info_row(ui, "Pozlama", &exp);
                                }
                                if let Some(dt) = &meta.date_taken {
                                    info_row(ui, "Çekim Tarihi", dt);
                                }
                                if let Some(sw) = &meta.software {
                                    info_row(ui, "Yazılım", sw);
                                }
                            }

                            ui.add_space(12.0);
                            if let Some(parent) = path.parent() {
                                info_row(ui, "Konum", &parent.display().to_string());
                            }
                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                if ui.button("Gezgin'de Göster").clicked() {
                                    self.reveal_in_explorer();
                                }
                                if ui.button("Yolu Kopyala").clicked() {
                                    ui.ctx().copy_text(path.display().to_string());
                                    self.toast("Dosya yolu kopyalandı");
                                }
                            });
                        });
                    });
            });
    }

    fn draw_toast(&mut self, ui: &mut Ui, view_rect: Rect) {
        let Some((msg, at)) = &self.status_toast else {
            return;
        };
        let elapsed = at.elapsed().as_secs_f32();
        if elapsed > 2.2 {
            self.status_toast = None;
            return;
        }
        let alpha = ((2.2 - elapsed) / 0.4).clamp(0.0, 1.0);
        ui.ctx().request_repaint_after(Duration::from_millis(33));

        let painter = ui.ctx().layer_painter(LayerId::new(
            Order::Tooltip,
            Id::unique("picasso_toast"),
        ));
        let pill = Rect::from_center_size(
            pos2(view_rect.center().x, view_rect.top() + 72.0),
            vec2(260.0, 32.0),
        );
        painter.rect_filled(
            pill,
            CornerRadius::same(16),
            Color32::from_rgba_unmultiplied(24, 28, 38, (alpha * 230.0) as u8),
        );
        painter.rect_stroke(
            pill,
            CornerRadius::same(16),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(56, 189, 248, (alpha * 140.0) as u8),
            ),
            egui::StrokeKind::Inside,
        );
        painter.text(
            pill.center(),
            egui::Align2::CENTER_CENTER,
            msg,
            FontId::proportional(12.5),
            TEXT_PRIMARY.gamma_multiply(alpha),
        );
    }
}

fn pill_icon_btn(
    ui: &mut Ui,
    icon: PillIcon,
    tooltip: &str,
    active: bool,
    alpha: f32,
) -> egui::Response {
    let fill = if active {
        ACCENT_CYAN_SOFT.gamma_multiply(alpha)
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        ACCENT_CYAN.gamma_multiply(alpha)
    } else {
        TEXT_PRIMARY.gamma_multiply(alpha)
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let bg = if resp.hovered() && !active {
        Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 24.0) as u8)
    } else {
        fill
    };
    let painter = ui.painter();
    if bg.a() > 0 {
        painter.rect_filled(rect, CornerRadius::same(13), bg);
    }
    draw_icon_glyph(painter, rect.shrink(6.0), icon, fg);
    resp.on_hover_text(tooltip)
}

fn icon_btn(
    ui: &mut Ui,
    icon: PillIcon,
    tooltip: &str,
    active: bool,
    alpha: f32,
    fill: Color32,
) -> egui::Response {
    let fg = if active {
        ACCENT_CYAN.gamma_multiply(alpha)
    } else {
        TEXT_PRIMARY.gamma_multiply(alpha)
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
    let bg = if resp.hovered() {
        fill.gamma_multiply(1.15)
    } else {
        fill
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), bg);
    draw_icon_glyph(painter, rect.shrink(6.0), icon, fg);
    resp.on_hover_text(tooltip)
}

fn draw_icon_glyph(painter: &egui::Painter, rect: Rect, icon: PillIcon, col: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    let s = Stroke::new(1.6, col);

    match icon {
        PillIcon::Prev => {
            painter.line_segment([pos2(c.x + r * 0.35, c.y - r * 0.65), pos2(c.x - r * 0.45, c.y)], s);
            painter.line_segment([pos2(c.x - r * 0.45, c.y), pos2(c.x + r * 0.35, c.y + r * 0.65)], s);
        }
        PillIcon::Next => {
            painter.line_segment([pos2(c.x - r * 0.35, c.y - r * 0.65), pos2(c.x + r * 0.45, c.y)], s);
            painter.line_segment([pos2(c.x + r * 0.45, c.y), pos2(c.x - r * 0.35, c.y + r * 0.65)], s);
        }
        PillIcon::ZoomOut => {
            painter.line_segment([pos2(c.x - r * 0.65, c.y), pos2(c.x + r * 0.65, c.y)], s);
        }
        PillIcon::ZoomIn => {
            painter.line_segment([pos2(c.x - r * 0.65, c.y), pos2(c.x + r * 0.65, c.y)], s);
            painter.line_segment([pos2(c.x, c.y - r * 0.65), pos2(c.x, c.y + r * 0.65)], s);
        }
        PillIcon::RotLeft => {
            painter.circle_stroke(c, r * 0.62, Stroke::new(1.4, col));
            painter.line_segment([pos2(c.x - r * 0.65, c.y - r * 0.25), pos2(c.x - r * 0.95, c.y + r * 0.2)], s);
            painter.line_segment([pos2(c.x - r * 0.65, c.y - r * 0.25), pos2(c.x - r * 0.2, c.y - r * 0.1)], s);
        }
        PillIcon::RotRight => {
            painter.circle_stroke(c, r * 0.62, Stroke::new(1.4, col));
            painter.line_segment([pos2(c.x + r * 0.65, c.y - r * 0.25), pos2(c.x + r * 0.95, c.y + r * 0.2)], s);
            painter.line_segment([pos2(c.x + r * 0.65, c.y - r * 0.25), pos2(c.x + r * 0.2, c.y - r * 0.1)], s);
        }
        PillIcon::Play => {
            let pts = vec![
                pos2(c.x - r * 0.45, c.y - r * 0.65),
                pos2(c.x + r * 0.65, c.y),
                pos2(c.x - r * 0.45, c.y + r * 0.65),
            ];
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        PillIcon::Pause => {
            let w = r * 0.28;
            let h = r * 0.65;
            painter.rect_filled(Rect::from_center_size(pos2(c.x - r * 0.32, c.y), vec2(w, h * 2.0)), CornerRadius::ZERO, col);
            painter.rect_filled(Rect::from_center_size(pos2(c.x + r * 0.32, c.y), vec2(w, h * 2.0)), CornerRadius::ZERO, col);
        }
        PillIcon::Grid => {
            let half = r * 0.72;
            painter.rect_filled(Rect::from_min_max(pos2(c.x - half, c.y - half), c), CornerRadius::ZERO, col);
            painter.rect_filled(Rect::from_min_max(c, pos2(c.x + half, c.y + half)), CornerRadius::ZERO, col);
            painter.rect_stroke(Rect::from_center_size(c, vec2(half * 2.0, half * 2.0)), CornerRadius::ZERO, Stroke::new(1.0, col), egui::StrokeKind::Inside);
        }
        PillIcon::Fullscreen => {
            let d = r * 0.7;
            let l = r * 0.38;
            painter.line_segment([pos2(c.x - d, c.y - d + l), pos2(c.x - d, c.y - d)], s);
            painter.line_segment([pos2(c.x - d, c.y - d), pos2(c.x - d + l, c.y - d)], s);
            painter.line_segment([pos2(c.x + d - l, c.y - d), pos2(c.x + d, c.y - d)], s);
            painter.line_segment([pos2(c.x + d, c.y - d), pos2(c.x + d, c.y - d + l)], s);
            painter.line_segment([pos2(c.x - d, c.y + d - l), pos2(c.x - d, c.y + d)], s);
            painter.line_segment([pos2(c.x - d, c.y + d), pos2(c.x - d + l, c.y + d)], s);
            painter.line_segment([pos2(c.x + d - l, c.y + d), pos2(c.x + d, c.y + d)], s);
            painter.line_segment([pos2(c.x + d, c.y + d - l), pos2(c.x + d, c.y + d)], s);
        }
        PillIcon::FrameToggle => {
            let front = Rect::from_min_max(pos2(c.x - r * 0.7, c.y - r * 0.35), pos2(c.x + r * 0.35, c.y + r * 0.7));
            let back = Rect::from_min_max(pos2(c.x - r * 0.3, c.y - r * 0.7), pos2(c.x + r * 0.7, c.y + r * 0.35));
            painter.rect_stroke(back, CornerRadius::same(1), Stroke::new(1.2, col.gamma_multiply(0.75)), egui::StrokeKind::Inside);
            painter.rect_stroke(front, CornerRadius::same(1), Stroke::new(1.4, col), egui::StrokeKind::Inside);
        }
        PillIcon::Close => {
            let d = r * 0.6;
            painter.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], s);
            painter.line_segment([pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], s);
        }
        PillIcon::ChevronUp => {
            painter.line_segment([pos2(c.x - r * 0.65, c.y + r * 0.25), pos2(c.x, c.y - r * 0.35)], s);
            painter.line_segment([pos2(c.x, c.y - r * 0.35), pos2(c.x + r * 0.65, c.y + r * 0.25)], s);
        }
    }
}

fn pill_btn(
    ui: &mut Ui,
    label: &str,
    tooltip: &str,
    active: bool,
    alpha: f32,
) -> egui::Response {
    let fill = if active {
        ACCENT_CYAN_SOFT.gamma_multiply(alpha)
    } else {
        Color32::TRANSPARENT
    };
    let text_col = if active {
        ACCENT_CYAN.gamma_multiply(alpha)
    } else {
        TEXT_PRIMARY.gamma_multiply(alpha)
    };
    let btn = egui::Button::new(RichText::new(label).size(12.5).color(text_col))
        .fill(fill)
        .corner_radius(CornerRadius::same(14))
        .min_size(vec2(28.0, 26.0));
    ui.add(btn).on_hover_text(tooltip)
}

fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).size(11.0).color(TEXT_MUTED));
    ui.label(RichText::new(value).size(12.5).color(TEXT_PRIMARY));
    ui.add_space(6.0);
}

fn build_rotated_mesh(
    tex_id: egui::TextureId,
    rect: Rect,
    rotation_steps: i32,
    flip_h: bool,
) -> Mesh {
    let mut uvs = [
        pos2(0.0, 0.0), // TL
        pos2(1.0, 0.0), // TR
        pos2(1.0, 1.0), // BR
        pos2(0.0, 1.0), // BL
    ];

    if flip_h {
        uvs.swap(0, 1);
        uvs.swap(2, 3);
    }

    let rot = rotation_steps.rem_euclid(4);
    for _ in 0..rot {
        // 90 deg CW: TL<-BL, TR<-TL, BR<-TR, BL<-BR
        uvs = [uvs[3], uvs[0], uvs[1], uvs[2]];
    }

    let mut mesh = Mesh::with_texture(tex_id);
    mesh.vertices = vec![
        Vertex {
            pos: rect.left_top(),
            uv: uvs[0],
            color: Color32::WHITE,
        },
        Vertex {
            pos: rect.right_top(),
            uv: uvs[1],
            color: Color32::WHITE,
        },
        Vertex {
            pos: rect.right_bottom(),
            uv: uvs[2],
            color: Color32::WHITE,
        },
        Vertex {
            pos: rect.left_bottom(),
            uv: uvs[3],
            color: Color32::WHITE,
        },
    ];
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{head}...")
    }
}
