//! Gets something small from the internet the way Windows does it, with its certificates and proxy.

use std::ffi::c_void;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() { Err(Error::from_thread()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Fails if it is larger than `most`.
pub fn get(address: &str, most: usize) -> std::result::Result<Vec<u8>, String> {
    let (status, data) = ask(address, most).map_err(|error| {
        crate::journal::log(format!("could not reach {address}: {error}"));
        "GitHub can't be reached. Is the laptop online?"
    })?;
    match status {
        200 if data.len() > most => Err("GitHub sent something else than expected.".into()),
        200 => Ok(data),
        _ => Err(format!("GitHub doesn't have it right now ({status}). Try again later.")),
    }
}

fn ask(address: &str, most: usize) -> Result<(u32, Vec<u8>)> {
    let (secure, rest) = address.strip_prefix("https://").map_or((false, address.trim_start_matches("http://")), |rest| (true, rest));
    let (place, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (name, port) = place.split_once(':').unwrap_or((place, ""));
    let port = port.parse().unwrap_or(if secure { 443 } else { 80 });
    let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("Phone Drop"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 20_000, 20_000, 30_000, 60_000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(name), port, 0))?;
        let path = HSTRING::from(format!("/{path}"));
        let request = Handle::new(WinHttpOpenRequest(connection.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        // It follows GitHub to where its files are, but never from https to http.
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut size, std::ptr::null_mut())?;
        let (mut data, mut part) = (Vec::new(), vec![0u8; 1 << 16]);
        while data.len() <= most {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut read)?;
            if read == 0 {
                break;
            }
            data.extend(&part[..read as usize]);
        }
        Ok((status, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the internet: cargo test -- --ignored
    #[test]
    #[ignore]
    fn github_sends_us_on_to_the_file() {
        let address = "https://github.com/Inderdeep-Singh02/phone-drop/raw/main/assets/icon_32.png";
        assert!(get(address, 100_000).unwrap().starts_with(b"\x89PNG"));
        assert!(get(address, 100).is_err());
        assert!(get("https://github.com/Inderdeep-Singh02/phone-drop/raw/main/nothing-here", 100_000).unwrap_err().contains("404"));
        assert!(get("https://nothing.invalid/", 100).unwrap_err().contains("online"));
    }
}
