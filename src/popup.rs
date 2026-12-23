//! The small card above the clock that shows files coming in from the iPhone while no window is
//! open. It belongs to the icon's process (tray.rs), like it is made of plain Win32 calls, and
//! only exists while something moves. The server's threads say what they read; a timer of the
//! icon's window draws it.

use crate::theme::{self, icon};
use crate::{human, tray, ui};
use eframe::egui::Color32;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, NULL_PEN, PAINTSTRUCT, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, HWND_TOPMOST, IDC_ARROW, LoadCursorW, RegisterClassW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, SetWindowTextW, WM_ERASEBKGND, WM_LBUTTONUP, WM_PAINT, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("qr-send-popup-debug") } else { w!("qr-send-popup") };
/// Size of the card at 100% scale, and its distance from the edges of the screen.
const CARD: (i32, i32) = (340, 106);
const GAP: i32 = 12;
/// Files that are in faster than this need no card.
const PATIENCE: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------- what the server says

#[derive(Clone, Copy, PartialEq)]
enum State {
    Moving,
    Saved,
    Failed,
    Lost,
}

struct Move {
    id: String,
    name: String,
    /// "the iPhone", or the name it was given.
    from: String,
    /// Unknown when the phone does not say.
    size: Option<u64>,
    got: u64,
    /// From the page, which says how much is still to follow and carries on after a cut.
    page: bool,
    state: State,
    began: Instant,
    touched: Instant,
}

struct Moves {
    list: Vec<Move>,
    /// Bytes in files the page has not begun to send.
    left: u64,
    /// The icon's window has its timer going.
    ticking: bool,
}

static MOVES: Mutex<Moves> = Mutex::new(Moves { list: Vec::new(), left: 0, ticking: false });

fn put(id: &str, name: &str, from: &str, size: Option<u64>, got: u64, left: Option<u64>) {
    let now = Instant::now();
    let mut m = MOVES.lock().unwrap();
    if let Some(left) = left {
        m.left = left;
    }
    match m.list.iter_mut().find(|f| f.id == id) {
        Some(f) => {
            f.got = got;
            f.state = State::Moving;
            f.touched = now;
        }
        None => m.list.push(Move {
            id: id.into(),
            name: name.into(),
            from: from.into(),
            size,
            got,
            page: left.is_some(),
            state: State::Moving,
            began: now,
            touched: now,
        }),
    }
    if !m.ticking {
        m.ticking = true;
        drop(m);
        tray::moving();
    }
}

fn end(id: &str, state: State) {
    if let Some(f) = MOVES.lock().unwrap().list.iter_mut().find(|f| f.id == id) {
        f.state = state;
        f.touched = Instant::now();
    }
}

/// More of a file from the page is on disk.
pub fn piece(id: &str, name: &str, size: u64, got: u64, left: u64, from: &str) {
    put(id, name, from, Some(size), got, Some(left));
}

pub fn saved(id: &str) {
    end(id, State::Saved);
}

pub fn failed(id: &str) {
    end(id, State::Failed);
}

/// One request from the share menu. Dropped without `saved`, the phone was lost on the way.
pub struct Watch {
    id: String,
    size: Option<u64>,
    got: u64,
    ended: bool,
}

impl Watch {
    pub fn new(size: Option<u64>, from: &str) -> Watch {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("share-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        put(&id, "", from, size, 0, None);
        Watch { id, size, got: 0, ended: false }
    }

    pub fn id(&self) -> String {
        self.id.clone()
    }

    pub fn add(&mut self, bytes: usize) {
        if bytes > 0 {
            self.got += bytes as u64;
            put(&self.id, "", "", self.size, self.got, None);
        }
    }

    pub fn end(mut self, saved: bool) {
        self.ended = true;
        end(&self.id, if saved { State::Saved } else { State::Failed });
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.ended {
            end(&self.id, State::Lost);
        }
    }
}

/// The name of the file being received by `watch`, once its headers were read.
pub fn name(watch: &str, name: &str) {
    if let Some(f) = MOVES.lock().unwrap().list.iter_mut().find(|f| f.id == watch) {
        f.name = name.into();
    }
}

// ---------------------------------------------------------------- what the card says

#[derive(Clone, PartialEq)]
struct Look {
    state: State,
    name: String,
    from: String,
    /// None: the size is not known.
    share: Option<f32>,
    detail: String,
}

impl Moves {
    /// The files on their way; the page may be between two of them.
    fn busy(&self, now: Instant) -> bool {
        self.list.iter().any(|f| f.state == State::Moving && now - f.touched < Duration::from_secs(60))
            || (self.left > 0
                && self.list.last().is_some_and(|f| f.page && f.state == State::Saved && now - f.touched < Duration::from_secs(20)))
    }

