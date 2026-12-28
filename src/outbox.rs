//! The "Send to phone" box: what is waiting for the phone to collect.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{Value, json};

use crate::{host, photos};

/// Seconds until something nobody collected is thrown away.
const KEPT: f64 = 60.0 * 60.0;
/// Seconds in which something collected can be fetched once more. Some browsers on Android ask twice, and
/// people try again when a download failed.
const ONCE_MORE: f64 = 10.0 * 60.0;
const LIST: &str = "list.json";

#[derive(Serialize, Clone, Debug)]
pub struct Waiting {
    pub id: String,
    pub at: f64,
    /// text, photo (which includes videos) or file
    pub kind: &'static str,
    /// The text itself, or the file's name.
    pub name: String,
    pub size: u64,
    /// When the phone collected it.
    pub collected: Option<f64>,
    /// The phone that did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The only phone that gets it. Without one, it is for whichever comes first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    /// The parts a phone has, in order. A browser may fetch a large file in several.
    #[serde(skip)]
    had: Vec<Range<u64>>,
    /// Others hold it too while a phone is downloading it.
    #[serde(skip)]
    pub in_use: Arc<()>,
}

impl Waiting {
    fn is_for(&self, phone: &str) -> bool {
        self.to.as_ref().is_none_or(|to| to == phone)
    }
}

pub struct Outbox {
    folder: PathBuf,
    items: Mutex<Vec<Waiting>>,
}

/// One row of what `keep` wrote.
fn read(row: &Value, folder: &Path) -> Option<Waiting> {
    let (id, name) = (row["id"].as_str()?.to_string(), row["name"].as_str()?.to_string());
    let kind = ["text", "photo", "file"].into_iter().find(|kind| row["kind"] == *kind)?;
    let path = (kind != "text").then(|| folder.join(&id));
    let there = id.bytes().all(|letter| letter.is_ascii_hexdigit()) && path.as_ref().is_none_or(|path| path.is_file());
    let (at, size, collected) = (row["at"].as_f64()?, row["size"].as_u64()?, row["collected"].as_f64());
    let phone = |field: &str| row[field].as_str().map(String::from);
    there.then(|| Waiting { id, at, kind, name, size, collected, by: phone("by"), to: phone("to"), path, had: Vec::new(), in_use: Arc::default() })
}

fn many(count: usize, one: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {one}s") }
}

impl Outbox {
    /// Whatever was left from last time is gone, unless it was an update that ended it.
    pub fn open(data: &Path) -> std::io::Result<Self> {
        let folder = data.join("waiting");
        std::fs::create_dir_all(&folder)?;
        let kept = std::fs::read(folder.join(LIST)).ok().and_then(|list| serde_json::from_slice::<Vec<Value>>(&list).ok());
        let items: Vec<Waiting> = kept.unwrap_or_default().iter().rev().filter_map(|row| read(row, &folder)).collect();
        for left in std::fs::read_dir(&folder)?.flatten().map(|left| left.path()) {
            if !items.iter().any(|item| item.path.as_ref() == Some(&left)) {
                let _ = std::fs::remove_file(left);
            }
        }
        Ok(Self { folder, items: Mutex::new(items) })
    }

    /// So that what is waiting goes on waiting after an update.
    pub fn keep(&self) -> std::io::Result<()> {
        std::fs::write(self.folder.join(LIST), serde_json::to_vec(&self.rows())?)
    }

    pub fn do_not_keep(&self) {
        let _ = std::fs::remove_file(self.folder.join(LIST));
    }

    pub fn add_text(&self, text: &str, to: Option<String>) -> std::io::Result<()> {
        self.add("text", text, text.len() as u64, None, to)
    }

    /// Takes over a finished upload.
    pub fn add_file(&self, name: &str, from: &Path, to: Option<String>) -> std::io::Result<()> {
        let kind = if photos::takes(name, from) { "photo" } else { "file" };
        self.add(kind, name, from.metadata()?.len(), Some(from), to)
    }

