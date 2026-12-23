//! The window: the QR while waiting, live progress while files move, and the list of files
//! (drop or paste more onto the window, or take some off). The Receive tab is the same thing
//! for files coming from the phone.

use crate::theme::{self, ACCENT, BG, CARD, CARD_HOVER, GREEN, LINE, MUTED, ORANGE, TEXT, icon};
use crate::receive::{Incoming, State};
use crate::update::{self, Check};
use crate::{
    CLOSE_AFTER_DONE, FileState, IDLE_TIMEOUT, Item, Qr, SHORTCUT_NAME, Shared, app_icon, check, convert, devices, direct, error_box,
    history, human, outbox, paste, percent_encode, receive, settings, thumb, tray,
};
use eframe::egui::{self, Color32, RichText};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::platform::windows::EventLoopBuilderExtWindows;

/// The progress view stays this long after the last byte, to bridge gaps between files.
const GRACE: Duration = Duration::from_secs(8);
/// No byte for this long in the middle of a file means something is wrong.
const QUIET: Duration = Duration::from_secs(4);
/// The view stays longer when a file to the phone stopped halfway, to show that.
const STOPPED_GRACE: Duration = Duration::from_secs(45);
/// How long the server waits for the phone to come back with the rest of a file.
const COME_BACK: Duration = Duration::from_secs(15 * 60);
/// Height of the QR / progress area, so the file list does not jump around.
const STAGE: f32 = 290.0;
const ROW: f32 = 54.0;

/// Files sent before, once they have been looked up.
type Recent = Arc<Mutex<Option<Vec<Arc<Item>>>>>;
type FileRow = (usize, Arc<Item>, FileState);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// QR runs the "Save from PC" shortcut, which saves straight into Photos.
    Photos,
    /// QR opens the download page in Safari.
    Browser,
    /// QR downloads the "Save from PC" shortcut itself, to add it on the iPhone (once).
    GetShortcut,
    /// QR opens the page that sends files from the phone to this PC.
    Receive,
    /// QR connects the iPhone, so that it can send without a QR from then on.
    Pair,
    /// QR opens the page that measures the connection.
    Check,
}

impl Mode {
    /// The Receive tab.
    fn incoming(self) -> bool {
        matches!(self, Mode::Receive | Mode::Pair | Mode::Check)
    }
}

/// Which list a row and its preview belong to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum List {
    Sending,
    Incoming,
    Recent,
}

#[derive(Clone, Copy, PartialEq)]
enum Net {
    /// Home network address: fastest, iPhone must be on the same Wi-Fi.
    Wifi,
    /// Tailscale address: works from any network while Tailscale is on.
    Anywhere,
}

/// What the progress ring says; a change starts its animation.
#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Moving,
    Done,
    Problem,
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

