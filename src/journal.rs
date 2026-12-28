//! log.txt. Holds types and sizes, never the key or anything that was sent.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::host;

static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn open(data: &Path) {
    let path = data.join("log.txt");
    if std::fs::metadata(&path).is_ok_and(|file| file.len() > 1 << 20) {
        let _ = std::fs::rename(&path, data.join("log.old.txt"));
    }
    let _ = FILE.set(path);
    std::panic::set_hook(Box::new(|crash| log(format!("crashed: {crash}"))));
}

pub fn log(message: impl AsRef<str>) {
    let Some(path) = FILE.get() else { return };
    let [year, month, day, hour, minute, second] = host::local_time();
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        // One line each, whatever is in it.
        let message = message.as_ref().replace(char::is_control, " ");
        let _ = writeln!(file, "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}  {message}");
    }
}

/// How fast something large went, to tell a slow network from a slow program.
pub fn pace(what: &str, size: u64, took: Duration) {
    if size >= 10_000_000 {
        let (size, took) = (size as f64 / 1e6, took.as_secs_f64().max(0.001));
        log(format!("{what} {size:.0} MB in {took:.1} s, {:.0} MB/s", size / took));
    }
}
