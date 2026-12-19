# iPhone shortcut: "Save from PC"

One-time setup. In Photos mode the QR runs this shortcut, which saves the photos and videos straight into Photos.

1. Open **Shortcuts** → **+** → name it exactly **Save from PC**.
2. Add **Get Contents of URL** (الحصول على محتويات عنوان URL). Tap the URL field → **Shortcut Input** (مُدخل الاختصار).
3. Add **Split Text** (تقسيم النص) → by **New Lines** (أسطر جديدة).
4. Add **Repeat with Each** (تكرار مع كل), over the split text.
5. Inside the repeat: **Get Contents of URL** → URL = **Repeat Item** (عنصر التكرار).
6. Inside the repeat, under it: **Save to Photo Album** (حفظ في ألبوم الصور) → Recents.
7. Done.

First run: allow **Local Network** and **Photos** access when iOS asks.

The QR holds: `shortcuts://run-shortcut?name=Save%20from%20PC&input=text&text=<server>/list`.
`/list` returns one download URL per line, for photos and videos only (jpg, png, gif, heic, webp, mp4, mov, m4v).
Other files: switch the window to **Browser**.
