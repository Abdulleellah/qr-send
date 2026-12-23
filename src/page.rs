//! The pages the iPhone sees after scanning: files and text from the PC, the page that sends
//! photos, files and text to the PC, and the one that connects the iPhone for good. In Arabic or English, to match the iPhone.

use crate::{Caller, SHORTCUT_NAME, Shared, direct, html_escape, human, outbox, paste, percent_encode, settings, zip};

pub struct Lang {
    code: &'static str,
    dir: &'static str,
    title: &'static str,
    heading: &'static str,
    files: &'static str,
    download: &'static str,
    /// Tips; `{shortcut}` is replaced by the shortcut's URL.
    tips: &'static str,
    /// Banner while the screen is kept on during a download, and once everything is in.
    awake: &'static str,
    finished: &'static str,
    /// The PC went away before the page saw everything finish.
    cut: &'static str,
    /// A download stopped halfway; Safari can carry on with it.
    paused: &'static str,
    // Text and links.
    text: &'static str,
    link: &'static str,
    copy: &'static str,
    copied: &'static str,
    open: &'static str,
    // The page that sends to the PC.
    send_heading: &'static str,
    send_sub: &'static str,
    choose: &'static str,
    send_tips: &'static str,
    send_awake: &'static str,
    send_done: &'static str,
    waiting: &'static str,
    preparing: &'static str,
    saved: &'static str,
    retrying: &'static str,
    lost: &'static str,
    closed: &'static str,
    no_space: &'static str,
    not_saved: &'static str,
    retry: &'static str,
    /// Every file in one ZIP.
    zip: &'static str,
    // Text to the PC.
    text_hint: &'static str,
    send_text: &'static str,
    text_sent: &'static str,
    text_failed: &'static str,
    text_long: &'static str,
    // The page that connects an iPhone for good.
    pair_title: &'static str,
    pair_heading: &'static str,
    pair_sub: &'static str,
    home_title: &'static str,
    home_text: &'static str,
    home_open: &'static str,
    share_title: &'static str,
    share_text: &'static str,
    copy_address: &'static str,
    get_shortcut: &'static str,
    share_steps: &'static str,
    pair_wait: &'static str,
    pair_name: &'static str,
    pair_ip: &'static str,
    /// A file the PC had already.
    same: &'static str,
    // The name of a device.
    name_title: &'static str,
    name_text: &'static str,
    name_saved: &'static str,
    save: &'static str,
    // Taking things from the PC.
    take_title: &'static str,
    take_text: &'static str,
    copy_clip: &'static str,
    pc_title: &'static str,
    pc_none: &'static str,
    pc_photos: &'static str,
    pc_open: &'static str,
    clip_title: &'static str,
    clip_none: &'static str,
    clip_image: &'static str,
    // The connection check.
    test_title: &'static str,
    test_sub: &'static str,
    test_down: &'static str,
    test_up: &'static str,
    test_ping: &'static str,
    test_wait: &'static str,
    test_again: &'static str,
    test_failed: &'static str,
}

impl Lang {
    pub fn arabic(&self) -> bool {
        self.code == "ar"
    }
}

pub fn saved_on_pc(l: &Lang) -> &'static str {
    l.send_done
}

pub fn no_space(l: &Lang) -> &'static str {
    l.no_space
}

pub fn not_saved(l: &Lang) -> &'static str {
    l.not_saved
}

