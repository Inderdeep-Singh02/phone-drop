//! The "Send to phone" box: what is waiting for the phone to collect.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Value, json};

use crate::host;

/// Seconds until something nobody collected is thrown away.
const KEPT: f64 = 60.0 * 60.0;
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
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

pub struct Outbox {
    folder: PathBuf,
    items: Mutex<Vec<Waiting>>,
}

/// What the Photos app takes. Everything else goes to Files.
fn is_for_photos(name: &str) -> bool {
    let ending = Path::new(name).extension().and_then(|ending| ending.to_str()).unwrap_or("").to_ascii_lowercase();
    ["jpg", "jpeg", "png", "gif", "heic", "heif", "webp", "tif", "tiff", "dng", "mov", "mp4", "m4v"].contains(&&*ending)
}

/// One row of what `keep` wrote.
fn read(row: &Value, folder: &Path) -> Option<Waiting> {
    let (id, name) = (row["id"].as_str()?.to_string(), row["name"].as_str()?.to_string());
    let kind = ["text", "photo", "file"].into_iter().find(|kind| row["kind"] == *kind)?;
    let path = (kind != "text").then(|| folder.join(&id));
    let there = id.bytes().all(|letter| letter.is_ascii_hexdigit()) && path.as_ref().is_none_or(|path| path.is_file());
    let (at, size, collected) = (row["at"].as_f64()?, row["size"].as_u64()?, row["collected"].as_f64());
    there.then_some(Waiting { id, at, kind, name, size, collected, path })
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

    pub fn add_text(&self, text: &str) -> std::io::Result<()> {
        let (name, size) = (text.to_string(), text.len() as u64);
        self.add(Waiting { id: host::random_id()?, at: host::now(), kind: "text", name, size, collected: None, path: None })
    }

    /// Takes over a finished upload.
    pub fn add_file(&self, name: &str, from: &Path) -> std::io::Result<()> {
        let id = host::random_id()?;
        let (size, path) = (from.metadata()?.len(), self.folder.join(&id));
        std::fs::rename(from, &path)?;
        let kind = if is_for_photos(name) { "photo" } else { "file" };
        self.add(Waiting { id, at: host::now(), kind, name: name.into(), size, collected: None, path: Some(path) })
    }

    fn add(&self, item: Waiting) -> std::io::Result<()> {
        self.items.lock().unwrap().push(item);
        Ok(())
    }

    /// Newest first, without what has been here too long.
    pub fn rows(&self) -> Vec<Waiting> {
        let mut items = self.items.lock().unwrap();
        let now = host::now();
        items.retain(|item| now - item.at < KEPT || !gone(item));
        items.iter().rev().cloned().collect()
    }

    pub fn remove(&self, id: &str) {
        self.items.lock().unwrap().retain(|item| item.id != id || !gone(item));
    }

    pub fn send_again(&self, id: &str) {
        if let Some(item) = self.items.lock().unwrap().iter_mut().find(|item| item.id == id) {
            (item.collected, item.at) = (None, host::now());
        }
    }

    pub fn collected(&self, ids: &[String]) {
        for item in self.items.lock().unwrap().iter_mut().filter(|item| ids.contains(&item.id)) {
            item.collected = Some(host::now());
        }
    }

    /// Something the phone may still collect.
    pub fn find(&self, id: &str) -> Option<Waiting> {
        self.rows().into_iter().find(|item| item.id == id && item.collected.is_none())
    }

    /// What the Shortcut asks when something is waiting.
    pub fn question(&self) -> Option<String> {
        let mut items = self.rows();
        items.retain(|item| item.collected.is_none());
        let newest = items.first()?;
        let name = if newest.kind == "text" { "Text" } else { &newest.name };
        Some(match items.len() {
            1 => format!("{name} is waiting on the laptop."),
            count => format!("{name} and {} more are waiting on the laptop.", count - 1),
        })
    }

    /// What the Shortcut gets when it collects, and which texts are in there. `address` leads to one item.
    /// Photos can also come as files.
    pub fn list(&self, address: impl Fn(&Waiting) -> String, photos_apart: bool) -> (Value, Vec<String>) {
        let mut items = self.rows();
        items.reverse();
        items.retain(|item| item.collected.is_none());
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

    #[test]
    fn the_shortcut_gets_each_thing_once_and_in_order() {
        let data = std::env::temp_dir().join(format!("phone_drop_{}", host::random_id().unwrap()));
        let outbox = Outbox::open(&data).unwrap();
        let address = |item: &Waiting| item.name.clone();
        let (answer, texts) = outbox.list(address, true);
        assert!(answer.get("text").is_none() && texts.is_empty() && answer["message"].as_str().unwrap().starts_with("Nothing"));

        assert_eq!(outbox.question(), None);
        outbox.add_text("one").unwrap();
        assert_eq!(outbox.question().unwrap(), "Text is waiting on the laptop.");
        outbox.add_text("two").unwrap();
        for name in ["a.JPG", "b.mov", "c.pdf"] {
            std::fs::write(data.join("upload"), name).unwrap();
            outbox.add_file(name, &data.join("upload")).unwrap();
        }
        let (answer, _) = outbox.list(address, false);
        assert_eq!((&answer["photos"], &answer["files"]), (&json!([]), &json!(["a.JPG", "b.mov", "c.pdf"])));
        assert_eq!(answer["message"], "The text is ready to paste. Saved 3 files.");
        let (answer, texts) = outbox.list(address, true);
        assert_eq!(answer["text"], "one\ntwo");
        assert_eq!(answer["photos"], json!(["a.JPG", "b.mov"]));
        assert_eq!(answer["files"], json!([{ "name": "c.pdf", "address": "c.pdf" }]));
        assert_eq!(answer["message"], "The text is ready to paste. Added 2 items to Photos. Saved 1 file in the Phone Drop folder in Files.");

        assert_eq!(outbox.question().unwrap(), "c.pdf and 4 more are waiting on the laptop.");

        outbox.collected(&texts);
        assert!(outbox.list(address, true).0.get("text").is_none());
        assert!(outbox.find(&texts[0]).is_none(), "collected things can't be fetched again");
        outbox.send_again(&texts[0]);
        assert_eq!(outbox.list(address, true).0["text"], "one");

        let photo = outbox.rows().into_iter().find(|item| item.name == "a.JPG").unwrap();
        outbox.remove(&photo.id);
        assert!(!photo.path.unwrap().exists());
        let old = outbox.rows()[0].clone();
        outbox.items.lock().unwrap().iter_mut().for_each(|item| item.at -= KEPT);
        assert!(outbox.rows().is_empty() && !old.path.unwrap().exists(), "nobody came for it");
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn what_waits_is_the_same_after_an_update() {
        let data = std::env::temp_dir().join(format!("phonedrop-outbox-{}", std::process::id()));
        let before = Outbox::open(&data).unwrap();
        std::fs::write(data.join("plan"), "plan").unwrap();
        before.add_text("hello").unwrap();
        before.add_file("Plan.pdf", &data.join("plan")).unwrap();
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
