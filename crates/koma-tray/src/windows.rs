//! The icon, its menu, and the service behind them.

#![allow(unsafe_code)]

use std::net::{Ipv4Addr, TcpStream};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use koma_update::Update;
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
    SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_START, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
    StartServiceW,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, IDYES, IMAGE_ICON, LR_SHARED,
    LoadImageW, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, MessageBoxW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL, SetForegroundWindow,
    SetMenuDefaultItem, SetTimer, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

/// The service's name, as the installer registers it.
const SERVICE: &str = "Koma-1";
/// What the installer wrote down: `Data` and `Port`.
const SETTINGS: &str = r"Software\Koma-1";
/// How long Koma-1 gets to answer once started.
const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
/// The icon's messages to our window.
const FROM_ICON: u32 = WM_APP + 1;

const OPEN: usize = 1;
const START: usize = 2;
const STOP: usize = 3;
const LOG: usize = 4;
const HIDE: usize = 5;
const UPDATE: usize = 6;

/// How often it is seen whether an update waits, in milliseconds: soon
/// enough for someone who has just pressed the button.
const LOOK_EVERY: u32 = 2000;

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

pub fn main(only_icon: bool) {
    if !only_icon {
        std::thread::spawn(open).join().ok();
    }
    let name = wide("Local\\Koma-1 icon");
    // SAFETY: a zero-ended name. The mutex is kept until this process ends:
    // a second icon sees it.
    let shown = unsafe {
        CreateMutexW(null(), 0, name.as_ptr());
        GetLastError() == ERROR_ALREADY_EXISTS
    };
    if !shown {
        // Left by an update started from here.
        let _ = std::fs::remove_dir_all(own_folder());
        icon();
    }
}

/// A text the installer wrote down.
fn setting(name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: zero-ended names, and a buffer with its length in bytes.
    let said = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(SETTINGS).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let end = text.iter().position(|c| *c == 0)?;
    (said == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..end]))
}

fn port() -> u16 {
    setting("Port").and_then(|p| p.parse().ok()).unwrap_or(9001)
}

fn data() -> Option<PathBuf> {
    setting("Data").map(PathBuf::from)
}

/// The page to open: with no account yet, the first one, which needs the
/// setup code the server left for us.
fn page() -> String {
    let code = data().and_then(|d| std::fs::read_to_string(d.join("start/setup-code")).ok());
    let at = format!("http://localhost:{}", port());
    match code {
        Some(code)
            if code
                .trim()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-') =>
        {
            format!("{at}/setup?code={}", code.trim())
        }
        _ => format!("{at}/"),
    }
}

/// Opens Koma-1 in the browser, started first if it was stopped.
fn open() {
    if let Err(why) = start_and_wait() {
        say(&why);
        return;
    }
    // Not here: looked for once it answers, when the code is there.
    run(&page());
}

/// Opens a page or a file with the program Windows has for it.
fn run(what: &str) {
    // SAFETY: zero-ended texts.
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(what).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
}

