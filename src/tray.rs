//! The optional icon next to the clock. It is a separate process (`qr-send.exe --tray`) made of
//! plain Win32 calls: no window toolkit, no graphics device. It sleeps until it is clicked or
//! files are dragged to it, and then starts a normal window. Only when sending without a QR is
//! turned on does it run a server (direct.rs), and says what arrived.
//!
//! Windows does not let a tray icon take dropped files itself. So when a drag begins anywhere, a
//! timer follows the mouse, and near the icon a small card appears over it to drop on.

use crate::paste::{self, dropped_files};
use crate::{Caller, Item, direct, popup, receive, settings, shot, toast, ui};
use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{
    COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DT_CENTER, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING, HDROP, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NIN_SELECT, SHFILEOPSTRUCTW,
    SHFileOperationW, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    EVENT_SYSTEM_CAPTURESTART, FindWindowW, GetClassNameW, GetClientRect, GetCursorPos, GetMessageW, HWND_TOPMOST, IMAGE_ICON,
    KillTimer, LR_DEFAULTCOLOR, LoadImageW, GetSystemMetrics, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetMenuDefaultItem, SetTimer, SetWindowPos, ShowWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu,
    WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DROPFILES, WM_HOTKEY, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// A debug build gets its own icon and setting, apart from the installed app's.
const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("qr-send-tray-debug") } else { w!("qr-send-tray") };
const MUTEX: PCWSTR = if cfg!(debug_assertions) { w!("Local\\qr-send-tray-debug") } else { w!("Local\\qr-send-tray") };
const ICON_ID: u32 = 1;
const WM_ICON: u32 = WM_APP + 1;
/// The settings of direct.rs changed.
const WM_RELOAD: u32 = WM_APP + 2;
/// Something is in `NEWS`; wparam is how many bytes the phone still has to send.
const WM_ARRIVED: u32 = WM_APP + 3;
/// Files began to come in: popup.rs wants its timer.
const WM_MOVING: u32 = WM_APP + 4;
/// Something is in `CLICKS`.
const WM_CLICKED: u32 = WM_APP + 5;
/// Asks for a screenshot.
const WM_SHOT: u32 = WM_APP + 6;
const FOLLOW: usize = 1;
/// Tries the port again.
const RETRY: usize = 2;
/// Says what arrived, once nothing more follows.
const TELL: usize = 3;
/// Draws popup.rs.
const MOVING: usize = 4;
/// Size of the drop card at 100% scale.
const CARD: (i32, i32) = (210, 96);

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = if cfg!(debug_assertions) { "qr-send-debug" } else { "qr-send" };

// ---------------------------------------------------------------- the setting

/// The icon is on when Windows starts it at sign-in; there is no other place that remembers it.
pub fn enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(RUN_VALUE))
        .is_ok()
}

