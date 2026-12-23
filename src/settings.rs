//! Small choices kept in settings.txt next to the exe, one `name=value` per line.

use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::w;

/// "on" saves HEIC photos from the iPhone as JPG.
pub const HEIC: &str = "heic_to_jpg";
/// Where received files go, when it is not Downloads\From iPhone.
pub const FOLDER: &str = "folder";
/// "kind" or "month": folders inside that one.
pub const SORT: &str = "sort";
/// "off" saves a file again that is there already.
pub const SKIP_SAME: &str = "skip_same";
/// "on" opens links from the iPhone in the browser.
pub const OPEN_LINKS: &str = "open_links";
/// "on" lets connected iPhones take the files left for them (outbox.rs).
pub const OUTBOX: &str = "outbox";
/// "on" lets connected iPhones read the clipboard, and puts their text on it.
pub const CLIPBOARD: &str = "clipboard";
/// "on" keeps Ctrl+Alt+S for a screenshot.
pub const SHOT: &str = "screenshot_key";

/// The window and the icon's process change the same files.
pub struct Lock(HANDLE);

pub fn lock() -> Lock {
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\qr-send-files")).unwrap_or_default();
        if !mutex.is_invalid() {
            WaitForSingleObject(mutex, 3000);
        }
        Lock(mutex)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = ReleaseMutex(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("settings.txt"))
}

fn read() -> String {
    path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default()
}

pub fn get(name: &str) -> Option<String> {
    read().lines().find_map(|l| Some(l.strip_prefix(name)?.strip_prefix('=')?.trim().to_string()))
}

pub fn on(name: &str) -> bool {
    get(name).as_deref() == Some("on")
}

/// For the ones that are on until they are turned off.
pub fn off(name: &str) -> bool {
    get(name).as_deref() == Some("off")
}

pub fn set(values: &[(&str, &str)]) -> std::io::Result<()> {
    let _one = lock();
    let path = path().ok_or(std::io::ErrorKind::NotFound)?;
    let old = read();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !values.iter().any(|(name, _)| l.strip_prefix(name).is_some_and(|r| r.starts_with('='))))
        .map(String::from)
        .collect();
    lines.extend(values.iter().map(|(name, value)| format!("{name}={value}")));
    replace(&path, &lines.join("\n"))
}

/// Writes a file whole, so another window never reads half of it.
pub fn replace(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}
