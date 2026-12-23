//! A screenshot of a part of the screen, straight to the QR: Ctrl+Alt+S (when that is turned on)
//! or the icon's menu. The screen is copied once and shown darkened in a window over everything,
//! where the mouse draws the part to send. Runs on the thread of the icon (tray.rs).

use crate::{paste, settings, theme, tray};
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_OVER, AlphaBlend, BLENDFUNCTION, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush,
    DeleteDC, DeleteObject, EndPaint, FillRect, FrameRect, GetDC, HBITMAP, HDC, HGDIOBJ, InvalidateRect, PAINTSTRUCT,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, UnregisterHotKey, VK_ESCAPE, VK_S,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, IDC_CROSS, LoadCursorW, RegisterClassW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, SetForegroundWindow, ShowWindow,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = if cfg!(debug_assertions) { w!("qr-send-shot-debug") } else { w!("qr-send-shot") };
const HOTKEY: i32 = 1;
/// A smaller part than this is a slip of the hand.
const LEAST: i32 = 6;

/// A picture in memory with something to draw on it.
struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}

impl Picture {
    unsafe fn new(like: HDC, w: i32, h: i32) -> Picture {
        unsafe {
            let dc = CreateCompatibleDC(Some(like));
            let bitmap = CreateCompatibleBitmap(like, w, h);
            Picture { dc, bitmap, old: SelectObject(dc, bitmap.into()) }
        }
    }

    /// Lets go of the bitmap, for someone else to delete.
    fn into_bitmap(self) -> HBITMAP {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
        }
        let bitmap = self.bitmap;
        std::mem::forget(self);
        bitmap
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

struct Choosing {
    window: HWND,
    screen: Picture,
    dark: Picture,
    size: (i32, i32),
    /// Where the button went down, and where the mouse is.
    from: Option<(i32, i32)>,
    to: (i32, i32),
}

impl Choosing {
    fn part(&self) -> Option<RECT> {
        let (a, b) = (self.from?, self.to);
        Some(RECT {
            left: a.0.min(b.0).clamp(0, self.size.0),
            top: a.1.min(b.1).clamp(0, self.size.1),
            right: a.0.max(b.0).clamp(0, self.size.0),
            bottom: a.1.max(b.1).clamp(0, self.size.1),
        })
    }
}

thread_local! {
    static CHOOSING: RefCell<Option<Choosing>> = const { RefCell::new(None) };
}

/// Takes or gives back the key, as the settings say. False: another app has it.
pub fn listen(window: HWND) -> bool {
    unsafe {
        let _ = UnregisterHotKey(Some(window), HOTKEY);
        !settings::on(settings::SHOT)
            || RegisterHotKey(Some(window), HOTKEY, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_S.0.into()).is_ok()
    }
}

pub fn begin() {
    if CHOOSING.with_borrow(|c| c.is_some()) {
        return;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let source = GetDC(None);
        let (screen, dark) = (Picture::new(source, w, h), Picture::new(source, w, h));
        let copied = BitBlt(screen.dc, 0, 0, w, h, Some(source), x, y, SRCCOPY).is_ok();
        ReleaseDC(None, source);
        if !copied {
            return;
        }
        // Black, with the screen shining through.
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 130, ..Default::default() };
        let black = CreateSolidBrush(COLORREF(0));
        FillRect(dark.dc, &RECT { left: 0, top: 0, right: w, bottom: h }, black);
        let _ = DeleteObject(black.into());
        let _ = AlphaBlend(dark.dc, 0, 0, w, h, screen.dc, 0, 0, w, h, blend);

        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("Screenshot to iPhone"),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        CHOOSING.set(Some(Choosing { window, screen, dark, size: (w, h), from: None, to: (0, 0) }));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));
    }
}

fn close() -> Option<Choosing> {
    // Taken out first: closing the window calls back in here.
    let choosing = CHOOSING.take()?;
    let _ = unsafe { DestroyWindow(choosing.window) };
    Some(choosing)
}

