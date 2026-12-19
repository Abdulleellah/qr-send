// qr-send: right-click files -> "Send to iPhone" -> scan the QR -> download on the phone.
// Serves the chosen files over the local network from a tiny HTTP server, behind a
// random token in the URL, and closes itself once everything has been downloaded.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod setup;
mod update;

use update::Check;

use eframe::egui;
use std::collections::hash_map::RandomState;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// Close on our own if nobody touches the server for this long.
const IDLE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long the "Done" state stays on screen before the window closes.
const CLOSE_AFTER_DONE: Duration = Duration::from_millis(2500);

/// Name of the iPhone shortcut the QR code runs in Photos mode.
const SHORTCUT_NAME: &str = "Save from PC";

struct Item {
    name: String,
    path: PathBuf,
    size: u64,
    mime: &'static str,
}

/// The iPhone shortcut holds the whole download in memory, and iOS stops it on very large
/// files ("There was a problem running the shortcut", seen with a 2.5 GB video). Bigger
/// files go through Browser mode, which streams to disk.
const SHORTCUT_MAX_BYTES: u64 = 1024 * 1024 * 1024;

impl Item {
    /// Formats the Photos app accepts, small enough for the shortcut.
    fn photos_ok(&self) -> bool {
        self.photos_format() && !self.too_big()
    }

    fn too_big(&self) -> bool {
        self.size > SHORTCUT_MAX_BYTES
    }

    /// Formats the Photos app accepts through "Save to Photo Album".
    fn photos_format(&self) -> bool {
        matches!(
            self.mime,
            "image/jpeg" | "image/png" | "image/gif" | "image/heic" | "image/heif" | "image/webp"
                | "video/mp4" | "video/quicktime" | "video/x-m4v"
        )
    }
}

#[derive(Default)]
struct Progress {
    done: Vec<bool>,
    active: usize,
    sent: u64,
    last: Option<Instant>,
    phone_seen: bool,
}

struct Shared {
    items: Vec<Item>,
    token: String,
    port: u16,
    /// Home network address (None when the PC has no LAN route).
    lan: Option<IpAddr>,
    /// Tailscale address, reachable from the iPhone on any network while Tailscale is on.
    tailscale: Option<IpAddr>,
    progress: Mutex<Progress>,
}

impl Shared {
    /// e.g. http://192.168.1.2:12345/<token>
    fn base(&self, ip: IpAddr) -> String {
        format!("http://{ip}:{}/{}", self.port, self.token)
    }
}

impl Shared {
    fn touch(&self) {
        self.progress.lock().unwrap().last = Some(Instant::now());
    }
}

/// Adds Segoe UI after egui's own fonts so Arabic (and other) letters have glyphs.
fn add_system_font(ctx: &egui::Context) {
    let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push("segoe".into());
    }
    ctx.set_fonts(fonts);
}

/// egui lays text out left to right and does not join Arabic letters: join them into their
/// presentation forms and put the line in visual order.
fn display(s: &str) -> String {
    if !s.chars().any(|c| ('\u{0590}'..='\u{08FF}').contains(&c)) {
        return s.to_string();
    }
    let shaped = ar_reshaper::reshape_line(s);
    // Left-to-right base, like Explorer shows file names: "صورة.jpg" keeps ".jpg" on the right.
    let info = unicode_bidi::BidiInfo::new(&shaped, Some(unicode_bidi::Level::ltr()));
    match info.paragraphs.first() {
        Some(para) => info.reorder_line(para, para.range.clone()).into_owned(),
        None => shaped,
    }
}