    fn add(&self, kind: &'static str, name: &str, size: u64, from: Option<&Path>, to: Option<String>) -> std::io::Result<()> {
        let id = host::random_id()?;
        let path = from.map(|_| self.folder.join(&id));
        if let (Some(from), Some(path)) = (from, &path) {
            std::fs::rename(from, path)?;
        }
        let item = Waiting { id, at: host::now(), kind, name: name.into(), size, collected: None, by: None, to, path, had: Vec::new(), in_use: Arc::default() };
        self.items.lock().unwrap().push(item);
        Ok(())
    }

    /// Newest first, without what has been here too long. Nothing goes while a phone is downloading it.
    pub fn rows(&self) -> Vec<Waiting> {
        let mut items = self.items.lock().unwrap();
        let now = host::now();
        items.retain(|item| now - item.at < KEPT || Arc::strong_count(&item.in_use) > 1 || !gone(item));
        items.iter().rev().cloned().collect()
    }

    pub fn remove(&self, id: &str) {
        self.items.lock().unwrap().retain(|item| item.id != id || !gone(item));
    }

    pub fn send_again(&self, id: &str, to: Option<String>) {
        if let Some(item) = self.items.lock().unwrap().iter_mut().find(|item| item.id == id) {
            (item.collected, item.by, item.to, item.at) = (None, None, to, host::now());
            item.had.clear();
        }
    }

    pub fn collected(&self, ids: &[String], by: &str) {
        for item in self.items.lock().unwrap().iter_mut().filter(|item| ids.contains(&item.id) && item.is_for(by)) {
            (item.collected, item.by) = (Some(host::now()), Some(by.into()));
        }
    }

    /// Part of it went to a phone. It counts as collected once that phone has all of it.
    pub fn had(&self, id: &str, part: Range<u64>, by: &str) {
        let whole = {
            let mut items = self.items.lock().unwrap();
            let Some(item) = items.iter_mut().find(|item| item.id == id) else { return };
            item.had.insert(item.had.partition_point(|had| had.start < part.start), part);
            item.had.iter().fold(0, |end, part| if part.start <= end { end.max(part.end) } else { end }) >= item.size
        };
        if whole {
            self.collected(&[id.into()], by);
        }
    }

    /// After a phone was taken off the list, what waited for it is for any other.
    pub fn for_any_instead(&self, phone: &str) {
        self.items.lock().unwrap().iter_mut().filter(|item| item.to.as_deref() == Some(phone)).for_each(|item| item.to = None);
    }

    /// What this phone may collect, newest first.
    pub fn waiting_for(&self, phone: &str) -> Vec<Waiting> {
        let mut items = self.rows();
        items.retain(|item| item.collected.is_none() && item.is_for(phone));
        items
    }

    /// The same for one thing. It can be fetched again for a while.
    pub fn find(&self, id: &str, phone: &str) -> Option<Waiting> {
        let still = |item: &Waiting| item.collected.is_none_or(|at| host::now() - at < ONCE_MORE);
        self.rows().into_iter().find(|item| item.id == id && item.is_for(phone) && still(item))
    }

    /// What the Shortcut asks when something is waiting.
    pub fn question(&self, phone: &str) -> Option<String> {
        let items = self.waiting_for(phone);
        let newest = items.first()?;
        let name = if newest.kind == "text" { "Text" } else { &newest.name };
        Some(match items.len() {
            1 => format!("{name} is waiting on the laptop."),
            count => format!("{name} and {} more are waiting on the laptop.", count - 1),
        })
    }