pub const AR: Lang = Lang {
    code: "ar",
    dir: "rtl",
    title: "من الكمبيوتر",
    heading: "ملفات من الكمبيوتر",
    files: "ملف",
    download: "تحميل",
    tips: "• <b>الصور:</b> اضغط مطوّل على الصورة ← «إضافة إلى الصور».<br>\
• <b>المقاطع والملفات:</b> «تحميل» يحفظها في تطبيق الملفات ← التنزيلات، ومن هناك زر المشاركة ← «حفظ الفيديو».<br>\
• <b>تبي تنحفظ في الصور مباشرة؟</b> <a href=\"{shortcut}\" style=\"color:var(--acc)\">ثبّت اختصار Save from PC</a> مرة وحدة، وبعدها اختر Photos في الكمبيوتر.",
    awake: "الشاشة بتبقى شغالة لين يخلص التحميل · خل الصفحة مفتوحة",
    finished: "خلص التحميل ✓",
    cut: "انقطع الاتصال بالكمبيوتر · خل الصفحة مفتوحة",
    paused: "وقف التحميل · افتح التنزيلات في Safari واضغط ↻ ويكمل من مكانه",
    text: "نص",
    link: "رابط",
    copy: "نسخ",
    copied: "انتسخ ✓",
    open: "فتح",
    send_heading: "إرسال للكمبيوتر",
    send_sub: "اختر صور أو مقاطع أو ملفات، وتنحفظ في الكمبيوتر مباشرة.",
    choose: "اختر صور أو ملفات",
    send_tips: "• تنحفظ في الكمبيوتر في مجلد الاستقبال، وهو From iPhone داخل Downloads إلا إذا غيّرته.<br>\
• خل الصفحة مفتوحة لين يخلص الإرسال. لو انقطع الاتصال يكمل من نفس المكان.",
    send_awake: "الشاشة بتبقى شغالة لين يخلص الإرسال · خل الصفحة مفتوحة",
    send_done: "وصلت كلها للكمبيوتر ✓",
    waiting: "بالانتظار",
    preparing: "جاري الإرسال…",
    saved: "انحفظ ✓",
    retrying: "انقطع الاتصال، يحاول مرة ثانية…",
    lost: "الكمبيوتر مو متصل · يكمل من مكانه أول ما يرجع الاتصال",
    closed: "الاستقبال مقفل في الكمبيوتر. افتح Receive وامسح الكود من جديد",
    no_space: "ما فيه مساحة كافية في الكمبيوتر",
    not_saved: "ما قدر الكمبيوتر يحفظ الملف",
    retry: "إعادة",
    zip: "تحميل الكل في ملف ZIP",
    text_hint: "أو اكتب أو الصق نص أو رابط",
    send_text: "إرسال النص",
    text_sent: "وصل للكمبيوتر ✓",
    text_failed: "ما وصل، تأكد من الاتصال وجرب مرة ثانية",
    text_long: "النص طويل مرة، أرسله كملف",
    pair_title: "ربط الآيفون",
    pair_heading: "أرسل للكمبيوتر بدون كود",
    pair_sub: "اختر طريقة وحدة أو الثنتين. تسويها مرة وحدة بس.",
    home_title: "١. صفحة على الشاشة الرئيسية",
    home_text: "افتح الصفحة، ثم زر المشاركة ← «إضافة إلى الشاشة الرئيسية». بعدها افتحها أي وقت وأرسل صور أو ملفات أو نص، بأي حجم.",
    home_open: "افتح الصفحة",
    share_title: "٢. زر في قائمة المشاركة",
    share_text: "ترسل من تطبيق الصور مباشرة. الاختصار جاهز، وما ينقصه إلا عنوان كمبيوترك تلصقه مرة وحدة:",
    copy_address: "نسخ العنوان بس",
    get_shortcut: "نسخ العنوان وتحميل الاختصار",
    share_steps: "<li>اضغط الزر، ووافق على التحميل.</li>\
<li>افتح الملف من تنزيلات سفاري، واضغط <b>إضافة الاختصار</b>.</li>\
<li>في تطبيق الاختصارات اضغط <b>⋯</b> على <b>Send to PC</b>، والصق العنوان في خانة الرابط الفاضية جنب <b>إحضار المحتويات من</b>، ثم احفظ.</li>\
<li>جربه من تطبيق الصور: صورة ← مشاركة ← <b>Send to PC</b>، مو من زر التشغيل. لو سألك عن الاتصال، اختر <b>سماح</b>.</li>",
    pair_wait: "لحظة، يختار أفضل عنوان…",
    pair_name: "العنوان باسم الكمبيوتر، فيبقى شغال حتى لو تغير الـ IP.",
    pair_ip: "العنوان مربوط بالـ IP الحالي. لو تغير، اربط الآيفون من جديد.",
    same: "موجود في الكمبيوتر من قبل ✓",
    name_title: "اسم هذا الجهاز",
    name_text: "يطلع في الكمبيوتر مع كل شي ترسله، وتقدر تفصل كل جهاز لحاله.",
    name_saved: "انحفظ الاسم ✓",
    save: "حفظ",
    take_title: "٣. خذ من الكمبيوتر",
    take_text: "الملفات اللي تجهزها في الكمبيوتر والحافظة تلقاها فوق في نفس الصفحة اللي على الشاشة الرئيسية. ولو تبي اختصار ينسخ حافظة الكمبيوتر: سو اختصار جديد فيه <b>إحضار المحتويات من</b> مع هذا العنوان، وبعده <b>نسخ إلى الحافظة</b>.",
    copy_clip: "نسخ عنوان الحافظة",
    pc_title: "جاهزة لك من الكمبيوتر",
    pc_none: "ما فيه ملفات تنتظرك. من الكمبيوتر اضغط «Leave for later» تحت الكود.",
    pc_photos: "حفظ في الصور",
    pc_open: "عرض الملفات",
    clip_title: "حافظة الكمبيوتر",
    clip_none: "ما فيه نص أو صورة في الحافظة",
    clip_image: "اضغط مطوّل على الصورة عشان تنسخها أو تحفظها.",
    test_title: "فحص الاتصال",
    test_sub: "يقيس السرعة بين الآيفون والكمبيوتر، حوالي 10 ثواني.",
    test_down: "من الكمبيوتر للآيفون",
    test_up: "من الآيفون للكمبيوتر",
    test_ping: "زمن الاستجابة",
    test_wait: "يقيس…",
    test_again: "إعادة الفحص",
    test_failed: "انقطع الاتصال أثناء الفحص",
};

pub const EN: Lang = Lang {
    code: "en",
    dir: "ltr",
    title: "From your PC",
    heading: "Files from your PC",
    files: "file(s)",
    download: "Download",
    tips: "• <b>Photos:</b> touch and hold a photo, then “Add to Photos”.<br>\
• <b>Videos and files:</b> “Download” saves to the Files app, in Downloads; open it there, then Share → “Save Video”.<br>\
• <b>Want them straight in Photos?</b> <a href=\"{shortcut}\" style=\"color:var(--acc)\">Add the Save from PC shortcut</a> once, then pick Photos on the PC.",
    awake: "The screen stays on until the download finishes · keep this page open",
    finished: "Download finished ✓",
    cut: "Lost the connection to the PC · keep this page open",
    paused: "Download stopped · open Safari’s downloads and tap ↻ to carry on",
    text: "Text",
    link: "Link",
    copy: "Copy",
    copied: "Copied ✓",
    open: "Open",
    send_heading: "Send to your PC",
    send_sub: "Choose photos, videos or files; they are saved on the PC right away.",
    choose: "Choose photos or files",
    send_tips: "• Saved on the PC in Downloads → From iPhone, unless you chose another folder there.<br>\
• Keep this page open until it finishes. If the connection drops, it carries on where it stopped.",
    send_awake: "The screen stays on until sending finishes · keep this page open",
    send_done: "Everything is on the PC ✓",
    waiting: "Waiting",
    preparing: "Sending…",
    saved: "Saved ✓",
    retrying: "Connection lost, trying again…",
    lost: "The PC is out of reach · carries on once it is back",
    closed: "Receiving is off on the PC. Open Receive and scan the code again",
    no_space: "Not enough space on the PC",
    not_saved: "The PC could not save this file",
    retry: "Retry",
    zip: "Download all as a ZIP",
    text_hint: "Or type or paste text or a link",
    send_text: "Send text",
    text_sent: "On the PC ✓",
    text_failed: "Not sent. Check the connection and try again",
    text_long: "That text is too long, send it as a file",
    pair_title: "Connect this iPhone",
    pair_heading: "Send to your PC without a code",
    pair_sub: "Pick one way or both. You only do this once.",
    home_title: "1. A page on your Home Screen",
    home_text: "Open the page, then Share → “Add to Home Screen”. Open it from there any time to send photos, files or text of any size.",
    home_open: "Open the page",
    share_title: "2. A button in the share menu",
    share_text: "Send right from Photos. The shortcut is ready-made; it only needs the address of your PC, pasted once:",
    copy_address: "Copy the address only",
    get_shortcut: "Copy address and get the shortcut",
    share_steps: "<li>Tap the button and agree to the download.</li>\
<li>Open the file from Safari’s downloads and tap <b>Add Shortcut</b>.</li>\
<li>In the Shortcuts app tap <b>⋯</b> on <b>Send to PC</b>, paste the address into the empty URL field next to <b>Get Contents of</b>, and save.</li>\
<li>Try it from Photos: a photo → Share → <b>Send to PC</b>, not with the play button. If it asks about the connection, choose <b>Allow</b>.</li>",
    pair_wait: "One moment, picking the best address…",
    pair_name: "The address uses the PC’s name, so it keeps working if the IP changes.",
    pair_ip: "The address holds the current IP. If that changes, connect the iPhone again.",
    same: "On the PC already ✓",
    name_title: "Name of this device",
    name_text: "Shown on the PC with everything you send. Each device can be disconnected on its own.",
    name_saved: "Name saved ✓",
    save: "Save",
    take_title: "3. Take things from the PC",
    take_text: "Files left for you on the PC, and its clipboard, are at the top of the same page on your Home Screen. For a shortcut that copies the PC’s clipboard: make a new one with <b>Get Contents of URL</b> and this address, then <b>Copy to Clipboard</b>.",
    copy_clip: "Copy the clipboard address",
    pc_title: "Ready for you on the PC",
    pc_none: "No files waiting. On the PC, click “Leave for later” under the QR.",
    pc_photos: "Save to Photos",
    pc_open: "Show the files",
    clip_title: "The PC’s clipboard",
    clip_none: "No text or picture on the clipboard",
    clip_image: "Touch and hold the picture to copy or save it.",
    test_title: "Connection check",
    test_sub: "Measures the speed between this iPhone and the PC, about 10 seconds.",
    test_down: "PC to iPhone",
    test_up: "iPhone to PC",
    test_ping: "Response time",
    test_wait: "Measuring…",
    test_again: "Check again",
    test_failed: "The connection was lost during the check",
};

