// qr-send: right-click files -> "Send to iPhone" -> scan the QR -> download on the phone.
// Serves the chosen files over the local network from a tiny HTTP server, behind a
// random token in the URL, and closes itself once everything has been downloaded.
// The other way round, a page on the phone sends photos and files to this PC.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod check;
mod convert;
mod devices;
mod direct;
mod history;
mod outbox;
mod page;
mod paste;
mod popup;
mod receive;
mod seen;
mod settings;
mod setup;
mod shot;
mod theme;
mod thumb;
mod toast;
mod tray;
mod ui;
mod update;
mod zip;

use devices::Device;
use eframe::egui;
use std::collections::hash_map::RandomState;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// Close on our own if nobody touches the server for this long.
const IDLE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long the "Done" state stays on screen before the window closes.
const CLOSE_AFTER_DONE: Duration = Duration::from_millis(2500);

/// Name of the iPhone shortcut the QR code runs in Photos mode.
const SHORTCUT_NAME: &str = "Save from PC";
/// The iPhone shortcut, exported from Shortcuts (signed by Apple, shareable with anyone).
const SHORTCUT_FILE: &[u8] = include_bytes!("../assets/Save from PC.shortcut");
/// The other direction, for the share menu. Its URL field is empty: filling it in here would break
/// the signature, and iOS only adds signed shortcuts.
const SEND_SHORTCUT_NAME: &str = "Send to PC";
const SEND_SHORTCUT_FILE: &[u8] = include_bytes!("../assets/Send to PC.shortcut");

struct Item {
    name: String,
    path: PathBuf,
    size: u64,
    mime: &'static str,
    /// Text to copy on the phone instead of a file; `name` is then its first line.
    text: Option<String>,
    /// Where `text` leads, when it is nothing but a web address.
    link: Option<String>,
    /// Small preview, filled in by a background thread.
    thumb: OnceLock<Option<egui::ColorImage>>,
    /// For a video made smaller: the original and its size.
    was: Option<(PathBuf, u64)>,
    /// The checksum a ZIP needs, and the date of the file it belongs to.
    crc: Mutex<Option<(SystemTime, u32)>>,
}

/// The iPhone shortcut holds the whole download in memory, and iOS stops it on very large
/// files ("There was a problem running the shortcut", seen with a 2.5 GB video). Bigger
/// files go through Browser mode, which streams to disk.
const SHORTCUT_MAX_BYTES: u64 = 1024 * 1024 * 1024;

impl Item {
    fn text(text: &str) -> Option<Item> {
        // No \r (the page would show them as blank lines) and no other control characters.
        let text: String =
            text.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let first = text.lines().map(str::trim).find(|l| !l.is_empty())?;
        Some(Item {
            name: first.chars().take(80).collect(),
            path: PathBuf::new(),
            size: text.len() as u64,
            mime: "text/plain; charset=utf-8",
            link: as_link(&text),
            text: Some(text),
            thumb: OnceLock::new(),
            was: None,
            crc: Mutex::new(None),
        })
    }

    /// The file the user chose, even if a smaller copy of it is sent.
    fn original(&self) -> &Path {
        self.was.as_ref().map_or(&self.path, |(path, _)| path)
    }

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

/// The address, when the text is nothing but one web link.
fn as_link(text: &str) -> Option<String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let url = if lower.starts_with("http://") || lower.starts_with("https://") {
        t.to_string()
    } else if lower.starts_with("www.") {
        format!("https://{t}")
    } else {
        return None;
    };
    let host = url.split("//").nth(1)?.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !t.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))).then_some(url)
}

/// Where one file stands.
#[derive(Default, Clone, Copy)]
struct FileState {
    /// Furthest byte that has gone out to the phone.
    sent: u64,
    done: bool,
    /// Taken off the list in the window.
    removed: bool,
    /// How far a smaller copy of this video is; the phone does not see it until that is done.
    making: Option<f32>,
    /// Why there is no smaller copy.
    note: Option<&'static str>,
}

