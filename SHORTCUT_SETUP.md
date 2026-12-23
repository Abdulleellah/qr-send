# iPhone shortcut: "Save from PC"

One-time setup. In **Photos** mode the QR runs this shortcut, which saves the photos and videos straight into Photos.

## The easy way: add the ready-made shortcut

- **When installing:** after **Install**, the setup window shows a QR for it. Scan it, open the file, tap **Add Shortcut**.
- **From the app:** in the Send to iPhone window, under the QR, click **Get the shortcut**. Scan the new QR, open the file, tap **Add Shortcut**. (The Safari download page has the same link.)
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

# "Send to PC": the other direction

Sends photos and files to the PC from the share menu, without a QR. Turn on **Receive → Send without a QR next time → Turn on** in the window, then scan the QR it shows. The page has two ways, use one or both:

- **Home Screen:** tap **Open the page**, then Share → **Add to Home Screen**. Any size, and it carries on after a dropped connection.
- **Share menu:** tap **Copy address and get the shortcut**, open the file and tap **Add Shortcut**. Then tap **⋯** on **Send to PC** in Shortcuts and paste the address into the empty URL field.

The same shortcut, built by hand (Arabic iOS names in brackets):

1. **Shortcuts** → **+** → name it **Send to PC**.
2. ⓘ → **Show in Share Sheet** (إظهار في صفحة المشاركة), types Images, Media and Files.
3. **Repeat with Each** (تكرار مع كل عنصر من) over **Shortcut Input** (إدخال الاختصار).
4. Inside the repeat: **Get Contents of URL** (إحضار المحتويات من) → paste the address on its own; delete any variable already in the field. Method (الطريقة) **POST**, Request Body (طلب النص) **File** (الملف), and for **File** pick **Repeat Item** (تكرار العنصر), not Repeat Index (دالة التكرار).
5. After **End Repeat**: **Show Notification** (إظهار إشعار).
6. Try it from Photos: a photo → Share → **Send to PC**. The play button has no photo to send.

Photos may arrive as `From iPhone.jpg` and so on. To keep their own names, use Request Body **Form** instead, with a **File** field named `file` holding **Repeat Item**.

The address belongs to one PC, and the app cannot fill it in: changing a signed shortcut breaks its signature, and iOS only adds signed ones. A shortcut holds each file in memory: send very large videos from the Home Screen page.

## The clipboard (optional)

With **⚙ → Share the clipboard** on, the Home Screen page shows what was copied on the PC, and text sent from that page goes onto the PC's clipboard. For a button that copies the PC's clipboard, tap **Copy the clipboard address** on the pairing page and build a shortcut with it:

1. **Get Contents of URL** (إحضار المحتويات من) → paste the address, Method GET.
2. **Copy to Clipboard** (نسخ إلى الحافظة) with its result.
