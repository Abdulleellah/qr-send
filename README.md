<p align="center"><img src="assets/icon_preview.png" width="96" alt=""></p>

# Send to iPhone

Send photos, videos, files, text and links from a Windows PC to an iPhone with a QR code, and photos, files and text back to the PC. No app on the iPhone: just the camera, plus one Shortcut if you want things saved straight into Photos.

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

In the window you can drop more files onto it (or click **Add or drop files**), and take a file off the list with ✕.

- **Paste (Ctrl+V)** adds copied files, a screenshot or copied image, text or a link.
- **Text or a link** (Ctrl+V or the **Text** button): the phone shows it with a **Copy** button. A single link on its own opens right after the scan.
- **Sent lately** (the clock button) lists the last 30 files that arrived, to send one again with a click. Only their paths are kept, on this PC; texts and links are not. **Clear** empties it.
- **Make a video smaller** (the arrows on a video over 20 MB): converts it to H.264, Full HD at most, before sending. The original is not touched. Useful to get a big one under the 1 GB that **Photos** takes.
- **Receive** is the other direction: scan, choose photos or files on the iPhone, and they are saved in *Downloads\From iPhone*. Text or a link typed on that page shows up in the window, to copy or open. Nothing is overwritten (a different second `a.jpg` becomes `a (2).jpg`), a file that was saved before is not saved again (**⚙ → Skip files saved before**), and a dropped connection carries on where it stopped.
- **Several people** (link under the QR): the same QR for everyone. The window shows how far each of them is, and stays open until you close it.
- **⚙ → Icon next to the clock** (off by default): click it to open the window, or drag files to it. It starts with Windows and only opens windows; no server runs behind it unless you turn on **Send without a QR**.
- **⚙ → Screenshot with Ctrl+Alt+S** (off by default): mark a part of the screen and its QR is there. Also in the icon's menu.
- **Send without a QR** (link under the **Receive** QR, off by default): connect an iPhone once, then send from its Home Screen or share menu whenever the PC is on ([setup](SHORTCUT_SETUP.md#send-to-pc-the-other-direction)). A small card above the clock shows the progress (not over a full-screen game or film), and a Windows notification says what arrived, with buttons to open, copy or delete it (delete means the Recycle Bin). Each iPhone or iPad has its own name and can be disconnected alone, under **⚙ → Connected devices**.
- **Leave for later** (link under the QR, after **⚙ → Can take files left for them**, off by default): the files wait on the PC, and a connected iPhone takes them from its Home Screen page whenever it likes.
- **⚙ → Share the clipboard** (off by default): a connected iPhone can take what was copied on the PC, and put text on the PC's clipboard, from its Home Screen page or [a shortcut](SHORTCUT_SETUP.md#the-clipboard-optional). What a password manager marks as private is never handed out.
- **⚙ → Received files**: choose the folder, and whether to keep everything together, sort by kind (photos, videos, files) or by month.
- **⚙ → Open links right away** (off by default): a link sent from a connected iPhone opens in the browser at once.
- **⚙ → Check the connection**: scan its QR to measure the speed both ways, and see what slows it down: a firewall rule, a Tailscale relay, or a slow Wi-Fi link.
- **⚙ → Save HEIC photos as JPG** (off by default): for photos received from the iPhone; date, place and colours are kept. Needs Windows' HEIF and HEVC extensions, else the HEIC stays as it is.

Pick **Photos** or **Browser** at the top, and the network at the bottom left:

| | |
|---|---|
| **Photos** | The QR runs the *Save from PC* shortcut, which saves photos and videos straight into Photos. Add it once: click **Get the shortcut** under the QR in the app, or open [`Save from PC.shortcut`](assets/Save%20from%20PC.shortcut) on the iPhone ([details](SHORTCUT_SETUP.md)). |
| **Browser** | The QR opens a download page in Safari (any file type: PDF, zip…), in Arabic or English to match the iPhone, with **Download all as a ZIP** when there are several (up to 4 GB). While a download runs, the page keeps the screen from locking. Adding a file over 1 GB switches to it by itself, as that is too big for the shortcut. Safari saves to the folder set in *Settings → Apps → Safari → Downloads*. |
| **Home Wi-Fi** | Fastest. The iPhone must be on the same network as the PC. |
| **Anywhere** | Through [Tailscale](https://tailscale.com): works on mobile data or any Wi-Fi while Tailscale is on, on both devices. |

## How it works

A tiny HTTP server (tiny_http) serves only the chosen files, under a random token in the URL. It runs only while the window has something to send or is on **Receive**, and stops when the window closes, once everything is downloaded, or after 20 idle minutes. A file counts as received once it is downloaded, not when the page previews it. Range requests are supported, so videos can be previewed and seeked in Safari. The window is egui.

**Send without a QR** is the exception: the icon's process then listens all the time, on a fixed port and under a 32-character key for each device, kept in `devices.txt` next to the exe. Such an address can only send to the PC. It reads from it only what you turn on: the files you left for it, and the clipboard. Disconnecting a device ends its address at once, and only its own. On home Wi-Fi the traffic is plain HTTP, like the rest of the app, so use it on networks you trust; over Tailscale it is encrypted.

## Build

`vendor/tiny_http` is tiny_http 0.12.0 with two fixes: connections arriving together could wait for ever, and an upload that was cut off took as much memory as was left of it.

Rust (windows-gnu or msvc) and `windres` (ships with MinGW) for the icon:

```powershell
cargo build --release
copy target\release\qr-send.exe dist\SendToIPhone-Setup.exe
```

The exe is its own installer: run with no files from outside `%LOCALAPPDATA%\Programs\qr-send`, it shows the setup window; `qr-send.exe --uninstall [--quiet]` removes it. For development, `install.ps1` / `uninstall.ps1` do the same from a checkout.

---

### بالعربي

أداة ترسل الصور والمقاطع والملفات من الكمبيوتر للآيفون بـ QR. نزّل `SendToIPhone-Setup.exe` من Releases وثبّته، بعدها كلك يمين على الملفات ← Send to ← iPhone (QR) وصوّر الكود بالكاميرا. وضع **Photos** يحفظ في الصور مباشرة عن طريق اختصار «Save from PC»: تثبّته من زر **Get the shortcut** تحت الـ QR في البرنامج، أو تفتح ملف `Save from PC.shortcut` على الآيفون، ووضع **Anywhere** يشتغل من أي نت عن طريق Tailscale. وتقدر تلصق بـ Ctrl+V صورة أو ملفات أو نص أو رابط، وتبويب **Receive** يستقبل من الآيفون ويحفظ في `Downloads\From iPhone`، ومن الترس تشغّل أيقونة جنب الساعة تسحب عليها الملفات. ومن **Send without a QR** تحت كود Receive تربط الآيفون مرة وحدة، وبعدها ترسل للكمبيوتر بدون كود. ومن الترس بعد: تختار مجلد الاستقبال وترتيبه، ولقطة شاشة بـ Ctrl+Alt+S، ومشاركة الحافظة، وملفات تتركها للآيفون ياخذها متى ما بغى، وفحص سرعة الاتصال. و**Several people** تحت الكود يخلي أكثر من شخص يصوّر نفس الكود.
