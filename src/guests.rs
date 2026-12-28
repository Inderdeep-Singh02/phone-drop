//! Who may come in, how, and for how long. Everybody on an approved network can connect, also without being
//! linked, and somebody else may be signed in on this computer.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::map_request;
use axum::serve::Listener;
use axum::{Extension, Router};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{STATUS_INFO_LENGTH_MISMATCH, STATUS_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

use crate::encryption::Encryption;
use crate::server::{Caller, Line};

/// Connections at a time from one address. A browser uses six, and the Shortcut one.
const EACH: usize = 32;
const TOGETHER: usize = 128;
/// How long a connection may do nothing, or take to say what it wants. What it sends or gets then takes as
/// long as it takes.
const PATIENCE: Duration = Duration::from_secs(60);
/// Everything encrypted starts with this byte, and no request does.
const ENCRYPTS: u8 = 0x16;

pub async fn serve<L: Listener<Io = Line, Addr = SocketAddr>>(mut door: L, side: Router, encryption: Option<Arc<Encryption>>) {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(PATIENCE);
    let port = door.local_addr().map_or(0, |here| here.port());
    let seats = Arc::new(Seats::default());
    loop {
        let (mut line, from) = door.accept().await;
        // Others on this computer share a few places of their own, so that they can't take this person's.
        let welcome = is_this_person(from, port);
        let Some(seat) = seats.take(if welcome { from.ip() } else { Ipv4Addr::UNSPECIFIED.into() }) else { continue };
        let side = if welcome { side.clone() } else { not_theirs() };
        let side = side.layer(Extension(ConnectInfo(Caller(from.ip()))));
        let (http, accept) = (http.clone(), encryption.as_ref().and_then(|encryption| encryption.accept()));
        tokio::spawn(async move {
            let _seat = seat;
            let Some(accept) = accept else { return talk(http, line, side, false).await };
            // Both kinds come in at the same port.
            match timeout(PATIENCE, line.first_byte()).await {
                Ok(Some(ENCRYPTS)) => {
                    if let Ok(Ok(line)) = timeout(PATIENCE, accept.accept(line)).await {
                        talk(http, line, side, true).await;
                    }
                }
                Ok(_) => talk(http, line, side, false).await,
                Err(_) => {} // it says nothing
            }
        });
    }
}

async fn talk(http: http1::Builder, line: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, side: Router, encrypted: bool) {
    let mark = move |mut request: Request| async move {
        request.headers_mut().remove(ENCRYPTED); // nobody can claim it
        if encrypted {
            request.headers_mut().insert(ENCRYPTED, HeaderValue::from_static("yes"));
        }
        request
    };
    let _ = http.serve_connection(TokioIo::new(line), TowerToHyperService::new(side.layer(map_request(mark)))).await;
}

const ENCRYPTED: HeaderName = HeaderName::from_static("x-phone-drop-encrypted");

/// Whether this request came in over an encrypted connection.
pub fn is_encrypted(headers: &HeaderMap) -> bool {
    headers.contains_key(ENCRYPTED)
}

fn not_theirs() -> Router {
    let why = "This Phone Drop belongs to somebody else who is signed in on this computer.";
    Router::new().fallback(async move || (StatusCode::FORBIDDEN, why))
}

// ---------------------------------------------------------------- how many at a time

#[derive(Default)]
struct Seats(Mutex<HashMap<IpAddr, usize>>);

struct Seat {
    seats: Arc<Seats>,
    address: IpAddr,
}

impl Seats {
    fn take(self: &Arc<Self>, address: IpAddr) -> Option<Seat> {
        let mut taken = self.0.lock().unwrap();
        let from_there = taken.get(&address).copied().unwrap_or(0);
        if from_there >= EACH || taken.values().sum::<usize>() >= TOGETHER {
            return None;
        }
        taken.insert(address, from_there + 1);
        Some(Seat { seats: self.clone(), address })
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut taken = self.seats.0.lock().unwrap();
        if let Some(count) = taken.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                taken.remove(&self.address);
            }
        }
    }
}

// --------------------------------------------------------- other people on this computer

/// Windows lets everybody who is signed in here connect to this program, but its page shows what one person
/// sent. Phones come from elsewhere and have a key of their own.
fn is_this_person(from: SocketAddr, port: u16) -> bool {
    !from.ip().is_loopback() || program_behind(from, port).is_some_and(|process| is_ours(process, std::process::id()))
}

