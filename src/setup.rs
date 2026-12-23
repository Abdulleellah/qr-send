//! Self-install: the same exe is its own installer. Run from anywhere but the install folder
//! with no files, it offers to install itself for the current user (no admin): copies itself to
//! %LOCALAPPDATA%\Programs\qr-send, adds "iPhone (QR)" to Send To and "Send to iPhone" to the
//! Start menu, and registers in Settings > Apps, whose Uninstall runs `qr-send.exe --uninstall`.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

pub const APP_NAME: &str = "Send to iPhone";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\qr-send";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn install_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Programs").join("qr-send"))
}

fn installed_exe() -> Option<PathBuf> {
    Some(install_dir()?.join("qr-send.exe"))
}

fn links() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![
        appdata.join(r"Microsoft\Windows\SendTo\iPhone (QR).lnk"),
        appdata.join(r"Microsoft\Windows\Start Menu\Programs\Send to iPhone.lnk"),
    ]
}

fn same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// True when this process is the installed copy.
pub fn running_installed() -> bool {
    match (std::env::current_exe(), installed_exe()) {
        (Ok(me), Some(inst)) => same_file(&me, &inst),
        _ => false,
    }
}

pub fn is_installed() -> bool {
    installed_exe().is_some_and(|p| p.exists())
}

/// Closes other running copies so the exe can be replaced or removed.
fn close_other_instances() {
    // Politely first, so the icon next to the clock goes with its process.
    crate::tray::quit();
    std::thread::sleep(Duration::from_millis(200));
    let _ = Command::new("taskkill")
        .args(["/F", "/FI", "IMAGENAME eq qr-send.exe", "/FI"])
        .arg(format!("PID ne {}", std::process::id()))
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    std::thread::sleep(Duration::from_millis(300));
}

pub fn install() -> Result<(), String> {
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    let exe = dir.join("qr-send.exe");
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;

    if !same_file(&me, &exe) {
        close_other_instances();
        let mut last_err = None;
        for _ in 0..20 {
            match std::fs::copy(&me, &exe) {
                Ok(_) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
        if let Some(e) = last_err {
            return Err(format!("Could not copy the app ({e}). Close any Send to iPhone window and try again."));
        }
    }

    for link in links() {
        if let Some(parent) = link.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut sl = mslnk::ShellLink::new(&exe).map_err(|e| format!("Shortcut: {e:?}"))?;
        sl.set_working_dir(Some(dir.to_string_lossy().into_owned()));
        sl.set_name(Some("Send files to iPhone with a QR code".into()));
        sl.set_icon_location(Some(exe.to_string_lossy().into_owned()));
        sl.create_lnk(&link).map_err(|e| format!("Shortcut {}: {e:?}", link.display()))?;
    }

    let exe_s = exe.to_string_lossy().into_owned();
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(UNINSTALL_KEY)
        .map_err(|e| format!("Registry: {e}"))?;
    let reg = |r: std::io::Result<()>| r.map_err(|e| format!("Registry: {e}"));
    reg(key.set_value("DisplayName", &APP_NAME))?;
    reg(key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION")))?;
    reg(key.set_value("Publisher", &"qr-send"))?;
    reg(key.set_value("DisplayIcon", &exe_s))?;
    reg(key.set_value("InstallLocation", &dir.to_string_lossy().into_owned()))?;
    reg(key.set_value("UninstallString", &format!("\"{exe_s}\" --uninstall")))?;
    reg(key.set_value("QuietUninstallString", &format!("\"{exe_s}\" --uninstall --quiet")))?;
    reg(key.set_value("NoModify", &1u32))?;
    reg(key.set_value("NoRepair", &1u32))?;
    reg(key.set_value("EstimatedSize", &size_kb))?;
    // Replacing the exe closed the icon next to the clock; bring it back if it was on.
    if crate::tray::enabled() {
        let _ = Command::new(&exe).arg("--tray").spawn();
    }
    Ok(())
}

pub fn uninstall(quiet: bool) {
    if !quiet {
        let answer = rfd::MessageDialog::new()
            .set_title(APP_NAME)
            .set_description("Remove Send to iPhone from this PC?")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer != rfd::MessageDialogResult::Yes {
            return;
        }
    }
    let _ = crate::tray::set_enabled(false);
    crate::toast::unregister();
    close_other_instances();
    for link in links() {
        let _ = std::fs::remove_file(link);
    }
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL_KEY);

    if !quiet {
        rfd::MessageDialog::new()
            .set_title(APP_NAME)
            .set_description("Send to iPhone was removed.")
            .show();
    }
    // The folder holds this very exe: delete it a moment after we exit.
    if let Some(dir) = install_dir() {
        let _ = Command::new("cmd")
            .raw_arg(format!("/C ping -n 3 127.0.0.1 >NUL & rmdir /S /Q \"{}\"", dir.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}
