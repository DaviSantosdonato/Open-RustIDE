//! Open RustIDE: an independent, native code editor written in Rust, part of the Open World family
//! (see docs/DECISOES.md and docs/ROADMAP.md).
//!
//! Usage: `open-rustide [folder] [files...] [--screenshot out.png [--size WxH] [--scene name]] [--export-icon dir]`,
//! `open-rustide --mcp` (the Rattle server for AI assistants, on standard input and output),
//! `open-rustide --install [--no-shortcuts] [--no-launch] [--quiet]`, `open-rustide --uninstall [--quiet]`,
//! `open-rustide --portable` (a downloaded copy that opens where it is, without installing itself).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod brand;
mod brand_crab;
mod i18n;
mod install;
mod workbench;

use eframe::egui;
use std::path::PathBuf;

/// When the process started, for `OPEN_RUSTIDE_TIMING` (see docs/BENCHMARKS.md).
pub static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// With `OPEN_RUSTIDE_TIMING=<file>`, appends `label=<ms since start>` to it.
pub fn timing_mark(label: &str) {
    if let (Ok(path), Some(start)) = (std::env::var("OPEN_RUSTIDE_TIMING"), START.get()) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{label}={}", start.elapsed().as_millis());
        }
    }
}

fn main() -> eframe::Result<()> {
    // Started by `ssh` to ask something in the window that is already open.
    if let Some(code) = rustide_rpc::ssh::ask::helper() {
        std::process::exit(code);
    }
    START.get_or_init(std::time::Instant::now);
    install::exe_path();
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        rustide_rattle::mcp::serve(std::io::stdin().lock(), std::io::stdout(), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let mut screenshot: Option<PathBuf> = None;
    let mut size = [1400.0_f32, 860.0];
    let mut scene = String::from("editor");
    let mut folder: Option<PathBuf> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let (mut install, mut uninstall, mut quiet, mut shortcuts, mut launch) = (false, false, false, true, true);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--install" => install = true,
            "--uninstall" => uninstall = true,
            "--quiet" => quiet = true,
            "--no-shortcuts" => shortcuts = false,
            "--no-launch" => launch = false,
            _ => {}
        }
        if a == "--export-icon" {
            let dir = PathBuf::from(args.next().unwrap_or_else(|| "assets".into()));
            if let Err(e) = brand::export(&dir) {
                eprintln!("Não deu para exportar o ícone: {e}");
                std::process::exit(1);
            }
            return Ok(());
        } else if a == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        } else if a == "--size" {
            let v = args.next().unwrap_or_default();
            match v.split_once('x').and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?])) {
                Some(s) => size = s,
                None => {
                    eprintln!("Tamanho inválido: {v} (use LARGURAxALTURA, por exemplo 1360x860)");
                    std::process::exit(2);
                }
            }
        } else if a == "--scene" {
            scene = args.next().unwrap_or(scene);
        } else if !a.starts_with("--") {
            let p = PathBuf::from(&a);
            if p.is_dir() && folder.is_none() {
                folder = Some(p);
            } else {
                files.push(p);
            }
        }
    }
    if install || uninstall {
        std::process::exit(setup(install, quiet, install::Options { shortcuts, launch }));
    }
    if install::first_run() {
        return Ok(());
    }
    let shot = screenshot.is_some();
    // macOS keeps its own title bar: the window buttons live there.
    let custom_frame = !cfg!(target_os = "macos") && rustide_config::Settings::load(folder.as_deref()).string("window.titleBarStyle") == "custom";
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Open RustIDE")
        .with_inner_size(size)
        .with_min_inner_size([640.0, 400.0])
        .with_decorations(!custom_frame)
        .with_icon(egui::IconData { rgba: brand::icon_rgba(64), width: 64, height: 64 });
    if shot {
        // Drawn off screen so checks never cover what the person is doing.
        viewport = viewport.with_active(false).with_position([-20000.0, -20000.0]);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    eframe::run_native(
        "Open RustIDE",
        options,
        Box::new(move |cc| {
            Ok(Box::new({
                timing_mark("gl_ready");
                let mut wb = workbench::Workbench::new(&cc.egui_ctx, folder, files, screenshot.map(|p| (p, scene)));
                wb.custom_frame = custom_frame;
                wb
            }))
        }),
    )
}

/// `--install` / `--uninstall`: no window of the editor, just a message when something needs
/// saying. Returns the exit code.
fn setup(install: bool, quiet: bool, opts: install::Options) -> i32 {
    let say = |level: rfd::MessageLevel, text: &str| {
        if !quiet {
            rfd::MessageDialog::new().set_title("Open RustIDE").set_description(text).set_level(level).show();
        }
        eprintln!("{text}");
    };
    if install {
        return match install::install(opts) {
            Ok(_) => 0,
            Err(e) => {
                say(rfd::MessageLevel::Error, &e);
                1
            }
        };
    }
    let data = rustide_config::paths::user_data_dir();
    if !quiet {
        let ask = rfd::MessageDialog::new()
            .set_title("Open RustIDE")
            .set_description(format!("Remover o Open RustIDE deste computador?\n\nSuas configurações e extensões continuam em {}.", data.display()))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if ask != rfd::MessageDialogResult::Yes {
            return 0;
        }
    }
    match install::uninstall() {
        Ok(()) => 0,
        Err(e) => {
            say(rfd::MessageLevel::Error, &e);
            1
        }
    }
}
