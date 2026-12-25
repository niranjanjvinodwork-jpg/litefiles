use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::fs_worker::{
    copy_recursive, move_path, remove_path, sort_entries, DirEntryItem, FsWorker, PreviewData,
    WorkerResponse,
};
use crate::sort::SortKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Details,
    Grid,
}

pub struct TabState {
    pub path: PathBuf,
    pub history_back: Vec<PathBuf>,
    pub history_forward: Vec<PathBuf>,
    pub entries: Vec<DirEntryItem>,
    pub visible_indices: Vec<usize>,
    pub selected: usize,
    pub sort_key: SortKey,
    pub sort_desc: bool,
    pub show_hidden: bool,
    pub filter: String,
    pub loading: bool,
    pub last_gen: u64,
    pub last_load_ms: Option<u64>,
    pub error: Option<String>,
    pub editing_path: bool,
    pub path_input: String,
}

impl TabState {
    pub fn new(path: PathBuf) -> Self {
        let path_input = path.to_string_lossy().into_owned();
        Self {
            path,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            entries: Vec::new(),
            visible_indices: Vec::new(),
            selected: 0,
            sort_key: SortKey::Name,
            sort_desc: false,
            show_hidden: false,
            filter: String::new(),
            loading: true,
            last_gen: 0,
            last_load_ms: None,
            error: None,
            editing_path: false,
            path_input,
        }
    }

    pub fn title(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    pub fn recompute_filter(&mut self) {
        if self.filter.is_empty() {
            self.visible_indices = (0..self.entries.len()).collect();
        } else {
            let q = self.filter.to_ascii_lowercase();
            self.visible_indices = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.name.to_ascii_lowercase().contains(&q))
                .map(|(i, _)| i)
                .collect();
        }
        if self.visible_indices.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.visible_indices.len() {
            self.selected = self.visible_indices.len() - 1;
        }
    }

    pub fn selected_entry(&self) -> Option<&DirEntryItem> {
        let idx = *self.visible_indices.get(self.selected)?;
        self.entries.get(idx)
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.visible_indices.len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, (len - 1) as isize);
        self.selected = next as usize;
    }

    pub fn resort(&mut self) {
        sort_entries(&mut self.entries, self.sort_key, self.sort_desc);
        self.recompute_filter();
    }
}

pub struct PaneState {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
}

impl PaneState {
    pub fn new(start_path: PathBuf) -> Self {
        Self {
            tabs: vec![TabState::new(start_path)],
            active_tab: 0,
        }
    }

    pub fn tab(&self) -> &TabState {
        &self.tabs[self.active_tab]
    }

    pub fn tab_mut(&mut self) -> &mut TabState {
        &mut self.tabs[self.active_tab]
    }
}

#[derive(Debug, Clone)]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
pub struct Clipboard {
    pub path: PathBuf,
    pub mode: ClipboardMode,
}

#[derive(Debug, Clone)]
pub enum UndoAction {
    Rename { from: PathBuf, to: PathBuf },
    Move { from: PathBuf, to: PathBuf },
    CreateFile { path: PathBuf },
    CreateDir { path: PathBuf },
}

#[derive(Debug, Clone)]
pub enum InputKind {
    NewFile,
    NewDir,
    Rename { target: PathBuf },
    SearchQuery,
}

#[derive(Debug, Clone)]
pub struct InputModal {
    pub kind: InputKind,
    pub title: String,
    pub prompt: String,
    pub value: String,
    pub focus_requested: bool,
}

#[derive(Debug, Clone)]
pub struct ConfirmModal {
    pub title: String,
    pub message: String,
    pub delete_target: PathBuf,
}

#[derive(Debug, Default)]
pub struct SearchState {
    pub active: bool,
    pub root: PathBuf,
    pub query: String,
    pub results: Vec<PathBuf>,
    pub loading: bool,
    pub last_gen: u64,
    pub elapsed_ms: Option<u64>,
    pub capped: bool,
}

#[derive(Default)]
pub struct PreviewState {
    pub enabled: bool,
    pub loading: bool,
    pub last_gen: u64,
    pub pdf_last_gen: u64,
    pub data: Option<PreviewData>,
    pub texture: Option<(PathBuf, eframe::egui::TextureHandle)>,
    pub pdf_page: usize,
    pub pdf_total_pages: usize,
    pub pdf_loading: bool,
    pub pdf_error: Option<String>,
    pub pdf_last_path: Option<PathBuf>,
    pub pdf_texture: Option<(PathBuf, usize, eframe::egui::TextureHandle)>,
    pub cache: std::collections::VecDeque<PreviewData>,
}