#[derive(Default)]
struct Progress {
    files: Vec<FileState>,
    active: usize,
    /// All file bytes sent so far, for the speed display.
    sent: u64,
    last: Option<Instant>,
    /// Last time a download (not a preview) moved.
    last_byte: Option<Instant>,
    phone_seen: bool,
    /// The phone last asked through the shortcut, which only takes photos and videos.
    via_shortcut: bool,

    // The other direction.
    incoming: Vec<receive::Incoming>,
    /// All bytes received so far, for the speed display.
    received: u64,
    last_received: Option<Instant>,
    /// Bytes of the files that come after the one being sent, as the phone reports them.
    phone_left: u64,

    /// Several people fetch the same files: each has a progress of their own in `people`, and
    /// `files` stays as it is.
    group: bool,
    people: Vec<Person>,
}

/// One phone among several, told apart by its address on the network.
struct Person {
    ip: IpAddr,
    kind: &'static str,
    files: Vec<FileState>,
    active: usize,
}

impl Progress {
    fn person(&self, who: Option<IpAddr>) -> Option<usize> {
        if !self.group {
            return None;
        }
        self.people.iter().position(|p| Some(p.ip) == who)
    }

    fn meet(&mut self, who: Option<IpAddr>, kind: &'static str) {
        if let Some(ip) = who.filter(|_| self.group && self.person(who).is_none()) {
            self.people.push(Person { ip, kind, files: Vec::new(), active: 0 });
        }
    }

    /// Where file `i` stands for this phone.
    fn file(&mut self, who: Option<IpAddr>, i: usize) -> &mut FileState {
        match self.person(who) {
            Some(n) => {
                let files = &mut self.people[n].files;
                if files.len() <= i {
                    files.resize(i + 1, FileState::default());
                }
                &mut files[i]
            }
            None => &mut self.files[i],
        }
    }

    /// A download of this phone begins, or is over.
    fn active(&mut self, who: Option<IpAddr>, begins: bool) {
        let change = |n: &mut usize| if begins { *n += 1 } else { *n = n.saturating_sub(1) };
        change(&mut self.active);
        if let Some(n) = self.person(who) {
            change(&mut self.people[n].active);
        }
    }

    /// Begins or ends sending to several people, everything still to be sent.
    fn set_group(&mut self, on: bool) {
        self.group = on;
        self.people.clear();
        self.last_byte = None;
        for f in &mut self.files {
            (f.sent, f.done) = (0, false);
        }
    }
}

struct Shared {
    /// Only grows: a file's index is its id in the URLs, so removing just marks it.
    items: RwLock<Vec<Arc<Item>>>,
    token: String,
    /// Set while the server runs, 0 otherwise.
    port: AtomicU16,
    /// The port to use, or 0 for a new one at each start.
    fixed_port: u16,
    /// The server of the icon next to the clock, which only receives; see direct.rs.
    direct: bool,
    /// Files that are gone from the list once a phone has them; see outbox.rs.
    once: bool,
    server: Mutex<Option<Arc<Server>>>,
    /// Whether the window is open for files from the phone.
    receiving: AtomicBool,
    /// The connection check, while the window shows it.
    check: Mutex<Option<check::Report>>,
    /// Home network address (None when the PC has no LAN route).
    lan: Option<IpAddr>,
    /// Tailscale address, reachable from the iPhone on any network while Tailscale is on.
    tailscale: Option<IpAddr>,
    progress: Mutex<Progress>,
}

impl Shared {
    /// e.g. http://192.168.1.2:12345/<token>
    fn base(&self, ip: IpAddr) -> String {
        format!("http://{ip}:{}/{}", self.port.load(Ordering::Relaxed), self.token)
    }
}

impl Shared {
    fn new(lan: Option<IpAddr>, tailscale: Option<IpAddr>) -> Shared {
        Shared {
            progress: Mutex::new(Progress::default()),
            items: RwLock::new(Vec::new()),
            token: random_token(20),
            port: AtomicU16::new(0),
            fixed_port: 0,
            direct: false,
            once: false,
            server: Mutex::new(None),
            receiving: AtomicBool::new(false),
            check: Mutex::new(None),
            lan,
            tailscale,
        }
    }

