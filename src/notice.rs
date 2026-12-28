//! The small message in the corner: something was sent without the page, or there is a newer version.

use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::send::Told;

const ICON: &[u8] = include_bytes!("../assets/icon_256.png");
const ID: PCWSTR = w!("PhoneDrop");
const ABOUT: PCWSTR = w!("Software\\Classes\\AppUserModelId\\PhoneDrop");

/// A click on it opens the page, where the Update button is.
pub fn newer(version: &str, page: &str, data: &Path) {
    say(&format!("Phone Drop {version} is out"), "Click here to update.", page, data);
}

/// A click on it opens the page.
pub fn show(told: &Told, page: &str, data: &Path) {
    let (title, text) = match told {
        Ok(what) => ("Ready for your phone", format!("{what}\nRun Phone Drop there and choose Get it.")),
        Err(why) => ("Not sent to your phone", why.clone()),
    };
    say(title, &text, page, data);
}

/// Says that it is being added, if that takes more than a moment.
pub fn while_busy<T>(what: &str, page: &str, data: &Path, work: impl FnOnce() -> T) -> T {
    let (done, is_done) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if is_done.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
                say("Getting it ready for your phone", &format!("{what}\nYou'll see a message when it's ready."), page, data);
            }
        });
        let result = work();
        drop(done);
        result
    })
}

pub fn say(title: &str, text: &str, page: &str, data: &Path) {
    if let Err(error) = try_to(title, text, page, data) {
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