pub fn run(shared: Arc<Shared>, receive: bool) {
    let app = App::new(shared, receive);
    let mut options = theme::native_options(
        egui::ViewportBuilder::default()
            .with_title("Send to iPhone")
            .with_inner_size([360.0, 690.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_drag_and_drop(true)
            .with_icon(app_icon())
            .with_always_on_top(),
    );
    options.event_loop_builder = Some(Box::new(|builder| {
        builder.with_msg_hook(paste::watch);
    }));
    let _ = eframe::run_native(
        "Send to iPhone",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    );
}

struct App {
    shared: Arc<Shared>,
    mode: Mode,
    net: Net,
    /// The user picked the tab, so adding files does not change it.
    picked: bool,
    /// How many files were on the list when the tab was last chosen for them.
    checked: usize,
    qr: Qr,
    qr_for: String,
    started: Instant,
    finished_at: Option<Instant>,
    /// What the ring shows, and since when.
    outcome: (Outcome, Instant),
    /// "Show QR again" was clicked during a transfer.
    force_qr: bool,
    /// (time, bytes sent) over the last few seconds.
    samples: VecDeque<(Instant, u64)>,
    thumbs: HashMap<(List, usize), egui::TextureHandle>,
    /// The text being written in the "Text or link" box, while it is open.
    typing: Option<String>,
    tray_on: bool,
    /// A folder chosen in the dialog for received files.
    picked_folder: Arc<Mutex<Option<PathBuf>>>,
    /// The port of the lasting addresses, while sending without a QR is on.
    direct: Option<u16>,
    /// The key in the connecting QR.
    invite: String,
    /// Devices and files left for them, as last read, and when that was.
    connected: (Vec<devices::Device>, Vec<PathBuf>, Instant),
    /// Something that was just done, said once the list is empty.
    notice: Option<String>,
    recent: Recent,
    /// The recent files are shown instead of the list.
    show_recent: bool,
    /// The text from the phone that was just copied.
    copied: Option<(usize, Instant)>,
    update: Arc<Mutex<Check>>,
}

/// What this frame draws.
struct Snapshot {
    files: Vec<FileRow>,
    phone_seen: bool,
    via_shortcut: bool,
    last_byte: Option<Instant>,
}

impl Snapshot {
    /// The files this transfer is about: the shortcut only takes photos and videos.
    fn targets(&self) -> impl Iterator<Item = &FileRow> {
        self.files.iter().filter(|(_, it, _)| !self.via_shortcut || it.photos_ok())
    }

    fn half_sent(&self) -> bool {
        self.targets().any(|(_, _, f)| !f.done && f.sent > 0)
    }
}

impl App {
    fn new(shared: Arc<Shared>, receive: bool) -> Self {
        // Use the saved choice when that network is available, else whichever one is.
        let net = match load_net() {
            Net::Anywhere if shared.tailscale.is_some() => Net::Anywhere,
            _ if shared.lan.is_some() => Net::Wifi,
            _ => Net::Anywhere,
        };
        let mut app = Self {
            qr: Qr::new(""),
            qr_for: String::new(),
            mode: Mode::Receive,
            picked: receive,
            checked: 0,
            net,
            shared,
            started: Instant::now(),
            finished_at: None,
            outcome: (Outcome::Moving, Instant::now()),
            force_qr: false,
            samples: VecDeque::new(),
            thumbs: HashMap::new(),
            typing: None,
            tray_on: tray::enabled(),
            picked_folder: Arc::default(),
            direct: direct::port().filter(|_| tray::enabled()),
            invite: String::new(),
            connected: (devices::all(), outbox::list(), Instant::now()),
            notice: None,
            recent: load_recent(),
            show_recent: false,
            copied: None,
            update: Arc::new(Mutex::new(Check::Idle)),
        };
        if !receive {
            app.show_sending();
        }
        // Quiet check: only says something when a newer version exists.
        update::check(app.update.clone(), true);
        app
    }

    /// After something was added: the tab that can send it.
    fn show_sending(&mut self) {
        let files = self.shared.live();
        let chosen = self.picked && !self.mode.incoming();
        if let Some(mode) = tab_for(&files, self.checked, chosen) {
            self.set_mode(mode);
            self.picked = false;
        }
        self.checked = files.last().map_or(self.checked, |(id, ..)| id + 1);
    }

    fn set_mode(&mut self, mode: Mode) {
        if self.mode.incoming() != mode.incoming() {
            self.samples.clear(); // They count the other direction.
        }
        if (self.mode == Mode::Check) != (mode == Mode::Check) {
            match mode {
                Mode::Check => check::begin(&self.shared),
                _ => *self.shared.check.lock().unwrap() = None,
            }
        }
        self.mode = mode;
    }

    fn add(&mut self, paths: Vec<PathBuf>) {
        self.shared.add(paths);
        self.show_sending();
    }

    fn add_text(&mut self, text: &str) {
        self.shared.add_text(text);
        self.show_sending();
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

    fn receive_url(&self) -> String {
        format!("{}/r", self.shared.base(self.ip()))
    }

    /// The page that connects an iPhone, on the server of the icon next to the clock.
    fn pair_url(&self) -> Option<String> {
        self.direct.map(|port| format!("http://{}:{port}/{}/pair", self.ip(), self.invite))
    }

    fn qr_text(&self, files: &[FileRow]) -> String {
        match self.mode {
            Mode::Pair => self.pair_url().unwrap_or_default(),
            Mode::Receive => self.receive_url(),
            Mode::Check => format!("{}/test", self.shared.base(self.ip())),
            // A single link needs no page: the scan opens it.
            Mode::Browser if let [(id, item, _)] = files && item.link.is_some() => {
                format!("{}/go/{id}", self.shared.base(self.ip()))
            }
            Mode::Browser => self.page_url(),
            Mode::GetShortcut => format!("{}/shortcut", self.shared.base(self.ip())),
            Mode::Photos => format!(
                "shortcuts://run-shortcut?name={}&input=text&text={}",
                percent_encode(SHORTCUT_NAME),
                percent_encode(&format!("{}/list", self.shared.base(self.ip())))
            ),
        }
    }

    /// Bytes per second over the recent samples.
    fn speed(&mut self, sent: u64) -> f64 {
        let now = Instant::now();
        self.samples.push_back((now, sent));
        while self.samples.front().is_some_and(|(t, _)| now - *t > Duration::from_secs(3)) {
            self.samples.pop_front();
        }
        let (t0, b0) = self.samples[0];
        let secs = (now - t0).as_secs_f64();
        if secs < 0.3 { 0.0 } else { sent.saturating_sub(b0) as f64 / secs }
    }

    /// Photos | Browser | Receive
    fn mode_switch(&mut self, ui: &mut egui::Ui, has_photos: bool) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 42.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 14.0, CARD);
        let part = (rect.width() - 8.0) / 3.0;
        let choices = [
            (Mode::Photos, icon::PHOTO, "Photos", has_photos),
            (Mode::Browser, icon::GLOBE, "Browser", true),
            (Mode::Receive, icon::RECEIVE, "Receive", true),
        ];
        for (i, (mode, glyph, label, enabled)) in choices.into_iter().enumerate() {
            let min = rect.min + egui::vec2(4.0 + part * i as f32, 4.0);
            let r = egui::Rect::from_min_size(min, egui::vec2(part, 34.0));
            let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
            let response = ui.interact(r, ui.scope_id().with(label), sense);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
            let on = self.mode == mode
                || (mode == Mode::Photos && self.mode == Mode::GetShortcut)
                || (mode == Mode::Receive && self.mode.incoming());
            if on {
                ui.painter().rect_filled(r, 11.0, ACCENT);
            } else if enabled && response.hovered() {
                ui.painter().rect_filled(r, 11.0, CARD_HOVER);
            }
            let color = if on {
                Color32::WHITE
            } else if enabled {
                MUTED
            } else {
                LINE
            };
            centred_icon_text(ui, r, (glyph, 14.0), (label, theme::bold(14.0)), color);
            if response.clicked() {
                self.set_mode(mode);
                self.picked = true;
                self.typing = None;
                self.show_recent = false;
                self.force_qr = true;
            }
        }
    }

    fn qr_stage(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let text = self.qr_text(&snap.files);
        if self.qr_for != text {
            self.qr = Qr::new(&text);
            self.qr_for = text;
        }
        ui.add_space(14.0);
        self.qr.draw(ui, 196.0);
        ui.add_space(10.0);
        let making = snap.files.iter().any(|(_, _, f)| f.making.is_some());
        let (title, under) = match self.mode {
            Mode::Photos | Mode::Browser if making => ("Making the video smaller…", "Scan once it is ready"),
            Mode::Pair if self.connected.0.iter().any(|d| d.key == self.invite) => {
                ("Connected", "Finish the steps on the iPhone")
            }
            Mode::Pair => ("Scan to connect an iPhone", "Once per iPhone or iPad · the PC has to be on"),
            Mode::Check => ("Scan to check the connection", "Measures the speed, about 10 seconds"),
            Mode::GetShortcut => ("Add the shortcut, once", "Scan, open the file, tap Add Shortcut"),
            Mode::Photos | Mode::Browser if self.shared.progress.lock().unwrap().group => {
                ("Everyone can scan this", "The window stays open until you close it")
            }
            Mode::Photos if snap.phone_seen => ("iPhone connected", "Scan again if nothing starts"),
            Mode::Photos => ("Scan with your iPhone", "Saves straight to Photos"),
            Mode::Browser => match &snap.files[..] {
                [(_, item, _)] if item.link.is_some() => ("Scan with your iPhone", "Opens the link right away"),
                [(_, item, _)] if item.text.is_some() => ("Scan with your iPhone", "Shows the text, ready to copy"),
                files if files.iter().any(|(_, it, _)| it.too_big()) => {
                    ("Scan with your iPhone", "Opens in Safari: over 1 GB is too big for Photos")
                }
                _ => ("Scan with your iPhone", "Opens a download page in Safari"),
            },
            Mode::Receive if snap.phone_seen => ("iPhone connected", "Choose photos or files on the iPhone"),
            Mode::Receive => ("Scan to send to this PC", "Photos, files or text, in Safari"),
        };
        ui.label(RichText::new(title).font(theme::bold(17.0)).color(TEXT));
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(under).color(MUTED).small());
        match self.mode {
            Mode::Photos => {
                self.sending_links(ui, snap);
            }
            Mode::GetShortcut => {
                if ui.link(RichText::new("Back to sending").small()).clicked() {
                    self.set_mode(Mode::Photos);
                }
            }
            Mode::Receive => {
                if ui.link(RichText::new("Send without a QR next time").small()).clicked() {
                    self.show_pairing();
                }
            }
            Mode::Pair => self.pair_links(ui),
            Mode::Browser => self.sending_links(ui, snap),
            Mode::Check => {
                if ui.link(RichText::new("Back").small()).clicked() {
                    self.set_mode(Mode::Receive);
                }
            }
        }
    }

    /// "Get the shortcut · Several people · Leave for later", centred as one line.
    fn sending_links(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let group = self.shared.progress.lock().unwrap().group;
        let can_leave = !group
            && self.direct.is_some()
            && settings_on(ui, settings::OUTBOX)
            && snap.files.iter().any(|(_, it, f)| it.text.is_none() && f.making.is_none());
        let mut links = Vec::new();
        if self.mode == Mode::Photos {
            links.push("Get the shortcut");
        }
        links.push(if group { "One person only" } else { "Several people" });
        if can_leave {
            links.push("Leave for later");
        }
        match link_row(ui, &links).map(|i| links[i]) {
            Some("Get the shortcut") => self.set_mode(Mode::GetShortcut),
            Some("Leave for later") => self.leave(snap),
            Some(_) => self.shared.progress.lock().unwrap().set_group(!group),
            None => {}
        }
    }

    /// Puts the files where a connected phone finds them later, without a QR.
    fn leave(&mut self, snap: &Snapshot) {
        let files: Vec<&FileRow> = snap.files.iter().filter(|(_, it, f)| it.text.is_none() && f.making.is_none()).collect();
        if let Err(e) = outbox::put(files.iter().map(|(_, it, _)| it.path.clone()).collect()) {
            return error_box(&format!("Could not leave the files: {e}"));
        }
        for (id, ..) in &files {
            self.shared.remove(*id);
        }
        let n = files.len();
        self.notice = Some(if n == 1 { "1 file is waiting for the iPhone".into() } else { format!("{n} files are waiting for the iPhone") });
        self.look_again();
    }

    /// Reads who is connected and what is left for them.
    fn look_again(&mut self) {
        self.connected = (devices::all(), outbox::list(), Instant::now());
    }

    fn show_pairing(&mut self) {
        self.direct = direct::port().filter(|_| tray::enabled());
        self.new_invite();
        self.set_mode(Mode::Pair);
        self.picked = true;
        self.typing = None;
        self.force_qr = true;
    }

    fn new_invite(&mut self) {
        match devices::invite() {
            Ok(key) => self.invite = key,
            Err(e) => error_box(&format!("Could not make an address: {e}")),
        }
        self.look_again();
    }

    /// Runs a change to direct.rs and takes over what came of it.
    fn change_direct(&mut self, change: impl FnOnce() -> std::io::Result<()>) {
        if let Err(e) = change() {
            error_box(&format!("Could not change this: {e}"));
        }
        self.tray_on = tray::enabled();
        self.direct = direct::port().filter(|_| tray::enabled());
        self.new_invite();
    }

    /// "Back · Turn off · Disconnect all", centred as one line.
    fn pair_links(&mut self, ui: &mut egui::Ui) {
        let width = if self.connected.0.is_empty() { 88.0 } else { 172.0 };
        ui.allocate_ui_with_layout(egui::vec2(width, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if ui.link(RichText::new("Back").small()).clicked() {
                self.set_mode(Mode::Receive);
            }
            if ui.link(RichText::new("Turn off").small()).clicked() {
                self.change_direct(direct::turn_off);
            }
            if self.connected.0.iter().any(|d| d.key == self.invite) {
                if ui.link(RichText::new("Add another").small()).clicked() {
                    self.new_invite();
                }
            } else if !self.connected.0.is_empty() {
                let forget = ui.link(RichText::new("Disconnect all").small());
                if forget.on_hover_text("Their addresses stop working.").clicked() {
                    self.change_direct(devices::forget_all);
                }
            }
        });
    }

    /// What sending without a QR means, before it is turned on.
    fn pair_offer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(40.0);
        ui.label(RichText::new(icon::LINK).font(theme::icons(34.0)).color(ACCENT));
        ui.add_space(14.0);
        ui.label(RichText::new("Send without a QR").font(theme::bold(17.0)).color(TEXT));
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        for line in [
            "Connect an iPhone once, then send from its",
            "share menu or Home Screen at any time.",
            "The icon next to the clock keeps listening",
            "for connected iPhones, also after a restart.",
        ] {
            ui.label(RichText::new(line).color(MUTED).small());
        }
        ui.add_space(14.0);
        let button = egui::Button::new(RichText::new("Turn on").color(Color32::WHITE)).fill(ACCENT);
        if ui.add_sized([160.0, 34.0], button).clicked() {
            self.change_direct(direct::turn_on);
        }
        ui.add_space(6.0);
        if ui.link(RichText::new("Back").small()).clicked() {
            self.set_mode(Mode::Receive);
        }
    }

    fn progress_stage(&mut self, ui: &mut egui::Ui, snap: &Snapshot, speed: f64) {
        let (mut total, mut sent) = (0u64, 0u64);
        for (_, it, f) in snap.targets() {
            total += it.size;
            sent += if f.done { it.size } else { f.sent.min(it.size) };
        }
        // Files the shortcut does not take are still waiting after the others arrive.
        let waiting = snap.files.iter().filter(|(_, _, f)| !f.done).count();
        let (outcome, title) = if snap.targets().all(|(_, _, f)| f.done) {
            let title = if waiting > 0 {
                format!("Sent · {waiting} item(s) still on the PC")
            } else {
                "Everything is on the iPhone".to_string()
            };
            (Outcome::Done, Some(title))
        } else if snap.half_sent() && quiet(snap.last_byte) {
            // Safari can carry on by itself, the shortcut starts that file over.
            let what = if snap.via_shortcut { "Stopped · scan again" } else { "Paused · resume it in Safari's downloads" };
            (Outcome::Problem, Some(what.to_string()))
        } else {
            (Outcome::Moving, None)
        };
        self.ring_stage(ui, outcome, (sent, total), speed, title);
    }

    /// The same for files coming in: the ones picked together on the phone.
    fn receive_stage(&mut self, ui: &mut egui::Ui, files: &[Incoming], phone_left: u64, last: Option<Instant>, speed: f64) {
        let is_text = |f: &Incoming| f.item.as_ref().is_some_and(|it| it.text.is_some());
        // A text that comes in between does not hide the files on their way.
        let current = files.iter().rev().find(|f| f.state == State::Moving).or(files.last());
        let Some(batch) = current.map(|f| &f.batch) else { return };
        let all = || files.iter().filter(|f| f.batch == *batch);
        let these = || all().filter(|f| f.state != State::Failed);
        let total = these().map(|f| f.size).sum::<u64>() + phone_left;
        let got = these().map(|f| f.got).sum::<u64>();
        let failed = all().count() - these().count();
        let finished = phone_left == 0 && these().all(|f| f.state == State::Done);
        let (outcome, title) = if finished && failed > 0 {
            (Outcome::Problem, Some(format!("{failed} file(s) could not be saved")))
        } else if finished {
            let title = match these().count() {
                1 if these().all(is_text) => "Text received".to_string(),
                1 => "Saved on this PC".to_string(),
                n => format!("{n} files saved on this PC"),
            };
            (Outcome::Done, Some(title))
        } else if quiet(last) {
            (Outcome::Problem, Some("Paused · waiting for the iPhone".to_string()))
        } else {
            (Outcome::Moving, None)
        };
        self.ring_stage(ui, outcome, (got, total), speed, title);
    }

    fn ring_stage(
        &mut self,
        ui: &mut egui::Ui,
        outcome: Outcome,
        (moved, total): (u64, u64),
        speed: f64,
        title: Option<String>,
    ) {
        if self.outcome.0 != outcome {
            self.outcome = (outcome, Instant::now());
        }
        // Seconds into the animation of this outcome.
        let t = self.outcome.1.elapsed().as_secs_f32();
        let done = outcome == Outcome::Done;
        let part = if total == 0 || done { 1.0 } else { moved as f32 / total as f32 };

        ui.add_space(18.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(172.0, 172.0), egui::Sense::hover());
        let painter = ui.painter();
        let (mut centre, radius, width) = (rect.center(), 78.0, 10.0);
        let color = match outcome {
            Outcome::Moving => ACCENT,
            Outcome::Done => ACCENT.lerp_to_gamma(GREEN, (t / 0.25).min(1.0)),
            Outcome::Problem => ACCENT.lerp_to_gamma(ORANGE, (t / 0.25).min(1.0)),
        };
        match outcome {
            Outcome::Moving => {}
            Outcome::Done => {
                burst(painter, centre, radius, t);
                ui.ctx().request_repaint_after(frame_time(t < 1.2));
            }
            Outcome::Problem => {
                // A shake of the head, then a slow pulse for as long as it lasts.
                centre.x += 9.0 * (t * 32.0).sin() * (-t * 5.0).exp();
                ripple(painter, centre, radius, (t % 1.8) / 1.2, ORANGE);
                ui.ctx().request_repaint_after(frame_time(true));
            }
        }
        // The track and the filled part are drawn by the same code, so they line up exactly.
        ring(painter, centre, radius, width, 1.0, LINE);
        ring(painter, centre, radius, width, part, color);
        match outcome {
            Outcome::Done => {
                let at = centre - egui::vec2(0.0, 14.0);
                let mark = [at + egui::vec2(-19.0, 1.0), at + egui::vec2(-6.0, 14.0), at + egui::vec2(20.0, -13.0)];
                stroke_along(painter, &mark, ease_out((t - 0.12) / 0.4), 5.5, GREEN);
                let word = TEXT.gamma_multiply(((t - 0.35) / 0.25).clamp(0.0, 1.0));
                let at = centre + egui::vec2(0.0, 30.0);
                painter.text(at, egui::Align2::CENTER_CENTER, "Done", theme::bold(18.0), word);
            }
            Outcome::Problem => {
                let at = centre - egui::vec2(0.0, 14.0);
                let bar = [at - egui::vec2(0.0, 19.0), at + egui::vec2(0.0, 5.0)];
                stroke_along(painter, &bar, ease_out(t / 0.25), 6.0, ORANGE);
                if t > 0.2 {
                    painter.circle_filled(at + egui::vec2(0.0, 17.0), 3.8, ORANGE);
                }
                let text = format!("{}%", (part * 100.0) as u32);
                painter.text(centre + egui::vec2(0.0, 32.0), egui::Align2::CENTER_CENTER, text, theme::bold(18.0), TEXT);
            }
            Outcome::Moving => {
                painter.text(
                    centre - egui::vec2(0.0, 8.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}%", (part * 100.0) as u32),
                    theme::bold(40.0),
                    TEXT,
                );
                painter.text(
                    centre + egui::vec2(0.0, 27.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}/s", human(speed as u64)),
                    theme::regular(13.0),
                    MUTED,
                );
            }
        }
        ui.add_space(12.0);
        let title = title.unwrap_or_else(|| {
            if speed > 1.0 {
                time_left(total.saturating_sub(moved) as f64 / speed)
            } else {
                "Waiting for the iPhone…".to_string()
            }
        });
        let color = if outcome == Outcome::Problem { ORANGE } else { TEXT };
        ui.label(RichText::new(title).font(theme::bold(15.0)).color(color));
        ui.spacing_mut().item_spacing.y = 2.0;
        let under = format!("{} of {}", human(moved), human(total));
        ui.label(RichText::new(under).color(MUTED).small());
        if !done && ui.link(RichText::new("Show QR again").small()).clicked() {
            self.force_qr = true;
        }
    }

    /// Nothing on the list yet.
    fn empty_stage(&self, ui: &mut egui::Ui) {
        ui.add_space(82.0);
        ui.label(RichText::new(icon::ADD).font(theme::icons(40.0)).color(LINE));
        ui.add_space(18.0);
        if let Some(notice) = &self.notice {
            ui.label(RichText::new(notice).font(theme::bold(17.0)).color(GREEN));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new("Take them from the page on its Home Screen").color(MUTED).small());
            return;
        }
        ui.label(RichText::new("Nothing to send yet").font(theme::bold(17.0)).color(TEXT));
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new("Drop files here, or press Ctrl+V to paste").color(MUTED).small());
        ui.label(RichText::new("files, a screenshot, text or a link").color(MUTED).small());
    }

    /// The box to write a text or link in.
    fn text_stage(&mut self, ui: &mut egui::Ui) {
        let Some(text) = &mut self.typing else { return };
        ui.add_space(16.0);
        ui.label(RichText::new("Text or link").font(theme::bold(17.0)).color(TEXT));
        ui.add_space(10.0);
        let size = egui::vec2(ui.available_width() - 32.0, 176.0);
        let mut close = false;
        // The border is around the scrolled part, not in it, so that it is never cut off.
        let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(area, 12.0, BG);
        let inner = area.shrink2(egui::vec2(12.0, 10.0));
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        let scroll = egui::ScrollArea::vertical().max_height(inner.height()).min_scrolled_height(inner.height());
        let focused = scroll
            .show(&mut inside, |ui| {
                let mut layouter = by_direction;
                let edit = egui::TextEdit::multiline(text)
                    .desired_width(inner.width())
                    .desired_rows(1)
                    .min_size(inner.size())
                    .hint_text("Write or paste here")
                    .layouter(&mut layouter)
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO);
                let response = ui.add(edit);
                if !response.has_focus() && ui.memory(|m| m.focused().is_none()) {
                    response.request_focus();
                }
                response.has_focus()
            })
            .inner;
        let border = egui::Stroke::new(1.0, if focused { ACCENT } else { LINE });
        ui.painter().rect_stroke(area, 12.0, border, egui::StrokeKind::Inside);
        ui.add_space(12.0);
        let ready = !text.trim().is_empty();
        let mut add = ready && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let (row, _) = ui.allocate_exact_size(egui::vec2(size.x, 34.0), egui::Sense::hover());
        let half = egui::vec2((size.x - 8.0) / 2.0, row.height());
        let left = egui::Rect::from_min_size(row.min, half);
        let right = egui::Rect::from_min_size(egui::pos2(row.right() - half.x, row.top()), half);
        close |= ui.put(left, egui::Button::new("Cancel")).clicked();
        let fill = if ready { ACCENT } else { CARD_HOVER };
        let button = egui::Button::new(RichText::new("Add").color(if ready { Color32::WHITE } else { MUTED })).fill(fill);
        add |= ui.put(right, button).clicked() && ready;
        close |= ui.input(|i| i.key_pressed(egui::Key::Escape));
        if add {
            let text = self.typing.take().unwrap_or_default();
            self.add_text(&text);
        } else if close {
            self.typing = None;
        }
    }

    /// One file: preview, name, progress and a remove button.
    fn file_row(&mut self, ui: &mut egui::Ui, (id, item, state): &FileRow) {
        let row = self.row_base(ui, (List::Sending, *id), Some(item));
        let end = row_end(row);
        let mut text_end = end;
        // Right end: tick, percent or remove.
        if state.done {
            tick(ui, end);
        } else if state.sent > 0 {
            percent(ui, end, state.sent, item.size);
        } else {
            let response = ui.interact(end, ui.scope_id().with(("remove", id)), egui::Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Remove from the list"));
            if response.hovered() {
                ui.painter().circle_filled(end.center(), 13.0, CARD_HOVER);
            }
            let color = if response.hovered() { ORANGE } else { MUTED };
            ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, icon::CLOSE, theme::icons(10.0), color);
            if response.on_hover_text("Remove from the list").clicked() {
                self.shared.remove(*id);
            }
            if state.making.is_none() && convert::can_shrink(item) {
                text_end = end.translate(egui::vec2(-32.0, 0.0));
                if small_button(ui, text_end, ("smaller", *id), icon::SMALLER, "Make this video smaller before sending") {
                    convert::shrink(&self.shared, *id);
                }
            }
        }

        let (mut under, mut color) = (about(item), MUTED);
        let mut part = if state.done { 0.0 } else { state.sent as f32 / item.size.max(1) as f32 };
        if let Some((_, size)) = &item.was {
            under = format!("{under} · was {}", human(*size));
        }
        if let Some(note) = state.note {
            (under, color) = (format!("{under} · {note}"), ORANGE);
        }
        if let Some(made) = state.making {
            under = format!("Making it smaller · {}%", (made * 100.0) as u32);
            part = made.max(0.01);
        }
        row_text(ui, row, text_end, &item.name, &under, color, part);
    }

    /// The card of a row with the preview in it.
    fn row_base(&mut self, ui: &mut egui::Ui, key: (List, usize), item: Option<&Arc<Item>>) -> egui::Rect {
        if !self.thumbs.contains_key(&key)
            && let Some(Some(image)) = item.and_then(|it| it.thumb.get())
        {
            let texture = ui.ctx().load_texture(format!("thumb{key:?}"), image.clone(), egui::TextureOptions::LINEAR);
            self.thumbs.insert(key, texture);
        }
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
        ui.painter().rect_filled(row, 12.0, CARD);

        let thumb = row_thumb(row);
        ui.painter().rect_filled(thumb, 9.0, CARD_HOVER);
        if let Some(texture) = self.thumbs.get(&key) {
            // Crop to a square around the middle.
            let size = texture.resolution_vec2();
            let side = size.x.min(size.y);
            let cut = egui::vec2((1.0 - side / size.x) / 2.0, (1.0 - side / size.y) / 2.0);
            let uv = egui::Rect::from_min_max(cut.to_pos2(), (egui::vec2(1.0, 1.0) - cut).to_pos2());
            egui::Image::new((texture.id(), thumb.size())).uv(uv).corner_radius(9).paint_at(ui, thumb);
        } else {
            let glyph = match item {
                Some(it) if it.link.is_some() => icon::LINK,
                Some(it) if it.text.is_some() => icon::TEXT,
                Some(_) => "",
                None => icon::FILE,
            };
            ui.painter().text(thumb.center(), egui::Align2::CENTER_CENTER, glyph, theme::icons(16.0), MUTED);
        }
        row
    }

    /// One file from the phone. A click on a saved one shows it in its folder.
    fn incoming_row(&mut self, ui: &mut egui::Ui, id: usize, file: &Incoming) {
        let row = self.row_base(ui, (List::Incoming, id), file.item.as_ref());
        if let Some(item) = file.item.as_ref().filter(|it| it.text.is_some()) {
            return self.incoming_text(ui, row, id, item);
        }
        let end = row_end(row);
        let (under, color, part) = match file.state {
            State::Done if file.same => (format!("{} · was on this PC already", human(file.size)), MUTED, 0.0),
            State::Done => (human(file.size), MUTED, 0.0),
            State::Failed => ("Could not be saved".to_string(), ORANGE, 0.0),
            State::Moving => (
                format!("{} of {}", human(file.got), human(file.size)),
                MUTED,
                file.got as f32 / file.size.max(1) as f32,
            ),
        };
        match file.state {
            State::Done => tick(ui, end),
            State::Moving => percent(ui, end, file.got, file.size),
            State::Failed => {
                ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, icon::CLOSE, theme::icons(10.0), ORANGE);
            }
        }
        row_text(ui, row, end, &file.name, &under, color, part);
        if let Some(item) = &file.item {
            let response = ui.interact(row, ui.scope_id().with(("saved", id)), egui::Sense::click());
            let label = format!("Show {} in its folder", file.name);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Show in folder").clicked() {
                receive::show_in_explorer(Some(&item.path));
            }
        }
    }

    /// A text or link from the phone: a click copies it, and a link can be opened.
    fn incoming_text(&mut self, ui: &mut egui::Ui, row: egui::Rect, id: usize, item: &Item) {
        let end = row_end(row);
        let response = ui.interact(row, ui.scope_id().with(("text", id)), egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Copy the text"));
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Copy").clicked() {
            ui.ctx().copy_text(item.text.clone().unwrap_or_default());
            self.copied = Some((id, Instant::now()));
        }
        let copied = self.copied.is_some_and(|(i, t)| i == id && t.elapsed() < Duration::from_secs(2));
        if copied {
            tick(ui, end);
        } else {
            ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, icon::COPY, theme::icons(14.0), ACCENT);
        }
        let mut text_end = end;
        if let Some(link) = &item.link {
            text_end = end.translate(egui::vec2(-32.0, 0.0));
            if small_button(ui, text_end, ("open", id), icon::GLOBE, "Open in the browser") {
                open_link(link);
            }
        }
        let under = if copied { "Copied".to_string() } else { format!("{} · click to copy", about(item)) };
        row_text(ui, row, text_end, &item.name, &under, MUTED, 0.0);
    }

    /// A file that was sent before; a click puts it on the list again.
    fn recent_row(&mut self, ui: &mut egui::Ui, id: usize, item: &Arc<Item>) {
        let row = self.row_base(ui, (List::Recent, id), Some(item));
        let end = row_end(row);
        let response = ui.interact(row, ui.scope_id().with(("recent", id)), egui::Sense::click());
        let label = format!("Send {} again", item.name);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let color = if response.hovered() { ACCENT } else { MUTED };
        ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, icon::ADD, theme::icons(13.0), color);
        row_text(ui, row, end, &item.name, &about(item), MUTED, 0.0);
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Send again").clicked() {
            // Sent in this window already: that row makes way for a new one.
            for (id, it, f) in self.shared.live() {
                if it.path == item.path && f.done {
                    self.shared.remove(id);
                }
            }
            self.show_recent = false;
            self.add(vec![item.path.clone()]);
        }
    }

    /// A row with an icon instead of a preview, and a cross at the end. True: the cross was clicked.
    fn plain_row(&mut self, ui: &mut egui::Ui, id: (&str, usize), glyph: &str, name: &str, under: &str, remove: &str) -> bool {
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
        ui.painter().rect_filled(row, 12.0, CARD);
        ui.painter().rect_filled(row_thumb(row), 9.0, CARD_HOVER);
        ui.painter().text(row_thumb(row).center(), egui::Align2::CENTER_CENTER, glyph, theme::icons(16.0), MUTED);
        row_text(ui, row, row_end(row), name, under, MUTED, 0.0);
        small_button(ui, row_end(row), id, icon::CLOSE, remove)
    }

    /// Who is connected, and the files left for them.
    fn connected_rows(&mut self, ui: &mut egui::Ui) {
        let (devices, files, _) = self.connected.clone();
        for (i, device) in devices.iter().enumerate() {
            let remove = format!("Disconnect {}", device.name);
            if self.plain_row(ui, ("device", i), icon::PHONE, &device.name, "Connected · can send at any time", &remove) {
                self.change_direct(|| devices::forget(&device.key));
            }
        }
        for (i, file) in files.iter().enumerate() {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            if self.plain_row(ui, ("left", i), icon::FILE, &name, "Waiting for the iPhone", "Take it back") {
                let _ = outbox::remove(file);
                self.look_again();
            }
        }
    }

    /// One of several people the files go to.
    fn person_row(&mut self, ui: &mut egui::Ui, id: usize, person: &Person) {
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
        ui.painter().rect_filled(row, 12.0, CARD);
        ui.painter().rect_filled(row_thumb(row), 9.0, CARD_HOVER);
        ui.painter().text(row_thumb(row).center(), egui::Align2::CENTER_CENTER, icon::PHONE, theme::icons(16.0), MUTED);
        let end = row_end(row);
        let part = person.moved as f32 / person.total.max(1) as f32;
        if person.done == person.files {
            tick(ui, end);
        } else {
            percent(ui, end, person.moved, person.total);
        }
        let under = format!("{} of {} · {}", person.done, person.files, person.ip);
        row_text(ui, row, end, &person.name, &under, MUTED, if person.done == person.files { 0.0 } else { part });
        let label = format!("{} has {} of {}", person.name, person.done, person.files);
        let response = ui.interact(row, ui.scope_id().with(("person", id)), egui::Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    }

    /// The several people, and how far each is.
    fn people(&self, snap: &Snapshot) -> Vec<Person> {
        let p = self.shared.progress.lock().unwrap();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        p.people
            .iter()
            .map(|one| {
                let n = seen.entry(one.kind).or_default();
                *n += 1;
                let mut row = Person { name: format!("{} {n}", one.kind), ip: one.ip, done: 0, files: 0, moved: 0, total: 0 };
                for (id, item, _) in snap.files.iter().filter(|(_, _, f)| f.making.is_none()) {
                    let f = one.files.get(*id).copied().unwrap_or_default();
                    row.files += 1;
                    row.done += f.done as usize;
                    row.total += item.size;
                    row.moved += if f.done { item.size } else { f.sent.min(item.size) };
                }
                row
            })
            .collect()
    }

    /// What the connection check found.
    fn check_stage(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(report) = self.shared.check.lock().unwrap().clone() else { return false };
        let (title, color, lines): (&str, Color32, Vec<String>) = match report.phone {
            check::Phone::Waiting => return false,
            check::Phone::Measuring => ("Measuring…", TEXT, vec!["Keep the page open on the iPhone".into()]),
            check::Phone::Lost => ("The connection was lost", ORANGE, vec!["The iPhone stopped answering during the check".into()]),
            check::Phone::Measured { down, up, ping, verdict } => {
                let fine = verdict == check::Verdict::Fine;
                let speed = |mbps: f64| format!("{mbps:.0} Mbps ({}/s)", human((mbps * 125_000.0) as u64));
                let mut lines = vec![
                    format!("To the iPhone: {}", speed(down)),
                    format!("From the iPhone: {}", speed(up)),
                    format!("Response time: {ping:.0} ms"),
                ];
                if let Some(link) = report.link.filter(|_| self.net == Net::Wifi) {
                    lines.push(format!("This PC: {}, {} Mbps", if link.wifi { "Wi-Fi" } else { "cable" }, link.mbps));
                }
                lines.push(verdict.english().into());
                (if fine { "The connection is good" } else { "The connection is slow" }, if fine { GREEN } else { ORANGE }, lines)
            }
        };
        ui.add_space(38.0);
        ui.label(RichText::new(icon::WIFI).font(theme::icons(34.0)).color(if color == TEXT { ACCENT } else { color }));
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(theme::bold(17.0)).color(color));
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        for line in lines {
            ui.allocate_ui(egui::vec2(ui.available_width() - 40.0, 0.0), |ui| {
                ui.vertical_centered(|ui| ui.label(RichText::new(line).color(MUTED).small()));
            });
        }
        ui.add_space(10.0);
        match link_row(ui, &["Back", "Check again"]) {
            Some(0) => self.set_mode(Mode::Receive),
            Some(_) => check::begin(&self.shared),
            None => {}
        }
        true
    }

    /// A hint below the list when the phone cannot get through.
    fn check_hint(&self) -> Option<(&'static str, bool)> {
        let report = self.shared.check.lock().unwrap().clone()?;
        match report.firewall {
            Some(check::Firewall::Blocked) => Some(("Windows Firewall may be blocking the app", true)),
            _ if report.phone == check::Phone::Waiting && report.started.elapsed() > Duration::from_secs(40) => {
                Some(("Page not opening? Check that both use the same Wi-Fi", false))
            }
            _ => None,
        }
    }

    /// Why some files will not go through the shortcut.
    fn warning(&self, files: &[FileRow]) -> Option<String> {
        if matches!(self.mode, Mode::Browser | Mode::Receive | Mode::Pair | Mode::Check) {
            return None;
        }
        let big = files.iter().filter(|(_, it, _)| it.photos_format() && it.too_big()).count();
        let other = files.iter().filter(|(_, it, _)| !it.photos_format()).count();
        match (big, other) {
            (0, 0) => None,
            (0, n) => Some(format!("{n} item(s) not photos or videos: use Browser")),
            (n, 0) => Some(format!("{n} video(s) over 1 GB: use Browser")),
            (b, o) => Some(format!("{} item(s) need Browser", b + o)),
        }
    }

    /// Network choice, settings and copy link.
    fn footer(&mut self, ui: &mut egui::Ui) {
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
        let (glyph, name) = match self.net {
            Net::Wifi => (icon::WIFI, "Home Wi-Fi"),
            Net::Anywhere => (icon::GLOBE, "Anywhere"),
        };
        let left = egui::Rect::from_min_size(row.min, egui::vec2(150.0, row.height()));
        let response = chip(ui, left, glyph, name, Some(icon::CHEVRON));
        egui::Popup::menu(&response).show(|ui| {
            let choices = [
                (Net::Wifi, "Home Wi-Fi · iPhone on the same network", self.shared.lan.is_some()),
                (Net::Anywhere, "Anywhere · Tailscale on, on both", self.shared.tailscale.is_some()),
            ];
            for (net, label, available) in choices {
                let button = egui::Button::selectable(self.net == net, label);
                if ui.add_enabled(available, button).clicked() {
                    self.net = net;
                    self.force_qr = true;
                    save_net(net);
                    ui.close();
                }
            }
            if self.shared.tailscale.is_none() {
                ui.label(RichText::new("Tailscale is not running on this PC").color(MUTED).small());
            }
        });
        let right = egui::Rect::from_min_max(egui::pos2(row.right() - 118.0, row.top()), row.max);
        if chip(ui, right, icon::COPY, "Copy link", None).clicked() && self.shared.running() {
            let url = match self.mode {
                Mode::Pair => self.pair_url().unwrap_or_else(|| self.receive_url()),
                Mode::Receive => self.receive_url(),
                Mode::Check => format!("{}/test", self.shared.base(self.ip())),
                _ => self.page_url(),
            };
            ui.ctx().copy_text(url);
        }

        let middle = egui::Rect::from_min_max(
            egui::pos2(left.right() + 8.0, row.top()),
            egui::pos2(right.left() - 8.0, row.bottom()),
        );
        let response = ui.interact(middle, ui.scope_id().with("settings"), egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Settings"));
        ui.painter().rect_filled(middle, 11.0, if response.hovered() { CARD_HOVER } else { CARD });
        ui.painter().text(middle.center(), egui::Align2::CENTER_CENTER, icon::SETTINGS, theme::icons(14.0), TEXT);
        egui::Popup::menu(&response).show(|ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, MUTED);
            ui.spacing_mut().item_spacing.y = 5.0;
            if ui.checkbox(&mut self.tray_on, "Icon next to the clock").on_hover_text("Drag files to it to send them. Starts with Windows.").changed() {
                if let Err(e) = tray::set_enabled(self.tray_on) {
                    error_box(&format!("Could not change the icon: {e}"));
                }
                self.tray_on = tray::enabled();
                self.direct = direct::port().filter(|_| tray::enabled());
            }
            let key = "Screenshot with Ctrl+Alt+S";
            if self.choice(ui, settings::SHOT, key, "Draw around a part of the screen and the QR for it opens.", false) && !self.tray_on {
                // The icon's process listens for the key.
                self.change_direct(|| tray::set_enabled(true));
            }

            menu_heading(ui, "Received files");
            self.folder_choice(ui);
            let sorts = [("", "All together"), ("kind", "Photos, videos and files apart"), ("month", "A folder for each month")];
            let now = settings::get(settings::SORT).unwrap_or_default();
            for (value, label) in sorts {
                if ui.radio(now == value, label).clicked() {
                    save_setting(settings::SORT, value);
                }
            }
            self.choice(ui, settings::SKIP_SAME, "Skip files saved before", "The same photo sent again is not saved twice.", true);
            self.choice(ui, settings::HEIC, "Save HEIC photos as JPG", "For photos received from the iPhone.", false);
            let hint = "A web link sent from the iPhone opens in the browser by itself.";
            self.choice(ui, settings::OPEN_LINKS, "Open links right away", hint, false);

            menu_heading(ui, "Connected iPhones");
            let connected = self.direct.is_some();
            ui.add_enabled_ui(connected, |ui| {
                let hint = "Adds “Leave for later” under the QR. Connected iPhones see those files only.";
                self.choice(ui, settings::OUTBOX, "Can take files left for them", hint, false);
                let hint = "Connected iPhones see the text or picture you copied, and their text is copied here. Passwords from a password manager are left out.";
                self.choice(ui, settings::CLIPBOARD, "Share the clipboard", hint, false);
            });
            let label = if connected { "Connected devices…" } else { "Send without a QR…" };
            if ui.link(label).clicked() {
                self.show_pairing();
                ui.close();
            }
            if ui.link("Check the connection…").clicked() {
                self.set_mode(Mode::Check);
                self.picked = true;
                self.typing = None;
                self.force_qr = true;
                ui.close();
            }
        });
    }

    /// A checkbox for a setting. True: it was just changed.
    fn choice(&mut self, ui: &mut egui::Ui, name: &str, label: &str, hint: &str, usual: bool) -> bool {
        let mut on = if usual { !settings::off(name) } else { settings::on(name) };
        let changed = ui.checkbox(&mut on, label).on_hover_text(hint).changed();
        if changed {
            save_setting(name, if on { "on" } else { "off" });
            tray::reload();
        }
        changed
    }

    fn folder_choice(&mut self, ui: &mut egui::Ui) {
        let Some(now) = receive::folder() else { return };
        let own = receive::usual_folder().as_ref() != Some(&now);
        ui.horizontal(|ui| {
            let name = now.file_name().map_or(now.display().to_string(), |n| n.to_string_lossy().into_owned());
            ui.label(format!("Saved in {}", shorten(&name, 18))).on_hover_text(now.display().to_string());
            if ui.link("Change").clicked() {
                let to = self.picked_folder.clone();
                std::thread::spawn(move || {
                    let picked = rfd::FileDialog::new().set_title("Save received files in").set_directory(now).pick_folder();
                    *to.lock().unwrap() = picked;
                });
                ui.close();
            }
            if own && ui.link("Reset").clicked() {
                save_setting(settings::FOLDER, "");
            }
        });
    }

    /// "Add files" and "Text", or the folder button when receiving.
    fn add_buttons(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, hovering: bool) {
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::hover());
        if self.mode.incoming() && !hovering {
            if outlined(ui, row, icon::FOLDER, "Open the folder for received files", false) {
                receive::show_in_explorer(None);
            }
            return;
        }
        let recent = egui::Rect::from_min_max(egui::pos2(row.right() - 40.0, row.top()), row.max);
        let text = egui::Rect::from_min_size(egui::pos2(recent.left() - 86.0, row.top()), egui::vec2(78.0, row.height()));
        let files = egui::Rect::from_min_max(row.min, egui::pos2(text.left() - 8.0, row.bottom()));
        let label = if hovering { "Drop to add" } else { "Add or drop files" };
        if recent_button(ui, recent, self.show_recent) {
            self.show_recent = !self.show_recent;
            if self.show_recent {
                self.reload_recent();
            }
        }
        if outlined(ui, files, icon::ADD, label, hovering)
            && let Some(picked) = rfd::FileDialog::new().set_title("Add files to send").set_parent(frame).pick_files()
        {
            self.add(picked);
        }
        if outlined(ui, text, icon::TEXT, "Text", false) {
            self.typing = if self.typing.is_some() { None } else { Some(String::new()) };
        }
    }

    fn reload_recent(&mut self) {
        self.recent = load_recent();
        self.thumbs.retain(|(list, _), _| *list != List::Recent);
    }
}