/// A 3-second silent black video. Playing it muted and looped keeps the iPhone from locking,
/// which would pause Safari's download. (The Wake Lock API would do it, but iOS only allows it
/// on HTTPS pages and this page is plain HTTP on the local network.)
const KEEP_AWAKE_MP4_B64: &str = include_str!("../assets/keepawake.b64");

const CSS: &str = r#"
:root{--bg:#0f1115;--card:#1a1d24;--fg:#f2f3f5;--mut:#9aa0aa;--acc:#0a84ff;--ok:#34c759;--bad:#ff9f0a}
@media (prefers-color-scheme: light){:root{--bg:#f2f2f7;--card:#fff;--fg:#111;--mut:#6b7280}}
*{box-sizing:border-box}
body{margin:0;padding:20px 16px 40px;background:var(--bg);color:var(--fg);font:16px -apple-system,system-ui,sans-serif}
h1{font-size:22px;margin:4px 0 2px}
.sub{color:var(--mut);font-size:14px;margin-bottom:16px}
.card{background:var(--card);border-radius:16px;padding:12px;margin-bottom:12px;overflow:hidden}
.card img,.card video{display:block;width:100%;max-height:60vh;object-fit:contain;border-radius:10px;margin-bottom:10px;background:#000}
.card pre{margin:2px 2px 12px;font:inherit;white-space:pre-wrap;overflow-wrap:anywhere;max-height:50vh;overflow:auto;-webkit-user-select:text;user-select:text}
.row{display:flex;align-items:center;gap:12px}
.meta{flex:1;min-width:0}
.name{font-weight:600;overflow-wrap:anywhere;text-align:left}
html[dir=rtl] .name{text-align:right}
.size{color:var(--mut);font-size:13px;margin-top:2px}
.btn{background:var(--acc);color:#fff;text-decoration:none;font:600 16px -apple-system,system-ui,sans-serif;border:0;padding:10px 18px;border-radius:12px;white-space:nowrap}
.btn.alt{background:none;color:var(--acc);box-shadow:inset 0 0 0 1.5px var(--acc)}
.pick{display:block;position:relative;text-align:center;font-size:18px;padding:18px;border-radius:16px;margin-bottom:16px;overflow:hidden}
.pick input{position:absolute;inset:0;width:100%;height:100%;opacity:0;font-size:30px}
.bar{height:4px;border-radius:2px;background:rgba(128,128,128,.25);margin-top:8px;overflow:hidden}
.bar i{display:block;height:100%;width:0;background:var(--acc);border-radius:2px}
.ok .size{color:var(--ok)} .ok .bar{display:none}
.bad .size{color:var(--bad)}
input[id=name]{flex:1;min-width:0;padding:10px 12px;border:0;border-radius:10px;background:var(--bg);color:var(--fg);font:16px -apple-system,system-ui,sans-serif}
textarea{display:block;width:100%;min-height:76px;margin-bottom:10px;padding:10px 12px;border:0;border-radius:10px;background:var(--bg);color:var(--fg);font:16px -apple-system,system-ui,sans-serif;resize:vertical}
.btn:disabled{opacity:.45}
.wide{display:block;text-align:center;margin-bottom:12px}
h2{font-size:17px;margin:2px 0 6px} .card p{margin:0 0 12px;color:var(--mut);font-size:14px;line-height:1.6}
.card ol{margin:14px 0 2px;padding-inline-start:22px;color:var(--mut);font-size:14px;line-height:1.7} .card ol b{color:var(--fg)}
.tips{color:var(--mut);font-size:13px;line-height:1.7;margin-top:18px}
#awake{display:none;position:sticky;top:8px;z-index:9;background:var(--acc);color:#fff;font-size:14px;font-weight:600;padding:10px 14px;border-radius:12px;margin-bottom:12px}
#awake.done{background:var(--ok);animation:pop .45s}
#awake.bad{background:var(--bad);color:#111;animation:shake .5s}
.card.ok{animation:pop .4s} .card.bad{animation:shake .5s}
#mark{position:fixed;left:50%;top:42%;width:132px;height:132px;margin:-66px;z-index:20;pointer-events:none;border-radius:50%;background:var(--card);box-shadow:0 12px 40px rgba(0,0,0,.35);animation:mark 1.7s both}
#mark svg{display:block;width:100%;height:100%;fill:none;stroke-width:5;stroke-linecap:round;stroke-linejoin:round}
#mark.done{color:var(--ok)} #mark.bad{color:var(--bad)} #mark.bad svg{animation:shake .5s .35s}
#mark svg *{stroke:currentColor;stroke-dasharray:1;stroke-dashoffset:1;animation:draw .45s .1s ease-out forwards}
#mark svg .in{animation-delay:.4s;animation-duration:.3s}
@keyframes draw{to{stroke-dashoffset:0}}
@keyframes mark{0%{opacity:0;transform:scale(.6)}14%{opacity:1;transform:scale(1.06)}22%,80%{opacity:1;transform:none}100%{opacity:0;transform:scale(.92)}}
@keyframes pop{0%{transform:scale(.94)}55%{transform:scale(1.025)}100%{transform:none}}
@keyframes shake{0%,100%{transform:none}15%,55%{transform:translateX(-7px)}35%,75%{transform:translateX(7px)}}
@media (prefers-reduced-motion: reduce){#awake,.card,#mark svg{animation:none!important}#mark svg *{animation:none;stroke-dashoffset:0}@keyframes mark{0%,100%{opacity:0}15%,80%{opacity:1}}}
#nosleep{position:fixed;bottom:0;left:0;width:2px;height:2px;opacity:.01;pointer-events:none}
"#;

/// The Clipboard API needs HTTPS; copying a selection does not.
const COPY_JS: &str = r#"
function copyText(text){
  var t=document.createElement('textarea'), ok=false;
  t.value=text; t.readOnly=true;
  t.style.cssText='position:fixed;top:0;left:0;opacity:0;font-size:16px';
  document.body.appendChild(t); t.focus(); t.select(); t.setSelectionRange(0,t.value.length);
  try{ok=document.execCommand('copy')}catch(e){}
  t.remove(); return ok;
}
"#;

/// Keeps the screen on while something is moving: a locked iPhone pauses Safari. `mark` shows a
/// tick or an exclamation mark over the page for a moment.
const AWAKE_JS: &str = r#"
function mark(kind){
  var old=document.getElementById('mark'); if(old) old.remove();
  var m=document.createElement('div'); m.id='mark'; m.className=kind; m.setAttribute('aria-hidden','true');
  m.innerHTML='<svg viewBox="0 0 100 100"><circle cx="50" cy="50" r="36" pathLength="1" transform="rotate(-90 50 50)"/>'+
    (kind==='done'?'<path class="in" pathLength="1" d="M34 51l11 11 21-23"/>'
                  :'<path class="in" pathLength="1" d="M50 32v22"/><path class="in" pathLength="1" d="M50 66v.5"/>')+'</svg>';
  setTimeout(function(){m.remove()},1800);
  document.body.appendChild(m);
}
var awake=(function(){
  var banner=document.getElementById('awake'), video=null, lock=null;
  return {
    on:function(text){
      banner.className=''; banner.textContent=text; banner.style.display='block';
      if(video) return;
      // HTTPS only on iOS, so usually missing here; harmless to try.
      if('wakeLock' in navigator){
        navigator.wakeLock.request('screen').then(function(l){lock=l}).catch(function(){});
      }
      // A playing video keeps the iPhone awake, but Safari ignores videos with `loop`
      // (it lets the screen sleep for those), so play it plainly and rewind it before it ends.
      // Must start inside the tap, so no await before play().
      video=document.createElement('video');
      video.id='nosleep'; video.muted=true;
      video.setAttribute('muted',''); video.setAttribute('playsinline','');
      video.setAttribute('title','Keep awake');
      video.src='data:video/mp4;base64,__VIDEO__';
      video.addEventListener('timeupdate',function(){ if(video && video.currentTime>1.5) video.currentTime=0.2; });
      video.addEventListener('ended',function(){ if(video){video.currentTime=0; video.play();} });
      document.body.appendChild(video);
      var p=video.play(); if(p) p.catch(function(){});
    },
    // Something is wrong but may still come right: the screen stays on.
    warn:function(text){
      if(banner.className==='bad' && banner.textContent===text) return;
      banner.className='bad'; banner.textContent=text; banner.style.display='block'; mark('bad');
    },
    off:function(text,bad){
      if(lock){lock.release().catch(function(){}); lock=null}
      if(video){video.pause(); video.remove(); video=null}
      if(text){banner.className=bad?'bad':'done'; banner.textContent=text; mark(banner.className)} else banner.style.display='none';
    }
  };
})();
"#;

/// The download page: follows downloads through /status, and copies text.
const DOWNLOAD_JS: &str = r#"
(function(){
  var timer=null, fails=0, still=0, all=false;
  function off(ok){ clearInterval(timer); timer=null; awake.off(ok?L.finished:L.cut,!ok); }
  function poll(){
    fetch(BASE+'/status',{cache:'no-store'}).then(function(r){return r.text()}).then(function(s){
      fails=0; var n=s.split(' ').map(Number);
      all=n[0]>=n[1];
      if(all && n[2]===0) return off(true);
      // Begun, not finished, and nothing moving: that download broke off.
      still=n[3]>0 && n[2]===0 ? still+1 : 0;
      if(still>=4) awake.warn(L.paused); else if(still===0) awake.on(L.awake);
    }).catch(function(){
      // The PC closes the server once everything is downloaded; before that something is wrong,
      // and the page keeps looking for the PC for a while.
      if(++fails<3) return;
      if(all || fails>600) off(all); else awake.warn(L.cut);
    });
  }
  document.querySelectorAll('a[download]').forEach(function(a){a.addEventListener('click',function(){
    awake.on(L.awake); fails=still=0; if(!timer) timer=setInterval(poll,1000);
  })});

  // Tells the PC that a text was copied or a link opened.
  function got(i){
    var url=BASE+'/got/'+i;
    if(!(navigator.sendBeacon && navigator.sendBeacon(url))) fetch(url,{method:'POST',keepalive:true}).catch(function(){});
  }
  document.querySelectorAll('[data-open]').forEach(function(a){a.addEventListener('click',function(){got(a.dataset.open)})});
  document.querySelectorAll('[data-copy]').forEach(function(b){b.addEventListener('click',function(){
    var pre=document.getElementById('x'+b.dataset.copy);
    if(copyText(pre.textContent)){ b.textContent=L.copied; got(b.dataset.copy); }
    else { getSelection().selectAllChildren(pre); }
  })});
})();
"#;

/// The page that sends to the PC. Files go one at a time in small pieces, so neither side holds
/// a whole file in memory and a dropped connection only costs the current piece.
const SEND_JS: &str = r#"
(function(){
  var PIECE=4*1024*1024, STALL=15000, waiting=null;
  var list=document.getElementById('list'), input=document.getElementById('input');
  var queue=[], busy=false, batch='', count=0, failed=0;

  function human(b){
    return b>=1e9?(b/1e9).toFixed(2)+' GB':b>=1e6?(b/1e6).toFixed(1)+' MB':b>=1e3?Math.round(b/1e3)+' KB':b+' B';
  }
  function el(tag,cls,parent){ var e=document.createElement(tag); e.className=cls; parent.appendChild(e); return e; }

  function add(file){
    if(!busy && !queue.length){ batch=Math.random().toString(36).slice(2,12)+Date.now().toString(36); failed=0; }
    var card=document.createElement('div'); card.className='card';
    var row=el('div','row',card), meta=el('div','meta',row), name=el('div','name',meta), sub=el('div','size',meta);
    name.textContent=file.name; name.dir='auto';
    var bar=el('i','',el('div','bar',meta));
    list.insertBefore(card,list.firstChild);
    var job={file:file,id:null,batch:batch,card:card,row:row,bar:bar,sub:sub,at:0,tries:0};
    say(job,L.waiting); queue.push(job);
  }
  function say(job,text){ job.sub.textContent='\u2066'+human(job.file.size)+'\u2069 · '+text; }
  function show(job,at){ job.bar.style.width=(job.file.size?at/job.file.size*100:100)+'%'; }

  // The same id for the same file, so when it is picked again after the page was closed the PC
  // carries on where it stopped. Name, size, date and a checksum of its first and last bytes.
  function identify(job,then){
    var f=job.file, part=32768, fall=function(){ job.id=batch+'-'+(count++); then(); };
    try{
      new Response(new Blob([f.slice(0,part),f.slice(Math.max(0,f.size-part))])).arrayBuffer().then(function(b){
        var a=new Uint8Array(b), h=2166136261, g=5381;
        for(var i=0;i<a.length;i++){ h=Math.imul(h^a[i],16777619); g=(Math.imul(g,33)+a[i])|0; }
        job.id=encodeURIComponent(f.name)+'-'+f.size+'-'+f.lastModified+'-'+(h>>>0).toString(36)+(g>>>0).toString(36);
        then();
      },fall);
    }catch(e){ fall(); }
  }
  function next(){
    var job=queue[0];
    if(!job){ busy=false; awake.off(failed?null:L.send_done); return; }
    busy=true; job.tries=0; say(job,L.preparing);
    if(job.id) piece(job); else identify(job,function(){piece(job)});
  }
  function finish(job,same){
    queue.shift(); job.card.className='card ok'; say(job,same?L.same:L.saved); next();
  }
  function fail(job,why){
    queue.shift(); failed++; job.card.className='card bad'; say(job,why); mark('bad');
    var b=el('button','btn alt',job.row); b.textContent=L.retry;
    b.onclick=function(){ b.remove(); failed--; job.card.className='card'; say(job,L.waiting); queue.push(job); start(); };
    next();
  }
  function again(job){
    // Never gives up while the page is open.
    if(++job.tries>=4) awake.warn(L.lost);
    say(job,L.retrying);
    var go=function(){ clearTimeout(timer); waiting=null; piece(job); };
    var timer=setTimeout(go,Math.min(1000*job.tries,4000));
    waiting=go;
  }
  // Back on the network, or back on this page: try now.
  function wake(){ if(waiting && !document.hidden) waiting(); }
  window.addEventListener('online',wake);
  window.addEventListener('pageshow',wake);
  document.addEventListener('visibilitychange',wake);
  function piece(job){
    var f=job.file, from=job.at, to=Math.min(from+PIECE,f.size), left=0, over=false, watch;
    for(var i=1;i<queue.length;i++) left+=queue[i].file.size;
    var x=new XMLHttpRequest();
    function end(fn){ if(over) return; over=true; clearTimeout(watch); fn(); }
    function alive(){ clearTimeout(watch); watch=setTimeout(function(){ end(function(){again(job)}); x.abort(); },STALL); }
    x.open('POST',BASE+'/up?id='+encodeURIComponent(job.id)+'&batch='+job.batch+'&from='+from+'&size='+f.size+'&left='+left+'&name='+encodeURIComponent(f.name));
    x.setRequestHeader('Content-Type','application/octet-stream');
    x.upload.onprogress=function(e){ alive(); show(job,from+e.loaded); };
    x.onerror=x.onabort=function(){ end(function(){again(job)}); };
    x.onload=function(){ end(function(){
      var r=x.responseText.split(' ');
      if(x.status===200 && r[0]==='done') return finish(job,r[1]==='same');
      if((x.status===200 || x.status===409) && r[0]==='got'){
        var at=Number(r[1]);
        if(x.status===200 && at>from){ if(job.tries){ job.tries=0; awake.on(L.send_awake); } job.at=at; say(job,L.preparing); return piece(job); }
        job.at=at; return again(job);
      }
      if(x.status===403 || x.status===404) return fail(job,L.closed);
      if(x.status===507) return fail(job,L.no_space);
      if(x.status===500) return fail(job,L.not_saved);
      again(job);
    }); };
    alive(); x.send(f.slice(from,to));
  }
  function start(){ awake.on(L.send_awake); if(!busy) next(); }

  input.addEventListener('change',function(){
    Array.prototype.forEach.call(input.files,add);
    if(queue.length) start();
    input.value='';
  });

  // Text goes in one piece. Sent again after a lost answer, it keeps its id.
  var text=document.getElementById('text'), say=document.getElementById('say'), said=document.getElementById('said');
  var last=null, textId='';
  say.disabled=true;
  text.addEventListener('input',function(){ say.disabled=!text.value.trim(); said.textContent=''; });
  say.addEventListener('click',function(){
    var t=text.value, card=say.closest('.card');
    if(!t.trim()) return;
    if(t!==last){ last=t; textId=Math.random().toString(36).slice(2)+Date.now().toString(36); }
    say.disabled=true; card.className='card'; said.textContent=L.preparing;
    var x=new XMLHttpRequest();
    function bad(why){ say.disabled=false; card.className='card bad'; said.textContent=why; }
    x.open('POST',BASE+'/say?id='+textId); x.timeout=15000;
    x.setRequestHeader('Content-Type','text/plain;charset=utf-8');
    x.onerror=x.ontimeout=function(){ bad(L.text_failed); };
    x.onload=function(){
      if(x.status===200){ last=null; text.value=''; card.className='card ok'; said.textContent=L.text_sent; mark('done'); }
      else bad(x.status===403||x.status===404?L.closed:x.status===413?L.text_long:L.text_failed);
    };
    x.send(t);
  });
  window.addEventListener('beforeunload',function(e){ if(busy){ e.preventDefault(); e.returnValue=''; } });
})();
"#;

/// Shows what the PC has for this phone, and keeps that up to date while the page is looked at.
const PC_JS: &str = r#"
(function(){
  var box=document.getElementById('pc'), last='';
  if(!box) return;
  function load(){
    if(document.hidden) return;
    fetch(BASE+'/pc',{cache:'no-store'}).then(function(r){ return r.ok?r.text():''; })
      .then(function(h){ if(h!==last){ last=h; box.innerHTML=h; } }).catch(function(){});
  }
  box.addEventListener('click',function(e){
    var b=e.target.closest('[data-clip]'); if(!b) return;
    var pre=b.parentNode.querySelector('pre');
    if(copyText(pre.textContent)) b.textContent=L.copied; else getSelection().selectAllChildren(pre);
  });
  load(); setInterval(load,8000);
  window.addEventListener('pageshow',load); document.addEventListener('visibilitychange',load);
})();
"#;

/// Four seconds each way, after a few small questions for the response time.
const TEST_JS: &str = r#"
(function(){
  var TIME=4000, PIECE=4*1024*1024, again=document.getElementById('again'), box=document.getElementById('box');
  function put(id,text){ document.getElementById(id).textContent=text; }
  function now(){ return performance.now(); }
  function mbps(bytes,ms){ return bytes*8/1000/Math.max(ms,1); }
  function show(id,v){ put(id,(v<10?v.toFixed(1):Math.round(v))+' Mbps'); }
  function ask(method,path,body,moved){
    return new Promise(function(ok,bad){
      var x=new XMLHttpRequest(); x.open(method,BASE+'/test/'+path); x.timeout=20000;
      if(body) x.upload.onprogress=function(e){ moved(e.loaded); }; else if(moved){ x.responseType='blob'; x.onprogress=function(e){ moved(e.loaded); }; }
      x.onload=function(){ x.status===200?ok(x):bad(); }; x.onerror=x.ontimeout=bad; x.send(body||null);
    });
  }
  async function ping(){
    var best=1e9;
    for(var i=0;i<6;i++){ var t=now(); await ask('GET','ping?'+i); best=Math.min(best,now()-t); }
    put('ping',Math.round(best)+' ms'); return best;
  }
  async function flow(id,up){
    var start=now(), done=0, body=up?new Blob([new Uint8Array(PIECE)]):null;
    function moved(n){ var t=now()-start; if(t>300) show(id,mbps(done+n,t)); }
    do{
      await ask(up?'POST':'GET',up?'sink':'blob?'+done,body,moved);
      done+=PIECE;
    }while(now()-start<TIME);
    var v=mbps(done,now()-start); show(id,v); return v;
  }
  async function run(){
    again.disabled=true; box.className='card'; put('say',L.wait); ['down','up','ping'].forEach(function(i){put(i,'–')});
    try{
      var p=await ping(), d=await flow('down',false), u=await flow('up',true);
      var x=await ask('POST','done?down='+d.toFixed(2)+'&up='+u.toFixed(2)+'&ping='+p.toFixed(1),null);
      put('say',x.responseText); box.className='card ok'; mark('done');
    }catch(e){ put('say',L.failed); box.className='card bad'; mark('bad'); ask('POST','lost',null).catch(function(){}); }
    again.disabled=false;
  }
  again.onclick=run; run();
})();
"#;

/// The connecting page. On the home network it prefers the PC's name to its IP, which the router
/// may change, if this phone can reach the PC by that name.
const PAIR_JS: &str = r#"
(function(){
  var name=document.getElementById('name'), named=document.getElementById('named');
  document.getElementById('rename').onclick=function(){
    name.blur();
    fetch(BASE+'/name',{method:'POST',body:name.value}).then(function(r){ if(!r.ok) throw 0; return r.text(); })
      .then(function(n){ name.value=n; named.textContent=L.name_saved; }).catch(function(){ named.textContent=L.text_failed; });
  };
  var note=document.getElementById('note'), open=document.getElementById('open'), copy=document.getElementById('copy'), get=document.getElementById('get');
  function use(host,why){
    var base='http://'+host+BASE;
    open.href=base+'/r'; open.style.visibility='visible'; note.textContent=why;
    function take(){ if(copyText(base+'/share')) copy.textContent=L.copied; else prompt('',base+'/share'); }
    var clip=document.getElementById('clip');
    if(clip){ clip.disabled=false; clip.onclick=function(){ if(copyText(base+'/clip')) clip.textContent=L.copied; else prompt('',base+'/clip'); }; }
    copy.disabled=get.disabled=false; copy.onclick=take;
    get.onclick=function(){ take(); location.href=BASE+'/shortcut'; };
  }
  function here(){ use(location.host,TAILSCALE?'':L.pair_ip); }
  if(TAILSCALE || !NAME || location.host===NAME) return location.host===NAME?use(NAME,L.pair_name):here();
  var over=false, timer=setTimeout(function(){ if(!over){ over=true; here(); } },5000);
  fetch('http://'+NAME+BASE+'/ping',{cache:'no-store'}).then(function(r){ if(!r.ok) throw 0; if(!over){ over=true; clearTimeout(timer); use(NAME,L.pair_name); } })
    .catch(function(){ if(!over){ over=true; clearTimeout(timer); here(); } });
})();
"#;

/// A JavaScript string literal, safe inside a <script>.
fn js(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("\\x3c"),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Head, banner and scripts around `body`. `strings` become the script's `L`.
fn shell(who: &Caller, l: &Lang, title: &str, body: &str, strings: &[(&str, &str)], script: &str) -> String {
    let strings: Vec<String> = strings.iter().map(|(k, v)| format!("{k}:{}", js(v))).collect();
    format!(
        r#"<!DOCTYPE html>
<html lang="{code}" dir="{dir}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="color-scheme" content="dark light">
<title>{title}</title>
<style>{CSS}</style></head><body>
<div id="awake"></div>
{body}
<script>
var BASE={base}, L={{{strings}}};
{COPY_JS}
{awake}
{script}
</script>
</body></html>"#,
        code = l.code,
        dir = l.dir,
        base = js(&who.base),
        strings = strings.join(","),
        awake = AWAKE_JS.replace("__VIDEO__", KEEP_AWAKE_MP4_B64.trim()),
    )
}

/// "1.2 MB", kept in that order on the Arabic page too.
fn size(bytes: u64) -> String {
    format!("<bdi dir=\"ltr\">{}</bdi>", human(bytes))
}

/// Files, text and links from the PC.
pub fn download(sh: &Shared, l: &Lang, who: &Caller) -> String {
    let t = &who.base;
    let mut cards = String::new();
    let mut live = sh.ready(who.ip);
    live.retain(|(_, _, f)| !(sh.once && f.done));
    for (i, it, _) in &live {
        if let Some(text) = &it.text {
            let open = match &it.link {
                Some(url) => format!(
                    r#"<a class="btn" href="{}" data-open="{i}" rel="noreferrer">{}</a>"#,
                    html_escape(url),
                    l.open
                ),
                None => String::new(),
            };
            // The line break after <pre> is dropped by the browser, and only that one.
            cards.push_str(&format!(
                "<div class=\"card\"><pre id=\"x{i}\" dir=\"auto\">\n{text}</pre><div class=\"row\"><div class=\"meta\"><div class=\"size\">{kind}</div></div><button class=\"btn{alt}\" data-copy=\"{i}\">{copy}</button>{open}</div></div>",
                text = html_escape(text),
                kind = if it.link.is_some() { l.link } else { l.text },
                alt = if it.link.is_some() { " alt" } else { "" },
                copy = l.copy,
            ));
            continue;
        }
        let preview = if it.mime.starts_with("image/") {
            format!(r#"<img src="{t}/v/{i}" loading="lazy" alt="">"#)
        } else if matches!(it.mime, "video/mp4" | "video/quicktime" | "video/x-m4v") {
            format!(r#"<video src="{t}/v/{i}#t=0.1" controls playsinline preload="metadata"></video>"#)
        } else {
            String::new()
        };
        cards.push_str(&format!(
            r#"<div class="card">{preview}<div class="row"><div class="meta"><div class="name">{name}</div><div class="size">{size}</div></div><a class="btn" href="{t}/d/{i}" download>{download}</a></div></div>"#,
            download = l.download,
            name = html_escape(&it.name),
            size = size(it.size),
        ));
    }
    let files: Vec<u64> = live.iter().filter(|(_, it, _)| it.text.is_none()).map(|(_, it, _)| it.size).collect();
    let body = if files.is_empty() {
        format!("<h1>📥 {}</h1>\n<div class=\"sub\"></div>\n{cards}", l.title)
    } else {
        let all = if zip::files(sh).is_empty() {
            String::new()
        } else {
            format!("<a class=\"btn alt wide\" href=\"{t}/zip\" download>{}</a>\n", l.zip)
        };
        format!(
            "<h1>📥 {}</h1>\n<div class=\"sub\">{} {} · {}</div>\n{all}{cards}\n<div class=\"tips\">\n{}\n</div>",
            l.heading,
            files.len(),
            l.files,
            size(files.iter().sum()),
            l.tips.replace("{shortcut}", &format!("{t}/shortcut")),
        )
    };
    let strings = [("awake", l.awake), ("finished", l.finished), ("cut", l.cut), ("paused", l.paused), ("copied", l.copied)];
    shell(who, l, l.title, &body, &strings, DOWNLOAD_JS)
}

/// Photos and files to the PC.
pub fn send(sh: &Shared, l: &Lang, who: &Caller) -> String {
    // What the PC has for this phone, only for a connected one.
    let pc = if sh.direct { "<div id=\"pc\"></div>\n" } else { "" };
    let body = format!(
        r#"<h1>📤 {}</h1>
<div class="sub">{}</div>
{pc}<label class="btn pick">{}<input id="input" type="file" multiple></label>
<div class="card"><textarea id="text" dir="auto" placeholder="{}"></textarea><div class="row"><div class="meta"><div class="size" id="said"></div></div><button class="btn alt" id="say">{}</button></div></div>
<div id="list"></div>
<div class="tips">
{}
</div>"#,
        l.send_heading, l.send_sub, l.choose, l.text_hint, l.send_text, l.send_tips
    );
    let strings = [
        ("send_awake", l.send_awake),
        ("send_done", l.send_done),
        ("waiting", l.waiting),
        ("preparing", l.preparing),
        ("saved", l.saved),
        ("retrying", l.retrying),
        ("lost", l.lost),
        ("closed", l.closed),
        ("no_space", l.no_space),
        ("not_saved", l.not_saved),
        ("retry", l.retry),
        ("text_sent", l.text_sent),
        ("text_failed", l.text_failed),
        ("text_long", l.text_long),
        ("same", l.same),
        ("copied", l.copied),
    ];
    shell(who, l, l.send_heading, &body, &strings, &format!("{SEND_JS}{PC_JS}"))
}

/// How to send without scanning from now on. `tailscale`: reached through its lasting address.
pub fn pair(sh: &Shared, l: &Lang, who: &Caller, tailscale: bool) -> String {
    let take = if settings::on(settings::CLIPBOARD) || settings::on(settings::OUTBOX) {
        format!(
            "<div class=\"card\"><h2>{}</h2><p>{}</p><button class=\"btn alt wide\" id=\"clip\" style=\"width:100%\" disabled>{}</button></div>\n",
            l.take_title, l.take_text, l.copy_clip
        )
    } else {
        String::new()
    };
    let name = who.device.as_ref().map_or("", |d| &d.name);
    let body = format!(
        r#"<h1>🔗 {}</h1>
<div class="sub">{}</div>
<div class="card"><h2>{}</h2><p>{}</p><div class="row"><input id="name" dir="auto" maxlength="40" autocomplete="off" value="{}"><button class="btn alt" id="rename">{}</button></div><div class="size" id="named"></div></div>
<div class="card"><h2>{}</h2><p>{}</p><a class="btn wide" id="open" style="visibility:hidden">{}</a></div>
<div class="card"><h2>{}</h2><p>{}</p><button class="btn wide" id="get" style="width:100%;white-space:normal" disabled>{}</button><button class="btn alt wide" id="copy" style="width:100%" disabled>{}</button><ol>{}</ol></div>
{take}<div class="tips" id="note">{}</div>"#,
        l.pair_heading,
        l.pair_sub,
        l.name_title,
        l.name_text,
        html_escape(name),
        l.save,
        l.home_title,
        l.home_text,
        l.home_open,
        l.share_title,
        l.share_text,
        l.get_shortcut,
        l.copy_address,
        l.share_steps,
        l.pair_wait,
    );
    let strings = [
        ("copied", l.copied),
        ("pair_name", l.pair_name),
        ("pair_ip", l.pair_ip),
        ("name_saved", l.name_saved),
        ("text_failed", l.text_failed),
    ];
    let name = direct::local_name().map(|n| format!("{n}:{}", sh.fixed_port)).unwrap_or_default();
    let script = format!("var TAILSCALE={tailscale}, NAME={};{PAIR_JS}", js(&name));
    shell(who, l, l.pair_title, &body, &strings, &script)
}

/// What the PC has for a connected phone: the files left for it, and the clipboard. A piece of the
/// page above, which asks for it again now and then.
pub fn from_pc(l: &Lang, who: &Caller, host: &str) -> String {
    let base = &who.base;
    let mut html = String::new();
    if settings::on(settings::OUTBOX) {
        let mut files = outbox::refresh().ready(None);
        files.retain(|(_, _, f)| !f.done);
        html.push_str(&format!("<div class=\"card\"><h2>{}</h2>", l.pc_title));
        if files.is_empty() {
            html.push_str(&format!("<p style=\"margin:0\">{}</p>", l.pc_none));
        } else {
            let total = files.iter().map(|(_, it, _)| it.size).sum();
            html.push_str(&format!("<p>{} {} · {}</p><div class=\"row\">", files.len(), l.files, size(total)));
            if files.iter().any(|(_, it, _)| it.photos_ok()) {
                // The shortcut that the QR of the Photos tab runs.
                let list = format!("http://{host}{base}/box/list");
                html.push_str(&format!(
                    "<a class=\"btn\" href=\"shortcuts://run-shortcut?name={}&amp;input=text&amp;text={}\">{}</a>",
                    percent_encode(SHORTCUT_NAME),
                    percent_encode(&list),
                    l.pc_photos
                ));
            }
            html.push_str(&format!("<a class=\"btn alt\" href=\"{base}/box\">{}</a></div>", l.pc_open));
        }
        html.push_str("</div>");
    }
    if settings::on(settings::CLIPBOARD) {
        html.push_str(&format!("<div class=\"card\"><h2>{}</h2>", l.clip_title));
        match paste::shareable(false) {
            Some(paste::Clip::Text(text)) => html.push_str(&format!(
                "<pre dir=\"auto\" style=\"max-height:22vh\">\n{}</pre><button class=\"btn alt\" data-clip>{}</button>",
                html_escape(&text),
                l.copy
            )),
            Some(paste::Clip::Png(_)) => html.push_str(&format!(
                "<img src=\"{base}/clip?n={}\" alt=\"\"><p style=\"margin:0\">{}</p>",
                paste::clipboard_number(),
                l.clip_image
            )),
            None => html.push_str(&format!("<p style=\"margin:0\">{}</p>", l.clip_none)),
        }
        html.push_str("</div>");
    }
    html
}

/// The connection check; see check.rs.
pub fn test(l: &Lang, who: &Caller) -> String {
    let row = |id: &str, name: &str| {
        format!("<div class=\"row\" style=\"padding:8px 2px\"><div class=\"meta\">{name}</div><b id=\"{id}\" dir=\"ltr\">–</b></div>")
    };
    let body = format!(
        "<h1>📶 {}</h1>\n<div class=\"sub\">{}</div>\n<div class=\"card\">{}{}{}</div>\n<div class=\"card\" id=\"box\"><p id=\"say\" style=\"margin:0 0 12px;color:var(--fg)\"></p><button class=\"btn wide\" id=\"again\" style=\"width:100%;margin:0\">{}</button></div>",
        l.test_title,
        l.test_sub,
        row("down", l.test_down),
        row("up", l.test_up),
        row("ping", l.test_ping),
        l.test_again,
    );
    let strings = [("wait", l.test_wait), ("failed", l.test_failed)];
    shell(who, l, l.test_title, &body, &strings, TEST_JS)
}
