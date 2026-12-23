//! Sending from the iPhone without scanning anything: off until it is turned on. The process of
//! the icon next to the clock then keeps a server running. Its port stays the same and every
//! device has a long random key (devices.rs), so a phone that got its address once, through the
//! QR in the window, can use it from a shortcut in the share menu or from its Home Screen.
//!
//! A phone can only send, unless the outbox or the clipboard was turned on for it.

use crate::receive::{self, new_part, write_at};
use crate::tray::News;
use crate::{Caller, Item, Shared, language, page, paste, percent_decode, popup, random_token, settings, tray};
use std::fs::File;
use std::io::{self, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tiny_http::{Request, Response};
use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
use windows::core::PWSTR;

const ON: &str = "direct";
const PORT: &str = "direct_port";
/// The longest text taken; files have no limit but the disk.
const MAX_TEXT: usize = 1 << 20;

fn saved() -> Option<u16> {
    settings::get(PORT)?.parse().ok().filter(|p| *p > 0)
}

/// The port, while this is turned on.
pub fn port() -> Option<u16> {
    saved().filter(|_| settings::on(ON))
}

/// A port nobody uses, below the ones Windows hands out by itself.
fn free_port() -> io::Result<u16> {
    let seed = u64::from_str_radix(&random_token(16), 16).unwrap_or(0);
    (0..200)
        .map(|n| 20_000 + ((seed + n * 7919) % 25_000) as u16)
        .find(|p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, *p)).is_ok())
        .ok_or(io::ErrorKind::AddrInUse.into())
}

/// Turns it on, with the icon it runs in. Phones connected before work again.
pub fn turn_on() -> io::Result<()> {
    let port = match saved() {
        Some(port) => port,
        None => free_port()?,
    };
    settings::set(&[(ON, "on"), (PORT, &port.to_string())])?;
    tray::set_enabled(true)?;
    tray::reload();
    Ok(())
}

pub fn turn_off() -> io::Result<()> {
    if settings::on(ON) {
        settings::set(&[(ON, "off")])?;
    }
    tray::reload();
    Ok(())
}

/// "my-pc.local", which iPhones on the same network can look up, whatever the PC's IP is today.
pub fn local_name() -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    unsafe { GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(buf.as_mut_ptr())), &mut len) }.ok()?;
    let name = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then(|| format!("{name}.local"))
}

// ---------------------------------------------------------------- in the icon's process

static SERVER: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

/// Starts, moves or stops the server to match the settings. False: the port is still taken.
pub fn apply() -> bool {
    let mut slot = SERVER.lock().unwrap();
    let want = port();
    if let (Some(sh), Some(port)) = (&*slot, want)
        && sh.fixed_port == port
        && sh.running()
    {
        return true;
    }
    if let Some(old) = slot.take() {
        let _ = old.set_running(false);
        receive::discard_unfinished(&old);
    }
    let Some(want) = want else { return true };
    let shared = Arc::new(Shared::direct(want));
    let ok = shared.set_running(true).is_ok();
    if ok {
        *slot = Some(shared);
    }
    ok
}

pub fn stop() {
    if let Some(old) = SERVER.lock().unwrap().take() {
        let _ = old.set_running(false);
        receive::discard_unfinished(&old);
    }
}

// ---------------------------------------------------------------- text from the phone

fn reply(req: Request, status: u16, body: &str) {
    let resp = Response::from_string(body)
        .with_status_code(status)
        .with_header(crate::header("Content-Type", "text/plain; charset=utf-8"));
    let _ = req.respond(resp);
}

/// GET /<key>/clip: what is on the clipboard, as text or as a PNG.
pub fn clipboard(req: Request) {
    if !settings::on(settings::CLIPBOARD) {
        return reply(req, 403, "off");
    }
    let (mime, data) = match paste::shareable(true) {
        Some(paste::Clip::Text(text)) => ("text/plain; charset=utf-8", text.into_bytes()),
        Some(paste::Clip::Png(data)) => ("image/png", data),
        None => return reply(req, 204, ""),
    };
    let resp = Response::from_data(data)
        .with_header(crate::header("Content-Type", mime))
        .with_header(crate::header("Cache-Control", "no-store"));
    let _ = req.respond(resp);
}

