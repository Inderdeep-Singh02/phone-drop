//! What the phone sent: text goes on the clipboard, everything else to Downloads as well.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::folder::Folder;
use crate::incoming::{Incoming, Piece, write};
use crate::journal::log;
use crate::{clipboard, host, picture};

/// Longer ones are saved as a file.
const LONGEST_TEXT: usize = 1 << 20;
/// Files arriving this close together are copied as one group.
const TOGETHER: Duration = Duration::from_secs(20);
/// So many of the newest stay on the list, with this much text altogether.
const LISTED: usize = 500;
const LISTED_TEXT: usize = 8 << 20;
/// How much of a text the page gets.
const SHOWN_TEXT: usize = 4000;
/// While many arrive, the list is written and the files are copied only this often, and again at the end.
const PACE: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub at: f64,
    /// text, image or file
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Serialize)]
pub struct Row {
    #[serde(flatten)]
    item: Item,
    /// Moved or deleted since.
    missing: bool,
    /// Only the start of the text.
    cut: bool,
    /// It can be opened from the page.
    opens: bool,
}

/// What became of something that arrived.
pub struct Kept {
    pub item: Item,
    /// Where a file is, for sentences.
    pub place: String,
    /// False if another program was using the clipboard.
    pub copied: bool,
}

#[derive(Default)]
struct Held {
    items: Vec<Item>,
    listed_at: Option<Instant>,
    unlisted: bool,
    group: Vec<PathBuf>,
    group_at: Option<Instant>,
    copied_at: Option<Instant>,
    uncopied: bool,
}

pub struct Inbox {
    pub folder: Folder,
    list: PathBuf,
    temporary: PathBuf,
    use_clipboard: bool,
    held: Mutex<Held>,
}

impl Inbox {
    pub fn open(data: &Path, folder: Folder, use_clipboard: bool) -> Self {
        let (list, temporary) = (data.join("items.json"), data.join("tmp"));
        let mut items = match std::fs::read_to_string(&list) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                // Keep it for a look, rather than write over it.
                log(format!("could not read items.json, starting a new list: {error}"));
                let _ = std::fs::rename(&list, data.join("items.damaged.json"));
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        shorten(&mut items);
        Self { folder, list, temporary, use_clipboard, held: Mutex::new(Held { items, ..Default::default() }) }
    }

    fn save(&self, held: &mut Held) -> std::io::Result<()> {
        let new = self.list.with_extension("tmp");
        std::fs::write(&new, serde_json::to_vec(&held.items)?)?;
        std::fs::rename(new, &self.list)?;
        (held.listed_at, held.unlisted) = (Some(Instant::now()), false);
        Ok(())
    }

    /// What arrived is safe already, so a list that can't be written only gets a note in the log.
    fn add(&self, held: &mut Held, item: Item) {
        held.items.push(item);
        shorten(&mut held.items);
        held.unlisted = true;
        if held.listed_at.is_none_or(|at| at.elapsed() >= PACE) {
            self.write_list(held);
        }
    }

    fn write_list(&self, held: &mut Held) {
        if let Err(error) = self.save(held) {
            log(format!("could not write the list: {error}"));
        }
    }

    /// Call when nothing more is coming, and before the program ends.
    pub fn settle(&self) {
        let mut held = self.held.lock().unwrap();
        if held.unlisted {
            self.write_list(&mut held);
        }
        if held.uncopied {
            self.copy_group(&mut held, None);
        }
    }

    fn new_item(kind: &str) -> std::io::Result<Item> {
        Ok(Item { id: host::random_id()?, at: host::now(), kind: kind.into(), text: None, name: None, path: None, size: None })
    }

    /// What arrived is safe already, so a busy clipboard only gets a note in the log.
    fn copy(&self, set: impl FnOnce() -> windows::core::Result<()>) -> bool {
        if self.use_clipboard
            && let Err(error) = set()
        {
            log(format!("could not copy it: {error}"));
            return false;
        }
        true
    }

    fn copy_group(&self, held: &mut Held, text: Option<&str>) -> bool {
        held.group.retain(|path| path.exists());
        let copied = self.copy(|| clipboard::set_files(&held.group, text));
        (held.copied_at, held.uncopied) = (Some(Instant::now()), false);
        copied
    }

