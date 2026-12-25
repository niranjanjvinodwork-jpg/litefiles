#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod format;
mod fs_worker;
mod gui;
mod hotkey_win;
mod icon;
mod quicklook_win;
mod settings;
mod sort;
mod win_drag;
mod win_shell;

use std::env;
use std::path::PathBuf;
use std::time::Instant;

use app::App;
use fs_worker::read_dir_sorted;
use sort::SortKey;

fn main() -> eframe::Result {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("litefiles — ultra-lightweight Rust desktop file manager & Quick Look for Windows 11");
        println!("Usage: litefiles [path]");
        println!("       litefiles --quicklook <file>     Open instant standalone Quick Look preview");
        println!("       litefiles --quicklook-daemon     Run File Explorer Spacebar Quick Look listener");
        println!("       litefiles --install-quicklook    Auto-start Explorer Spacebar listener on login");
        println!("       litefiles --uninstall-quicklook  Remove Explorer Spacebar Startup entry");
        println!("       litefiles --bench-list <dir>     Benchmark listing + natural sort");
        println!("       litefiles --hotkey               Run Win+A global hotkey listener (Windows)");
        println!("       litefiles --install-hotkey       Auto-start Win+A listener on login (Windows)");
        println!("       litefiles --uninstall-hotkey     Remove Win+A Startup entry (Windows)");
        return Ok(());
    }

    if args.iter().any(|a| a == "--quicklook-daemon") {
        let _ = quicklook_win::run_quicklook_daemon(true);
        return Ok(());
    }
    if args.iter().any(|a| a == "--install-quicklook") {
        match quicklook_win::install_startup_quicklook() {
            Ok(path) => println!("Installed Quick Look startup script: {}", path.display()),
            Err(e) => eprintln!("Install failed: {e}"),
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--uninstall-quicklook") {
        match quicklook_win::uninstall_startup_quicklook() {
            Ok(true) => println!("Removed Quick Look startup script."),
            Ok(false) => println!("No Quick Look startup script found."),
            Err(e) => eprintln!("Uninstall failed: {e}"),
        }
        return Ok(());
    }

    if let Some(idx) = args.iter().position(|a| a == "--quicklook") {
        if let Some(target) = args.get(idx + 1).map(PathBuf::from) {
            let title = target
                .file_name()
                .map(|n| format!("Quick Look — {}", n.to_string_lossy()))
                .unwrap_or_else(|| "Quick Look".to_string());
            let options = eframe::NativeOptions {
                viewport: eframe::egui::ViewportBuilder::default()
                    .with_title(title)
                    .with_icon(icon::app_icon())
                    .with_inner_size([900.0, 620.0])
                    .with_min_inner_size([520.0, 380.0]),
                ..Default::default()
            };
            return eframe::run_native(
                "litefiles_quicklook",
                options,
                Box::new(move |cc| {
                    gui::apply_theme(&cc.egui_ctx);
                    Ok(Box::new(App::new_quicklook(target)))
                }),
            );
        }
    }

    if args.iter().any(|a| a == "--hotkey") {
        let _ = hotkey_win::run_hotkey_daemon(false);
        return Ok(());
    }
    if args.iter().any(|a| a == "--hotkey-silent") {
        let _ = hotkey_win::run_hotkey_daemon(true);
        return Ok(());
    }
    if args.iter().any(|a| a == "--install-hotkey") {
        match hotkey_win::install_startup_hotkey() {
            Ok(path) => println!("Installed Win+A hotkey startup script: {}", path.display()),
            Err(e) => eprintln!("Install failed: {e}"),
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--uninstall-hotkey") {
        match hotkey_win::uninstall_startup_hotkey() {
            Ok(true) => println!("Removed Win+A hotkey startup script."),
            Ok(false) => println!("No Win+A hotkey startup script found."),
            Err(e) => eprintln!("Uninstall failed: {e}"),
        }
        return Ok(());
    }

    if let Some(idx) = args.iter().position(|a| a == "--bench-list") {
        let dir = args
            .get(idx + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let start = Instant::now();
        let entries = read_dir_sorted(&dir, true, SortKey::Name, false, None)
            .expect("failed to list directory");
        let elapsed = start.elapsed();
        println!(
            "listed {} entries in {:.2} ms ({})",
            entries.len(),
            elapsed.as_secs_f64() * 1000.0,
            dir.display()
        );
        return Ok(());
    }

    let start_dir = args
        .get(1)
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from))
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("litefiles")
            .with_icon(icon::app_icon())
            .with_inner_size([1160.0, 720.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };

    eframe::run_native(
        "litefiles",
        options,
        Box::new(move |cc| {
            gui::apply_theme(&cc.egui_ctx);
            Ok(Box::new(App::new(start_dir)))
        }),
    )
}