fn app_icon() -> egui::IconData {
    egui::IconData { rgba: include_bytes!("../assets/icon64.rgba").to_vec(), width: 64, height: 64 }
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--uninstall") {
        setup::uninstall(args.iter().any(|a| a == "--quiet"));
        return;
    }
    // Double-clicked outside the install folder: this copy is the installer.
    if args.is_empty() && !setup::running_installed() {
        run_installer();
        return;
    }

    let items = collect_items();
    if items.is_empty() {
        return;
    }

    let tailscale = tailscale_ip();
    // If Tailscale is the default route (exit node), the "LAN" address is the Tailscale one.
    let lan = lan_ip().filter(|ip| Some(*ip) != tailscale);
    if lan.is_none() && tailscale.is_none() {
        error_box("Not connected to a network. Connect the PC and the iPhone to the same Wi-Fi and try again.");
        return;
    }

    let server = match Server::http("0.0.0.0:0") {
        Ok(s) => Arc::new(s),
        Err(e) => {
            error_box(&format!("Could not start the local server: {e}"));
            return;
        }
    };
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);

    let shared = Arc::new(Shared {
        progress: Mutex::new(Progress {
            done: vec![false; items.len()],
            ..Default::default()
        }),
        items,
        token: random_token(),
        port,
        lan,
        tailscale,
    });

    // A few workers: Safari opens parallel connections for previews and video seeking.
    for _ in 0..6 {
        let server = server.clone();
        let shared = shared.clone();
        thread::spawn(move || {
            while let Ok(req) = server.recv() {
                handle(req, &shared);
            }
        });
    }

    // Only visible when started from a terminal with redirected output; handy for testing.
    for ip in [shared.lan, shared.tailscale].into_iter().flatten() {
        eprintln!("{}/", shared.base(ip));
    }
    let app = App::new(shared);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Send to iPhone")
            .with_inner_size([340.0, 605.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(app_icon())
            .with_always_on_top(),
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Send to iPhone",
        options,
        Box::new(move |cc| {
            add_system_font(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    );
}

// ---------------------------------------------------------------- input

fn collect_items() -> Vec<Item> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        let p = PathBuf::from(arg);
        if p.is_dir() {
            // A folder sends the files directly inside it.
            if let Ok(rd) = std::fs::read_dir(&p) {
                let mut inner: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
                inner.sort();
                paths.extend(inner);
            }
        } else if p.is_file() {
            paths.push(p);
        }
    }

    if paths.is_empty() {
        // Started without files (double-clicked): let the user pick.
        paths = rfd::FileDialog::new()
            .set_title("Choose files to send to iPhone")
            .pick_files()
            .unwrap_or_default();
    }

    paths
        .into_iter()
        .filter_map(|path| {
            let size = std::fs::metadata(&path).ok()?.len();
            let name = path.file_name()?.to_string_lossy().into_owned();
            let mime = mime_for(&path);
            Some(Item { name, path, size, mime })
        })
        .collect()
}

fn mime_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "bmp" => "image/bmp",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "m4v" => "video/x-m4v",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The IP of the interface that carries the default route (no packet is sent).
fn lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// The PC's Tailscale address (100.64.0.0/10), if Tailscale is up. Asks the routing table
/// which local address would reach Tailscale's own service IP; no packet is sent.
fn tailscale_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("100.100.100.100:53").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64 => Some(IpAddr::V4(v4)),
        _ => None,
    }
}

fn random_token() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut out = String::new();
    for i in 0..2u8 {
        // RandomState is seeded from the OS RNG per instance.
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u32(std::process::id());
        h.write_u8(i);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(20);
    out
}

fn error_box(msg: &str) {
    rfd::MessageDialog::new()
        .set_title("Send to iPhone")
        .set_description(msg)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

// ---------------------------------------------------------------- HTTP

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("ascii header")
}

fn not_found(req: Request) {
    let _ = req.respond(Response::from_string("Not found").with_status_code(404));
}

fn handle(req: Request, sh: &Arc<Shared>) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("");
    let mut parts = path.trim_start_matches('/').split('/');

    if parts.next() != Some(sh.token.as_str()) {
        return not_found(req);
    }
    match (parts.next(), parts.next()) {
        (None, _) | (Some(""), _) => {
            {
                let mut p = sh.progress.lock().unwrap();
                p.phone_seen = true;
                p.last = Some(Instant::now());
            }
            // Safari sends the iPhone's language list; Arabic first means an Arabic page.
            let arabic = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Accept-Language"))
                .is_some_and(|h| h.value.as_str().trim().to_ascii_lowercase().starts_with("ar"));
            let resp = Response::from_string(page(sh, if arabic { &AR } else { &EN }))
                .with_header(header("Content-Type", "text/html; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"));
            let _ = req.respond(resp);
        }
        // For the iPhone shortcut: one download URL per line, photos and videos only.
        (Some("list"), _) => {
            {
                let mut p = sh.progress.lock().unwrap();
                p.phone_seen = true;
                p.last = Some(Instant::now());
            }
            // Answer with the same address the phone reached us on (home Wi-Fi or Tailscale).
            let host = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Host"))
                .map(|h| h.value.as_str().to_string())
                .unwrap_or_else(|| format!("127.0.0.1:{}", sh.port));
            let body = sh
                .items
                .iter()
                .enumerate()
                .filter(|(_, it)| it.photos_ok())
                .map(|(i, _)| format!("http://{host}/{}/d/{i}", sh.token))
                .collect::<Vec<_>>()
                .join("\n");
            let resp = Response::from_string(body)
                .with_header(header("Content-Type", "text/plain; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"));
            let _ = req.respond(resp);
        }
        // For the page's keep-awake: "<done> <total> <active>", polled while downloads run.
        (Some("status"), _) => {
            let body = {
                let p = sh.progress.lock().unwrap();
                format!("{} {} {}", p.done.iter().filter(|d| **d).count(), p.done.len(), p.active)
            };
            let resp = Response::from_string(body)
                .with_header(header("Content-Type", "text/plain"))
                .with_header(header("Cache-Control", "no-store"));
            let _ = req.respond(resp);
        }
        (Some("shortcut"), _) => {
            sh.touch();
            let resp = Response::from_data(SHORTCUT_FILE)
                .with_header(header("Content-Type", "application/octet-stream"))
                .with_header(header(
                    "Content-Disposition",
                    &format!(
                        "attachment; filename=\"{SHORTCUT_NAME}.shortcut\"; filename*=UTF-8''{}.shortcut",
                        percent_encode(SHORTCUT_NAME)
                    ),
                ));
            let _ = req.respond(resp);
        }
        (Some("d"), Some(i)) => serve(req, sh, i, true),
        (Some("v"), Some(i)) => serve(req, sh, i, false),
        _ => not_found(req),
    }
}

