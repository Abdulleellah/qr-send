//! Windows notifications with buttons, for what arrived from the phone. The icon's process shows
//! them and hears about the clicks itself, for as long as it runs.

use crate::html_escape;
use std::path::Path;
use std::sync::Mutex;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, Interface, Result};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// The name Windows knows the app by; there is a debug one so that tests leave no trace in the
/// installed app's settings.
const APP: &str = if cfg!(debug_assertions) { "Abdulleellah.SendToIPhone.Debug" } else { "Abdulleellah.SendToIPhone" };
const KEY: &str = r"Software\Classes\AppUserModelId";
/// Clicks only get through while the notification object is alive.
const KEEP: usize = 20;

static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());

/// Name and picture for the notifications.
fn register() -> std::io::Result<()> {
    let picture = std::env::current_exe()?.with_file_name("icon.png");
    if !picture.exists() {
        std::fs::write(&picture, include_bytes!("../assets/icon_preview.png"))?;
    }
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(Path::new(KEY).join(APP))?;
    key.set_value("DisplayName", &crate::setup::APP_NAME)?;
    key.set_value("IconUri", &picture.to_string_lossy().into_owned())
}

/// Takes away what an earlier run left in the notification centre: nobody hears its buttons.
pub fn forget() {
    let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&HSTRING::from(APP)));
}

pub fn unregister() {
    forget();
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(Path::new(KEY).join(APP));
}

/// Shows it. `clicked` hears the word of the button, or `body` for a click anywhere else; it runs
/// on a thread of Windows. An error means nothing was shown.
pub fn show(title: &str, text: &str, body: &str, buttons: &[(&str, String)], clicked: fn(String)) -> Result<()> {
    register().map_err(windows::core::Error::from)?;
    let buttons: String = buttons
        .iter()
        .map(|(label, word)| {
            format!(r#"<action content="{}" arguments="{}" activationType="foreground"/>"#, html_escape(label), html_escape(word))
        })
        .collect();
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast launch="{}"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><actions>{buttons}</actions></toast>"#,
        html_escape(body),
        html_escape(title),
        html_escape(text)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::new(move |_, args: windows::core::Ref<windows::core::IInspectable>| {
        if let Some(args) = args.as_ref() {
            clicked(args.cast::<ToastActivatedEventArgs>()?.Arguments()?.to_string());
        }
        Ok(())
    }))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?;
    if notifier.Setting().is_ok_and(|s| s == NotificationSetting::DisabledForApplication) {
        return Ok(()); // The user does not want them.
    }
    notifier.Show(&toast)?;
    let mut shown = SHOWN.lock().unwrap();
    shown.push(toast);
    if shown.len() > KEEP {
        shown.remove(0);
    }
    Ok(())
}
