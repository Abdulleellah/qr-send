//! HEIC photos to JPG and big videos to smaller ones, both with what Windows brings along.

use crate::receive::{place, split_ext};
use crate::{Item, Shared, paste, settings, thumb};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows::Foundation::IReference;
use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, IWICImagingFactory,
    WICBitmapEncoderNoCache, WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::StructuredStorage::{PROPBAG2, PROPVARIANT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Error, HSTRING, Interface, PWSTR, Result, w};
use windows_collections::IIterable;
use windows_future::{AsyncActionProgressHandler, AsyncStatus};

// ---------------------------------------------------------------- photos

/// A photo that just came in: as JPG when it is a HEIC and the setting asks for that. Without
/// Windows' HEIC support, or when anything goes wrong, the original simply stays.
pub fn received(path: PathBuf) -> PathBuf {
    let heic = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("heic") || e.eq_ignore_ascii_case("heif"));
    if !heic || !settings::on(settings::HEIC) {
        return path;
    }
    let Some((dir, name)) = path.parent().zip(path.file_name()) else { return path };
    let name = name.to_string_lossy();
    let part = dir.join(format!("{name}.{}", crate::receive::PART_EXT));
    let made = heic_to_jpg(&path, &part)
        .map_err(std::io::Error::from)
        .and_then(|()| {
            // Keeps its place when sorted by date.
            if let Ok(when) = std::fs::metadata(&path).and_then(|m| m.modified()) {
                let _ = std::fs::File::options().write(true).open(&part).and_then(|f| f.set_modified(when));
            }
            place(&part, dir, &format!("{}.jpg", split_ext(&name).0))
        });
    match made {
        Ok(jpg) => {
            let _ = std::fs::remove_file(&path);
            jpg
        }
        Err(_) => {
            let _ = std::fs::remove_file(&part);
            path
        }
    }
}

