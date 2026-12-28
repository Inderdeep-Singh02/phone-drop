//! Starting, staying on and quitting, and a few things only Windows knows.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use tray_icon::menu::Menu;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, FILETIME, GetLastError, HANDLE, HWND, LPARAM, LRESULT, SYSTEMTIME, WPARAM,
};
use windows::Win32::Globalization::{NormalizationC, NormalizeString};
use windows::Win32::NetworkManagement::IpHelper::{MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW, NotifyUnicastIpAddressChange};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW, GetLocalTime};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, GUID, HSTRING, PWSTR, w};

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

/// Libraries that are loaded later come from Windows' own folder too, never from the one the program is in:
/// that may be Downloads, where anything can land. The ones it starts with: see .cargo/config.toml.
pub fn trust_only_windows() {
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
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

/// The name phones find this computer by. %COMPUTERNAME% is another one: Windows cuts it to 15 letters.
pub fn name() -> String {
    static NAME: OnceLock<String> = OnceLock::new(); // changing it needs a restart
    let ask = || {
        let (mut name, mut length) = ([0u16; 256], 256);
        unsafe { GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(name.as_mut_ptr())), &mut length) }.ok()?;
        Some(String::from_utf16_lossy(&name[..length as usize])).filter(|name| !name.is_empty())
    };
    NAME.get_or_init(|| ask().or_else(|| std::env::var("COMPUTERNAME").ok()).unwrap_or_else(|| "this computer".into())).clone()
}

/// The name as an address, if phones can look it up. They write other letters in a way that Windows doesn't answer to.
pub fn as_address(name: &str) -> Option<String> {
    let plain = !name.is_empty() && name.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_".contains(letter));
    plain.then(|| format!("{}.local", name.to_ascii_lowercase()))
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
            } else if message.message == WM_TIMER && message.hwnd.is_invalid() {
                let _ = KillTimer(None, message.wParam.0);
                look_after_tray();
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

// ------------------------------------------------------------ the icon near the clock

const ABOUT_TRAY: &str = "Phone Drop";

thread_local! {
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

/// Windows tells every window this when the taskbar is there again, and when the scale of the screen changes.
fn taskbar_is_new() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// In exactly the size that the taskbar shows, from the program's own icon, which has them all.
fn icon() -> Option<Icon> {
    let size = unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).map_or(0, |taskbar| GetDpiForWindow(taskbar));
        GetSystemMetricsForDpi(SM_CXSMICON, if taskbar == 0 { GetDpiForSystem() } else { taskbar }) as u32
    };
    Icon::from_resource(1, Some((size, size))).ok()
}

/// A click opens the page and a right-click the menu. False if there can't be an icon.
pub fn show_tray(menu: Menu) -> bool {
    let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip(ABOUT_TRAY);
    let Ok(tray) = icon().into_iter().fold(tray, TrayIconBuilder::with_icon).build() else { return false };
    let _ = unsafe { SetWindowSubclass(HWND(tray.window_handle() as _), Some(after_tray), 1, 0) };
    TRAY.set(Some(tray));
    // At sign-in the taskbar can be too busy to take it. Looked at once.
    unsafe { SetTimer(None, 0, 20_000, None) };
    true
}

/// The icon itself comes back by itself, but in the size it had.
unsafe extern "system" fn after_tray(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    let answer = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if message == taskbar_is_new() {
        TRAY.with_borrow(|tray| tray.as_ref().zip(icon()).map(|(tray, icon)| tray.set_icon(Some(icon))));
    }
    answer
}

fn look_after_tray() {
    // Changing anything about an icon that isn't there fails.
    let missing = TRAY.with_borrow(|tray| {
        tray.as_ref().filter(|tray| tray.set_tooltip(Some(ABOUT_TRAY)).is_err()).map(|tray| tray.window_handle())
    });
    if let Some(window) = missing {
        unsafe { SendMessageW(HWND(window as _), taskbar_is_new(), None, None) };
    }
}

pub fn hide_tray() {
    TRAY.set(None);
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
    parts_of(unsafe { GetLocalTime() })
}

fn parts_of(time: SYSTEMTIME) -> [u16; 6] {
    [time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond]
}

/// Windows counts from 1601.
const UNTIL_1970: f64 = 11_644_473_600.0;

/// Seconds since 1970, from the way Windows keeps the time of a file.
pub fn seconds(ticks: u64) -> f64 {
    ticks as f64 / 1e7 - UNTIL_1970
}

/// The same for another time, in seconds since 1970, with the clock of that day.
pub fn local_time_of(at: f64) -> [u16; 6] {
    let ticks = ((at + UNTIL_1970) * 1e7) as u64;
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut time, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let known = unsafe { FileTimeToSystemTime(&file_time, &mut time).and_then(|()| SystemTimeToTzSpecificLocalTime(None, &time, &mut local)) };
    if known.is_ok() { parts_of(local) } else { local_time() }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_find_this_computer_by_name() {
        assert_eq!(as_address("LAPTOP-OF-SOMEBODY-ELSE"), Some("laptop-of-somebody-else.local".into()), "longer than 15");
        for other in ["Büro-PC", "मेरा", "", "this computer"] {
            assert_eq!(as_address(other), None);
        }
        let (whole, cut) = (name().to_uppercase(), std::env::var("COMPUTERNAME").unwrap());
        assert!(whole.starts_with(&cut.to_uppercase()) && (cut.len() >= 15 || whole.len() == cut.len()), "{whole} {cut}");
    }

    /// Puts an empty icon next to the clock for a moment: cargo test -- --ignored icon
    #[test]
    #[ignore]
    fn the_icon_comes_back() {
        assert!(show_tray(Menu::new()));
        let window = TRAY.with_borrow(|tray| HWND(tray.as_ref().unwrap().window_handle() as _));
        let is_there = || TRAY.with_borrow(|tray| tray.as_ref().unwrap().set_tooltip(Some(ABOUT_TRAY)).is_ok());
        let lose = || {
            // As if the taskbar had forgotten it. The first icon of a program is number 1 for tray-icon.
            let number = (0..5).find(|number| {
                let icon = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: window,
                    uID: *number,
                    ..Default::default()
                };
                unsafe { Shell_NotifyIconW(NIM_DELETE, &icon) }.as_bool()
            });
            assert!(number.is_some() && !is_there());
        };
        assert!(is_there());
        lose();
        unsafe { SendMessageW(window, taskbar_is_new(), None, None) };
        assert!(is_there(), "after Explorer started again");
        lose();
        look_after_tray();
        assert!(is_there(), "after it was too busy at sign-in");
        hide_tray();
    }
}
