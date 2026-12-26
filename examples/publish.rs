//! The publisher's side of updates. publish.ps1 uses it.
//!
//!   cargo run --example publish -- <version> <PhoneDrop.exe>
//!       Writes update.txt, which tells every Phone Drop that this version is out, and what is new in it
//!       according to docs/whats-new.md.
//!   cargo run --example publish -- key
//!       Shows the half of the signing key that goes in src/news.rs. The other half stays secret.

use std::path::PathBuf;

use ed25519_compact::{KeyPair, Seed};

#[path = "../src/news.rs"]
#[allow(dead_code)]
mod news;

use news::{APP, KEY, LONGEST, News, from_hex, hex, points, sha256};

/// Outside the project, so it can't end up on GitHub. Sidelap is signed with the same one.
fn place() -> PathBuf {
    let own = || std::env::home_dir().expect("no home folder").join(".control-deck").join("signing-key.txt");
    std::env::var_os("SIGNING_KEY_FILE").map_or_else(own, PathBuf::from)
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let seed = std::fs::read_to_string(place()).expect("there is no signing key on this computer");
    let seed = from_hex(seed.trim()).and_then(|seed| Seed::from_slice(&seed).ok()).expect("the signing key is damaged");
    let keys = KeyPair::from_seed(seed);
    let shown = hex(keys.pk.as_ref());
    let [version, file] = &arguments[..] else { return println!("{shown}") };
    assert_eq!(shown, KEY, "the app would not accept this key");

    let program = std::fs::read(file).unwrap_or_else(|error| panic!("{file}: {error}"));
    let notes = std::fs::read_to_string("docs/whats-new.md").expect("docs/whats-new.md");
    assert!(!points(&notes).is_empty(), "docs/whats-new.md has no list of what is new");
    let news = News { app: APP.into(), version: version.into(), size: program.len(), sha256: sha256(&program), notes };
    let text = news.sign(&keys);
    assert!(text.len() < LONGEST, "docs/whats-new.md is too long: installed copies could not read update.txt");
    assert_eq!(News::read(&text, KEY), Some(news), "the app would not accept this version");
    std::fs::write("update.txt", text).unwrap();
    println!("update.txt now says {version}");
}