/// POST /<token>/say?id=  with the text as body.
pub fn say(mut req: Request, sh: &Shared, query: &str, who: &Caller) {
    if req.body_length().is_none_or(|n| n > MAX_TEXT) {
        return reply(req, 413, "too long");
    }
    let mut body = Vec::new();
    if req.as_reader().take(MAX_TEXT as u64).read_to_end(&mut body).is_err() {
        return;
    }
    let id = query.split('&').find_map(|p| p.strip_prefix("id=")).map(percent_decode).unwrap_or_default();
    match Item::text(&String::from_utf8_lossy(&body)) {
        Some(item) => {
            receive::text(sh, id, Arc::new(item), who);
            reply(req, 200, "done");
        }
        None => reply(req, 400, "empty"),
    }
}

// ---------------------------------------------------------------- the share menu

/// Keeps count of what was read, and shows it.
struct Counted<'a> {
    from: &'a mut dyn Read,
    read: u64,
    watch: &'a mut popup::Watch,
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        self.read += n as u64;
        self.watch.add(n);
        Ok(n)
    }
}

/// Reads a body up to a mark, piece by piece.
struct Scan<'a> {
    from: &'a mut dyn Read,
    buf: Vec<u8>,
    ended: bool,
}

impl Scan<'_> {
    /// Hands on everything before `mark` and skips the mark. False: the body ended first.
    fn until(&mut self, mark: &[u8], out: &mut dyn FnMut(&[u8]) -> io::Result<()>) -> io::Result<bool> {
        loop {
            let mut at = 0;
            while let Some(i) = self.buf[at..].iter().position(|b| *b == mark[0]) {
                at += i;
                if self.buf[at..].starts_with(mark) {
                    out(&self.buf[..at])?;
                    self.buf.drain(..at + mark.len());
                    return Ok(true);
                }
                at += 1;
            }
            if self.ended {
                out(&self.buf)?;
                self.buf.clear();
                return Ok(false);
            }
            // The end may hold the beginning of the mark.
            let sure = self.buf.len().saturating_sub(mark.len() - 1);
            out(&self.buf[..sure])?;
            self.buf.drain(..sure);
            let kept = self.buf.len();
            self.buf.resize(kept + 128 * 1024, 0);
            let n = self.from.read(&mut self.buf[kept..])?;
            self.buf.truncate(kept + n);
            self.ended = n == 0;
        }
    }
}

/// `name="..."` in a header, or `name*=UTF-8''...`.
fn parameter(line: &str, name: &str) -> Option<String> {
    let field = |mark: String| {
        let lower = line.to_ascii_lowercase();
        // After a `;` or a space, so that "name" is not found inside "filename".
        let at = lower.match_indices(&mark).find(|(i, _)| *i > 0 && b"; ".contains(&lower.as_bytes()[i - 1]))?.0;
        Some(&line[at + mark.len()..])
    };
    if let Some(value) = field(format!("{name}*=utf-8''")) {
        return Some(percent_decode(value.split(';').next()?.trim()));
    }
    let value = field(format!("{name}="))?;
    Some(match value.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?.replace("%22", "\""),
        None => value.split(';').next()?.trim().to_string(),
    })
}

fn extension(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/gif" => ".gif",
        "image/heic" => ".heic",
        "image/heif" => ".heif",
        "image/webp" => ".webp",
        "video/mp4" => ".mp4",
        "video/quicktime" => ".mov",
        "video/x-m4v" => ".m4v",
        "audio/mpeg" => ".mp3",
        "audio/mp4" | "audio/x-m4a" => ".m4a",
        "application/pdf" => ".pdf",
        "application/zip" => ".zip",
        "text/plain" => ".txt",
        _ => "",
    }
}

fn full_name(name: Option<String>, mime: &str) -> String {
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "From iPhone".into());
    if receive::split_ext(&name).1.is_empty() { name + extension(mime) } else { name }
}

struct Saving {
    part: PathBuf,
    file: Arc<File>,
    at: u64,
}