fn say(text: &str) {
    // SAFETY: zero-ended texts.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("Koma-1").as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

/// The update waiting to be installed, which the server downloaded because
/// the admin asked: its signed text, read again here, and its folder.
fn waiting() -> Option<(Update, PathBuf)> {
    let folder = data()?.join(koma_update::FOLDER);
    let text = std::fs::read_to_string(folder.join(koma_update::FILE)).ok()?;
    let update = Update::read(&text, koma_update::KEYS).ok()?;
    update
        .newer_than(env!("CARGO_PKG_VERSION"))
        .then_some((update, folder))
}

/// Asks about an update once: `Later` leaves it to the menu.
fn look_for_update() {
    static ASKED: Mutex<Option<Update>> = Mutex::new(None);
    let update = waiting().map(|(u, _)| u);
    let Ok(mut asked) = ASKED.lock() else { return };
    if *asked == update {
        return;
    }
    // Gone (downloaded again, perhaps): asked about when it is back.
    asked.clone_from(&update);
    if update.is_some() {
        std::thread::spawn(install);
    }
}

/// Asks, then starts the installer, which Windows asks about once more.
fn install() {
    // One question at a time.
    static ASKING: Mutex<()> = Mutex::new(());
    let Ok(_asking) = ASKING.try_lock() else {
        return;
    };
    let Some((update, folder)) = waiting() else {
        say("There is no update to install any more.");
        return;
    };
    let question = format!(
        "Version {} of Koma-1 is ready to install.\n\nKoma-1 stops for about a minute. Your books, accounts and reading places stay as they are.\n\nWindows then asks whether to allow an app from an unknown publisher. That is Koma-1's installer: choose Yes.\n\nInstall it now?",
        update.version
    );
    // SAFETY: zero-ended texts.
    let answer = unsafe {
        MessageBoxW(
            null_mut(),
            wide(question).as_ptr(),
            wide("Koma-1").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    if answer != IDYES {
        return;
    }
    if let Err(why) = start_installer(&update, &folder) {
        say(&format!("Koma-1 was not updated. {why}"));
    }
}

/// Where the installer is started from: a folder of this person's own.
fn own_folder() -> PathBuf {
    std::env::temp_dir().join("Koma-1 update")
}

/// Copies the installer to a new folder of this person's own, where the
/// server (which answers the network) cannot put anything beside it, checks
/// the copy, and starts it. Nobody can write to the copy from the check until
/// it runs: it is kept open, for reading only.
fn start_installer(update: &Update, from: &Path) -> Result<(), String> {
    const FILE_SHARE_READ: u32 = 1;
    let failed = |e: std::io::Error| format!("Its installer could not be read: {e}");
    let own = own_folder();
    let _ = std::fs::remove_dir_all(&own);
    std::fs::create_dir(&own).map_err(failed)?;
    let installer = own.join(update.installer());
    std::fs::copy(from.join(update.installer()), &installer).map_err(failed)?;
    let mut kept = std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&installer)
        .map_err(failed)?;
    if !update.check(&mut kept).map_err(failed)? {
        return Err("The downloaded file is damaged or not genuine. Open the Updates page in Koma-1 and download it again.".into());
    }
    // SAFETY: zero-ended texts. "runas": as administrator, once Windows has
    // asked.
    let said = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("runas").as_ptr(),
            wide(&installer).as_ptr(),
            wide("/UPDATE").as_ptr(),
            wide(&own).as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    // As Windows has it: 32 or less is an error, 5 a No to its question.
    match said as usize {
        33.. => Ok(()),
        5 => Err("Windows was not allowed to install it. To try again, right-click Koma-1's icon by the clock and choose “Install the update”.".into()),
        n => Err(format!("Its installer could not be started (error {n}).")),
    }
}

fn start_and_wait() -> Result<(), String> {
    let service = Service::get().ok_or(
        "Koma-1 is not installed as it should be. Run its installer again: your library is kept.",
    )?;
    let began = Instant::now();
    if !service.running() {
        service.start();
    }
    loop {
        if TcpStream::connect((Ipv4Addr::LOCALHOST, port())).is_ok() {
            return Ok(());
        }
        // Starting, or started and not listening yet.
        if began.elapsed() > Duration::from_secs(5) && service.state() == Some(SERVICE_STOPPED) {
            return Err("Koma-1 stopped right after it started. Right-click its icon by the clock and choose “Show the log”: its last lines say why.".into());
        }
        if began.elapsed() > ANSWERS_WITHIN {
            return Err("Koma-1 does not answer yet. If it was just updated it may be upgrading its library: try again in a few minutes.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Koma-1's service, which the installer lets whoever uses the computer
/// start and stop.
struct Service(SC_HANDLE);

impl Service {
    fn get() -> Option<Self> {
        // SAFETY: zero-ended names; the first handle is closed here, the
        // second by `drop`.
        unsafe {
            let all = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
            if all.is_null() {
                return None;
            }
            let ours = OpenServiceW(
                all,
                wide(SERVICE).as_ptr(),
                SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP,
            );
            CloseServiceHandle(all);
            (!ours.is_null()).then_some(Self(ours))
        }
    }

    fn state(&self) -> Option<u32> {
        let mut s = SERVICE_STATUS::default();
        // SAFETY: a service handle this value owns, and a status to write to.
        (unsafe { QueryServiceStatus(self.0, &mut s) } != 0).then_some(s.dwCurrentState)
    }

    fn running(&self) -> bool {
        matches!(self.state(), Some(SERVICE_RUNNING | SERVICE_START_PENDING))
    }

    fn start(&self) {
        // SAFETY: a service handle this value owns; no arguments.
        unsafe { StartServiceW(self.0, 0, null()) };
    }

    fn stop(&self) {
        let mut s = SERVICE_STATUS::default();
        // SAFETY: as for `state`.
        unsafe { ControlService(self.0, SERVICE_CONTROL_STOP, &mut s) };
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: a handle this value owns.
        unsafe { CloseServiceHandle(self.0) };
    }
}

/// The message Windows sends when the taskbar starts again, without our icon.
static TASKBAR: OnceLock<u32> = OnceLock::new();

/// Shows the icon until it is hidden.
fn icon() {
    // SAFETY: zero-ended names that outlive the calls; the window's
    // procedure lives as long as the process.
    unsafe {
        TASKBAR.get_or_init(|| RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let name = wide("Koma-1 icon");
        let class = WNDCLASSW {
            lpfnWndProc: Some(heard),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&class);
        // Never shown: it is what the icon talks to. The installer closes
        // it by its name to replace this program.
        let window = CreateWindowExW(
            0,
            name.as_ptr(),
            name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if window.is_null() {
            return;
        }
        show(window);
        SetTimer(window, 1, LOOK_EVERY, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
}

fn icon_of(window: HWND) -> NOTIFYICONDATAW {
    let mut n = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: FROM_ICON,
        ..Default::default()
    };
    for (to, from) in n.szTip.iter_mut().zip(wide("Koma-1")) {
        *to = from;
    }
    // SAFETY: the icon in this program, by its number (winresource's 1).
    n.hIcon = unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
    };
    n
}

fn show(window: HWND) {
    // At sign-in the taskbar may not be there yet: TASKBAR says when it is.
    // SAFETY: a whole structure for a window of ours.
    unsafe { Shell_NotifyIconW(NIM_ADD, &icon_of(window)) };
}

unsafe extern "system" fn heard(window: HWND, what: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match what {
        FROM_ICON => {
            match l as u32 {
                WM_LBUTTONUP => {
                    std::thread::spawn(open);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => chosen(window, menu(window)),
                _ => {}
            }
            0
        }
        WM_TIMER => {
            look_for_update();
            0
        }
        WM_DESTROY => {
            // SAFETY: a window of ours.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &icon_of(window));
                PostQuitMessage(0);
            }
            0
        }
        _ if TASKBAR.get() == Some(&what) => {
            show(window);
            0
        }
        // SAFETY: what we were given, passed on.
        _ => unsafe { DefWindowProcW(window, what, w, l) },
    }
}

/// Shows the menu at the pointer: what was chosen, 0 for nothing.
fn menu(window: HWND) -> usize {
    let running = Service::get().is_some_and(|s| s.running());
    let state = if running {
        "Koma-1 is running"
    } else {
        "Koma-1 is stopped"
    };
    let turn = if running {
        (STOP, "Stop Koma-1")
    } else {
        (START, "Start Koma-1")
    };
    // SAFETY: a menu made and destroyed here, zero-ended texts, a window of
    // ours. It is brought to the front, or a click elsewhere would not close
    // the menu.
    unsafe {
        let menu = CreatePopupMenu();
        let add = |flags, id, text: &str| {
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        };
        add(MF_STRING | MF_GRAYED, 0, state);
        add(MF_SEPARATOR, 0, "");
        if let Some((update, _)) = waiting() {
            let text = format!("Install the update to {}…", update.version);
            add(MF_STRING, UPDATE, &text);
        }
        add(MF_STRING, OPEN, "Open Koma-1");
        add(MF_STRING, turn.0, turn.1);
        add(MF_STRING, LOG, "Show the log");
        add(MF_SEPARATOR, 0, "");
        add(MF_STRING, HIDE, "Hide this icon");
        SetMenuDefaultItem(menu, OPEN as u32, 0);
        let mut at = POINT::default();
        GetCursorPos(&mut at);
        SetForegroundWindow(window);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            0,
            window,
            null(),
        );
        DestroyMenu(menu);
        id as usize
    }
}

fn chosen(window: HWND, id: usize) {
    match id {
        OPEN => {
            std::thread::spawn(open);
        }
        UPDATE => {
            std::thread::spawn(install);
        }
        START => {
            if let Some(s) = Service::get() {
                s.start();
            }
        }
        STOP => {
            if let Some(s) = Service::get() {
                s.stop();
            }
        }
        LOG => match data().map(|d| d.join("logs").join("koma.log")) {
            Some(log) if log.is_file() => run(&log.to_string_lossy()),
            _ => say("There is no log yet."),
        },
        // SAFETY: a window of ours.
        HIDE => unsafe {
            DestroyWindow(window);
        },
        _ => {}
    }
}
