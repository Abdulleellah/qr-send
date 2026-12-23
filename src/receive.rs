//! Files from the iPhone. The page sends each file in small pieces; they are written straight to
//! a temporary file in Downloads\From iPhone, which gets its real name once it is complete.

use crate::tray::News;
use crate::{Caller, Item, Shared, convert, percent_decode, popup, seen, settings, thumb, tray, ui};
use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tiny_http::{Request, Response};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, MOVE_FILE_FLAGS, MoveFileExW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::HSTRING;

/// The largest request body taken; the page sends half of this at a time.
pub const MAX_PIECE: usize = 8 * 1024 * 1024;
/// Longest saved file name, in UTF-16 units, so the whole path stays well under Windows' 260.
const MAX_NAME: usize = 120;
pub const PART_EXT: &str = "qrsend-part";

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Moving,
    Done,
    Failed,
}

/// One file on its way in, or already saved.
#[derive(Clone)]
pub struct Incoming {
    /// Made by the page from the file itself: a retried piece carries the same one, and so does
    /// the file when it is picked again, so it carries on where it stopped.
    id: String,
    /// Files picked together on the phone, for the overall progress.
    pub batch: String,
    pub name: String,
    pub size: u64,
    /// Every byte before this one is on disk.
    pub got: u64,
    pub state: State,
    file: Option<Arc<File>>,
    part: PathBuf,
    touched: Instant,
    /// The saved file, for the preview and for showing it in its folder; or a text.
    pub item: Option<Arc<Item>>,
    /// It was on this PC already.
    pub same: bool,
}

/// The folder the user chose, while it is there, or Downloads\From iPhone.
pub fn folder() -> Option<PathBuf> {
    let own = settings::get(settings::FOLDER).filter(|p| !p.is_empty()).map(PathBuf::from);
    own.filter(|dir| dir.is_dir()).or_else(usual_folder)
}

/// Downloads\From iPhone, wherever the user keeps Downloads.
pub fn usual_folder() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("QR_SEND_TEST_FOLDER") {
        return Some(dir.into());
    }
    let downloads = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        PathBuf::from(path.ok()?)
    };
    Some(downloads.join("From iPhone"))
}

fn reply(req: Request, status: u16, body: &str) {
    let _ = req.respond(Response::from_string(body).with_status_code(status));
}

