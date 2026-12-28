//! Starting, staying on and quitting, and a few things only Windows knows.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use tray_icon::{Icon, TrayIconBuilder};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, GetLastError, HANDLE, LPARAM, WPARAM};
use windows::Win32::Globalization::{NormalizationC, NormalizeString};
use windows::Win32::NetworkManagement::IpHelper::{MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW, NotifyUnicastIpAddressChange};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, GUID, HSTRING, w};

use crate::firewall;

/// The firewall can only be changed by a copy of this program with administrator rights, which
/// firewall::ask starts. Returns that copy's exit code.
pub fn errand(arguments: &[String], port: u16) -> Option<i32> {
    let allow = arguments.iter().any(|argument| argument == "--allow-phones");
    if !allow && !arguments.iter().any(|argument| argument == "--forget-phones") {
        return None;
    }
    prepare_thread();
    let done = if allow { firewall::add_rule(port) } else { firewall::remove_rule() };
    Some(done.is_err() as i32)
}

/// For threads that use Windows' COM interfaces.
pub fn prepare_thread() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

static MAIN_THREAD: OnceLock<u32> = OnceLock::new();

/// Call first in the long-running part.
pub fn prepare() {
    MAIN_THREAD.get_or_init(|| unsafe { GetCurrentThreadId() });
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn message(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Phone Drop"), MB_OK | MB_ICONINFORMATION) };
}

/// The name phones find this computer by.
pub fn name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "this computer".into())
}

// --------------------------------------------------------------- one at a time

/// Proof that this is the only copy.
pub struct OnlyOne {
    show_name: HSTRING,
}

/// None if it is already running. That one then shows its page, if `show`.
pub fn only_one(port: u16, show: bool) -> Option<OnlyOne> {
    let show_name = HSTRING::from(format!("Local\\PhoneDropShow{port}"));
    let only_one = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\PhoneDrop{port}"))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if show && let Ok(show) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &show_name) } {
            let _ = unsafe { SetEvent(show) };
        }
        return None;
    }
    std::mem::forget(only_one);
    Some(OnlyOne { show_name })
}

impl OnlyOne {
    /// Calls `open` whenever the person starts the app again.
    pub fn when_opened_again(self, open: impl Fn() + Send + 'static) {
        let Ok(show) = (unsafe { CreateEventW(None, false, false, &self.show_name) }) else { return };
        let show = show.0 as usize;
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(show as _), INFINITE) }.0 == 0 {
                open();
            }
        });
    }
}

// ------------------------------------------------------------ staying on, quitting

/// Can be called from any thread. Ends `run_until_quit`.
pub fn quit() {
    if let Some(&thread) = MAIN_THREAD.get() {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Keys that work in every program, for as long as this thread lives. Returns their name. The second
/// is for when another program has the first. Costs nothing until they are pressed.
pub fn take_keys() -> Option<&'static str> {
    let keys = [(MOD_WIN | MOD_ALT, "Win + Alt + P"), (MOD_CONTROL | MOD_ALT | MOD_SHIFT, "Ctrl + Alt + Shift + P")];
    let free = |keys| unsafe { RegisterHotKey(None, 1, keys | MOD_NOREPEAT, VK_P.0 as u32) }.is_ok();
    keys.into_iter().find(|(keys, _)| free(*keys)).map(|(_, name)| name)
}

pub fn run_until_quit(pressed: impl Fn()) {
    unsafe {
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_HOTKEY {
                pressed();
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// The icon next to the clock. A click opens the page and a right-click the menu.
pub fn tray_icon() -> TrayIconBuilder {
    let picture = std::io::Cursor::new(include_bytes!("../assets/icon_32.png"));
    let mut reader = png::Decoder::new(picture).read_info().expect("bad embedded icon");
    let mut pixels = vec![0; reader.output_buffer_size().expect("bad embedded icon")];
    reader.next_frame(&mut pixels).expect("bad embedded icon");
    let icon = Icon::from_rgba(pixels, 32, 32).expect("bad embedded icon");
    TrayIconBuilder::new().with_icon(icon).with_menu_on_left_click(false)
}

// ------------------------------------------------------------------------- updates

/// Puts another version in the place of this one and starts it. If that fails, this one stays.
pub fn change_to(new: &[u8], arguments: &[String]) -> std::io::Result<()> {
    let program = std::env::current_exe()?;
    let (coming, old) = (program.with_extension("new"), program.with_extension("old"));
    if let Err(error) = std::fs::write(&coming, new) {
        let _ = std::fs::remove_file(&coming);
        return Err(error);
    }
    let _ = std::fs::remove_file(&old);
    // Windows doesn't let anyone overwrite a program that is running, but it can be renamed.
    std::fs::rename(&program, &old)?;
    let after = ["--after".to_string(), std::process::id().to_string()];
    let started = std::fs::rename(&coming, &program).and_then(|()| Command::new(&program).args(arguments).args(after).spawn());
    if let Err(error) = started {
        let _ = std::fs::remove_file(&program);
        std::fs::rename(&old, &program)?;
        return Err(error);
    }
    Ok(())
}

/// Waits until the version before this one has quit.
pub fn wait_for_end(process: u32) {
    if let Ok(process) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process) } {
        unsafe { WaitForSingleObject(process, 15_000) };
        let _ = unsafe { CloseHandle(process) };
    }
}

/// Removes the version before this one.
pub fn clean_up() {
    let _ = std::fs::remove_file(std::env::current_exe().unwrap_or_default().with_extension("old"));
}

// ------------------------------------------------------------------- opening things

/// Opens a page or folder the way a double-click would.
pub fn open(what: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(what), None, None, SW_SHOWNORMAL) };
}

