//! What the phone sent: text goes on the clipboard, everything else to Downloads as well.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::journal::log;
use crate::{clipboard, host, multipart, picture};

const LONGEST_TEXT: usize = 1 << 20;
/// Pictures arriving this close together are copied as one group.
const TOGETHER: Duration = Duration::from_secs(20);
/// How many the page shows.
const SHOWN: usize = 300;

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
}

struct Held {
    items: Vec<Item>,
    group: Vec<PathBuf>,
    group_at: Option<Instant>,
}

pub struct Inbox {
    pub folder: PathBuf,
    list: PathBuf,
    temporary: PathBuf,
    use_clipboard: bool,
    held: Mutex<Held>,
}

impl Inbox {
    pub fn open(data: &Path, folder: PathBuf, use_clipboard: bool) -> std::io::Result<Self> {
        let (list, temporary) = (data.join("items.json"), data.join("tmp"));
        std::fs::create_dir_all(&folder)?;
        let items = match std::fs::read_to_string(&list) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                // Keep it for a look, rather than write over it.
                log(format!("could not read items.json, starting a new list: {error}"));
                let _ = std::fs::rename(&list, data.join("items.damaged.json"));
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Ok(Self { folder, list, temporary, use_clipboard, held: Mutex::new(Held { items, group: Vec::new(), group_at: None }) })
    }

    fn save(&self, items: &[Item]) -> std::io::Result<()> {
        let new = self.list.with_extension("tmp");
        std::fs::write(&new, serde_json::to_string_pretty(items)?)?;
        std::fs::rename(new, &self.list)
    }

    fn new_item(kind: &str) -> std::io::Result<Item> {
        Ok(Item { id: host::random_id()?, at: host::now(), kind: kind.into(), text: None, name: None, path: None, size: None })
    }

    /// What arrived is safe already, so a busy clipboard only gets a note in the log.
    fn copy(&self, set: impl FnOnce() -> windows::core::Result<()>) {
        if self.use_clipboard
            && let Err(error) = set()
        {
            log(format!("could not copy it: {error}"));
        }
    }

    fn add_text(&self, text: &str) -> std::io::Result<Item> {
        let item = Item { text: Some(text.into()), ..Self::new_item("text")? };
        let mut held = self.held.lock().unwrap();
        held.items.push(item.clone());
        self.save(&held.items)?;
        held.group.clear();
        self.copy(|| clipboard::set_text(text));
        Ok(item)
    }

    fn add_file(&self, name: &str, data: &[u8]) -> std::io::Result<Item> {
        let mut name = safe_name(name);
        let kind = picture::kind(data);
        if let Some(kind) = kind {
            let (stem, ending) = split_name(&name);
            let ending = ending.to_ascii_lowercase();
            if ending != format!(".{kind}") && !(kind == "jpg" && ending == ".jpeg") {
                name = format!("{stem}.{kind}");
            }
        }
        let jpg = if kind == Some("heic") { self.as_jpg(data)? } else { None };
        let path = match &jpg {
            Some(jpg) => self.write_new(&format!("{}.jpg", split_name(&name).0), jpg)?,
            None => self.write_new(&name, data)?,
        };
        mark_as_received(&path);
        let mut item = Self::new_item(if picture::is_shown(&path) { "image" } else { "file" })?;
        item.name = path.file_name().map(|name| name.to_string_lossy().into_owned());
        item.size = Some(jpg.as_deref().unwrap_or(data).len() as u64);
        item.path = Some(path.clone());

        let mut held = self.held.lock().unwrap();
        held.items.push(item.clone());
        self.save(&held.items)?;
        if held.group_at.is_none_or(|at| at.elapsed() >= TOGETHER) {
            held.group.clear();
        }
        held.group.push(path);
        held.group.retain(|path| path.exists());
        self.copy(|| clipboard::set_files(&held.group));
        held.group_at = Some(Instant::now());
        Ok(item)
    }

    /// None if Windows can't read it. The original is then kept as it is.
    fn as_jpg(&self, data: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
        let id = host::random_id()?;
        let (from, to) = (self.temporary.join(format!("{id}.heic")), self.temporary.join(format!("{id}.jpg")));
        std::fs::write(&from, data)?;
        let made = picture::heic_to_jpg(&from, &to).map_err(|error| error.to_string());
        let jpg = made.and_then(|()| std::fs::read(&to).map_err(|error| error.to_string()));
        let _ = std::fs::remove_file(&from);
        let _ = std::fs::remove_file(&to);
        Ok(match jpg {
            Ok(jpg) if !jpg.is_empty() => Some(jpg),
            other => {
                log(format!("could not make a JPG, kept the original: {}", other.err().unwrap_or_default()));
                None
            }
        })
    }

