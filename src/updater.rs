//! Zero-dependency on-demand update checker for LiteFiles.
//! Only queries GitHub when the user clicks "Check for Updates" — 0% idle CPU.

#[cfg(windows)]
use std::path::Path;
use std::sync::mpsc::{self, Receiver};

pub const REPO_SLUG: &str = "niranjanjvinodwork-jpg/litefiles";
pub const REPO_ACTIONS_URL: &str =
    "https://github.com/niranjanjvinodwork-jpg/litefiles/actions/workflows/build.yml";
pub const REPO_RELEASES_URL: &str =
    "https://github.com/niranjanjvinodwork-jpg/litefiles/releases";

#[derive(Debug, Clone)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Available {
        label: String,
        url: String,
    },
    UpToDate(String),
    Error(String),
}

pub fn spawn_check_updates() -> Receiver<UpdateStatus> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let status = check_updates_blocking();
        let _ = tx.send(status);
    });
    rx
}

#[cfg(windows)]
fn check_updates_blocking() -> UpdateStatus {
    let current = env!("CARGO_PKG_VERSION");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; \
         $h=@{{'User-Agent'='litefiles-updater'}}; \
         try {{ \
           $r=Invoke-RestMethod -Headers $h -TimeoutSec 8 -Uri 'https://api.github.com/repos/{REPO_SLUG}/releases/latest'; \
           Write-Output ('REL|' + $r.tag_name + '|' + $r.html_url); exit 0 \
         }} catch {{}} \
         $runs=Invoke-RestMethod -Headers $h -TimeoutSec 8 -Uri 'https://api.github.com/repos/{REPO_SLUG}/actions/runs?branch=main&status=success&per_page=1'; \
         if ($runs.workflow_runs.Count -gt 0) {{ \
           $top=$runs.workflow_runs[0]; \
           $sha=$top.head_sha.Substring(0,7); \
           Write-Output ('CI|' + $sha + ' (' + $top.updated_at.Substring(0,10) + ')|' + $top.html_url) \
         }} else {{ Write-Output 'NONE||' }}"
    );
    let out = crate::engines::silent_command(Path::new("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .output();
    let Ok(out) = out else {
        return UpdateStatus::Error("Could not launch PowerShell to check updates.".to_string());
    };
    if !out.status.success() {
        return UpdateStatus::Error("Update check failed (check internet connection).".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    if let Some(rest) = line.strip_prefix("REL|") {
        let mut parts = rest.splitn(2, '|');
        let tag = parts.next().unwrap_or("").trim();
        let url = parts.next().unwrap_or(REPO_RELEASES_URL).trim();
        let norm_tag = tag.trim_start_matches('v');
        if !norm_tag.is_empty() && norm_tag != current {
            UpdateStatus::Available {
                label: format!("Version {tag} available (current v{current})"),
                url: url.to_string(),
            }
        } else {
            UpdateStatus::UpToDate(format!("Up to date (v{current})"))
        }
    } else if let Some(rest) = line.strip_prefix("CI|") {
        let mut parts = rest.splitn(2, '|');
        let label = parts.next().unwrap_or("latest build").trim();
        let url = parts.next().unwrap_or(REPO_ACTIONS_URL).trim();
        UpdateStatus::Available {
            label: format!("Latest Windows build ready: {label}"),
            url: url.to_string(),
        }
    } else {
        UpdateStatus::UpToDate(format!("Running v{current}"))
    }
}

#[cfg(not(windows))]
fn check_updates_blocking() -> UpdateStatus {
    UpdateStatus::UpToDate(format!("Running v{}", env!("CARGO_PKG_VERSION")))
}

fn is_safe_https_url(url: &str) -> bool {
    url.starts_with("https://")
        && !url
            .chars()
            .any(|c| matches!(c, '&' | '|' | '<' | '>' | '^' | '"' | '\r' | '\n' | '%'))
}

/// Open a URL safely in the user's default browser without spawning a visible console.
pub fn open_url(url: &str) {
    if !is_safe_https_url(url) {
        return;
    }
    #[cfg(windows)]
    {
        let _ = crate::engines::silent_command(Path::new("cmd"))
            .args(["/c", "start", "", url])
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_blocks_injection() {
        assert!(is_safe_https_url(
            "https://github.com/niranjanjvinodwork-jpg/litefiles/releases"
        ));
        assert!(!is_safe_https_url("http://example.com"));
        assert!(!is_safe_https_url("https://example.com & calc.exe"));
        assert!(!is_safe_https_url("https://example.com\"|whoami"));
    }
}
