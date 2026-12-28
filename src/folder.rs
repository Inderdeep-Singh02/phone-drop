//! Where files from the phone go: Downloads, or the folder that the person chose.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::host;
use crate::journal::log;

pub struct Folder {
    /// Downloads, except in tests.
    usual: PathBuf,
    /// Has the chosen one in it. Isn't there for the usual one.
    note: PathBuf,
    chosen: Mutex<Option<PathBuf>>,
    /// Why the last file couldn't be saved.
    trouble: Mutex<Option<String>>,
}

impl Folder {
    pub fn open(data: &Path, usual: PathBuf) -> Self {
        let note = data.join("folder.txt");
        let chosen = std::fs::read_to_string(&note).ok().map(|path| PathBuf::from(path.trim())).filter(|path| path.is_absolute());
        let folder = Self { usual, note, chosen: Mutex::new(chosen), trouble: Mutex::new(None) };
        let _ = folder.ready();
        folder
    }

    pub fn path(&self) -> PathBuf {
        self.chosen.lock().unwrap().as_ref().unwrap_or(&self.usual).clone()
    }

    /// For sentences: "Downloads" or "the folder Photos".
    pub fn place(&self) -> String {
        self.place_of(&self.path())
    }

    /// The same for one that may not be the chosen one any more.
    pub fn place_of(&self, path: &Path) -> String {
        if path == self.usual { "Downloads".into() } else { format!("the folder {}", name(path)) }
    }

    /// None goes back to the usual one.
    pub fn choose(&self, path: Option<PathBuf>) -> Result<(), String> {
        let path = path.filter(|path| *path != self.usual);
        if let Some(path) = &path {
            let trial = path.join(format!("{}.phonedrop", host::random_id().map_err(|error| error.to_string())?));
            let tried = std::fs::write(&trial, "").and_then(|()| std::fs::remove_file(&trial));
            tried.map_err(|error| capital(&why(&error, path, &format!("the folder {}", name(path)))) + ".")?;
        }
        let noted = match &path {
            Some(path) => std::fs::write(&self.note, path.to_string_lossy().as_bytes()),
            None if self.note.exists() => std::fs::remove_file(&self.note),
            None => Ok(()),
        };
        noted.map_err(|error| error.to_string())?;
        log(format!("files go to {}", if path.is_some() { "another folder" } else { "Downloads" }));
        *self.chosen.lock().unwrap() = path;
        self.worked();
        let _ = self.ready();
        Ok(())
    }

    /// Makes it again if somebody deleted it.
    pub fn ready(&self) -> Result<PathBuf, String> {
        let path = self.path();
        std::fs::create_dir_all(&path).map_err(|error| self.failed(&path, &error)).map(|()| path)
    }

    /// Says in plain words why something couldn't be saved there. The page shows it until something can be.
    pub fn failed(&self, path: &Path, error: &Error) -> String {
        let why = why(error, path, &self.place_of(path));
        log(format!("could not save a file: {error}"));
        if path == self.path() {
            self.has_trouble(&why);
        }
        why
    }

    pub fn has_trouble(&self, why: &str) {
        *self.trouble.lock().unwrap() = Some(why.into());
    }

    pub fn worked(&self) {
        *self.trouble.lock().unwrap() = None;
    }

    pub fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap().as_deref().map(capital)
    }

    pub fn for_page(&self) -> Value {
        let (path, usual) = (self.path(), self.chosen.lock().unwrap().is_none());
        json!({ "name": if usual { "Downloads".into() } else { name(&path) }, "path": path, "usual": usual, "trouble": self.trouble() })
    }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

fn why(error: &Error, path: &Path, place: &str) -> String {
    let there = path.is_dir();
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the laptop's disk is full".into(),
        // With its protection against ransomware on, Windows says "not found" for a folder that is there.
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => format!("Windows doesn't let Phone Drop save in {place}"),
        ErrorKind::NotFound if there => format!("Windows doesn't let Phone Drop save in {place}"),
        _ if !there => format!("the laptop can't find {place}, maybe because its drive isn't connected"),
        _ => format!("the laptop can't save it: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_is_wrong_and_goes_on_when_it_is_fixed() {
        let data = std::env::temp_dir().join(format!("phonedrop-folder-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let open = || Folder::open(&data, data.join("usual"));
        let folder = open();
        assert!(data.join("usual").is_dir() && folder.place() == "Downloads" && folder.trouble().is_none());

        // A drive that isn't there.
        let gone = ('D'..='Z').map(|letter| format!("{letter}:\\")).find(|drive| !Path::new(drive).exists()).unwrap();
        let refused = folder.choose(Some(Path::new(&gone).join("Photos"))).unwrap_err();
        assert_eq!(refused, "The laptop can't find the folder Photos, maybe because its drive isn't connected.");
        assert_eq!(open().place(), "Downloads", "a folder that doesn't work isn't kept");
        std::fs::write(data.join("folder.txt"), format!("{gone}Photos")).unwrap();
        let folder = open();
        assert!(folder.trouble().unwrap().starts_with("The laptop can't find the folder Photos"));
        assert!(folder.ready().is_err());

        let photos = data.join("Fotos & Más");
        std::fs::create_dir(&photos).unwrap();
        folder.choose(Some(photos.clone())).unwrap();
        assert_eq!((folder.path(), folder.place().as_str(), folder.trouble()), (photos.clone(), "the folder Fotos & Más", None));
        assert_eq!(open().path(), photos);
        std::fs::remove_dir(&photos).unwrap();
        folder.ready().unwrap();
        assert!(photos.is_dir(), "made again");
        assert_eq!(folder.failed(&photos, &Error::from_raw_os_error(5)), "Windows doesn't let Phone Drop save in the folder Fotos & Más");
        assert_eq!(folder.failed(&photos, &Error::from_raw_os_error(2)), "Windows doesn't let Phone Drop save in the folder Fotos & Más");
        assert_eq!(folder.failed(&photos, &Error::from_raw_os_error(112)), "the laptop's disk is full");
        folder.choose(None).unwrap();
        assert!(folder.trouble().is_none() && open().path() == data.join("usual"));
        std::fs::remove_dir_all(data).unwrap();
    }
}
