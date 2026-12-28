//! The small message in the corner: something arrived or was sent without the page, or there is a newer
//! version.

use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::arrivals::{Click, Message};
use crate::host;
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
    log_trouble(try_to(title, text, &Click::Page, "sent", page, data));
}

pub fn arrived(message: &Message, page: &str, data: &Path) {
    log_trouble(try_to(&message.title, &message.text, &message.click, "arrived", page, data));
}

fn log_trouble(shown: Result<()>) {
    if let Err(error) = shown {
        crate::journal::log(format!("could not show a message: {error}"));
    }
}

/// The next one of the same kind takes its place.
fn try_to(title: &str, text: &str, click: &Click, kind: &str, page: &str, data: &Path) -> Result<()> {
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
    let button = match click {
        // Windows doesn't take messages of any length.
        Click::PageOr(link) if link.len() < 2000 => {
            format!("<actions><action content=\"Open\" activationType=\"protocol\" arguments=\"{}\"/></actions>", clean(link))
        }
        _ => String::new(),
    };
    // Windows opens the page by itself. Files are shown by us.
    let click_opens = if let Click::Show(_) = click { String::new() } else { format!(" activationType=\"protocol\" launch=\"{page}\"") };
    let message = XmlDocument::new()?;
    message.LoadXml(&HSTRING::from(format!(
        "<toast{click_opens}><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual>{button}<audio silent=\"true\"/></toast>",
        clean(title),
        clean(text)
    )))?;
    let message = ToastNotification::CreateToastNotification(&message)?;
    message.SetTag(&HSTRING::from(kind))?;
    if let Click::Show(files) = click {
        let files = files.clone();
        message.Activated(&TypedEventHandler::new(move |_, _| {
            let files = files.clone();
            std::thread::spawn(move || {
                host::prepare_thread();
                log_trouble(host::show_in_folder(&files));
            });
            Ok(())
        }))?;
        message.SetExpiresOnReboot(true)?;
        // It only listens for the click while we have it.
        static LAST: Mutex<Option<ToastNotification>> = Mutex::new(None);
        *LAST.lock().unwrap() = Some(message.clone());
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(unsafe { ID.to_string() }.unwrap_or_default()))?.Show(&message)
}
