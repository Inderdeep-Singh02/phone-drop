//! What a phone is sending, read while it comes in. Text and file are told apart on the way, and a large
//! file goes straight to the folder where it stays: writing a long video twice takes longer than sending it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use memchr::memmem;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::core::HSTRING;

use crate::host;
use crate::multipart::{essence, parameter};

/// Larger ones are written in pieces of this size.
const IN_MEMORY: usize = 8 << 20;
/// Enough to tell what a file is.
const START: usize = 64;
const LONGEST_HEAD: usize = 16 << 10;
/// The Shortcut sends two.
const MOST_PARTS: usize = 16;

/// The text or the file.
#[derive(Default)]
pub struct Piece {
    pub name: String,
    pub kind: String,
    pub size: u64,
    /// All of it, or what isn't on the disk yet.
    held: Vec<u8>,
    start: Vec<u8>,
    disk: Option<Temporary>,
}

impl Piece {
    /// All of it if it is small, and otherwise only the start. `size` tells which.
    pub fn start(&self) -> &[u8] {
        if self.disk.is_some() { &self.start } else { &self.held }
    }

    /// Where it is already, if it is large.
    pub fn folder(&self) -> Option<&Path> {
        self.disk.as_ref()?.path.parent()
    }

    fn add(&mut self, data: &[u8]) {
        self.held.extend_from_slice(data);
        self.size += data.len() as u64;
    }

    fn write_out(&mut self, folder: &Path) -> std::io::Result<()> {
        if self.disk.is_none() {
            self.start = self.held[..START.min(self.held.len())].into();
            self.disk = Some(Temporary::new(folder)?);
        }
        self.flush()
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(disk) = &mut self.disk {
            disk.file.write_all(&self.held)?;
            self.held.clear();
        }
        Ok(())
    }

    pub fn read(&mut self) -> std::io::Result<Vec<u8>> {
        let mut all = Vec::new();
        if let Some(disk) = &mut self.disk {
            disk.file.rewind()?;
            disk.file.read_to_end(&mut all)?;
        }
        all.extend_from_slice(&self.held);
        Ok(all)
    }

    /// Saves it under this name. Fails if there is a file with that name.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        self.flush()?;
        let Some(disk) = &self.disk else { return write(path, &self.held) };
        disk.goes_away(false)?;
        let saved = move_to(&disk.path, path);
        if saved.is_ok() {
            self.disk = None; // closes it, so that others can open it
        } else {
            disk.goes_away(true)?;
        }
        saved
    }
}

pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = File::create_new(path)?;
    let written = file.write_all(data);
    if written.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path); // our own half-written file
    }
    written
}

fn windows_error(error: windows::core::Error) -> std::io::Error {
    std::io::Error::from_raw_os_error(error.code().0 & 0xffff)
}

/// Unlike std's rename, this never replaces a file.
fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    let to = HSTRING::from(to.as_os_str());
    unsafe {
        MoveFileExW(&HSTRING::from(from.as_os_str()), &to, MOVE_FILE_FLAGS(0)).map_err(windows_error)?;
        SetFileAttributesW(&to, FILE_ATTRIBUTE_NORMAL).map_err(windows_error)
    }
}

/// Hidden, and gone by itself unless it is kept, even when the program is ended halfway.
struct Temporary {
    file: File,
    path: PathBuf,
}

