//! The iPhones and iPads connected for good (direct.rs), each with a key and a name of its own in
//! devices.txt next to the exe, so that one can be disconnected without the others.
//!
//! The QR in the window holds a key nobody has yet. It becomes a device when a phone opens the
//! connecting page with it.

use crate::{random_token, settings};
use std::io;
use std::path::PathBuf;

/// The single key of version 1.4.0, now the first device.
const OLD_KEY: &str = "direct_key";
/// The key in the QR.
const INVITE: &str = "direct_new";
const MAX_NAME: usize = 40;

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub key: String,
    pub name: String,
}

fn valid(key: &str) -> bool {
    key.len() >= 32 && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn file() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("devices.txt"))
}

pub fn all() -> Vec<Device> {
    match file().map(std::fs::read_to_string) {
        Some(Ok(text)) => parse(&text),
        _ => settings::get(OLD_KEY)
            .filter(|k| valid(k))
            .map(|key| Device { key, name: "iPhone".into() })
            .into_iter()
            .collect(),
    }
}

fn parse(text: &str) -> Vec<Device> {
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(key, _)| valid(key))
        .map(|(key, name)| Device { key: key.into(), name: clean(name).unwrap_or_else(|| "iPhone".into()) })
        .collect()
}

fn save(devices: &[Device]) -> io::Result<()> {
    let text: Vec<String> = devices.iter().map(|d| format!("{}\t{}", d.key, d.name)).collect();
    settings::replace(&file().ok_or(io::ErrorKind::NotFound)?, &text.join("\n"))?;
    if settings::get(OLD_KEY).is_some_and(|k| !k.is_empty()) {
        settings::set(&[(OLD_KEY, "")])?;
    }
    Ok(())
}

/// One line, not too long, nothing invisible.
fn clean(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}'))
        .take(MAX_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `name`, or "name 2" and so on when another device has it.
fn free_name(devices: &[Device], key: &str, name: &str) -> String {
    (1..)
        .map(|n| if n == 1 { name.to_string() } else { format!("{name} {n}") })
        .find(|name| !devices.iter().any(|d| d.key != key && d.name == *name))
        .unwrap()
}

pub fn find(key: &str) -> Option<Device> {
    all().into_iter().find(|d| d.key == key)
}

/// The key for the next QR. The same one until a phone has used it.
pub fn invite() -> io::Result<String> {
    let _one = settings::lock();
    if let Some(key) = settings::get(INVITE).filter(|k| valid(k)) {
        return Ok(key);
    }
    let key = random_token(32);
    settings::set(&[(INVITE, &key)])?;
    Ok(key)
}

/// A phone opened the connecting page: known already, or with the key from the QR.
pub fn join(key: &str, kind: &str) -> Option<Device> {
    let _one = settings::lock();
    if let Some(device) = find(key) {
        return Some(device);
    }
    if !valid(key) || settings::get(INVITE).as_deref() != Some(key) {
        return None;
    }
    let mut devices = all();
    let device = Device { key: key.into(), name: free_name(&devices, key, kind) };
    devices.push(device.clone());
    save(&devices).ok()?;
    let _ = settings::set(&[(INVITE, "")]);
    Some(device)
}

pub fn rename(key: &str, name: &str) -> Option<Device> {
    let _one = settings::lock();
    let name = clean(name)?;
    let mut devices = all();
    let name = free_name(&devices, key, &name);
    let device = devices.iter_mut().find(|d| d.key == key)?;
    device.name = name;
    let device = device.clone();
    save(&devices).ok()?;
    Some(device)
}

/// Its address stops working at once: the server looks here for every request.
pub fn forget(key: &str) -> io::Result<()> {
    let _one = settings::lock();
    let mut devices = all();
    devices.retain(|d| d.key != key);
    save(&devices)
}

pub fn forget_all() -> io::Result<()> {
    let _one = settings::lock();
    settings::set(&[(INVITE, "")])?;
    save(&[])
}

/// "the iPhone", or the name it was given.
pub fn called(name: &str) -> String {
    match name {
        "" | "iPhone" => "the iPhone".into(),
        "iPad" => "the iPad".into(),
        _ => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let key = "a".repeat(32);
        let list = parse(&format!("{key}\tآيفون عبدالإله\nshort\tx\n{}\t \n", "b".repeat(32)));
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].name.as_str(), list[1].name.as_str()), ("آيفون عبدالإله", "iPhone"));
        assert_eq!(free_name(&list, "c", "iPhone"), "iPhone 2");
        assert_eq!(free_name(&list, &list[1].key, "iPhone"), "iPhone");
        assert_eq!(clean(" a\tb\u{202E}\n").as_deref(), Some("ab"));
        assert_eq!(clean(" \n"), None);
    }
}
