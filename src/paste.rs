//! What Ctrl+V adds: copied files, text, or an image such as a screenshot (saved as a PNG in the
//! temp folder until the window closes).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{GENERIC_WRITE, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{HBITMAP, HPALETTE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR, IWICImagingFactory,
    WICBitmapEncoderNoCache, WICBitmapIgnoreAlpha, WICConvertBitmapSource,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_BITMAP, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_INSERT, VK_MENU, VK_SHIFT, VK_V};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_KEYDOWN};
use windows::core::{HSTRING, Result, w};

pub enum Pasted {
    Files(Vec<PathBuf>),
    Text(String),
}

/// What a connected iPhone may see of the clipboard.
pub enum Clip {
    Text(String),
    Png(Vec<u8>),
}

static PRESSED: AtomicBool = AtomicBool::new(false);

/// Looks at every message of the window's thread for Ctrl+V. egui only reports a paste when the
/// clipboard holds text or an image, and says nothing for copied files. The virtual key is the
/// same on an Arabic keyboard.
pub fn watch(msg: *const std::ffi::c_void) -> bool {
    let msg = unsafe { &*msg.cast::<MSG>() };
    if msg.message == WM_KEYDOWN {
        let key = msg.wParam.0 as u16;
        let down = |k: u16| unsafe { GetKeyState(k.into()) } < 0;
        let repeat = msg.lParam.0 & (1 << 30) != 0;
        let paste = (key == VK_V.0 && down(VK_CONTROL.0) && !down(VK_SHIFT.0) && !down(VK_MENU.0))
            || (key == VK_INSERT.0 && down(VK_SHIFT.0));
        if paste && !repeat {
            PRESSED.store(true, Ordering::Relaxed);
        }
    }
    false // Let the window handle the message as usual.
}

/// True once per Ctrl+V.
pub fn pressed() -> bool {
    PRESSED.swap(false, Ordering::Relaxed)
}

struct Open;

