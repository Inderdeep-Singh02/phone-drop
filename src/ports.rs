//! The port that phones and this computer's browser reach us by.
//!
//! Phones only know the one they were linked with. So once there is a phone, theirs changes only when the
//! person wants it to. The page can move by itself, because whoever opens it looks up here where it is.

use std::ffi::c_void;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::*;

/// The one it has unless something is in the way.
pub const USUAL: u16 = 8765;
/// Windows gives ports from here on to whoever asks, and keeps blocks of them for Hyper-V and WSL.
const HANDED_OUT: u16 = 49152;
const IN_USE: i32 = 10048;
const NOT_ALLOWED: i32 = 10013;

/// Why a port can't be used.
#[derive(Clone, Debug, PartialEq)]
pub enum Taken {
    /// By this program, as far as Windows says.
    By(Option<String>),
    /// By the Phone Drop of somebody else who is signed in.
    OtherPerson,
    /// Reserved for Hyper-V, WSL or Docker.
    Windows,
}

pub struct Ports {
    data: PathBuf,
    /// What it would be without the files.
    usual: u16,
}

impl Ports {
    pub fn new(data: &Path, usual: u16) -> Self {
        Self { data: data.into(), usual }
    }

    /// Each file holds two numbers: the usual port and the one used instead.
    fn read(&self, file: &str) -> Option<u16> {
        let text = std::fs::read_to_string(self.data.join(file)).ok()?;
        let (usual, instead) = text.trim().split_once(' ')?;
        if usual.parse() == Ok(self.usual) { instead.parse().ok() } else { None }
    }

    fn write(&self, file: &str, instead: Option<u16>) -> std::io::Result<()> {
        let path = self.data.join(file);
        match instead {
            Some(port) => std::fs::write(path, format!("{} {port}", self.usual)),
            None if path.exists() => std::fs::remove_file(path),
            None => Ok(()),
        }
    }

    pub fn for_phones(&self) -> u16 {
        self.read("port.txt").unwrap_or(self.usual)
    }

    pub fn set_for_phones(&self, port: u16) -> std::io::Result<()> {
        self.write("port.txt", (port != self.usual).then_some(port))
    }

    /// Where the copy that is running has its page.
    pub fn of_page(&self) -> u16 {
        self.read("page-port.txt").unwrap_or_else(|| self.for_phones())
    }

    pub fn set_of_page(&self, port: u16) -> std::io::Result<()> {
        self.write("page-port.txt", (port != self.for_phones()).then_some(port))
    }

    /// While the page stays where it is. In this order, whoever looks it up in between still finds the page.
    pub fn move_phones(&self, port: u16, page: u16) -> std::io::Result<()> {
        self.write("page-port.txt", Some(page))?;
        self.set_for_phones(port)?;
        self.set_of_page(page)
    }

    pub fn page(&self) -> String {
        // Not "localhost": another program can sit on ::1, which browsers try first for that name.
        format!("http://127.0.0.1:{}", self.of_page())
    }

    /// One that is free now and probably stays so.
    pub fn another(&self) -> Option<u16> {
        // Far away first, because what Windows reserves comes in blocks.
        let from = if self.usual < 19_000 { self.usual } else { USUAL };
        let far = [20_000, 30_000, 10_000].into_iter().chain(1..200).map(|more| from + more);
        far.filter(|port| *port < HANDED_OUT).find(|&port| listeners(port).is_empty() && for_page(port).is_ok())
    }
}

/// Opens the port for this computer only.
pub fn for_page(port: u16) -> std::io::Result<TcpListener> {
    let mut tries = 0;
    loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            // Whoever had it is just closing.
            Err(error) if error.raw_os_error() == Some(IN_USE) && tries < 5 && listeners(port).is_empty() => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            other => return other,
        }
    }
}

/// None if this error is about something else than the port, and may be over in a moment.
pub fn why(port: u16, error: &std::io::Error) -> Option<Taken> {
    let code = error.raw_os_error().filter(|code| [IN_USE, NOT_ALLOWED].contains(code))?;
    // The page may have it, on another address.
    let other = listeners(port).into_iter().find(|listener| listener.process != std::process::id());
    Some(match other {
        Some(listener) if listener.is_phone_drop() => Taken::OtherPerson,
        Some(listener) => Taken::By(match name_of(listener.process) {
            Some(name) if ["System", "svchost"].contains(&&*name) => Some("A part of Windows".into()),
            name => name,
        }),
        None if code == NOT_ALLOWED => Taken::Windows,
        None => Taken::By(None),
    })
}

