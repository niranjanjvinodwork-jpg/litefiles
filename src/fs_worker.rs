use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::Read;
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
    },
    SearchRecursive {
        generation: u64,
        root: PathBuf,
        query: String,
        show_hidden: bool,
        max_results: usize,
    },
}

#[derive(Debug)]
pub struct PreviewData {
    pub path: PathBuf,
    pub lines: Vec<String>,
    pub is_dir: bool,
    pub is_binary: bool,
    pub truncated: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: u32,
    pub is_symlink: bool,
    pub error: Option<String>,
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
}

pub struct FsWorker {
    tx: Sender<WorkerRequest>,
    rx: Receiver<WorkerResponse>,
    pub dir_gen: [Arc<AtomicU64>; 2],
    pub preview_gen: Arc<AtomicU64>,
    pub search_gen: Arc<AtomicU64>,
}

impl FsWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<WorkerRequest>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResponse>();

        let dir_gen = [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))];
        let preview_gen = Arc::new(AtomicU64::new(0));
        let search_gen = Arc::new(AtomicU64::new(0));

        let dg0 = Arc::clone(&dir_gen[0]);
        let dg1 = Arc::clone(&dir_gen[1]);
        let pg = Arc::clone(&preview_gen);
        let sg = Arc::clone(&search_gen);

        thread::Builder::new()
            .name("litefiles-io".to_string())
            .spawn(move || {
                while let Ok(req) = req_rx.recv() {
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
                            let _ = res_tx.send(WorkerResponse::DirLoaded {
                                pane,
                                tab,
                                generation,
                                path,
                                entries,
                                elapsed_ms,
                            });
                        }
                        WorkerRequest::LoadPreview {
                            generation,
                            path,
                            max_bytes,
                        } => {
                            if pg.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let data = read_preview(&path, max_bytes);
                            if pg.load(AtomicOrdering::Relaxed) != generation {
                                continue;
                            }
                            let _ = res_tx.send(WorkerResponse::PreviewLoaded { generation, data });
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
                            let _ = res_tx.send(WorkerResponse::SearchFinished {
                                generation,
                                root,
                                query,
                                results,
                                elapsed_ms,
                                capped,
                            });
                        }
                    }
                }
            })
            .expect("failed to spawn IO worker thread");

        Self {
            tx: req_tx,
            rx: res_rx,
            dir_gen,
            preview_gen,
            search_gen,
        }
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
        let _ = self.tx.send(WorkerRequest::LoadDir {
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

    pub fn request_preview(&self, path: PathBuf, max_bytes: usize) -> u64 {
        let generation = self.preview_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx.send(WorkerRequest::LoadPreview {
            generation,
            path,
            max_bytes,
        });
        generation
    }

    pub fn request_search(&self, root: PathBuf, query: String, show_hidden: bool) -> u64 {
        let generation = self.search_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let _ = self.tx.send(WorkerRequest::SearchRecursive {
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
        let is_hidden = name.starts_with('.');
        if is_hidden && !show_hidden {
            continue;
        }
        let entry_path = entry.path();
        let meta = fs::symlink_metadata(&entry_path).ok();
        let is_symlink = meta
            .as_ref()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let target_meta = if is_symlink {
            fs::metadata(&entry_path).ok().or(meta.clone())
        } else {
            meta
        };
        let (is_dir, size, modified, mode) = match target_meta {
            Some(m) => {
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::PermissionsExt;
                    m.permissions().mode()
                };
                #[cfg(not(unix))]
                let mode = 0;
                (m.is_dir(), m.len(), m.modified().ok(), mode)
            }
            None => (false, 0, None, 0),
        };

        items.push(DirEntryItem {
            name,
            path: entry_path,
            is_dir,
            is_symlink,
            is_hidden,
            size,
            modified,
            mode,
        });
    }

    sort_entries(&mut items, sort_key, sort_desc);
    Ok(items)
}

pub fn sort_entries(entries: &mut [DirEntryItem], sort_key: SortKey, sort_desc: bool) {
    entries.sort_unstable_by(|a, b| {
        // Folders always come first for fast scanning (matches RustyFiles / Explorer)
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
        };
        if sort_desc { ord.reverse() } else { ord }
    });
}

fn read_preview(path: &Path, max_bytes: usize) -> PreviewData {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => {
            return PreviewData {
                path: path.to_path_buf(),
                lines: vec![],
                is_dir: false,
                is_binary: false,
                truncated: false,
                size: 0,
                modified: None,
                mode: 0,
                is_symlink: false,
                error: Some(e.to_string()),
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
        let mut lines = Vec::new();
        let mut truncated = false;
        match fs::read_dir(path) {
            Ok(rd) => {
                for (idx, item) in rd.flatten().enumerate() {
                    if idx >= 40 {
                        truncated = true;
                        break;
                    }
                    let name = item.file_name().to_string_lossy().into_owned();
                    let tag = item
                        .file_type()
                        .ok()
                        .map(|t| if t.is_dir() { "/" } else { "" })
                        .unwrap_or("");
                    lines.push(format!("{name}{tag}"));
                }
                lines.sort_by(|a, b| natural_cmp(a, b));
            }
            Err(e) => {
                return PreviewData {
                    path: path.to_path_buf(),
                    lines: vec![],
                    is_dir: true,
                    is_binary: false,
                    truncated: false,
                    size,
                    modified,
                    mode,
                    is_symlink,
                    error: Some(e.to_string()),
                };
            }
        }
        return PreviewData {
            path: path.to_path_buf(),
            lines,
            is_dir: true,
            is_binary: false,
            truncated,
            size,
            modified,
            mode,
            is_symlink,
            error: None,
        };
    }

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return PreviewData {
                path: path.to_path_buf(),
                lines: vec![],
                is_dir: false,
                is_binary: false,
                truncated: false,
                size,
                modified,
                mode,
                is_symlink,
                error: Some(e.to_string()),
            };
        }
    };

    let to_read = max_bytes.min(size as usize);
    let mut buf = vec![0u8; to_read];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    let truncated = (size as usize) > max_bytes;
    let is_binary = buf.iter().take(4096).any(|&b| b == 0);

    let lines = if is_binary {
        vec!["<binary file — preview skipped>".to_string()]
    } else {
        let text = String::from_utf8_lossy(&buf);
        text.lines().take(200).map(|l| l.to_string()).collect()
    };

    PreviewData {
        path: path.to_path_buf(),
        lines,
        is_dir: false,
        is_binary,
        truncated,
        size,
        modified,
        mode,
        is_symlink,
        error: None,
    }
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

/// Copy a file or directory recursively.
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

/// Move a file or directory with cross-filesystem fallback.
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