fn heic_to_jpg(from: &Path, to: &Path) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let name = HSTRING::from(from.as_os_str());
        let decoder = wic.CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let photo = decoder.GetFrame(0)?;
        let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, &photo)?;

        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(to.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(Error::empty)?;
        if let Some(options) = &options {
            let mut name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
            let quality = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            options.Write(1, &quality, &VARIANT::from(0.92f32))?;
        }
        frame.Initialize(options.as_ref())?;
        let (mut width, mut height) = (0, 0);
        pixels.GetSize(&mut width, &mut height)?;
        frame.SetSize(width, height)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;

        // iPhone photos are in wide colour; without the profile they would look washed out.
        // The HEIC decoder does not say how many there are when asked with an empty list.
        let mut colours = [Some(wic.CreateColorContext()?), Some(wic.CreateColorContext()?)];
        let mut count = 0;
        if photo.GetColorContexts(&mut colours, &mut count).is_ok() && count > 0 {
            let _ = frame.SetColorContexts(&colours[..colours.len().min(count as usize)]);
        }
        // Date, camera and place.
        if let (Ok(old), Ok(new)) = (photo.GetMetadataQueryReader(), frame.GetMetadataQueryWriter()) {
            let mut block = PROPVARIANT::default();
            if old.GetMetadataByName(w!("/ifd"), &mut block).is_ok()
                && new.SetMetadataByName(w!("/app1/ifd"), &block).is_ok()
            {
                // Windows hands the pixels out the right way up already.
                let upright = PROPVARIANT::from(1u16);
                let _ = new.SetMetadataByName(w!("/app1/ifd/{ushort=274}"), &upright);
            }
        }
        frame.WriteSource(&pixels, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
}

// ---------------------------------------------------------------- videos

const FRAME_RATE: &str = "System.Video.FrameRate";

/// Smaller files are not worth the wait.
const WORTH_IT: u64 = 20_000_000;

/// Whether the window offers to make this one smaller.
pub fn can_shrink(item: &Item) -> bool {
    item.mime.starts_with("video/") && item.size > WORTH_IT && item.was.is_none()
}

enum Stop {
    Cancelled,
    Because(&'static str),
}

impl From<Error> for Stop {
    fn from(_: Error) -> Stop {
        Stop::Because("Could not be made smaller")
    }
}

/// Makes a smaller copy in the temp folder, which then takes the video's place on the list. Until
/// then the phone does not see the video at all.
pub fn shrink(sh: &Arc<Shared>, id: usize) {
    let Some(item) = sh.item(id) else { return };
    {
        let mut p = sh.progress.lock().unwrap();
        let f = &mut p.files[id];
        if f.making.is_some() || f.sent > 0 {
            return;
        }
        f.making = Some(0.0);
        f.note = None;
    }
    let sh = sh.clone();
    thread::spawn(move || {
        let note = match smaller(&sh, id, &item) {
            Ok(path) => {
                let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                if size > 0 && size < item.size {
                    let new = Arc::new(Item { was: Some((item.path.clone(), item.size)), ..Item::file(path, size) });
                    sh.append(vec![new.clone()]);
                    sh.remove(id);
                    thumb::load_in_background(vec![new]);
                    return;
                }
                let _ = std::fs::remove_file(path);
                "Already as small as it gets"
            }
            Err(Stop::Because(why)) => why,
            Err(Stop::Cancelled) => return,
        };
        let mut p = sh.progress.lock().unwrap();
        p.files[id].making = None;
        p.files[id].note = Some(note);
    });
}

/// Full HD at most, never larger than it was, with even sides.
fn target_size(width: u32, height: u32) -> (u32, u32) {
    let scale = (1920.0 / width.max(height) as f64).min(1.0);
    let even = |n: u32| ((n as f64 * scale / 2.0).round() as u32 * 2).max(2);
    (even(width), even(height))
}

/// Bits per second that still look good on a phone: 6 million for Full HD at 30 frames.
fn target_bitrate(width: u32, height: u32, frames: f64) -> u32 {
    let area = width as f64 * height as f64 / (1920.0 * 1080.0);
    (6e6 * area.powf(0.75) * if frames > 40.0 { 1.5 } else { 1.0 }).max(700e3) as u32
}

fn smaller(sh: &Shared, id: usize, item: &Item) -> std::result::Result<PathBuf, Stop> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let source = StorageFile::GetFileFromPathAsync(&HSTRING::from(item.path.as_os_str()))?.join()?;
    let about = MediaEncodingProfile::CreateFromFileAsync(&source)?.join()?.Video()?;
    let properties = source.Properties()?.GetVideoPropertiesAsync()?.join()?;
    let seconds = properties.Duration()?.Duration as f64 / 1e7;
    // In frames per 1000 seconds. For MKV files this is right where the profile is not.
    let name: IIterable<HSTRING> = vec![HSTRING::from(FRAME_RATE)].into();
    let found = properties.RetrievePropertiesAsync(&name)?.join()?.Lookup(&HSTRING::from(FRAME_RATE));
    let (over, under) = match found.and_then(|v| v.cast::<IReference<u32>>()?.Value()) {
        Ok(rate) if rate > 0 => (rate, 1000),
        _ => (about.FrameRate()?.Numerator()?, about.FrameRate()?.Denominator()?),
    };
    let frames = if over > 0 && under > 0 { over as f64 / under as f64 } else { 30.0 };
    let (width, height) = (about.Width()?, about.Height()?);
    if width == 0 || height == 0 || seconds < 0.1 {
        return Err(Stop::Because("Could not be made smaller"));
    }
    let (w, h) = target_size(width, height);
    let bitrate = target_bitrate(w, h, frames);
    let expected = (bitrate as f64 + 160e3) * seconds / 8.0;
    if expected > item.size as f64 * 0.8 {
        return Err(Stop::Because("Already as small as it gets"));
    }

    static NEXT: AtomicU32 = AtomicU32::new(0);
    // A folder of its own, so the file keeps its name.
    let dir = paste::images_dir().join(format!("video{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).map_err(|_| Stop::Because("Could not be made smaller"))?;
    let mut free = 0u64;
    let known = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None) };
    if known.is_ok() && (free as f64) < expected * 1.3 {
        return Err(Stop::Because("Not enough space on this PC"));
    }

    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
    let video = profile.Video()?;
    video.SetWidth(w)?;
    video.SetHeight(h)?;
    video.SetBitrate(bitrate)?;
    if over > 0 && under > 0 {
        video.FrameRate()?.SetNumerator(over)?;
        video.FrameRate()?.SetDenominator(under)?;
    }
    let name = format!("{}.mp4", split_ext(&item.name).0);
    let result = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir.as_os_str()))?
        .join()?
        .CreateFileAsync(&HSTRING::from(name.as_str()), CreationCollisionOption::ReplaceExisting)?
        .join()?;
    let coder = MediaTranscoder::new()?;
    coder.SetHardwareAccelerationEnabled(true)?;
    let ready = coder.PrepareFileTranscodeAsync(&source, &result, &profile)?.join()?;
    if !ready.CanTranscode()? {
        return Err(Stop::Because("Windows cannot read this video"));
    }
    let work = ready.TranscodeAsync()?;
    let percent = Arc::new(AtomicU32::new(0));
    let to = percent.clone();
    work.SetProgress(&AsyncActionProgressHandler::new(move |_, p: windows::core::Ref<f64>| {
        to.store((*p * 10.0) as u32, Ordering::Relaxed);
        Ok(())
    }))?;
    while work.Status()? == AsyncStatus::Started {
        thread::sleep(Duration::from_millis(100));
        sh.touch();
        let mut p = sh.progress.lock().unwrap();
        if p.files[id].removed {
            drop(p);
            let _ = work.Cancel();
            for _ in 0..50 {
                if std::fs::remove_dir_all(&dir).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            return Err(Stop::Cancelled);
        }
        p.files[id].making = Some(percent.load(Ordering::Relaxed) as f32 / 1000.0);
    }
    work.GetResults()?;
    Ok(dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_targets() {
        assert_eq!(target_size(3840, 2160), (1920, 1080));
        assert_eq!(target_size(2160, 3840), (1080, 1920));
        assert_eq!(target_size(1280, 720), (1280, 720));
        assert_eq!(target_size(2532, 1171), (1920, 888));
        assert_eq!(target_bitrate(1920, 1080, 30.0), 6_000_000);
        assert_eq!(target_bitrate(1920, 1080, 60.0), 9_000_000);
        assert!(target_bitrate(1280, 720, 30.0) < 4_000_000);
    }
}
