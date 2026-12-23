//! "Download all": every file on the list as one ZIP, made while it is sent. Nothing is
//! compressed (photos and videos would not get smaller), so the size and the place of every byte
//! are known beforehand and a broken download can be resumed like any other.

use crate::{Item, Shared, ascii_name, header, history, not_found, percent_encode, wanted};
use std::collections::HashSet;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Method, Request, Response, StatusCode};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::WindowsProgramming::FileTimeToDosDateTime;

/// The plain ZIP format ends at 4 GiB and 65,535 files; a little is left for the headers.
const MAX_BYTES: u64 = u32::MAX as u64 - (64 << 20);
const MAX_FILES: usize = 10_000;

/// The files that go into the ZIP, or nothing when there is no point or no room.
pub fn files(sh: &Shared) -> Vec<(usize, Arc<Item>)> {
    let files: Vec<_> =
        sh.ready(None).into_iter().filter(|(_, it, f)| it.text.is_none() && !(sh.once && f.done)).map(|(i, it, _)| (i, it)).collect();
    let total: u64 = files.iter().map(|(_, it)| it.size).sum();
    if (2..=MAX_FILES).contains(&files.len()) && total <= MAX_BYTES { files } else { Vec::new() }
}

enum Part {
    Bytes(Vec<u8>),
    File(usize, Arc<Item>),
}

struct Archive {
    /// Each with the offset it starts at.
    parts: Vec<(u64, Part)>,
    size: u64,
    /// Changes whenever a file in it does.
    tag: String,
}

impl Archive {
    fn new(files: &[(usize, Arc<Item>)]) -> io::Result<Archive> {
        let mut parts = Vec::new();
        let mut directory = Vec::new();
        let mut names = HashSet::new();
        let mut hash = DefaultHasher::new();
        let mut at = 0u64;
        for (id, item) in files {
            let modified = std::fs::metadata(&item.path)?.modified()?;
            let crc = checksum(item, modified)?;
            let name = unique(&item.name, &mut names);
            (&name, item.size, crc, modified).hash(&mut hash);
            let (date, time) = dos_time(modified);
            // The fields both headers share, from "version needed" to "extra length".
            let mut common = Vec::new();
            for n in [20u16, 0x0800, 0, time, date] {
                common.extend(n.to_le_bytes());
            }
            for n in [crc, item.size as u32, item.size as u32] {
                common.extend(n.to_le_bytes());
            }
            common.extend((name.len() as u16).to_le_bytes());
            common.extend([0; 2]);

            directory.extend(b"PK\x01\x02\x14\x00");
            directory.extend(&common);
            directory.extend([0; 10]); // comment, disk and attributes
            directory.extend((at as u32).to_le_bytes());
            directory.extend(name.as_bytes());

            let mut local = b"PK\x03\x04".to_vec();
            local.extend(&common);
            local.extend(name.as_bytes());
            let length = local.len() as u64;
            parts.push((at, Part::Bytes(local)));
            parts.push((at + length, Part::File(*id, item.clone())));
            at += length + item.size;
        }
        let count = (files.len() as u16).to_le_bytes();
        let start = at;
        let length = directory.len() as u32;
        directory.extend(b"PK\x05\x06\0\0\0\0");
        directory.extend([count, count].concat());
        directory.extend(length.to_le_bytes());
        directory.extend((start as u32).to_le_bytes());
        directory.extend([0; 2]);
        let size = start + directory.len() as u64;
        parts.push((start, Part::Bytes(directory)));
        Ok(Archive { parts, size, tag: format!("\"zip-{:x}\"", hash.finish()) })
    }

    /// The part the byte at `at` is in.
    fn part_at(&self, at: u64) -> usize {
        self.parts.partition_point(|(start, _)| *start <= at) - 1
    }

    fn end_of(&self, part: usize) -> u64 {
        self.parts.get(part + 1).map_or(self.size, |(start, _)| *start)
    }
}

/// "a.jpg", then "a (2).jpg" for another file of that name. iOS and Windows ignore the case.
fn unique(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, ext) = crate::receive::split_ext(name);
    (1..)
        .map(|n| if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") })
        .find(|name| taken.insert(name.to_lowercase()))
        .unwrap()
}

fn dos_time(t: SystemTime) -> (u16, u16) {
    let since_1601 = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100) + 116_444_736_000_000_000;
    let utc = FILETIME { dwLowDateTime: since_1601 as u32, dwHighDateTime: (since_1601 >> 32) as u32 };
    let (mut local, mut date, mut time) = (FILETIME::default(), 0, 0);
    let ok = unsafe {
        FileTimeToLocalFileTime(&utc, &mut local).and_then(|()| FileTimeToDosDateTime(&local, &mut date, &mut time))
    };
    // 1 January 1980, the first day the format knows.
    if ok.is_ok() { (date, time) } else { (0x21, 0) }
}

const TABLES: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut n = 1;
    while n < 8 {
        let mut i = 0;
        while i < 256 {
            t[n][i] = t[n - 1][i] >> 8 ^ t[0][(t[n - 1][i] & 0xFF) as usize];
            i += 1;
        }
        n += 1;
    }
    t
};

/// CRC-32, eight bytes at a time. Starts from and returns the running (inverted) value.
fn crc32(mut crc: u32, data: &[u8]) -> u32 {
    static T: [[u32; 256]; 8] = TABLES;
    let (eights, rest) = data.as_chunks::<8>();
    for b in eights {
        let a = crc ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        crc = T[7][(a & 0xFF) as usize]
            ^ T[6][(a >> 8 & 0xFF) as usize]
            ^ T[5][(a >> 16 & 0xFF) as usize]
            ^ T[4][(a >> 24) as usize]
            ^ T[3][b[4] as usize]
            ^ T[2][b[5] as usize]
            ^ T[1][b[6] as usize]
            ^ T[0][b[7] as usize];
    }
    for b in rest {
        crc = crc >> 8 ^ T[0][((crc ^ *b as u32) & 0xFF) as usize];
    }
    crc
}

