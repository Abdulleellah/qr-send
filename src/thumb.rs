//! Small previews from Windows itself (the same ones Explorer shows), so photos, videos and
//! HEIC all work without decoding anything here. Other files get their icon.

use crate::Item;
use eframe::egui;
use std::path::Path;
use std::sync::Arc;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT};
use windows::core::HSTRING;

/// Asked size in pixels; enough for a 40-point square on a 200% screen.
const SIDE: i32 = 96;

pub fn load_in_background(items: Vec<Arc<Item>>) {
    std::thread::spawn(move || {
        // The shell's thumbnail handlers need COM on this thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for item in items {
            let _ = item.thumb.set(load(&item.path));
        }
    });
}

fn load(path: &Path) -> Option<egui::ColorImage> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: SIDE, cy: SIDE }, SIIGBF_RESIZETOFIT).ok()?;
        let image = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        image
    }
}

unsafe fn pixels(bitmap: HBITMAP) -> Option<egui::ColorImage> {
    unsafe {
        let mut bm = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        if GetObjectW(bitmap.into(), size, Some((&raw mut bm).cast())) == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, bitmap, 0, h as u32, Some(data.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if rows == 0 {
            return None;
        }
        // BGRA to RGBA. Many thumbnails have no alpha channel at all (all zero).
        let opaque = data.chunks_exact(4).all(|p| p[3] == 0);
        for p in data.chunks_exact_mut(4) {
            p.swap(0, 2);
            if opaque {
                p[3] = 255;
            }
        }
        Some(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &data))
    }
}