impl Saving {
    fn new(size: u64) -> Result<Saving, (u16, &'static str)> {
        let (part, file) = new_part(size)?;
        Ok(Saving { part, file, at: 0 })
    }

    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        write_at(&self.file, data, self.at)?;
        self.at += data.len() as u64;
        Ok(())
    }

    fn finish(self, name: &str) -> io::Result<(Arc<Item>, bool)> {
        let Saving { part, file, .. } = self;
        drop(file);
        let saved = receive::settle(&part, &receive::clean_name(name)).inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
        let size = std::fs::metadata(&saved.path)?.len();
        Ok((Arc::new(Item::file(saved.path, size)), saved.same))
    }

    fn give_up(self) {
        let Saving { part, file, .. } = self;
        drop(file);
        let _ = std::fs::remove_file(part);
    }
}

/// What the body turned out to be, or the answer when it could not be taken.
/// The flag is set for a file that was here already.
type Taken = Result<Vec<(Arc<Item>, bool)>, (u16, &'static str)>;

const GONE: (u16, &str) = (0, "");
const FAILED: (u16, &str) = (500, "could not write");

/// The parts of a form: files, and texts without a file name.
fn form(body: &mut dyn Read, boundary: &str, size: u64, named: &dyn Fn(&str)) -> Taken {
    let mark = format!("\r\n--{boundary}");
    // The first mark has no line break before it.
    let mut scan = Scan { from: body, buf: b"\r\n".to_vec(), ended: false };
    let mut items = Vec::new();
    if !scan.until(mark.as_bytes(), &mut |_| Ok(())).map_err(|_| GONE)? {
        return Err((400, "bad request"));
    }
    loop {
        let mut head = Vec::new();
        let more = scan
            .until(b"\r\n", &mut |b| {
                head.extend_from_slice(b);
                if head.len() > 1024 { Err(io::ErrorKind::InvalidData.into()) } else { Ok(()) }
            })
            .map_err(|_| (400, "bad request"))?;
        if head.starts_with(b"--") {
            return Ok(items);
        }
        if !more {
            return Err(GONE);
        }
        let (mut name, mut mime) = (None, String::new());
        loop {
            let mut line = Vec::new();
            let more = scan
                .until(b"\r\n", &mut |b| {
                    line.extend_from_slice(b);
                    if line.len() > 16 * 1024 { Err(io::ErrorKind::InvalidData.into()) } else { Ok(()) }
                })
                .map_err(|_| (400, "bad request"))?;
            if !more {
                return Err(GONE);
            }
            if line.is_empty() {
                break;
            }
            let line = String::from_utf8_lossy(&line);
            let Some((key, value)) = line.split_once(':') else { continue };
            match key.trim().to_ascii_lowercase().as_str() {
                "content-disposition" => name = parameter(value, "filename"),
                "content-type" => mime = value.trim().to_string(),
                _ => {}
            }
        }
        if name.is_none() && (mime.is_empty() || mime.starts_with("text/")) {
            let mut text = Vec::new();
            let more = scan
                .until(mark.as_bytes(), &mut |b| {
                    text.extend_from_slice(b);
                    if text.len() > MAX_TEXT { Err(io::ErrorKind::InvalidData.into()) } else { Ok(()) }
                })
                .map_err(|_| (413, "too long"))?;
            if !more {
                return Err(GONE);
            }
            items.extend(Item::text(&String::from_utf8_lossy(&text)).map(|it| (Arc::new(it), false)));
            continue;
        }
        let name = full_name(name, &mime);
        named(&receive::clean_name(&name));
        let mut saving = Saving::new(size)?;
        match scan.until(mark.as_bytes(), &mut |b| saving.write(b)) {
            Ok(true) => items.push(saving.finish(&name).map_err(|_| FAILED)?),
            Ok(false) => {
                saving.give_up();
                return Err(GONE);
            }
            Err(_) => {
                saving.give_up();
                return Err(FAILED);
            }
        }
    }
}

/// A body that is the file itself.
fn plain(body: &mut dyn Read, name: &str, size: Option<u64>) -> Taken {
    let mut saving = Saving::new(size.unwrap_or(0))?;
    let mut buf = vec![0; 128 * 1024];
    loop {
        match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if saving.write(&buf[..n]).is_err() => {
                saving.give_up();
                return Err(FAILED);
            }
            Ok(_) => {}
            Err(_) => {
                saving.give_up();
                return Err(GONE);
            }
        }
    }
    if saving.at == 0 || size.is_some_and(|s| s != saving.at) {
        saving.give_up();
        return Err(if size == Some(0) { (400, "empty") } else { GONE });
    }
    Ok(vec![saving.finish(name).map_err(|_| FAILED)?])
}