impl Temporary {
    fn new(folder: &Path) -> std::io::Result<Self> {
        let path = folder.join(format!("{}.phonedrop", host::random_id()?));
        let file = OpenOptions::new()
            .create_new(true)
            .access_mode(GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
            .attributes(FILE_ATTRIBUTE_HIDDEN.0)
            .open(&path)?;
        let temporary = Self { file, path };
        temporary.goes_away(true)?;
        Ok(temporary)
    }

    fn goes_away(&self, away: bool) -> std::io::Result<()> {
        let wish = FILE_DISPOSITION_INFO { DeleteFile: away.into() };
        let (file, size) = (HANDLE(self.file.as_raw_handle()), size_of_val(&wish) as u32);
        unsafe { SetFileInformationByHandle(file, FileDispositionInfo, &wish as *const _ as _, size) }.map_err(windows_error)
    }
}

enum At {
    /// In what a part holds.
    Inside,
    /// Right after a boundary.
    Edge,
    End,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Text,
    File,
}

pub struct Incoming {
    pub text: Option<Piece>,
    pub file: Option<Piece>,
    /// What a boundary looks like. None if it isn't a form, and all of it is the file.
    edge: Option<memmem::Finder<'static>>,
    at: At,
    current: Option<Field>,
    parts: usize,
    /// What can't be told apart yet.
    rest: Vec<u8>,
}

impl Incoming {
    /// `kind` is the upload's Content-Type.
    pub fn new(kind: &str) -> Result<Self, String> {
        let mut new = Self { text: None, file: None, edge: None, at: At::Inside, current: None, parts: 0, rest: Vec::new() };
        if essence(kind) == "multipart/form-data" {
            let boundary = parameter(kind, "boundary").filter(|boundary| !boundary.is_empty()).ok_or("the upload is damaged")?;
            new.edge = Some(memmem::Finder::new(&format!("\r\n--{boundary}")).into_owned());
            new.rest = b"\r\n".into(); // the first boundary has no line before it
        } else {
            new.file = Some(Piece { kind: essence(kind), ..Default::default() });
            new.current = Some(Field::File);
        }
        Ok(new)
    }

    fn pieces(&mut self) -> impl Iterator<Item = &mut Piece> {
        self.text.iter_mut().chain(&mut self.file)
    }

    pub fn take(&mut self, data: &[u8]) -> Result<(), String> {
        let Some(edge) = self.edge.take() else {
            self.keep(data);
            return Ok(());
        };
        let mut rest = std::mem::take(&mut self.rest);
        rest.extend_from_slice(data);
        let mut from = 0;
        loop {
            let left = &rest[from..];
            match self.at {
                At::Inside => {
                    let found = edge.find(left);
                    // The end could be the start of a boundary.
                    let sure = found.unwrap_or(left.len().saturating_sub(edge.needle().len() - 1));
                    self.keep(&left[..sure]);
                    from += sure;
                    if found.is_none() {
                        break;
                    }
                    from += edge.needle().len();
                    self.at = At::Edge;
                }
                At::Edge if left.len() < 2 => break,
                At::Edge if !left.starts_with(b"\r\n") => self.at = At::End,
                At::Edge => match memmem::find(left, b"\r\n\r\n") {
                    Some(end) => {
                        self.start_piece(&String::from_utf8_lossy(&left[..end]))?;
                        from += end + 4;
                        self.at = At::Inside;
                    }
                    None if left.len() > LONGEST_HEAD => return Err("the upload is damaged".into()),
                    None => break,
                },
                At::End => {
                    from = rest.len();
                    break;
                }
            }
        }
        rest.drain(..from);
        (self.rest, self.edge) = (rest, Some(edge));
        Ok(())
    }

    fn start_piece(&mut self, head: &str) -> Result<(), String> {
        self.parts += 1;
        if self.parts > MOST_PARTS {
            return Err("the upload is damaged".into());
        }
        let (mut field, mut piece) = (String::new(), Piece::default());
        for (name, value) in head.split("\r\n").filter_map(|line| line.split_once(':')) {
            if name.trim().eq_ignore_ascii_case("content-disposition") {
                field = parameter(value, "name").unwrap_or_default();
                // Browsers write a quote in a name this way.
                piece.name = parameter(value, "filename").unwrap_or_default().replace("%22", "\"");
            } else if name.trim().eq_ignore_ascii_case("content-type") {
                piece.kind = essence(value);
            }
        }
        self.current = None;
        for (known, name, place) in [(Field::Text, "text", &mut self.text), (Field::File, "file", &mut self.file)] {
            if field == name {
                (*place, self.current) = (Some(std::mem::take(&mut piece)), Some(known));
            }
        }
        Ok(())
    }

    fn keep(&mut self, data: &[u8]) {
        let place = match self.current {
            Some(Field::Text) => &mut self.text,
            Some(Field::File) => &mut self.file,
            None => return,
        };
        if let Some(piece) = place {
            piece.add(data);
        }
    }

    /// Time to call `write_out`.
    pub fn is_heavy(&mut self) -> bool {
        self.pieces().any(|piece| piece.held.len() >= IN_MEMORY)
    }