/// Counts bytes as they go out so the window can show progress.
struct Counting {
    inner: io::Take<File>,
    shared: Arc<Shared>,
}

impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            let mut p = self.shared.progress.lock().unwrap();
            p.sent += n as u64;
            p.last = Some(Instant::now());
        }
        Ok(n)
    }
}

fn serve(req: Request, sh: &Arc<Shared>, idx: &str, attachment: bool) {
    let Some((i, item)) = idx.parse::<usize>().ok().and_then(|i| sh.items.get(i).map(|it| (i, it))) else {
        return not_found(req);
    };
    let Ok(mut file) = File::open(&item.path) else {
        return not_found(req);
    };
    sh.touch();

    let size = item.size;
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .and_then(|h| parse_range(h.value.as_str(), size));
    let (start, end, status) = match range {
        Some((s, e)) => (s, e, 206),
        None => (0, size.saturating_sub(1), 200),
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return not_found(req);
    }

    let disposition = if attachment { "attachment" } else { "inline" };
    let mut headers = vec![
        header("Content-Type", item.mime),
        header("Accept-Ranges", "bytes"),
        header(
            "Content-Disposition",
            &format!(
                "{disposition}; filename=\"{}\"; filename*=UTF-8''{}",
                ascii_name(&item.name),
                percent_encode(&item.name)
            ),
        ),
    ];
    if status == 206 {
        headers.push(header("Content-Range", &format!("bytes {start}-{end}/{size}")));
    }

    let counts = *req.method() != Method::Head;
    let whole_file = start == 0 && len == size;
    let reader = Counting { inner: file.take(len), shared: sh.clone() };
    sh.progress.lock().unwrap().active += 1;
    let ok = req
        .respond(Response::new(StatusCode(status), headers, reader, Some(len as usize), None))
        .is_ok();

    let mut p = sh.progress.lock().unwrap();
    p.active -= 1;
    p.last = Some(Instant::now());
    if ok && counts && whole_file {
        p.done[i] = true;
    }
}

/// Parses the first range of a `Range: bytes=...` header. None means "send it all".
fn parse_range(value: &str, size: u64) -> Option<(u64, u64)> {
    if size == 0 {
        return None;
    }
    let spec = value.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if a.is_empty() {
        let n: u64 = b.trim().parse().ok()?;
        if n == 0 {
            return None;
        }
        return Some((size - n.min(size), size - 1));
    }
    let start: u64 = a.trim().parse().ok()?;
    if start >= size {
        return None;
    }
    let end = if b.trim().is_empty() { size - 1 } else { b.trim().parse::<u64>().ok()?.min(size - 1) };
    (end >= start).then_some((start, end))
}

fn ascii_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' { c } else { '_' })
        .collect()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// The page the iPhone sees after scanning.
/// Text of the download page, in the iPhone's language.
struct Lang {
    code: &'static str,
    dir: &'static str,
    title: &'static str,
    heading: &'static str,
    files: &'static str,
    download: &'static str,
    /// Tips; `{shortcut}` is replaced by the shortcut's URL.
    tips: &'static str,
    /// Banner while the screen is kept on during a download, and once everything is in.
    awake: &'static str,
    finished: &'static str,
}