/// Read once per version of the file.
fn checksum(item: &Item, modified: SystemTime) -> io::Result<u32> {
    let mut known = item.crc.lock().unwrap();
    if let Some((when, crc)) = *known
        && when == modified
    {
        return Ok(crc);
    }
    let mut file = File::open(&item.path)?;
    let mut buf = vec![0; 1 << 20];
    let (mut crc, mut size) = (!0, 0);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        crc = crc32(crc, &buf[..n]);
        size += n as u64;
    }
    if size != item.size {
        return Err(io::ErrorKind::InvalidData.into());
    }
    *known = Some((modified, !crc));
    Ok(!crc)
}

struct Sending {
    archive: Arc<Archive>,
    shared: Arc<Shared>,
    who: Option<IpAddr>,
    at: u64,
    end: u64,
    open: Option<(usize, File)>,
    finished: Arc<AtomicBool>,
}

impl Read for Sending {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.end || buf.is_empty() {
            return Ok(0);
        }
        // Empty files share their offset with what follows; `part_at` finds the last one.
        let part = self.archive.part_at(self.at);
        let (start, what) = &self.archive.parts[part];
        let inside = self.at - start;
        let room = (self.archive.end_of(part).min(self.end) - self.at).min(buf.len() as u64) as usize;
        let mut moved = None;
        let n = match what {
            Part::Bytes(bytes) => {
                buf[..room].copy_from_slice(&bytes[inside as usize..][..room]);
                room
            }
            Part::File(id, item) => {
                if self.open.as_ref().is_none_or(|(p, _)| *p != part) {
                    let mut file = File::open(&item.path)?;
                    file.seek(SeekFrom::Start(inside))?;
                    self.open = Some((part, file));
                }
                let n = self.open.as_mut().unwrap().1.read(&mut buf[..room])?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into()); // Cut short since the checksum.
                }
                moved = Some((*id, inside + n as u64));
                n
            }
        };
        self.at += n as u64;
        let now = Some(Instant::now());
        let mut p = self.shared.progress.lock().unwrap();
        p.last = now;
        p.last_byte = now;
        p.sent += n as u64;
        if let Some((id, reached)) = moved {
            let f = p.file(self.who, id);
            f.sent = f.sent.max(reached);
        }
        drop(p);
        self.finished.store(self.at == self.archive.size, Ordering::Relaxed);
        Ok(n)
    }
}

pub fn serve(req: Request, sh: &Arc<Shared>, who: Option<IpAddr>) {
    let files = files(sh);
    if files.is_empty() {
        return not_found(req);
    }
    sh.touch();
    let Ok(archive) = Archive::new(&files).map(Arc::new) else {
        return not_found(req);
    };
    sh.touch();
    let size = archive.size;
    let (start, end, status, resumes) = wanted(&req, &archive.tag, size);
    let t = unsafe { GetLocalTime() };
    let name = format!("From PC {}-{:02}-{:02} {:02}.{:02}.zip", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute);
    let mut headers = vec![
        header("Content-Type", "application/zip"),
        header("Accept-Ranges", "bytes"),
        header("ETag", &archive.tag),
        header(
            "Content-Disposition",
            &format!("attachment; filename=\"{}\"; filename*=UTF-8''{}", ascii_name(&name), percent_encode(&name)),
        ),
    ];
    if status == 206 {
        headers.push(header("Content-Range", &format!("bytes {start}-{end}/{size}")));
    }
    let real = *req.method() != Method::Head;
    let whole = start == 0 || resumes;
    {
        let mut p = sh.progress.lock().unwrap();
        p.active(who, true);
        p.via_shortcut = false;
        // What the phone already has: a ZIP is only worth something once it is complete.
        if real && whole {
            for (at, part) in &archive.parts {
                if let Part::File(id, item) = part {
                    let f = p.file(who, *id);
                    f.done = false;
                    f.sent = start.saturating_sub(*at).min(item.size);
                }
            }
        }
    }
    let finished = Arc::new(AtomicBool::new(false));
    let body = Sending {
        archive,
        shared: sh.clone(),
        who,
        at: start,
        end: end + 1,
        open: None,
        finished: finished.clone(),
    };
    let ok = req
        .respond(
            Response::new(StatusCode(status), headers, body, Some((end + 1 - start) as usize), None)
                .with_chunked_threshold(usize::MAX),
        )
        .is_ok();
    let arrived = ok && real && whole && finished.load(Ordering::Relaxed);
    {
        let mut p = sh.progress.lock().unwrap();
        p.active(who, false);
        p.last = Some(Instant::now());
        if arrived {
            for (id, item) in &files {
                let f = p.file(who, *id);
                f.done = true;
                f.sent = item.size;
            }
        }
    }
    if arrived {
        history::add(&files.iter().map(|(_, it)| it.original().to_path_buf()).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums() {
        assert_eq!(!crc32(!0, b"123456789"), 0xCBF4_3926);
        assert_eq!(!crc32(crc32(!0, b"1234"), b"56789"), 0xCBF4_3926);
        assert_eq!(!crc32(!0, b""), 0);
    }

    #[test]
    fn names_differ() {
        let mut taken = HashSet::new();
        let names: Vec<String> = ["a.jpg", "A.JPG", "a (2).jpg", "b"].iter().map(|n| unique(n, &mut taken)).collect();
        assert_eq!(names, ["a.jpg", "A (2).JPG", "a (2) (2).jpg", "b"]);
    }
}
