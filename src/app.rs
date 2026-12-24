use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::fs_worker::{
    copy_recursive, move_path, remove_path, sort_entries, DirEntryItem, FsWorker, PreviewData,
    WorkerResponse,
};
use crate::sort::SortKey;

pub struct TabState {
    pub path: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub visible_indices: Vec<usize>,
    pub selected: usize,
    pub scroll: usize,
    pub sort_key: SortKey,
    pub sort_desc: bool,
    pub show_hidden: bool,
    pub filter: String,
    pub loading: bool,
    pub last_gen: u64,
    pub last_load_ms: Option<u64>,
    pub error: Option<String>,
}

impl TabState {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            entries: Vec::new(),
            visible_indices: Vec::new(),
            selected: 0,
            scroll: 0,
            sort_key: SortKey::Name,
            sort_desc: false,
            show_hidden: false,
            filter: String::new(),
            loading: true,
            last_gen: 0,
            last_load_ms: None,
            error: None,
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
            self.scroll = 0;
        } else if self.selected >= self.visible_indices.len() {
            self.selected = self.visible_indices.len() - 1;
        }
    }

    pub fn selected_entry(&self) -> Option<&DirEntryItem> {
        let idx = *self.visible_indices.get(self.selected)?;
        self.entries.get(idx)
    }

    pub fn ensure_scroll(&mut self, viewport_rows: usize) {
        if viewport_rows == 0 {
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + viewport_rows {
            self.scroll = self.selected + 1 - viewport_rows;
        }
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
    Filter,
    NewFile,
    NewDir,
    Rename { target: PathBuf },
    GoToPath,
    SearchQuery,
    CommandPalette,
}

#[derive(Debug, Clone)]
pub struct InputModal {
    pub kind: InputKind,
    pub prompt: String,
    pub value: String,
    pub cursor_selected: usize,
}

#[derive(Debug, Clone)]
pub struct ConfirmModal {
    pub title: String,
    pub message: String,
    pub delete_target: PathBuf,
}

#[derive(Debug)]
pub struct SearchState {
    pub active: bool,
    pub root: PathBuf,
    pub query: String,
    pub results: Vec<PathBuf>,
    pub selected: usize,
    pub scroll: usize,
    pub loading: bool,
    pub last_gen: u64,
    pub elapsed_ms: Option<u64>,
    pub capped: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            active: false,
            root: PathBuf::new(),
            query: String::new(),
            results: Vec::new(),
            selected: 0,
            scroll: 0,
            loading: false,
            last_gen: 0,
            elapsed_ms: None,
            capped: false,
        }
    }
}

pub struct PreviewState {
    pub enabled: bool,
    pub loading: bool,
    pub last_gen: u64,
    pub data: Option<PreviewData>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            enabled: false,
            loading: false,
            last_gen: 0,
            data: None,
        }
    }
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
    PaletteCommand { id: "toggle_preview", label: "Toggle preview (DirectLook)", shortcut: "Space" },
    PaletteCommand { id: "toggle_hidden", label: "Toggle hidden files", shortcut: "." },
    PaletteCommand { id: "sort_cycle", label: "Cycle sort key (Name/Size/Modified)", shortcut: "s" },
    PaletteCommand { id: "sort_reverse", label: "Reverse sort direction", shortcut: "S" },
    PaletteCommand { id: "filter", label: "Filter current folder", shortcut: "/" },
    PaletteCommand { id: "search", label: "Recursive search", shortcut: "Ctrl+F" },
    PaletteCommand { id: "new_file", label: "Create new file", shortcut: "n" },
    PaletteCommand { id: "new_dir", label: "Create new folder", shortcut: "N" },
    PaletteCommand { id: "rename", label: "Rename selected item", shortcut: "r" },
    PaletteCommand { id: "copy_other", label: "Copy to other pane", shortcut: "F5" },
    PaletteCommand { id: "move_other", label: "Move to other pane", shortcut: "F6" },
    PaletteCommand { id: "yank", label: "Copy to clipboard", shortcut: "y" },
    PaletteCommand { id: "cut", label: "Cut to clipboard", shortcut: "x" },
    PaletteCommand { id: "paste", label: "Paste clipboard", shortcut: "p" },
    PaletteCommand { id: "undo", label: "Undo last action", shortcut: "Ctrl+Z" },
    PaletteCommand { id: "delete", label: "Delete selected item", shortcut: "d / Del" },
    PaletteCommand { id: "goto", label: "Go to path", shortcut: "g" },
    PaletteCommand { id: "refresh", label: "Refresh current folder", shortcut: "Ctrl+R" },
    PaletteCommand { id: "help", label: "Show help", shortcut: "?" },
    PaletteCommand { id: "quit", label: "Quit litefiles", shortcut: "q" },
];

pub struct App {
    pub panes: [PaneState; 2],
    pub active_pane: usize,
    pub dual_pane: bool,
    pub preview: PreviewState,
    pub search: SearchState,
    pub clipboard: Option<Clipboard>,
    pub undo_stack: Vec<UndoAction>,
    pub input: Option<InputModal>,
    pub confirm: Option<ConfirmModal>,
    pub show_help: bool,
    pub status: Option<(String, Instant, bool)>, // (msg, expires_at, is_error)
    pub should_quit: bool,
    pub worker: FsWorker,
    pub viewport_rows: usize,
}

