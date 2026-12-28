//! The phones that are linked. Each has a key of its own, so one can be taken off without the others.
//! A new phone gets its key in exchange for the code on the laptop's page, which works once.

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::host;

const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789"; // nothing that looks like something else
const LENGTH: usize = 14;
/// How long a code can be scanned.
const CODE_LASTS: Duration = Duration::from_secs(10 * 60);
/// A phone whose connection fails asks again with the same code.
const ASKS_AGAIN: Duration = Duration::from_secs(60);
/// Seconds between notes of when a phone was here.
const NOTED: f64 = 300.0;
const LONGEST_NAME: usize = 40;

#[derive(Serialize, Deserialize)]
pub struct Phone {
    pub id: String,
    key: String,
    pub name: String,
    pub linked: f64,
    pub used: f64,
    /// Whether what is sent now is for this one only. At most one is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
    /// Its key only counts on encrypted connections that use this certificate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<String>,
}

/// A phone that is about to use encryption, from the first time that it uses this key.
struct Next {
    phone: String,
    key: String,
    certificate: String,
}

struct Used {
    code: String,
    by: IpAddr,
    at: Instant,
    key: String,
}

pub struct Phones {
    file: PathBuf,
    pub list: Vec<Phone>,
    code: Option<(String, Instant)>,
    /// Goes up whenever the code on the page is no longer good.
    number: u32,
    last: Option<Used>,
    next: Option<Next>,
}

pub fn new_key() -> std::io::Result<String> {
    let mut key = String::new();
    while key.len() < LENGTH {
        let mut byte = [0u8];
        host::fill_random(&mut byte)?;
        // Only an even share of the bytes, so every letter is equally likely.
        if (byte[0] as usize) < 256 / LETTERS.len() * LETTERS.len() {
            key.push(LETTERS[byte[0] as usize % LETTERS.len()] as char);
        }
    }
    Ok(key)
}

/// Takes equally long however much of it is right.
fn same(one: &str, other: &str) -> bool {
    let (one, other) = (one.as_bytes(), other.as_bytes());
    one.iter().zip(other).fold(one.len() ^ other.len(), |wrong, (a, b)| wrong | (a ^ b) as usize) == 0
}

impl Phones {
    pub fn open(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        // A file we can't read lets nobody in.
        let list = serde_json::from_str(&text).unwrap_or_default();
        Self { file: file.into(), list, code: None, number: 0, last: None, next: None }
    }

    fn save(&self) -> std::io::Result<()> {
        let new = self.file.with_extension("tmp");
        std::fs::write(&new, serde_json::to_string_pretty(&self.list)?)?;
        std::fs::rename(new, &self.file)
    }

    fn drop_code(&mut self) {
        self.code = None;
        self.number += 1;
    }

    pub fn number(&mut self) -> u32 {
        if self.code.as_ref().is_some_and(|(_, made)| made.elapsed() > CODE_LASTS) {
            self.drop_code();
        }
        self.number
    }

    /// What a new phone scans.
    pub fn code(&mut self) -> std::io::Result<String> {
        self.number();
        if self.code.is_none() {
            self.code = Some((new_key()?, Instant::now()));
        }
        Ok(self.code.as_ref().unwrap().0.clone())
    }

    /// Whether this is the key of a linked phone. `encrypted` is how it came in.
    pub fn know(&mut self, key: &str, encrypted: bool) -> bool {
        if encrypted && self.next.as_ref().is_some_and(|next| same(&next.key, key)) {
            return self.switch().unwrap_or(false);
        }
        let found = self.list.iter_mut().fold(None, |found, phone| if same(&phone.key, key) { Some(phone) } else { found });
        let Some(phone) = found.filter(|phone| encrypted || phone.certificate.is_none()) else { return false };
        let now = host::now();
        if (now - phone.used).abs() > NOTED {
            phone.used = now;
            let _ = self.save(); // only for the page to show
        }
        true
    }

    /// The phone with this key.
    pub fn whose(&self, key: &str) -> Option<&Phone> {
        self.list.iter().fold(None, |found, phone| if same(&phone.key, key) { Some(phone) } else { found })
    }

    /// The only phone that gets what is sent now. None if it is for any, as always with a single one.
    pub fn chosen(&self) -> Option<&Phone> {
        self.list.iter().find(|phone| phone.chosen && self.list.len() > 1)
    }

    /// Whichever phone comes first gets it, if there is none with this id.
    pub fn choose(&mut self, id: &str) -> std::io::Result<()> {
        self.list.iter_mut().for_each(|phone| phone.chosen = phone.id == id);
        self.save()
    }