pub fn set_enabled(on: bool) -> std::io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    if on {
        let exe = std::env::current_exe()?;
        key.set_value(RUN_VALUE, &format!("\"{}\" --tray", exe.display()))?;
        start()
    } else {
        // Else it would silently listen again when the icon is turned on some day.
        let _ = direct::turn_off();
        quit();
        match key.delete_value(RUN_VALUE) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// Starts the icon's process; a second one closes itself.
fn start() -> std::io::Result<()> {
    Command::new(std::env::current_exe()?).arg("--tray").spawn().map(|_| ())
}

/// Asks a running icon to go away, so none is left behind next to the clock.
pub fn quit() {
    unsafe {
        if let Ok(window) = FindWindowW(CLASS, PCWSTR::null()) {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Asks a running icon to look at the settings of direct.rs again. One that is just starting
/// reads them by itself.
pub fn reload() {
    unsafe {
        if let Ok(window) = FindWindowW(CLASS, PCWSTR::null()) {
            let _ = PostMessageW(Some(window), WM_RELOAD, WPARAM(0), LPARAM(0));
        }
    }
}

// ---------------------------------------------------------------- news from the phone

/// The icon's window, for the server's threads.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static NEWS: Mutex<Vec<News>> = Mutex::new(Vec::new());
/// Buttons pressed in a notification.
static CLICKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A file or a text that came in without a window open.
#[derive(Clone)]
pub struct News {
    item: Arc<Item>,
    /// "the iPhone", or the name it was given.
    from: String,
    /// The file was on this PC already.
    same: bool,
    /// What was done with a text by itself.
    seen: bool,
    opened: bool,
    copied: bool,
}

impl News {
    pub fn new(item: Arc<Item>, who: &Caller, same: bool) -> News {
        News { item, from: who.name(), same, seen: false, opened: false, copied: false }
    }
}

/// A file was saved or a text came in; `left` bytes are still to follow.
pub fn arrived(news: News, left: u64) {
    NEWS.lock().unwrap().push(news);
    post(WM_ARRIVED, left.min(1) as usize);
}

/// Starts the timer of the card that shows files coming in.
pub fn moving() {
    post(WM_MOVING, 0);
}

fn post(message: u32, value: usize) {
    let window = HWND(WINDOW.load(Ordering::Relaxed) as _);
    unsafe {
        let _ = PostMessageW(Some(window), message, WPARAM(value), LPARAM(0));
    }
}

/// Texts are of use at once: a link may open by itself, and with a shared clipboard the text is
/// on it before the notification shows.
fn use_texts(window: HWND) {
    let share = settings::on(settings::CLIPBOARD);
    let mut last = None;
    for news in NEWS.lock().unwrap().iter_mut().filter(|n| !n.seen) {
        news.seen = true;
        if let Some(text) = &news.item.text {
            news.opened = receive::open_if_wanted(&news.item);
            news.copied = share;
            last = Some(text.clone());
        }
    }
    if let Some(text) = last.filter(|_| share) {
        paste::copy(window, &text);
    }
}

fn tell(window: HWND) {
    let news = std::mem::take(&mut *NEWS.lock().unwrap());
    let Some(last) = news.last().cloned() else { return };
    let files: Vec<&News> = news.iter().filter(|n| n.item.text.is_none()).collect();
    let from = &last.from;
    let id = TRAY.with(|t| t.told_number.replace(t.told_number.get() + 1));
    let word = |verb: &str| format!("{id}:{verb}");
    let mut buttons = Vec::new();
    let (title, text) = if files.is_empty() {
        buttons.push(("Copy", word("copy")));
        if last.item.link.is_some() {
            buttons.push(("Open", word("open")));
        }
        let title = match (last.item.link.is_some(), last.opened, last.copied) {
            (true, true, _) => format!("Link opened, from {from}"),
            (true, _, true) => format!("Link copied, from {from}"),
            (true, ..) => format!("Link from {from}"),
            (_, _, true) => format!("Text copied, from {from}"),
            _ => format!("Text from {from}"),
        };
        (title, last.item.name.clone())
    } else {
        let same = files.iter().filter(|n| n.same).count();
        match &files[..] {
            // Opening is for things to look at, not for programs.
            [one] if one.item.mime != "application/octet-stream" => buttons.push(("Open", word("open"))),
            _ => buttons.push(("Show", word("show"))),
        }
        buttons.push(("Copy", word("copy")));
        // Never something that was here before.
        if same == 0 {
            buttons.push(("Delete", word("delete")));
        }
        let title = match (files.len(), same) {
            (1, 1) => "On this PC already".to_string(),
            (1, _) => format!("Saved from {from}"),
            (n, same) if n == same => format!("{n} files, all on this PC already"),
            (n, 0) => format!("{n} files saved from {from}"),
            (n, same) => format!("{} files saved from {from}, {same} were here already", n - same),
        };
        let more = if files.len() > 1 { format!(" and {} more", files.len() - 1) } else { String::new() };
        (title, format!("{}{more}", files[0].item.name))
    };
    TRAY.with(|t| {
        if let Some(text) = news.iter().rev().find(|n| n.item.text.is_some()) {
            *t.last_text.borrow_mut() = Some(text.item.clone());
        }
        let mut told = t.told.borrow_mut();
        told.push((id, news.clone()));
        if told.len() > 20 {
            told.remove(0);
        }
    });
    let shown = toast::show(&title, &text, &word("body"), &buttons, |word| {
        CLICKS.lock().unwrap().push(word);
        post(WM_CLICKED, 0);
    });
    if shown.is_err() {
        balloon(window, &title, &text);
    }
}

/// The plain kind of notification, without buttons.
fn balloon(window: HWND, title: &str, text: &str) {
    let mut data = icon_data(window);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_NONE;
    let fill = |to: &mut [u16], text: &str| {
        let room = to.len() - 1;
        for (to, c) in to[..room].iter_mut().zip(text.encode_utf16()) {
            *to = c;
        }
    };
    fill(&mut data.szInfoTitle, title);
    fill(&mut data.szInfo, text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

/// A click on a notification: "<number>:<what>".
fn clicked(window: HWND, word: &str) {
    let Some((id, verb)) = word.split_once(':') else { return };
    let news = TRAY.with(|t| t.told.borrow().iter().find(|(n, _)| n.to_string() == id).map(|(_, news)| news.clone()));
    let Some(news) = news else { return };
    let files: Vec<PathBuf> = news.iter().filter(|n| n.item.text.is_none()).map(|n| n.item.path.clone()).collect();
    let text = news.iter().rev().map(|n| &*n.item).find(|it| it.text.is_some());
    match (verb, files.last(), text) {
        ("open", Some(file), _) => ui::open_link(&file.to_string_lossy()),
        ("open", None, Some(Item { link: Some(link), .. })) => ui::open_link(link),
        ("copy", Some(_), _) => {
            paste::copy_files(window, &files);
        }
        ("delete", Some(_), _) => recycle(&files),
        ("body" | "show", Some(file), _) => receive::show_in_explorer(Some(file)),
        (_, None, Some(Item { text: Some(text), .. })) => {
            paste::copy(window, text);
        }
        _ => {}
    }
}

/// To the Recycle Bin. Where there is none, Windows asks first.
fn recycle(files: &[PathBuf]) {
    let names: Vec<u16> = files.iter().flat_map(|f| f.as_os_str().encode_wide().chain([0])).chain([0]).collect();
    std::thread::spawn(move || unsafe {
        let mut task = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(names.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT).0 as u16,
            ..Default::default()
        };
        let _ = SHFileOperationW(&mut task);
    });
}

fn listen_for_key(window: HWND) {
    if !shot::listen(window) {
        balloon(window, "Ctrl+Alt+S is taken", "Another app uses it. The icon's menu has the screenshot too.");
    }
}

fn start_server(window: HWND) {
    unsafe {
        if direct::apply() {
            let _ = KillTimer(Some(window), RETRY);
        } else {
            SetTimer(Some(window), RETRY, 5000, None);
        }
    }
}

// ---------------------------------------------------------------- opening windows

fn open(arg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg(arg).spawn();
    }
}

/// Hands the files over through stdin: a command line holds only 32,767 characters.
pub fn open_with(files: &[PathBuf]) {
    let mut data = Vec::new();
    for file in files {
        data.extend(file.as_os_str().encode_wide().chain([0]).flat_map(u16::to_le_bytes));
    }
    let child = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--stdin").stdin(Stdio::piped()).spawn());
    if let Ok(mut child) = child
        && let Some(mut stdin) = child.stdin.take()
    {
        // On its own thread: the pipe is small and the new process needs a moment.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
    }
}

/// The other end of `open_with`.
pub fn read_paths() -> Vec<PathBuf> {
    let mut data = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut data);
    let units: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    units.split(|u| *u == 0).filter(|p| !p.is_empty()).map(|p| std::ffi::OsString::from_wide(p).into()).collect()
}

// ---------------------------------------------------------------- the icon

#[derive(Default)]
struct Tray {
    window: Cell<HWND>,
    /// Sent to every window when Explorer restarts and has forgotten all icons.
    taskbar_created: Cell<u32>,
    shown: Cell<bool>,
    /// Timer ticks since the mouse button was let go.
    released: Cell<u32>,
    /// What the last notifications were about, each with its number.
    told: RefCell<Vec<(u32, Vec<News>)>>,
    told_number: Cell<u32>,
    last_text: RefCell<Option<Arc<Item>>>,
}

thread_local! {
    static TRAY: Tray = Tray::default();
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn add_icon(window: HWND) {
    unsafe {
        let mut data = icon_data(window);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = WM_ICON;
        let side = GetSystemMetrics(SM_CXSMICON);
        if let Ok(module) = GetModuleHandleW(None)
            && let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, side, side, LR_DEFAULTCOLOR)
        {
            data.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(icon.0);
        }
        for (to, c) in data.szTip.iter_mut().zip(crate::setup::APP_NAME.encode_utf16()) {
            *to = c;
        }
        // At sign-in the taskbar may not be there yet.
        for _ in 0..20 {
            if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

pub fn run() {
    unsafe {
        let _mutex = CreateMutexW(None, false, MUTEX);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class =
            WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&class);
        // One window for everything: it gets the icon's messages, and it is the drop card.
        // Hidden most of the time.
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            &HSTRING::from(crate::setup::APP_NAME),
            WS_POPUP,
            0,
            0,
            CARD.0,
            CARD.1,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        DragAcceptFiles(window, true);
        TRAY.with(|t| {
            t.window.set(window);
            t.taskbar_created.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        });
        WINDOW.store(window.0 as isize, Ordering::Relaxed);
        add_icon(window);
        start_server(window);
        listen_for_key(window);
        toast::forget();
        // Mouse captures are rare (a click, a drag), so nothing runs while the PC is just used.
        SetWinEventHook(
            EVENT_SYSTEM_CAPTURESTART,
            EVENT_SYSTEM_CAPTURESTART,
            None,
            Some(capture_started),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        // Starting up touched pages that are not needed again.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
        direct::stop();
        toast::forget();
    }
}

/// Drag and drop (OLE) holds the mouse with a hidden window of this class.
unsafe extern "system" fn capture_started(_: HWINEVENTHOOK, _: u32, source: HWND, _: i32, _: i32, _: u32, _: u32) {
    let mut name = [0u16; 32];
    let n = unsafe { GetClassNameW(source, &mut name) } as usize;
    if String::from_utf16_lossy(&name[..n]).eq_ignore_ascii_case("CLIPBRDWNDCLASS") {
        TRAY.with(|t| {
            t.released.set(0);
            unsafe { SetTimer(Some(t.window.get()), FOLLOW, 60, None) };
        });
    }
}

fn icon_rect(window: HWND) -> Option<RECT> {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    };
    unsafe { Shell_NotifyIconGetRect(&id) }.ok()
}

/// One step of following a drag.
fn follow(window: HWND) {
    TRAY.with(|t| unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0.into()) >= 0 && GetAsyncKeyState(VK_RBUTTON.0.into()) >= 0 {
            // Let go. The dropped files may still be on their way, so hide a little later.
            t.released.set(t.released.get() + 1);
            if t.released.get() > 8 {
                let _ = KillTimer(Some(window), FOLLOW);
                hide(window);
            }
            return;
        }
        let mut mouse = POINT::default();
        let (Some(icon), Ok(())) = (icon_rect(window), GetCursorPos(&mut mouse)) else { return };
        let away = (icon.left - mouse.x).max(mouse.x - icon.right).max(icon.top - mouse.y).max(mouse.y - icon.bottom);
        let scale = GetDpiForWindow(window).max(96) as i32;
        let px = |n: i32| n * scale / 96;
        if t.shown.get() {
            if away > px(260) {
                hide(window);
            }
        } else if away < px(70) {
            show(window, icon, px(CARD.0), px(CARD.1));
        }
    });
}

/// Puts the card over the icon, reaching out of the taskbar so there is room to aim at.
fn show(window: HWND, icon: RECT, w: i32, h: i32) {
    unsafe {
        let middle = POINT { x: (icon.left + icon.right) / 2, y: (icon.top + icon.bottom) / 2 };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST), &mut info);
        let screen = info.rcMonitor;
        let x = (middle.x - w / 2).min(screen.right - w - 8).max(screen.left + 8);
        let y = (icon.bottom - h).min(screen.bottom - h).max(screen.top + 4);
        SetWindowRgn(window, Some(CreateRoundRectRgn(0, 0, w + 1, h + 1, h / 4, h / 4)), true);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        TRAY.with(|t| t.shown.set(true));
    }
}

fn hide(window: HWND) {
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    TRAY.with(|t| t.shown.set(false));
}

fn paint(window: HWND) {
    // The colours of theme.rs, in GDI's order.
    let rgb = |c: eframe::egui::Color32| COLORREF(c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16);
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut ps);
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        let h = area.bottom;
        let back = CreateSolidBrush(rgb(crate::theme::CARD));
        FillRect(dc, &area, back);
        let pen = CreatePen(PS_SOLID, (h / 48).max(1), rgb(crate::theme::ACCENT));
        let (old_pen, old_brush) = (SelectObject(dc, pen.into()), SelectObject(dc, back.into()));
        let inset = h / 14;
        let _ = RoundRect(dc, inset, inset, area.right - inset, h - inset, h / 6, h / 6);

        SetBkMode(dc, TRANSPARENT);
        let line = |text: &str, face: PCWSTR, height: i32, colour, top: i32, bottom: i32| {
            let font = CreateFontW(
                -height, 0, 0, 0, 400, 0, 0, 0, Default::default(), Default::default(), Default::default(), CLEARTYPE_QUALITY, 0,
                face,
            );
            let old = SelectObject(dc, font.into());
            SetTextColor(dc, rgb(colour));
            let mut at = RECT { left: 0, top, right: area.right, bottom };
            let mut text: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut at, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        };
        line("\u{E896}", w!("Segoe MDL2 Assets"), h / 4, crate::theme::ACCENT, h / 8, h / 2);
        line("Drop to send to iPhone", w!("Segoe UI"), h * 15 / 96, crate::theme::TEXT, h / 2, h * 7 / 8);

        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(back.into());
        let _ = EndPaint(window, &ps);
    }
}