    fn direct(fixed_port: u16) -> Shared {
        Shared { fixed_port, direct: true, receiving: AtomicBool::new(true), ..Shared::new(None, None) }
    }

    fn running(&self) -> bool {
        self.port.load(Ordering::Relaxed) != 0
    }

    /// Starts or stops the server: it only runs while there is something to send or receive.
    /// Each start gets a new port, so a page left open from before cannot end up on a
    /// connection that nobody answers any more.
    fn set_running(self: &Arc<Self>, on: bool) -> Result<(), String> {
        let mut slot = self.server.lock().unwrap();
        if on == slot.is_some() {
            return Ok(());
        }
        if let Some(server) = slot.take() {
            self.port.store(0, Ordering::Relaxed);
            server.unblock();
            return Ok(());
        }
        let server = Arc::new(Server::http((Ipv4Addr::UNSPECIFIED, self.fixed_port)).map_err(|e| e.to_string())?);
        let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("no port")?;
        *slot = Some(server.clone());
        self.port.store(port, Ordering::Relaxed);
        let shared = self.clone();
        thread::spawn(move || {
            // One thread per request: a phone that drops off the network mid-transfer leaves its
            // thread waiting, which must not use up a fixed set of them.
            while let Ok(req) = server.recv() {
                let shared = shared.clone();
                thread::spawn(move || handle(req, &shared));
            }
            // tiny_http closes its socket after one more connection once `Server` is dropped. The
            // one it makes itself goes to 0.0.0.0, which Windows refuses.
            while Arc::strong_count(&server) > 1 {
                thread::sleep(Duration::from_millis(5));
            }
            drop(server);
            let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
        });
        // Only visible when started from a terminal with redirected output; handy for testing.
        for ip in [self.lan, self.tailscale].into_iter().flatten() {
            eprintln!("{}/", self.base(ip));
        }
        Ok(())
    }

    fn touch(&self) {
        self.progress.lock().unwrap().last = Some(Instant::now());
    }

    /// The files still on the list, with their ids and progress.
    fn live(&self) -> Vec<(usize, Arc<Item>, FileState)> {
        let items = self.items.read().unwrap();
        let p = self.progress.lock().unwrap();
        items
            .iter()
            .zip(&p.files)
            .enumerate()
            .filter(|(_, (_, f))| !f.removed)
            .map(|(i, (it, f))| (i, it.clone(), *f))
            .collect()
    }

    /// The ones the phone gets to see, and how far it is with them.
    fn ready(&self, who: Option<IpAddr>) -> Vec<(usize, Arc<Item>, FileState)> {
        let mut live = self.live();
        live.retain(|(_, _, f)| f.making.is_none());
        let p = self.progress.lock().unwrap();
        if let Some(person) = p.person(who).map(|n| &p.people[n]) {
            for (i, _, f) in &mut live {
                let own = person.files.get(*i).copied().unwrap_or_default();
                (f.sent, f.done) = (own.sent, own.done);
            }
        }
        live
    }

    /// The file with this id, unless it was removed.
    fn item(&self, i: usize) -> Option<Arc<Item>> {
        let item = self.items.read().unwrap().get(i).cloned()?;
        (!self.progress.lock().unwrap().files[i].removed).then_some(item)
    }

    /// Adds files (and the files directly inside folders), skipping ones already listed.
    fn add(&self, paths: Vec<PathBuf>) {
        let have: Vec<PathBuf> = self.live().iter().map(|(_, it, _)| it.path.clone()).collect();
        let new: Vec<Arc<Item>> = load_items(paths)
            .into_iter()
            .filter(|it| !have.contains(&it.path))
            .map(Arc::new)
            .collect();
        self.append(new.clone());
        thumb::load_in_background(new);
    }

    /// Adds text, or a link, to copy or open on the phone.
    fn add_text(&self, text: &str) {
        let known = self.live().iter().any(|(_, it, f)| !f.done && it.text.as_deref() == Some(text));
        if !known && let Some(item) = Item::text(text) {
            self.append(vec![Arc::new(item)]);
        }
    }

