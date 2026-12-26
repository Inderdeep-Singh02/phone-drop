//! Sending to the phone from anywhere on this computer: the files Explorer's "Send to" starts the
//! program with, and what was copied. Both reach the running program the way its own page does, so
//! nobody can make it read a file that they couldn't read themselves.

use std::fs::File;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

use crate::clipboard::{self, Copied};
use crate::{host, picture};

/// What to tell the person: a few words on what is ready, or why it isn't.
pub type Told = Result<String, String>;

fn post(port: u16, to: &str, size: u64, body: impl Read) -> Result<(), String> {
    let line = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    let mut line = line.map_err(|_| "Phone Drop is not running.")?;
    let _ = line.set_read_timeout(Some(Duration::from_secs(120)));
    let head = format!(
        "POST /api/{to} HTTP/1.1\r\nHost: localhost:{port}\r\nX-Phone-Drop: 1\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
    );
    // If it stops listening halfway, its answer says why.
    let sent = line.write_all(head.as_bytes()).and_then(|()| std::io::copy(&mut body.take(size), &mut line));
    let mut answer = Vec::new();
    let _ = line.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    let (head, why) = answer.split_once("\r\n\r\n").unwrap_or_default();
    match head.split(' ').nth(1) {
        Some("200") => Ok(()),
        Some(_) if !why.is_empty() => Err(why.into()),
        _ => Err(sent.err().map_or("Phone Drop didn't answer.".into(), |error| error.to_string())),
    }
}

fn file(port: u16, path: &Path, name: &str) -> Result<(), String> {
    if path.is_dir() {
        return Err(format!("{name} is a folder. Compress it to a ZIP file first."));
    }
    let unreadable = |error: std::io::Error| format!("{name} can't be read: {error}");
    let from = File::open(path).map_err(unreadable)?;
    let size = from.metadata().map_err(unreadable)?.len();
    post(port, &format!("send/file/{}", utf8_percent_encode(name, NON_ALPHANUMERIC)), size, from)
}

pub fn files(port: u16, paths: &[PathBuf]) -> Told {
    let mut names = Vec::new();
    for path in paths {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        file(port, path, &name)?;
        names.push(name);
    }
    Ok(if let [name] = &names[..] { name.clone() } else { format!("{} files", names.len()) })
}

/// Files, text or a picture, whichever is on the clipboard. `space` is a folder for the picture on its way.
pub fn copied(port: u16, space: &Path) -> Told {
    match clipboard::get().map_err(|error| error.message())? {
        Copied::Files(paths) => files(port, &paths),
        Copied::Text(text) => {
            post(port, "send/text", text.len() as u64, text.as_bytes())?;
            let start: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
            Ok(start)
        }
        Copied::Picture(bitmap) => {
            let id = host::random_id().map_err(|error| error.to_string())?;
            let (from, to) = (space.join(format!("{id}.bmp")), space.join(format!("{id}.png")));
            let [year, month, day, hour, minute, second] = host::local_time();
            let name = format!("Copied {year:04}-{month:02}-{day:02} {hour:02}.{minute:02}.{second:02}.png");
            let made = std::fs::write(&from, bitmap).map_err(|error| error.to_string());
            let made = made.and_then(|()| picture::bmp_to_png(&from, &to).map_err(|error| error.message()));
            let sent = made.and_then(|()| file(port, &to, &name));
            let _ = (std::fs::remove_file(from), std::fs::remove_file(to));
            sent.map(|()| "The picture you copied".into())
        }
        Copied::Nothing => Err("Copy text, a picture or files first.".into()),
    }
}