    fn add_text(&self, text: &str) -> std::io::Result<Kept> {
        let item = Item { text: Some(text.into()), ..Self::new_item("text")? };
        let mut held = self.held.lock().unwrap();
        self.add(&mut held, item.clone());
        held.group.clear();
        held.uncopied = false;
        let copied = self.copy(|| clipboard::set_text(text));
        Ok(Kept { item, place: String::new(), copied })
    }

    /// `text` is what is in it, if it can be pasted as text too.
    fn add_file(&self, name: &str, mut piece: Piece, text: Option<&str>) -> Result<Kept, String> {
        // A large one stays where it is already, also if the person chose another folder meanwhile.
        let folder = piece.folder().map_or_else(|| self.folder.ready(), |folder| Ok(folder.into()))?;
        let mut name = clean_name(name, room_in(&folder));
        let kind = picture::kind(piece.start());
        let (stem, ending) = split_name(&name);
        if let Some(kind) = kind {
            let ending = ending.to_ascii_lowercase();
            if ending != format!(".{kind}") && !(kind == "jpg" && ending == ".jpeg") {
                name = format!("{stem}.{kind}");
            }
        } else if ending.is_empty() && piece.kind == "text/plain" {
            name += ".txt";
        }
        let failed = |error: std::io::Error| self.folder.failed(&folder, &error);
        let jpg = if kind == Some("heic") { self.as_jpg(&piece.read().map_err(failed)?) } else { None };
        let saved = match &jpg {
            Some(jpg) => save_new(&folder, &format!("{}.jpg", split_name(&name).0), |path| write(path, jpg)),
            None => save_new(&folder, &harmless(name), |path| piece.save(path)),
        };
        let path = saved.map_err(failed)?;
        self.folder.worked();
        let mut item = Self::new_item(if picture::is_shown(&path) { "image" } else { "file" }).map_err(failed)?;
        item.name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        item.size = Some(jpg.map_or(piece.size, |jpg| jpg.len() as u64));
        item.path = Some(path.clone());

        let mut held = self.held.lock().unwrap();
        self.add(&mut held, item.clone());
        if held.group_at.is_none_or(|at| at.elapsed() >= TOGETHER) {
            held.group.clear();
        }
        held.group.push(path);
        held.group_at = Some(Instant::now());
        // Every time for a few, so that they can be pasted right away.
        let now = held.group.len() <= 10 || held.copied_at.is_none_or(|at| at.elapsed() >= PACE);
        held.uncopied = !now;
        let text = text.filter(|_| held.group.len() == 1);
        let copied = !now || self.copy_group(&mut held, text);
        Ok(Kept { item, place: self.folder.place_of(&folder), copied })
    }

    /// None if Windows can't read it, or there is no room for that. The original is then kept as it is.
    fn as_jpg(&self, data: &[u8]) -> Option<Vec<u8>> {
        let id = host::random_id().ok()?;
        let (from, to) = (self.temporary.join(format!("{id}.heic")), self.temporary.join(format!("{id}.jpg")));
        let written = std::fs::write(&from, data).map_err(|error| error.to_string());
        let made = written.and_then(|()| picture::heic_to_jpg(&from, &to).map_err(|error| error.to_string()));
        let jpg = made.and_then(|()| std::fs::read(&to).map_err(|error| error.to_string()));
        let _ = std::fs::remove_file(&from);
        let _ = std::fs::remove_file(&to);
        match jpg {
            Ok(jpg) if !jpg.is_empty() => Some(jpg),
            other => {
                log(format!("could not make a JPG, kept the original: {}", other.err().unwrap_or_default()));
                None
            }
        }
    }

    // ------------------------------------------------------------------ for the page

    /// The newest first, and how many there are. This asks the disk about each, so not on the server's thread.
    pub fn rows(&self, most: usize) -> (Vec<Row>, usize) {
        let held = self.held.lock().unwrap();
        let (items, count) = (held.items.iter().rev().take(most).cloned().collect::<Vec<_>>(), held.items.len());
        drop(held);
        (items.into_iter().map(row).collect(), count)
    }

