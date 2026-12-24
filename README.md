# litefiles

Ultra-lightweight, non-blocking pure-Rust file manager inspired by [RustyFiles](https://github.com/gelenmedya/rustyfiles) — designed for minimal CPU and memory load across Linux, Windows, and macOS.

## Features

- **Non-blocking I/O** — Directory listing, previews, and recursive search run on a dedicated background worker thread with atomic generation cancellation so the UI never freezes.
- **Zero-allocation natural sort** — `file2.txt` sorts before `file10.txt`, folders first, overflow-safe digit runs.
- **Tabs & Dual Pane** — Open multiple tabs (`Ctrl+T` / `Ctrl+W`) and toggle split dual-pane mode (`F2` / `Ctrl+\`) with direct cross-pane Copy (`F5`) and Move (`F6`).
- **DirectLook-style Preview** — Instant asynchronous preview (`Space`) with line numbers, directory listing, binary NUL detection, and a 32 KB cap.
- **Live Filter & Recursive Search** — Instant folder filter (`/`) and background recursive search (`Ctrl+F`, capped at 1,000 results).
- **Command Palette** — Fuzzy-searchable commands (`Ctrl+P` or `:`).
- **File Operations & Undo** — Create file/folder, rename, copy/cut/paste, confirmed delete, and Undo (`Ctrl+Z`).
- **Minimal footprint** — Only `crossterm` + minimal `ratatui` features (no `tokio`, `serde`, `chrono`, `regex`, or GPU stack).

## Benchmark (`target/release/litefiles`)

Measured on Linux x86_64 (release build, stripped):

| Metric | Result |
| :--- | :--- |
| Release binary size | **847 KB** |
| 10,000 files (read + metadata + natural sort) | **38.21 ms** \| Peak RSS: **10.12 MB** |
| 50,000 files (read + metadata + natural sort) | **210.78 ms** \| Peak RSS: **11.50 MB** |
| Idle polling | Adaptive (`500 ms` idle, `16 ms` while loading) |

## Download / Build

Prebuilt **Windows 11** (`litefiles-windows-x86_64.exe`) binaries are built automatically in the **Actions** tab on every push (and attached to **Releases** when a `v*` tag is pushed).

To build from source:

```bash
cargo build --release
./target/release/litefiles [path]

# Benchmark listing + natural sort on any folder
./target/release/litefiles --bench-list /path/to/folder
```

## `Win+A` Global Shortcut (Windows)

Built-in zero-dependency global hotkey daemon (uses Win32 `RegisterHotKey` directly):

```powershell
# Run in foreground to test
.\litefiles-windows-x86_64.exe --hotkey

# Install to Windows Startup so it runs silently on login
.\litefiles-windows-x86_64.exe --install-hotkey

# Remove from Windows Startup
.\litefiles-windows-x86_64.exe --uninstall-hotkey
```

> **Note:** Windows 11 reserves `Win+A` for **Quick Settings** by default. If Windows blocks `RegisterHotKey`, you can override `Win+A` cleanly with [AutoHotkey v2](https://www.autohotkey.com/):
> ```ahk
> #a::Run 'wt.exe -- "C:\path\to\litefiles-windows-x86_64.exe"'
> ```
> Or remap `Win+A` to run `litefiles` using Microsoft **PowerToys Keyboard Manager**.

## Keybindings

| Action | Key |
| :--- | :--- |
| Navigate / Open / Parent | `↑`/`↓`/`j`/`k`, `Enter`/`→`/`l`, `Backspace`/`←`/`h` |
| Preview (DirectLook-style) | `Space` |
| Tabs (New / Close / Switch) | `Ctrl+T` / `Ctrl+W` / `[` & `]` |
| Dual pane (Toggle / Switch) | `F2` or `Ctrl+\` / `Tab` |
| Copy / Move to opposite pane | `F5` / `F6` |
| Filter folder / Recursive search | `/` / `Ctrl+F` |
| Command palette | `Ctrl+P` or `:` |
| New file / folder / Rename / Delete | `n` / `N` / `r` / `d` (or `Del`) |
| Copy / Cut / Paste / Undo | `y` / `x` / `p` / `Ctrl+Z` |
| Sort cycle / reverse / Hidden / Help / Quit | `s` / `S` / `.` / `?` / `q` |

## License

MIT