    fn append(&self, new: Vec<Arc<Item>>) {
        if new.is_empty() {
            return;
        }
        {
            let mut items = self.items.write().unwrap();
            let mut p = self.progress.lock().unwrap();
            p.files.resize(items.len() + new.len(), FileState::default());
            items.extend(new);
            p.last = Some(Instant::now());
            // Nothing moving: bring the QR back so the phone can fetch the new files.
            p.last_byte = None;
        }
    }

    fn remove(&self, i: usize) {
        let mut p = self.progress.lock().unwrap();
        if let Some(f) = p.files.get_mut(i) {
            f.removed = true;
        }
    }
}

fn app_icon() -> egui::IconData {
    egui::IconData { rgba: include_bytes!("../assets/icon64.rgba").to_vec(), width: 64, height: 64 }
}

/// How the window opens.
#[derive(Default)]
struct Start {
    paths: Vec<PathBuf>,
    receive: bool,
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let flag = args.first().and_then(|a| a.to_str()).unwrap_or("");
    let start = match flag {
        "--uninstall" => return setup::uninstall(args.iter().any(|a| a == "--quiet")),
        // The icon next to the clock: its own small process, which only opens windows.
        "--tray" => return tray::run(),
        "--open" => Start::default(),
        "--receive" => Start { receive: true, ..Start::default() },
        "--stdin" => Start { paths: tray::read_paths(), ..Start::default() },
        // Double-clicked outside the install folder: this copy is the installer.
        "" if args.is_empty() && !setup::running_installed() => return run_installer(),
        _ => Start { paths: args.into_iter().map(PathBuf::from).collect(), ..Start::default() },
    };

    let tailscale = tailscale_ip();
    // If Tailscale is the default route (exit node), the "LAN" address is the Tailscale one.
    let lan = lan_ip().filter(|ip| Some(*ip) != tailscale);
    if lan.is_none() && tailscale.is_none() {
        error_box("Not connected to a network. Connect the PC and the iPhone to the same Wi-Fi and try again.");
        return;
    }

    let shared = Arc::new(Shared::new(lan, tailscale));
    shared.add(start.paths);
    ui::run(shared.clone(), start.receive);
    receive::discard_unfinished(&shared);
    paste::discard_images();
}

// ---------------------------------------------------------------- input

fn load_items(paths: Vec<PathBuf>) -> Vec<Item> {
    let mut files: Vec<PathBuf> = Vec::new();
    for p in paths {
        if p.is_dir() {
            // A folder sends the files directly inside it.
            if let Ok(rd) = std::fs::read_dir(&p) {
                let mut inner: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
                inner.sort();
                files.extend(inner);
            }
        } else if p.is_file() {
            files.push(p);
        }
    }

    files
        .into_iter()
        .filter_map(|path| {
            let path = std::path::absolute(&path).unwrap_or(path);
            let size = std::fs::metadata(&path).ok()?.len();
            path.file_name()?;
            Some(Item::file(path, size))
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
        IpAddr::V4(v4) if is_tailscale(v4) => Some(IpAddr::V4(v4)),
        _ => None,
    }
}

fn is_tailscale(ip: Ipv4Addr) -> bool {
    ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64
}

fn random_token(length: usize) -> String {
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
    out.truncate(length);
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

/// Safari sends the iPhone's language list; Arabic first means an Arabic page.
fn language(req: &Request) -> &'static page::Lang {
    let arabic = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Accept-Language"))
        .is_some_and(|h| h.value.as_str().trim().to_ascii_lowercase().starts_with("ar"));
    if arabic { &page::AR } else { &page::EN }
}

fn respond_page(req: Request, html: String) {
    let resp = Response::from_string(html)
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"));
    let _ = req.respond(resp);
}

/// Who is asking, and where.
struct Caller {
    /// What the addresses on a page start with: "/<token>".
    base: String,
    ip: Option<IpAddr>,
    /// Set on the lasting address.
    device: Option<Device>,
}

impl Caller {
    /// For the notification: "the iPhone", or the name it was given.
    fn name(&self) -> String {
        devices::called(self.device.as_ref().map_or("", |d| &d.name))
    }
}

fn field<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// What kind of phone this is, as far as it says.
fn kind(req: &Request) -> &'static str {
    let agent = field(req, "User-Agent").unwrap_or("");
    let has = |s: &str| agent.contains(s);
    match () {
        // An iPad calls itself a Mac.
        _ if has("iPad") || has("Macintosh") => "iPad",
        _ if has("Android") => "Android",
        _ if has("Windows") => "PC",
        _ => "iPhone",
    }
}

