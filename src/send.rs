//! Sending to the phone from anywhere on this computer: the files Explorer's "Send to" starts the
//! program with, and what was copied. Both reach the running program the way its own page does, so
//! nobody can make it read a file that they couldn't read themselves.

use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

use crate::clipboard::{self, Copied};
use crate::server::LARGEST;
use crate::zip::{Entry, Zip, sum_of};
use crate::{host, picture};

const NOT_RUNNING: &str = "Phone Drop is not running.";

/// What to tell the person: a few words on what is ready, or why it isn't.
pub type Told = Result<String, String>;

/// Returns who it is for, if that is only one of several phones.
fn post(port: u16, to: &str, size: u64, mut body: impl Read) -> Result<Option<String>, String> {
    let line = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    let mut line = line.map_err(|_| NOT_RUNNING)?;
    let _ = line.set_read_timeout(Some(Duration::from_secs(120)));
    let head = format!(
        "POST /api/{to} HTTP/1.1\r\nHost: localhost:{port}\r\nX-Phone-Drop: 1\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
    );
    let mut sent = line.write_all(head.as_bytes());
    let (mut part, mut left) = (vec![0; 256 << 10], size);
    // If the other side stops listening halfway, its answer says why.
    while left > 0 && sent.is_ok() {
        let most = left.min(part.len() as u64) as usize;
        let length = match body.read(&mut part[..most]) {
            Ok(0) => return Err("it was changed while it was being read".into()),
            read => read.map_err(why_unreadable)?,
        };
        sent = line.write_all(&part[..length]);
        left -= length as u64;
    }
    let mut answer = Vec::new();
    let _ = line.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    let (head, words) = answer.split_once("\r\n\r\n").unwrap_or_default();
    match head.split(' ').nth(1) {
        Some("200") => Ok(words.strip_prefix("for ").map(String::from)),
        Some(_) if !words.is_empty() => Err(words.into()),
        _ => Err(sent.err().map_or("Phone Drop didn't answer.".into(), |error| error.to_string())),
    }
}

fn why_unreadable(error: std::io::Error) -> String {
    match error.raw_os_error() {
        Some(2 | 3) => "it isn't there any more".into(),
        Some(5) => "Windows doesn't allow it".into(),
        Some(32 | 33) => "it is open in another program".into(),
        _ => error.to_string(),
    }
}

/// A name, and why it couldn't be sent in words for the person.
struct Left(String, String);

impl Left {
    fn unreadable(name: &str, error: std::io::Error) -> Self {
        Self(name.into(), format!("{name} can't be read: {}.", why_unreadable(error)))
    }
}

struct Sent {
    name: String,
    to: Option<String>,
    /// Parts of a folder.
    without: Vec<Left>,
}

fn file(port: u16, path: &Path, name: &str) -> Result<Sent, Left> {
    let opened = File::open(path).and_then(|from| Ok((from.metadata()?.len(), from)));
    let (size, from) = opened.map_err(|error| Left::unreadable(name, error))?;
    let to = send_as(port, name, size, from).map_err(|why| Left(name.into(), why))?;
    Ok(Sent { name: name.into(), to, without: Vec::new() })
}

fn check_size(name: &str, size: u64) -> Result<(), String> {
    if size > LARGEST { Err(format!("{name} is larger than {} GB.", LARGEST >> 30)) } else { Ok(()) }
}

fn send_as(port: u16, name: &str, size: u64, from: impl Read) -> Result<Option<String>, String> {
    check_size(name, size)?;
    let sent = post(port, &format!("send/file/{}", utf8_percent_encode(name, NON_ALPHANUMERIC)), size, from);
    // The laptop's own answers are whole sentences.
    sent.map_err(|why| if why.ends_with('.') { why } else { format!("{name} can't be sent: {why}.") })
}

/// A phone can't take a folder, so it gets a ZIP with the folder in it.
fn folder(port: u16, path: &Path, name: &str) -> Result<Sent, Left> {
    let not = |why: String| Left(name.into(), why);
    let (mut entries, mut without) = inside(path, name);
    check_size(name, entries.iter().map(|entry| entry.size).sum()).map_err(not)?;
    // Reads them all before it begins, because the other side doesn't wait long for the next part. It also
    // shows which ones can't be read.
    entries.retain_mut(|entry| {
        let Some(path) = &entry.path else { return true };
        match sum_of(path) {
            Ok((size, sum)) => (entry.size, entry.sum) = (size, Some(sum)),
            Err(error) => without.push(Left::unreadable(last_of(&entry.name), error)),
        }
        entry.sum.is_some()
    });
    if !without.is_empty() && entries.iter().all(|entry| entry.path.is_none()) {
        return Err(not(format!("Nothing in {name} can be read.")));
    }
    let (name, zip) = (format!("{name}.zip"), Zip::new(entries));
    let to = send_as(port, &name, zip.size(), zip).map_err(not)?;
    Ok(Sent { name, to, without })
}

