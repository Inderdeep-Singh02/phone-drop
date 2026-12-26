//! Looks for a newer version now and then, and gets it when the person asks for it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, timeout};

use crate::fetch;
use crate::journal::log;
use crate::news::{KEY, LONGEST, News, points};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const NEWS: &str = "https://raw.githubusercontent.com/Inderdeep-Singh02/phone-drop/main/update.txt";
const FILES: &str = "https://github.com/Inderdeep-Singh02/phone-drop/releases/download";

/// The laptop may not be online yet right after it starts.
const FIRST: Duration = Duration::from_secs(20);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);

/// Shows the person that this version is out.
pub type Tell = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct Found {
    looked: Option<Instant>,
    newer: Option<News>,
    installing: bool,
}

pub struct Updates {
    /// Is there if the person doesn't want it to look by itself.
    off: PathBuf,
    /// The last version the person was told about.
    told: PathBuf,
    tell: Option<Tell>,
    found: Mutex<Found>,
    page_opened: Notify,
}

impl Updates {
    /// Without `tell` it only looks when asked to.
    pub fn open(data: &Path, tell: Option<Tell>) -> Self {
        let (off, told) = (data.join("no-updates.txt"), data.join("told.txt"));
        Self { off, told, tell, found: Default::default(), page_opened: Notify::new() }
    }

    fn found(&self) -> MutexGuard<'_, Found> {
        self.found.lock().unwrap()
    }

    pub fn is_on(&self) -> bool {
        !self.off.exists()
    }

    pub fn set(&self, on: bool) -> std::io::Result<()> {
        if on && self.off.exists() { std::fs::remove_file(&self.off) } else if on { Ok(()) } else { std::fs::write(&self.off, "") }
    }

    /// Once a day, and once an hour while somebody has the page open.
    pub async fn watch(&self) {
        if self.tell.is_none() {
            return;
        }
        sleep(FIRST).await;
        let mut trouble = String::new();
        loop {
            let mut pause = DAY;
            if self.is_on()
                && let Err(error) = self.look(false).await
            {
                if error != trouble {
                    log(format!("could not look for updates: {error}"));
                    trouble = error;
                }
                pause = HOUR;
            }
            let _ = timeout(pause, self.page_opened.notified()).await;
        }
    }

    /// The page asks for this all the time while it is open.
    pub fn for_page(&self) -> Value {
        let found = self.found();
        if found.looked.is_some_and(|at| at.elapsed() > HOUR) {
            self.page_opened.notify_one();
        }
        let newer = found.newer.as_ref().map(|news| json!({ "version": news.version, "points": points(&news.notes) }));
        json!({ "version": VERSION, "looks": self.is_on(), "newer": newer, "installing": found.installing })
    }

    /// Whoever asked by hand is looking at the page, so a message would be too much.
    pub async fn look(&self, by_hand: bool) -> Result<(), String> {
        self.found().looked = Some(Instant::now());
        let answer = spawn_blocking(|| fetch::get(NEWS, LONGEST)).await.map_err(|error| error.to_string())??;
        let news = News::read(&String::from_utf8_lossy(&answer), KEY).ok_or("The answer isn't from Phone Drop's publisher.")?;
        if !news.is_newer_than(VERSION) {
            return Ok(());
        }
        let version = news.version.clone();
        self.found().newer = Some(news);
        if std::fs::read_to_string(&self.told).unwrap_or_default() != version {
            log(format!("version {version} is out"));
            let _ = std::fs::write(&self.told, &version);
            if let Some(tell) = self.tell.as_ref().filter(|_| !by_hand) {
                tell(&version);
            }
        }
        Ok(())
    }

    /// The new version's program, exactly as it was announced. Call `finished` if it isn't used.
    pub async fn get(&self) -> Result<Vec<u8>, String> {
        let news = {
            let mut found = self.found();
            if found.installing {
                return Err("It is already on its way.".into());
            }
            let news = found.newer.clone().ok_or("There is no newer version.")?;
            found.installing = true;
            news
        };
        log(format!("updating to {}", news.version));
        let address = format!("{FILES}/v{}/PhoneDrop.exe", news.version);
        let size = news.size;
        let program = spawn_blocking(move || fetch::get(&address, size)).await.map_err(|error| error.to_string())??;
        if news.is_about(&program) { Ok(program) } else { Err("The download isn't what was announced, so it wasn't used.".into()) }
    }

    pub fn finished(&self) {
        self.found().installing = false;
    }
}