    /// What the Shortcut gets when it collects, and which texts are in there. `address` leads to one item.
    /// Photos can also come as files.
    pub fn list(&self, phone: &str, address: impl Fn(&Waiting) -> String, photos_apart: bool) -> (Value, Vec<String>) {
        let mut items = self.waiting_for(phone);
        items.reverse();
        if !photos_apart {
            items.iter_mut().filter(|item| item.kind == "photo").for_each(|item| item.kind = "file");
        }
        let of = |kind: &str| items.iter().filter(|item| item.kind == kind).cloned().collect::<Vec<_>>();
        let (texts, photos, files) = (of("text"), of("photo"), of("file"));
        let mut news = Vec::new();
        let mut answer = json!({
            "photos": photos.iter().map(&address).collect::<Vec<_>>(),
            "files": files.iter().map(|file| if photos_apart { json!({ "name": file.name, "address": address(file) }) } else { address(file).into() }).collect::<Vec<_>>(),
        });
        if !texts.is_empty() {
            answer["text"] = texts.iter().map(|text| text.name.as_str()).collect::<Vec<_>>().join("\n").into();
            news.push("The text is ready to paste.".to_string());
        }
        if !photos.is_empty() {
            news.push(format!("Added {} to Photos.", many(photos.len(), "item")));
        }
        if !files.is_empty() {
            // Where the ready-made Shortcut puts them. In one that people make, they decide.
            let place = if photos_apart { " in the Phone Drop folder in Files" } else { "" };
            news.push(format!("Saved {}{place}.", many(files.len(), "file")));
        }
        if news.is_empty() {
            news.push("Nothing is waiting on the laptop.".into());
        }
        answer["message"] = news.join(" ").into();
        (answer, texts.into_iter().map(|text| text.id).collect())
    }
}