    pub fn find(&self, id: &str) -> Option<Item> {
        self.held.lock().unwrap().items.iter().find(|item| item.id == id).cloned()
    }

    pub fn copy_again(&self, item: &Item) -> Result<(), String> {
        let mut held = self.held.lock().unwrap();
        held.group.clear();
        held.uncopied = false;
        let done = match (&item.text, &item.path) {
            (Some(text), _) => clipboard::set_text(text),
            (_, Some(path)) if path.is_file() => clipboard::set_files(std::slice::from_ref(path), None),
            _ => return Err("the file was moved or deleted".into()),
        };
        done.map_err(|_| "another program is using the clipboard".into())
    }

    /// Takes it off the list. Saved files are never deleted from here.
    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        let mut held = self.held.lock().unwrap();
        held.items.retain(|item| item.id != id);
        self.save(&mut held)
    }

    /// The same for everything on it.
    pub fn clear(&self) -> std::io::Result<()> {
        let mut held = self.held.lock().unwrap();
        held.items.clear();
        self.save(&mut held)
    }

    // --------------------------------------------------------------- from the phone

    /// Keeps one thing the Shortcut sent.
    pub fn receive(&self, incoming: Incoming) -> Result<Kept, String> {
        let Incoming { text, file, .. } = incoming;
        let about = |field: &str, piece: &Piece| {
            let short = |text: &str| if text.is_empty() { "-".into() } else { text.chars().take(80).collect::<String>() };
            format!("{field}: type={} ext={} {} bytes", short(&piece.kind), short(split_name(&piece.name).1), piece.size)
        };
        let seen = [("text", &text), ("file", &file)].map(|(field, piece)| piece.as_ref().map(|piece| about(field, piece)));
        log(format!("received {}", seen.into_iter().flatten().collect::<Vec<_>>().join(", ")));

        let words = text.as_ref().map(|text| String::from_utf8_lossy(text.start()));
        let choice = choose(words.as_deref(), file.as_ref().map(|file| (&*file.name, &*file.kind, file.start(), file.size)));
        let (name, file) = file.map_or(Default::default(), |file| (file.name.clone(), Some(file)));
        match (choice, text, file) {
            (Choice::Text(_), Some(text), _) if text.size > LONGEST_TEXT as u64 => {
                let stem = Some(split_name(&name).0).filter(|stem| !stem.is_empty()).unwrap_or("Text");
                self.add_file(&format!("{stem}.txt"), text, None)
            }
            (Choice::Text(text), ..) => self.add_text(&text).map_err(|error| error.to_string()),
            (Choice::File(text), _, Some(file)) => self.add_file(&name, file, text.as_deref()),
            _ => Err("nothing was sent".into()),
        }
    }
}

fn shorten(items: &mut Vec<Item>) {
    items.drain(..items.len().saturating_sub(LISTED));
    let mut room = LISTED_TEXT;
    let mut fits: Vec<bool> = items
        .iter()
        .rev()
        .map(|item| {
            let length = item.text.as_ref().map_or(0, String::len);
            let fits = length <= room;
            room = room.saturating_sub(length);
            fits
        })
        .collect();
    items.retain(|_| fits.pop().unwrap_or(true));
}

fn row(mut item: Item) -> Row {
    let missing = item.kind != "text" && !item.path.as_ref().is_some_and(|path| path.is_file());
    let mut cut = false;
    if let Some(text) = &mut item.text
        && let Some((end, _)) = text.char_indices().nth(SHOWN_TEXT)
    {
        text.truncate(end);
        cut = true;
    }
    let opens = !cut && !missing && opens(&item);
    Row { item, missing, cut, opens }
}

/// Web pages, and files that only get shown. Programs and scripts never open from here.
pub fn opens(item: &Item) -> bool {
    const SHOWN: [&str; 33] = [
        "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "mov", "mp4", "m4v", "avi", "mkv", "webm", "3gp", "mp3", "m4a",
        "wav", "aac", "flac", "ogg", "opus", "pdf", "txt", "docx", "xlsx", "pptx", "doc", "xls", "ppt", "odt",
    ];
    match (&item.text, &item.path) {
        (Some(text), _) => is_link(text),
        (_, Some(path)) => SHOWN.contains(&&*ending_of(path)),
        _ => false,
    }
}