/// Whether a Phone Drop lets phones in on this port, also one that somebody else started.
pub fn has_phone_drop(port: u16) -> bool {
    listeners(port).iter().any(|listener| !listener.only_here && listener.is_phone_drop())
}

struct Listener {
    process: u32,
    /// Only this computer can reach it.
    only_here: bool,
}

impl Listener {
    fn is_phone_drop(&self) -> bool {
        let program = std::env::current_exe().unwrap_or_default();
        let program = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        name_of(self.process).is_some_and(|name| name.eq_ignore_ascii_case(&program))
    }
}

/// Everything that listens on this port, whichever address it does that on.
fn listeners(port: u16) -> Vec<Listener> {
    let mut found = Vec::new();
    // How long a line of each table is, and where in it the address, the port and the process are.
    for (family, line, address, at, process) in [(AF_INET, 6, 1, 2, 5), (AF_INET6, 14, 3, 5, 13)] {
        for listener in table(family.0 as u32).get(1..).unwrap_or_default().chunks_exact(line) {
            if u16::from_be(listener[at] as u16) == port {
                let only_here =
                    if line == 6 { listener[address].to_ne_bytes()[0] == 127 } else { listener[address].to_be() == 1 };
                found.push(Listener { process: listener[process], only_here });
            }
        }
    }
    found
}

/// How many lines there are, and then the lines.
fn table(family: u32) -> Vec<u32> {
    let mut size = 16 << 10;
    for _ in 0..4 {
        let mut table = vec![0u32; (size as usize).div_ceil(4)];
        let place = table.as_mut_ptr() as *mut c_void;
        match unsafe { GetExtendedTcpTable(Some(place), &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) } {
            0 => {
                let (lines, line) = (table[0] as usize, if family == AF_INET.0 as u32 { 6 } else { 14 });
                table.truncate(1 + lines * line);
                return table;
            }
            122 => continue, // needs more room, and `size` now says how much
            _ => break,
        }
    }
    Vec::new()
}

/// The name of a program, as people know it from the Task Manager. This way it works for everybody's.
fn name_of(process: u32) -> Option<String> {
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(all, &mut entry).is_ok();
        while more && entry.th32ProcessID != process {
            more = Process32NextW(all, &mut entry).is_ok();
        }
        let _ = CloseHandle(all);
        let end = entry.szExeFile.iter().position(|letter| *letter == 0).unwrap_or(0);
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        if more && !name.is_empty() { Some(name.into()) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_remembered_and_moved() {
        let data = std::env::temp_dir().join(format!("phone_drop_{}", crate::host::random_id().unwrap()));
        std::fs::create_dir(&data).unwrap();
        // Any will do, so that these tests don't meet each other.
        let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let error = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap_err();
        assert_eq!(
            listeners(port).iter().map(|one| (one.process, one.only_here)).collect::<Vec<_>>(),
            [(std::process::id(), true)]
        );
        assert_eq!(why(port, &error), Some(Taken::By(None)), "not somebody else");
        assert!(!has_phone_drop(port), "phones can't get to it there");
        assert_eq!(why(port, &std::io::Error::from_raw_os_error(10049)), None, "the address is gone");

        let ports = Ports::new(&data, USUAL);
        assert_eq!((ports.for_phones(), ports.of_page()), (USUAL, USUAL));
        ports.set_of_page(5000).unwrap();
        assert_eq!((ports.for_phones(), ports.page()), (USUAL, "http://127.0.0.1:5000".into()));
        ports.move_phones(6000, 5000).unwrap();
        assert_eq!((ports.for_phones(), ports.of_page()), (6000, 5000));
        ports.set_of_page(6000).unwrap();
        assert_eq!((ports.for_phones(), ports.of_page()), (6000, 6000));
        assert_eq!(Ports::new(&data, 7000).for_phones(), 7000, "it was instead of another one");
        ports.set_for_phones(USUAL).unwrap();
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0, "nothing to remember");

        let another = ports.another().unwrap();
        assert!(another != USUAL && another < HANDED_OUT && for_page(another).is_ok());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn programs_have_names() {
        let own = std::env::current_exe().unwrap();
        assert_eq!(name_of(std::process::id()).as_deref(), own.file_stem().and_then(|name| name.to_str()));
        assert_eq!(name_of(u32::MAX), None);
    }
}
