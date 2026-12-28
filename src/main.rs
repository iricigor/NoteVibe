#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! NoteVibe: an ultra-fast, minimal notepad for Windows with Copilot AI actions.
//!
//! Startup does as little as possible before the first frame: read a tiny session index,
//! memory-map Segoe UI, create the window. Tab contents load on demand, and the Copilot
//! runtime is loaded in-process only on the first AI action.

mod ai;
mod app;
mod creds;
mod doc;
mod file_associations;
mod grouping;
mod icon;
mod ink_sprite;
mod proactive;
mod markdown;
mod startup;
mod textio;
mod theme;
mod updates;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use eframe::egui;

struct Args {
    files: Vec<PathBuf>,
    startup_log: bool,
    exit_after_first_frame: bool,
    native_frame: bool,
    ai_selftest: Option<String>,
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.is_empty() && value != "0")
}

fn parse_args() -> Args {
    let mut args = Args {
        files: Vec::new(),
        startup_log: env_flag("NOTEVIBE_STARTUP_LOG"),
        exit_after_first_frame: false,
        native_frame: env_flag("NOTEVIBE_NATIVE_FRAME"),
        ai_selftest: None,
    };
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut index = 0;
    while index < raw.len() {
        let arg = &raw[index];
        index += 1;
        match arg.to_str() {
            Some("--startup-log") => args.startup_log = true,
            Some("--exit-after-first-frame") => {
                args.startup_log = true;
                args.exit_after_first_frame = true;
            }
            Some("--native-frame") => args.native_frame = true,
            Some("--ai-selftest") => {
                let request = raw
                    .get(index)
                    .and_then(|next| next.to_str())
                    .filter(|next| !next.starts_with("--"))
                    .map(str::to_owned);
                if request.is_some() {
                    index += 1;
                }
                args.ai_selftest = Some(request.unwrap_or_default());
            }
            _ => args.files.push(PathBuf::from(arg)),
        }
    }
    args
}

fn main() -> ExitCode {
    let main_ms = startup::ms_since_process_start();
    let args = parse_args();
    if let Some(request) = args.ai_selftest.as_deref() {
        return ai::selftest(request);
    }

    let session = doc::load_session();
    let size = session
        .window_size
        .filter(|[w, h]| w.is_finite() && h.is_finite())
        .map_or([1060.0, 720.0], |[w, h]| [w.clamp(480.0, 3840.0), h.clamp(300.0, 2160.0)]);
    let viewport = egui::ViewportBuilder::default()
        .with_title("NoteVibe")
        .with_app_id("NoteVibe")
        .with_inner_size(size)
        .with_min_inner_size([480.0, 300.0])
        .with_maximized(session.maximized)
        .with_decorations(args.native_frame)
        .with_icon(theme::app_icon());
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        persist_window: false,
        // System font fallback is installed after the first frame instead (see app.rs).
        system_font_fallback: false,
        ..Default::default()
    };
    let launch = app::LaunchOptions {
        files: args.files,
        native_frame: args.native_frame,
        startup_log: args.startup_log,
        exit_after_first_frame: args.exit_after_first_frame,
        main_ms,
    };
    let result = eframe::run_native(
        "NoteVibe",
        options,
        Box::new(move |cc| {
            if launch.startup_log
                && let Some(state) = &cc.wgpu_render_state
            {
                startup::log(&format!("wgpu adapter: {:?}", state.adapter.get_info()));
            }
            Ok(Box::new(app::NoteVibe::new(cc, launch, session)))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            startup::log(&format!("NoteVibe failed to start: {err}"));
            ExitCode::FAILURE
        }
    }
}