fn plain(status: u16, body: String) -> Response<io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn handle(mut req: Request, sh: &Arc<Shared>) {
    // tiny_http reads what is left of a body into one buffer of that size when a request is
    // dropped, so a huge announced size could take the app down. The page never sends one.
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let mut parts = path.trim_start_matches('/').split('/');
    let key = parts.next().unwrap_or("").to_string();
    let (what, which, more) = (parts.next(), parts.next(), parts.next());

    let device = if !sh.direct {
        None
    } else if what == Some("pair") && *req.method() == Method::Get {
        devices::join(&key, kind(&req))
    } else {
        devices::find(&key)
    };
    let known = if sh.direct { device.is_some() } else { key == sh.token };
    let mut who = Caller { base: format!("/{key}"), ip: req.remote_addr().map(|a| a.ip()), device };

    // From the share menu: whole files, read in small pieces.
    if known && sh.direct && what == Some("share") && *req.method() == Method::Post {
        return direct::share(req, sh, query, &who);
    }
    if req.body_length().is_some_and(|n| n > receive::MAX_PIECE) {
        std::mem::forget(req);
        return;
    }
    if !known {
        return not_found(req);
    }
    let l = language(&req);
    if sh.direct {
        match what {
            Some("pair") => {
                // The host the phone used, 100.64.0.0/10 being Tailscale's.
                let tailscale = field(&req, "Host")
                    .and_then(|h| h.split(':').next()?.parse::<Ipv4Addr>().ok())
                    .is_some_and(is_tailscale);
                let html = page::pair(sh, l, &who, tailscale);
                return respond_page(req, html);
            }
            // The pairing page tries out the PC's name with this, from its numeric address.
            Some("ping") => {
                let resp = Response::empty(204)
                    .with_header(header("Access-Control-Allow-Origin", "*"))
                    .with_header(header("Cache-Control", "no-store"));
                let _ = req.respond(resp);
                return;
            }
            Some("name") if *req.method() == Method::Post => {
                let mut name = String::new();
                let _ = req.as_reader().take(400).read_to_string(&mut name);
                let resp = match devices::rename(&key, &name) {
                    Some(device) => plain(200, device.name),
                    None => plain(400, String::new()),
                };
                let _ = req.respond(resp);
                return;
            }
            Some("pc") => {
                let html = page::from_pc(l, &who, field(&req, "Host").unwrap_or(""));
                return respond_page(req, html);
            }
            Some("clip") => return direct::clipboard(req),
            // The files left for the phone, under an address of this run.
            Some("box") if settings::on(settings::OUTBOX) => {
                let (files, run) = outbox::shared();
                // A shortcut can keep "/<key>/box/list"; the page's links hold the run.
                let (what, which) = match which {
                    Some(r) if r == run => (more, parts.next()),
                    None | Some("" | "list") => {
                        outbox::refresh();
                        (which, None)
                    }
                    _ => return not_found(req),
                };
                who.base = format!("/{key}/box/{run}");
                serve_files(req, files, &who, what, which);
                return outbox::sweep();
            }
            Some("r" | "up" | "say") => {}
            Some("shortcut") => return serve_files(req, sh, &who, what, None),
            // The permanent address is good for nothing else.
            _ => return not_found(req),
        }
    }
    match (what, which) {
        // From the phone to this PC, only while the window is open for it.
        (Some("r"), _) if sh.receiving.load(Ordering::Relaxed) => {
            sh.touch();
            sh.progress.lock().unwrap().phone_seen = true;
            let html = page::send(sh, l, &who);
            respond_page(req, html);
        }
        (Some(to @ ("up" | "say")), _) if *req.method() == Method::Post => {
            if sh.receiving.load(Ordering::Relaxed) {
                if to == "up" { receive::upload(req, sh, query, &who) } else { direct::say(req, sh, query, &who) }
            } else {
                let _ = req.respond(Response::from_string("closed").with_status_code(403));
            }
        }
        (Some("test"), _) => check::serve(req, sh, l, &who, which),
        _ => serve_files(req, sh, &who, what, which),
    }
}