/// One of several people, for the list.
struct Person {
    name: String,
    ip: IpAddr,
    done: usize,
    files: usize,
    moved: u64,
    total: u64,
}

fn save_setting(name: &str, value: &str) {
    if let Err(e) = settings::set(&[(name, value)]) {
        error_box(&format!("Could not save the setting: {e}"));
    }
}

/// A setting, read from the disk once a second at most: this is asked for every frame.
fn settings_on(ui: &egui::Ui, name: &'static str) -> bool {
    let id = egui::Id::unique(("setting", name));
    let now = Instant::now();
    let known = ui.data(|d| d.get_temp::<(Instant, bool)>(id)).filter(|(at, _)| now - *at < Duration::from_secs(1));
    let (_, on) = known.unwrap_or_else(|| {
        let fresh = (now, settings::on(name));
        ui.data_mut(|d| d.insert_temp(id, fresh));
        fresh
    });
    on
}

fn menu_heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(5.0);
    ui.label(RichText::new(text).color(MUTED).small());
}

fn shorten(name: &str, most: usize) -> String {
    if name.chars().count() <= most { name.into() } else { name.chars().take(most - 1).chain(['…']).collect() }
}

/// Small links next to each other in the middle. Returns the one that was clicked.
fn link_row(ui: &mut egui::Ui, links: &[&str]) -> Option<usize> {
    let font = theme::regular(12.0);
    let gap = 16.0;
    let text: f32 = links.iter().map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x).sum();
    let width = text + gap * (links.len() - 1) as f32;
    ui.allocate_ui_with_layout(egui::vec2(width, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        links.iter().enumerate().filter_map(|(i, l)| ui.link(RichText::new(*l).small()).clicked().then_some(i)).last()
    })
    .inner
}

