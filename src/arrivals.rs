//! What the person at the laptop learns while things arrive: how far a large one is, and a message in the
//! corner once a phone is done. One for all of it, however many photos it was.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::inbox::{Item, Kept, is_link};

/// A phone that is quiet for this long is done.
pub const QUIET: Duration = Duration::from_millis(1500);
/// The page asks for news every two seconds while somebody can see it.
const LOOKING: Duration = Duration::from_secs(4);
/// Smaller ones are there before anybody wonders.
const LARGE: u64 = 10_000_000;
/// So many files get selected in their folder.
const MOST_SHOWN: usize = 200;

/// Shows a message in the corner.
pub type Tell = Box<dyn Fn(&Message) + Send + Sync>;

#[derive(Serialize, Debug, PartialEq)]
pub struct Message {
    pub title: String,
    pub text: String,
    pub click: Click,
}

/// What a click on it does.
#[derive(Serialize, Debug, PartialEq)]
pub enum Click {
    Page,
    Show(Vec<PathBuf>),
    /// The page, and there is a button that opens this link.
    PageOr(String),
}

/// For tests: into a file instead, one message a line.
pub fn write_to(file: String) -> Tell {
    Box::new(move |message| {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(file, "{}", serde_json::to_string(message).unwrap_or_default());
        }
    })
}

struct Coming {
    id: u64,
    phone: String,
    size: Option<u64>,
    here: u64,
}

/// What one phone sent without a pause.
#[derive(Default)]
struct Burst {
    phone: String,
    last: Option<Instant>,
    pictures: usize,
    videos: usize,
    files: usize,
    newest: Option<String>,
    place: String,
    paths: Vec<PathBuf>,
    /// The last text, and if it was copied.
    text: Option<(String, bool)>,
    lost: usize,
    why: String,
}

#[derive(Default)]
struct Held {
    number: u64,
    coming: Vec<Coming>,
    bursts: Vec<Burst>,
    seen: Option<Instant>,
    waiting: bool,
}

pub struct Arrivals {
    /// Is there if the person doesn't want messages.
    off: PathBuf,
    tell: Option<Tell>,
    held: Mutex<Held>,
}

/// An upload on its way. Off the list once this is dropped.
pub struct OnItsWay<'a> {
    arrivals: &'a Arrivals,
    id: u64,
}

impl OnItsWay<'_> {
    pub fn more(&self, size: usize) {
        if let Some(coming) = self.arrivals.held().coming.iter_mut().find(|coming| coming.id == self.id) {
            coming.here += size as u64;
        }
    }
}

impl Drop for OnItsWay<'_> {
    fn drop(&mut self) {
        self.arrivals.held().coming.retain(|coming| coming.id != self.id);
    }
}

impl Arrivals {
    pub fn open(off: PathBuf, tell: Option<Tell>) -> Self {
        Self { off, tell, held: Default::default() }
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap()
    }

    pub fn is_on(&self) -> bool {
        !self.off.exists()
    }

    pub fn set(&self, on: bool) -> std::io::Result<()> {
        if !on {
            return std::fs::write(&self.off, "");
        }
        if self.off.exists() { std::fs::remove_file(&self.off) } else { Ok(()) }
    }

    /// `size` is None if the phone doesn't say.
    pub fn start(&self, phone: &str, size: Option<u64>) -> OnItsWay<'_> {
        let mut held = self.held();
        held.number += 1;
        let id = held.number;
        held.coming.push(Coming { id, phone: phone.into(), size, here: 0 });
        OnItsWay { arrivals: self, id }
    }

    pub fn is_anything_coming(&self) -> bool {
        !self.held().coming.is_empty()
    }

    /// The page asks for this all the time while somebody can see it.
    pub fn for_page(&self) -> Value {
        let mut held = self.held();
        held.seen = Some(Instant::now());
        let large = held.coming.iter().filter(|coming| coming.size.unwrap_or(coming.here) >= LARGE);
        large.map(|coming| json!({ "size": coming.size, "here": coming.here })).collect()
    }

    /// True if nobody waits for the end of this yet: then it is time to call `finished` every now and then.
    pub fn arrived(&self, phone: &str, kept: Result<&Kept, &str>) -> bool {
        let mut held = self.held();
        let at = held.bursts.iter().position(|burst| burst.phone == phone).unwrap_or_else(|| {
            held.bursts.push(Burst { phone: phone.into(), ..Default::default() });
            held.bursts.len() - 1
        });
        held.bursts[at].add(kept);
        !std::mem::replace(&mut held.waiting, true)
    }

    /// Shows the messages of phones that are done. If there are others, returns when to ask again.
    pub fn finished(&self) -> Option<Duration> {
        let (messages, again) = {
            let mut held = self.held();
            let looking = held.seen.is_some_and(|at| at.elapsed() < LOOKING);
            let (bursts, coming) = (std::mem::take(&mut held.bursts), &held.coming);
            let is_done = |burst: &Burst| {
                burst.last.is_none_or(|last| last.elapsed() >= QUIET) && !coming.iter().any(|coming| coming.phone == burst.phone)
            };
            let (done, left): (Vec<_>, Vec<_>) = bursts.into_iter().partition(is_done);
            held.bursts = left;
            held.waiting = !held.bursts.is_empty();
            let left = held.bursts.iter().map(|burst| QUIET.saturating_sub(burst.last.map_or(QUIET, |last| last.elapsed())));
            (if looking { Vec::new() } else { done }, left.min().map(|left| left.max(QUIET / 5)))
        };
        if let Some(tell) = self.tell.as_ref().filter(|_| !messages.is_empty() && self.is_on()) {
            messages.iter().flat_map(Burst::messages).for_each(|message| tell(&message));
        }
        again
    }
}