/// Files and text from this PC: the page, the downloads, and what the shortcut asks for.
fn serve_files(req: Request, sh: &Arc<Shared>, who: &Caller, what: Option<&str>, which: Option<&str>) {
    let base = &who.base;
    let ip = who.ip;
    if matches!(what, None | Some("" | "go" | "list" | "d" | "zip")) {
        sh.progress.lock().unwrap().meet(ip, kind(&req));
    }
    match (what, which) {
        (None, _) | (Some(""), _) => {
            {
                let mut p = sh.progress.lock().unwrap();
                p.phone_seen = true;
                p.via_shortcut = false;
                p.last = Some(Instant::now());
            }
            let html = page::download(sh, language(&req), who);
            respond_page(req, html);
        }
        // The QR of a single link: straight to where it leads.
        (Some("go"), Some(i)) => {
            let found = i.parse().ok().and_then(|i| Some((i, sh.item(i)?.link.clone()?)));
            let Some((i, link)) = found else {
                return not_found(req);
            };
            let real = *req.method() == Method::Get;
            let resp = Response::empty(302)
                .with_header(header("Location", &ascii_url(&link)))
                .with_header(header("Cache-Control", "no-store"));
            if req.respond(resp).is_ok() && real {
                text_received(sh, ip, i);
            }
        }
        // The page says a text was copied or a link opened.
        (Some("got"), Some(i)) if *req.method() == Method::Post => {
            let Some(i) = i.parse().ok().filter(|i| sh.item(*i).is_some_and(|it| it.text.is_some())) else {
                return not_found(req);
            };
            text_received(sh, ip, i);
            let _ = req.respond(Response::empty(204));
        }
        // For the iPhone shortcut: one download URL per line, photos and videos only.
        (Some("list"), _) => {
            {
                let mut p = sh.progress.lock().unwrap();
                p.phone_seen = true;
                p.via_shortcut = true;
                p.last = Some(Instant::now());
            }
            // Answer with the same address the phone reached us on (home Wi-Fi or Tailscale).
            let host = field(&req, "Host")
                .map(String::from)
                .unwrap_or_else(|| format!("127.0.0.1:{}", sh.port.load(Ordering::Relaxed)));
            let mut photos = sh.ready(ip);
            photos.retain(|(_, it, f)| it.photos_ok() && !(sh.once && f.done));
            // A second scan only gets what is still missing, so Photos has no duplicates.
            if photos.iter().any(|(_, _, f)| !f.done) {
                photos.retain(|(_, _, f)| !f.done);
            }
            let body = photos.iter().map(|(i, _, _)| format!("http://{host}{base}/d/{i}")).collect::<Vec<_>>().join("\n");
            let _ = req.respond(plain(200, body));
        }
        // For the page: "<done> <total> <active> <begun but not finished>", polled during downloads.
        (Some("status"), _) => {
            let mut live = sh.ready(ip);
            live.retain(|(_, it, _)| it.text.is_none());
            let done = live.iter().filter(|(_, _, f)| f.done).count();
            let begun = live.iter().filter(|(_, _, f)| !f.done && f.sent > 0).count();
            let active = {
                let p = sh.progress.lock().unwrap();
                p.person(ip).map_or(p.active, |i| p.people[i].active)
            };
            let _ = req.respond(plain(200, format!("{done} {} {active} {begun}", live.len())));
        }
        (Some("shortcut"), _) => {
            sh.touch();
            let (name, file) =
                if sh.direct { (SEND_SHORTCUT_NAME, SEND_SHORTCUT_FILE) } else { (SHORTCUT_NAME, SHORTCUT_FILE) };
            let resp = Response::from_data(file)
                .with_header(header("Content-Type", "application/octet-stream"))
                .with_header(header(
                    "Content-Disposition",
                    &format!(
                        "attachment; filename=\"{name}.shortcut\"; filename*=UTF-8''{}.shortcut",
                        percent_encode(name)
                    ),
                ));
            let _ = req.respond(resp);
        }
        (Some("zip"), _) => zip::serve(req, sh, ip),
        (Some("d"), Some(i)) => serve(req, sh, ip, i, true),
        (Some("v"), Some(i)) => serve(req, sh, ip, i, false),
        _ => not_found(req),
    }
}