fn finish() {
    let Some(choosing) = close() else { return };
    let Some(part) = choosing.part() else { return };
    let (w, h) = (part.right - part.left, part.bottom - part.top);
    let cut = unsafe {
        let cut = Picture::new(choosing.screen.dc, w, h);
        let _ = BitBlt(cut.dc, 0, 0, w, h, Some(choosing.screen.dc), part.left, part.top, SRCCOPY);
        cut.into_bitmap().0 as isize
    };
    drop(choosing);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let bitmap = HBITMAP(cut as _);
        let saved = paste::image_path().filter(|path| paste::save_png(bitmap, path).is_ok());
        let _ = DeleteObject(bitmap.into());
        if let Some(path) = saved {
            tray::open_with(&[path]);
        }
    });
}

fn paint(window: HWND, c: &Choosing) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(window, &mut ps);
        let r = ps.rcPaint;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        // Put together aside, so the frame does not flicker.
        let both = Picture::new(screen, w.max(1), h.max(1));
        let _ = BitBlt(both.dc, 0, 0, w, h, Some(c.dark.dc), r.left, r.top, SRCCOPY);
        if let Some(p) = c.part() {
            let (left, top) = (p.left - r.left, p.top - r.top);
            let _ = BitBlt(both.dc, left, top, p.right - p.left, p.bottom - p.top, Some(c.screen.dc), p.left, p.top, SRCCOPY);
            let a = theme::ACCENT;
            let brush = CreateSolidBrush(COLORREF(a.r() as u32 | (a.g() as u32) << 8 | (a.b() as u32) << 16));
            for n in 1..=2 {
                let (right, bottom) = (p.right - r.left, p.bottom - r.top);
                FrameRect(both.dc, &RECT { left: left - n, top: top - n, right: right + n, bottom: bottom + n }, brush);
            }
            let _ = DeleteObject(brush.into());
        }
        let _ = BitBlt(screen, r.left, r.top, w, h, Some(both.dc), 0, 0, SRCCOPY);
        let _ = EndPaint(window, &ps);
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mouse = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
    /// Around the frame too.
    fn redraw(window: HWND, part: Option<RECT>) {
        if let Some(p) = part {
            let r = RECT { left: p.left - 3, top: p.top - 3, right: p.right + 3, bottom: p.bottom + 3 };
            let _ = unsafe { InvalidateRect(Some(window), Some(&r), false) };
        }
    }
    unsafe {
        match msg {
            WM_PAINT => {
                let painted = CHOOSING.with(|c| {
                    c.try_borrow().ok().and_then(|c| c.as_ref().map(|c| paint(window, c))).is_some()
                });
                if !painted {
                    return DefWindowProcW(window, msg, wparam, lparam);
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONDOWN => {
                CHOOSING.with_borrow_mut(|c| {
                    if let Some(c) = c {
                        c.from = Some(mouse);
                        c.to = mouse;
                    }
                });
                SetCapture(window);
            }
            WM_MOUSEMOVE => {
                let (before, after) = CHOOSING.with_borrow_mut(|c| match c {
                    Some(c) if c.from.is_some() => {
                        let before = c.part();
                        c.to = mouse;
                        (before, c.part())
                    }
                    _ => (None, None),
                });
                redraw(window, before);
                redraw(window, after);
            }
            WM_LBUTTONUP => {
                let part = CHOOSING.with_borrow_mut(|c| {
                    c.as_mut().and_then(|c| {
                        c.to = mouse;
                        c.part()
                    })
                });
                let _ = ReleaseCapture();
                match part {
                    Some(p) if p.right - p.left >= LEAST && p.bottom - p.top >= LEAST => finish(),
                    part => {
                        CHOOSING.with_borrow_mut(|c| {
                            if let Some(c) = c {
                                c.from = None;
                            }
                        });
                        redraw(window, part);
                    }
                }
            }
            WM_RBUTTONDOWN | WM_KILLFOCUS => {
                close();
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                close();
            }
            _ => return DefWindowProcW(window, msg, wparam, lparam),
        }
        LRESULT(0)
    }
}
