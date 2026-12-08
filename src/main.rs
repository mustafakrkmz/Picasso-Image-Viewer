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

    #[cfg(windows)]
    win32_host::run_win32_app(ctx, app);
}
