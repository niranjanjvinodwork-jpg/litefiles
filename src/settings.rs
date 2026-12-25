//! Zero-dependency persistent settings & extensible `.ini` preview plugin registry.
//! Config file: `%APPDATA%\litefiles\settings.ini` (or `~/.config/litefiles/settings.ini`).
//! Plugins dir: `%APPDATA%\litefiles\plugins\*.ini`.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct CustomPlugin {
    pub name: String,
    pub extensions: Vec<String>,
    pub command: String,
    pub enabled: bool,
    pub file_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub enable_images: bool,
    pub enable_pdf: bool,
    pub enable_office: bool,
    pub enable_spreadsheets: bool,
    pub enable_media: bool,
    pub enable_fonts: bool,
    pub enable_archives: bool,
    pub enable_text: bool,
    pub enable_hex: bool,
    pub start_with_windows: bool,
    pub plugins: Vec<CustomPlugin>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enable_images: true,
            enable_pdf: true,
            enable_office: true,
            enable_spreadsheets: true,
            enable_media: true,
            enable_fonts: true,
            enable_archives: true,
            enable_text: true,
            enable_hex: true,
            start_with_windows: true,
            plugins: Vec::new(),
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("litefiles"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|p| p.join("litefiles"))
    }
}

pub fn plugins_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("plugins"))
}

pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.ini"))
}

/// Enable or disable starting LiteFiles automatically when Windows logs in
/// using HKCU\Software\Microsoft\Windows\CurrentVersion\Run (no admin needed).
#[cfg(windows)]
pub fn sync_windows_startup(enabled: bool) {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut cmd = crate::engines::silent_command(Path::new("reg"));
    if enabled {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let value = format!("\"{}\" --quicklook-daemon", exe.display());
        cmd.args(["add", key, "/v", "LiteFiles", "/t", "REG_SZ", "/d", &value, "/f"]);
    } else {
        cmd.args(["delete", key, "/v", "LiteFiles", "/f"]);
    }
    let _ = cmd.output();
}

#[cfg(not(windows))]
pub fn sync_windows_startup(_enabled: bool) {}

