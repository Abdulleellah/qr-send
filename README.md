<p align="center"><img src="assets/icon_preview.png" width="96" alt=""></p>

# Send to iPhone

Send photos, videos, files, text and links from a Windows PC to an iPhone with a QR code, and photos and files back to the PC. No app on the iPhone: just the camera, plus one Shortcut if you want things saved straight into Photos.

## Install

Download `SendToIPhone-Setup.exe` from [Releases](../../releases) and double-click it → **Install**. It installs for the current user only (no admin) and adds:

- **Send to → iPhone (QR)** in the right-click menu (Windows 11: *Show more options* first)
- **Send to iPhone** in the Start menu (opens an empty window to drop or paste into)
- an entry in **Settings → Apps** to uninstall

Right after a first install, the setup window shows a QR that adds the *Save from PC* shortcut to the iPhone (scan, open, **Add Shortcut**).

**Updates:** the window checks this repo's latest release when it opens and shows *Update … available · Install* when there is one; there is also a *Check for updates* link.

## Use

1. Select files (or a folder) → right-click → **Send to → iPhone (QR)**.
2. Scan the QR with the iPhone camera.
3. Once the iPhone starts downloading, the QR gives way to the progress: percent, speed, time left and a tick per file. The window closes itself when everything has been received.

In the window you can drop more files onto it (or click **Add files**), and take a file off the list with ✕.

- **Paste (Ctrl+V)** adds copied files, a screenshot or copied image, text or a link.
- **Text or a link** (Ctrl+V or the **Text** button): the phone shows it with a **Copy** button. A single link on its own opens right after the scan.
- **Receive** is the other direction: scan, choose photos or files on the iPhone, and they are saved in *Downloads\From iPhone*. Nothing is overwritten (a second `a.jpg` becomes `a (2).jpg`), and a dropped connection carries on where it stopped.
- **⚙ → Icon next to the clock** (off by default): click it to open the window, or drag files to it. It starts with Windows and only opens windows; no server runs behind it.

Pick **Photos** or **Browser** at the top, and the network at the bottom left:

| | |
|---|---|
| **Photos** | The QR runs the *Save from PC* shortcut, which saves photos and videos straight into Photos. Add it once: click **Get it** under the QR in the app, or open [`Save from PC.shortcut`](assets/Save%20from%20PC.shortcut) on the iPhone ([details](SHORTCUT_SETUP.md)). |
| **Browser** | The QR opens a download page in Safari (any file type: PDF, zip…), in Arabic or English to match the iPhone. While a download runs, the page keeps the screen from locking. Adding a file over 1 GB switches to it by itself, as that is too big for the shortcut. Safari saves to the folder set in *Settings → Apps → Safari → Downloads*. |
| **Home Wi-Fi** | Fastest. The iPhone must be on the same network as the PC. |
| **Anywhere** | Through [Tailscale](https://tailscale.com): works on mobile data or any Wi-Fi while Tailscale is on, on both devices. |

## How it works

A tiny HTTP server (tiny_http) serves only the chosen files, under a random token in the URL. It runs only while the window has something to send or is on **Receive**, and stops when the window closes, once everything is downloaded, or after 20 idle minutes. A file counts as received once it is downloaded, not when the page previews it. Range requests are supported, so videos can be previewed and seeked in Safari. The window is egui.

## Build

Rust (windows-gnu or msvc) and `windres` (ships with MinGW) for the icon:

```powershell
cargo build --release
copy target\release\qr-send.exe dist\SendToIPhone-Setup.exe
```

The exe is its own installer: run with no files from outside `%LOCALAPPDATA%\Programs\qr-send`, it shows the setup window; `qr-send.exe --uninstall [--quiet]` removes it. For development, `install.ps1` / `uninstall.ps1` do the same from a checkout.

---

### بالعربي

أداة ترسل الصور والمقاطع والملفات من الكمبيوتر للآيفون بـ QR. نزّل `SendToIPhone-Setup.exe` من Releases وثبّته، بعدها كلك يمين على الملفات ← Send to ← iPhone (QR) وصوّر الكود بالكاميرا. وضع **Photos** يحفظ في الصور مباشرة عن طريق اختصار «Save from PC»: تثبّته من زر **Get it** تحت الـ QR في البرنامج، أو تفتح ملف `Save from PC.shortcut` على الآيفون، ووضع **Anywhere** يشتغل من أي نت عن طريق Tailscale. وتقدر تلصق بـ Ctrl+V صورة أو ملفات أو نص أو رابط، وتبويب **Receive** يستقبل من الآيفون ويحفظ في `Downloads\From iPhone`، ومن الترس تشغّل أيقونة جنب الساعة تسحب عليها الملفات.
