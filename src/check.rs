//! "Check the connection": a page on the phone measures the speed both ways, and the window says
//! what is in the way: the firewall, Tailscale going through a relay, or the Wi-Fi.

use crate::{Caller, Shared, header, is_tailscale, not_found, page, plain, respond_page};
use std::io::{self, Read};
use std::net::IpAddr;
use std::os::windows::process::CommandExt;
use std::sync::Arc;
use std::time::Instant;
use tiny_http::{Method, Request, Response, StatusCode};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, NET_FW_ACTION_ALLOW, NET_FW_ACTION_BLOCK, NET_FW_PROFILE_TYPE2, NET_FW_RULE_DIR_IN, NetFwPolicy2,
};
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH};
use windows::core::Interface;

/// What one request of the speed test moves; the page asks for the same.
const PIECE: u64 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Firewall {
    Open,
    /// No rule lets the app in, or one keeps it out.
    Blocked,
    Unknown,
}

/// How this PC is connected.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Link {
    pub wifi: bool,
    pub mbps: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phone {
    Waiting,
    Measuring,
    Lost,
    Measured { down: f64, up: f64, ping: f64, verdict: Verdict },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    Fine,
    /// Tailscale found no direct way between the two.
    Relay,
    Internet,
    /// Both ends share the air.
    BothWifi,
    PhoneWifi,
}

#[derive(Clone)]
pub struct Report {
    pub started: Instant,
    pub firewall: Option<Firewall>,
    pub link: Option<Link>,
    pub phone: Phone,
}

/// Begins a check: looks at this PC on a thread of its own, and lets the phone's page in.
pub fn begin(sh: &Arc<Shared>) {
    *sh.check.lock().unwrap() =
        Some(Report { started: Instant::now(), firewall: None, link: None, phone: Phone::Waiting });
    let sh = sh.clone();
    std::thread::spawn(move || {
        let link = sh.lan.and_then(link);
        let firewall = firewall().unwrap_or(Firewall::Unknown);
        if let Some(r) = &mut *sh.check.lock().unwrap() {
            r.link = link;
            r.firewall = Some(firewall);
        }
    });
}

/// GET /<token>/test and what its page asks for.
pub fn serve(mut req: Request, sh: &Arc<Shared>, l: &page::Lang, who: &Caller, what: Option<&str>) {
    let say = |phone: Phone| {
        if let Some(r) = &mut *sh.check.lock().unwrap() {
            r.phone = phone;
        }
    };
    if sh.check.lock().unwrap().is_none() {
        return not_found(req);
    }
    sh.touch();
    let post = *req.method() == Method::Post;
    match what {
        None => {
            say(Phone::Measuring);
            let html = page::test(l, who);
            respond_page(req, html);
        }
        Some("ping") => {
            say(Phone::Measuring);
            let _ = req.respond(plain(200, String::new()));
        }
        Some("blob") => {
            let headers = vec![header("Content-Type", "application/octet-stream"), header("Cache-Control", "no-store")];
            let body = io::repeat(0x5A).take(PIECE);
            let resp = Response::new(StatusCode(200), headers, body, Some(PIECE as usize), None);
            let _ = req.respond(resp.with_chunked_threshold(usize::MAX));
        }
        Some("sink") if post => {
            let mut buf = vec![0; 128 * 1024];
            while req.as_reader().read(&mut buf).is_ok_and(|n| n > 0) {}
            let _ = req.respond(plain(200, String::new()));
        }
        Some("lost") if post => {
            say(Phone::Lost);
            let _ = req.respond(plain(200, String::new()));
        }
        Some("done") if post => {
            let url = req.url().to_string();
            let number = |name: &str| {
                let query = url.split_once('?')?.1;
                query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')?.parse::<f64>().ok()).filter(|n| n.is_finite())
            };
            let (Some(down), Some(up), Some(ping)) = (number("down"), number("up"), number("ping")) else {
                return not_found(req);
            };
            let far = matches!(who.ip, Some(IpAddr::V4(ip)) if is_tailscale(ip));
            let slow = down.min(up) < SLOW;
            let relayed = far && slow && who.ip.is_some_and(relayed);
            let link = sh.check.lock().unwrap().as_ref().and_then(|r| r.link);
            let verdict = judge(slow, far, relayed, link);
            say(Phone::Measured { down, up, ping, verdict });
            let text = if l.arabic() { verdict.arabic() } else { verdict.english() };
            let _ = req.respond(plain(200, text.into()));
        }
        _ => not_found(req),
    }
}

/// Megabits per second; below this a photo takes seconds.
const SLOW: f64 = 30.0;

fn judge(slow: bool, far: bool, relayed: bool, link: Option<Link>) -> Verdict {
    match link {
        _ if !slow => Verdict::Fine,
        _ if relayed => Verdict::Relay,
        _ if far => Verdict::Internet,
        Some(Link { wifi: true, .. }) => Verdict::BothWifi,
        _ => Verdict::PhoneWifi,
    }
}

