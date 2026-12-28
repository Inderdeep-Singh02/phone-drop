//! Several files, or a folder, as one ZIP that is written while it is being read. So nothing is collected
//! in memory or on the disk first, and its size is known before it starts.
//!
//! Nothing is compressed: photos, videos and documents already are.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Take};
use std::path::{Path, PathBuf};

const BIG: u64 = u32::MAX as u64;
/// How much is read at once.
const PART: usize = 256 << 10;

pub struct Entry {
    /// With / between folders, and one at the end of a folder.
    pub name: String,
    /// None for a folder.
    pub path: Option<PathBuf>,
    pub size: u64,
    /// Its checksum. If it isn't known yet, the file is read once more just before it is its turn.
    pub sum: Option<u32>,
    /// Year, month, day, hour, minute and second.
    pub changed: [u16; 6],
}

/// The size of what is in there, and its checksum.
pub fn sum_of(path: &Path) -> Result<(u64, u32)> {
    let (mut file, mut sum, mut size) = (File::open(path)?, crc32fast::Hasher::new(), 0);
    let mut part = vec![0; PART];
    loop {
        match file.read(&mut part)? {
            0 => return Ok((size, sum.finalize())),
            length => {
                sum.update(&part[..length]);
                size += length as u64;
            }
        }
    }
}

struct Open {
    data: Take<File>,
    sum: crc32fast::Hasher,
    expected: u32,
}

pub struct Zip {
    entries: Vec<Entry>,
    /// Where each one begins that was given out already.
    starts: Vec<u64>,
    /// What to give out next, and how much of it was.
    words: (Vec<u8>, usize),
    file: Option<Open>,
    at: u64,
    ended: bool,
}

impl Zip {
    pub fn new(entries: Vec<Entry>) -> Self {
        Self { entries, starts: Vec::new(), words: (Vec::new(), 0), file: None, at: 0, ended: false }
    }

    pub fn size(&self) -> u64 {
        let mut starts = Vec::with_capacity(self.entries.len());
        let mut at = 0;
        for entry in &self.entries {
            starts.push(at);
            at += before(entry).len() as u64 + entry.size;
        }
        at + end(&self.entries, &starts, at).len() as u64
    }

    /// Goes on to the next file, or to the list at the end.
    fn go_on(&mut self) -> Result<()> {
        if let Some(done) = self.file.take()
            && (done.data.limit() > 0 || done.sum.finalize() != done.expected)
        {
            return Err(Error::new(ErrorKind::InvalidData, "a file was changed while it was being read"));
        }
        let Some(entry) = self.entries.get_mut(self.starts.len()) else {
            self.words = (end(&self.entries, &self.starts, self.at), 0);
            self.ended = true;
            return Ok(());
        };
        if let Some(path) = &entry.path {
            let expected = match entry.sum {
                Some(sum) => sum,
                None => sum_of(path)?.1,
            };
            entry.sum = Some(expected);
            self.file = Some(Open { data: File::open(path)?.take(entry.size), sum: crc32fast::Hasher::new(), expected });
        }
        self.words = (before(entry), 0);
        self.starts.push(self.at);
        Ok(())
    }
}

impl Read for Zip {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        while !into.is_empty() {
            let (words, given) = &mut self.words;
            let mut length = (&words[*given..]).read(into)?;
            *given += length;
            if length == 0
                && let Some(file) = &mut self.file
            {
                length = file.data.read(into)?;
                file.sum.update(&into[..length]);
            }
            if length > 0 || self.ended {
                self.at += length as u64;
                return Ok(length);
            }
            self.go_on()?;
        }
        Ok(0)
    }
}

/// The part that is the same before a file and in the list at the end.
fn about(entry: &Entry) -> Vec<u8> {
    let [year, month, day, hour, minute, second] = entry.changed;
    let date = (year.clamp(1980, 2107) - 1980) << 9 | month << 5 | day;
    let time = hour << 11 | minute << 5 | (second / 2);
    let size = entry.size.min(BIG) as u32;
    let mut about = Vec::new();
    // Needs a reader that knows sizes above 4 GB, or folders. The name is UTF-8, and nothing is compressed.
    for field in [if entry.size >= BIG { 45 } else { 20 }, 1 << 11, 0, time, date] {
        about.extend(field.to_le_bytes());
    }
    for field in [entry.sum.unwrap_or(0), size, size] {
        about.extend(field.to_le_bytes());
    }
    about.extend((entry.name.len() as u16).to_le_bytes());
    about
}

/// Numbers that don't fit where they belong.
fn large(numbers: &[u64]) -> Vec<u8> {
    let mut field = Vec::new();
    if !numbers.is_empty() {
        field.extend(1u16.to_le_bytes());
        field.extend((8 * numbers.len() as u16).to_le_bytes());
        numbers.iter().for_each(|number| field.extend(number.to_le_bytes()));
    }
    field
}

