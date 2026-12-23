//! Which files came from the phone before, so that the same photo sent again is not saved twice.
//! seen.txt next to the exe holds a fingerprint and the place of each, newest last.

use crate::settings;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const KEEP: usize = 5000;
/// How much of both ends goes into the fingerprint.
const PART: u64 = 1 << 20;

fn file() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("seen.txt"))
}

/// Size and a checksum of the first and last megabyte: quick for a big video too.
pub fn print(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    file.by_ref().take(PART).read_to_end(&mut data)?;
    if size > PART {
        file.seek(SeekFrom::Start(PART.max(size - PART.min(size))))?;
        file.take(PART).read_to_end(&mut data)?;
    }
    // FNV-1a, twice with different starts: this has to stay the same between versions.
    let hash = |start: u64| data.iter().fold(start, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3));
    Ok(format!("{size:x}-{:016x}{:016x}", hash(0xcbf2_9ce4_8422_2325), hash(0x9e37_79b9_7f4a_7c15)))
}

pub fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// Where the content of `part` is saved already.
pub fn find(print: &str, part: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file()?).ok()?;
    text.lines().rev().find_map(|line| {
        let mut fields = line.splitn(3, '\t');
        let (known, how, path) = (fields.next()?, fields.next()?, PathBuf::from(fields.next()?));
        if known != print || !path.is_file() {
            return None;
        }
        // A photo that became a JPG has other bytes now, the rest can be compared.
        (how == "jpg" || same_bytes(part, &path).unwrap_or(false)).then_some(path)
    })
}

/// `converted`: the file at `path` was made from what arrived.
pub fn remember(print: &str, path: &Path, converted: bool) {
    let (Some(file), Some(path)) = (file(), path.to_str()) else { return };
    let _one = settings::lock();
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let new = format!("{print}\t{}\t{path}", if converted { "jpg" } else { "" });
    let mut lines: Vec<&str> = old.lines().filter(|l| *l != new).collect();
    lines.push(&new);
    let from = lines.len().saturating_sub(KEEP);
    let _ = settings::replace(&file, &lines[from..].join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_files_apart() {
        let dir = std::env::temp_dir().join(format!("qr-send-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, change: Option<usize>| {
            let mut data = vec![7u8; 5 << 20];
            if let Some(at) = change {
                data[at] = 8;
            }
            std::fs::write(dir.join(name), data).unwrap();
            dir.join(name)
        };
        let (a, b, end, middle) = (make("a", None), make("b", None), make("c", Some((5 << 20) - 1)), make("d", Some(2 << 20)));
        assert_eq!(print(&a).unwrap(), print(&b).unwrap());
        assert_ne!(print(&a).unwrap(), print(&end).unwrap());
        // Only the comparison sees a change in the middle.
        assert_eq!(print(&a).unwrap(), print(&middle).unwrap());
        assert!(same_bytes(&a, &b).unwrap() && !same_bytes(&a, &middle).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