    /// None: there is nothing to show any more.
    fn look(&self, now: Instant, speed: f64) -> Option<Look> {
        let quiet = now - self.list.iter().map(|f| f.touched).max()?;
        let last = self.list.iter().max_by_key(|f| (f.state == State::Moving, f.touched))?;
        let count = |state| self.list.iter().filter(|f| f.state == state).count();
        if !self.busy(now) {
            let (keep, detail) = match last.state {
                State::Saved => (4, match count(State::Saved) {
                    1 => human(last.got),
                    n => format!("{n} files"),
                }),
                State::Failed => (6, "It could not be saved on this PC".into()),
                _ => (6, format!("The connection to {} was lost", last.from)),
            };
            let state = if last.state == State::Moving { State::Lost } else { last.state };
            let share = if state == State::Saved { Some(1.0) } else { last.share() };
            // A phone that went silent has been waited for already.
            return (quiet < Duration::from_secs(keep) || last.state == State::Moving && quiet < Duration::from_secs(66))
                .then(|| Look { state, name: last.name.clone(), from: last.from.clone(), share, detail });
        }
        // The page knows the whole of it; the share menu sends one file after another.
        let (mut got, mut size, mut known) = (0, self.left, true);
        for f in self.list.iter().filter(|f| f.state == State::Moving || f.page && f.state == State::Saved) {
            got += f.got;
            size += f.size.unwrap_or(f.got);
            known &= f.size.is_some();
        }
        let mut parts = vec![if known { format!("{} of {}", human(got), human(size)) } else { human(got) }];
        if quiet > Duration::from_secs(4) {
            parts = vec![format!("Waiting for {}…", last.from)];
        } else if known && got >= size {
            parts = vec!["Saving…".into()];
        } else if speed > 0.0 {
            parts.push(format!("{}/s", human(speed as u64)));
            if known {
                parts.push(ui::time_left((size - got) as f64 / speed));
            }
        }
        if count(State::Saved) > 0 {
            parts.push(format!("{} saved", count(State::Saved)));
        }
        let share = known.then(|| (got as f64 / size.max(1) as f64).min(1.0) as f32);
        Some(Look { state: State::Moving, name: last.name.clone(), from: last.from.clone(), share, detail: parts.join("  ·  ") })
    }
}

impl Move {
    fn share(&self) -> Option<f32> {
        self.size.map(|size| (self.got as f64 / size.max(1) as f64).min(1.0) as f32)
    }
}

/// Files are still coming in, so it is too early to say what arrived.
pub fn busy() -> bool {
    MOVES.lock().unwrap().busy(Instant::now())
}

// ---------------------------------------------------------------- the card, on the icon's thread

#[derive(Default)]
struct Card {
    window: HWND,
    look: Option<Look>,
    /// Closed by hand: stays away until everything on its way has arrived.
    dismissed: bool,
    /// Bytes seen so far, over the last few seconds.
    seen: VecDeque<(Instant, u64)>,
}

thread_local! {
    static SHOWN: RefCell<Card> = RefCell::default();
}

/// One step of the timer. False: nothing is moving, the timer can stop.
pub fn tick() -> bool {
    let now = Instant::now();
    let mut m = MOVES.lock().unwrap();
    let total: u64 = m.list.iter().map(|f| f.got).sum();
    let speed = SHOWN.with_borrow_mut(|c| {
        c.seen.push_back((now, total));
        while c.seen.front().is_some_and(|(at, _)| now - *at > Duration::from_secs(4)) {
            c.seen.pop_front();
        }
        let (at, from) = c.seen[0];
        let secs = (now - at).as_secs_f64();
        // Going back happens when a file starts over.
        if secs > 0.6 { total.saturating_sub(from) as f64 / secs } else { 0.0 }
    });
    let look = m.look(now, speed);
    let worth = m.busy(now) && m.list.iter().any(|f| f.got > 0 && now - f.began > PATIENCE);
    let has_window = SHOWN.with_borrow(|c| !c.window.is_invalid());
    // Without a card there is nothing to say about files that are in already.
    if look.is_none() || !has_window && !m.busy(now) {
        m.list.clear();
        m.left = 0;
        m.ticking = false;
        drop(m);
        close();
        SHOWN.with_borrow_mut(|c| {
            c.dismissed = false;
            c.seen.clear();
        });
        return false;
    }
    drop(m);
    if !has_window && worth && !SHOWN.with_borrow(|c| c.dismissed) && welcome() {
        open();
    }
    let changed = SHOWN.with_borrow_mut(|c| {
        let changed = c.look != look;
        c.look = look.clone();
        (changed && !c.window.is_invalid()).then_some(c.window)
    });
    if let (Some(window), Some(look)) = (changed, look) {
        let title = match look.state {
            State::Moving => format!("Receiving {} {}", look.name, look.detail),
            State::Saved => format!("Saved {}", look.name),
            _ => format!("Stopped {}", look.name),
        };
        unsafe {
            let _ = SetWindowTextW(window, &HSTRING::from(title));
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
    true
}

/// Makes room for the message that says what arrived.
pub fn make_room() {
    let mut m = MOVES.lock().unwrap();
    if !m.busy(Instant::now()) {
        m.list.retain(|f| matches!(f.state, State::Lost | State::Failed));
        let empty = m.list.is_empty();
        drop(m);
        if empty {
            close();
        }
    }
}

/// Not over a game, a film or a presentation.
fn welcome() -> bool {
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|s| s != QUNS_BUSY && s != QUNS_RUNNING_D3D_FULL_SCREEN && s != QUNS_PRESENTATION_MODE)
}

fn open() {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Again and again is fine: it only fails when it is there.
        RegisterClassW(&class);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut info);
        let free = info.rcWork;
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Receiving"),
            WS_POPUP,
            free.right - 10,
            free.bottom - 10,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        // Windows 11 rounds the corners; Windows 10 does not know these and keeps them square.
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &raw const round as _, size_of_val(&round) as u32);
        let line = rgb(theme::LINE);
        let _ = DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR, &raw const line as _, size_of_val(&line) as u32);
        let px = |n: i32| n * GetDpiForWindow(window).max(96) as i32 / 96;
        let (w, h) = (px(CARD.0), px(CARD.1));
        SHOWN.with_borrow_mut(|c| c.window = window);
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            free.right - w - px(GAP),
            free.bottom - h - px(GAP),
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