/// Looks the files up on a thread of its own: one may be on a sleeping disk.
fn load_recent() -> Recent {
    let recent = Recent::default();
    let to = recent.clone();
    std::thread::spawn(move || {
        let items: Vec<Arc<Item>> = crate::load_items(history::load()).into_iter().map(Arc::new).collect();
        *to.lock().unwrap() = Some(items.clone());
        thumb::load_in_background(items);
    });
    recent
}

fn about(item: &Item) -> String {
    match (&item.link, &item.text) {
        (Some(_), _) => "Link".to_string(),
        (_, Some(_)) => "Text".to_string(),
        _ => human(item.size),
    }
}

/// `link` starts with http:// or https://, see `as_link`.
pub fn open_link(link: &str) {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::core::{HSTRING, w};
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(link), None, None, SW_SHOWNORMAL) };
}

/// A round button with only an icon, inside a row.
fn small_button(ui: &mut egui::Ui, rect: egui::Rect, id: (&str, usize), glyph: &str, label: &str) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let hovered = response.hovered();
    if hovered {
        ui.painter().circle_filled(rect.center(), 13.0, CARD_HOVER);
    }
    let color = if hovered { ACCENT } else { MUTED };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, theme::icons(13.0), color);
    response.on_hover_text(label).clicked()
}