/// Opens the folder with these files selected. They are all in the same one.
pub fn show_in_folder(files: &[PathBuf]) -> windows::core::Result<()> {
    let place = |path: &Path| {
        let mut place = std::ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut place, 0, None) }.map(|()| place)
    };
    let folder = place(files.first().and_then(|file| file.parent()).ok_or_else(Error::empty)?)?;
    // Those that are still there.
    let files: Vec<_> = files.iter().filter_map(|file| place(file).ok()).collect();
    unsafe {
        let inside: Vec<_> = files.iter().map(|file| ILFindLastID(*file).cast_const()).collect();
        let shown = SHOpenFolderAndSelectItems(folder, Some(&inside), 0);
        files.into_iter().chain([folder]).for_each(|place| CoTaskMemFree(Some(place as _)));
        shown
    }
}

/// Windows' own window to choose a folder. None if the person changed their mind.
pub fn pick_folder(now: &Path) -> Result<Option<PathBuf>, String> {
    static OPEN: Mutex<()> = Mutex::new(());
    let _only_one = OPEN.try_lock().map_err(|_| "The window to choose a folder is already open.")?;
    prepare_thread();
    let ask = || unsafe {
        let window: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        window.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        window.SetTitle(w!("Where should files from your phone go?"))?;
        if let Ok(place) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(now.as_os_str()), None) {
            window.SetFolder(&place)?;
        }
        // The browser is in front, so without an owner that stays on top it would open behind it.
        let style = (WS_EX_TOPMOST | WS_EX_TOOLWINDOW, WS_POPUP);
        let owner = CreateWindowExW(style.0, w!("STATIC"), None, style.1, 0, 0, 0, 0, None, None, None, None)?;
        let _ = SetForegroundWindow(owner);
        let chosen = window.Show(Some(owner)).and_then(|()| window.GetResult());
        let _ = DestroyWindow(owner);
        let path = chosen?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as _));
        windows::core::Result::Ok(PathBuf::from(text.unwrap_or_default()))
    };
    match ask() {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
        Err(error) => Err(error.message()),
    }
}

// ------------------------------------------------------------------ odds and ends

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        text.map(PathBuf::from)
    }
}

/// Also right if the person moved it to another drive.
pub fn downloads() -> PathBuf {
    known_folder(&FOLDERID_Downloads).unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join("Downloads"))
}

/// The person's own Start menu and "Send to" menu.
pub fn menus() -> Vec<PathBuf> {
    [&FOLDERID_Programs, &FOLDERID_SendTo].into_iter().filter_map(known_folder).collect()
}

/// Where the list, the key and the log are.
pub fn data() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData).unwrap_or_else(std::env::temp_dir).join("PhoneDrop")
}

pub fn free_space(folder: &Path) -> u64 {
    let mut free = 0;
    // If Windows won't say, writing will tell.
    match unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder.as_os_str()), Some(&mut free), None, None) } {
        Ok(()) => free,
        Err(_) => u64::MAX,
    }
}

pub fn fill_random(bytes: &mut [u8]) -> std::io::Result<()> {
    Ok(unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?)
}

pub fn random_id() -> std::io::Result<String> {
    let mut bytes = [0u8; 8];
    fill_random(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Macs and iPhones may write "é" as an e and an accent, which looks wrong in some programs here.
pub fn composed(text: &str) -> String {
    let letters: Vec<u16> = text.encode_utf16().collect();
    // Never longer than this, and 0 if there is something in it that isn't text.
    let mut new = vec![0; letters.len() * 3];
    let length = if letters.is_empty() { 0 } else { unsafe { NormalizeString(NormalizationC, &letters, Some(&mut new)) } };
    if length > 0 { String::from_utf16_lossy(&new[..length as usize]) } else { text.into() }
}

/// Seconds since 1970.
pub fn now() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// Year, month, day, hour, minute and second.
pub fn local_time() -> [u16; 6] {
    let now = unsafe { GetLocalTime() };
    [now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond]
}

static MOVED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Calls `moved` whenever this computer gets or loses an address. Costs nothing in between.
pub fn when_network_changes(moved: impl Fn() + Send + Sync + 'static) {
    unsafe extern "system" fn changed(_: *const core::ffi::c_void, _: *const MIB_UNICASTIPADDRESS_ROW, _: MIB_NOTIFICATION_TYPE) {
        if let Some(moved) = MOVED.get() {
            moved();
        }
    }
    if MOVED.set(Box::new(moved)).is_ok() {
        let mut handle = HANDLE::default();
        let _ = unsafe { NotifyUnicastIpAddressChange(AF_INET, Some(changed), None, 0, &mut handle) };
    }
}
