# iPhone shortcut: "Save from PC"

One-time setup. In **Photos** mode the QR runs this shortcut, which saves the photos and videos straight into Photos.

## The easy way: add the ready-made shortcut

- **When installing:** after **Install**, the setup window shows a QR for it. Scan it, open the file, tap **Add Shortcut**.
- **From the app:** in the Send to iPhone window, under the QR, click **No shortcut on the iPhone yet? Get it**. Scan the new QR, open the file, tap **Add Shortcut**. (The Safari download page has the same link.)
- **From GitHub:** download [`assets/Save from PC.shortcut`](assets/Save%20from%20PC.shortcut) on the iPhone and open it.

Videos over 1 GB are left out of Photos mode: the shortcut holds the whole file in memory and iOS stops it. Send those with **Browser**.

The file is exported from Shortcuts and signed by Apple, so iOS accepts it. Its name must stay **Save from PC**.

## Or build it by hand (Arabic iOS names in brackets)

1. **Shortcuts** → **+** → name it exactly **Save from PC**.
2. **Get Contents of URL** (إحضار المحتويات من رابط) → URL = **Shortcut Input** (إدخال الاختصار). Leave the method on GET.
3. **Split Text** (تقسيم النص) → by **New Lines** (أسطر جديدة).
4. **Repeat with Each** (تكرار مع كل عنصر من) → over **Split Text**.
5. Inside the repeat: **Get Contents of URL** → URL = **Repeat Item** (تكرار العنصر) only.
6. Inside the repeat, under it: **Save to Photo Album** (حفظ في ألبوم الصور) → Recents (الحديثة).
7. Optional, after **End Repeat** (إنهاء التكرار): **Open App** (فتح التطبيق) → Photos, to land in Photos when it is done.

## First run

Allow **Local Network** and **Photos** access when iOS asks.

## How it is called

The QR holds `shortcuts://run-shortcut?name=Save%20from%20PC&input=text&text=<server>/list`.
`/list` returns one download URL per line, for photos and videos only (jpg, png, gif, heic, webp, mp4, mov, m4v), using the same address the phone reached the PC on (home Wi-Fi or Tailscale). Other files: switch the window to **Browser**.