    /// Saves it under a free name. Existing files are never replaced.
    fn write_new(&self, name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
        let (stem, ending) = split_name(name);
        for number in 1..100_000 {
            let path = self.folder.join(if number == 1 { name.to_string() } else { format!("{stem} ({number}){ending}") });
            match std::fs::File::create_new(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(data) {
                        drop(file);
                        let _ = std::fs::remove_file(&path); // our own half-written file
                        return Err(error);
                    }
                    return Ok(path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::other("there are too many files with that name"))
    }

    // ------------------------------------------------------------------ for the page

    pub fn rows(&self) -> Vec<Row> {
        let items: Vec<Item> = self.held.lock().unwrap().items.iter().rev().take(SHOWN).cloned().collect();
        let missing = |item: &Item| item.kind != "text" && !item.path.as_ref().is_some_and(|path| path.is_file());
        items.into_iter().map(|item| Row { missing: missing(&item), item }).collect()
    }

    pub fn find(&self, id: &str) -> Option<Item> {
        self.held.lock().unwrap().items.iter().find(|item| item.id == id).cloned()
    }

    pub fn copy_again(&self, item: &Item) -> Result<(), String> {
        let mut held = self.held.lock().unwrap();
        held.group.clear();
        let done = match (&item.text, &item.path) {
            (Some(text), _) => clipboard::set_text(text),
            (_, Some(path)) if path.is_file() => clipboard::set_files(std::slice::from_ref(path)),
            _ => return Err("the file was moved or deleted".into()),
        };
        done.map_err(|_| "another program is using the clipboard".into())
    }

    /// Takes it off the list. Saved files are never deleted from here.
    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        let mut held = self.held.lock().unwrap();
        held.items.retain(|item| item.id != id);
        self.save(&held.items)
    }

    // --------------------------------------------------------------- from the phone

    /// Keeps one thing the Shortcut sent. `kind` is the upload's Content-Type.
    pub fn receive(&self, kind: &str, body: &[u8]) -> Result<Item, String> {
        let part = |name: &str, kind: &str, size: usize| {
            let ending = split_name(name).1;
            format!("type={} ext={} {size} bytes", if kind.is_empty() { "-" } else { kind }, if ending.is_empty() { "-" } else { ending })
        };
        let (mut text, mut name, mut file_kind, mut data) = (String::new(), String::new(), String::new(), &body[..0]);
        if multipart::essence(kind) == "multipart/form-data" {
            let boundary = multipart::parameter(kind, "boundary").filter(|boundary| !boundary.is_empty()).ok_or("the upload is damaged")?;
            let mut parts = multipart::parse(body, &boundary)?;
            let mut seen: Vec<String> =
                parts.iter().map(|(field, it)| format!("{field}: {}", part(&it.file_name, &it.kind, it.data.len()))).collect();
            seen.sort_by(|one, other| other.cmp(one)); // text first
            log(format!("received {}", seen.join(", ")));
            if let Some(it) = parts.remove("text") {
                text = String::from_utf8_lossy(&body[it.data]).into_owned();
            }
            if let Some(it) = parts.remove("file") {
                (name, file_kind, data) = (it.file_name, it.kind, &body[it.data]);
            }
        } else {
            log(format!("received {}", part("", kind, body.len())));
            (file_kind, data) = (multipart::essence(kind), body);
        }
        let kept = match choose(&text, &name, &file_kind, data) {
            Choice::Text(text) => self.add_text(&text),
            Choice::File => self.add_file(&name, data),
            Choice::Nothing => return Err("nothing was sent".into()),
        };
        kept.map_err(|error| {
            log(format!("could not keep it: {error}"));
            error.to_string()
        })
    }
}

#[derive(Debug, PartialEq)]
enum Choice {
    Text(String),
    File,
    Nothing,
}

/// The Shortcut sends everything both ways, as text and as a file. Which one is it really?
fn choose(text: &str, name: &str, kind: &str, data: &[u8]) -> Choice {
    let trimmed = text.trim();
    if ["http://", "https://"].iter().any(|start| trimmed.len() > start.len() && trimmed.starts_with(start))
        && !trimmed.contains(char::is_whitespace)
    {
        return Choice::Text(trimmed.into());
    }
    if !data.is_empty() && picture::kind(data).is_none() {
        let plain = as_plain_text(name, kind, data);
        // U+FFFC stands for a picture inside the text; on its own there is no text to keep.
        let has_words = !text.trim_matches(['\u{fffc}', ' ', '\r', '\n']).is_empty();
        if plain.is_some() || (has_words && is_formatted_text(name, data)) {
            return Choice::Text(if text.is_empty() { plain.unwrap_or_default() } else { text.into() });
        }
    }
    match (data.is_empty(), text.is_empty()) {
        (false, _) => Choice::File,
        (true, false) => Choice::Text(text.into()),
        (true, true) => Choice::Nothing,
    }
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
    let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or("").to_ascii_lowercase();
    if picture::is_shown(path) || ["heic", "heif", "mov", "mp4", "m4v", "mp3", "m4a", "wav"].contains(&&*ending) {
        return;
    }
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n"); // some USB sticks can't keep it
}

/// Copied text often arrives as RTF or RTFD, sometimes without an ending.
fn is_formatted_text(name: &str, data: &[u8]) -> bool {
    let ending = split_name(name).1.to_ascii_lowercase();
    data.starts_with(b"rtfd\0")
        || data.starts_with(b"{\\rtf")
        || [".rtf", ".rtfd", ".webarchive"].contains(&&*ending)
        || (name.starts_with("Clipboard ") && ["", ".html", ".htm"].contains(&&*ending))
}

/// The text in a .txt or nameless text upload, or None if it is a real file.
fn as_plain_text(name: &str, kind: &str, data: &[u8]) -> Option<String> {
    let ending = split_name(name).1.to_ascii_lowercase();
    if data.len() > LONGEST_TEXT || !(ending == ".txt" || (ending.is_empty() && ["", "text/plain"].contains(&kind))) {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    Some(text.trim_start_matches('\u{feff}').into())
}

/// A name Windows accepts, and that can't lead to another folder.
pub fn safe_name(name: &str) -> String {
    // Letters that turn the reading direction can make a program look like a document.
    let turns = |letter: &char| matches!(letter, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let name: String = name.chars().filter(|letter| !turns(letter)).map(|letter| if letter < ' ' || r#"<>:"/\|?*"#.contains(letter) { '_' } else { letter }).collect();
    let (stem, ending) = split_name(name.trim_matches([' ', '.']));
    let first = stem.split('.').next().unwrap_or("").to_ascii_lowercase();
    let numbered = first.strip_prefix("com").or(first.strip_prefix("lpt"));
    let reserved = ["con", "prn", "aux", "nul"].contains(&&*first)
        || numbered.is_some_and(|number| number.len() == 1 && number.starts_with(|digit: char| digit.is_ascii_digit()));
    let mut stem: String = if reserved { format!("_{stem}") } else { stem.into() }.chars().take(80).collect();
    if stem.is_empty() {
        let [year, month, day, hour, minute, second] = host::local_time();
        stem = format!("phone_{year:04}-{month:02}-{day:02}_{hour:02}{minute:02}{second:02}");
    }
    stem + &ending.chars().take(12).collect::<String>()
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
        assert_eq!(safe_name("LPT1"), "_LPT1");
        assert_eq!(safe_name("company.pdf"), "company.pdf");
        assert_eq!(safe_name("हिंदी नोट.pdf"), "हिंदी नोट.pdf");
        assert!(safe_name(" .. ").starts_with("phone_20"));
        assert_eq!(safe_name(&("é".repeat(200) + ".pdf")).chars().count(), 84);
    }

    #[test]
    fn text_is_told_apart_from_files() {
        let text = |text: &str| Choice::Text(text.into());
        assert_eq!(choose(" https://example.com/a?b=1 ", "page.html", "text/html", b"<html>"), text("https://example.com/a?b=1"));
        assert_eq!(choose("see https://example.com", "", "", b""), text("see https://example.com"));
        assert_eq!(choose("bold", "Rich.rtf", "text/rtf", b"{\\rtf1 bold}"), text("bold"));
        assert_eq!(choose("from a photo", "Clipboard 22 Dec 2026 at 21.39", "application/octet-stream", b"rtfd\0..."), text("from a photo"));
        assert_eq!(choose("\u{fffc}", "Clipboard 22 Dec 2026 at 21.39", "application/octet-stream", b"rtfd\0..."), Choice::File);
        assert_eq!(choose("", "Text.txt", "text/plain", b"\xef\xbb\xbfonly file"), text("only file"));
        assert_eq!(choose("name", "table.csv", "text/csv", b"a,b"), Choice::File);
        assert_eq!(choose("name", "site.html", "text/html", b"<b>"), Choice::File);
        assert_eq!(choose("IMG_1", "IMG_1.txt", "text/plain", b"\xff\xd8\xff\xe0"), Choice::File);
        assert_eq!(choose("", "", "", b""), Choice::Nothing);
    }
}