fn last_of(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Everything in a folder, and what has to be left out. Links to other folders are, because they can lead
/// back to where they are.
fn inside(top: &Path, name: &str) -> (Vec<Entry>, Vec<Left>) {
    let changed = |about: &Metadata| host::local_time_of(host::seconds(about.last_write_time()));
    let (mut entries, mut without, mut size) = (Vec::new(), Vec::new(), 0);
    let when = top.metadata().map_or_else(|_| host::local_time(), |about| changed(&about));
    let mut folders = vec![(top.to_path_buf(), name.to_string(), when)];
    // No need to look through a whole disk to know that it is too large.
    while size <= LARGEST
        && let Some((folder, name, when)) = folders.pop()
    {
        let found = match std::fs::read_dir(&folder) {
            Ok(found) => found,
            Err(error) => {
                without.push(Left::unreadable(last_of(&name), error));
                continue;
            }
        };
        entries.push(Entry { name: format!("{name}/"), path: None, size: 0, sum: None, changed: when });
        for one in found.flatten() {
            let (path, name) = (one.path(), format!("{name}/{}", one.file_name().to_string_lossy()));
            let Ok(about) = one.metadata() else { continue };
            // What Explorer doesn't show either: desktop.ini, and Windows' own links between folders.
            if about.file_attributes() & 6 == 6 {
                continue;
            }
            let about = if about.is_symlink() { path.metadata().ok().filter(Metadata::is_file) } else { Some(about) };
            match about {
                Some(about) if about.is_dir() => folders.push((path, name, changed(&about))),
                Some(about) => {
                    size += about.len();
                    entries.push(Entry { name, path: Some(path), size: about.len(), sum: None, changed: changed(&about) });
                }
                None => without.push(Left(last_of(&name).into(), format!("{} is a link to another folder.", last_of(&name)))),
            }
        }
    }
    (entries, without)
}

/// "Not sent: a, b, c and 4 more."
fn why_not(left: &[Left]) -> String {
    if let [Left(_, why)] = left {
        return why.clone();
    }
    let names: Vec<&str> = left.iter().take(3).map(|Left(name, _)| name.as_str()).collect();
    let more = if left.len() > 3 { format!(" and {} more", left.len() - 3) } else { String::new() };
    format!("Not sent: {}{more}.", names.join(", "))
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
    name.unwrap_or_else(|| path.to_string_lossy().replace(|letter: char| !letter.is_alphanumeric(), "")) // a whole drive
}

/// What to call them all, before any was sent.
pub fn names_of(paths: &[PathBuf]) -> String {
    match paths {
        [] => "What you copied".into(),
        [path] => name_of(path),
        _ => format!("{} files", paths.len()),
    }
}

/// One that can't be sent doesn't keep the others back.
pub fn files(port: u16, paths: &[PathBuf]) -> Told {
    let (mut sent, mut left, mut for_whom) = (Vec::new(), Vec::new(), String::new());
    for path in paths {
        let name = name_of(path);
        match if path.is_dir() { folder(port, path, &name) } else { file(port, path, &name) } {
            Ok(Sent { name, to, without }) => {
                sent.push(name);
                left.extend(without);
                for_whom = to.map(|phone| format!(", for {phone}")).unwrap_or_default();
            }
            Err(Left(_, why)) if why == NOT_RUNNING => return Err(why),
            Err(why) => left.push(why),
        }
    }
    let what = match &sent[..] {
        [] if left.len() > 1 => return Err(format!("{} {}", why_not(&left), left[0].1)),
        [] => return Err(why_not(&left)),
        [name] => name.clone(),
        _ => format!("{} files", sent.len()),
    };
    Ok(if left.is_empty() { what + &for_whom } else { format!("{what}{for_whom}. {}", why_not(&left)) })
}

/// Files, text or a picture, whichever is on the clipboard. `space` is a folder for the picture on its way.
pub fn copied(port: u16, space: &Path) -> Told {
    match clipboard::get().map_err(|error| error.message())? {
        Copied::Files(paths) => files(port, &paths),
        Copied::Text(text) => {
            let to = post(port, "send/text", text.len() as u64, text.as_bytes())?;
            let start: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
            Ok(start + &to.map(|phone| format!("\nFor {phone}")).unwrap_or_default())
        }
        Copied::Picture(bitmap) => {
            let id = host::random_id().map_err(|error| error.to_string())?;
            let (from, to) = (space.join(format!("{id}.bmp")), space.join(format!("{id}.png")));
            let [year, month, day, hour, minute, second] = host::local_time();
            let name = format!("Copied {year:04}-{month:02}-{day:02} {hour:02}.{minute:02}.{second:02}.png");
            let made = std::fs::write(&from, bitmap).map_err(|error| error.to_string());
            let made = made.and_then(|()| picture::bmp_to_png(&from, &to).map_err(|error| error.message()));
            let sent = made.and_then(|()| file(port, &to, &name).map_err(|Left(_, why)| why));
            let _ = (std::fs::remove_file(from), std::fs::remove_file(to));
            sent.map(|Sent { to, .. }| "The picture you copied".to_string() + &to.map(|phone| format!(", for {phone}")).unwrap_or_default())
        }
        Copied::Nothing => Err("Copy text, a picture or files first.".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// Takes what is sent like the laptop does. Returns the names of the files, once all are there.
    fn laptop(answer: &'static str, count: usize) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let door = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = door.local_addr().unwrap().port();
        let taking = std::thread::spawn(move || {
            let take = |line: std::io::Result<TcpStream>| {
                let (mut line, mut head) = (line.unwrap(), Vec::new());
                while !head.ends_with(b"\r\n\r\n") {
                    let mut letter = [0];
                    line.read_exact(&mut letter).unwrap();
                    head.push(letter[0]);
                }
                let head = String::from_utf8(head).unwrap();
                let size: usize = head.split("Content-Length: ").nth(1).unwrap().split('\r').next().unwrap().parse().unwrap();
                line.read_exact(&mut vec![0; size]).unwrap();
                write!(line, "HTTP/1.1 200 OK\r\n\r\n{answer}").unwrap();
                let name = head.split(' ').nth(1).unwrap().rsplit('/').next().unwrap();
                percent_encoding::percent_decode_str(name).decode_utf8().unwrap().into_owned()
            };
            door.incoming().take(count).map(take).collect()
        });
        (port, taking)
    }

    #[test]
    fn it_says_what_was_sent_and_what_was_not() {
        let place = std::env::temp_dir().join(format!("phonedrop-send-{}", std::process::id()));
        std::fs::create_dir_all(place.join("Trip/empty")).unwrap();
        for name in ["a.txt", "b.txt", "Trip/c.txt"] {
            std::fs::write(place.join(name), name).unwrap();
        }
        let of = |names: &[&str]| names.iter().map(|name| place.join(name)).collect::<Vec<_>>();
        let told = |answer, count, names: &[&str]| {
            let (port, taking) = laptop(answer, count);
            (files(port, &of(names)).unwrap(), taking.join().unwrap())
        };
        assert_eq!(told("ok", 1, &["a.txt"]), ("a.txt".into(), vec!["a.txt".into()]));
        assert_eq!(told("for Mum", 2, &["a.txt", "Trip"]), ("2 files, for Mum".into(), vec!["a.txt".into(), "Trip.zip".into()]));
        assert_eq!(told("ok", 2, &["gone", "a.txt", "b.txt"]).0, "2 files. gone can't be read: it isn't there any more.");
        assert_eq!(told("ok", 1, &["1", "2", "a.txt", "3", "4", "5"]).0, "a.txt. Not sent: 1, 2, 3 and 2 more.");

        let (port, _) = laptop("ok", 0);
        assert_eq!(files(port, &of(&["gone"])).unwrap_err(), "gone can't be read: it isn't there any more.");
        assert_eq!(files(port, &of(&["1", "2"])).unwrap_err(), "Not sent: 1, 2. 1 can't be read: it isn't there any more.");
        let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        assert_eq!(files(nobody, &of(&["a.txt", "b.txt"])).unwrap_err(), NOT_RUNNING);
        std::fs::remove_dir_all(place).unwrap();
        assert_eq!((name_of(Path::new("D:\\")), name_of(Path::new("C:\\a b\\c.d"))), ("D".into(), "c.d".into()));
    }
}