fn recent_button(ui: &mut egui::Ui, rect: egui::Rect, on: bool) -> bool {
    let response = ui.interact(rect, ui.scope_id().with("recent files"), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Sent lately"));
    let color = if on || response.hovered() { ACCENT } else { MUTED };
    let stroke = egui::Stroke::new(1.0, if on || response.hovered() { ACCENT } else { LINE });
    ui.painter().rect_stroke(rect, 12.0, stroke, egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon::RECENT, theme::icons(14.0), color);
    response.on_hover_text("Sent lately").clicked()
}

/// The tab for the list after files were added, the ones from id `checked` on being new.
/// `None` leaves the tab the user chose, unless a new file is too big for the shortcut.
fn tab_for(files: &[FileRow], checked: usize, chosen: bool) -> Option<Mode> {
    let new_big = files.iter().any(|(id, it, _)| *id >= checked && it.too_big());
    if chosen && !new_big {
        return None;
    }
    // The shortcut takes neither text nor big files, the page takes everything.
    let page = files.iter().any(|(_, it, _)| it.text.is_some() || it.too_big());
    let photos = files.is_empty() || (!page && files.iter().any(|(_, it, _)| it.photos_ok()));
    Some(if photos { Mode::Photos } else { Mode::Browser })
}

/// An outlined button that lights up under the mouse.
fn outlined(ui: &mut egui::Ui, rect: egui::Rect, glyph: &str, label: &str, lit: bool) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(("outlined", glyph)), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let lit = lit || response.hovered();
    let stroke = egui::Stroke::new(1.0, if lit { ACCENT } else { LINE });
    ui.painter().rect_stroke(rect, 12.0, stroke, egui::StrokeKind::Inside);
    centred_icon_text(ui, rect, (glyph, 12.0), (label, theme::regular(13.0)), if lit { ACCENT } else { MUTED });
    response.clicked()
}