impl Verdict {
    pub fn english(self) -> &'static str {
        match self {
            Verdict::Fine => "The connection is good.",
            Verdict::Relay => "Slow: Tailscale goes through a relay. At home, pick Home Wi-Fi instead.",
            Verdict::Internet => "Slow: Tailscale is as fast as the internet on both ends. At home, pick Home Wi-Fi.",
            Verdict::BothWifi => "Slow: both are on Wi-Fi. Connect the PC by cable, or use the 5 GHz network.",
            Verdict::PhoneWifi => "Slow: the iPhone's Wi-Fi is weak. Move closer to the router, or use 5 GHz.",
        }
    }

    fn arabic(self) -> &'static str {
        match self {
            Verdict::Fine => "الاتصال ممتاز.",
            Verdict::Relay => "بطيء: Tailscale يمر عن طريق سيرفر وسيط. إذا كنت في البيت اختر Home Wi-Fi في الكمبيوتر.",
            Verdict::Internet => "بطيء: سرعة Tailscale على قد سرعة النت في الطرفين. إذا كنت في البيت اختر Home Wi-Fi.",
            Verdict::BothWifi => "بطيء: الآيفون والكمبيوتر الاثنين على الواي فاي. وصّل الكمبيوتر بسلك، أو استخدم شبكة 5 GHz.",
            Verdict::PhoneWifi => "بطيء: واي فاي الآيفون ضعيف. قرّب من الراوتر، أو استخدم شبكة 5 GHz.",
        }
    }
}

/// Whether Tailscale reaches this phone only through one of its relay servers.
fn relayed(ip: IpAddr) -> bool {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let programs = std::env::var_os("ProgramFiles").unwrap_or_default();
    std::process::Command::new(std::path::Path::new(&programs).join(r"Tailscale\tailscale.exe"))
        .args(["ping", "-c", "1", "--timeout", "3s", &ip.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("via DERP"))
}

/// The adapter that has this address.
fn link(ip: IpAddr) -> Option<Link> {
    const WIFI: u32 = 71;
    let IpAddr::V4(ip) = ip else { return None };
    unsafe {
        let mut size = 64 * 1024u32;
        // u64s: the structures in it hold pointers.
        let mut buf = vec![0u64; size as usize / 8];
        let mut at = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let flags = GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        if GetAdaptersAddresses(AF_INET.0.into(), flags, None, Some(at), &mut size) != 0 {
            return None;
        }
        while let Some(adapter) = at.as_ref() {
            let mut address = adapter.FirstUnicastAddress;
            while let Some(a) = address.as_ref() {
                let own = a.Address.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
                if own.sin_family == AF_INET && own.sin_addr.S_un.S_addr.to_ne_bytes() == ip.octets() {
                    return Some(Link { wifi: adapter.IfType == WIFI, mbps: adapter.TransmitLinkSpeed / 1_000_000 });
                }
                address = a.Next;
            }
            at = adapter.Next;
        }
    }
    None
}

/// Whether Windows' own firewall lets phones reach this exe on the networks in use now. Only
/// looks: changing it is up to the user.
fn firewall() -> windows::core::Result<Firewall> {
    let me = std::env::current_exe().map_err(|_| windows::core::Error::empty())?.to_string_lossy().to_lowercase();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        let current = policy.CurrentProfileTypes()?;
        // Private, public and domain; more than one with several networks.
        let profiles = || [1, 2, 4].into_iter().filter(|p| current & p != 0);
        let mut guarded = 0;
        for p in profiles() {
            if policy.get_FirewallEnabled(NET_FW_PROFILE_TYPE2(p))?.as_bool() {
                guarded |= p;
            }
        }
        if guarded == 0 {
            return Ok(Firewall::Open);
        }
        let rules: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        let mut allowed = 0;
        let mut next = [VARIANT::default()];
        let mut got = 0;
        while rules.Next(&mut next, &mut got).is_ok() && got == 1 {
            let v = std::mem::take(&mut next[0]);
            let inner = &v.Anonymous.Anonymous;
            if inner.vt != VT_DISPATCH {
                continue;
            }
            let Some(rule) = inner.Anonymous.pdispVal.as_ref().and_then(|d| d.cast::<INetFwRule>().ok()) else { continue };
            let program = rule.ApplicationName().map(|n| n.to_string().to_lowercase()).unwrap_or_default();
            if program != me || !rule.Enabled()?.as_bool() || rule.Direction()? != NET_FW_RULE_DIR_IN {
                continue;
            }
            let on = rule.Profiles()? & guarded;
            match rule.Action()? {
                NET_FW_ACTION_BLOCK if on != 0 => return Ok(Firewall::Blocked),
                NET_FW_ACTION_ALLOW => allowed |= on,
                _ => {}
            }
        }
        Ok(if allowed == guarded { Firewall::Open } else { Firewall::Blocked })
    }
}

/// Where the user can let the app through.
pub fn open_firewall_settings() {
    let _ = std::process::Command::new("control.exe").args(["/name", "Microsoft.WindowsFirewall", "/page", "pageConfigureApps"]).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts() {
        let link = |wifi| Some(Link { wifi, mbps: 866 });
        assert_eq!(judge(false, true, true, link(true)), Verdict::Fine);
        assert_eq!(judge(true, true, true, link(true)), Verdict::Relay);
        assert_eq!(judge(true, true, false, link(false)), Verdict::Internet);
        assert_eq!(judge(true, false, false, link(true)), Verdict::BothWifi);
        assert_eq!(judge(true, false, false, None), Verdict::PhoneWifi);
    }

    /// Reads this PC's own state without failing on the way.
    #[test]
    fn looks_at_this_pc() {
        println!("{:?} {:?}", firewall().unwrap(), crate::lan_ip().and_then(link));
    }
}