impl Burst {
    fn add(&mut self, kept: Result<&Kept, &str>) {
        self.last = Some(Instant::now());
        match kept {
            Err(why) => (self.lost, self.why) = (self.lost + 1, why.into()),
            Ok(Kept { item: Item { text: Some(text), .. }, copied, .. }) => self.text = Some((text.clone(), *copied)),
            Ok(Kept { item, place, .. }) => {
                self.place = place.clone();
                let ending = item.path.as_ref().and_then(|path| path.extension()?.to_str()).unwrap_or("").to_ascii_lowercase();
                match &*ending {
                    "mov" | "mp4" | "m4v" | "3gp" => self.videos += 1,
                    "heic" | "heif" => self.pictures += 1,
                    _ if item.kind == "image" => self.pictures += 1,
                    _ => self.files += 1,
                }
                self.newest = item.name.clone();
                if self.paths.len() < MOST_SHOWN {
                    self.paths.extend(item.path.clone());
                }
            }
        }
    }

    fn messages(&self) -> impl Iterator<Item = Message> {
        [self.about_files(), self.about_text(), self.about_lost()].into_iter().flatten()
    }

    fn about_files(&self) -> Option<Message> {
        let (newest, place) = (self.newest.as_ref()?, &self.place);
        let title = match (self.pictures, self.videos, self.files) {
            (1, 0, 0) | (0, 1, 0) | (0, 0, 1) => format!("{} is in {place}", short(newest)),
            (pictures, 0, 0) => format!("{pictures} photos are in {place}"),
            (0, videos, 0) => format!("{videos} videos are in {place}"),
            (pictures, videos, 0) => format!("{} photos and videos are in {place}", pictures + videos),
            (pictures, videos, files) => format!("{} files are in {place}", pictures + videos + files),
        };
        let text = if self.pictures + self.videos + self.files == 1 { "Click to show it." } else { "Click to show them." };
        Some(Message { title, text: text.into(), click: Click::Show(self.paths.clone()) })
    }

    /// Never what it says: it could be a password.
    fn about_text(&self) -> Option<Message> {
        let (text, copied) = self.text.as_ref()?;
        let (title, about) = match (copied, is_link(text)) {
            (true, true) => ("Link copied", site(text)),
            (true, false) => ("Text copied", "Paste it where you need it.".into()),
            (false, _) => ("Text from your phone", "Another program is using the clipboard. Click here to copy it.".into()),
        };
        let click = if is_link(text) { Click::PageOr(text.clone()) } else { Click::Page };
        Some(Message { title: title.into(), text: about, click })
    }

    fn about_lost(&self) -> Option<Message> {
        let title = match self.lost {
            0 => return None,
            1 => "Something from your phone wasn't saved".into(),
            lost => format!("{lost} things from your phone weren't saved"),
        };
        Some(Message { title, text: crate::folder::capital(&self.why) + ".", click: Click::Page })
    }
}

/// "example.com" from its address, the way a browser reads it.
fn site(link: &str) -> String {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let site = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    short(site.rsplit_once('@').map_or(site, |(_, site)| site))
}