/// POST /<token>/up?id=&batch=&from=&size=&left=&name=  with bytes `from..` of the file as body.
/// Answers "got <n>" (send from there next) or "done".
pub fn upload(mut req: Request, sh: &Arc<Shared>, query: &str, who: &Caller) {
    let field = |key: &str| {
        query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('=')).map(percent_decode)
    };
    let number = |key: &str| field(key)?.parse::<u64>().ok();
    let (Some(id), Some(from), Some(size), Some(len)) =
        (field("id"), number("from"), number("size"), req.body_length())
    else {
        return reply(req, 400, "bad request");
    };
    // Two phones may send the same file at the same time.
    let id = who.device.as_ref().map_or(id.clone(), |d| format!("{}-{id}", d.key));
    let len = len as u64;
    if from.checked_add(len).is_none_or(|end| end > size) || (len == 0 && size > 0) {
        return reply(req, 400, "bad request");
    }

    let file = {
        let mut p = sh.progress.lock().unwrap();
        p.last = Some(Instant::now());
        p.last_received = p.last;
        p.phone_left = number("left").unwrap_or(0);
        let batch = field("batch").unwrap_or_default();
        if let Some(f) = p.incoming.iter_mut().find(|f| f.id == id) {
            if f.item.as_ref().is_some_and(|it| !it.path.exists()) {
                // Saved before and deleted since: this is a new copy.
                f.id.clear();
            } else {
                // The same file picked again, after the page was closed halfway.
                f.batch.clone_from(&batch);
            }
        }
        if sh.direct {
            // That process runs for weeks.
            p.incoming.retain(|f| {
                let keep = f.id == id || f.touched.elapsed() < Duration::from_secs(86400);
                if !keep && f.state != State::Done {
                    let _ = std::fs::remove_file(&f.part);
                }
                keep
            });
        }
        match p.incoming.iter_mut().find(|f| f.id == id) {
            // The answer to the last piece got lost on the way: say it again.
            Some(f) if f.state == State::Done => {
                let answer = done(f.same);
                drop(p);
                return reply(req, 200, answer);
            }
            Some(f) if f.size != size => {
                drop(p);
                return reply(req, 400, "bad request");
            }
            Some(f) if f.state == State::Moving && from <= f.got => f.file.clone(),
            // "Retry" on the phone after a disk error: start this file over.
            Some(f) if f.state == State::Failed && from == 0 => match new_part(size) {
                Ok((part, file)) => {
                    f.state = State::Moving;
                    f.got = 0;
                    f.part = part;
                    f.file = Some(file);
                    f.file.clone()
                }
                Err((status, why)) => {
                    drop(p);
                    return reply(req, status, why);
                }
            },
            Some(f) => {
                let got = if f.state == State::Failed { 0 } else { f.got };
                drop(p);
                return reply(req, 409, &format!("got {got}"));
            }
            None if from > 0 => {
                drop(p);
                return reply(req, 409, "got 0");
            }
            None => match new_part(size) {
                Ok((part, file)) => {
                    p.incoming.push(Incoming {
                        id: id.clone(),
                        batch,
                        name: clean_name(&field("name").unwrap_or_default()),
                        size,
                        got: 0,
                        state: State::Moving,
                        file: Some(file.clone()),
                        part,
                        touched: Instant::now(),
                        item: None,
                        same: false,
                    });
                    Some(file)
                }
                Err((status, why)) => {
                    drop(p);
                    return reply(req, status, why);
                }
            },
        }
    };
    // None: another request is giving the finished file its name right now.
    let Some(file) = file else {
        return reply(req, 503, "busy");
    };

    // Straight from the socket to the disk. No lock is held while waiting for the phone: if it
    // drops off the network, its next try must not wait for this one to notice.
    let mut buf = vec![0u8; 128 * 1024];
    let mut at = from;
    while at < from + len {
        let n = match req.as_reader().read(&mut buf) {
            Ok(0) | Err(_) => return, // The phone is gone; it asks again from the last piece.
            Ok(n) => n,
        };
        if write_at(&file, &buf[..n], at).is_err() {
            fail(sh, &id);
            return reply(req, 500, "could not write");
        }
        at += n as u64;
        let now = Some(Instant::now());
        let mut p = sh.progress.lock().unwrap();
        p.last = now;
        p.last_received = now;
        if let Some(f) = p.incoming.iter_mut().find(|f| f.id == id) {
            let more = at.saturating_sub(f.got);
            f.got += more;
            f.touched = Instant::now();
            if sh.direct {
                popup::piece(&id, &f.name, size, f.got, number("left").unwrap_or(0), &who.name());
            }
            p.received += more;
        }
    }
    drop(file);

    // Whoever takes the file out of the entry is the one to finish it.
    let (got, finish) = {
        let mut p = sh.progress.lock().unwrap();
        let Some(f) = p.incoming.iter_mut().find(|f| f.id == id) else {
            return reply(req, 404, "gone");
        };
        let finish = (f.got == f.size && f.state == State::Moving)
            .then(|| f.file.take().map(|_| (f.part.clone(), f.name.clone())))
            .flatten();
        (f.got, finish)
    };
    let Some((part, name)) = finish else {
        return if got == size { reply(req, 503, "busy") } else { reply(req, 200, &format!("got {got}")) };
    };
    match settle(&part, &name) {
        Ok(Saved { path, same }) => {
            let size = std::fs::metadata(&path).map_or(size, |m| m.len());
            let item = Arc::new(Item::file(path, size));
            let left = {
                let mut p = sh.progress.lock().unwrap();
                if let Some(f) = p.incoming.iter_mut().find(|f| f.id == id) {
                    f.name = item.name.clone();
                    f.state = State::Done;
                    f.item = Some(item.clone());
                    f.same = same;
                }
                p.phone_left
            };
            if sh.direct {
                popup::saved(&id);
                tray::arrived(News::new(item, who, same), left);
            } else {
                thumb::load_in_background(vec![item]);
            }
            reply(req, 200, done(same));
        }
        Err(_) => {
            fail(sh, &id);
            reply(req, 500, "could not save");
        }
    }
}

/// What the page hears about a saved file.
fn done(same: bool) -> &'static str {
    if same { "done same" } else { "done" }
}

pub struct Saved {
    pub path: PathBuf,
    /// The very same file was here already; `path` is that one.
    pub same: bool,
}