fn close() {
    let window = SHOWN.with_borrow_mut(|c| {
        c.look = None;
        std::mem::take(&mut c.window)
    });
    if !window.is_invalid() {
        let _ = unsafe { DestroyWindow(window) };
    }
}

/// The colours of theme.rs, in GDI's order.
fn rgb(c: Color32) -> COLORREF {
    COLORREF(c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16)
}

/// Where the close button is, at 100% scale.
const CLOSE: RECT = RECT { left: CARD.0 - 36, top: 4, right: CARD.0 - 4, bottom: 36 };

fn paint(window: HWND, look: &Look) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(window, &mut ps);
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        // Drawn aside first, so nothing flickers.
        let dc = CreateCompatibleDC(Some(screen));
        let picture = CreateCompatibleBitmap(screen, area.right, area.bottom);
        let old_picture = SelectObject(dc, picture.into());
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        SetBkMode(dc, TRANSPARENT);
        let px = |n: i32| n * area.right / CARD.0;

        let back = CreateSolidBrush(rgb(theme::CARD));
        FillRect(dc, &area, back);
        let _ = DeleteObject(back.into());

        let write = |text: &str, face: PCWSTR, size: i32, colour, at: RECT, align: DRAW_TEXT_FORMAT| {
            let font = CreateFontW(
                -px(size), 0, 0, 0, 400, 0, 0, 0, Default::default(), Default::default(), Default::default(), CLEARTYPE_QUALITY, 0,
                face,
            );
            let old = SelectObject(dc, font.into());
            SetTextColor(dc, rgb(colour));
            let mut at = RECT { left: px(at.left), top: px(at.top), right: px(at.right), bottom: px(at.bottom) };
            let mut text: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut at, align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        };
        let bar = |colour, to: i32| {
            let brush = CreateSolidBrush(rgb(colour));
            let old = SelectObject(dc, brush.into());
            let _ = RoundRect(dc, px(16), px(68), to + 1, px(73) + 1, px(5), px(5));
            SelectObject(dc, old);
            let _ = DeleteObject(brush.into());
        };
        let at = |left, top, right, bottom| RECT { left, top, right, bottom };

        let (glyph, title, colour) = match look.state {
            State::Moving => (icon::RECEIVE, format!("Receiving from {}", look.from), theme::ACCENT),
            State::Saved => (icon::CHECK, format!("Saved from {}", look.from), theme::GREEN),
            _ => (icon::CLOSE, "Not received".to_string(), theme::ORANGE),
        };
        let (glyphs, thin, strong) = (w!("Segoe MDL2 Assets"), w!("Segoe UI"), w!("Segoe UI Semibold"));
        write(glyph, glyphs, 14, colour, at(16, 11, 32, 31), DT_CENTER);
        write(&title, strong, 14, theme::TEXT, at(40, 10, CLOSE.left, 31), DT_LEFT);
        write(icon::CLOSE, glyphs, 10, theme::MUTED, CLOSE, DT_CENTER);
        let mut end = CARD.0 - 16;
        if let (State::Moving, Some(share)) = (look.state, look.share) {
            write(&format!("{:.0}%", (share * 100.0).floor()), thin, 13, theme::MUTED, at(end - 44, 38, end, 60), DT_RIGHT);
            end -= 52;
        }
        let name = if look.name.is_empty() { "A file" } else { &look.name };
        write(name, thin, 13, theme::TEXT, at(16, 38, end, 60), DT_LEFT);
        let full = area.right - px(16);
        bar(theme::LINE, full);
        if let Some(share) = look.share.filter(|s| *s > 0.0) {
            bar(colour, (px(16) + ((full - px(16)) as f32 * share) as i32).max(px(21)));
        }
        write(&look.detail, thin, 12, theme::MUTED, at(16, 78, CARD.0 - 16, 98), DT_LEFT);

        let _ = BitBlt(screen, 0, 0, area.right, area.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_picture);
        let _ = DeleteObject(picture.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(window, &ps);
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                // Not borrowed while painting: Windows may call back in here.
                match SHOWN.with(|c| c.try_borrow().ok().and_then(|c| c.look.clone())) {
                    Some(look) => paint(window, &look),
                    None => return DefWindowProcW(window, msg, wparam, lparam),
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONUP => {
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                let (x, y) = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
                let scaled = |n: i32| n * CARD.0 / area.right.max(1);
                if scaled(x) >= CLOSE.left && scaled(y) <= CLOSE.bottom {
                    SHOWN.with_borrow_mut(|c| c.dismissed = true);
                    close();
                }
            }
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(list: &[(State, Option<u64>, u64, bool)], left: u64) -> Moves {
        let now = Instant::now();
        let list = list
            .iter()
            .enumerate()
            .map(|(i, &(state, size, got, page))| Move {
                id: i.to_string(),
                name: format!("{i}.jpg"),
                from: "the iPhone".into(),
                size,
                got,
                page,
                state,
                began: now,
                touched: now,
            })
            .collect();
        Moves { list, left, ticking: true }
    }

    #[test]
    fn says_how_far_it_is() {
        let now = Instant::now();
        let look = |m: &Moves| m.look(now + Duration::from_millis(500), 0.0).unwrap();
        // The share menu: only the file at hand.
        let l = look(&moves(&[(State::Saved, Some(100), 100, false), (State::Moving, Some(200), 50, false)], 0));
        assert_eq!((l.share, l.name.as_str(), l.detail.as_str()), (Some(0.25), "1.jpg", "50 B of 200 B  ·  1 saved"));
        // The page: all of them.
        let l = look(&moves(&[(State::Saved, Some(100), 100, true), (State::Moving, Some(200), 100, true)], 100));
        assert_eq!(l.share, Some(0.5));
        // Between two files of the page it is not finished yet.
        assert!(look(&moves(&[(State::Saved, Some(100), 100, true)], 100)).state == State::Moving);
        assert!(look(&moves(&[(State::Saved, Some(100), 100, true)], 0)).state == State::Saved);
        // A size the phone did not say.
        let l = look(&moves(&[(State::Moving, None, 50, false)], 0));
        assert_eq!((l.share, l.detail.as_str()), (None, "50 B"));
        let lost = moves(&[(State::Lost, Some(100), 50, false)], 0);
        assert!(look(&lost).state == State::Lost && lost.look(now + Duration::from_secs(7), 0.0).is_none());
    }
}
