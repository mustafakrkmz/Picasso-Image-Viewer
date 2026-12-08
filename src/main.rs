#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod decoder;
mod engine;
mod formats;
mod metadata;
mod sw_renderer;
#[cfg(windows)]
mod wic;
#[cfg(windows)]
mod win32_host;

use std::path::PathBuf;

use app::PicassoApp;
use engine::MediaEngine;

fn main() {
    let initial_arg = std::env::args_os().nth(1).map(PathBuf::from);
    let ctx = egui::Context::default();
    let engine = MediaEngine::new(ctx.clone(), 16384);

    if let Some(ref raw) = initial_arg {
        let canonical = std::fs::canonicalize(raw).unwrap_or_else(|_| raw.clone());
        if canonical.is_file() {
            // Kick off immediate background/first-frame decode before creating the Win32 window.
            let _ = engine.get_or_request_full(&canonical);
        }
    }

    let app = PicassoApp::new(&ctx, engine, initial_arg);
    let (icon_rgba, icon_size) = build_app_icon_rgba();

    #[cfg(windows)]
    win32_host::run_win32_app(ctx, app, &icon_rgba, icon_size);
}

fn build_app_icon_rgba() -> (Vec<u8>, u32) {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let center = (size as f32 - 1.0) * 0.5;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * size + x) * 4;

            if dist <= 15.0 && dist >= 4.8 {
                let angle = dy.atan2(dx) + std::f32::consts::PI;
                let sector = ((angle / (2.0 * std::f32::consts::PI)) * 5.0).floor() as i32;
                let (r, g, b) = match sector {
                    0 => (56, 189, 248),  // Cyan
                    1 => (168, 85, 247),  // Purple
                    2 => (244, 63, 94),   // Rose
                    3 => (245, 158, 11),  // Amber
                    _ => (34, 197, 94),   // Emerald
                };
                let edge_alpha = ((15.0 - dist).clamp(0.0, 1.0) * (dist - 4.8).clamp(0.0, 1.0))
                    .clamp(0.0, 1.0);
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = (edge_alpha * 255.0) as u8;
            } else if dist < 4.8 {
                rgba[idx] = 16;
                rgba[idx + 1] = 20;
                rgba[idx + 2] = 28;
                rgba[idx + 3] = 230;
            }
        }
    }

    (rgba, size as u32)
}
