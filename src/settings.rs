//! Small choices kept in settings.txt next to the exe, one `name=value` per line.

use std::path::PathBuf;

/// "on" saves HEIC photos from the iPhone as JPG.
pub const HEIC: &str = "heic_to_jpg";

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

pub fn set(values: &[(&str, &str)]) -> std::io::Result<()> {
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