fn text_received(sh: &Shared, who: Option<IpAddr>, i: usize) {
    let Some(size) = sh.item(i).map(|it| it.size) else { return };
    let mut p = sh.progress.lock().unwrap();
    p.phone_seen = true;
    p.via_shortcut = false;
    p.last = Some(Instant::now());
    let f = p.file(who, i);
    f.done = true;
    f.sent = size;
}

/// Counts bytes as they go out so the window can show progress.
struct Counting {
    inner: io::Take<File>,
    shared: Arc<Shared>,
    who: Option<IpAddr>,
    idx: usize,
    /// Offset in the file of the next byte.
    pos: u64,
    /// A download, as opposed to a preview on the page.
    track: bool,
    /// Starts within what already went out, so it moves the file's progress.
    joined: bool,
    /// `pos`, for `serve` to see after the response is over.
    reached: Arc<AtomicU64>,
}

impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.pos += n as u64;
            self.reached.store(self.pos, Ordering::Relaxed);
            let now = Instant::now();
            let mut p = self.shared.progress.lock().unwrap();
            p.last = Some(now);
            if self.track {
                p.sent += n as u64;
                p.last_byte = Some(now);
                if self.joined {
                    let f = p.file(self.who, self.idx);
                    f.sent = f.sent.max(self.pos);
                }
            }
        }
        Ok(n)
    }
}

const IF_RANGE: &str = "If-Range";

/// What the phone asks for: first byte, last byte, status, and whether it carries on with a
/// download it has the beginning of.
fn wanted(req: &Request, tag: &str, size: u64) -> (u64, u64, u16, bool) {
    let range = field(req, "Range")
        .filter(|_| field(req, IF_RANGE).is_none_or(|t| t.trim() == tag))
        .and_then(|value| parse_range(value, size));
    match range {
        Some((s, e)) => (s, e, 206, field(req, IF_RANGE).is_some()),
        None => (0, size.saturating_sub(1), 200, false),
    }
}

