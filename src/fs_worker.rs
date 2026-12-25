use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

use crate::sort::{natural_cmp, SortKey};

#[derive(Debug, Clone)]
pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: u32,
}

pub enum WorkerRequest {
    LoadDir {
        pane: usize,
        tab: usize,
        generation: u64,
        path: PathBuf,
        show_hidden: bool,
        sort_key: SortKey,
        sort_desc: bool,
    },
    LoadPreview {
        generation: u64,
        path: PathBuf,
        max_bytes: usize,
        flags: crate::settings::PreviewFlags,
    },
    SearchRecursive {
        generation: u64,
        root: PathBuf,
        query: String,
        show_hidden: bool,
        max_results: usize,
    },
    LoadExplorerQuickAccess,
    LoadRecentFiles,
    LoadPdfPage {
        generation: u64,
        path: PathBuf,
        page_index: usize,
        max_width: u32,
    },
}

#[derive(Debug, Clone)]
pub enum PreviewKind {
    Image {
        orig_w: u32,
        orig_h: u32,
        thumb_w: usize,
        thumb_h: usize,
        rgba: Vec<u8>,
    },
    ShellPreview {
        thumb_w: usize,
        thumb_h: usize,
        rgba: Vec<u8>,
        label: String,
        details: Vec<String>,
    },
    Text {
        lines: Vec<String>,
        truncated: bool,
    },
    Directory {
        entries: Vec<String>,
        total_count: usize,
        truncated: bool,
    },
    ZipArchive {
        entries: Vec<(String, u64)>,
        total_count: usize,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
    Pdf {
        version: String,
        approx_pages: usize,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
    BinaryHex {
        magic_desc: String,
        hex_lines: Vec<String>,
    },
    Document {
        label: String,
        lines: Vec<String>,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
    Table {
        label: String,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        sheets: Vec<String>,
        truncated: bool,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PreviewData {
    pub path: PathBuf,
    pub kind: PreviewKind,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: u32,
}

pub enum WorkerResponse {
    DirLoaded {
        pane: usize,
        tab: usize,
        generation: u64,
        path: PathBuf,
        entries: Result<Vec<DirEntryItem>, String>,
        elapsed_ms: u64,
    },
    PreviewLoaded {
        generation: u64,
        data: PreviewData,
    },
    SearchFinished {
        generation: u64,
        root: PathBuf,
        query: String,
        results: Vec<PathBuf>,
        elapsed_ms: u64,
        capped: bool,
    },
    ExplorerQuickAccessLoaded {
        items: Vec<(String, PathBuf)>,
    },
    RecentFilesLoaded {
        items: Vec<DirEntryItem>,
    },
    PdfPageLoaded {
        generation: u64,
        path: PathBuf,
        page_index: usize,
        total_pages: usize,
        thumb_w: usize,
        thumb_h: usize,
        rgba: Vec<u8>,
    },
    PdfPageFailed {
        generation: u64,
        #[allow(dead_code)]
        path: PathBuf,
        reason: String,
    },
}

pub struct FsWorker {
    tx_io: Sender<WorkerRequest>,
    tx_preview: Sender<WorkerRequest>,
    tx_pdf: Sender<WorkerRequest>,
    rx: Receiver<WorkerResponse>,
    wake_ctx: Arc<std::sync::Mutex<Option<eframe::egui::Context>>>,
    pub dir_gen: [Arc<AtomicU64>; 2],
    pub preview_gen: Arc<AtomicU64>,
    pub pdf_gen: Arc<AtomicU64>,
    pub search_gen: Arc<AtomicU64>,
}

fn wake_ui(slot: &Arc<std::sync::Mutex<Option<eframe::egui::Context>>>) {
    if let Ok(guard) = slot.lock() {
        if let Some(ref ctx) = *guard {
            ctx.request_repaint();
        }
    }
}

impl FsWorker {
    pub fn set_wake_ctx(&self, ctx: &eframe::egui::Context) {
        if let Ok(mut guard) = self.wake_ctx.lock() {
            if guard.is_none() {
                *guard = Some(ctx.clone());
            }
        }
    }

    pub fn spawn() -> Self {
        let (io_tx, io_rx) = mpsc::channel::<WorkerRequest>();
        let (prev_tx, prev_rx) = mpsc::channel::<WorkerRequest>();
        let (pdf_tx, pdf_rx) = mpsc::channel::<WorkerRequest>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResponse>();

        let wake_ctx = Arc::new(std::sync::Mutex::new(None));
        let dir_gen = [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))];
        let preview_gen = Arc::new(AtomicU64::new(0));
        let pdf_gen = Arc::new(AtomicU64::new(0));
        let search_gen = Arc::new(AtomicU64::new(0));

        // Thread 1: Fast directory listing, recursive search & Explorer Quick Access
        let dg0 = Arc::clone(&dir_gen[0]);
        let dg1 = Arc::clone(&dir_gen[1]);
        let sg = Arc::clone(&search_gen);
        let io_res_tx = res_tx.clone();
        let io_wake = Arc::clone(&wake_ctx);
        thread::Builder::new()
            .name("litefiles-io".to_string())
            .spawn(move || {
                while let Ok(req) = io_rx.recv() {
                    match req {
                        WorkerRequest::LoadDir {
                            pane,
                            tab,
                            generation,
                            path,
                            show_hidden,
                            sort_key,
                            sort_desc,
                        } => {
                            let active_gen = if pane == 0 { &dg0 } else { &dg1 };
                            if active_gen.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let start = std::time::Instant::now();
                            let entries = read_dir_sorted(
                                &path,
                                show_hidden,
                                sort_key,
                                sort_desc,
                                Some((active_gen, generation)),
                            );
                            if active_gen.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let elapsed_ms = start.elapsed().as_millis() as u64;
                            let _ = io_res_tx.send(WorkerResponse::DirLoaded {
                                pane,
                                tab,
                                generation,
                                path,
                                entries,
                                elapsed_ms,
                            });
                            wake_ui(&io_wake);
                        }
                        WorkerRequest::SearchRecursive {
                            generation,
                            root,
                            query,
                            show_hidden,
                            max_results,
                        } => {
                            if sg.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let start = std::time::Instant::now();
                            let (results, capped) = search_recursive(
                                &root,
                                &query,
                                show_hidden,
                                max_results,
                                &sg,
                                generation,
                            );
                            if sg.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let elapsed_ms = start.elapsed().as_millis() as u64;
                            let _ = io_res_tx.send(WorkerResponse::SearchFinished {
                                generation,
                                root,
                                query,
                                results,
                                elapsed_ms,
                                capped,
                            });
                            wake_ui(&io_wake);
                        }
                        WorkerRequest::LoadExplorerQuickAccess => {
                            let items = crate::win_shell::read_explorer_quick_access();
                            let _ = io_res_tx.send(WorkerResponse::ExplorerQuickAccessLoaded { items });
                            wake_ui(&io_wake);
                        }
                        WorkerRequest::LoadRecentFiles => {
                            let items = read_recent_installed_files(30);
                            let _ = io_res_tx.send(WorkerResponse::RecentFilesLoaded { items });
                            wake_ui(&io_wake);
                        }
                        _ => {}
                    }
                }
            })
            .expect("failed to spawn IO worker thread");

        // Thread 2: Instant preview thread (Shell thumbnail / image / text / ZIP / hex)
        let pg = Arc::clone(&preview_gen);
        let prev_res_tx = res_tx.clone();
        let prev_wake = Arc::clone(&wake_ctx);
        thread::Builder::new()
            .name("litefiles-preview".to_string())
            .spawn(move || {
                while let Ok(mut req) = prev_rx.recv() {
                    // Drain any newer queued preview requests so fast arrow-key scrolling stays instant.
                    while let Ok(newer) = prev_rx.try_recv() {
                        req = newer;
                    }
                    if let WorkerRequest::LoadPreview {
                        generation,
                        path,
                        max_bytes,
                        flags,
                    } = req
                    {
                        if pg.load(AtomicOrdering::Relaxed) != generation {
                            continue;
                        }
                        let data = read_preview(&path, max_bytes, &flags);
                        if pg.load(AtomicOrdering::Relaxed) != generation {
                            continue;
                        }
                        let _ = prev_res_tx.send(WorkerResponse::PreviewLoaded { generation, data });
                        wake_ui(&prev_wake);
                    }
                }
            })
            .expect("failed to spawn preview worker thread");

        // Thread 3: Dedicated PDF multi-page renderer (never stalls folder/file previews)
        let pdf_g = Arc::clone(&pdf_gen);
        let pdf_wake = Arc::clone(&wake_ctx);
        thread::Builder::new()
            .name("litefiles-pdf".to_string())
            .spawn(move || {
                while let Ok(mut req) = pdf_rx.recv() {
                    // Drain stale queued PDF requests so we never spawn wasted PowerShell processes.
                    while let Ok(newer) = pdf_rx.try_recv() {
                        req = newer;
                    }
                    if let WorkerRequest::LoadPdfPage {
                        generation,
                        path,
                        page_index,
                        max_width,
                    } = req
                    {
                        if pdf_g.load(AtomicOrdering::Relaxed) != generation {
                            continue;
                        }
                        match crate::win_shell::render_pdf_page(&path, page_index, max_width) {
                            Ok((total_pages, thumb_w, thumb_h, rgba)) => {
                                if pdf_g.load(AtomicOrdering::Relaxed) == generation {
                                    let _ = res_tx.send(WorkerResponse::PdfPageLoaded {
                                        generation,
                                        path,
                                        page_index,
                                        total_pages,
                                        thumb_w,
                                        thumb_h,
                                        rgba,
                                    });
                                    wake_ui(&pdf_wake);
                                }
                            }
                            Err(reason) => {
                                if pdf_g.load(AtomicOrdering::Relaxed) == generation {
                                    let _ = res_tx.send(WorkerResponse::PdfPageFailed {
                                        generation,
                                        path,
                                        reason,
                                    });
                                    wake_ui(&pdf_wake);
                                }
                            }
                        }
                    }
                }
            })
            .expect("failed to spawn PDF worker thread");

        Self {
            tx_io: io_tx,
            tx_preview: prev_tx,
            tx_pdf: pdf_tx,
            rx: res_rx,
            wake_ctx,
            dir_gen,
            preview_gen,
            pdf_gen,
            search_gen,
        }
    }

    pub fn request_explorer_quick_access(&self) {
        let _ = self.tx_io.send(WorkerRequest::LoadExplorerQuickAccess);
    }

    pub fn request_recent_files(&self) {
        let _ = self.tx_io.send(WorkerRequest::LoadRecentFiles);
    }

    pub fn request_pdf_page(&self, path: PathBuf, page_index: usize, max_width: u32) -> u64 {
        let generation = self.pdf_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx_pdf.send(WorkerRequest::LoadPdfPage {
            generation,
            path,
            page_index,
            max_width,
        });
        generation
    }

    pub fn request_dir(
        &self,
        pane: usize,
        tab: usize,
        path: PathBuf,
        show_hidden: bool,
        sort_key: SortKey,
        sort_desc: bool,
    ) -> u64 {
        let generation = self.dir_gen[pane].fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx_io.send(WorkerRequest::LoadDir {
            pane,
            tab,
            generation,
            path,
            show_hidden,
            sort_key,
            sort_desc,
        });
        generation
    }

    pub fn request_preview(
        &self,
        path: PathBuf,
        max_bytes: usize,
        flags: crate::settings::PreviewFlags,
    ) -> u64 {
        let generation = self.preview_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx_preview.send(WorkerRequest::LoadPreview {
            generation,
            path,
            max_bytes,
            flags,
        });
        generation
    }

    pub fn request_search(&self, root: PathBuf, query: String, show_hidden: bool) -> u64 {
        let generation = self.search_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx_io.send(WorkerRequest::SearchRecursive {
            generation,
            root,
            query,
            show_hidden,
            max_results: 1_000,
        });
        generation
    }

    pub fn try_recv(&self) -> Option<WorkerResponse> {
        self.rx.try_recv().ok()
    }
}

pub fn read_dir_sorted(
    path: &Path,
    show_hidden: bool,
    sort_key: SortKey,
    sort_desc: bool,
    cancel: Option<(&AtomicU64, u64)>,
) -> Result<Vec<DirEntryItem>, String> {
    let rd = fs::read_dir(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut items = Vec::with_capacity(64);
    let mut count = 0usize;

    for entry_res in rd {
        count += 1;
        if count % 256 == 0 {
            if let Some((atom, generation)) = cancel {
                if atom.load(AtomicOrdering::Relaxed) != generation {
                    return Err("cancelled".to_string());
                }
            }
        }
        let Ok(entry) = entry_res else {
            continue;
        };
        let os_name = entry.file_name();
        let name = os_name.to_string_lossy().into_owned();
        let entry_path = entry.path();
        let meta = fs::symlink_metadata(&entry_path).ok();
        let is_hidden = is_hidden_from_meta(&name, meta.as_ref());
        if is_hidden && !show_hidden {
            continue;
        }
        let is_symlink = meta
            .as_ref()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let target_meta = if is_symlink {
            fs::metadata(&entry_path).ok().or(meta)
        } else {
            meta
        };
        let (is_dir, size, modified, created, mode) = match target_meta {
            Some(m) => {
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::PermissionsExt;
                    m.permissions().mode()
                };
                #[cfg(not(unix))]
                let mode = 0;
                (m.is_dir(), m.len(), m.modified().ok(), m.created().ok(), mode)
            }
            None => (false, 0, None, None, 0),
        };

        items.push(DirEntryItem {
            name,
            path: entry_path,
            is_dir,
            is_symlink,
            is_hidden,
            size,
            modified,
            created,
            mode,
        });
    }

    sort_entries(&mut items, sort_key, sort_desc);
    Ok(items)
}

#[cfg(windows)]
fn is_hidden_from_meta(name: &str, meta: Option<&fs::Metadata>) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    if name.starts_with('.') {
        return true;
    }
    meta.map(|m| (m.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0)
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn is_hidden_from_meta(name: &str, _meta: Option<&fs::Metadata>) -> bool {
    name.starts_with('.')
}

pub fn sort_entries(entries: &mut [DirEntryItem], sort_key: SortKey, sort_desc: bool) {
    entries.sort_unstable_by(|a, b| {
        match (a.is_dir, b.is_dir) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        let ord = match sort_key {
            SortKey::Name => natural_cmp(&a.name, &b.name),
            SortKey::Size => a.size.cmp(&b.size).then_with(|| natural_cmp(&a.name, &b.name)),
            SortKey::Modified => a
                .modified
                .cmp(&b.modified)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            SortKey::Created => a
                .created
                .or(a.modified)
                .cmp(&b.created.or(b.modified))
                .then_with(|| natural_cmp(&a.name, &b.name)),
        };
        if sort_desc { ord.reverse() } else { ord }
    });
}

/// Fast top-level scan of Downloads, Desktop, and Documents (including OneDrive redirections)
/// to surface recently downloaded/installed files in the Home view (~0% idle CPU).
pub fn read_recent_installed_files(limit: usize) -> Vec<DirEntryItem> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let onedrive = std::env::var_os("OneDrive")
        .or_else(|| std::env::var_os("OneDriveConsumer"))
        .or_else(|| std::env::var_os("OneDriveCommercial"))
        .map(PathBuf::from);

    let mut dirs = Vec::new();
    if let Some(h) = home {
        for sub in ["Downloads", "Desktop", "Documents"] {
            let p = h.join(sub);
            if p.is_dir() && !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    if let Some(od) = onedrive {
        for sub in ["Desktop", "Documents", "Downloads"] {
            let p = od.join(sub);
            if p.is_dir() && !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }

    let mut items = Vec::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry_res in rd.take(400) {
            let Ok(entry) = entry_res else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                continue;
            }
            if is_hidden_from_meta(&name, Some(&meta)) {
                continue;
            }
            let modified = meta.modified().ok();
            let created = meta.created().ok();
            items.push(DirEntryItem {
                name,
                path,
                is_dir: false,
                is_symlink: false,
                is_hidden: false,
                size: meta.len(),
                modified,
                created,
                mode: 0,
            });
        }
    }

    items.sort_unstable_by(|a, b| {
        b.created
            .or(b.modified)
            .cmp(&a.created.or(a.modified))
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    items.truncate(limit);
    items
}

fn read_preview(path: &Path, max_bytes: usize, flags: &crate::settings::PreviewFlags) -> PreviewData {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => {
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Error(e.to_string()),
                is_dir: false,
                is_symlink: false,
                size: 0,
                modified: None,
                mode: 0,
            };
        }
    };

    let is_symlink = meta.file_type().is_symlink();
    let eff_meta = if is_symlink {
        fs::metadata(path).unwrap_or(meta)
    } else {
        meta
    };
    let is_dir = eff_meta.is_dir();
    let size = eff_meta.len();
    let modified = eff_meta.modified().ok();
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        eff_meta.permissions().mode()
    };
    #[cfg(not(unix))]
    let mode = 0;

    if is_dir {
        let kind = match fs::read_dir(path) {
            Ok(rd) => {
                let mut entries = Vec::new();
                let mut total_count = 0usize;
                for item in rd.flatten() {
                    total_count += 1;
                    if entries.len() < 60 {
                        let name = item.file_name().to_string_lossy().into_owned();
                        let tag = item
                            .file_type()
                            .ok()
                            .map(|t| if t.is_dir() { "/" } else { "" })
                            .unwrap_or("");
                        entries.push(format!("{name}{tag}"));
                    }
                }
                entries.sort_by(|a, b| natural_cmp(a, b));
                PreviewKind::Directory {
                    truncated: total_count > entries.len(),
                    entries,
                    total_count,
                }
            }
            Err(e) => PreviewKind::Error(e.to_string()),
        };
        return PreviewData {
            path: path.to_path_buf(),
            kind,
            is_dir: true,
            is_symlink,
            size,
            modified,
            mode,
        };
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 0. Custom user preview handler plugins (.ini in %APPDATA%\litefiles\plugins)
    if let Some(plugin) = flags.find_plugin_for_ext(&ext) {
        if let Some(data) = run_custom_plugin(path, plugin, is_symlink, size, modified, mode) {
            return data;
        }
    }

    // 0b. Font preview (TTF, OTF, WOFF, WOFF2)
    if flags.fonts && matches!(ext.as_str(), "ttf" | "otf" | "woff" | "woff2") {
        let info = inspect_font(path, &ext);
        let thumb = crate::win_shell::get_shell_thumbnail(path, 384);
        return PreviewData {
            path: path.to_path_buf(),
            kind: PreviewKind::Document {
                label: format!("Font File (.{ext})"),
                lines: info,
                thumb,
            },
            is_dir: false,
            is_symlink,
            size,
            modified,
            mode,
        };
    }

    // 0c. Video & Audio preview (Shell frame / album-art thumbnail + media summary)
    if flags.media
        && matches!(
            ext.as_str(),
            "mp4"
                | "mkv"
                | "mov"
                | "avi"
                | "wmv"
                | "webm"
                | "m4v"
                | "flv"
                | "mp3"
                | "wav"
                | "flac"
                | "m4a"
                | "aac"
                | "ogg"
                | "opus"
                | "wma"
        )
    {
        let thumb = crate::win_shell::get_shell_thumbnail(path, 420);
        let is_video = matches!(
            ext.as_str(),
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "flv"
        );
        let label = if is_video { "Video File" } else { "Audio File" };
        let kind = if let Some((thumb_w, thumb_h, rgba)) = thumb {
            PreviewKind::ShellPreview {
                thumb_w,
                thumb_h,
                rgba,
                label: format!("{label} (.{ext})"),
                details: vec![
                    "Press Enter to play in default media player.".to_string(),
                ],
            }
        } else {
            PreviewKind::Document {
                label: format!("{label} (.{ext})"),
                lines: vec![
                    format!("Format: {}", ext.to_ascii_uppercase()),
                    "Press Enter to play in your default media player.".to_string(),
                ],
                thumb: None,
            }
        };
        return PreviewData {
            path: path.to_path_buf(),
            kind,
            is_dir: false,
            is_symlink,
            size,
            modified,
            mode,
        };
    }

    // 1. Image thumbnail preview (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, AVIF, HEIC, SVG, PSD, RAW...)
    // Prefer Windows Explorer's pre-cached thumbnail (1-5 ms) over full-res decode (250-600 ms).
    if flags.images
        && matches!(
            ext.as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "jfif"
                | "gif"
                | "webp"
                | "bmp"
                | "ico"
                | "tif"
                | "tiff"
                | "avif"
                | "heic"
                | "heif"
                | "svg"
                | "psd"
                | "tga"
                | "raw"
                | "cr2"
                | "nef"
                | "arw"
                | "dng"
        ) {
        let dims = image::image_dimensions(path).ok();
        if let Some((thumb_w, thumb_h, rgba)) = crate::win_shell::get_shell_thumbnail(path, 420) {
            let (orig_w, orig_h) = dims.unwrap_or((thumb_w as u32, thumb_h as u32));
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Image {
                    orig_w,
                    orig_h,
                    thumb_w,
                    thumb_h,
                    rgba,
                },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
            && size <= 16 * 1024 * 1024
        {
            if let Ok(img) = image::open(path) {
                let orig_w = img.width();
                let orig_h = img.height();
                let thumb = img
                    .resize(420, 420, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let thumb_w = thumb.width() as usize;
                let thumb_h = thumb.height() as usize;
                return PreviewData {
                    path: path.to_path_buf(),
                    kind: PreviewKind::Image {
                        orig_w,
                        orig_h,
                        thumb_w,
                        thumb_h,
                        rgba: thumb.into_raw(),
                    },
                    is_dir: false,
                    is_symlink,
                    size,
                    modified,
                    mode,
                };
            }
        }
    }

    // 2. CSV / TSV Spreadsheets (instant pure-Rust table preview)
    if flags.spreadsheets && matches!(ext.as_str(), "csv" | "tsv") {
        if let Some((headers, rows, truncated)) = parse_delimited_table(path, if ext == "tsv" { '\t' } else { ',' }, 60, 16) {
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Table {
                    label: if ext == "tsv" {
                        "TSV Spreadsheet".to_string()
                    } else {
                        "CSV Spreadsheet".to_string()
                    },
                    headers,
                    rows,
                    sheets: vec![if ext == "tsv" { "Sheet1".to_string() } else { "CSV".to_string() }],
                    truncated,
                    thumb: None,
                },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
    }

    // 3. Microsoft Office & OpenDocument (Word, Excel, PowerPoint, ODT, ODS, ODP)
    if flags.office
        && matches!(
            ext.as_str(),
            "docx" | "doc" | "xlsx" | "xls" | "xlsm" | "pptx" | "ppt" | "odt" | "ods" | "odp"
        ) {
        let shell_thumb = crate::win_shell::get_shell_thumbnail(path, 384);
        if let Some(office) = crate::win_shell::extract_office_preview(path) {
            let kind = match office {
                crate::win_shell::OfficeContent::Document {
                    label,
                    lines,
                    thumb: embedded,
                } => PreviewKind::Document {
                    label,
                    lines,
                    thumb: shell_thumb.or(embedded),
                },
                crate::win_shell::OfficeContent::Table {
                    label,
                    headers,
                    rows,
                    sheets,
                    thumb: embedded,
                } => {
                    let truncated = rows.len() >= 79;
                    PreviewKind::Table {
                        label,
                        headers,
                        rows,
                        sheets,
                        truncated,
                        thumb: shell_thumb.or(embedded),
                    }
                }
            };
            return PreviewData {
                path: path.to_path_buf(),
                kind,
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
        let label = match ext.as_str() {
            "docx" | "doc" | "odt" => "Word Document",
            "xlsx" | "xls" | "xlsm" | "ods" => "Excel Spreadsheet",
            "pptx" | "ppt" | "odp" => "PowerPoint Presentation",
            _ => "Office Document",
        };
        if let Some((thumb_w, thumb_h, rgba)) = shell_thumb {
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::ShellPreview {
                    thumb_w,
                    thumb_h,
                    rgba,
                    label: label.to_string(),
                    details: vec![format!("Extension: .{ext}")],
                },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
        return PreviewData {
            path: path.to_path_buf(),
            kind: PreviewKind::Document {
                label: format!("{label} (.{ext})"),
                lines: vec![
                    "Preview unavailable for this file (legacy binary, empty, or password-protected)."
                        .to_string(),
                    "Press Enter to open it in your default app.".to_string(),
                ],
                thumb: None,
            },
            is_dir: false,
            is_symlink,
            size,
            modified,
            mode,
        };
    }

    // 4. ZIP-based archives (zip, jar, apk, epub, cbz)
    if flags.archives && matches!(ext.as_str(), "zip" | "jar" | "apk" | "epub" | "cbz") {
        let thumb = if matches!(ext.as_str(), "epub" | "cbz") {
            crate::win_shell::get_shell_thumbnail(path, 384)
        } else {
            None
        };
        if let Some((entries, total_count)) = read_zip_central_dir(path, 80) {
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::ZipArchive { entries, total_count, thumb },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
    }

    // 5. PDF header (instant cached page 1 if previously rendered; live pages load on litefiles-pdf)
    if flags.pdf && ext == "pdf" {
        if let Some((version, approx_pages)) = inspect_pdf(path) {
            let thumb = crate::win_shell::get_cached_pdf_page0(path);
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Pdf { version, approx_pages, thumb },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
    }

    // 4. Text or Native Windows Shell Thumbnail / Universal Hex preview
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Error(e.to_string()),
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            };
        }
    };

    let to_read = max_bytes.min(size as usize);
    let mut buf = vec![0u8; to_read];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    let truncated = (size as usize) > max_bytes;
    let is_binary = buf.iter().take(4096).any(|&b| b == 0);

    let kind = if is_binary {
        let magic_desc = describe_magic(&buf, &ext).to_string();
        if let Some((thumb_w, thumb_h, rgba)) = crate::win_shell::get_shell_thumbnail(path, 384) {
            PreviewKind::ShellPreview {
                thumb_w,
                thumb_h,
                rgba,
                label: magic_desc,
                details: vec![format!("Extension: .{}", if ext.is_empty() { "none" } else { ext.as_str() })],
            }
        } else if flags.hex {
            PreviewKind::BinaryHex {
                magic_desc,
                hex_lines: format_hex_dump(&buf[..buf.len().min(512)]),
            }
        } else {
            PreviewKind::Document {
                label: magic_desc,
                lines: vec!["Binary hex preview is disabled in Settings.".to_string()],
                thumb: None,
            }
        }
    } else if flags.text {
        let text = String::from_utf8_lossy(&buf);
        let lines: Vec<String> = text.lines().take(350).map(|l| l.to_string()).collect();
        PreviewKind::Text { lines, truncated }
    } else {
        PreviewKind::Document {
            label: "Text Preview".to_string(),
            lines: vec!["Text/code preview is disabled in Settings.".to_string()],
            thumb: None,
        }
    };

    PreviewData {
        path: path.to_path_buf(),
        kind,
        is_dir: false,
        is_symlink,
        size,
        modified,
        mode,
    }
}

fn describe_magic(buf: &[u8], ext: &str) -> &'static str {
    if buf.starts_with(b"MZ") {
        return "Windows Executable / DLL (PE)";
    }
    if buf.starts_with(b"\x7fELF") {
        return "Linux Executable (ELF)";
    }
    if buf.starts_with(b"%PDF-") {
        return "PDF Document";
    }
    if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "PNG Image";
    }
    if buf.starts_with(b"\xff\xd8\xff") {
        return "JPEG Image";
    }
    if buf.starts_with(b"PK\x03\x04") {
        return "ZIP Archive / Package";
    }
    if buf.starts_with(b"Rar!") {
        return "RAR Archive";
    }
    if buf.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return "7-Zip Archive";
    }
    if buf.starts_with(b"ID3") || buf.starts_with(b"\xff\xfb") {
        return "MP3 Audio";
    }
    if buf.len() > 8 && &buf[4..8] == b"ftyp" {
        return "MP4 / MOV Media Container";
    }
    if buf.starts_with(b"\x1aE\xdf\xa3") {
        return "MKV / WebM Video";
    }
    if buf.starts_with(b"SQLite format 3") {
        return "SQLite Database";
    }
    if ext.is_empty() {
        "Binary Data"
    } else {
        "Binary File"
    }
}

fn format_hex_dump(bytes: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    for (i, chunk) in bytes.chunks(16).enumerate() {
        let mut hex = String::with_capacity(48);
        let mut ascii = String::with_capacity(16);
        for (j, &b) in chunk.iter().enumerate() {
            hex.push_str(&format!("{b:02x} "));
            if j == 7 {
                hex.push(' ');
            }
            let c = if (0x20..=0x7e).contains(&b) { b as char } else { '.' };
            ascii.push(c);
        }
        lines.push(format!("{:04x}: {:<49} |{}|", i * 16, hex, ascii));
    }
    lines
}

fn inspect_font(path: &Path, ext: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let format_name = match ext {
        "ttf" => "TrueType Font (TTF)",
        "otf" => "OpenType Font (OTF)",
        "woff" => "Web Open Font Format (WOFF)",
        "woff2" => "Web Open Font Format 2 (WOFF2)",
        _ => "Font File",
    };
    lines.push(format!("Format: {format_name}"));
    if let Ok(mut f) = File::open(path) {
        let mut buf = vec![0u8; 64 * 1024];
        if let Ok(n) = f.read(&mut buf) {
            buf.truncate(n);
            if let Some((family, style)) = parse_sfnt_names(&buf) {
                lines.push(format!("Family: {family}"));
                if !style.is_empty() {
                    lines.push(format!("Style:  {style}"));
                }
            }
        }
    }
    lines.push(String::new());
    lines.push("Sample:".to_string());
    lines.push("ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_string());
    lines.push("abcdefghijklmnopqrstuvwxyz".to_string());
    lines.push("0123456789  !@#$%&*()-+=?".to_string());
    lines.push("The quick brown fox jumps over the lazy dog.".to_string());
    lines.push(String::new());
    lines.push("Press Enter to install or preview in Windows Font Viewer.".to_string());
    lines
}

fn parse_sfnt_names(buf: &[u8]) -> Option<(String, String)> {
    if buf.len() < 12 {
        return None;
    }
    let sig = &buf[0..4];
    if sig != b"\x00\x01\x00\x00" && sig != b"OTTO" && sig != b"true" {
        return None;
    }
    let num_tables = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let mut name_offset = None;
    let mut name_len = 0usize;
    for i in 0..num_tables {
        let off = 12 + i * 16;
        if off + 16 > buf.len() {
            break;
        }
        if &buf[off..off + 4] == b"name" {
            name_offset = Some(u32::from_be_bytes([buf[off + 8], buf[off + 9], buf[off + 10], buf[off + 11]]) as usize);
            name_len = u32::from_be_bytes([buf[off + 12], buf[off + 13], buf[off + 14], buf[off + 15]]) as usize;
            break;
        }
    }
    let start = name_offset?;
    if start + 6 > buf.len() {
        return None;
    }
    let count = u16::from_be_bytes([buf[start + 2], buf[start + 3]]) as usize;
    let str_off = start + u16::from_be_bytes([buf[start + 4], buf[start + 5]]) as usize;
    let table_end = (start + name_len).min(buf.len());
    let mut family = String::new();
    let mut style = String::new();

    for i in 0..count {
        let rec = start + 6 + i * 12;
        if rec + 12 > table_end {
            break;
        }
        let platform_id = u16::from_be_bytes([buf[rec], buf[rec + 1]]);
        let name_id = u16::from_be_bytes([buf[rec + 6], buf[rec + 7]]);
        let len = u16::from_be_bytes([buf[rec + 8], buf[rec + 9]]) as usize;
        let off = u16::from_be_bytes([buf[rec + 10], buf[rec + 11]]) as usize;
        let s = str_off + off;
        if s + len > buf.len() || (name_id != 1 && name_id != 2) {
            continue;
        }
        let decoded = if platform_id == 3 {
            let units: Vec<u16> = buf[s..s + len]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        } else if platform_id == 1 {
            String::from_utf8_lossy(&buf[s..s + len]).into_owned()
        } else {
            continue;
        };
        let clean = decoded.trim().to_string();
        if clean.is_empty() {
            continue;
        }
        if name_id == 1 && family.is_empty() {
            family = clean;
        } else if name_id == 2 && style.is_empty() {
            style = clean;
        }
        if !family.is_empty() && !style.is_empty() {
            break;
        }
    }
    if family.is_empty() { None } else { Some((family, style)) }
}

fn run_custom_plugin(
    path: &Path,
    plugin: &crate::settings::CustomPlugin,
    is_symlink: bool,
    size: u64,
    modified: Option<SystemTime>,
    mode: u32,
) -> Option<PreviewData> {
    let out_file = std::env::temp_dir().join(format!(
        "litefiles_plugin_{}.png",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let cmd_str = plugin
        .command
        .replace("{path}", &path.to_string_lossy())
        .replace("{out}", &out_file.to_string_lossy());
    #[cfg(windows)]
    let output = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args(["/C", &cmd_str])
            .creation_flags(0x0800_0000 | 0x0000_4000)
            .output()
            .ok()?
    };
    #[cfg(not(windows))]
    let output = std::process::Command::new("sh")
        .args(["-c", &cmd_str])
        .output()
        .ok()?;

    if out_file.is_file() {
        if let Ok(img) = image::open(&out_file) {
            let thumb = img
                .resize(640, 640, image::imageops::FilterType::Triangle)
                .to_rgba8();
            let _ = fs::remove_file(&out_file);
            return Some(PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::ShellPreview {
                    thumb_w: thumb.width() as usize,
                    thumb_h: thumb.height() as usize,
                    rgba: thumb.into_raw(),
                    label: format!("Plugin: {}", plugin.name),
                    details: Vec::new(),
                },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            });
        }
        let _ = fs::remove_file(&out_file);
    }

    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        let lines: Vec<String> = text.lines().take(350).map(|l| l.to_string()).collect();
        if !lines.is_empty() {
            return Some(PreviewData {
                path: path.to_path_buf(),
                kind: PreviewKind::Document {
                    label: format!("Plugin: {}", plugin.name),
                    lines,
                    thumb: None,
                },
                is_dir: false,
                is_symlink,
                size,
                modified,
                mode,
            });
        }
    }
    None
}

fn parse_delimited_table(
    path: &Path,
    delim: char,
    max_rows: usize,
    max_cols: usize,
) -> Option<(Vec<String>, Vec<Vec<String>>, bool)> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    if n == 0 {
        return None;
    }
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if rows.len() >= max_rows + 1 {
            truncated = true;
            break;
        }
        let mut cells = Vec::new();
        let mut cur = String::new();
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if in_quotes && chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            } else if c == delim && !in_quotes {
                if cells.len() < max_cols {
                    cells.push(cur.trim().to_string());
                }
                cur.clear();
            } else {
                cur.push(c);
            }
        }
        if cells.len() < max_cols {
            cells.push(cur.trim().to_string());
        }
        rows.push(cells);
    }

    if rows.is_empty() {
        return None;
    }
    let headers = rows.remove(0);
    Some((headers, rows, truncated))
}

fn inspect_pdf(path: &Path) -> Option<(String, usize)> {
    let mut f = File::open(path).ok()?;
    let mut hdr = [0u8; 16];
    let n = f.read(&mut hdr).ok()?;
    if n < 8 || !hdr.starts_with(b"%PDF-") {
        return None;
    }
    let version: String = hdr[5..n]
        .iter()
        .take_while(|&&b| b.is_ascii_digit() || b == b'.')
        .map(|&b| b as char)
        .collect();
    let version = if version.is_empty() { "1.x".to_string() } else { version };

    // Fast scan up to 256 KB for page count estimate (keeps RAM tiny)
    let cap = 256 * 1024usize;
    let mut data = Vec::new();
    f.seek(SeekFrom::Start(0)).ok()?;
    let _ = f.take(cap as u64).read_to_end(&mut data);
    let needle = b"/Type /Page";
    let needle_compact = b"/Type/Page";
    let mut pages = 0usize;
    for pat in [needle.as_slice(), needle_compact.as_slice()] {
        let mut pos = 0;
        while let Some(found) = data[pos..].windows(pat.len()).position(|w| w == pat) {
            let end = pos + found + pat.len();
            // Exclude `/Type /Pages`
            if data.get(end).copied() != Some(b's') {
                pages += 1;
            }
            pos = end;
        }
    }
    Some((version, pages))
}

/// Zero-dependency ZIP central directory reader.
fn read_zip_central_dir(path: &Path, max_entries: usize) -> Option<(Vec<(String, u64)>, usize)> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let tail_len = file_len.min(65_557);
    f.seek(SeekFrom::Start(file_len - tail_len)).ok()?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail).ok()?;

