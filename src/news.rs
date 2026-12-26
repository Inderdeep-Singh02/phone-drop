//! update.txt: which version is the newest, signed by the person who publishes Phone Drop.
//!
//! The first line is a signature of the second. Only the publisher's own computer has the key to make
//! one, so nobody else can send out an update, not even from the page the updates are on.
//! Also used by examples/publish.rs.

use ed25519_compact::{KeyPair, PublicKey, Signature};
use serde::{Deserialize, Serialize};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// Fits the publisher's signatures and nobody else's. Sidelap has the same publisher.
pub const KEY: &str = "d6d37f87557ce613735f199a1ed2b1159404102dc8d837fba71c6157bff70d15";
/// Signed along, so that news about another program from the same publisher doesn't count here.
pub const APP: &str = "phone-drop";
/// Every copy that is out there stops reading here.
pub const LONGEST: usize = 10_000;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct News {
    pub app: String,
    pub version: String,
    pub size: usize,
    pub sha256: String,
    /// What is new in it, as written in docs/whats-new.md.
    pub notes: String,
}

impl News {
    /// None unless the owner of `key` wrote it, about this program.
    pub fn read(text: &str, key: &str) -> Option<Self> {
        let (signature, news) = text.split_once('\n')?;
        let news = news.trim();
        let signature = Signature::from_slice(&from_hex(signature.trim())?).ok()?;
        PublicKey::from_slice(&from_hex(key)?).ok()?.verify(news, &signature).ok()?;
        let news: Self = serde_json::from_str(news).ok()?;
        (news.app == APP && numbers(&news.version).is_some()).then_some(news)
    }

    #[allow(dead_code)] // the app itself only reads
    pub fn sign(&self, keys: &KeyPair) -> String {
        let news = serde_json::to_string(self).expect("plain text");
        format!("{}\n{news}\n", hex(keys.sk.sign(&news, None).as_ref()))
    }

    pub fn is_newer_than(&self, version: &str) -> bool {
        numbers(&self.version) > numbers(version)
    }

    pub fn is_about(&self, file: &[u8]) -> bool {
        file.len() == self.size && sha256(file) == self.sha256
    }
}

/// "1.10.0" is newer than "1.9.0", which plain text would get wrong.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Result<Vec<u32>, _> = version.split('.').map(str::parse).collect();
    parts.ok()?.try_into().ok()
}

/// The points of a list like docs/whats-new.md, as plain text. Leaves out everything else.
pub fn points(notes: &str) -> Vec<String> {
    let mut points: Vec<String> = Vec::new();
    let mut inside = false;
    for line in notes.lines() {
        if let Some(first) = line.strip_prefix("- ") {
            points.push(first.trim().into());
            inside = true;
        } else if line.starts_with("  ") && inside {
            points.last_mut().unwrap().extend([" ", line.trim()]);
        } else {
            inside = false;
        }
    }
    points.into_iter().map(|point| point.replace("**", "").replace('`', "")).collect()
}

pub fn sha256(data: &[u8]) -> String {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok().expect("Windows always has this");
    hex(&hash)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let byte = |at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
    (0..text.len()).step_by(2).map(byte).collect()
}

#[cfg(test)]
mod tests {
    use ed25519_compact::Seed;

    use super::*;

    fn news(version: &str) -> News {
        News { app: APP.into(), version: version.into(), size: 3, sha256: sha256(b"abc"), notes: "- **A \"new\" thing:** works.\n- Another\n".into() }
    }

    #[test]
    fn only_the_publishers_news_about_this_program_counts() {
        let (mine, theirs) = (KeyPair::from_seed(Seed::new([1; 32])), KeyPair::from_seed(Seed::new([2; 32])));
        let (key, news) = (hex(mine.pk.as_ref()), news("1.10.0"));
        let text = news.sign(&mine);
        assert_eq!(News::read(&text, &key), Some(news.clone()));
        assert_eq!(News::read(&text.replace('\n', "\r\n"), &key), Some(news.clone()));

        assert_eq!(News::read(&news.sign(&theirs), &key), None);
        assert_eq!(News::read(&text.replace("1.10.0", "1.11.0"), &key), None);
        assert_eq!(News::read(&text.replace("Another", "Other"), &key), None);
        for broken in ["", "\n", "zz\n{}", "é\né", text.lines().next().unwrap(), text.lines().last().unwrap()] {
            assert_eq!(News::read(broken, &key), None);
        }
        assert_eq!(News::read(&News { app: "sidelap".into(), ..news.clone() }.sign(&mine), &key), None);
        // It becomes part of an address, so nothing but a version may pass.
        assert_eq!(News::read(&News { version: "../1.0".into(), ..news }.sign(&mine), &key), None);
    }

    #[test]
    fn only_the_announced_file_counts() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(news("1.0.0").is_about(b"abc"));
        assert!(!news("1.0.0").is_about(b"abd") && !news("1.0.0").is_about(b"ab"));
    }

    #[test]
    fn newer_versions_are_recognised() {
        let is_newer = |new, old| news(new).is_newer_than(old);
        assert!(is_newer("0.2.0", "0.1.0") && is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0") && !is_newer("0.1.9", "0.2.0"));
        assert!(numbers(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn notes_are_read_as_points() {
        assert_eq!(points("Hi\n\n- **One:** tap **it**, and\r\n  listen.\n- `Two`\n\n  Not this.\n"), ["One: tap it, and listen.", "Two"]);
        let ours = points(include_str!("../docs/whats-new.md"));
        assert!(!ours.is_empty() && !ours.concat().contains(['*', '`', '[']), "{ours:?}");
    }
}