/// POST /<key>/share: a form with files in it, or a file as the whole body. A shortcut can do no
/// better than one request per file, so there is no resuming here.
pub fn share(mut req: Request, sh: &Shared, query: &str, who: &Caller) {
    let l = language(&req);
    let mime = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();
    let size = req.body_length().map(|n| n as u64);
    let name = query.split('&').find_map(|p| p.strip_prefix("name=")).map(percent_decode);
    let mut watch = popup::Watch::new(size, &who.name());
    let id = watch.id();
    let named = |name: &str| popup::name(&id, name);
    let mut body = Counted { from: req.as_reader(), read: 0, watch: &mut watch };
    let got = if mime.to_ascii_lowercase().starts_with("multipart/form-data") {
        match parameter(&mime, "boundary").filter(|b| !b.is_empty()) {
            Some(boundary) => form(&mut body, &boundary, size.unwrap_or(0), &named),
            None => Err((400, "bad request")),
        }
    } else {
        let name = full_name(name, &mime);
        named(&receive::clean_name(&name));
        plain(&mut body, &name, size)
    };
    // The rest has to be read before an answer gets through, in small pieces: tiny_http would
    // make one buffer for all of it.
    let mut buf = vec![0; 64 * 1024];
    while body.read(&mut buf).is_ok_and(|n| n > 0) {}
    if size.is_some_and(|size| body.read < size) {
        // The phone is gone. Dropping the request would wait for the rest, in one such buffer.
        return std::mem::forget(req);
    }
    if !matches!(got, Err((0, _))) {
        watch.end(got.is_ok());
    }
    match got {
        Ok(items) if items.is_empty() => reply(req, 400, "empty"),
        Ok(items) => {
            sh.touch();
            for (item, same) in items {
                tray::arrived(News::new(item, who, same), 0);
            }
            reply(req, 200, page::saved_on_pc(l));
        }
        Err((0, _)) => {}
        Err((507, _)) => reply(req, 507, page::no_space(l)),
        Err((500, _)) => reply(req, 500, page::not_saved(l)),
        Err((status, why)) => reply(req, status, why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_parameters() {
        let line = r#" form-data; name="file"; filename="IMG 1.HEIC""#;
        assert_eq!(parameter(line, "filename").as_deref(), Some("IMG 1.HEIC"));
        assert_eq!(parameter(line, "name").as_deref(), Some("file"));
        assert_eq!(parameter(r#"form-data; name="t""#, "filename"), None);
        assert_eq!(parameter("form-data; filename*=UTF-8''%D8%B5.jpg", "filename").as_deref(), Some("ص.jpg"));
        assert_eq!(parameter("multipart/form-data; boundary=AbC", "boundary").as_deref(), Some("AbC"));
        assert_eq!(full_name(Some("IMG_1".into()), "image/heic"), "IMG_1.heic");
        assert_eq!(full_name(None, "video/quicktime"), "From iPhone.mov");
        assert_eq!(full_name(Some("a.PNG".into()), "image/jpeg"), "a.PNG");
    }

    /// Marks are found wherever the pieces happen to be cut.
    #[test]
    fn finds_marks_across_pieces() {
        struct Drip<'a>(&'a [u8], usize);
        impl Read for Drip<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.1.min(self.0.len()).min(buf.len());
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        for step in 1..12 {
            let mut from = Drip(b"one\r\r\n--\r\n--Btwo\r\n--B", step);
            let mut scan = Scan { from: &mut from, buf: Vec::new(), ended: false };
            let mut got = Vec::new();
            assert!(scan.until(b"\r\n--B", &mut |b| { got.extend_from_slice(b); Ok(()) }).unwrap());
            assert_eq!(got, b"one\r\r\n--", "{step}");
            got.clear();
            assert!(scan.until(b"\r\n--B", &mut |b| { got.extend_from_slice(b); Ok(()) }).unwrap());
            assert_eq!(got, b"two");
            assert!(!scan.until(b"\r\n--B", &mut |_| Ok(())).unwrap());
        }
    }
}
