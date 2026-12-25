#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod convert;
mod engines;
mod format;
mod fs_worker;
mod gui;
mod hotkey_win;
mod icon;
mod pdf_writer;
mod quicklook_win;
mod settings;
mod sort;
mod updater;
mod win_drag;
mod win_shell;
mod zip_writer;

use std::env;
use std::path::PathBuf;
use std::time::Instant;

use app::App;
use fs_worker::read_dir_sorted;
use sort::SortKey;

fn main() -> eframe::Result {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("litefiles — ultra-lightweight Rust file manager, Quick Look & offline converter");
        println!("Usage: litefiles [path]");
        println!("       litefiles convert <files...> --to <fmt> [--quality 88] [--resize 1280] [--grayscale] [--a4] [--merge-pdf] [--out <dir>]");
        println!("       litefiles watch <dir> --to <fmt>");
        println!("       litefiles formats                List built-in and engine-backed conversion formats");
        println!("       litefiles engines                Detect installed local offline engines");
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

    if args.get(1).map(|s| s.as_str()) == Some("formats") {
        println!("Built-in offline converters (zero extra installs):");
        println!("  Images:    png, jpg, webp, gif, bmp, ico, tiff -> png, jpg, webp, gif, bmp, ico, tiff, pdf, zip");
        println!("  Subtitles: srt <-> vtt");
        println!("  Data:      csv <-> tsv, csv/tsv -> json");
        println!("  Text:      txt/md -> html, html -> txt");
        println!("  Archives:  any files -> zip");
        println!("\nOptional local offline engines:");
        println!("  FFmpeg:      mp4, mkv, mov, webm, avi, gif, mp3, wav, flac, m4a, aac, ogg, opus");
        println!("  LibreOffice: docx, doc, xlsx, xls, pptx, ppt, odt, ods, odp, rtf, hwp, hwpx -> pdf");
        println!("  Pandoc:      md, html, tex, docx, epub");
        println!("  Calibre:     epub, mobi, azw3, pdf");
        return Ok(());
    }

    if args.get(1).map(|s| s.as_str()) == Some("engines") {
        let eng = engines::DetectedEngines::detect();
        for (name, desc, path) in eng.summary_rows() {
            match path {
                Some(p) => println!("[OK]      {name:<12} {}  ({desc})", p.display()),
                None => println!("[MISSING] {name:<12} ({desc})"),
            }
        }
        return Ok(());
    }

    if args.get(1).map(|s| s.as_str()) == Some("convert") {
        run_cli_convert(&args[2..]);
        return Ok(());
    }

    if args.get(1).map(|s| s.as_str()) == Some("watch") {
        run_cli_watch(&args[2..]);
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

fn run_cli_convert(args: &[String]) {
    let mut files = Vec::new();
    let mut target_fmt = String::new();
    let mut preset = convert::ConvertPreset::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" if i + 1 < args.len() => {
                target_fmt = args[i + 1].clone();
                i += 1;
            }
            "--quality" if i + 1 < args.len() => {
                preset.quality = args[i + 1].parse().unwrap_or(88).clamp(1, 100);
                i += 1;
            }
            "--resize" if i + 1 < args.len() => {
                preset.max_dim = args[i + 1].parse().ok();
                i += 1;
            }
            "--out" if i + 1 < args.len() => {
                preset.output_dir = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--grayscale" => preset.grayscale = true,
            "--a4" => preset.pdf_a4 = true,
            "--fit" => preset.pdf_a4 = false,
            "--merge-pdf" => preset.merge_pdf = true,
            other => files.push(PathBuf::from(other)),
        }
        i += 1;
    }
    if target_fmt.is_empty() || files.is_empty() {
        eprintln!("Usage: litefiles convert <files...> --to <fmt>");
        std::process::exit(2);
    }
    let eng = engines::DetectedEngines::detect();
    let results = convert::convert_batch(&files, &target_fmt, &preset, &eng);
    let mut any_err = false;
    for r in results {
        if r.ok {
            let out = r.output.map(|p| p.display().to_string()).unwrap_or_default();
            println!("ok  {} -> {} ({} ms)", r.input.display(), out, r.elapsed_ms);
        } else {
            any_err = true;
            eprintln!("err {} : {}", r.input.display(), r.message);
        }
    }
    if any_err {
        std::process::exit(1);
    }
}

fn run_cli_watch(args: &[String]) {
    let Some(folder) = args.first().map(PathBuf::from) else {
        eprintln!("Usage: litefiles watch <dir> --to <fmt>");
        std::process::exit(2);
    };
    let mut target_fmt = "pdf".to_string();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--to" && i + 1 < args.len() {
            target_fmt = args[i + 1].clone();
            i += 1;
        }
        i += 1;
    }
    let out_dir = folder.join("converted");
    let preset = convert::ConvertPreset {
        output_dir: Some(out_dir.clone()),
        ..Default::default()
    };
    let eng = engines::DetectedEngines::detect();
    let mut seen = std::collections::HashSet::new();
    println!(
        "Watching {} -> .{} (saving to {}). Press Ctrl+C to stop.",
        folder.display(),
        target_fmt,
        out_dir.display()
    );
    loop {
        if let Ok(rd) = std::fs::read_dir(&folder) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_file() || seen.contains(&p) {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == target_fmt.to_ascii_lowercase() {
                    continue;
                }
                seen.insert(p.clone());
                for r in convert::convert_batch(&[p], &target_fmt, &preset, &eng) {
                    if r.ok {
                        println!(
                            "ok  {} -> {}",
                            r.input.display(),
                            r.output.map(|x| x.display().to_string()).unwrap_or_default()
                        );
                    } else {
                        eprintln!("err {} : {}", r.input.display(), r.message);
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}
