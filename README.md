# litefiles

Ultra-lightweight, non-blocking pure-Rust desktop file manager inspired by [RustyFiles](https://github.com/gelenmedya/rustyfiles) — designed for minimal CPU and memory load across Windows, Linux, and macOS.

## Features

- **Pure-Rust Desktop GUI** — Built on `eframe`/`egui` (`glow` + minimal `image` codecs), with no `tokio`, `serde`, `chrono`, or `regex`.
- **Non-blocking I/O** — Directory listing, previews, PDF rendering, and recursive search run on dedicated background worker threads with atomic generation cancellation and `OnceLock` event-driven UI wakeups.
- **Zero-allocation natural sort** — `file2.txt` sorts before `file10.txt`, folders first, overflow-safe digit runs.
- **Tabs & Dual Pane** — Multiple tabs (`Ctrl+T` / `Ctrl+W`), split dual-pane mode (`F2` / `Ctrl+\`), cross-pane Copy (`F5`) and Move (`F6`), Undo (`Ctrl+Z`).
- **Quick Look & Rich Previews** — Instant async preview (`Space`) and Windows Explorer Spacebar Quick Look daemon supporting text, hex, archives, fonts, media, PDF, Word, Excel, and PowerPoint.
- **Built-in Offline File Converter** — Radial format wheel (`Ctrl+Shift+C`) + CLI with built-in image, CSV/TSV/JSON, SRT/VTT, ZIP, and PDF conversion (plus optional LibreOffice / Office COM fallback).
- **Home & Explorer Integration** — Windows Explorer quick access, OneDrive shell paths, Recent files, Sort by Installed time, Settings & `.ini` Plugins, auto-startup toggle, and on-demand update checker.
- **Event-Driven Idle Load** — Zero polling timers when idle; workers wake the UI only when work completes and status toasts schedule a single exact wakeup at expiry.

## Build & Run

Prebuilt **Windows 11** (`litefiles-windows-x86_64.exe`) binaries are built automatically in the **Actions** tab on every push (and attached to **Releases** when a `v*` tag is pushed).

```bash
cargo build --release
./target/release/litefiles [path]

# Benchmark listing + natural sort on any folder
./target/release/litefiles --bench-list /path/to/folder
```

## Windows Quick Look & Hotkey Daemons

```powershell
# Standalone Quick Look daemon (Spacebar in Explorer)
.\litefiles-windows-x86_64.exe --quicklook-daemon

# Global Win+A hotkey daemon
.\litefiles-windows-x86_64.exe --hotkey
.\litefiles-windows-x86_64.exe --install-hotkey
.\litefiles-windows-x86_64.exe --uninstall-hotkey
```

> **Note:** Windows 11 reserves `Win+A` for **Quick Settings** by default. If Windows blocks `RegisterHotKey`, you can remap `Win+A` via AutoHotkey v2 or PowerToys Keyboard Manager.

## Tests

```bash
cargo test
```

## License

MIT
