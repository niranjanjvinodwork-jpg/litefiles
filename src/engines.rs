//! Zero-network detection of optional locally-installed offline conversion engines.
//! `liteconvert` never downloads, phones home, or uploads any file.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct DetectedEngines {
    pub ffmpeg: Option<PathBuf>,
    pub libreoffice: Option<PathBuf>,
    pub pandoc: Option<PathBuf>,
    pub calibre: Option<PathBuf>,
    pub ghostscript: Option<PathBuf>,
}

impl DetectedEngines {
    /// Cached once per process to avoid repeated PATH/Program Files scans on every conversion.
    pub fn cached() -> &'static Self {
        static CACHE: std::sync::OnceLock<DetectedEngines> = std::sync::OnceLock::new();
        CACHE.get_or_init(Self::detect)
    }

    pub fn detect() -> Self {
        Self {
            ffmpeg: find_tool(&["ffmpeg", "ffmpeg.exe"], &[
                r"C:\Program Files\ffmpeg\bin\ffmpeg.exe",
                r"C:\ffmpeg\bin\ffmpeg.exe",
            ]),
            libreoffice: find_tool(&["soffice", "soffice.exe", "libreoffice"], &[
                r"C:\Program Files\LibreOffice\program\soffice.exe",
                r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
            ]),
            pandoc: find_tool(&["pandoc", "pandoc.exe"], &[
                r"C:\Program Files\Pandoc\pandoc.exe",
            ]),
            calibre: find_tool(&["ebook-convert", "ebook-convert.exe"], &[
                r"C:\Program Files\Calibre2\ebook-convert.exe",
                r"C:\Program Files (x86)\Calibre2\ebook-convert.exe",
            ]),
            ghostscript: find_tool(&["gswin64c", "gswin64c.exe", "gs"], &[
                r"C:\Program Files\gs",
            ]),
        }
    }

    pub fn summary_rows(&self) -> Vec<(&'static str, &'static str, Option<&Path>)> {
        vec![
            ("FFmpeg", "Video, audio, HEIC/AVIF, subtitles", self.ffmpeg.as_deref()),
            ("LibreOffice", "Word, Excel, PowerPoint, ODT, RTF → PDF", self.libreoffice.as_deref()),
            ("Pandoc", "Markdown, HTML, LaTeX, DOCX, EPUB", self.pandoc.as_deref()),
            ("Calibre", "EPUB, MOBI, AZW3, e-books", self.calibre.as_deref()),
            ("Ghostscript", "PDF compress, EPS, PostScript", self.ghostscript.as_deref()),
        ]
    }
}

fn find_tool(names: &[&str], win_paths: &[&str]) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    #[cfg(windows)]
    {
        for raw in win_paths {
            let p = PathBuf::from(raw);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = win_paths;
    }
    None
}

/// Configure a child command to run silently at below-normal priority on Windows.
pub fn silent_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    cmd
}