pub fn is_link(text: &str) -> bool {
    let site = text.strip_prefix("https://").or(text.strip_prefix("http://"));
    site.is_some_and(|site| site.starts_with(|letter: char| letter.is_alphanumeric() || letter == '[')) && !text.contains(char::is_whitespace)
}

fn ending_of(path: &Path) -> String {
    path.extension().and_then(|ending| ending.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Saves it under a free name. Existing files are never replaced.
fn save_new(folder: &Path, name: &str, mut save: impl FnMut(&Path) -> std::io::Result<()>) -> std::io::Result<PathBuf> {
    let (stem, ending) = split_name(name);
    let path = |number: u32| folder.join(if number == 1 { name.to_string() } else { format!("{stem} ({number}){ending}") });
    let taken = |number| path(number).symlink_metadata().is_ok();
    let mut tries = 0;
    loop {
        // The first free number, in a few steps even if there are thousands: up to where it is free, and
        // then back to where it begins.
        let (mut last, mut free) = (0, 1);
        while taken(free) {
            (last, free) = (free, free * 2);
        }
        while free - last > 1 {
            let middle = last + (free - last) / 2;
            if taken(middle) { last = middle } else { free = middle }
        }
        let path = path(free);
        match save(&path) {
            Ok(()) => {
                // Windows leaves out some letters at the end of a name. The mark has to go on the file itself.
                let real = path.canonicalize().unwrap_or_else(|_| path.clone());
                mark_as_received(&real);
                return Ok(path.with_file_name(real.file_name().unwrap_or_default()));
            }
            // Somebody was faster.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => tries += 1,
            Err(error) => return Err(error),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Choice {
    Text(String),
    /// With its text, if that is worth copying too.
    File(Option<String>),
    Nothing,
}

/// The Shortcut sends everything both ways, as text and as a file: its name, its type and what is in it.
/// Which one is it really? None is what didn't come at all, as from the page in a phone's browser.
/// The file is given by its name, its kind, its data or how that starts, and its size.
fn choose(text: Option<&str>, file: Option<(&str, &str, &[u8], u64)>) -> Choice {
    let words = text.unwrap_or("");
    if is_link(words.trim()) {
        return Choice::Text(words.trim().into());
    }
    let just_text = || if words.is_empty() { Choice::Nothing } else { Choice::Text(words.into()) };
    let Some((name, kind, data, size)) = file else { return just_text() };
    let (stem, ending) = split_name(name);
    if data.is_empty() {
        // An empty file comes with its name as the text.
        let is_file = !name.is_empty() && !is_copied(stem) && ["", name, stem].contains(&words);
        return if is_file { Choice::File(None) } else { just_text() };
    }
    if picture::kind(data).is_some() {
        return Choice::File(None);
    }
    let plain = if size > LONGEST_TEXT as u64 { None } else { as_plain_text(name, kind, data) };
    // U+FFFC stands for a picture inside the text; on its own there is no text to keep.
    let has_words = !words.trim_matches(['\u{fffc}', ' ', '\r', '\n']).is_empty();
    if plain.is_none() && !(has_words && is_formatted_text(name, data)) {
        return Choice::File(None);
    }
    let words = if words.is_empty() { plain.unwrap_or_default() } else { words.into() };
    // Nothing on Windows opens these two.
    let is_apples = data.starts_with(b"rtfd\0") || ending.eq_ignore_ascii_case(".webarchive");
    let is_file = !is_copied(stem) && !is_apples && (text.is_none() || !ending.is_empty());
    if is_file { Choice::File(Some(words)) } else { Choice::Text(words) }
}

/// The name an iPhone gives to what was copied or typed, like "Clipboard 22 Dec 2026 at 21.39". In other
/// languages it still has the time in it.
fn is_copied(stem: &str) -> bool {
    ["", "Text", "Rich Text", "Clipboard"].contains(&stem) || stem.starts_with("Clipboard ") || has_this_time(stem, host::local_time())
}

fn has_this_time(name: &str, [year, _, _, hour, minute, _]: [u16; 6]) -> bool {
    let numbers: Vec<i32> = name.split(|letter: char| !letter.is_ascii_digit()).filter_map(|number| number.parse().ok()).collect();
    let now = i32::from(hour) * 60 + i32::from(minute);
    // It may say 9.39 for 21.39, and the phone's clock isn't quite the same.
    let is_now = |pair: &[i32]| pair[0] < 24 && pair[1] < 60 && (pair[0] * 60 + pair[1] - now + 5).rem_euclid(12 * 60) <= 10;
    numbers.contains(&i32::from(year)) && numbers.windows(2).any(is_now)
}

/// The name and its ending. The .39 in "Clipboard 22 Dec at 21.39" is a time, not an ending.
fn split_name(name: &str) -> (&str, &str) {
    let hidden = name.len() - name.trim_start_matches('.').len();
    match name[hidden..].rfind('.').map(|dot| name.split_at(hidden + dot)) {
        Some((stem, ending)) if ending.contains(char::is_alphabetic) => (stem, ending),
        _ => (name, ""),
    }
}

/// The name, or with a number if that one is taken.
pub fn free_name(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let (stem, ending) = split_name(name);
    let numbered = (2..).map(|number| format!("{stem} ({number}){ending}"));
    std::iter::once(name.to_string()).chain(numbered).find(|name| !is_taken(name)).unwrap()
}

/// What browsers do with a download: Windows then warns before it runs a program from somewhere else, and
/// Office opens a document without running what is inside. Photos, videos and sound need no such care.
fn mark_as_received(path: &Path) {
    if picture::is_shown(path) || ["heic", "heif", "mov", "mp4", "m4v", "mp3", "m4a", "wav"].contains(&&*ending_of(path)) {
        return;
    }
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n"); // some USB sticks can't keep it
}

/// Copied text often arrives as RTF or RTFD, sometimes without an ending.
fn is_formatted_text(name: &str, data: &[u8]) -> bool {
    let (stem, ending) = split_name(name);
    let ending = ending.to_ascii_lowercase();
    data.starts_with(b"rtfd\0")
        || data.starts_with(b"{\\rtf")
        || [".rtf", ".rtfd", ".webarchive"].contains(&&*ending)
        || (!name.is_empty() && is_copied(stem) && ["", ".html", ".htm"].contains(&&*ending))
}

/// The text in a .txt or nameless text upload, or None if it is a real file.
fn as_plain_text(name: &str, kind: &str, data: &[u8]) -> Option<String> {
    let ending = split_name(name).1.to_ascii_lowercase();
    if !(ending == ".txt" || (ending.is_empty() && ["", "text/plain"].contains(&kind))) {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    Some(text.trim_start_matches('\u{feff}').into())
}

/// A name that Windows and phones accept, and that can't lead to another folder.
pub fn safe_name(name: &str) -> String {
    clean_name(name, 80)
}

/// How long a name can be there: most programs open a path of up to 259 letters, and there may come a number
/// after it, or ".download".
fn room_in(folder: &Path) -> usize {
    240usize.saturating_sub(folder.as_os_str().encode_wide().count()).clamp(40, 200)
}

/// `longest` is without the ending.
fn clean_name(name: &str, longest: usize) -> String {
    // Letters that turn the reading direction, or that nobody sees, can make a program look like a document.
    let hidden = |letter: char| {
        matches!(letter, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let fits = |letter: char| if letter.is_control() || r#"<>:"/\|?*"#.contains(letter) { '_' } else { letter };
    let name: String = host::composed(name).chars().filter(|&letter| !hidden(letter)).map(fits).collect();
    let name = name.trim_matches([' ', '.']);
    let (stem, ending) = Some(split_name(name)).filter(|(_, ending)| ending.len() <= 20).unwrap_or((name, ""));
    let first = stem.split('.').next().unwrap_or("").to_ascii_lowercase();
    let numbered = first.strip_prefix("com").or(first.strip_prefix("lpt"));
    let reserved = ["con", "prn", "aux", "nul"].contains(&&*first)
        || numbered.is_some_and(|number| number.len() == 1 && number.starts_with(|digit: char| digit.is_ascii_digit()));
    let mut room = longest;
    let fitting = |letter: &char| {
        let fits = letter.len_utf16() <= room;
        room = room.saturating_sub(letter.len_utf16());
        fits
    };
    let stem: String = if reserved { format!("_{stem}") } else { stem.into() }.chars().take_while(fitting).collect();
    // Windows leaves these out at the end, which would make it another name than the one we know.
    let name = format!("{stem}{ending}").trim_end_matches([' ', '.']).to_string();
    if stem.is_empty() {
        let [year, month, day, hour, minute, second] = host::local_time();
        return format!("phone_{year:04}-{month:02}-{day:02}_{hour:02}{minute:02}{second:02}{name}");
    }
    name
}

/// Explorer acts on some files by itself, as soon as it shows the folder. Browsers rename them as well.
fn harmless(name: String) -> String {
    let lower = name.to_ascii_lowercase();
    let ending = lower.rsplit_once('.').map_or("", |(_, ending)| ending);
    if ["desktop.ini", "thumbs.db"].contains(&&*lower) {
        return format!("_{name}");
    }
    let acts = ["lnk", "url", "scf", "local", "library-ms", "search-ms", "searchconnector-ms"].contains(&ending)
        || (ending.starts_with('{') && ending.ends_with('}'));
    if acts { name + ".download" } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_split_and_made_safe() {
        assert_eq!(split_name("Clipboard 22 Dec 2026 at 21.39"), ("Clipboard 22 Dec 2026 at 21.39", ""));
        assert_eq!(split_name("movie.3gp"), ("movie", ".3gp"));
        assert_eq!(split_name("a.tar.gz"), ("a.tar", ".gz"));
        assert_eq!(split_name(".hidden"), (".hidden", ""));
        assert_eq!(split_name(""), ("", ""));
        assert_eq!(safe_name("..\\..\\evil.html"), "_.._evil.html");
        assert_eq!(safe_name("C:/Windows/x.exe"), "C__Windows_x.exe");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("bill\u{202e}fdp.exe"), "billfdp.exe");
        assert_eq!(safe_name("bill\u{61c}\u{200b}.pdf\u{2060}.exe"), "bill.pdf.exe");
        assert_eq!(safe_name("LPT1"), "_LPT1");
        assert_eq!(safe_name("company.pdf"), "company.pdf");
        assert_eq!(safe_name("हिंदी नोट.pdf"), "हिंदी नोट.pdf");
        assert_eq!(safe_name("क्‍ष 👨‍👩‍👧.pdf"), "क्‍ष 👨‍👩‍👧.pdf", "joined letters stay joined");
        assert!(safe_name(" .. ").starts_with("phone_20"));
        assert_eq!(safe_name(&("é".repeat(200) + ".pdf")).chars().count(), 84);
    }

    #[test]
    fn ordinary_names_stay_as_they_are() {
        for name in ["100% & more #1 +;=.pdf", "don't (2) [x] {y}.txt", "Dr. Smith contract", "Plan v1.2 final.docx", "a.b.c", "日本語（第3話）【完】.mp4", "it's ~$ `ok`, really!.pdf"] {
            assert_eq!(harmless(safe_name(name)), name);
        }
        // From a Mac or an iPhone: the accents are letters of their own.
        assert_eq!(safe_name("Re\u{301}sume\u{301} \u{1112}\u{1161}\u{11ab}.pdf"), "Résumé 한.pdf");
    }

    #[test]
    fn names_never_end_in_what_windows_leaves_out() {
        let program = |fill: usize| format!("{}.exe{}", "s".repeat(fill), " ".repeat(90));
        let names = ["setup1.exe        zzz".into(), program(76) + "zzz", program(76), program(195) + "x", "a.txt. . .".into(), "a.b      ".into()];
        for name in names.iter().flat_map(|name| [safe_name(name), clean_name(name, 200)]) {
            assert!(!name.ends_with([' ', '.']) && !name.is_empty(), "{name:?}");
        }
        assert_eq!(safe_name("setup1.exe        zzz"), "setup1.exe        zzz", "it isn't a program, and doesn't become one");
    }

    #[test]
    fn what_explorer_acts_on_gets_another_ending() {
        for (name, safe) in [
            ("desktop.ini", "_desktop.ini"),
            ("Thumbs.db", "_Thumbs.db"),
            ("Bank.LNK", "Bank.LNK.download"),
            ("a.url", "a.url.download"),
            ("a.scf", "a.scf.download"),
            ("setup.exe.local", "setup.exe.local.download"),
            ("a.library-ms", "a.library-ms.download"),
            ("a.searchConnector-ms", "a.searchConnector-ms.download"),
            ("a.{2559a1f2-21d7-11d4-bdaf-00c04f60b9f0}", "a.{2559a1f2-21d7-11d4-bdaf-00c04f60b9f0}.download"),
            ("tool.dll", "tool.dll"),
            ("settings.ini", "settings.ini"),
            ("local", "local"),
        ] {
            assert_eq!(harmless(clean_name(name, 200)), safe);
        }
    }

    #[test]
    fn text_is_told_apart_from_files() {
        let text = |text: &str| Choice::Text(text.into());
        let both = |text: &str| Choice::File(Some(text.into()));
        let choose = |text, name, kind, data: &[u8]| choose(Some(text), Some((name, kind, data, data.len() as u64)));
        let (clip, page) = ("Clipboard 22 Dec 2026 at 21.39", "Clipboard 22 Dec 2026 at 21.39.html");
        assert_eq!(choose(" https://example.com/a?b=1 ", "page.html", "text/html", b"<html>"), text("https://example.com/a?b=1"));
        assert_eq!(super::choose(Some("see https://example.com"), None), text("see https://example.com"));
        assert_eq!(choose("bold", "Rich Text.rtf", "text/rtf", b"{\\rtf1 bold}"), text("bold"));
        assert_eq!(choose("from a photo", clip, "application/octet-stream", b"rtfd\0..."), text("from a photo"));
        assert_eq!(choose("a note", "My note.rtfd", "application/octet-stream", b"rtfd\0..."), text("a note"));
        assert_eq!(choose("\u{fffc}", clip, "application/octet-stream", b"rtfd\0..."), Choice::File(None));
        assert_eq!(choose("", "Text.txt", "text/plain", b"\xef\xbb\xbfonly file"), text("only file"));
        assert_eq!(choose("web", page, "text/html", b"<b>web</b>"), text("web"));
        assert_eq!(choose("name", "table.csv", "text/csv", b"a,b"), Choice::File(None));
        assert_eq!(choose("name", "site.html", "text/html", b"<b>"), Choice::File(None));
        assert_eq!(choose("IMG_1", "IMG_1.txt", "text/plain", b"\xff\xd8\xff\xe0"), Choice::File(None));
        assert_eq!((choose("", "", "", b""), super::choose(None, None)), (Choice::Nothing, Choice::Nothing));

        // A file that somebody shares stays a file.
        assert_eq!(choose("to do", "Notes.txt", "text/plain", b"to do"), both("to do"));
        assert_eq!(choose("terms", "Contract.rtf", "text/rtf", b"{\\rtf1 terms}"), both("terms"));
        assert_eq!(super::choose(None, Some(("Text.txt", "text/plain", b"x", 1))), text("x"));
        assert_eq!(super::choose(None, Some(("Text.txt", "text/plain", b"only the start", 9 << 20))), Choice::File(None));
        assert_eq!(super::choose(None, Some(("README", "text/plain", b"read me", 7))), both("read me"));
        // An empty one too, and its name isn't what was copied.
        for (words, name) in [("empty", "empty.txt"), ("", "empty.txt"), ("empty.dat", "empty.dat")] {
            assert_eq!(choose(words, name, "", b""), Choice::File(None));
        }
        assert_eq!(choose("copied", clip, "", b""), text("copied"));
        assert_eq!(choose("some words", "Text.txt", "", b""), text("some words"));
    }

    #[test]
    fn copied_text_is_known_in_other_languages() {
        let now = [2026, 12, 22, 21, 39, 5];
        for name in ["Zwischenablage 22. Dez. 2026 um 21.39", "Presse-papiers 22-12-2026 21.41", "2026-12-22 9.36 PM"] {
            assert!(has_this_time(name, now), "{name}");
        }
        for name in ["Notes 2026", "Plan 22 Dec 2026 at 21.10", "Invoice 21.39", "2025-12-22 21.39", ""] {
            assert!(!has_this_time(name, now), "{name}");
        }
        assert!(has_this_time("2027 at 0.01", [2027, 1, 1, 23, 58, 0]));
    }

    #[test]
    fn only_harmless_things_open() {
        let item = |text: Option<&str>, path: Option<&str>| Item {
            text: text.map(Into::into),
            path: path.map(Into::into),
            ..Inbox::new_item("file").unwrap()
        };
        for text in ["https://example.com/a", "http://192.168.1.2", "https://münchen.de"] {
            assert!(opens(&item(Some(text), None)), "{text}");
        }
        for text in ["file:///c:/x.exe", "javascript:alert(1)", "ms-settings:x", "https://", "http:// x.com", "https://a b", "see https://example.com"] {
            assert!(!opens(&item(Some(text), None)), "{text}");
        }
        for name in ["a.PDF", "a.jpg", "a.docx", "a.mov"] {
            assert!(opens(&item(None, Some(name))), "{name}");
        }
        for name in ["a.exe", "a.pdf.exe", "a.lnk", "a.js", "a.html", "a.svg", "a.docm", "a.msi", "a.url.download", "pdf", "a.ps1", "a"] {
            assert!(!opens(&item(None, Some(name))), "{name}");
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("phonedrop-inbox-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("tmp")).unwrap();
        folder
    }

    #[test]
    fn a_free_number_is_found_without_trying_them_all() {
        let folder = folder("numbers");
        let names: Vec<_> = (0..40).map(|_| save_new(&folder, "a.b.pdf", |path| write(path, b"x")).unwrap()).collect();
        let name = |number: usize| names[number - 1].file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!((name(1), name(2), name(3), name(40)), ("a.b.pdf".into(), "a.b (2).pdf".into(), "a.b (3).pdf".into(), "a.b (40).pdf".into()));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_list_stays_short() {
        let text = |length: usize| Item { text: Some("x".repeat(length)), ..Inbox::new_item("text").unwrap() };
        let mut items: Vec<_> = (0..LISTED + 40).map(text).collect();
        shorten(&mut items);
        assert_eq!((items.len(), items[0].text.as_ref().unwrap().len()), (LISTED, 40), "the oldest go");
        let mut items = vec![text(LISTED_TEXT / 2), text(1), text(LISTED_TEXT / 2), text(LISTED_TEXT / 2 - 5), text(1)];
        shorten(&mut items);
        assert_eq!(items.iter().map(|item| item.text.as_ref().unwrap().len()).collect::<Vec<_>>(), [1, LISTED_TEXT / 2, LISTED_TEXT / 2 - 5, 1]);

        // Written by 0.2.0.
        let data = folder("list");
        let old = r#"[{"id": "ab", "at": 1798293626.5, "kind": "text", "text": "hello"}, {"id": "cd", "at": 1.0, "kind": "file", "name": "a.pdf", "path": "C:\\gone\\a.pdf", "size": 3}]"#;
        std::fs::write(data.join("items.json"), old).unwrap();
        let open = || Inbox::open(&data, Folder::open(&data, data.join("files")), false);
        let inbox = open();
        assert_eq!((inbox.rows(1).0.len(), inbox.rows(9).1), (1, 2));
        for number in 0..30 {
            inbox.add_text(&format!("text {number}")).unwrap();
        }
        assert!(open().rows(99).1 < 32, "not written every time");
        inbox.settle();
        assert_eq!(open().rows(99).1, 32);
        inbox.clear().unwrap();
        assert_eq!((inbox.rows(9).1, open().rows(9).1), (0, 0));
        std::fs::remove_dir_all(data).unwrap();
    }
}