#[derive(Debug, Clone)]
pub struct PropertiesInfo {
    pub name: String,
    pub path: PathBuf,
    pub type_label: String,
    pub size: u64,
    pub created: Option<std::time::SystemTime>,
    pub modified: Option<std::time::SystemTime>,
    pub accessed: Option<std::time::SystemTime>,
    pub readonly: bool,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickIcon {
    Home,
    Gallery,
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Videos,
    Music,
    OneDrive,
    Folder,
    Recent,
    Drive,
    Network,
}

#[derive(Debug, Clone)]
pub struct QuickItem {
    pub label: String,
    pub path: PathBuf,
    pub icon: QuickIcon,
    #[allow(dead_code)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct PaletteCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
}

pub const PALETTE_COMMANDS: &[PaletteCommand] = &[
    PaletteCommand { id: "new_tab", label: "New tab", shortcut: "Ctrl+T" },
    PaletteCommand { id: "close_tab", label: "Close tab", shortcut: "Ctrl+W" },
    PaletteCommand { id: "toggle_dual", label: "Toggle dual pane", shortcut: "F2 / Ctrl+\\" },
    PaletteCommand { id: "toggle_preview", label: "Toggle Preview panel", shortcut: "" },
    PaletteCommand { id: "toggle_view", label: "Toggle Details / Grid view", shortcut: "Ctrl+Shift+V" },
    PaletteCommand { id: "toggle_hidden", label: "Toggle hidden files", shortcut: "." },
    PaletteCommand { id: "select_all", label: "Select all items", shortcut: "Ctrl+A" },
    PaletteCommand { id: "open_terminal", label: "Open folder in Terminal", shortcut: "" },
    PaletteCommand { id: "reveal_explorer", label: "Reveal in Windows Explorer", shortcut: "" },
    PaletteCommand { id: "properties", label: "Properties", shortcut: "Alt+Enter" },
    PaletteCommand { id: "sort_name", label: "Sort by Name", shortcut: "" },
    PaletteCommand { id: "sort_size", label: "Sort by Size", shortcut: "" },
    PaletteCommand { id: "sort_modified", label: "Sort by Date Modified", shortcut: "" },
    PaletteCommand { id: "sort_reverse", label: "Reverse sort order", shortcut: "" },
    PaletteCommand { id: "search", label: "Search subfolders recursively", shortcut: "Ctrl+F" },
    PaletteCommand { id: "new_file", label: "New file", shortcut: "Ctrl+N" },
    PaletteCommand { id: "new_dir", label: "New folder", shortcut: "Ctrl+Shift+N" },
    PaletteCommand { id: "rename", label: "Rename selected item", shortcut: "" },
    PaletteCommand { id: "copy_other", label: "Copy to other pane", shortcut: "F5" },
    PaletteCommand { id: "move_other", label: "Move to other pane", shortcut: "F6" },
    PaletteCommand { id: "undo", label: "Undo last action", shortcut: "Ctrl+Z" },
    PaletteCommand { id: "delete", label: "Delete selected item(s)", shortcut: "Delete" },
    PaletteCommand { id: "refresh", label: "Refresh current folder", shortcut: "Ctrl+R" },
    PaletteCommand { id: "settings", label: "Settings & Plugins", shortcut: "Ctrl+," },
    PaletteCommand { id: "convert", label: "Convert selected file (Format Wheel)", shortcut: "Ctrl+Shift+C" },
];

pub struct App {
    pub panes: [PaneState; 2],
    pub active_pane: usize,
    pub dual_pane: bool,
    pub view_mode: ViewMode,
    pub show_sidebar: bool,
    pub preview: PreviewState,
    pub quicklook_open: bool,
    pub standalone_quicklook: bool,
    pub settings: crate::settings::Settings,
    pub settings_open: bool,
    pub convert_wheel_open: bool,
    pub convert_wheel_opened_at: Option<Instant>,
    pub convert_wheel_back: bool,
    pub convert_wheel_center: eframe::egui::Pos2,
    pub convert_files: Vec<PathBuf>,
    pub convert_rx: Option<std::sync::mpsc::Receiver<Vec<crate::convert::ConvertResult>>>,
    pub convert_target_label: String,
    pub convert_started_at: Option<Instant>,
    pub convert_done_until: Option<(Instant, bool, String)>,
    pub pending_select_path: Option<PathBuf>,
    pub ctrl_down_prev: bool,
    pub ctrl_used_combo: bool,
    pub search: SearchState,
    pub clipboard: Option<Clipboard>,
    pub undo_stack: Vec<UndoAction>,
    pub input: Option<InputModal>,
    pub confirm: Option<ConfirmModal>,
    pub properties: Option<PropertiesInfo>,
    pub multi_selected: HashSet<PathBuf>,
    #[allow(dead_code)]
    pub tags: HashMap<PathBuf, u8>,
    pub dragging: Option<PathBuf>,
    pub sys_icons: HashMap<String, Option<eframe::egui::TextureHandle>>,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_focus: bool,
    pub top_items: Vec<QuickItem>,
    pub quick_access: Vec<QuickItem>,
    pub drives: Vec<QuickItem>,
    pub home_view_open: bool,
    pub recent_items: Vec<crate::fs_worker::DirEntryItem>,
    pub update_status: crate::updater::UpdateStatus,
    pub update_rx: Option<std::sync::mpsc::Receiver<crate::updater::UpdateStatus>>,
    pub status: Option<(String, Instant, bool)>,
    pub worker: FsWorker,
}

pub fn clean_canonical(path: &Path) -> PathBuf {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        if let Some(s) = canon.to_str() {
            if let Some(stripped) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(stripped);
            }
        }
    }
    canon
}

pub fn file_type_label(entry: &DirEntryItem) -> String {
    if entry.is_dir {
        return "Folder".to_string();
    }
    if entry.is_symlink {
        return "Shortcut".to_string();
    }
    match entry.path.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{} file", ext.to_ascii_uppercase()),
        _ => "File".to_string(),
    }
}

pub fn icon_for_folder(label: &str) -> QuickIcon {
    match label.to_ascii_lowercase().as_str() {
        "home" => QuickIcon::Home,
        "gallery" => QuickIcon::Gallery,
        "desktop" => QuickIcon::Desktop,
        "downloads" => QuickIcon::Downloads,
        "documents" => QuickIcon::Documents,
        "pictures" => QuickIcon::Pictures,
        "videos" => QuickIcon::Videos,
        "music" => QuickIcon::Music,
        "recent" => QuickIcon::Recent,
        s if s.contains("onedrive") || s.contains("personal") => QuickIcon::OneDrive,
        _ => QuickIcon::Folder,
    }
}

pub fn top_sidebar_items() -> Vec<QuickItem> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let onedrive = std::env::var_os("OneDrive")
        .or_else(|| std::env::var_os("OneDriveConsumer"))
        .or_else(|| std::env::var_os("OneDriveCommercial"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let mut items = Vec::new();
    if let Some(h) = &home {
        items.push(QuickItem {
            label: "Home".to_string(),
            path: h.clone(),
            icon: QuickIcon::Home,
            pinned: false,
        });
        let pics = h.join("Pictures");
        let gallery_path = if pics.is_dir() {
            Some(pics)
        } else {
            onedrive.as_ref().map(|od| od.join("Pictures")).filter(|p| p.is_dir())
        };
        if let Some(gp) = gallery_path {
            items.push(QuickItem {
                label: "Gallery".to_string(),
                path: gp,
                icon: QuickIcon::Gallery,
                pinned: false,
            });
        }
    }
    if let Some(od) = onedrive {
        let label = od
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "OneDrive".to_string());
        items.push(QuickItem {
            label,
            path: od,
            icon: QuickIcon::OneDrive,
            pinned: false,
        });
    }
    items
}

