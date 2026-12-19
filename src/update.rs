//! Updates and downloads from the project's GitHub releases.
//! Uses Windows' own curl.exe (built in since Windows 10 1803), so no HTTPS crate is needed.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

pub const REPO: &str = "Abdulleellah/qr-send";
const SETUP_ASSET: &str = "SendToIPhone-Setup.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The iPhone shortcut kept in the repo; opening it on the iPhone offers Add Shortcut.
pub fn shortcut_url() -> String {
    format!("https://github.com/{REPO}/raw/main/assets/Save%20from%20PC.shortcut")
}

#[derive(Clone, PartialEq)]
pub enum Check {
    Idle,
    Checking,
    UpToDate,
    Available(String),
    Downloading,
    Failed(String),
}

fn curl() -> Command {
    let exe = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("curl.exe"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("curl.exe"));
    let mut c = Command::new(exe);
    c.args(["-fsSL", "--max-time", "30"]).creation_flags(CREATE_NO_WINDOW);
    c
}

/// Tag of the latest release, e.g. "v1.2.0".
pub fn latest_tag(repo: &str) -> Result<String, String> {
    let out = curl()
        .args(["-H", "Accept: application/vnd.github+json"])
        .arg(format!("https://api.github.com/repos/{repo}/releases/latest"))
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("Could not reach GitHub".into());
    }
    parse_tag(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "No release found".into())
}

fn parse_tag(json: &str) -> Option<String> {
    let rest = &json[json.find("\"tag_name\"")? + 10..];
    let rest = &rest[rest.find('"')? + 1..];
    Some(rest[..rest.find('"')?].to_string())
}

fn version(s: &str) -> Vec<u32> {
    s.trim_start_matches(['v', 'V']).split('.').map(|p| p.trim().parse().unwrap_or(0)).collect()
}

/// True when `tag` is a newer version than `current`.
pub fn is_newer(tag: &str, current: &str) -> bool {
    let (mut a, mut b) = (version(tag), version(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Checks in the background and writes the result into `state`.
pub fn check(state: Arc<Mutex<Check>>, quiet_on_error: bool) {
    *state.lock().unwrap() = Check::Checking;
    std::thread::spawn(move || {
        let result = match latest_tag(REPO) {
            Ok(tag) if is_newer(&tag, env!("CARGO_PKG_VERSION")) => Check::Available(tag),
            Ok(_) => Check::UpToDate,
            Err(_) if quiet_on_error => Check::Idle,
            Err(e) => Check::Failed(e),
        };
        *state.lock().unwrap() = result;
    });
}

/// Downloads the installer of `tag` and starts it; it shows the Update window and replaces this copy.
pub fn install(state: Arc<Mutex<Check>>, tag: String) {
    *state.lock().unwrap() = Check::Downloading;
    std::thread::spawn(move || {
        let path = std::env::temp_dir().join(SETUP_ASSET);
        let url = format!("https://github.com/{REPO}/releases/download/{tag}/{SETUP_ASSET}");
        let ok = curl().arg("-o").arg(&path).arg(url).status().is_ok_and(|s| s.success());
        let result = if ok && Command::new(&path).spawn().is_ok() {
            Check::Idle
        } else {
            Check::Failed("Download failed".into())
        };
        *state.lock().unwrap() = result;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v1.2.0", "1.1.0"));
        assert!(is_newer("v1.10", "1.9.9"));
        assert!(!is_newer("v1.1.0", "1.1.0"));
        assert!(!is_newer("v1.0.9", "1.1.0"));
    }

    #[test]
    fn tag() {
        assert_eq!(parse_tag(r#"{"url":"x", "tag_name": "v1.2.0","name":"y"}"#).as_deref(), Some("v1.2.0"));
        assert_eq!(parse_tag("{}"), None);
    }

    /// Hits the real GitHub API (a public repo), to prove the curl path works.
    #[test]
    #[ignore]
    fn live() {
        let tag = latest_tag("redis-rs/redis-rs").unwrap();
        assert!(tag.contains('.'), "{tag}");
    }
}