fn row_thumb(row: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(row.min + egui::vec2(7.0, 7.0), egui::vec2(40.0, 40.0))
}

/// The place for a row's tick, percent or remove button.
fn row_end(row: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(egui::pos2(row.right() - 24.0, row.center().y), egui::vec2(30.0, 30.0))
}

fn tick(ui: &egui::Ui, end: egui::Rect) {
    ui.painter().circle_filled(end.center(), 11.0, GREEN.gamma_multiply(0.18));
    ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, icon::CHECK, theme::icons(12.0), GREEN);
}

fn percent(ui: &egui::Ui, end: egui::Rect, moved: u64, size: u64) {
    let percent = moved as f64 / size.max(1) as f64 * 100.0;
    let text = format!("{}%", percent as u32);
    ui.painter().text(end.center(), egui::Align2::CENTER_CENTER, text, theme::bold(12.0), ACCENT);
}

/// Name and details, with a thin bar along the bottom while the file is on its way.
fn row_text(ui: &egui::Ui, row: egui::Rect, end: egui::Rect, name: &str, under: &str, color: Color32, part: f32) {
    let text = egui::Rect::from_min_max(
        egui::pos2(row_thumb(row).right() + 12.0, row.top() + 7.0),
        egui::pos2(end.left() - 8.0, row.bottom() - 5.0),
    );
    file_name(ui, text, name);
    ui.painter().text(
        text.left_bottom() - egui::vec2(0.0, 3.0),
        egui::Align2::LEFT_BOTTOM,
        under,
        theme::regular(12.0),
        color,
    );
    if part > 0.0 {
        let bar = egui::Rect::from_min_max(
            egui::pos2(text.left(), row.bottom() - 6.0),
            egui::pos2(text.right(), row.bottom() - 3.0),
        );
        ui.painter().rect_filled(bar, 2.0, LINE);
        let mut fill = bar;
        fill.set_width(bar.width() * part.min(1.0));
        ui.painter().rect_filled(fill, 2.0, ACCENT);
    }
}