fn parse_bool(s: &str, default: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        if let Some(path) = settings_path() {
            if let Ok(content) = fs::read_to_string(&path) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                        continue;
                    }
                    if let Some((k, v)) = trimmed.split_once('=') {
                        match k.trim() {
                            "enable_images" => s.enable_images = parse_bool(v, s.enable_images),
                            "enable_pdf" => s.enable_pdf = parse_bool(v, s.enable_pdf),
                            "enable_office" => s.enable_office = parse_bool(v, s.enable_office),
                            "enable_spreadsheets" => {
                                s.enable_spreadsheets = parse_bool(v, s.enable_spreadsheets)
                            }
                            "enable_media" => s.enable_media = parse_bool(v, s.enable_media),
                            "enable_fonts" => s.enable_fonts = parse_bool(v, s.enable_fonts),
                            "enable_archives" => s.enable_archives = parse_bool(v, s.enable_archives),
                            "enable_text" => s.enable_text = parse_bool(v, s.enable_text),
                            "enable_hex" => s.enable_hex = parse_bool(v, s.enable_hex),
                            "start_with_windows" => {
                                s.start_with_windows = parse_bool(v, s.start_with_windows)
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        s.reload_plugins();
        s
    }

    pub fn save(&self) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = format!(
            "# litefiles settings\n\
enable_images={}\n\
enable_pdf={}\n\
enable_office={}\n\
enable_spreadsheets={}\n\
enable_media={}\n\
enable_fonts={}\n\
enable_archives={}\n\
enable_text={}\n\
enable_hex={}\n\
start_with_windows={}\n",
            self.enable_images,
            self.enable_pdf,
            self.enable_office,
            self.enable_spreadsheets,
            self.enable_media,
            self.enable_fonts,
            self.enable_archives,
            self.enable_text,
            self.enable_hex,
            self.start_with_windows,
        );
        let _ = fs::write(path, body);
    }

    pub fn reload_plugins(&mut self) {
        self.plugins.clear();
        let Some(dir) = plugins_dir() else {
            return;
        };
        let _ = fs::create_dir_all(&dir);
        // Write a helpful example file once if plugins dir is empty
        let readme = dir.join("README.txt");
        if !readme.exists() {
            let _ = fs::write(
                &readme,
                "Drop .ini preview handler plugins in this folder.\r\n\
Example (cad.ini):\r\n\
name=CAD Preview\r\n\
extensions=dwg,dxf\r\n\
command=C:\\Tools\\cad_preview.exe \"{path}\" \"{out}\"\r\n\
enabled=true\r\n",
            );
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|e| e.to_str())
                .map_or(false, |e| e.eq_ignore_ascii_case("ini"))
            {
                if let Some(plugin) = load_plugin_ini(&path) {
                    self.plugins.push(plugin);
                }
            }
        }
        self.plugins.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    pub fn save_plugin_enabled(&self, plugin: &CustomPlugin) {
        let Ok(content) = fs::read_to_string(&plugin.file_path) else {
            return;
        };
        let mut found = false;
        let mut out = String::new();
        for line in content.lines() {
            if let Some((k, _)) = line.split_once('=') {
                if k.trim() == "enabled" {
                    out.push_str(&format!("enabled={}\n", plugin.enabled));
                    found = true;
                    continue;
                }
            }
            out.push_str(line);
            out.push('\n');
        }
        if !found {
            out.push_str(&format!("enabled={}\n", plugin.enabled));
        }
        let _ = fs::write(&plugin.file_path, out);
    }

    pub fn find_plugin_for_ext(&self, ext: &str) -> Option<&CustomPlugin> {
        let ext_l = ext.to_ascii_lowercase();
        self.plugins
            .iter()
            .find(|p| p.enabled && p.extensions.iter().any(|e| e == &ext_l))
    }
}

fn load_plugin_ini(path: &Path) -> Option<CustomPlugin> {
    let content = fs::read_to_string(path).ok()?;
    let mut name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Plugin")
        .to_string();
    let mut extensions = Vec::new();
    let mut command = String::new();
    let mut enabled = true;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            match k.trim() {
                "name" => name = v.trim().to_string(),
                "extensions" => {
                    extensions = v
                        .split(',')
                        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                        .filter(|e| !e.is_empty())
                        .collect();
                }
                "command" => command = v.trim().to_string(),
                "enabled" => enabled = parse_bool(v, true),
                _ => {}
            }
        }
    }

    if extensions.is_empty() || command.is_empty() {
        return None;
    }
    Some(CustomPlugin {
        name,
        extensions,
        command,
        enabled,
        file_path: path.to_path_buf(),
    })
}

/// Format-toggle bitset snapshot passed to `FsWorker` so preview threads stay lock-free.
#[derive(Debug, Clone)]
pub struct PreviewFlags {
    pub images: bool,
    pub pdf: bool,
    pub office: bool,
    pub spreadsheets: bool,
    pub media: bool,
    pub fonts: bool,
    pub archives: bool,
    pub text: bool,
    pub hex: bool,
    pub plugins: Vec<CustomPlugin>,
}

impl From<&Settings> for PreviewFlags {
    fn from(s: &Settings) -> Self {
        Self {
            images: s.enable_images,
            pdf: s.enable_pdf,
            office: s.enable_office,
            spreadsheets: s.enable_spreadsheets,
            media: s.enable_media,
            fonts: s.enable_fonts,
            archives: s.enable_archives,
            text: s.enable_text,
            hex: s.enable_hex,
            plugins: s.plugins.iter().filter(|p| p.enabled).cloned().collect(),
        }
    }
}

impl Default for PreviewFlags {
    fn default() -> Self {
        Self::from(&Settings::default())
    }
}

impl PreviewFlags {
    pub fn find_plugin_for_ext(&self, ext: &str) -> Option<&CustomPlugin> {
        let ext_l = ext.to_ascii_lowercase();
        self.plugins
            .iter()
            .find(|p| p.enabled && p.extensions.iter().any(|e| e == &ext_l))
    }
}