fn clean_canonical(path: &Path) -> PathBuf {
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

impl App {
    pub fn new(start_path: PathBuf) -> Self {
        let abs = clean_canonical(&start_path);
        let worker = FsWorker::spawn();
        let mut app = Self {
            panes: [PaneState::new(abs.clone()), PaneState::new(abs)],
            active_pane: 0,
            dual_pane: false,
            preview: PreviewState::default(),
            search: SearchState::default(),
            clipboard: None,
            undo_stack: Vec::new(),
            input: None,
            confirm: None,
            show_help: false,
            status: None,
            should_quit: false,
            worker,
            viewport_rows: 20,
        };
        app.reload_pane(0);
        app.reload_pane(1);
        app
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

    pub fn navigate_active(&mut self, path: PathBuf) {
        let target = if path.is_absolute() {
            path
        } else {
            self.active_tab().path.join(path)
        };
        if !target.is_dir() {
            self.set_status(format!("Not a directory: {}", target.display()), true);
            return;
        }
        let canon = clean_canonical(&target);
        let tab = self.active_tab_mut();
        tab.path = canon;
        tab.selected = 0;
        tab.scroll = 0;
        tab.filter.clear();
        self.reload_active();
        self.request_preview_if_enabled();
    }

    pub fn enter_selected(&mut self) {
        let Some(entry) = self.active_tab().selected_entry().cloned() else {
            return;
        };
        if entry.is_dir {
            self.navigate_active(entry.path);
        } else {
            self.preview.enabled = true;
            self.request_preview_if_enabled();
        }
    }

    pub fn go_parent(&mut self) {
        let current = self.active_tab().path.clone();
        if let Some(parent) = current.parent() {
            let parent_buf = parent.to_path_buf();
            self.navigate_active(parent_buf);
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
        self.set_status("Opened new tab", false);
    }

    pub fn close_tab(&mut self) {
        let pane = &mut self.panes[self.active_pane];
        if pane.tabs.len() <= 1 {
            self.set_status("Cannot close the last tab", false);
            return;
        }
        pane.tabs.remove(pane.active_tab);
        if pane.active_tab >= pane.tabs.len() {
            pane.active_tab = pane.tabs.len() - 1;
        }
        self.request_preview_if_enabled();
        self.set_status("Closed tab", false);
    }

    pub fn switch_tab(&mut self, delta: isize) {
        let pane = &mut self.panes[self.active_pane];
        let len = pane.tabs.len();
        if len <= 1 {
            return;
        }
        let next = (pane.active_tab as isize + delta).rem_euclid(len as isize) as usize;
        pane.active_tab = next;
        self.request_preview_if_enabled();
    }

    pub fn toggle_dual_pane(&mut self) {
        self.dual_pane = !self.dual_pane;
        if !self.dual_pane {
            self.active_pane = 0;
        } else {
            self.reload_pane(1);
        }
        self.set_status(
            if self.dual_pane {
                "Dual pane enabled"
            } else {
                "Single pane mode"
            },
            false,
        );
    }

    pub fn toggle_preview(&mut self) {
        self.preview.enabled = !self.preview.enabled;
        if self.preview.enabled {
            self.request_preview_if_enabled();
        }
    }

    pub fn request_preview_if_enabled(&mut self) {
        if !self.preview.enabled {
            return;
        }
        if let Some(entry) = self.active_tab().selected_entry() {
            let path = entry.path.clone();
            let generation = self.worker.request_preview(path, 32 * 1024);
            self.preview.loading = true;
            self.preview.last_gen = generation;
        } else {
            self.preview.data = None;
            self.preview.loading = false;
        }
    }

    pub fn poll_worker(&mut self) -> bool {
        let mut dirty = false;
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
                            }
                            Err(e) => {
                                t.entries.clear();
                                t.visible_indices.clear();
                                t.error = Some(e);
                            }
                        }
                        if pane == self.active_pane && tab == self.panes[pane].active_tab {
                            self.request_preview_if_enabled();
                        }
                    }
                }
                WorkerResponse::PreviewLoaded { generation, data } => {
                    if self.preview.last_gen == generation {
                        self.preview.loading = false;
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
                        self.search.selected = 0;
                        self.search.scroll = 0;
                        self.search.elapsed_ms = Some(elapsed_ms);
                        self.search.capped = capped;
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

    pub fn yank_selected(&mut self, mode: ClipboardMode) {
        let Some(entry) = self.active_tab().selected_entry() else {
            return;
        };
        let label = match mode {
            ClipboardMode::Copy => "Copied",
            ClipboardMode::Cut => "Cut",
        };
        let name = entry.name.clone();
        self.clipboard = Some(Clipboard {
            path: entry.path.clone(),
            mode,
        });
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
            self.set_status("Enable dual pane first (F2 / Ctrl+\\)", false);
            return;
        }
        let Some(entry) = self.active_tab().selected_entry().cloned() else {
            return;
        };
        let other = 1 - self.active_pane;
        let dst_dir = self.panes[other].tab().path.clone();
        let dst = dst_dir.join(&entry.name);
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

    pub fn filtered_palette_commands(query: &str) -> Vec<&'static PaletteCommand> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return PALETTE_COMMANDS.iter().collect();
        }
        PALETTE_COMMANDS
            .iter()
            .filter(|c| {
                c.label.to_ascii_lowercase().contains(&q)
                    || c.id.to_ascii_lowercase().contains(&q)
                    || c.shortcut.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn execute_command(&mut self, id: &str) {
        match id {
            "new_tab" => self.new_tab(),
            "close_tab" => self.close_tab(),
            "toggle_dual" => self.toggle_dual_pane(),
            "toggle_preview" => self.toggle_preview(),
            "toggle_hidden" => {
                let tab = self.active_tab_mut();
                tab.show_hidden = !tab.show_hidden;
                let shown = tab.show_hidden;
                self.reload_active();
                self.set_status(
                    if shown { "Showing hidden files" } else { "Hiding hidden files" },
                    false,
                );
            }
            "sort_cycle" => {
                let tab = self.active_tab_mut();
                tab.sort_key = tab.sort_key.next();
                let label = tab.sort_key.label();
                tab.resort();
                self.set_status(format!("Sort by {label}"), false);
            }
            "sort_reverse" => {
                let tab = self.active_tab_mut();
                tab.sort_desc = !tab.sort_desc;
                let dir = if tab.sort_desc { "descending" } else { "ascending" };
                tab.resort();
                self.set_status(format!("Sort {dir}"), false);
            }
            "filter" => {
                let current = self.active_tab().filter.clone();
                self.input = Some(InputModal {
                    kind: InputKind::Filter,
                    prompt: "Filter folder".to_string(),
                    value: current,
                    cursor_selected: 0,
                });
            }
            "search" => {
                self.input = Some(InputModal {
                    kind: InputKind::SearchQuery,
                    prompt: "Recursive search".to_string(),
                    value: String::new(),
                    cursor_selected: 0,
                });
            }
            "new_file" => {
                self.input = Some(InputModal {
                    kind: InputKind::NewFile,
                    prompt: "New file name".to_string(),
                    value: String::new(),
                    cursor_selected: 0,
                });
            }
            "new_dir" => {
                self.input = Some(InputModal {
                    kind: InputKind::NewDir,
                    prompt: "New folder name".to_string(),
                    value: String::new(),
                    cursor_selected: 0,
                });
            }
            "rename" => {
                if let Some(entry) = self.active_tab().selected_entry().cloned() {
                    self.input = Some(InputModal {
                        kind: InputKind::Rename { target: entry.path },
                        prompt: "Rename to".to_string(),
                        value: entry.name,
                        cursor_selected: 0,
                    });
                }
            }
            "copy_other" => self.transfer_to_other_pane(false),
            "move_other" => self.transfer_to_other_pane(true),
            "yank" => self.yank_selected(ClipboardMode::Copy),
            "cut" => self.yank_selected(ClipboardMode::Cut),
            "paste" => self.paste_clipboard(),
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
            "goto" => {
                let p = self.active_tab().path.to_string_lossy().into_owned();
                self.input = Some(InputModal {
                    kind: InputKind::GoToPath,
                    prompt: "Go to path".to_string(),
                    value: p,
                    cursor_selected: 0,
                });
            }
            "refresh" => {
                self.reload_active();
                self.set_status("Refreshed", false);
            }
            "help" => self.show_help = true,
            "quit" => self.should_quit = true,
            _ => {}
        }
    }

    pub fn submit_input(&mut self) {
        let Some(modal) = self.input.take() else {
            return;
        };
        let val = modal.value.trim().to_string();
        match modal.kind {
            InputKind::Filter => {
                self.active_tab_mut().filter = modal.value;
                self.active_tab_mut().recompute_filter();
                self.request_preview_if_enabled();
            }
            InputKind::NewFile => {
                if val.is_empty() {
                    return;
                }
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
                if val.is_empty() {
                    return;
                }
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
                if val.is_empty() {
                    return;
                }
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
            InputKind::GoToPath => {
                if !val.is_empty() {
                    self.navigate_active(PathBuf::from(val));
                }
            }
            InputKind::SearchQuery => {
                if val.is_empty() {
                    return;
                }
                let root = self.active_tab().path.clone();
                let show_hidden = self.active_tab().show_hidden;
                let generation = self.worker.request_search(root.clone(), val.clone(), show_hidden);
                self.search = SearchState {
                    active: true,
                    root,
                    query: val,
                    results: Vec::new(),
                    selected: 0,
                    scroll: 0,
                    loading: true,
                    last_gen: generation,
                    elapsed_ms: None,
                    capped: false,
                };
            }
            InputKind::CommandPalette => {
                let cmds = Self::filtered_palette_commands(&modal.value);
                if let Some(cmd) = cmds.get(modal.cursor_selected) {
                    self.execute_command(cmd.id);
                }
            }
        }
    }
}
