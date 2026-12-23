//! Files left for the connected iPhones, which take them whenever they like, without a QR. Their
//! paths are in outbox.txt next to the exe until one was taken. The server is the one of direct.rs;
//! a phone sees these files and nothing else on the PC.

use crate::{Item, Shared, paste, random_token, settings};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

fn file() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("outbox.txt"))
}

/// Screenshots and the like, which would be gone when the window closes.
fn own_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("outbox"))
}

fn read() -> Vec<PathBuf> {
    let text = file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    text.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

fn write(list: &[PathBuf]) -> io::Result<()> {
    let lines: Vec<&str> = list.iter().filter_map(|p| p.to_str()).collect();
    settings::replace(&file().ok_or(io::ErrorKind::NotFound)?, &lines.join("\n"))
}

/// The ones that are still there.
pub fn list() -> Vec<PathBuf> {
    read().into_iter().filter(|p| p.is_file()).collect()
}

pub fn put(paths: Vec<PathBuf>) -> io::Result<()> {
    let _one = settings::lock();
    let mut list = list();
    for path in paths {
        let path = if path.starts_with(paste::images_root()) { keep(&path)? } else { path };
        if !list.contains(&path) {
            list.push(path);
        }
    }
    write(&list)
}

fn keep(path: &Path) -> io::Result<PathBuf> {
    let dir = own_folder().ok_or(io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let part = dir.join(format!("{}.{}", random_token(8), crate::receive::PART_EXT));
    std::fs::copy(path, &part)?;
    crate::receive::place(&part, &dir, &name)
}

pub fn remove(path: &Path) -> io::Result<()> {
    let _one = settings::lock();
    let mut list = read();
    list.retain(|p| p != path);
    write(&list)
}

// ---------------------------------------------------------------- in the icon's process

/// The files as the phone sees them. The ids start over with every run, so the address of a list
/// holds `run`: an old page never gets another file than the one it shows.
pub fn shared() -> (&'static Arc<Shared>, &'static str) {
    static BOX: OnceLock<(Arc<Shared>, String)> = OnceLock::new();
    let (shared, run) = BOX.get_or_init(|| (Arc::new(Shared { once: true, ..Shared::new(None, None) }), random_token(8)));
    (shared, run)
}

/// Brings the list up to date before the phone looks at it.
pub fn refresh() -> &'static Arc<Shared> {
    let (sh, _) = shared();
    let want = list();
    for (id, item, state) in sh.live() {
        // A taken one keeps its id for a phone that is not quite done with it.
        let changed = std::fs::metadata(&item.path).map_or(true, |m| m.len() != item.size);
        if !state.done && (changed || !want.contains(&item.path)) {
            sh.remove(id);
        }
    }
    let have: Vec<PathBuf> = sh.live().iter().filter(|(_, _, f)| !f.done).map(|(_, it, _)| it.path.clone()).collect();
    let new = want.into_iter().filter(|p| !have.contains(p)).filter_map(|p| {
        let size = std::fs::metadata(&p).ok()?.len();
        Some(Arc::new(Item::file(p, size)))
    });
    sh.append(new.collect());
    tidy();
    sh
}

/// Takes what has arrived off the list.
pub fn sweep() {
    for (_, item, state) in shared().0.live() {
        if state.done && read().contains(&item.path) {
            let _ = remove(&item.path);
        }
    }
}

/// Deletes our own copies a day after they were taken.
fn tidy() {
    let Some(dir) = own_folder() else { return };
    let want = read();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        if !want.contains(&path) && age.is_some_and(|d| d > Duration::from_secs(86400)) {
            let _ = std::fs::remove_file(path);
        }
    }
}
