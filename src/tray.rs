//! The optional icon next to the clock. It is a separate process (`qr-send.exe --tray`) made of
//! plain Win32 calls: no window toolkit, no graphics device, no server. It sleeps until it is
//! clicked or files are dragged to it, and then starts a normal window.
//!
//! Windows does not let a tray icon take dropped files itself. So when a drag begins anywhere, a
//! timer follows the mouse, and near the icon a small card appears over it to drop on.

use crate::paste::dropped_files;
use std::cell::Cell;
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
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
    DragAcceptFiles, DragFinish, HDROP, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NIN_SELECT, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    EVENT_SYSTEM_CAPTURESTART, FindWindowW, GetClassNameW, GetClientRect, GetCursorPos, GetMessageW, HWND_TOPMOST, IMAGE_ICON,
    KillTimer, LR_DEFAULTCOLOR, LoadImageW, GetSystemMetrics, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetMenuDefaultItem, SetTimer, SetWindowPos, ShowWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu,
    WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DROPFILES, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

const CLASS: PCWSTR = w!("qr-send-tray");
const ICON_ID: u32 = 1;
const WM_ICON: u32 = WM_APP + 1;
const FOLLOW: usize = 1;
/// Size of the drop card at 100% scale.
const CARD: (i32, i32) = (210, 96);

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "qr-send";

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

// ---------------------------------------------------------------- opening windows

fn open(arg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe).arg(arg).spawn();
    }
}

/// Hands the files over through stdin: a command line holds only 32,767 characters.
fn open_with(files: &[PathBuf]) {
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
        let _mutex = CreateMutexW(None, false, w!("Local\\qr-send-tray"));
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
        add_icon(window);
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
                WM_CONTEXTMENU => {
                    let point = POINT { x: wparam.0 as i16 as i32, y: (wparam.0 >> 16) as i16 as i32 };
                    menu(window, point);
                }
                _ => {}
            },
            WM_TIMER if wparam.0 == FOLLOW => follow(window),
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