const AR: Lang = Lang {
    code: "ar",
    dir: "rtl",
    title: "من الكمبيوتر",
    heading: "ملفات من الكمبيوتر",
    files: "ملف",
    download: "تحميل",
    tips: "• <b>الصور:</b> اضغط مطوّل على الصورة ← «إضافة إلى الصور».<br>\
• <b>المقاطع والملفات:</b> «تحميل» يحفظها في تطبيق الملفات ← التنزيلات، ومن هناك زر المشاركة ← «حفظ الفيديو».<br>\
• <b>تبي تنحفظ في الصور مباشرة؟</b> <a href=\"{shortcut}\" style=\"color:var(--acc)\">ثبّت اختصار Save from PC</a> مرة وحدة، وبعدها اختر Photos في الكمبيوتر.",
    awake: "الشاشة بتبقى شغالة لين يخلص التحميل · خل الصفحة مفتوحة",
    finished: "خلص التحميل ✓",
};

const EN: Lang = Lang {
    code: "en",
    dir: "ltr",
    title: "From your PC",
    heading: "Files from your PC",
    files: "file(s)",
    download: "Download",
    tips: "• <b>Photos:</b> touch and hold a photo, then “Add to Photos”.<br>\
• <b>Videos and files:</b> “Download” saves to the Files app, in Downloads; open it there, then Share → “Save Video”.<br>\
• <b>Want them straight in Photos?</b> <a href=\"{shortcut}\" style=\"color:var(--acc)\">Add the Save from PC shortcut</a> once, then pick Photos on the PC.",
    awake: "The screen stays on until the download finishes · keep this page open",
    finished: "Download finished ✓",
};

/// A 3-second silent black video. Playing it muted and looped keeps the iPhone from locking,
/// which would pause Safari's download. (The Wake Lock API would do it, but iOS only allows it
/// on HTTPS pages and this page is plain HTTP on the local network.)
const KEEP_AWAKE_MP4_B64: &str = include_str!("../assets/keepawake.b64");