fn menu(window: HWND, at: POINT) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Send to iPhone"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Receive from iPhone"));
        let _ = AppendMenuW(menu, MF_STRING, 5, w!("Screenshot to iPhone"));
        let text = TRAY.with(|t| t.last_text.borrow().clone());
        if text.is_some() {
            let _ = AppendMenuW(menu, MF_STRING, 4, w!("Copy the last text"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Turn off this icon"));
        let _ = SetMenuDefaultItem(menu, 1, 0);
        // Without this the menu stays open when clicking elsewhere.
        let _ = SetForegroundWindow(window);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        match picked.0 {
            1 => open("--open"),
            2 => open("--receive"),
            // After the menu has faded.
            5 => {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    post(WM_SHOT, 0);
                });
            }
            4 => {
                if let Some(text) = text.as_ref().and_then(|it| it.text.as_deref()) {
                    paste::copy(window, text);
                }
            }
            3 => {
                let _ = set_enabled(false);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ICON => match lparam.0 as u32 & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT => open("--open"),
                NIN_BALLOONUSERCLICK => {
                    let last = TRAY.with(|t| t.told.borrow().last().map(|(n, _)| format!("{n}:body")));
                    clicked(window, &last.unwrap_or_default());
                }
                WM_CONTEXTMENU => {
                    let point = POINT { x: wparam.0 as i16 as i32, y: (wparam.0 >> 16) as i16 as i32 };
                    menu(window, point);
                }
                _ => {}
            },
            WM_TIMER if wparam.0 == FOLLOW => follow(window),
            WM_TIMER if wparam.0 == RETRY => start_server(window),
            WM_TIMER if wparam.0 == TELL => {
                if popup::busy() {
                    // The next file is on its way already: say it once, at the end.
                    SetTimer(Some(window), TELL, 1500, None);
                    return LRESULT(0);
                }
                let _ = KillTimer(Some(window), TELL);
                popup::make_room();
                tell(window);
            }
            WM_MOVING => {
                SetTimer(Some(window), MOVING, 150, None);
            }
            WM_TIMER if wparam.0 == MOVING => {
                if !popup::tick() {
                    let _ = KillTimer(Some(window), MOVING);
                }
            }
            WM_RELOAD => {
                start_server(window);
                listen_for_key(window);
            }
            WM_CLICKED => {
                for word in std::mem::take(&mut *CLICKS.lock().unwrap()) {
                    clicked(window, &word);
                }
            }
            WM_HOTKEY | WM_SHOT => shot::begin(),
            WM_ARRIVED => {
                use_texts(window);
                // More on the way: wait for it, but not forever.
                SetTimer(Some(window), TELL, if wparam.0 > 0 { 20_000 } else { 1500 }, None);
            }
            WM_DROPFILES => {
                let drop = HDROP(wparam.0 as _);
                let files = dropped_files(drop);
                DragFinish(drop);
                hide(window);
                if !files.is_empty() {
                    open_with(&files);
                }
            }
            WM_PAINT => paint(window),
            WM_CLOSE => {
                let _ = DestroyWindow(window);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ if msg != 0 && msg == TRAY.with(|t| t.taskbar_created.get()) => add_icon(window),
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
        LRESULT(0)
    }
}

/// The icon was picked with the keyboard (NIN_SELECT | NINF_KEY).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