    /// False if nothing is left of the name.
    pub fn rename(&mut self, id: &str, name: &str) -> std::io::Result<bool> {
        let name: String = name.split(|letter: char| letter.is_control() || letter == ' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
        let name: String = name.chars().take(LONGEST_NAME).collect();
        if name.is_empty() {
            return Ok(false);
        }
        self.list.iter_mut().filter(|phone| phone.id == id).for_each(|phone| phone.name = name.clone());
        self.save().map(|()| true)
    }

    /// The second iPhone is "iPhone 2".
    fn free_name(&self, name: &str) -> String {
        let is_free = |name: &String| self.list.iter().all(|phone| phone.name != *name);
        std::iter::once(name.to_string()).chain((2..).map(|number| format!("{name} {number}"))).find(is_free).unwrap()
    }

    /// Links a phone that has the code. Returns the key it uses from now on.
    pub fn link(&mut self, code: &str, by: IpAddr, name: &str) -> std::io::Result<Option<String>> {
        if let Some(last) = &self.last
            && last.by == by
            && last.at.elapsed() < ASKS_AGAIN
            && same(&last.code, code)
            && self.list.iter().any(|phone| phone.key == last.key)
        {
            return Ok(Some(last.key.clone()));
        }
        self.number();
        if !self.code.as_ref().is_some_and(|(now, _)| same(now, code)) {
            return Ok(None);
        }
        let (key, at) = (new_key()?, host::now());
        let name = self.free_name(name);
        self.list.push(Phone { id: host::random_id()?, key: key.clone(), name, linked: at, used: at, chosen: false, certificate: None });
        if let Err(error) = self.save() {
            self.list.pop();
            return Err(error);
        }
        self.drop_code();
        self.last = Some(Used { code: code.into(), by, at: Instant::now(), key: key.clone() });
        Ok(Some(key))
    }

    /// A new key for the phone with this one. The old one, which others may have heard on its way, is good until
    /// the new one is used. Asked again, it makes another: the last one to ask is the phone.
    pub fn encrypt(&mut self, key: &str, certificate: String) -> std::io::Result<Option<String>> {
        let Some(phone) = self.list.iter().find(|phone| same(&phone.key, key)) else { return Ok(None) };
        if phone.certificate.as_ref() == Some(&certificate) {
            return Ok(Some(key.into()));
        }
        let (phone, new) = (phone.id.clone(), new_key()?);
        self.next = Some(Next { phone, key: new.clone(), certificate });
        Ok(Some(new))
    }

    fn switch(&mut self) -> std::io::Result<bool> {
        let Some(Next { phone, key, certificate }) = self.next.take() else { return Ok(false) };
        let Some(phone) = self.list.iter_mut().find(|other| other.id == phone) else { return Ok(false) };
        let now = host::now();
        (phone.key, phone.certificate, phone.linked, phone.used) = (key, Some(certificate), now, now);
        self.save().map(|()| true)
    }

    pub fn remove(&mut self, id: &str) -> std::io::Result<()> {
        self.list.retain(|phone| phone.id != id);
        if self.list.len() < 2 {
            self.list.iter_mut().for_each(|phone| phone.chosen = false); // there is nothing to choose
        }
        self.save()
    }

    /// For when phones can't find this computer any more. The page then shows a new code.
    pub fn forget_all(&mut self) -> std::io::Result<()> {
        self.drop_code();
        if self.list.is_empty() {
            return Ok(());
        }
        self.list.clear();
        self.save()
    }
}

/// What to call a phone, from what its browser says about itself.
pub fn name_of(agent: &str) -> &'static str {
    ["iPhone", "iPad", "Android"].into_iter().find(|name| agent.contains(name)).unwrap_or("Phone")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_links_one_phone() {
        let file = std::env::temp_dir().join(format!("phone_drop_{}.json", host::random_id().unwrap()));
        let (here, other) = (IpAddr::from([192, 168, 0, 2]), IpAddr::from([192, 168, 0, 3]));
        let mut phones = Phones::open(&file);
        assert!(!phones.know("", false) && phones.link("", here, "x").unwrap().is_none(), "nobody without a code");
        let (code, number) = (phones.code().unwrap(), phones.number());
        assert_eq!(phones.code().unwrap(), code, "the same while it is shown");
        assert!(phones.link(&code[1..], here, "x").unwrap().is_none() && !phones.know(&code, false));

        let key = phones.link(&code, here, "iPhone").unwrap().unwrap();
        assert!(key != code && key.len() == LENGTH && phones.know(&key, false) && !phones.know(&code, false));
        assert_eq!(phones.link(&code, here, "iPhone").unwrap().as_ref(), Some(&key), "its connection failed");
        assert!(phones.link(&code, other, "x").unwrap().is_none(), "a photo of the code");
        assert!(phones.number() != number && phones.code().unwrap() != code);
        phones.last.as_mut().unwrap().at -= ASKS_AGAIN;
        assert!(phones.link(&code, here, "iPhone").unwrap().is_none());

        let code = phones.code().unwrap();
        phones.code.as_mut().unwrap().1 -= CODE_LASTS + Duration::from_secs(1);
        assert!(phones.link(&code, here, "x").unwrap().is_none(), "too old");
        let code = phones.code().unwrap();
        let second = phones.link(&code, other, "Android").unwrap().unwrap();

        let mut phones = Phones::open(&file); // after a restart
        assert_eq!(phones.list.iter().map(|phone| &*phone.name).collect::<Vec<_>>(), ["iPhone", "Android"]);
        let id = phones.list[0].id.clone();
        phones.remove(&id).unwrap();
        assert!(!phones.know(&key, false) && phones.know(&second, false));
        assert!(!Phones::open(&file).know(&key, false), "removed for good");
        std::fs::write(&file, "damaged").unwrap();
        assert!(!Phones::open(&file).know(&second, false));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn an_encrypted_phone_has_a_key_that_nobody_heard() {
        let file = std::env::temp_dir().join(format!("phone_drop_{}.json", host::random_id().unwrap()));
        let mut phones = Phones::open(&file);
        let (one, code) = (IpAddr::from([192, 168, 0, 2]), phones.code().unwrap());
        let heard = phones.link(&code, one, "iPhone").unwrap().unwrap();
        let id = phones.list[0].id.clone();

        // Somebody who heard the key asks first. The phone asks later, and then theirs is no good.
        let theirs = phones.encrypt(&heard, "A".into()).unwrap().unwrap();
        let new = phones.encrypt(&heard, "A".into()).unwrap().unwrap();
        assert!(!phones.know(&theirs, true) && phones.know(&heard, false), "nothing has changed yet");
        assert!(!phones.know(&new, false), "not before it is encrypted");
        assert!(phones.know(&new, true));
        assert!(!phones.know(&heard, true) && !phones.know(&heard, false) && !phones.know(&new, false));
        assert_eq!(phones.encrypt(&new, "A".into()).unwrap().as_ref(), Some(&new), "it has one");
        assert!(phones.encrypt(&heard, "A".into()).unwrap().is_none());

        let mut phones = Phones::open(&file); // after a restart
        assert!(phones.know(&new, true) && !phones.know(&new, false));
        assert!(phones.list.len() == 1 && phones.list[0].id == id);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn one_of_several_can_be_chosen() {
        let file = std::env::temp_dir().join(format!("phone_drop_{}.json", host::random_id().unwrap()));
        // The way 0.2.0 wrote it.
        let old = |id: &str| format!(r#"{{ "id": "{id}", "key": "key{id}", "name": "iPhone", "linked": 1798293626.5, "used": 1798293626.5 }}"#);
        std::fs::write(&file, format!("[{}, {}]", old("1"), old("2"))).unwrap();
        let mut phones = Phones::open(&file);
        assert!(phones.whose("key2").unwrap().id == "2" && phones.whose("key3").is_none() && phones.chosen().is_none());
        phones.choose("2").unwrap();
        assert!(phones.rename("2", " Mum\u{7}'s \n iPhone ").unwrap() && !phones.rename("2", " \n").unwrap());
        let mut phones = Phones::open(&file);
        assert_eq!(phones.chosen().unwrap().name, "Mum 's iPhone");
        phones.choose("any").unwrap();
        assert!(phones.chosen().is_none());

        let code = phones.code().unwrap();
        phones.link(&code, IpAddr::from([192, 168, 0, 2]), "iPhone").unwrap().unwrap();
        assert_eq!(phones.list[2].name, "iPhone 2");
        let third = phones.list[2].id.clone();
        phones.choose(&third).unwrap();
        phones.remove(&third).unwrap();
        assert!(phones.chosen().is_none(), "the chosen one was taken off the list");
        phones.choose("1").unwrap();
        phones.remove("2").unwrap();
        assert!(phones.chosen().is_none() && !phones.list[0].chosen, "there is only one left");
        assert!(!std::fs::read_to_string(&file).unwrap().contains("chosen"));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn phones_are_named() {
        assert_eq!(name_of("Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) Safari/604.1"), "iPhone");
        assert_eq!(name_of("Mozilla/5.0 (Linux; Android 16; Pixel 9) Chrome/143"), "Android");
        assert_eq!(name_of("BackgroundShortcutRunner/4700 CFNetwork/3860 Darwin/25"), "Phone");
    }
}