/// Gives a complete file its place and name, unless it was saved before.
pub fn settle(part: &Path, name: &str) -> io::Result<Saved> {
    let print = if settings::off(settings::SKIP_SAME) { None } else { seen::print(part).ok() };
    let dir = match (folder().ok_or(io::ErrorKind::NotFound)?, inner_folder(name)) {
        (dir, Some(inner)) => dir.join(inner),
        (dir, None) => dir,
    };
    if let Some(print) = &print {
        let twin = dir.join(name);
        let twin = seen::same_bytes(part, &twin).unwrap_or(false).then_some(twin);
        if let Some(path) = twin.or_else(|| seen::find(print, part)) {
            std::fs::remove_file(part)?;
            return Ok(Saved { path, same: true });
        }
    }
    std::fs::create_dir_all(&dir)?;
    let placed = place(part, &dir, name)?;
    let path = convert::received(placed.clone());
    if let Some(print) = &print {
        seen::remember(print, &path, path != placed);
    }
    Ok(Saved { path, same: false })
}

/// The folder a file goes to inside the one for everything, when they are kept apart.
fn inner_folder(name: &str) -> Option<String> {
    match settings::get(settings::SORT)?.as_str() {
        "kind" => {
            let mime = crate::mime_for(Path::new(name));
            Some(match mime.split('/').next() {
                Some("image") => "Photos".into(),
                Some("video") => "Videos".into(),
                _ => "Files".into(),
            })
        }
        "month" => {
            let t = unsafe { GetLocalTime() };
            Some(format!("{}-{:02}", t.wYear, t.wMonth))
        }
        _ => None,
    }
}

pub fn write_at(file: &File, mut data: &[u8], mut at: u64) -> io::Result<()> {
    while !data.is_empty() {
        let n = file.seek_write(data, at)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        data = &data[n..];
        at += n as u64;
    }
    Ok(())
}

fn fail(sh: &Shared, id: &str) {
    let mut p = sh.progress.lock().unwrap();
    if let Some(f) = p.incoming.iter_mut().find(|f| f.id == id) {
        f.state = State::Failed;
        f.file = None;
        let _ = std::fs::remove_file(&f.part);
        if sh.direct {
            popup::failed(id);
        }
    }
}

/// A text or link from the phone. The page sends it again with the same id when no answer came.
pub fn text(sh: &Shared, id: String, item: Arc<Item>, who: &Caller) {
    let mut p = sh.progress.lock().unwrap();
    let id = format!("text-{id}");
    if p.incoming.iter().any(|f| f.id == id) {
        return;
    }
    let now = Instant::now();
    p.last = Some(now);
    p.last_received = Some(now);
    p.incoming.push(Incoming {
        batch: id.clone(),
        id,
        name: item.name.clone(),
        size: item.size,
        got: item.size,
        state: State::Done,
        file: None,
        part: PathBuf::new(),
        touched: now,
        item: Some(item.clone()),
        same: false,
    });
    drop(p);
    if sh.direct {
        tray::arrived(News::new(item, who, false), 0);
    } else {
        open_if_wanted(&item);
    }
}

/// A link opens by itself when the user asked for that. True: it did.
pub fn open_if_wanted(item: &Item) -> bool {
    let link = item.link.as_ref().filter(|_| settings::on(settings::OPEN_LINKS));
    if let Some(link) = link {
        ui::open_link(link);
    }
    link.is_some()
}

/// Removes what never finished; called when the window closes.
pub fn discard_unfinished(sh: &Shared) {
    for f in sh.progress.lock().unwrap().incoming.iter_mut().filter(|f| f.state != State::Done) {
        f.file = None;
        let _ = std::fs::remove_file(&f.part);
    }
}

/// A fresh temporary file in the folder, after checking that `size` fits on the disk.
pub fn new_part(size: u64) -> Result<(PathBuf, Arc<File>), (u16, &'static str)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let failed = (500, "could not write");
    let dir = folder().ok_or(failed)?;
    std::fs::create_dir_all(&dir).map_err(|_| failed)?;
    let mut free = 0u64;
    let known = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None) };
    if known.is_ok() && free < size {
        return Err((507, "disk full"));
    }
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    if n == 0 {
        remove_stale(&dir);
    }
    let part = dir.join(format!("{}-{n}.{PART_EXT}", std::process::id()));
    // Left by a crashed run that happened to have the same process id.
    let _ = std::fs::remove_file(&part);
    let file = File::create_new(&part).map_err(|_| failed)?;
    Ok((part, Arc::new(file)))
}

/// Temporary files of a run that was killed. A day old, so never one of another open window.
fn remove_stale(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > Duration::from_secs(86400)));
        if old && path.extension().is_some_and(|e| e == PART_EXT) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Gives the finished file its name, or "name (2)" and so on when that is taken. The move itself