    // Find End of Central Directory (PK\x05\x06) from end
    let eocd_pos = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")?;
    if eocd_pos + 22 > tail.len() {
        return None;
    }
    let cd_size = u32::from_le_bytes(tail[eocd_pos + 12..eocd_pos + 16].try_into().ok()?) as u64;
    let cd_offset = u32::from_le_bytes(tail[eocd_pos + 16..eocd_pos + 20].try_into().ok()?) as u64;
    if cd_offset + cd_size > file_len {
        return None;
    }

    f.seek(SeekFrom::Start(cd_offset)).ok()?;
    let read_sz = cd_size.min(512 * 1024) as usize;
    let mut cd = vec![0u8; read_sz];
    let n = f.read(&mut cd).ok()?;
    cd.truncate(n);

    let mut pos = 0usize;
    let mut entries = Vec::new();
    let mut total_count = 0usize;
    while pos + 46 <= cd.len() && &cd[pos..pos + 4] == b"PK\x01\x02" {
        let uncomp_size = u32::from_le_bytes(cd[pos + 24..pos + 28].try_into().ok()?) as u64;
        let name_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().ok()?) as usize;
        let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().ok()?) as usize;
        let comment_len = u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().ok()?) as usize;
        let name_end = pos + 46 + name_len;
        if name_end > cd.len() {
            break;
        }
        total_count += 1;
        if entries.len() < max_entries {
            let name = String::from_utf8_lossy(&cd[pos + 46..name_end]).into_owned();
            entries.push((name, uncomp_size));
        }
        pos = name_end + extra_len + comment_len;
    }

    Some((entries, total_count))
}