pub fn quick_access_dirs() -> Vec<QuickItem> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let Some(home) = home else {
        return Vec::new();
    };

    let onedrive = std::env::var_os("OneDrive")
        .or_else(|| std::env::var_os("OneDriveConsumer"))
        .or_else(|| std::env::var_os("OneDriveCommercial"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let mut items = Vec::new();
    let candidates: &[(&str, QuickIcon)] = &[
        ("Desktop", QuickIcon::Desktop),
        ("Downloads", QuickIcon::Downloads),
        ("Documents", QuickIcon::Documents),
        ("Pictures", QuickIcon::Pictures),
        ("Videos", QuickIcon::Videos),
        ("Music", QuickIcon::Music),
    ];

    for (label, icon) in candidates {
        let primary = home.join(label);
        let fallback = onedrive.as_ref().map(|od| od.join(label));
        let chosen = if primary.is_dir() {
            Some(primary)
        } else if let Some(fb) = fallback {
            if fb.is_dir() { Some(fb) } else { None }
        } else {
            None
        };
        if let Some(p) = chosen {
            items.push(QuickItem {
                label: (*label).to_string(),
                path: p,
                icon: *icon,
                pinned: true,
            });
        }
    }

    items
}

pub fn available_drives() -> Vec<QuickItem> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let p = PathBuf::from(&root);
            if p.exists() {
                let vol = crate::win_shell::get_drive_label(&root)
                    .unwrap_or_else(|| "Local Disk".to_string());
                out.push(QuickItem {
                    label: format!("{vol} ({}:)", letter as char),
                    path: p,
                    icon: QuickIcon::Drive,
                    pinned: false,
                });
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        vec![QuickItem {
            label: "Root (/)".to_string(),
            path: PathBuf::from("/"),
            icon: QuickIcon::Drive,
            pinned: false,
        }]
    }
}

pub fn open_with_system(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open: {e}"))?;
        Ok(())
    }
}

impl App {
    pub fn new(start_path: PathBuf) -> Self {
        let abs = clean_canonical(&start_path);
        let worker = FsWorker::spawn();
        let settings = crate::settings::Settings::load();
        let startup_enabled = settings.start_with_windows;
        std::thread::spawn(move || {
            crate::settings::sync_windows_startup(startup_enabled);
        });
        let mut app = Self {
            panes: [PaneState::new(abs.clone()), PaneState::new(abs)],
            active_pane: 0,
            dual_pane: false,
            view_mode: ViewMode::Details,
            show_sidebar: true,
            preview: PreviewState {
                enabled: true,
                ..Default::default()
            },
            quicklook_open: false,
            standalone_quicklook: false,
            settings,
            settings_open: false,
            convert_wheel_open: false,
            convert_wheel_opened_at: None,
            convert_wheel_back: false,
            convert_wheel_center: eframe::egui::Pos2::new(500.0, 340.0),
            convert_files: Vec::new(),
            convert_rx: None,
            convert_target_label: String::new(),
            convert_started_at: None,
            convert_done_until: None,
            pending_select_path: None,
            ctrl_down_prev: false,
            ctrl_used_combo: false,
            search: SearchState::default(),
            clipboard: None,
            undo_stack: Vec::new(),
            input: None,
            confirm: None,
            properties: None,
            multi_selected: HashSet::new(),
            tags: HashMap::new(),
            dragging: None,
            sys_icons: HashMap::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_focus: false,
            top_items: top_sidebar_items(),
            quick_access: quick_access_dirs(),
            drives: available_drives(),
            home_view_open: false,
            recent_items: Vec::new(),
            update_status: crate::updater::UpdateStatus::Idle,
            update_rx: None,
            status: None,
            worker,
        };
        app.reload_pane(0);
        app.worker.request_explorer_quick_access();
        app.worker.request_recent_files();
        app
    }