/// The end of a name says what it is, so that stays.
fn short(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= 60 {
        return name.into();
    }
    letters[..38].iter().chain(['…'].iter()).chain(&letters[letters.len() - 20..]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn file(name: &str) -> Kept {
        let (kind, path) = (if name.ends_with("jpg") { "image" } else { "file" }, PathBuf::from("C:\\Me\\Downloads").join(name));
        let item = Item { id: "1".into(), at: 1.0, kind: kind.into(), text: None, name: Some(name.into()), path: Some(path), size: Some(1) };
        Kept { item, place: "Downloads".into(), copied: true }
    }

    fn text(text: &str, copied: bool) -> Kept {
        let item = Item { id: "1".into(), at: 1.0, kind: "text".into(), text: Some(text.into()), name: None, path: None, size: None };
        Kept { item, place: String::new(), copied }
    }

    fn titles(kept: &[Kept]) -> Vec<(String, String)> {
        let mut burst = Burst::default();
        kept.iter().for_each(|kept| burst.add(Ok(kept)));
        burst.messages().map(|message| (message.title, message.text)).collect()
    }

    #[test]
    fn one_message_for_all_of_it() {
        let title = |names: &[&str]| titles(&names.iter().map(|name| file(name)).collect::<Vec<_>>())[0].0.clone();
        assert_eq!(title(&["Plan.pdf"]), "Plan.pdf is in Downloads");
        assert_eq!(title(&["1.jpg", "2.HEIC", "3.jpg"]), "3 photos are in Downloads");
        assert_eq!(title(&["1.mov", "2.mp4"]), "2 videos are in Downloads");
        assert_eq!(title(&["1.jpg", "2.MOV"]), "2 photos and videos are in Downloads");
        assert_eq!(title(&["1.jpg", "a.pdf"]), "2 files are in Downloads");
        let long = title(&[&("Name ".repeat(30) + "end.pdf")]);
        assert!(long.ends_with("end.pdf is in Downloads") && long.chars().count() < 80, "{long}");
    }

    #[test]
    fn text_is_never_shown() {
        for secret in ["hunter2", "see https://example.com/hunter2", "https://u:hunter2@evil.com\\@example.com/hunter2?x#hunter2"] {
            let messages = titles(&[text(secret, true)]);
            assert!(messages.len() == 1 && !format!("{messages:?}").contains("hunter2"), "{messages:?}");
        }
        assert_eq!(site("https://user@evil.com\\@example.com/x"), "evil.com");
        assert_eq!(site("http://example.com:8080?x"), "example.com:8080");
        assert!(titles(&[text("x", false)])[0].1.contains("Another program"));
    }

    #[test]
    fn waits_until_the_phone_is_done_and_leaves_people_at_the_page_alone() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let (tell, off) = (told.clone(), std::env::temp_dir().join(format!("phonedrop-messages-{}", std::process::id())));
        let arrivals = Arrivals::open(off.clone(), Some(Box::new(move |message| tell.lock().unwrap().push(message.title.clone()))));
        let later = |arrivals: &Arrivals| {
            for burst in &mut arrivals.held().bursts {
                burst.last = burst.last.and_then(|last| last.checked_sub(QUIET));
            }
        };
        let said = || std::mem::take(&mut *told.lock().unwrap());

        let coming = arrivals.start("a", Some(LARGE));
        assert!(arrivals.arrived("a", Ok(&file("1.jpg"))) && !arrivals.arrived("a", Ok(&file("2.jpg"))));
        assert!(arrivals.finished().unwrap() > QUIET / 2 && said().is_empty(), "it was just now");
        later(&arrivals);
        assert!(arrivals.finished().unwrap() < QUIET / 2 && said().is_empty(), "another one is on its way");
        arrivals.arrived("b", Ok(&text("x", true)));
        later(&arrivals);
        assert!(arrivals.finished().is_some());
        assert_eq!(said(), ["Text copied"], "another phone doesn't have to wait");
        coming.more(500);
        drop(coming);
        assert!(arrivals.finished().is_none() && said() == ["2 photos are in Downloads"] && !arrivals.is_anything_coming());

        assert!(arrivals.arrived("a", Err("the laptop's disk is full")), "somebody has to wait for this one again");
        later(&arrivals);
        assert!(arrivals.finished().is_none() && said() == ["Something from your phone wasn't saved"]);

        for (turn_off, look) in [(true, false), (false, true), (false, false)] {
            arrivals.set(!turn_off).unwrap();
            arrivals.held().seen = None;
            if look {
                arrivals.for_page();
            }
            arrivals.arrived("a", Ok(&file("1.jpg")));
            later(&arrivals);
            assert!(arrivals.finished().is_none() && said().is_empty() == (turn_off || look));
        }
        assert!(!off.exists());
    }

    #[test]
    fn large_ones_are_on_the_page_while_they_come() {
        let arrivals = Arrivals::open(PathBuf::new(), None);
        let (small, large, unknown) = (arrivals.start("a", Some(9)), arrivals.start("a", Some(LARGE * 2)), arrivals.start("b", None));
        small.more(3);
        large.more(LARGE as usize);
        unknown.more(LARGE as usize - 1);
        assert_eq!(arrivals.for_page(), json!([{ "size": LARGE * 2, "here": LARGE }]));
        unknown.more(1);
        assert_eq!(arrivals.for_page()[1], json!({ "size": null, "here": LARGE }));
        drop((small, large, unknown));
        assert_eq!(arrivals.for_page(), json!([]));
    }
}