fn serve(req: Request, sh: &Arc<Shared>, who: Option<IpAddr>, idx: &str, attachment: bool) {
    let Some((i, item)) = idx.parse::<usize>().ok().and_then(|i| sh.item(i).map(|it| (i, it))).filter(|(_, it)| it.text.is_none())
    else {
        return not_found(req);
    };
    let Ok(mut file) = File::open(&item.path) else {
        return not_found(req);
    };
    sh.touch();

    let size = item.size;
    // Safari only offers to resume a broken download when the file has a tag, and sends the tag
    // back in If-Range so that it never glues two versions of a file together.
    let modified = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    let tag = format!("\"{size:x}-{:x}\"", modified.map_or(0, |d| d.as_nanos()));
    let (start, end, status, resumes) = wanted(&req, &tag, size);
    let len = if size == 0 { 0 } else { end - start + 1 };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return not_found(req);
    }

    let disposition = if attachment { "attachment" } else { "inline" };
    let mut headers = vec![
        header("Content-Type", item.mime),
        header("Accept-Ranges", "bytes"),
        header("ETag", &tag),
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
    // Only a download counts as received. The page loads its previews (/v/) by itself, before
    // the user has saved anything.
    let track = counts && attachment;
    // Safari may fetch a download in several ranges: it is complete when this one runs to the
    // end of the file and leaves no gap before it.
    let (joined, completes) = {
        let mut p = sh.progress.lock().unwrap();
        let f = p.file(who, i);
        // With If-Range the phone is carrying on with bytes it already has.
        let joined = start <= f.sent || resumes;
        let completes = joined && start + len == size;
        if track && completes {
            // The phone says what it really has: less than went out when the connection broke,
            // even for a file that looked finished from here.
            f.sent = start;
            f.done = false;
        }
        (joined, completes)
    };
    let reached = Arc::new(AtomicU64::new(start));
    let reader =
        Counting { inner: file.take(len), shared: sh.clone(), who, idx: i, pos: start, track, joined, reached: reached.clone() };
    sh.progress.lock().unwrap().active(who, true);
    // Never in chunks: with its length known, Safari can show the progress and resume it.
    let ok = req
        .respond(Response::new(StatusCode(status), headers, reader, Some(len as usize), None).with_chunked_threshold(usize::MAX))
        .is_ok();

    let mut p = sh.progress.lock().unwrap();
    p.active(who, false);
    p.last = Some(Instant::now());
    // `ok` alone is not enough: tiny_http also reports success when the phone hangs up halfway.
    if ok && track && completes && reached.load(Ordering::Relaxed) == size {
        let f = p.file(who, i);
        f.done = true;
        f.sent = size;
        drop(p);
        history::add(&[item.original().to_path_buf()]);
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

/// The address with everything outside ASCII percent-encoded, as a header needs it.
fn ascii_url(url: &str) -> String {
    url.chars().map(|c| if c.is_ascii() { c.to_string() } else { percent_encode(&c.to_string()) }).collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
        if bytes[i] == b'%'
            && let (Some(a), Some(b)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push((a * 16 + b) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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

// ---------------------------------------------------------------- QR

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
        painter.rect_filled(rect, 14.0, egui::Color32::WHITE);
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
    let options = theme::native_options(
        egui::ViewportBuilder::default()
            .with_title(format!("{} Setup", setup::APP_NAME))
            .with_inner_size([380.0, 330.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(app_icon()),
    );
    let _ = eframe::run_native("Send to iPhone Setup", options, Box::new(move |cc| {
        theme::apply(&cc.egui_ctx);
        Ok(Box::new(app))
    }));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        assert_eq!(as_link(" https://example.com/a?b=c \n").as_deref(), Some("https://example.com/a?b=c"));
        assert_eq!(as_link("www.example.com").as_deref(), Some("https://www.example.com"));
        assert_eq!(as_link("HTTP://EXAMPLE.COM").as_deref(), Some("HTTP://EXAMPLE.COM"));
        for text in ["https://a.com and more", "https://", "javascript:alert(1)", "hello", "https://a.com\nhttps://b.com"] {
            assert_eq!(as_link(text), None, "{text}");
        }
        assert_eq!(ascii_url("https://a.com/صورة"), "https://a.com/%D8%B5%D9%88%D8%B1%D8%A9");
    }

    #[test]
    fn percent() {
        for text in ["صورة 1.jpg", "100%", "a&b=c+d", "%zz", "%"] {
            assert_eq!(percent_decode(&percent_encode(text)), text);
        }
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn text_items() {
        let item = Item::text("\r\n  مرحبا\r\nسطر\0 ثاني").unwrap();
        assert_eq!(item.name, "مرحبا");
        assert_eq!(item.text.as_deref(), Some("\n  مرحبا\nسطر ثاني"));
        assert!(Item::text(" \r\n\t").is_none());
    }

    /// The server comes and goes, and really lets go of its port.
    #[test]
    fn server_stops() {
        let shared = Arc::new(Shared::new(None, None));
        for _ in 0..3 {
            shared.set_running(true).unwrap();
            let port = shared.port.load(Ordering::Relaxed);
            assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok());
            shared.set_running(false).unwrap();
            assert!(!shared.running());
            thread::sleep(Duration::from_millis(300));
            assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        }
    }
}
