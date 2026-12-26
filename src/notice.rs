//! The small message in the corner after something was sent without the page.

use std::path::Path;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::send::Told;

const ICON: &[u8] = include_bytes!("../assets/icon_256.png");
const ID: PCWSTR = w!("PhoneDrop");
const ABOUT: PCWSTR = w!("Software\\Classes\\AppUserModelId\\PhoneDrop");

/// A click on it opens the page.
pub fn show(told: &Told, page: &str, data: &Path) {
    let (title, text) = match told {
        Ok(what) => ("Ready for your phone", format!("{what}\nRun Phone Drop there and choose Get it.")),
        Err(why) => ("Not sent to your phone", why.clone()),
    };
    if let Err(error) = try_to(title, &text, page, data) {
        crate::journal::log(format!("could not show a message: {error}"));
    }
}

fn try_to(title: &str, text: &str, page: &str, data: &Path) -> Result<()> {
    let icon = data.join("icon.png");
    // Again after an update that comes with a new one.
    if std::fs::read(&icon).ok().as_deref() != Some(ICON) {
        std::fs::write(&icon, ICON)?;
    }
    // Without these, Windows doesn't show messages from a program that wasn't installed.
    for (name, value) in [(w!("DisplayName"), "Phone Drop"), (w!("IconUri"), &*icon.to_string_lossy())] {
        let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let size = (value.len() * 2) as u32;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ABOUT, name, REG_SZ.0, Some(value.as_ptr() as _), size).ok()? };
    }
    let clean = |text: &str| crate::server::escaped(&text.replace(|letter: char| letter.is_control() && letter != '\n', " "));
    let message = XmlDocument::new()?;
    message.LoadXml(&HSTRING::from(format!(
        "<toast activationType=\"protocol\" launch=\"{page}\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"true\"/></toast>",
        clean(title),
        clean(text)
    )))?;
    let message = ToastNotification::CreateToastNotification(&message)?;
    message.SetTag(&HSTRING::from("sent"))?; // the next one takes its place
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(unsafe { ID.to_string() }.unwrap_or_default()))?.Show(&message)
}