    pub fn write_out(&mut self, folder: &Path) -> std::io::Result<()> {
        self.pieces().filter(|piece| piece.held.len() >= IN_MEMORY).try_for_each(|piece| piece.write_out(folder))
    }

    /// Err if some of it is missing.
    pub fn end(&self) -> Result<(), String> {
        if self.edge.is_none() || matches!(self.at, At::End) { Ok(()) } else { Err("the upload was cut off".into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(body: &[u8], kind: &str, at_once: usize) -> Result<Incoming, String> {
        let mut incoming = Incoming::new(kind)?;
        body.chunks(at_once).try_for_each(|part| incoming.take(part))?;
        incoming.end().map(|()| incoming)
    }

    #[test]
    fn a_form_is_the_same_in_pieces_of_any_size() {
        let kind = "multipart/form-data; boundary=\"Bound\"";
        let file = b"%PDF\r\n--Boun\r\n\r\n\x00\xff\r\n";
        let body = [
            &b"--Bound\r\nContent-Disposition: form-data; name=\"text\"\r\n\r\none\r\ntwo\r\n--Bound\r\nX: y\r\n\r\nother"[..],
            b"\r\n--Bound\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a%22;b.pdf\"\r\nContent-Type: Application/PDF; x\r\n\r\n",
            file,
            b"\r\n--Bound--\r\nafter",
        ]
        .concat();
        for at_once in [1, 2, 3, 7, 50, 1000] {
            let mut incoming = read(&body, kind, at_once).unwrap();
            assert_eq!(incoming.text.as_ref().unwrap().start(), b"one\r\ntwo");
            let piece = incoming.file.as_mut().unwrap();
            assert_eq!((piece.name.as_str(), piece.kind.as_str(), piece.size), ("a\";b.pdf", "application/pdf", file.len() as u64));
            assert_eq!(piece.read().unwrap(), file);
        }
        assert!(read(&body[..body.len() - 20], kind, 9).is_err(), "cut off");
        assert!(read(b"", kind, 9).is_err() && read(b"--Bound", kind, 9).is_err());
        assert!(read(&[&b"--Bound\r\nX: "[..], &vec![b'x'; LONGEST_HEAD + 9]].concat(), kind, 5000).is_err(), "an endless header");
        let parts = |count: usize| [b"--Bound\r\nX: y\r\n\r\nz\r\n".repeat(count), b"--Bound--".into()].concat();
        assert!(read(&parts(MOST_PARTS), kind, 9).is_ok() && read(&parts(MOST_PARTS + 1), kind, 9).is_err());
        assert!(read(b"x", "multipart/form-data", 9).is_err());
        assert_eq!(read(b"raw", "Text/Plain; charset=utf-8", 2).unwrap().file.unwrap().start(), b"raw");
    }

    #[test]
    fn large_files_are_written_once_and_never_over_another() {
        let folder = std::env::temp_dir().join(format!("phonedrop-incoming-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let files = || std::fs::read_dir(&folder).unwrap().count();
        let mut incoming = Incoming::new("video/quicktime").unwrap();
        let mut sent = Vec::new();
        for number in 0..40u8 {
            let part = vec![number; 1 << 20];
            incoming.take(&part).unwrap();
            sent.extend(part);
            if incoming.is_heavy() {
                incoming.write_out(&folder).unwrap();
            }
        }
        incoming.take(b"end").unwrap();
        sent.extend(b"end");
        let mut piece = incoming.file.unwrap();
        assert!(files() == 1 && piece.start().len() == START && piece.held.len() < IN_MEMORY);
        let (taken, free) = (folder.join("taken.mov"), folder.join("free.mov"));
        std::fs::write(&taken, "mine").unwrap();
        assert_eq!(piece.save(&taken).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        piece.save(&free).unwrap();
        drop(piece);
        assert!(std::fs::read(&free).unwrap() == sent && std::fs::read(&taken).unwrap() == b"mine" && files() == 2);

        let mut given_up = Piece::default();
        given_up.add(b"half");
        given_up.write_out(&folder).unwrap();
        assert_eq!(files(), 3);
        drop(given_up);
        assert_eq!(files(), 2, "nothing is left of an upload that stopped");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