/// What stands before a file.
fn before(entry: &Entry) -> Vec<u8> {
    let more = if entry.size >= BIG { large(&[entry.size, entry.size]) } else { Vec::new() };
    let mut head = b"PK\x03\x04".to_vec();
    head.extend(about(entry));
    head.extend((more.len() as u16).to_le_bytes());
    head.extend(entry.name.as_bytes());
    head.extend(more);
    head
}

/// The list at the end, which says where everything is. `at` is where the list itself begins.
fn end(entries: &[Entry], starts: &[u64], at: u64) -> Vec<u8> {
    let mut list = Vec::new();
    for (entry, &start) in entries.iter().zip(starts) {
        let mut numbers = if entry.size >= BIG { vec![entry.size, entry.size] } else { Vec::new() };
        numbers.extend((start >= BIG).then_some(start));
        let more = large(&numbers);
        list.extend(b"PK\x01\x02\x2d\x00");
        list.extend(about(entry));
        list.extend((more.len() as u16).to_le_bytes());
        list.extend([0; 6]);
        list.extend((if entry.path.is_none() { 0x10u32 } else { 0 }).to_le_bytes()); // whether it is a folder
        list.extend((start.min(BIG) as u32).to_le_bytes());
        list.extend(entry.name.as_bytes());
        list.extend(more);
    }
    let (count, size) = (entries.len() as u64, list.len() as u64);
    if count >= u16::MAX as u64 || size >= BIG || at >= BIG {
        let here = at + size;
        list.extend(b"PK\x06\x06");
        list.extend(44u64.to_le_bytes());
        list.extend([45, 0, 45, 0]);
        list.extend([0; 8]);
        [count, count, size, at].iter().for_each(|number| list.extend(number.to_le_bytes()));
        list.extend(b"PK\x06\x07\0\0\0\0");
        list.extend(here.to_le_bytes());
        list.extend(1u32.to_le_bytes());
    }
    list.extend(b"PK\x05\x06\0\0\0\0");
    [count, count].iter().for_each(|&number| list.extend((number.min(u16::MAX as u64) as u16).to_le_bytes()));
    [size, at].iter().for_each(|&number| list.extend((number.min(BIG) as u32).to_le_bytes()));
    list.extend([0, 0]);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, size: u64) -> Entry {
        Entry { name: name.into(), path: None, size, sum: Some(7), changed: [2026, 12, 28, 20, 27, 5] }
    }

    #[test]
    fn what_is_read_is_as_long_as_promised() {
        let folder = std::env::temp_dir().join(format!("phonedrop-zip-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let long = vec![7u8; PART + 10];
        let mut entries = vec![entry("é/", 0)];
        for (name, data) in [("one", &b"123456789"[..]), ("none", b""), ("long", &long)] {
            std::fs::write(folder.join(name), data).unwrap();
            let path = Some(folder.join(name));
            entries.push(Entry { path, sum: None, ..entry(&format!("é/{name}"), data.len() as u64) });
        }
        let mut zip = Zip::new(entries);
        let (size, mut all) = (zip.size(), Vec::new());
        zip.read_to_end(&mut all).unwrap();
        assert_eq!(all.len() as u64, size);
        assert_eq!(zip.entries[1].sum, Some(0xcbf4_3926), "the well-known checksum of 123456789");
        assert!(all.starts_with(b"PK\x03\x04") && all[all.len() - 22..].starts_with(b"PK\x05\x06"));

        // A file that changed in between is noticed, so nobody gets a damaged one.
        for (data, size) in [(&b"123"[..], 9), (b"abcdefghi", 9)] {
            std::fs::write(folder.join("one"), data).unwrap();
            let changed = Entry { path: Some(folder.join("one")), sum: Some(0xcbf4_3926), ..entry("one", size) };
            assert!(Zip::new(vec![changed]).read_to_end(&mut Vec::new()).is_err());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn large_ones_use_the_large_fields() {
        let small = end(&[entry("a", 1)], &[0], 40);
        assert_eq!(small.len(), 46 + 1 + 22);
        assert_eq!(before(&entry("a", BIG)).len(), 30 + 1 + 20);
        assert_eq!(before(&entry("a", BIG - 1)).len(), 30 + 1);
        // One large file, and one after it that only begins far in.
        let both = end(&[entry("a", BIG), entry("b", 1)], &[0, BIG + 51], BIG + 83);
        assert_eq!(both.len(), (46 + 1 + 20) + (46 + 1 + 12) + 56 + 20 + 22);
        // More files than the old field can count.
        let many: Vec<Entry> = (0..65_535).map(|_| entry("a", 0)).collect();
        assert_eq!(end(&many, &vec![0; many.len()], 0).len(), 65_535 * 47 + 56 + 20 + 22);
    }
}