/// Lays out text being written with each direction as its own piece; see `file_name`.
fn by_direction(ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32) -> Arc<egui::Galley> {
    let text = text.as_str();
    let format = egui::TextFormat::simple(theme::regular(14.0), TEXT);
    let mut job = egui::text::LayoutJob { wrap: egui::text::TextWrapping::wrap_at_width(width), ..Default::default() };
    // Any space at all keeps `append` from joining the pieces again.
    let apart = 0.001;
    let info = unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
    let mut start = 0;
    for (at, _) in text.char_indices().skip(1) {
        if info.levels[at].is_rtl() != info.levels[start].is_rtl() {
            job.append(&text[start..at], apart, format.clone());
            start = at;
        }
    }
    job.append(&text[start..], apart, format);
    ui.painter().layout_job(job)
}

/// The file name on the top line of `rect`, cut off with an ellipsis when too long.
///
/// egui picks one direction for each piece of text it shapes, so a name that mixes Arabic with
/// Latin ("رحلة.mp4") is laid out one direction run at a time, in the order they are seen.
fn file_name(ui: &egui::Ui, rect: egui::Rect, name: &str) {
    let painter = ui.painter_at(rect);
    let font = theme::regular(14.0);
    let info = unicode_bidi::BidiInfo::new(name, Some(unicode_bidi::Level::ltr()));
    let pieces: Vec<&str> = match info.paragraphs.first() {
        Some(para) if info.has_rtl() => {
            let (_, runs) = info.visual_runs(para, para.range.clone());
            runs.into_iter().map(|run| &name[run]).collect()
        }
        _ => vec![name],
    };
    if let [only] = pieces[..] {
        let mut job = egui::text::LayoutJob::simple_singleline(only.to_string(), font, TEXT);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
        painter.galley(rect.min, painter.layout_job(job), TEXT);
        return;
    }
    let mut x = rect.left();
    for piece in pieces {
        let galley = painter.layout_no_wrap(piece.to_string(), font.clone(), TEXT);
        let width = galley.size().x;
        painter.galley(egui::pos2(x, rect.top()), galley, TEXT);
        x += width;
    }
}

/// An arc from 12 o'clock clockwise, `part` of the full circle, with round ends.
fn ring(painter: &egui::Painter, centre: egui::Pos2, radius: f32, width: f32, part: f32, color: Color32) {
    if part <= 0.0 {
        return;
    }
    let at = |t: f32| {
        let a = std::f32::consts::TAU * (t - 0.25);
        centre + radius * egui::vec2(a.cos(), a.sin())
    };
    let steps = (part * 160.0).ceil() as usize;
    let points: Vec<egui::Pos2> = (0..=steps).map(|i| at(part * i as f32 / steps as f32)).collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(width, color)));
    if part < 1.0 {
        painter.circle_filled(at(0.0), width / 2.0, color);
        painter.circle_filled(at(part), width / 2.0, color);
    }
}

fn quiet(last: Option<Instant>) -> bool {
    last.is_some_and(|t| t.elapsed() > QUIET)
}

/// Every screen frame during an animation, else the usual slow refresh.
fn frame_time(animating: bool) -> Duration {
    if animating { Duration::from_millis(16) } else { Duration::from_millis(150) }
}

/// Fast at first, slowing to a stop; `t` outside 0..1 is held at the ends.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The first `part` of a line through `points`, with round ends and joints.
fn stroke_along(painter: &egui::Painter, points: &[egui::Pos2], part: f32, width: f32, color: Color32) {
    if part <= 0.0 {
        return;
    }
    let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let mut left = length * part;
    painter.circle_filled(points[0], width / 2.0, color);
    for pair in points.windows(2) {
        let side = pair[0].distance(pair[1]);
        let end = pair[0].lerp(pair[1], (left / side).min(1.0));
        painter.line_segment([pair[0], end], egui::Stroke::new(width, color));
        painter.circle_filled(end, width / 2.0, color);
        left -= side;
        if left <= 0.0 {
            break;
        }
    }
}

/// A ring that grows out of the big one and fades, at `t` of 0..1.
fn ripple(painter: &egui::Painter, centre: egui::Pos2, radius: f32, t: f32, color: Color32) {
    if (0.0..1.0).contains(&t) {
        let color = color.gamma_multiply(0.5 * (1.0 - t));
        painter.circle_stroke(centre, radius + 15.0 * ease_out(t), egui::Stroke::new(3.0, color));
    }
}

/// A ripple and a few dots flying off the ring, `t` seconds after everything arrived.
fn burst(painter: &egui::Painter, centre: egui::Pos2, radius: f32, t: f32) {
    ripple(painter, centre, radius, t / 0.7, GREEN);
    let part = (t - 0.1) / 0.9;
    if !(0.0..1.0).contains(&part) {
        return;
    }
    const DOTS: usize = 18;
    for i in 0..DOTS {
        let angle = std::f32::consts::TAU * (i as f32 + 0.5) / DOTS as f32;
        let far = [13.0, 22.0, 17.0][i % 3];
        let away = egui::vec2(angle.cos(), angle.sin()) * (radius + far * ease_out(part));
        let fall = egui::vec2(0.0, 5.0 * part * part);
        let color = [GREEN, ACCENT, ORANGE][i % 3].gamma_multiply(1.0 - part);
        painter.circle_filled(centre + away + fall, 3.6 * (1.0 - part * 0.5), color);
    }
}

/// An icon and a word, centred together in `rect`.
fn centred_icon_text(ui: &egui::Ui, rect: egui::Rect, glyph: (&str, f32), text: (&str, egui::FontId), color: Color32) {
    let painter = ui.painter();
    let mark = painter.layout_no_wrap(glyph.0.to_string(), theme::icons(glyph.1), color);
    let word = painter.layout_no_wrap(text.0.to_string(), text.1, color);
    let gap = 8.0;
    let x = rect.center().x - (mark.size().x + gap + word.size().x) / 2.0;
    let y = |h: f32| rect.center().y - h / 2.0;
    let word_x = x + mark.size().x + gap;
    painter.galley(egui::pos2(x, y(mark.size().y)), mark.clone(), color);
    painter.galley(egui::pos2(word_x, y(word.size().y)), word.clone(), color);
}

/// A rounded footer button: icon, text and an optional arrow.
fn chip(ui: &mut egui::Ui, rect: egui::Rect, glyph: &str, text: &str, arrow: Option<&str>) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(("chip", text)), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let fill = if response.hovered() { CARD_HOVER } else { CARD };
    ui.painter().rect_filled(rect, 11.0, fill);
    let inner = match arrow {
        Some(arrow) => {
            let at = egui::pos2(rect.right() - 16.0, rect.center().y);
            ui.painter().text(at, egui::Align2::CENTER_CENTER, arrow, theme::icons(9.0), MUTED);
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - 22.0, rect.bottom()))
        }
        None => rect,
    };
    centred_icon_text(ui, inner, (glyph, 13.0), (text, theme::regular(13.0)), TEXT);
    response
}

pub fn time_left(secs: f64) -> String {
    let s = secs.ceil() as u64;
    match s {
        0..60 => format!("About {} s left", s.max(1)),
        60..3600 => format!("About {} min left", s.div_ceil(60)),
        _ => format!("About {} h {} min left", s / 3600, s % 3600 / 60),
    }
}

/// "Check for updates" link, or the result of a check.
fn update_row(ui: &mut egui::Ui, state: &Arc<Mutex<Check>>) {
    let now = state.lock().unwrap().clone();
    let small = |s: &str| RichText::new(s).small();
    match now {
        Check::Idle => {
            if ui.link(small("Check for updates")).clicked() {
                update::check(state.clone(), false);
            }
        }
        Check::Checking => {
            ui.label(small("Checking…").color(MUTED));
        }
        Check::UpToDate => {
            ui.label(small(&format!("v{}", env!("CARGO_PKG_VERSION"))).color(MUTED)).on_hover_text("Up to date");
        }
        Check::Available(tag) => {
            if ui.link(small(&format!("Install update {tag}")).color(ORANGE)).clicked() {
                update::install(state.clone(), tag);
            }
        }
        Check::Downloading => {
            ui.label(small("Downloading update…").color(MUTED));
        }
        Check::Failed(e) => {
            if ui.link(small("Update failed · retry")).on_hover_text(e).clicked() {
                update::check(state.clone(), false);
            }
        }
    }
}