    pub fn new_quicklook(target: PathBuf) -> Self {
        let abs = clean_canonical(&target);
        let parent = abs
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| abs.clone());
        let worker = FsWorker::spawn();
        let settings = crate::settings::Settings::load();
        let flags = crate::settings::PreviewFlags::from(&settings);
        let mut app = Self {
            panes: [PaneState::new(parent.clone()), PaneState::new(parent)],
            active_pane: 0,
            dual_pane: false,
            view_mode: ViewMode::Details,
            show_sidebar: false,
            preview: PreviewState {
                enabled: true,
                loading: true,
                ..Default::default()
            },
            quicklook_open: true,
            standalone_quicklook: true,
            settings,
            settings_open: false,
            convert_wheel_open: false,
            convert_wheel_opened_at: None,
            convert_wheel_back: false,
            convert_wheel_center: eframe::egui::Pos2::new(450.0, 310.0),
            convert_files: Vec::new(),
            convert_rx: None,
            convert_target_label: String::new(),
            convert_started_at: None,
            convert_done_until: None,
            pending_select_path: None,
            ctrl_down_prev: false,
            ctrl_used_combo: false,
            search: SearchState::default(),
            clipboard: None,
            undo_stack: Vec::new(),
            input: None,
            confirm: None,
            properties: None,
            multi_selected: HashSet::new(),
            tags: HashMap::new(),
            dragging: None,
            sys_icons: HashMap::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_focus: false,
            top_items: Vec::new(),
            quick_access: Vec::new(),
            drives: Vec::new(),
            home_view_open: false,
            recent_items: Vec::new(),
            update_status: crate::updater::UpdateStatus::Idle,
            update_rx: None,
            status: None,
            worker,
        };
        let generation = app.worker.request_preview(abs.clone(), 64 * 1024, flags);
        app.preview.last_gen = generation;
        let is_paged = abs
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "pdf" | "pptx" | "ppt" | "xls" | "docx" | "doc"
                )
            })
            .unwrap_or(false);
        if is_paged && app.settings.enable_pdf {
            app.preview.pdf_page = 0;
            app.preview.pdf_loading = true;
            app.preview.pdf_last_path = Some(abs.clone());
            app.preview.pdf_last_gen = app.worker.request_pdf_page(abs, 0, 760);
        }
        app
    }

    #[allow(dead_code)]
    pub fn is_busy(&self) -> bool {
        self.active_tab().loading
            || (self.dual_pane && self.panes[1].tab().loading)
            || self.preview.loading
            || self.preview.pdf_loading
            || self.search.loading
    }

    pub fn active_tab(&self) -> &TabState {
        self.panes[self.active_pane].tab()
    }

    pub fn active_tab_mut(&mut self) -> &mut TabState {
        self.panes[self.active_pane].tab_mut()
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        let ttl = if is_error { 5 } else { 3 };
        self.status = Some((msg.into(), Instant::now() + Duration::from_secs(ttl), is_error));
    }

    pub fn reload_pane(&mut self, pane: usize) {
        let tab_idx = self.panes[pane].active_tab;
        let path = self.panes[pane].tabs[tab_idx].path.clone();
        let show_hidden = self.panes[pane].tabs[tab_idx].show_hidden;
        let sort_key = self.panes[pane].tabs[tab_idx].sort_key;
        let sort_desc = self.panes[pane].tabs[tab_idx].sort_desc;

        let generation = self
            .worker
            .request_dir(pane, tab_idx, path, show_hidden, sort_key, sort_desc);
        let tab = &mut self.panes[pane].tabs[tab_idx];
        tab.loading = true;
        tab.last_gen = generation;
        tab.error = None;
    }

    pub fn reload_active(&mut self) {
        self.reload_pane(self.active_pane);
    }

    pub fn navigate_pane(&mut self, pane: usize, path: PathBuf, push_history: bool) {
        self.active_pane = pane;
        let target = if path.is_absolute() {
            path
        } else {
            self.panes[pane].tab().path.join(path)
        };
        if !target.is_dir() {
            self.set_status(format!("Not a directory: {}", target.display()), true);
            return;
        }
        let canon = clean_canonical(&target);
        let tab = self.panes[pane].tab_mut();
        if push_history && tab.path != canon {
            let old = tab.path.clone();
            tab.history_back.push(old);
            tab.history_forward.clear();
        }
        tab.path = canon.clone();
        tab.path_input = canon.to_string_lossy().into_owned();
        tab.editing_path = false;
        tab.selected = 0;
        tab.filter.clear();
        self.reload_pane(pane);
        self.request_preview_if_enabled();
    }

    pub fn navigate_active(&mut self, path: PathBuf) {
        self.navigate_pane(self.active_pane, path, true);
    }

    pub fn go_back(&mut self) {
        let Some(prev) = self.active_tab_mut().history_back.pop() else {
            return;
        };
        let curr = self.active_tab().path.clone();
        self.active_tab_mut().history_forward.push(curr);
        self.navigate_pane(self.active_pane, prev, false);
    }

    pub fn go_forward(&mut self) {
        let Some(next) = self.active_tab_mut().history_forward.pop() else {
            return;
        };
        let curr = self.active_tab().path.clone();
        self.active_tab_mut().history_back.push(curr);
        self.navigate_pane(self.active_pane, next, false);
    }

    pub fn go_parent(&mut self) {
        let current = self.active_tab().path.clone();
        if let Some(parent) = current.parent() {
            self.navigate_active(parent.to_path_buf());
        }
    }

    pub fn open_entry(&mut self, entry: &DirEntryItem) {
        if entry.is_dir {
            self.navigate_active(entry.path.clone());
        } else if let Err(e) = open_with_system(&entry.path) {
            self.set_status(e, true);
        }
    }

    pub fn new_tab(&mut self) {
        let path = self.active_tab().path.clone();
        let pane = &mut self.panes[self.active_pane];
        let mut tab = TabState::new(path);
        tab.show_hidden = pane.tab().show_hidden;
        pane.tabs.push(tab);
        pane.active_tab = pane.tabs.len() - 1;
        self.reload_active();
    }

    pub fn close_tab_at(&mut self, pane_idx: usize, tab_idx: usize) {
        let pane = &mut self.panes[pane_idx];
        if pane.tabs.len() <= 1 {
            return;
        }
        pane.tabs.remove(tab_idx);
        if pane.active_tab >= pane.tabs.len() {
            pane.active_tab = pane.tabs.len() - 1;
        }
        self.request_preview_if_enabled();
    }

    pub fn close_active_tab(&mut self) {
        let idx = self.panes[self.active_pane].active_tab;
        self.close_tab_at(self.active_pane, idx);
    }

    pub fn toggle_dual_pane(&mut self) {
        self.dual_pane = !self.dual_pane;
        if !self.dual_pane {
            self.active_pane = 0;
        } else {
            self.reload_pane(1);
        }
    }

    pub fn toggle_preview(&mut self) {
        self.preview.enabled = !self.preview.enabled;
        if self.preview.enabled {
            self.request_preview_if_enabled();
        }
    }

    pub fn toggle_quicklook(&mut self) {
        self.quicklook_open = !self.quicklook_open;
        if self.quicklook_open {
            self.request_preview_if_enabled();
        }
    }

    pub fn request_pdf_page(&mut self, page_index: usize) {
        let Some(entry) = self.active_tab().selected_entry() else {
            return;
        };
        let path = entry.path.clone();
        self.preview.pdf_page = page_index;
        self.preview.pdf_loading = true;
        self.preview.pdf_error = None;
        self.preview.pdf_last_path = Some(path.clone());
        let generation = self.worker.request_pdf_page(path, page_index, 760);
        self.preview.pdf_last_gen = generation;
    }

    /// Preview any file inside LiteFiles (side Preview pane and/or Quick Look window).
    pub fn preview_path_in_litefiles(&mut self, path: PathBuf, open_quicklook: bool) {
        if open_quicklook {
            self.quicklook_open = true;
        }
        let is_paged = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "pdf" | "pptx" | "ppt" | "xls" | "docx" | "doc"
                )
            })
            .unwrap_or(false);
        let same_pdf = self.preview.pdf_last_path.as_ref() == Some(&path);
        if !same_pdf {
            self.preview.pdf_page = 0;
            self.preview.pdf_total_pages = 0;
            self.preview.pdf_texture = None;
            self.preview.pdf_loading = false;
            self.preview.pdf_error = None;
            self.preview.pdf_last_path = None;
        }
        if let Some(pos) = self.preview.cache.iter().position(|d| d.path == path) {
            if let Some(cached) = self.preview.cache.remove(pos) {
                self.preview.data = Some(cached.clone());
                self.preview.cache.push_front(cached);
                self.preview.loading = false;
            }
        } else {
            let flags = crate::settings::PreviewFlags::from(&self.settings);
            let generation = self.worker.request_preview(path.clone(), 64 * 1024, flags);
            self.preview.loading = true;
            self.preview.last_gen = generation;
        }
        if open_quicklook && is_paged && !same_pdf {
            let pdf_gen = self.worker.request_pdf_page(path.clone(), 0, 1100);
            self.preview.pdf_last_gen = pdf_gen;
            self.preview.pdf_last_path = Some(path);
            self.preview.pdf_loading = true;
        }
    }

    pub fn request_preview_if_enabled(&mut self) {
        if !self.preview.enabled && !self.quicklook_open {
            return;
        }
        if let Some(entry) = self.active_tab().selected_entry() {
            let path = entry.path.clone();
            let is_paged = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "pdf" | "pptx" | "ppt" | "xls" | "docx" | "doc"
                    )
                })
                .unwrap_or(false);
            let same_pdf = self.preview.pdf_last_path.as_ref() == Some(&path);
            let already_loaded = !self.preview.loading
                && self
                    .preview
                    .data
                    .as_ref()
                    .map_or(false, |d| d.path == path);
            if !same_pdf {
                self.preview.pdf_page = 0;
                self.preview.pdf_total_pages = 0;
                self.preview.pdf_texture = None;
                self.preview.pdf_loading = false;
                self.preview.pdf_error = None;
                self.preview.pdf_last_path = None;
            }
            if !already_loaded {
                if let Some(pos) = self.preview.cache.iter().position(|d| d.path == path) {
                    if let Some(cached) = self.preview.cache.remove(pos) {
                        self.preview.data = Some(cached.clone());
                        self.preview.cache.push_front(cached);
                        self.preview.loading = false;
                    }
                } else {
                    let flags = crate::settings::PreviewFlags::from(&self.settings);
                    let generation = self.worker.request_preview(path.clone(), 64 * 1024, flags);
                    self.preview.loading = true;
                    self.preview.last_gen = generation;
                }
            }
            let has_rendered_pdf = self.preview.data.as_ref().map_or(false, |d| {
                d.path == path
                    && matches!(
                        &d.kind,
                        crate::fs_worker::PreviewKind::Pdf { thumb: Some(_), .. }
                    )
            });
            // Only spawn daemon PDF/Office renderer when Quick Look is actually open (never on passive folder browsing).
            if self.quicklook_open
                && is_paged
                && self.settings.enable_pdf
                && !self.preview.pdf_loading
                && (!same_pdf || (!has_rendered_pdf && self.preview.pdf_error.is_none()))
            {
                self.request_pdf_page(0);
            }
        } else {
            self.preview.data = None;
            self.preview.texture = None;
            self.preview.pdf_texture = None;
            self.preview.loading = false;
            self.preview.pdf_loading = false;
            self.preview.pdf_error = None;
            self.preview.pdf_last_path = None;
        }
    }

    pub fn open_convert_wheel(&mut self, files: Vec<PathBuf>, center: eframe::egui::Pos2) {
        if files.is_empty() {
            return;
        }
        self.convert_files = files;
        self.convert_wheel_center = center;
        self.convert_wheel_back = false;
        self.convert_wheel_opened_at = Some(Instant::now());
        self.convert_wheel_open = true;
    }

    pub fn start_convert_wheel(&mut self, fmt: &str, ctx: &eframe::egui::Context) {
        let files = std::mem::take(&mut self.convert_files);
        self.convert_wheel_open = false;
        self.convert_wheel_opened_at = None;
        if files.is_empty() {
            return;
        }
        let target = fmt.to_string();
        let wake = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.convert_rx = Some(rx);
        self.convert_target_label = fmt.to_ascii_uppercase();
        self.convert_started_at = Some(Instant::now());
        self.convert_done_until = None;
        self.set_status(
            format!("Converting {} file(s) → .{}…", files.len(), fmt.to_ascii_uppercase()),
            false,
        );
        std::thread::spawn(move || {
            let eng = crate::engines::DetectedEngines::cached();
            let preset = crate::convert::ConvertPreset::default();
            let res = crate::convert::convert_batch(&files, &target, &preset, eng);
            let _ = tx.send(res);
            wake.request_repaint();
        });
    }

    pub fn poll_worker(&mut self) -> bool {
        let mut dirty = false;
        if let Some(rx) = self.update_rx.take() {
            match rx.try_recv() {
                Ok(status) => {
                    dirty = true;
                    match &status {
                        crate::updater::UpdateStatus::Available { label, .. } => {
                            self.set_status(label.clone(), false);
                        }
                        crate::updater::UpdateStatus::UpToDate(msg) => {
                            self.set_status(msg.clone(), false);
                        }
                        crate::updater::UpdateStatus::Error(err) => {
                            self.set_status(err.clone(), true);
                        }
                        _ => {}
                    }
                    self.update_status = status;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.convert_rx.take() {
            match rx.try_recv() {
                Ok(results) => {
                    dirty = true;
                    self.convert_started_at = None;
                    let ok = results.iter().filter(|r| r.ok).count();
                    let err = results.len() - ok;
                    let first_out = results
                        .iter()
                        .find(|r| r.ok)
                        .and_then(|r| r.output.clone());
                    let msg = if err == 0 {
                        format!("Converted {ok} file(s)!")
                    } else {
                        let first_err = results
                            .iter()
                            .find(|r| !r.ok)
                            .map(|r| r.message.as_str())
                            .unwrap_or("conversion failed");
                        format!("{ok} ok, {err} failed: {first_err}")
                    };
                    self.convert_done_until = Some((
                        Instant::now() + std::time::Duration::from_millis(1100),
                        err == 0,
                        msg.clone(),
                    ));
                    self.set_status(msg, err != 0);

                    // Reload/navigate to the converted file's folder and auto-select it.
                    if let Some(out_path) = first_out {
                        let parent = out_path.parent().map(|p| p.to_path_buf());
                        self.pending_select_path = Some(out_path);
                        let same_dir = parent
                            .as_deref()
                            .map(|p| p == self.active_tab().path.as_path())
                            .unwrap_or(true);
                        if same_dir {
                            self.reload_active();
                        } else if let Some(p) = parent {
                            if p.is_dir() {
                                self.navigate_active(p);
                            } else {
                                self.reload_active();
                            }
                        }
                    } else {
                        self.reload_active();
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.convert_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.convert_started_at = None;
                }
            }
        }
        while let Some(msg) = self.worker.try_recv() {
            dirty = true;
            match msg {
                WorkerResponse::DirLoaded {
                    pane,
                    tab,
                    generation,
                    path,
                    entries,
                    elapsed_ms,
                } => {
                    let mut selected_pending = false;
                    if let Some(t) = self.panes[pane].tabs.get_mut(tab) {
                        if t.last_gen != generation || t.path != path {
                            continue;
                        }
                        t.loading = false;
                        t.last_load_ms = Some(elapsed_ms);
                        match entries {
                            Ok(list) => {
                                t.entries = list;
                                t.error = None;
                                t.recompute_filter();
                                if pane == self.active_pane && tab == self.panes[pane].active_tab {
                                    if let Some(ref target) = self.pending_select_path {
                                        if let Some(row) = t
                                            .visible_indices
                                            .iter()
                                            .position(|&i| t.entries[i].path == *target)
                                        {
                                            t.selected = row;
                                            selected_pending = true;
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                t.entries.clear();
                                t.visible_indices.clear();
                                t.error = Some(e);
                            }
                        }
                        if selected_pending {
                            self.pending_select_path = None;
                        }
                        if pane == self.active_pane && tab == self.panes[pane].active_tab {
                            self.request_preview_if_enabled();
                        }
                    }
                }
                WorkerResponse::PreviewLoaded { generation, data } => {
                    if self.preview.last_gen == generation {
                        self.preview.loading = false;
                        // Never overwrite an already-rendered PDF/Office visual page with an empty placeholder or text fallback.
                        let already_have_rendered_pdf = self.preview.data.as_ref().map_or(false, |d| {
                            d.path == data.path
                                && matches!(
                                    &d.kind,
                                    crate::fs_worker::PreviewKind::Pdf { thumb: Some(_), .. }
                                )
                        });
                        if already_have_rendered_pdf {
                            continue;
                        }
                        let cacheable = !matches!(
                            &data.kind,
                            crate::fs_worker::PreviewKind::Error(_)
                                | crate::fs_worker::PreviewKind::Pdf { thumb: None, .. }
                        );
                        if cacheable {
                            if let Some(pos) = self.preview.cache.iter().position(|d| d.path == data.path) {
                                self.preview.cache.remove(pos);
                            }
                            self.preview.cache.push_front(data.clone());
                            while self.preview.cache.len() > 6 {
                                self.preview.cache.pop_back();
                            }
                        }
                        self.preview.data = Some(data);
                    }
                }
                WorkerResponse::SearchFinished {
                    generation,
                    root,
                    query,
                    results,
                    elapsed_ms,
                    capped,
                } => {
                    if self.search.last_gen == generation {
                        self.search.loading = false;
                        self.search.root = root;
                        self.search.query = query;
                        self.search.results = results;
                        self.search.elapsed_ms = Some(elapsed_ms);
                        self.search.capped = capped;
                    }
                }
                WorkerResponse::ExplorerQuickAccessLoaded { items } => {
                    if !items.is_empty() {
                        let mut merged = Vec::new();
                        for (label, path) in items {
                            let icon = icon_for_folder(&label);
                            if !merged.iter().any(|q: &QuickItem| q.path == path) {
                                merged.push(QuickItem {
                                    label,
                                    path,
                                    icon,
                                    pinned: true,
                                });
                            }
                        }
                        self.quick_access = merged;
                    }
                }
                WorkerResponse::RecentFilesLoaded { items } => {
                    self.recent_items = items;
                }
                WorkerResponse::PdfPageLoaded {
                    generation,
                    path,
                    page_index,
                    total_pages,
                    thumb_w,
                    thumb_h,
                    rgba,
                } => {
                    if self.preview.pdf_last_gen == generation {
                        self.preview.pdf_loading = false;
                        self.preview.pdf_error = None;
                        self.preview.pdf_page = page_index;
                        self.preview.pdf_total_pages = total_pages;
                        self.preview.pdf_texture = None;
                        // Store raw image briefly in PreviewKind::Pdf so GUI uploads to single GPU texture
                        self.preview.data = Some(crate::fs_worker::PreviewData {
                            path: path.clone(),
                            kind: crate::fs_worker::PreviewKind::Pdf {
                                version: "rendered".to_string(),
                                approx_pages: total_pages,
                                thumb: Some((thumb_w, thumb_h, rgba)),
                            },
                            is_dir: false,
                            is_symlink: false,
                            size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                            modified: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                            mode: 0,
                        });
                    }
                }
                WorkerResponse::PdfPageFailed { generation, path: _, reason } => {
                    if self.preview.pdf_last_gen == generation {
                        self.preview.pdf_loading = false;
                        self.preview.pdf_last_path = None;
                        self.preview.pdf_error = Some(reason);
                    }
                }
            }
        }
        if let Some((_, expires, _)) = &self.status {
            if Instant::now() >= *expires {
                self.status = None;
                dirty = true;
            }
        }
        dirty
    }

    pub fn yank_path(&mut self, path: PathBuf, mode: ClipboardMode) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = match mode {
            ClipboardMode::Copy => "Copied",
            ClipboardMode::Cut => "Cut",
        };
        self.clipboard = Some(Clipboard { path, mode });
        self.set_status(format!("{label}: {name}"), false);
    }

    pub fn paste_clipboard(&mut self) {
        let Some(clip) = self.clipboard.clone() else {
            self.set_status("Clipboard is empty", false);
            return;
        };
        let Some(name) = clip.path.file_name() else {
            return;
        };
        let dst = self.active_tab().path.join(name);
        match clip.mode {
            ClipboardMode::Copy => match copy_recursive(&clip.path, &dst) {
                Ok(()) => {
                    self.set_status(format!("Copied to {}", dst.display()), false);
                    self.reload_active();
                }
                Err(e) => self.set_status(e, true),
            },
            ClipboardMode::Cut => match move_path(&clip.path, &dst) {
                Ok(()) => {
                    self.undo_stack.push(UndoAction::Move {
                        from: clip.path,
                        to: dst.clone(),
                    });
                    self.clipboard = None;
                    self.set_status(format!("Moved to {}", dst.display()), false);
                    self.reload_pane(0);
                    if self.dual_pane {
                        self.reload_pane(1);
                    }
                }
                Err(e) => self.set_status(e, true),
            },
        }
    }

    pub fn transfer_to_other_pane(&mut self, is_move: bool) {
        if !self.dual_pane {
            self.set_status("Enable dual pane first (F2)", false);
            return;
        }
        let Some(entry) = self.active_tab().selected_entry().cloned() else {
            return;
        };
        let other = 1 - self.active_pane;
        let dst = self.panes[other].tab().path.join(&entry.name);
        if is_move {
            match move_path(&entry.path, &dst) {
                Ok(()) => {
                    self.undo_stack.push(UndoAction::Move {
                        from: entry.path,
                        to: dst,
                    });
                    self.set_status(format!("Moved {}", entry.name), false);
                    self.reload_pane(0);
                    self.reload_pane(1);
                }
                Err(e) => self.set_status(e, true),
            }
        } else {
            match copy_recursive(&entry.path, &dst) {
                Ok(()) => {
                    self.set_status(format!("Copied {}", entry.name), false);
                    self.reload_pane(other);
                }
                Err(e) => self.set_status(e, true),
            }
        }
    }

    pub fn drop_item_into(&mut self, src: PathBuf, dst_dir: PathBuf, copy: bool) {
        let Some(name) = src.file_name().map(|n| n.to_os_string()) else {
            return;
        };
        if !dst_dir.is_dir() {
            return;
        }
        let dst = dst_dir.join(&name);
        if src == dst || dst_dir.starts_with(&src) {
            return;
        }
        let label = name.to_string_lossy().into_owned();
        if copy {
            match copy_recursive(&src, &dst) {
                Ok(()) => {
                    self.set_status(format!("Copied '{}' → {}", label, dst_dir.display()), false);
                    self.reload_pane(0);
                    if self.dual_pane {
                        self.reload_pane(1);
                    }
                }
                Err(e) => self.set_status(format!("Copy failed: {e}"), true),
            }
        } else {
            match move_path(&src, &dst) {
                Ok(()) => {
                    self.undo_stack.push(UndoAction::Move { from: src, to: dst });
                    self.set_status(format!("Moved '{}' → {}", label, dst_dir.display()), false);
                    self.reload_pane(0);
                    if self.dual_pane {
                        self.reload_pane(1);
                    }
                }
                Err(e) => self.set_status(format!("Move failed: {e}"), true),
            }
        }
    }

    pub fn import_dropped_files(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return;
        }
        let dst_dir = self.active_tab().path.clone();
        let mut ok_count = 0usize;
        let mut last_err = None;
        for src in files {
            let Some(name) = src.file_name() else { continue };
            let dst = dst_dir.join(name);
            if src == dst {
                continue;
            }
            match copy_recursive(&src, &dst) {
                Ok(()) => ok_count += 1,
                Err(e) => last_err = Some(e),
            }
        }
        if let Some(err) = last_err {
            self.set_status(format!("Imported {ok_count} item(s); error: {err}"), true);
        } else if ok_count > 0 {
            self.set_status(format!("Copied {ok_count} dropped item(s) into {}", dst_dir.display()), false);
        }
        self.reload_active();
    }

    pub fn delete_confirmed(&mut self, target: &Path) {
        match remove_path(target) {
            Ok(()) => {
                self.set_status(
                    format!(
                        "Deleted {}",
                        target
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                    false,
                );
                self.reload_pane(0);
                if self.dual_pane {
                    self.reload_pane(1);
                }
                self.request_preview_if_enabled();
            }
            Err(e) => self.set_status(e, true),
        }
    }

    pub fn undo_last(&mut self) {
        let Some(action) = self.undo_stack.pop() else {
            self.set_status("Nothing to undo", false);
            return;
        };
        let res = match action {
            UndoAction::Rename { from, to } | UndoAction::Move { from, to } => move_path(&to, &from),
            UndoAction::CreateFile { path } | UndoAction::CreateDir { path } => remove_path(&path),
        };
        match res {
            Ok(()) => {
                self.set_status("Undid last action", false);
                self.reload_pane(0);
                if self.dual_pane {
                    self.reload_pane(1);
                }
                self.request_preview_if_enabled();
            }
            Err(e) => self.set_status(format!("Undo failed: {e}"), true),
        }
    }

    pub fn open_properties_for(&mut self, entry: &DirEntryItem) {
        let meta = fs::metadata(&entry.path).ok();
        let created = meta.as_ref().and_then(|m| m.created().ok());
        let accessed = meta.as_ref().and_then(|m| m.accessed().ok());
        let readonly = meta
            .as_ref()
            .map(|m| m.permissions().readonly())
            .unwrap_or(false);
        self.properties = Some(PropertiesInfo {
            name: entry.name.clone(),
            path: entry.path.clone(),
            type_label: file_type_label(entry),
            size: entry.size,
            created,
            modified: entry.modified,
            accessed,
            readonly,
            is_dir: entry.is_dir,
            is_symlink: entry.is_symlink,
            mode: entry.mode,
        });
    }

    pub fn select_all(&mut self) {
        let tab = self.active_tab();
        let paths: Vec<PathBuf> = tab
            .visible_indices
            .iter()
            .filter_map(|&i| tab.entries.get(i).map(|e| e.path.clone()))
            .collect();
        self.multi_selected = paths.into_iter().collect();
        let n = self.multi_selected.len();
        self.set_status(format!("Selected {n} items"), false);
    }

    pub fn execute_command(&mut self, id: &str) {
        match id {
            "new_tab" => self.new_tab(),
            "close_tab" => self.close_active_tab(),
            "toggle_dual" => self.toggle_dual_pane(),
            "toggle_preview" => self.toggle_preview(),
            "select_all" => self.select_all(),
            "open_terminal" => {
                let dir = self.active_tab().path.clone();
                crate::win_shell::open_in_terminal(&dir);
            }
            "reveal_explorer" => {
                if let Some(entry) = self.active_tab().selected_entry() {
                    crate::win_shell::reveal_in_explorer(&entry.path);
                } else {
                    crate::win_shell::reveal_in_explorer(&self.active_tab().path);
                }
            }
            "properties" => {
                if let Some(entry) = self.active_tab().selected_entry().cloned() {
                    self.open_properties_for(&entry);
                }
            }
            "toggle_view" => {
                self.view_mode = match self.view_mode {
                    ViewMode::Details => ViewMode::Grid,
                    ViewMode::Grid => ViewMode::Details,
                };
            }
            "toggle_hidden" => {
                let tab = self.active_tab_mut();
                tab.show_hidden = !tab.show_hidden;
                self.reload_active();
            }
            "sort_name" => {
                self.active_tab_mut().sort_key = SortKey::Name;
                self.active_tab_mut().resort();
            }
            "sort_size" => {
                self.active_tab_mut().sort_key = SortKey::Size;
                self.active_tab_mut().resort();
            }
            "sort_modified" => {
                self.active_tab_mut().sort_key = SortKey::Modified;
                self.active_tab_mut().resort();
            }
            "sort_reverse" => {
                self.active_tab_mut().sort_desc = !self.active_tab_mut().sort_desc;
                self.active_tab_mut().resort();
            }
            "search" => {
                self.input = Some(InputModal {
                    kind: InputKind::SearchQuery,
                    title: "Recursive Search".to_string(),
                    prompt: "Search subfolders for:".to_string(),
                    value: String::new(),
                    focus_requested: true,
                });
            }
            "new_file" => {
                self.input = Some(InputModal {
                    kind: InputKind::NewFile,
                    title: "New File".to_string(),
                    prompt: "File name:".to_string(),
                    value: String::new(),
                    focus_requested: true,
                });
            }
            "new_dir" => {
                self.input = Some(InputModal {
                    kind: InputKind::NewDir,
                    title: "New Folder".to_string(),
                    prompt: "Folder name:".to_string(),
                    value: String::new(),
                    focus_requested: true,
                });
            }
            "rename" => {
                if let Some(entry) = self.active_tab().selected_entry().cloned() {
                    self.input = Some(InputModal {
                        kind: InputKind::Rename { target: entry.path },
                        title: "Rename".to_string(),
                        prompt: "New name:".to_string(),
                        value: entry.name,
                        focus_requested: true,
                    });
                }
            }
            "copy_other" => self.transfer_to_other_pane(false),
            "move_other" => self.transfer_to_other_pane(true),
            "undo" => self.undo_last(),
            "delete" => {
                if let Some(entry) = self.active_tab().selected_entry().cloned() {
                    self.confirm = Some(ConfirmModal {
                        title: "Confirm Delete".to_string(),
                        message: format!("Permanently delete '{}'?", entry.name),
                        delete_target: entry.path,
                    });
                }
            }
            "refresh" => {
                self.reload_active();
                self.set_status("Refreshed", false);
            }
            "settings" => {
                self.settings_open = true;
            }
            "convert" => {
                if let Some(e) = self.active_tab().selected_entry() {
                    if !e.is_dir {
                        self.convert_files = vec![e.path.clone()];
                        self.convert_wheel_open = true;
                    } else {
                        self.set_status("Select a file to convert", true);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn submit_input(&mut self) {
        let Some(modal) = self.input.take() else {
            return;
        };
        let val = modal.value.trim().to_string();
        if val.is_empty() {
            return;
        }
        match modal.kind {
            InputKind::NewFile => {
                let target = self.active_tab().path.join(&val);
                match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
                    Ok(_) => {
                        self.undo_stack.push(UndoAction::CreateFile { path: target });
                        self.set_status(format!("Created file {val}"), false);
                        self.reload_active();
                    }
                    Err(e) => self.set_status(format!("Create failed: {e}"), true),
                }
            }
            InputKind::NewDir => {
                let target = self.active_tab().path.join(&val);
                match fs::create_dir(&target) {
                    Ok(()) => {
                        self.undo_stack.push(UndoAction::CreateDir { path: target });
                        self.set_status(format!("Created folder {val}"), false);
                        self.reload_active();
                    }
                    Err(e) => self.set_status(format!("Create failed: {e}"), true),
                }
            }
            InputKind::Rename { target } => {
                let Some(parent) = target.parent() else {
                    return;
                };
                let dst = parent.join(&val);
                match fs::rename(&target, &dst) {
                    Ok(()) => {
                        self.undo_stack.push(UndoAction::Rename { from: target, to: dst });
                        self.set_status(format!("Renamed to {val}"), false);
                        self.reload_active();
                    }
                    Err(e) => self.set_status(format!("Rename failed: {e}"), true),
                }
            }
            InputKind::SearchQuery => {
                let root = self.active_tab().path.clone();
                let show_hidden = self.active_tab().show_hidden;
                let generation = self.worker.request_search(root.clone(), val.clone(), show_hidden);
                self.search = SearchState {
                    active: true,
                    root,
                    query: val,
                    results: Vec::new(),
                    loading: true,
                    last_gen: generation,
                    elapsed_ms: None,
                    capped: false,
                };
            }
        }
    }
}