fn search_recursive(
    root: &Path,
    query: &str,
    show_hidden: bool,
    max_results: usize,
    cancel: &AtomicU64,
    generation: u64,
) -> (Vec<PathBuf>, bool) {
    let q_lower = query.to_ascii_lowercase();
    let mut results = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited = 0usize;
    let mut capped = false;

    while let Some(dir) = stack.pop() {
        if cancel.load(AtomicOrdering::Relaxed) != generation {
            return (Vec::new(), false);
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            visited += 1;
            if visited % 512 == 0 && cancel.load(AtomicOrdering::Relaxed) != generation {
                return (Vec::new(), false);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if name.to_ascii_lowercase().contains(&q_lower) {
                results.push(path.clone());
                if results.len() >= max_results {
                    capped = true;
                    return (results, capped);
                }
            }
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() && !ft.is_symlink() {
                    stack.push(path);
                }
            }
        }
    }

    results.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    (results, capped)
}

pub fn copy_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Err("Source and destination are identical".to_string());
    }
    let meta = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_dir() {
        fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        for entry in fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let child_dst = dst.join(entry.file_name());
            copy_recursive(&entry.path(), &child_dst)?;
        }
    } else {
        fs::copy(src, dst).map_err(|e| format!("Copy failed: {e}"))?;
    }
    Ok(())
}

pub fn move_path(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_recursive(src, dst)?;
            remove_path(src)
        }
    }
}

pub fn remove_path(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Remove dir failed: {e}"))
    } else {
        fs::remove_file(path).map_err(|e| format!("Remove file failed: {e}"))
    }
}