impl eframe::App for App {
    /// egui's own paste events are for the text box; everything else goes through `paste`.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let typing = self.typing.is_some();
        input.events.retain(|e| match e {
            egui::Event::Paste(_) => typing,
            egui::Event::PasteImage(_) => false,
            _ => true,
        });
    }

    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(150));

        // Files dropped onto the window.
        let (dropped, hovering) = ctx.input(|i| {
            let paths: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
            (paths, !i.raw.hovered_files.is_empty())
        });
        if !dropped.is_empty() {
            self.add(dropped);
        }
        if paste::pressed() {
            match paste::read() {
                Some(paste::Pasted::Files(files)) => self.add(files),
                Some(paste::Pasted::Text(text)) if self.typing.is_none() => self.add_text(&text),
                _ => {}
            }
        }

        if let Some(folder) = self.picked_folder.lock().unwrap().take() {
            save_setting(settings::FOLDER, &folder.to_string_lossy());
        }
        // The icon's process changes these when a phone connects or takes a file.
        if self.connected.2.elapsed() > Duration::from_secs(1) && self.mode == Mode::Pair {
            self.look_again();
        }

        let files = self.shared.live();
        if !files.is_empty() {
            self.notice = None;
        }
        // A video that was made smaller comes in from its own thread.
        if !self.mode.incoming() && files.last().is_some_and(|(id, ..)| *id >= self.checked) {
            self.show_sending();
        }
        let (snap, active, sent, last, incoming, phone_left, last_received) = {
            let p = self.shared.progress.lock().unwrap();
            let snap = Snapshot {
                files,
                phone_seen: p.phone_seen,
                via_shortcut: p.via_shortcut,
                last_byte: p.last_byte,
            };
            let sent = if self.mode.incoming() { p.received } else { p.sent };
            (snap, p.active, sent, p.last, p.incoming.clone(), p.phone_left, p.last_received)
        };

        // Files keep coming in after a switch to another tab, until the phone is finished.
        // One that stopped halfway gets time to come back: a restart would change the address.
        let half_in = incoming.iter().any(|f| f.state == State::Moving);
        let wait = if half_in { COME_BACK } else { GRACE };
        let coming_in = last_received.is_some_and(|t| t.elapsed() < wait);
        let receiving = self.mode.incoming() || coming_in;
        self.shared.receiving.store(receiving, Ordering::Relaxed);
        if let Err(e) = self.shared.set_running(receiving || active > 0 || !snap.files.is_empty()) {
            error_box(&format!("Could not start the local server: {e}"));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let group = self.shared.progress.lock().unwrap().group;
        // With several people nobody is the last one: the window is closed by hand.
        let all_done = !group && !snap.files.is_empty() && snap.files.iter().all(|(_, _, f)| f.done);
        if !all_done || receiving || self.typing.is_some() {
            self.finished_at = None;
        } else if active == 0 && self.finished_at.is_none() {
            self.finished_at = Some(Instant::now());
        }
        let idle = last.unwrap_or(self.started).elapsed();
        if self.finished_at.is_some_and(|t| t.elapsed() > CLOSE_AFTER_DONE) || (active == 0 && idle > IDLE_TIMEOUT) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let speed = self.speed(sent);
        let moving = if self.mode.incoming() {
            coming_in
        } else {
            let grace = if snap.half_sent() { STOPPED_GRACE } else { GRACE };
            snap.last_byte.is_some_and(|t| t.elapsed() < grace)
        };
        if !moving {
            self.force_qr = false;
        }
        // The others still need the QR while one is downloading.
        let show_progress = self.finished_at.is_some() || (moving && !self.force_qr && !(group && !self.mode.incoming()));
        if !show_progress {
            self.outcome.0 = Outcome::Moving;
        }
        let has_photos = snap.files.is_empty() || snap.files.iter().any(|(_, it, _)| it.photos_ok());

        let panel = egui::Frame::new().fill(BG).inner_margin(16);
        egui::CentralPanel::default().frame(panel).show(root, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.mode_switch(ui, has_photos);
            ui.add_space(12.0);

            let (stage, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), STAGE), egui::Sense::hover());
            ui.painter().rect_filled(stage, 18.0, CARD);
            let centred = egui::Layout::top_down(egui::Align::Center);
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(stage).layout(centred));
            if self.typing.is_some() {
                self.text_stage(&mut inside);
            } else if show_progress && self.mode.incoming() {
                self.receive_stage(&mut inside, &incoming, phone_left, last_received, speed);
            } else if show_progress {
                self.progress_stage(&mut inside, &snap, speed);
            } else if snap.files.is_empty() && matches!(self.mode, Mode::Photos | Mode::Browser) {
                self.empty_stage(&mut inside);
            } else if self.mode == Mode::Pair && self.direct.is_none() {
                self.pair_offer(&mut inside);
            } else if self.mode != Mode::Check || !self.check_stage(&mut inside) {
                self.qr_stage(&mut inside, &snap);
            }
            ui.add_space(14.0);

            let recent = self.recent.lock().unwrap().clone().unwrap_or_default();
            let show_recent =
                !self.mode.incoming() && (self.show_recent || (snap.files.is_empty() && !recent.is_empty()));

            // "3 files · 250 MB" on the left, the version or an update on the right.
            let (count, total): (usize, u64) = if self.mode.incoming() {
                let saved = || incoming.iter().filter(|f| f.state == State::Done);
                (saved().count(), saved().map(|f| f.size).sum())
            } else {
                (snap.files.len(), snap.files.iter().map(|(_, it, _)| it.size).sum())
            };
            let texts = if self.mode.incoming() {
                incoming.iter().any(|f| f.item.as_ref().is_some_and(|it| it.text.is_some()))
            } else {
                snap.files.iter().any(|(_, it, _)| it.text.is_some())
            };
            let what = if texts {
                "item"
            } else {
                "file"
            };
            let mut count = format!("{count} {what}{}", if count == 1 { "" } else { "s" });
            let mut under = human(total);
            let people = if group && !self.mode.incoming() { self.people(&snap) } else { Vec::new() };
            if self.mode == Mode::Check {
                count = "Connection check".into();
                under.clear();
            } else if self.mode == Mode::Pair {
                count = "Connected devices".into();
                under.clear();
            } else if !people.is_empty() {
                under = format!("{under} · {} of {} people have it all", people.iter().filter(|p| p.done == p.files).count(), people.len());
            }
            ui.horizontal(|ui| {
                if show_recent {
                    ui.label(RichText::new("Sent lately").font(theme::bold(13.0)).color(TEXT));
                    if !recent.is_empty() && ui.link(RichText::new("Clear").small()).clicked() {
                        history::clear();
                        self.reload_recent();
                    }
                } else {
                    ui.label(RichText::new(count).font(theme::bold(13.0)).color(TEXT));
                    ui.label(RichText::new(format!("  {under}")).color(MUTED).small());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| update_row(ui, &self.update));
            });
            ui.add_space(8.0);

            // Keep room for the add button, the warning and the footer below the list.
            let hint = if self.mode == Mode::Check { self.check_hint() } else { None };
            let warning = hint.map(|(text, _)| text.to_string()).or_else(|| self.warning(&snap.files));
            let below = 10.0 + 40.0 + if warning.is_some() { 22.0 } else { 0.0 } + 10.0 + 34.0;
            let list = (ui.available_height() - below).max(ROW);
            egui::ScrollArea::vertical().max_height(list).min_scrolled_height(list).auto_shrink([false, false]).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if show_recent {
                        if recent.is_empty() {
                            ui.label(RichText::new("Files you send show up here").color(MUTED).small());
                        }
                        for (id, item) in recent.iter().enumerate() {
                            self.recent_row(ui, id, item);
                        }
                    } else if self.mode == Mode::Pair {
                        self.connected_rows(ui);
                    } else if self.mode.incoming() {
                        // The newest on top.
                        for (id, file) in incoming.iter().enumerate().rev() {
                            self.incoming_row(ui, id, file);
                        }
                    } else {
                        for (id, person) in people.iter().enumerate() {
                            self.person_row(ui, id, person);
                        }
                        for row in &snap.files {
                            self.file_row(ui, row);
                        }
                    }
                },
            );
            ui.add_space(10.0);

            self.add_buttons(ui, frame, hovering);
            if let Some(warning) = warning {
                ui.add_space(6.0);
                ui.vertical_centered(|ui| {
                    let text = RichText::new(warning).color(ORANGE).small();
                    if hint.is_some_and(|(_, firewall)| firewall) {
                        if ui.link(text).on_hover_text("Opens the list of allowed apps").clicked() {
                            check::open_firewall_settings();
                        }
                    } else {
                        ui.label(text);
                    }
                });
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| self.footer(ui));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_files_go_to_the_browser() {
        let file = |id: usize, mime: &'static str, size: u64| -> FileRow {
            let item = Item { mime, size, text: None, link: None, ..Item::text("x").unwrap() };
            (id, Arc::new(item), FileState::default())
        };
        let (small, big) = (1024, 2 << 30);
        let photo = file(0, "image/jpeg", small);
        let video = file(1, "video/mp4", big);
        assert!(tab_for(&[], 0, false) == Some(Mode::Photos));
        assert!(tab_for(&[photo.clone()], 0, false) == Some(Mode::Photos));
        assert!(tab_for(&[photo.clone(), video.clone()], 0, false) == Some(Mode::Browser));
        // Photos chosen by hand: a new big file still switches, a small one does not.
        assert!(tab_for(&[photo.clone(), video.clone()], 1, true) == Some(Mode::Browser));
        assert!(tab_for(&[photo.clone(), file(1, "image/png", small)], 1, true).is_none());
        // Back on Photos by hand with the big file still listed: another small one leaves it.
        assert!(tab_for(&[photo, video, file(2, "image/png", small)], 2, true).is_none());
    }
}