/// refuses to replace a file, so nothing is overwritten even if one appears in between.
pub fn place(part: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, ext) = split_ext(name);
    for n in 1..100_000 {
        let path = dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        if path.symlink_metadata().is_ok() {
            continue;
        }
        let moved = unsafe {
            MoveFileExW(&HSTRING::from(part.as_os_str()), &HSTRING::from(path.as_os_str()), MOVE_FILE_FLAGS(0))
        };
        match moved {
            Ok(()) => return Ok(path),
            Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() || e.code() == ERROR_FILE_EXISTS.to_hresult() => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// "photo.jpg" -> ("photo", ".jpg"). An overlong ending is not an extension.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 16 => name.split_at(i),
        _ => (name, ""),
    }
}

/// A plain Windows file name out of whatever the phone sent: no folders, no reserved characters
/// or device names, nothing invisible that could disguise the extension.
pub fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = last
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        })
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    // Windows drops dots and spaces at the end by itself, so "x.exe." would become "x.exe".
    let mut name = kept.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        return "file".into();
    }
    if name.encode_utf16().count() > MAX_NAME {
        let (stem, ext) = split_ext(&name);
        let room = MAX_NAME - ext.encode_utf16().count();
        let mut used = 0;
        let short: String = stem
            .chars()
            .take_while(|c| {
                used += c.len_utf16();
                used <= room
            })
            .collect();
        name = format!("{}{ext}", short.trim_end_matches(['.', ' ']));
    }
    // CON, NUL, COM1... are devices, with any extension.
    let base = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| {
        base.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.contains(|c: char| "0123456789¹²³".contains(c)))
    };
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT") {
        name.insert(0, '_');
    }
    name
}

/// Opens Explorer on the folder, with `file` selected when there is one.
pub fn show_in_explorer(file: Option<&Path>) {
    use std::os::windows::process::CommandExt;
    let mut explorer = std::process::Command::new("explorer.exe");
    match file {
        Some(path) => {
            explorer.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        None => {
            let Some(dir) = folder() else { return };
            let _ = std::fs::create_dir_all(&dir);
            explorer.arg(dir);
        }
    }
    let _ = explorer.spawn();
}

/// The file at `path`, as an item for the list.
impl Item {
    pub fn file(path: PathBuf, size: u64) -> Item {
        Item {
            name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            mime: crate::mime_for(&path),
            path,
            size,
            text: None,
            link: None,
            thumb: OnceLock::new(),
            was: None,
            crc: Mutex::new(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        for (raw, want) in [
            ("IMG_0001.JPG", "IMG_0001.JPG"),
            ("صورة العيد.heic", "صورة العيد.heic"),
            ("../../../Windows/evil.exe", "evil.exe"),
            (r"..\..\evil.exe", "evil.exe"),
            (r"C:\Windows\x.dll", "x.dll"),
            ("C:evil.txt", "C_evil.txt"),
            ("photo.jpg:hidden", "photo.jpg_hidden"),
            ("..", "file"),
            (".", "file"),
            ("", "file"),
            ("a/", "file"),
            ("a.exe. . ", "a.exe"),
            ("con", "_con"),
            ("NUL.txt", "_NUL.txt"),
            ("com1.tar.gz", "_com1.tar.gz"),
            ("COM¹", "_COM¹"),
            ("common.txt", "common.txt"),
            ("a\0b\r\n.txt", "ab.txt"),
            ("invoice\u{202E}fdp.exe", "invoicefdp.exe"),
            ("what?*.txt", "what__.txt"),
        ] {
            assert_eq!(clean_name(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn long_names_keep_their_extension() {
        for raw in [format!("{}.jpeg", "ص".repeat(400)), format!("{}.mov", "😀".repeat(300))] {
            let name = clean_name(&raw);
            assert!(name.encode_utf16().count() <= MAX_NAME);
            assert!(name.ends_with(&raw[raw.rfind('.').unwrap()..]));
        }
        assert!(clean_name(&"x.".repeat(400)).encode_utf16().count() <= MAX_NAME);
    }

    #[test]
    fn saves_in_downloads() {
        let dir = folder().unwrap();
        assert!(dir.ends_with("From iPhone") && dir.parent().unwrap().is_dir(), "{dir:?}");
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("qr-send-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, want) in [(1, "a.txt"), (2, "a (2).txt"), (3, "a (3).txt")] {
            let part = dir.join("part");
            std::fs::write(&part, n.to_string()).unwrap();
            assert_eq!(place(&part, &dir, "a.txt").unwrap(), dir.join(want));
        }
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "1");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