/// The program at the other end of a connection from this computer.
fn program_behind(from: SocketAddr, port: u16) -> Option<u32> {
    let IpAddr::V4(address) = from.ip() else { return None };
    let mut size = 32 << 10;
    for _ in 0..4 {
        let mut room = vec![0u32; (size as usize).div_ceil(4)];
        let table = room.as_mut_ptr();
        match unsafe { GetExtendedTcpTable(Some(table as _), &mut size, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) } {
            0 => {
                let table = table as *const MIB_TCPTABLE_OWNER_PID;
                let rows = unsafe { std::slice::from_raw_parts((&raw const (*table).table).cast::<MIB_TCPROW_OWNER_PID>(), (*table).dwNumEntries as usize) };
                let in_order = |port: u32| u16::from_be(port as u16);
                let theirs = |row: &&MIB_TCPROW_OWNER_PID| {
                    Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()) == address && in_order(row.dwLocalPort) == from.port() && in_order(row.dwRemotePort) == port
                };
                return rows.iter().find(theirs).map(|row| row.dwOwningPid).filter(|process| *process != 0); // 0: it has quit
            }
            122 => {} // needs more room, and `size` now says how much
            _ => return None,
        }
    }
    None
}

/// Whether both belong to the same person's desktop. Windows' own services count too: some virus scanners put
/// themselves between the browser and every page.
fn is_ours(process: u32, us: u32) -> bool {
    matches!((session_of(process), session_of(us)), (Some(theirs), Some(ours)) if theirs == ours || theirs == 0)
}

fn session_of(process: u32) -> Option<u32> {
    let mut session = 0;
    let known = unsafe { ProcessIdToSessionId(process, &mut session) }.is_ok();
    // For a service or somebody else's program that needs administrator rights, but Windows' list doesn't.
    if known { Some(session) } else { session_in_list(process) }
}

fn session_in_list(process: u32) -> Option<u32> {
    let mut size = 1 << 20;
    for _ in 0..4 {
        let mut room = vec![0u64; (size as usize).div_ceil(8)];
        match unsafe { NtQuerySystemInformation(SystemProcessInformation, room.as_mut_ptr() as _, size, &mut size) } {
            STATUS_SUCCESS => {
                let mut row = room.as_ptr().cast::<u8>();
                loop {
                    let one = unsafe { row.cast::<SYSTEM_PROCESS_INFORMATION>().read() };
                    if one.UniqueProcessId.0 as usize == process as usize {
                        return Some(one.SessionId);
                    }
                    if one.NextEntryOffset == 0 {
                        return None;
                    }
                    row = unsafe { row.add(one.NextEntryOffset as usize) };
                }
            }
            STATUS_INFO_LENGTH_MISMATCH => size += 64 << 10, // `size` says how much it was, and more may start
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_takes_all_the_room() {
        let seats = Arc::new(Seats::default());
        let address = |last| IpAddr::from([192, 168, 0, last]);
        let mut first: Vec<_> = (0..EACH).map(|_| seats.take(address(1)).unwrap()).collect();
        assert!(seats.take(address(1)).is_none());
        let others: Vec<_> = (0..TOGETHER - EACH).map(|at| seats.take(address(2 + (at / EACH) as u8)).unwrap()).collect();
        assert!(seats.take(address(9)).is_none(), "full");
        first.pop();
        assert!(seats.take(address(9)).is_some());
        drop((first, others));
        assert!(seats.0.lock().unwrap().is_empty());
    }

    #[test]
    fn programs_on_this_computer_are_told_apart() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let us = std::process::id();
        let line = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let from = line.local_addr().unwrap();
        assert_eq!(program_behind(from, port), Some(us));
        assert!(is_this_person(from, port) && !is_this_person(from, port ^ 1));
        assert!(is_this_person("192.168.0.2:50000".parse().unwrap(), port), "a phone");
        assert!(!is_ours(u32::MAX, us), "it has quit");
        assert_eq!(session_in_list(us), session_of(us));
        // Process 4 is Windows itself, in the session of the services.
        assert!(is_ours(us, us) && is_ours(4, us) && !is_ours(us, 4));
    }
}
