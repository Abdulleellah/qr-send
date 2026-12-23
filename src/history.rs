//! The files that reached the iPhone lately, to send one again with a click. Only their paths are
//! kept, in history.txt next to the exe, newest first. Text and links are never written down.

use crate::settings;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const KEEP: usize = 30;

static WRITING: Mutex<()> = Mutex::new(());

fn file() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("history.txt"))
}

fn read() -> Vec<PathBuf> {
    let text = file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    text.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

/// Puts files that just arrived on top.
pub fn add(paths: &[PathBuf]) {
    let _one = WRITING.lock().unwrap();
    // Pasted screenshots are deleted when the window closes.
    let temporary = crate::paste::images_root();
    let new: Vec<PathBuf> = paths.iter().filter(|p| !p.starts_with(&temporary)).cloned().collect();
    let Some(file) = file().filter(|_| !new.is_empty()) else { return };
    let _ = settings::replace(&file, &merge(new, read()));
}

fn merge(mut list: Vec<PathBuf>, old: Vec<PathBuf>) -> String {
    for path in old {
        if !list.contains(&path) {
            list.push(path);
        }
    }
    list.truncate(KEEP);
    list.iter().filter_map(|p| p.to_str()).collect::<Vec<_>>().join("\n")
}

/// The ones that are still there. May wait for a sleeping disk or a network folder.
pub fn load() -> Vec<PathBuf> {
    read().into_iter().filter(|p: &PathBuf| Path::is_file(p)).collect()
}

pub fn clear() {
    let _one = WRITING.lock().unwrap();
    if let Some(file) = file() {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_repeats() {
        let list = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(merge(list(&["c", "a"]), list(&["a", "b"])), "c\na\nb");
        let many: Vec<PathBuf> = (0..50).map(|n| n.to_string().into()).collect();
        assert_eq!(merge(list(&["new"]), many).lines().count(), KEEP);
    }
}