impl Open {
    fn new() -> Option<Open> {
        // Another app may be holding it for a moment.
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn read() -> Option<Pasted> {
    let _open = Open::new()?;
    unsafe {
        if let Ok(h) = GetClipboardData(CF_HDROP.0.into()) {
            let files = dropped_files(HDROP(h.0));
            if !files.is_empty() {
                return Some(Pasted::Files(files));
            }
        }
        // Before the image: Word and Excel put a picture of the copied text there as well.
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0.into()) {
            let bytes = global_bytes(h);
            let units: Vec<u16> =
                bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
            let text = String::from_utf16_lossy(&units);
            if !text.trim().is_empty() {
                return Some(Pasted::Text(text));
            }
        }
        // As a ready PNG when the app offers one (it keeps transparency), else the plain bitmap.
        let png = GetClipboardData(RegisterClipboardFormatW(w!("PNG"))).map(|h| global_bytes(h)).unwrap_or_default();
        if png.starts_with(b"\x89PNG\r\n\x1a\n") {
            let path = image_path()?;
            return std::fs::write(&path, png).ok().map(|()| Pasted::Files(vec![path]));
        }
        if let Ok(h) = GetClipboardData(CF_BITMAP.0.into()) {
            let path = image_path()?;
            return save_png(HBITMAP(h.0), &path).ok().map(|()| Pasted::Files(vec![path]));
        }
    }
    None
}

/// Text or a picture, but no files, and nothing from a password manager: those mark what they copy
/// with one of these formats. Without `whole`, a picture comes empty.
pub fn shareable(whole: bool) -> Option<Clip> {
    unsafe {
        for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] {
            if IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() {
                return None;
            }
        }
        if IsClipboardFormatAvailable(CF_HDROP.0.into()).is_ok() {
            return None;
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(history).is_ok() {
            let _open = Open::new()?;
            if GetClipboardData(history).is_ok_and(|h| global_bytes(h).iter().take(4).all(|b| *b == 0)) {
                return None;
            }
        }
        let has = |format: u32| IsClipboardFormatAvailable(format).is_ok();
        if !whole && !has(CF_UNICODETEXT.0.into()) {
            let picture = has(CF_BITMAP.0.into()) || has(RegisterClipboardFormatW(w!("PNG")));
            return picture.then(|| Clip::Png(Vec::new()));
        }
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    match read()? {
        Pasted::Text(text) => Some(Clip::Text(text.replace("\r\n", "\n"))),
        Pasted::Files(files) => {
            let data = std::fs::read(files.first()?).ok();
            for file in files {
                let _ = std::fs::remove_file(file);
            }
            data.map(Clip::Png)
        }
    }
}

/// Changes whenever something is copied.
pub fn clipboard_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Puts files on the clipboard, to paste in a folder or a chat.
pub fn copy_files(window: HWND, files: &[PathBuf]) -> bool {
    use std::os::windows::ffi::OsStrExt;
    // DROPFILES: where the names begin, a point, two flags, the last one for UTF-16.
    let mut data: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|n| n.to_le_bytes()).collect();
    for file in files {
        data.extend(file.as_os_str().encode_wide().chain([0]).flat_map(u16::to_le_bytes));
    }
    data.extend([0, 0]);
    put(window, CF_HDROP.0.into(), &data)
}

/// Puts text on the clipboard. `window` becomes its owner, which Windows wants to see.
pub fn copy(window: HWND, text: &str) -> bool {
    let data: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    put(window, CF_UNICODETEXT.0.into(), &data)
}

fn put(window: HWND, format: u32, data: &[u8]) -> bool {
    unsafe {
        if !(0..10).any(|n| {
            std::thread::sleep(Duration::from_millis(15 * n.min(1)));
            OpenClipboard(Some(window)).is_ok()
        }) {
            return false;
        }
        let _open = Open;
        let Ok(block) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
        let at = GlobalLock(block);
        if at.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), at.cast(), data.len());
        let _ = GlobalUnlock(block);
        EmptyClipboard().is_ok() && SetClipboardData(format, Some(HANDLE(block.0))).is_ok()
    }
}

/// The paths in a file drop, from the clipboard or dragged onto a window.
pub fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]))
            })
            .collect()
    }
}

unsafe fn global_bytes(h: HANDLE) -> Vec<u8> {
    unsafe {
        let h = HGLOBAL(h.0);
        let at = GlobalLock(h);
        if at.is_null() {
            return Vec::new();
        }
        let bytes = std::slice::from_raw_parts(at.cast::<u8>(), GlobalSize(h)).to_vec();
        let _ = GlobalUnlock(h);
        bytes
    }
}

pub unsafe fn save_png(bitmap: HBITMAP, path: &Path) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        // Screenshots often carry an alpha channel full of zeros, which would come out invisible.
        let source = wic.CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapIgnoreAlpha)?;
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, &source)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.WriteSource(&source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
}

pub fn images_root() -> PathBuf {
    std::env::temp_dir().join("qr-send")
}

pub fn images_dir() -> PathBuf {
    images_root().join(std::process::id().to_string())
}

/// e.g. "Image 2026-12-22 14.30.05.png", the name it gets on the phone.
pub fn image_path() -> Option<PathBuf> {
    let dir = images_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "Image {}-{:02}-{:02} {:02}.{:02}.{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{name}.png") } else { format!("{name} ({n}).png") }))
        .find(|p| !p.exists())
}

/// Deletes this window's pasted images, and those of windows that were killed long ago.
pub fn discard_images() {
    let _ = std::fs::remove_dir_all(images_dir());
    for entry in std::fs::read_dir(images_root()).into_iter().flatten().flatten() {
        let modified = entry.metadata().and_then(|m| m.modified());
        let age = modified.ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        if age.is_some_and(|d| d > Duration::from_secs(86400)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    // Only goes when empty.
    let _ = std::fs::remove_dir(images_root());
}