fn page(sh: &Shared, l: &Lang) -> String {
    let t = &sh.token;
    let mut cards = String::new();
    for (i, it) in sh.items.iter().enumerate() {
        let preview = if it.mime.starts_with("image/") {
            format!(r#"<img src="/{t}/v/{i}" loading="lazy" alt="">"#)
        } else if matches!(it.mime, "video/mp4" | "video/quicktime" | "video/x-m4v") {
            format!(r#"<video src="/{t}/v/{i}#t=0.1" controls playsinline preload="metadata"></video>"#)
        } else {
            String::new()
        };
        cards.push_str(&format!(
            r#"<div class="card">{preview}<div class="row"><div class="meta"><div class="name">{name}</div><div class="size">{size}</div></div><a class="btn" href="/{t}/d/{i}" download>{download}</a></div></div>"#,
            download = l.download,
            name = html_escape(&it.name),
            size = human(it.size),
        ));
    }
    let total: u64 = sh.items.iter().map(|i| i.size).sum();
    let count = sh.items.len();
    format!(
        r#"<!DOCTYPE html>
<html lang="{code}" dir="{dir}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="dark light">
<title>{title}</title>
<style>
:root{{--bg:#0f1115;--card:#1a1d24;--fg:#f2f3f5;--mut:#9aa0aa;--acc:#0a84ff}}
@media (prefers-color-scheme: light){{:root{{--bg:#f2f2f7;--card:#fff;--fg:#111;--mut:#6b7280}}}}
*{{box-sizing:border-box}}
body{{margin:0;padding:20px 16px 40px;background:var(--bg);color:var(--fg);font:16px -apple-system,system-ui,sans-serif}}
h1{{font-size:22px;margin:4px 0 2px}}
.sub{{color:var(--mut);font-size:14px;margin-bottom:16px}}
.card{{background:var(--card);border-radius:16px;padding:12px;margin-bottom:12px;overflow:hidden}}
.card img,.card video{{display:block;width:100%;max-height:60vh;object-fit:contain;border-radius:10px;margin-bottom:10px;background:#000}}
.row{{display:flex;align-items:center;gap:12px}}
.meta{{flex:1;min-width:0}}
.name{{font-weight:600;overflow-wrap:anywhere}}
.size{{color:var(--mut);font-size:13px;margin-top:2px}}
.btn{{background:var(--acc);color:#fff;text-decoration:none;font-weight:600;padding:10px 18px;border-radius:12px;white-space:nowrap}}
.tips{{color:var(--mut);font-size:13px;line-height:1.7;margin-top:18px}}
#awake{{display:none;position:sticky;top:8px;z-index:9;background:var(--acc);color:#fff;font-size:14px;font-weight:600;padding:10px 14px;border-radius:12px;margin-bottom:12px}}
#awake.done{{background:#34c759}}
#nosleep{{position:fixed;bottom:0;left:0;width:2px;height:2px;opacity:.01;pointer-events:none}}
</style></head><body>
<div id="awake"></div>
<h1>📥 {heading}</h1>
<div class="sub">{count} {files} · {total}</div>
{cards}
<div class="tips">
{tips}
</div>
<script>
// Keep the screen on while Safari downloads: a locked iPhone pauses the download.
(function(){{
  var banner=document.getElementById('awake'), video=null, lock=null, timer=null, fails=0;
  function on(){{
    if(timer) return;
    // HTTPS only on iOS, so usually missing here; harmless to try.
    if('wakeLock' in navigator){{
      navigator.wakeLock.request('screen').then(function(l){{lock=l}}).catch(function(){{}});
    }}
    // A playing video keeps the iPhone awake, but Safari ignores videos with `loop`
    // (it lets the screen sleep for those), so play it plainly and rewind it before it ends.
    // Must start inside the tap, so no await before play().
    video=document.createElement('video');
    video.id='nosleep'; video.muted=true;
    video.setAttribute('muted',''); video.setAttribute('playsinline','');
    video.setAttribute('title','Keep awake');
    video.src='data:video/mp4;base64,{video}';
    video.addEventListener('timeupdate',function(){{ if(video && video.currentTime>1.5) video.currentTime=0.2; }});
    video.addEventListener('ended',function(){{ if(video){{video.currentTime=0; video.play();}} }});
    document.body.appendChild(video);
    var p=video.play(); if(p) p.catch(function(){{}});
    banner.className=''; banner.textContent={awake:?}; banner.style.display='block';
    timer=setInterval(poll,2000);
  }}
  function off(done){{
    clearInterval(timer); timer=null;
    if(lock){{lock.release().catch(function(){{}}); lock=null}}
    if(video){{video.pause(); video.remove(); video=null}}
    if(done){{banner.className='done'; banner.textContent={finished:?}}} else banner.style.display='none';
  }}
  function poll(){{
    fetch('/{t}/status',{{cache:'no-store'}}).then(function(r){{return r.text()}}).then(function(s){{
      fails=0; var n=s.split(' ').map(Number);
      if(n[0]>=n[1] && n[2]===0) off(true);
    }}).catch(function(){{
      // The PC closes the server once everything is downloaded.
      if(++fails>=3) off(true);
    }});
  }}
  document.querySelectorAll('a.btn').forEach(function(a){{a.addEventListener('click',on)}});
}})();
</script>
</body></html>"#,
        video = KEEP_AWAKE_MP4_B64.trim(),
        awake = l.awake,
        finished = l.finished,
        code = l.code,
        dir = l.dir,
        title = l.title,
        heading = l.heading,
        files = l.files,
        tips = l.tips.replace("{shortcut}", &format!("/{t}/shortcut")),
        total = human(total),
    )
}

// ---------------------------------------------------------------- window

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// QR runs the "Save from PC" shortcut, which saves straight into Photos.
    Photos,
    /// QR opens the download page in Safari.
    Browser,
    /// QR downloads the "Save from PC" shortcut itself, to add it on the iPhone (once).
    GetShortcut,
}

/// The iPhone shortcut, exported from Shortcuts (signed by Apple, shareable with anyone).
const SHORTCUT_FILE: &[u8] = include_bytes!("../assets/Save from PC.shortcut");

struct Qr {
    width: usize,
    dark: Vec<bool>,
}

impl Qr {
    fn new(text: &str) -> Self {
        let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
            .expect("text fits in a QR code");
        let width = code.width();
        let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
        Self { width, dark }
    }

    fn draw(&self, ui: &mut egui::Ui, side: f32) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 10.0, egui::Color32::WHITE);
        let quiet = 3.0;
        let module = side / (self.width as f32 + quiet * 2.0);
        for y in 0..self.width {
            for x in 0..self.width {
                if self.dark[y * self.width + x] {
                    let min = rect.min + egui::vec2((x as f32 + quiet) * module, (y as f32 + quiet) * module);
                    let r = egui::Rect::from_min_size(min, egui::vec2(module + 0.6, module + 0.6));
                    painter.rect_filled(r, 0.0, egui::Color32::BLACK);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Net {
    /// Home network address: fastest, iPhone must be on the same Wi-Fi.
    Wifi,
    /// Tailscale address: works from any network while Tailscale is on.
    Anywhere,
}

/// Remembers the last network choice next to the exe.
fn net_setting_path() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("network.txt"))
}

fn load_net() -> Net {
    match net_setting_path().and_then(|p| std::fs::read_to_string(p).ok()).as_deref().map(str::trim) {
        Some("anywhere") => Net::Anywhere,
        _ => Net::Wifi,
    }
}

fn save_net(net: Net) {
    if let Some(p) = net_setting_path() {
        let _ = std::fs::write(p, if net == Net::Anywhere { "anywhere" } else { "wifi" });
    }
}

struct App {
    shared: Arc<Shared>,
    mode: Mode,
    net: Net,
    qr: Qr,
    qr_for: (Mode, Net),
    photos_count: usize,
    total: u64,
    started: Instant,
    finished_at: Option<Instant>,
    update: Arc<Mutex<Check>>,
}

/// "Check for updates" link, or the result of a check.
fn update_row(ui: &mut egui::Ui, state: &Arc<Mutex<Check>>) {
    let now = state.lock().unwrap().clone();
    let small = |s: &str| egui::RichText::new(s).small();
    match now {
        Check::Idle => {
            if ui.link(small("Check for updates")).clicked() {
                update::check(state.clone(), false);
            }
        }
        Check::Checking => {
            ui.label(small("Checking for updates…").weak());
        }
        Check::UpToDate => {
            ui.label(small(&format!("Up to date · v{}", env!("CARGO_PKG_VERSION"))).weak());
        }
        Check::Available(tag) => {
            let text = small(&format!("Update {tag} available · Install")).color(egui::Color32::from_rgb(255, 159, 10));
            if ui.link(text).clicked() {
                update::install(state.clone(), tag);
            }
        }
        Check::Downloading => {
            ui.label(small("Downloading update…").weak());
        }
        Check::Failed(e) => {
            if ui.link(small(&format!("{e} · Try again"))).clicked() {
                update::check(state.clone(), false);
            }
        }
    }
}

impl App {
    fn new(shared: Arc<Shared>) -> Self {
        let photos_count = shared.items.iter().filter(|i| i.photos_ok()).count();
        let total = shared.items.iter().map(|i| i.size).sum();
        let mode = if photos_count > 0 { Mode::Photos } else { Mode::Browser };
        // Use the saved choice when that network is available, else whichever one is.
        let net = match load_net() {
            Net::Anywhere if shared.tailscale.is_some() => Net::Anywhere,
            _ if shared.lan.is_some() => Net::Wifi,
            _ => Net::Anywhere,
        };
        let mut app = Self {
            qr: Qr::new(""),
            qr_for: (mode, net),
            mode,
            net,
            photos_count,
            total,
            shared,
            started: Instant::now(),
            finished_at: None,
            update: Arc::new(Mutex::new(Check::Idle)),
        };
        // Quiet check: only says something when a newer version exists.
        update::check(app.update.clone(), true);
        app.qr = Qr::new(&app.qr_text());
        app
    }

    fn ip(&self) -> IpAddr {
        let (preferred, other) = match self.net {
            Net::Wifi => (self.shared.lan, self.shared.tailscale),
            Net::Anywhere => (self.shared.tailscale, self.shared.lan),
        };
        preferred.or(other).expect("main() checked that one address exists")
    }

    fn page_url(&self) -> String {
        format!("{}/", self.shared.base(self.ip()))
    }

    fn qr_text(&self) -> String {
        match self.mode {
            Mode::Browser => self.page_url(),
            Mode::GetShortcut => format!("{}/shortcut", self.shared.base(self.ip())),
            Mode::Photos => format!(
                "shortcuts://run-shortcut?name={}&input=text&text={}",
                percent_encode(SHORTCUT_NAME),
                percent_encode(&format!("{}/list", self.shared.base(self.ip())))
            ),
        }
    }

    /// Two equal buttons side by side, centred; returns which one was clicked.
    fn switch(ui: &mut egui::Ui, a: (&str, bool, bool), b: (&str, bool, bool)) -> Option<bool> {
        let mut clicked = None;
        ui.horizontal(|ui| {
            let w = 130.0 * 2.0 + ui.spacing().item_spacing.x;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            for (first, (label, selected, enabled)) in [(true, a), (false, b)] {
                let button = egui::Button::selectable(selected, label);
                if ui.add_enabled_ui(enabled, |ui| ui.add_sized([130.0, 26.0], button)).inner.clicked() {
                    clicked = Some(first);
                }
            }
        });
        clicked
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(200));

        let (done, all_done, active, phone_seen, sent, last) = {
            let p = self.shared.progress.lock().unwrap();
            (
                p.done.iter().filter(|d| **d).count(),
                p.done.iter().all(|d| *d),
                p.active,
                p.phone_seen,
                p.sent,
                p.last,
            )
        };

        if all_done && active == 0 && self.finished_at.is_none() {
            self.finished_at = Some(Instant::now());
        }
        let idle = last.unwrap_or(self.started).elapsed();
        if self.finished_at.is_some_and(|t| t.elapsed() > CLOSE_AFTER_DONE) || (active == 0 && idle > IDLE_TIMEOUT) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let count = self.shared.items.len();
        let blue = egui::Color32::from_rgb(10, 132, 255);
        egui::CentralPanel::default().show(root, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(2.0);
                // Where it goes: Photos (shortcut) or Safari.
                if let Some(first) = App::switch(
                    ui,
                    ("Photos", self.mode == Mode::Photos, self.photos_count > 0),
                    ("Browser", self.mode == Mode::Browser, true),
                ) {
                    self.mode = if first { Mode::Photos } else { Mode::Browser };
                }
                // How it gets there: home Wi-Fi or Tailscale.
                if let Some(first) = App::switch(
                    ui,
                    ("Home Wi-Fi", self.net == Net::Wifi, self.shared.lan.is_some()),
                    ("Anywhere", self.net == Net::Anywhere, self.shared.tailscale.is_some()),
                ) {
                    self.net = if first { Net::Wifi } else { Net::Anywhere };
                    save_net(self.net);
                }
                if self.qr_for != (self.mode, self.net) {
                    self.qr = Qr::new(&self.qr_text());
                    self.qr_for = (self.mode, self.net);
                }
                ui.add_space(8.0);

                self.qr.draw(ui, 280.0);
                ui.add_space(4.0);
                let hint = match self.mode {
                    Mode::Photos => format!("Runs the “{SHORTCUT_NAME}” shortcut, saves to Photos"),
                    Mode::Browser => "Opens a download page in Safari".to_string(),
                    Mode::GetShortcut => "Scan, open the file, then tap Add Shortcut (one time)".to_string(),
                };
                ui.label(egui::RichText::new(hint).weak().small());
                match self.mode {
                    Mode::Photos => {
                        if ui.link(egui::RichText::new("No shortcut on the iPhone yet? Get it").small()).clicked() {
                            self.mode = Mode::GetShortcut;
                        }
                    }
                    Mode::GetShortcut => {
                        if ui.link(egui::RichText::new("Back to sending").small()).clicked() {
                            self.mode = if self.photos_count > 0 { Mode::Photos } else { Mode::Browser };
                        }
                    }
                    Mode::Browser => {}
                }
                let net_hint = match self.net {
                    Net::Wifi => "iPhone on the same Wi-Fi as this PC",
                    Net::Anywhere => "Any network · Tailscale on, on the iPhone",
                };
                ui.label(egui::RichText::new(net_hint).weak().small());
                if self.shared.tailscale.is_none() {
                    ui.label(egui::RichText::new("Anywhere: Tailscale is not running on this PC").weak().small());
                }
                let orange = egui::Color32::from_rgb(255, 159, 10);
                let big = self.shared.items.iter().filter(|i| i.photos_format() && i.too_big()).count();
                if big > 0 && (self.mode == Mode::Photos || self.photos_count == 0) {
                    let what = if big == 1 { "This video is".to_string() } else { format!("{big} videos are") };
                    ui.label(egui::RichText::new(format!("{what} over 1 GB, too big for the shortcut:")).color(orange).small());
                    ui.label(egui::RichText::new("use Browser, then save it from Files").color(orange).small());
                }
                let other = count - self.photos_count - big;
                if self.mode == Mode::Photos && other > 0 {
                    ui.label(
                        egui::RichText::new(format!("{other} other file(s) are not photos/videos: use Browser"))
                            .color(orange)
                            .small(),
                    );
                }
                ui.add_space(8.0);

                let title = if count == 1 {
                    display(&self.shared.items[0].name)
                } else {
                    format!("{count} files")
                };
                ui.label(egui::RichText::new(title).strong().size(16.0));
                ui.label(egui::RichText::new(human(self.total)).weak());
                ui.add_space(6.0);

                let (status, color) = if self.finished_at.is_some() {
                    ("Done!".to_string(), egui::Color32::from_rgb(52, 199, 89))
                } else if active > 0 {
                    (format!("Sending… {}", human(sent)), blue)
                } else if phone_seen {
                    let s = if count > 1 {
                        format!("Connected · {done}/{count} received")
                    } else {
                        "Connected".to_string()
                    };
                    (s, blue)
                } else {
                    ("Scan with the iPhone camera".to_string(), ui.visuals().text_color())
                };
                ui.label(egui::RichText::new(status).color(color).size(15.0));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    let w = 150.0 * 2.0 + ui.spacing().item_spacing.x;
                    ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                    if ui.add_sized([150.0, 28.0], egui::Button::new("Copy link")).clicked() {
                        ctx.copy_text(self.page_url());
                    }
                    if ui.add_sized([150.0, 28.0], egui::Button::new("Stop")).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.add_space(4.0);
                update_row(ui, &self.update);
            });
        });
    }
}

// ---------------------------------------------------------------- installer window

enum SetupState {
    Ready,
    Done,
    Failed(String),
}

struct InstallerApp {
    state: SetupState,
    update: bool,
    icon: Option<egui::TextureHandle>,
    /// After installing: the QR that adds the "Save from PC" shortcut on the iPhone, from GitHub.
    shortcut: Option<Qr>,
}

fn run_installer() {
    let app = InstallerApp { state: SetupState::Ready, update: setup::is_installed(), icon: None, shortcut: None };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("{} Setup", setup::APP_NAME))
            .with_inner_size([380.0, 330.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(app_icon()),
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native("Send to iPhone Setup", options, Box::new(move |_cc| Ok(Box::new(app))));
}

impl InstallerApp {
    fn show_shortcut(&mut self, ctx: &egui::Context) {
        self.shortcut = Some(Qr::new(&update::shortcut_url()));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(380.0, 600.0)));
    }
}

impl eframe::App for InstallerApp {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        let icon = self
            .icon
            .get_or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], include_bytes!("../assets/icon64.rgba"));
                ctx.load_texture("icon", img, egui::TextureOptions::LINEAR)
            })
            .clone();

        egui::CentralPanel::default().show(root, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(14.0);
                ui.add(egui::Image::new((icon.id(), egui::vec2(72.0, 72.0))));
                ui.add_space(8.0);
                ui.label(egui::RichText::new(setup::APP_NAME).strong().size(20.0));
                ui.label(egui::RichText::new("Photos, videos and files from this PC to your iPhone with a QR code.").weak());
                ui.add_space(16.0);

                let mut install_clicked = false;
                match &self.state {
                    SetupState::Ready => {
                        let label = if self.update { "Update" } else { "Install" };
                        install_clicked = ui
                            .add_sized([200.0, 36.0], egui::Button::new(egui::RichText::new(label).size(16.0)))
                            .clicked();
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("For this user only · no admin needed").weak().small());
                    }
                    SetupState::Done => {
                        ui.label(
                            egui::RichText::new(if self.update { "Updated!" } else { "Installed!" })
                                .color(egui::Color32::from_rgb(52, 199, 89))
                                .size(17.0),
                        );
                        ui.add_space(4.0);
                        if let Some(qr) = &self.shortcut {
                            ui.label(egui::RichText::new("Now add the shortcut to your iPhone").strong());
                            ui.add_space(6.0);
                            qr.draw(ui, 210.0);
                            ui.add_space(4.0);
                            ui.label("Scan with the iPhone camera,");
                            ui.label("open the file, then tap Add Shortcut");
                            ui.label(egui::RichText::new("One time only · saves sent photos to Photos").weak().small());
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("Then: right-click files > Send to > iPhone (QR)").weak().small());
                        } else {
                            ui.label("Right-click files > Show more options >");
                            ui.label("Send to > iPhone (QR)");
                            ui.label(egui::RichText::new("Also in the Start menu: Send to iPhone").weak().small());
                            if ui.link(egui::RichText::new("Add the iPhone shortcut").small()).clicked() {
                                self.show_shortcut(&ctx);
                            }
                        }
                        ui.add_space(8.0);
                        if ui.add_sized([140.0, 30.0], egui::Button::new("Close")).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    SetupState::Failed(msg) => {
                        ui.label(egui::RichText::new(msg).color(egui::Color32::from_rgb(255, 69, 58)));
                        ui.add_space(8.0);
                        install_clicked = ui.add_sized([140.0, 30.0], egui::Button::new("Try again")).clicked();
                    }
                }
                if install_clicked {
                    self.state = match setup::install() {
                        Ok(()) => SetupState::Done,
                        Err(e) => SetupState::Failed(e),
                    };
                    // First install: go straight on to the iPhone shortcut.
                    if matches!(self.state, SetupState::Done) && !self.update {
                        self.show_shortcut(&ctx);
                    }
                }
            });
        });
    }
}
