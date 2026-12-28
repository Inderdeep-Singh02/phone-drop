//! Puts text, pictures and files on the Windows clipboard, and gets them from there.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Error, Result};

use crate::picture;

const DIB: u32 = 8;
const UNICODE_TEXT: u32 = 13;
const FILES: u32 = 15;

/// The clipboard, ours until this is dropped.
struct Held;

impl Held {
    fn take() -> Result<Self> {
        // Another program may be holding it for a moment.
        let mut tries = 0;
        while let Err(error) = unsafe { OpenClipboard(None) } {
            tries += 1;
            if tries == 20 {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Self)
    }

    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
            let from = GlobalLock(memory) as *const u8;
            if from.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(from, GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        }
    }

    fn files(&self) -> Option<Vec<PathBuf>> {
        unsafe {
            let list = HDROP(GetClipboardData(FILES).ok()?.0);
            let path = |number| {
                let mut path = vec![0; DragQueryFileW(list, number, None) as usize + 1];
                let length = DragQueryFileW(list, number, Some(&mut path)) as usize;
                PathBuf::from(OsString::from_wide(&path[..length]))
            };
            Some((0..DragQueryFileW(list, u32::MAX, None)).map(path).collect())
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub enum Copied {
    Files(Vec<PathBuf>),
    Text(String),
    /// As a BMP file.
    Picture(Vec<u8>),
    Nothing,
}

pub fn get() -> Result<Copied> {
    let held = Held::take()?;
    if let Some(files) = held.files().filter(|files| !files.is_empty()) {
        return Ok(Copied::Files(files));
    }
    // Before the picture: spreadsheets copy both, and mean the text.
    if let Some(bytes) = held.bytes(UNICODE_TEXT) {
        let letters: Vec<u16> = bytes.chunks_exact(2).map(|two| u16::from_le_bytes([two[0], two[1]])).take_while(|&letter| letter != 0).collect();
        let text = String::from_utf16_lossy(&letters).replace("\r\n", "\n");
        if !text.trim().is_empty() {
            return Ok(Copied::Text(text));
        }
    }
    Ok(held.bytes(DIB).and_then(as_bmp).map_or(Copied::Nothing, Copied::Picture))
}

/// The clipboard leaves out the start of the file, which says where the colours begin.
fn as_bmp(dib: Vec<u8>) -> Option<Vec<u8>> {
    let number = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    let (head, bits, packing, used) = (number(0)?, number(12)? >> 16, number(16)?, number(32)?);
    let masks = match packing {
        3 if head == 40 => 12,
        6 if head == 40 => 16,
        _ => 0,
    };
    let palette = if used == 0 && bits <= 8 { 1 << bits } else { used };
    let start = palette.checked_mul(4)?.checked_add(14 + masks)?.checked_add(head)?;
    let mut file = b"BM".to_vec();
    file.extend((14 + dib.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend(start.to_le_bytes());
    file.extend(dib);
    Some(file)
}

/// Replaces what is on the clipboard with {format: bytes}.
fn set(formats: &[(u32, Vec<u8>)]) -> Result<()> {
    let _held = Held::take()?;
    unsafe {
        EmptyClipboard()?;
        for (format, bytes) in formats {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let to = GlobalLock(memory) as *mut u8;
            if to.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            let _ = GlobalUnlock(memory);
            if let Err(error) = SetClipboardData(*format, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory)); // it is only Windows' once that worked
                return Err(error);
            }
        }
        Ok(())
    }
}

pub fn set_text(text: &str) -> Result<()> {
    set(&[as_unicode(text)])
}

fn as_unicode(text: &str) -> (u32, Vec<u8>) {
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    (UNICODE_TEXT, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
}

/// Files paste into Explorer and chat apps; a single picture also pastes as a picture, and `text` as text.
pub fn set_files(paths: &[PathBuf], text: Option<&str>) -> Result<()> {
    let mut list = Vec::new();
    list.extend(20u32.to_le_bytes()); // where the names start
    list.extend([0; 12]);
    list.extend(1u32.to_le_bytes()); // the names are UTF-16
    for path in paths {
        list.extend(path.to_string_lossy().encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    list.extend([0, 0]);
    let mut formats = vec![(FILES, list)];
    formats.extend(text.map(as_unicode));
    if let [path] = paths
        && picture::is_shown(path)
        && let Ok(bitmap) = picture::as_dib(path)
    {
        formats.push((DIB, bitmap));
    }
    set(&formats)
}