/// Deletes the file behind it. False if the phone is just collecting it.
fn gone(item: &Waiting) -> bool {
    item.path.as_ref().is_none_or(|path| std::fs::remove_file(path).is_ok() || !path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The least that is a video.
    const MOVIE: &[u8] = b"\0\0\0\x5cmoov\0\0\0\x54trak\0\0\0\x4cmdia\0\0\0\x14hdlr\0\0\0\0\0\0\0\0vide\0\0\0\x30minf\0\0\0\x28stbl\0\0\0\x20stsd\0\0\0\0\0\0\0\x01\0\0\0\x10avc1\0\0\0\0\0\0\0\0";

    #[test]
    fn the_shortcut_gets_each_thing_once_and_in_order() {
        let data = std::env::temp_dir().join(format!("phone_drop_{}", host::random_id().unwrap()));
        let outbox = Outbox::open(&data).unwrap();
        let address = |item: &Waiting| item.name.clone();
        let (answer, texts) = outbox.list("mine", address, true);
        assert!(answer.get("text").is_none() && texts.is_empty() && answer["message"].as_str().unwrap().starts_with("Nothing"));

        assert_eq!(outbox.question("mine"), None);
        outbox.add_text("one", None).unwrap();
        assert_eq!(outbox.question("mine").unwrap(), "Text is waiting on the laptop.");
        outbox.add_text("two", None).unwrap();
        for name in ["a.JPG", "b.mov", "c.pdf"] {
            std::fs::write(data.join("upload"), if name == "b.mov" { MOVIE } else { b"\xff\xd8\xff" }).unwrap();
            outbox.add_file(name, &data.join("upload"), None).unwrap();
        }
        let (answer, _) = outbox.list("mine", address, false);
        assert_eq!((&answer["photos"], &answer["files"]), (&json!([]), &json!(["a.JPG", "b.mov", "c.pdf"])));
        assert_eq!(answer["message"], "The text is ready to paste. Saved 3 files.");
        let (answer, texts) = outbox.list("mine", address, true);
        assert_eq!(answer["text"], "one\ntwo");
        assert_eq!(answer["photos"], json!(["a.JPG", "b.mov"]));
        assert_eq!(answer["files"], json!([{ "name": "c.pdf", "address": "c.pdf" }]));
        assert_eq!(answer["message"], "The text is ready to paste. Added 2 items to Photos. Saved 1 file in the Phone Drop folder in Files.");

        assert_eq!(outbox.question("mine").unwrap(), "c.pdf and 4 more are waiting on the laptop.");

        outbox.collected(&texts, "mine");
        assert!(outbox.list("mine", address, true).0.get("text").is_none());
        assert!(outbox.find(&texts[0], "mine").is_some(), "its browser may ask again");
        outbox.items.lock().unwrap().iter_mut().for_each(|item| item.collected = item.collected.map(|at| at - ONCE_MORE));
        assert!(outbox.find(&texts[0], "mine").is_none(), "but not much later");
        outbox.send_again(&texts[0], None);
        assert_eq!(outbox.list("mine", address, true).0["text"], "one");

        let photo = outbox.rows().into_iter().find(|item| item.name == "a.JPG").unwrap();
        outbox.remove(&photo.id);
        assert!(!photo.path.unwrap().exists());
        let downloading = outbox.rows()[0].clone();
        outbox.items.lock().unwrap().iter_mut().for_each(|item| item.at -= KEPT);
        let path = downloading.path.clone().unwrap();
        assert!(outbox.rows().len() == 1 && path.exists(), "a phone is downloading it");
        drop(downloading);
        assert!(outbox.rows().is_empty() && !path.exists(), "nobody came for it");
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_phone_gets_what_is_for_it_or_for_any() {
        let data = std::env::temp_dir().join(format!("phonedrop-outbox-to-{}", std::process::id()));
        let outbox = Outbox::open(&data).unwrap();
        outbox.add_text("any", None).unwrap();
        outbox.add_text("for one", Some("one".into())).unwrap();
        let names = |phone: &str| outbox.waiting_for(phone).into_iter().map(|item| item.name).collect::<Vec<_>>();
        assert_eq!((names("one"), names("other")), (vec!["for one".into(), "any".into()], vec!["any".to_string()]));
        let id = outbox.rows()[0].id.clone();
        assert!(outbox.find(&id, "other").is_none() && outbox.find(&id, "one").is_some());
        outbox.collected(std::slice::from_ref(&id), "other");
        assert!(outbox.rows()[0].collected.is_none(), "it isn't theirs");
        outbox.for_any_instead("one");
        assert_eq!(names("other").len(), 2, "the phone was taken off the list");
        outbox.collected(std::slice::from_ref(&id), "other");
        assert_eq!(outbox.rows()[0].by.as_deref(), Some("other"));
        outbox.send_again(&id, Some("one".into()));
        assert!(outbox.rows()[0].by.is_none() && names("other") == ["any"]);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_file_is_collected_once_all_its_parts_are() {
        let data = std::env::temp_dir().join(format!("phonedrop-outbox-had-{}", std::process::id()));
        let outbox = Outbox::open(&data).unwrap();
        std::fs::write(data.join("upload"), [0; 100]).unwrap();
        outbox.add_file("a.bin", &data.join("upload"), None).unwrap();
        let id = outbox.rows()[0].id.clone();
        for (part, whole) in [(0..40, false), (70..100, false), (0..40, false), (35..70, true)] {
            outbox.had(&id, part, "mine");
            assert_eq!(outbox.rows()[0].collected.is_some(), whole);
        }
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn what_waits_is_the_same_after_an_update() {
        let data = std::env::temp_dir().join(format!("phonedrop-outbox-{}", std::process::id()));
        let before = Outbox::open(&data).unwrap();
        std::fs::write(data.join("plan"), "plan").unwrap();
        before.add_text("hello", Some("mine".into())).unwrap();
        before.add_file("Plan.pdf", &data.join("plan"), None).unwrap();
        let rows = |outbox: &Outbox| serde_json::to_string(&outbox.rows()).unwrap();
        let expected = rows(&before);
        before.keep().unwrap();
        let after = Outbox::open(&data).unwrap();
        assert_eq!(rows(&after), expected);
        assert!(after.rows().iter().all(|item| item.path.as_ref().is_none_or(|path| path.is_file())));
        // Without an update in between, nothing is kept.
        assert!(Outbox::open(&data).unwrap().rows().is_empty());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn times_are_read_back_exactly() {
        // Without serde_json's float_roundtrip, some come back a little different.
        let times = (0..20_000).map(|step| 1798293626.0 + step as f64 * 0.012_345_67);
        let changed = times.filter(|time| serde_json::from_str::<f64>(&serde_json::to_string(time).unwrap()).unwrap() != *time);
        assert_eq!(changed.count(), 0);
    }
}
