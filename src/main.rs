//! Phone Drop: copied text, photos and files from a phone to this computer and back, over the
//! person's own network. It lives next to the clock, and its page opens in the browser.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod arrivals;
mod autostart;
mod clipboard;
mod fetch;
mod firewall;
mod folder;
mod here;
mod host;
mod inbox;
mod incoming;
mod journal;
mod multipart;
mod networks;
mod news;
mod notice;
mod outbox;
mod phones;
mod picture;
mod places;
mod send;
mod server;
mod update;

use std::path::PathBuf;
use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

/// The ones that are followed by a value.
const WITH_VALUE: [&str; 7] = ["--port", "--data", "--save-to", "--pretend-network", "--menus", "--messages", "--after"];

/// Everything that isn't an option is a file for the phone. Explorer's "Send to" gives them that way,
/// and so does dropping files on the program's icon.
fn files_in(arguments: &[String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        if WITH_VALUE.contains(&&**argument) {
            rest.next();
        } else if !argument.starts_with("--") {
            files.push(argument.into());
        }
    }
    files
}

/// How a newer version is started: like this one, but the page is already open.
fn arguments_after_update(arguments: &[String]) -> Vec<String> {
    let mut kept = vec!["--tray".to_string()];
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let value = if WITH_VALUE.contains(&&**argument) { rest.next() } else { None };
        if argument.starts_with("--") && !["--tray", "--copied", "--after"].contains(&&**argument) {
            kept.push(argument.clone());
            kept.extend(value.cloned());
        }
    }
    kept
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let after = |name: &str| arguments.iter().skip_while(|argument| *argument != name).nth(1);
    let port = after("--port").and_then(|port| port.parse().ok()).unwrap_or(8765);
    if let Some(code) = host::errand(&arguments, port) {
        std::process::exit(code);
    }
    host::prepare();
    if let Some(before) = after("--after").and_then(|process| process.parse().ok()) {
        host::wait_for_end(before);
    }
    let page = format!("http://localhost:{port}");
    let data = after("--data").map(PathBuf::from).unwrap_or_else(host::data);
    // A copy for tests stays out of the person's menus and keys, and shows no icon and no messages.
    let for_real = after("--data").is_none();

    let (files, copied) = (files_in(&arguments), has("--copied"));
    let sends = copied || !files.is_empty();
    let send = {
        let (page, data) = (page.clone(), data.clone());
        move |files: &[PathBuf]| {
            let told = if files.is_empty() { send::copied(port, &data.join("tmp")) } else { send::files(port, files) };
            if for_real {
                notice::show(&told, &page, &data);
            }
            told.is_ok()
        }
    };

    // One at a time: opening it again just shows the first one's page, or gives it the files.
    let Some(only_one) = host::only_one(port, !sends) else {
        std::process::exit(if sends && !send(&files) { 1 } else { 0 });
    };
    host::clean_up();
    let hidden = has("--tray") || sends;
    let tell: update::Tell = {
        let (page, data) = (page.clone(), data.clone());
        Box::new(move |version| notice::newer(version, &page, &data))
    };
    let tell_arrived: Option<arrivals::Tell> = if for_real {
        let (page, data) = (page.clone(), data.clone());
        Some(Box::new(move |message| notice::arrived(message, &page, &data)))
    } else {
        after("--messages").cloned().map(arrivals::write_to)
    };
    let notice_data = data.clone();
    let options = server::Options {
        port,
        data,
        folder: after("--save-to").map(PathBuf::from).unwrap_or_else(host::downloads),
        use_clipboard: !has("--no-clipboard"),
        pretend: after("--pretend-network").and_then(|address| address.parse().ok()),
        menus: if for_real { host::menus() } else { after("--menus").map(PathBuf::from).into_iter().collect() },
        keys: if for_real { host::take_keys() } else { None },
        tell: for_real.then_some(tell),
        tell_arrived,
        arguments: arguments_after_update(&arguments),
    };
    let keys = options.keys;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("no runtime");
    let app = match runtime.block_on(server::App::start(options)) {
        Ok(app) => app,
        Err(problem) => {
            journal::log(&problem);
            // Also when it starts by itself: a phone that finds nobody can't say why.
            if !hidden || for_real {
                host::message(&problem);
            }
            std::process::exit(1);
        }
    };
    let served = app.clone();
    std::thread::spawn(move || runtime.block_on(served.serve()));
    if hidden
        && for_real
        && let Some(trouble) = app.inbox.folder.trouble()
    {
        notice::say("Files from your phone can't be saved", &format!("{trouble}. Click here to choose another folder."), &page, &notice_data);
    }
    if sends {
        let send = send.clone();
        std::thread::spawn(move || send(&files));
    }
    let send_copied = move || {
        let send = send.clone();
        std::thread::spawn(move || send(&[]));
    };

    // If it starts by itself, keep that working after the program was moved to another folder.
    if autostart::is_on() {
        let _ = autostart::set(true);
    }

    let open_item = MenuItem::new("Open Phone Drop", true, None);
    let copied_item = MenuItem::new(format!("Send what I copied{}", keys.map(|keys| format!("\t{keys}")).unwrap_or_default()), true, None);
    let folder_item = MenuItem::new("Open received files", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[&open_item, &copied_item, &folder_item, &PredefinedMenuItem::separator(), &quit_item]);
    let tray = for_real.then(|| host::tray_icon().with_menu(Box::new(menu)).with_tooltip("Phone Drop").build());

    {
        let page = page.clone();
        only_one.when_opened_again(move || host::open(&page));
    }
    {
        let page = page.clone();
        let ids = [open_item.id(), folder_item.id(), quit_item.id(), copied_item.id()].map(Clone::clone);
        let (send_copied, app) = (send_copied.clone(), app.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| match ids.iter().position(|id| *id == event.id) {
            Some(0) => host::open(&page),
            Some(1) => {
                if app.open_folder().is_err() {
                    host::open(&page); // it says why
                }
            }
            Some(2) => host::quit(),
            Some(3) => send_copied(),
            _ => {}
        })));
    }
    {
        let page = page.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                host::open(&page);
            }
        }));
    }
    if !hidden || tray.as_ref().is_some_and(|tray| tray.is_err()) {
        host::open(&page);
    }
    host::run_until_quit(send_copied);
    drop(tray);
    app.inbox.settle();
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_options_are_told_apart() {
        let given = ["--port", "8765", "C:\\a b.pdf", "--no-clipboard", "--copied", "--after", "12", "C:\\c.txt", "--tray"].map(String::from);
        assert_eq!(files_in(&given), ["C:\\a b.pdf", "C:\\c.txt"].map(PathBuf::from));
        assert_eq!(arguments_after_update(&given), ["--tray", "--port", "8765", "--no-clipboard"]);
    }
}
