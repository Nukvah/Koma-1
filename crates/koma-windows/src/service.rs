//! Running as a Windows service: Windows starts the process, is told how it
//! goes, and asks it to stop.

#![allow(unsafe_code)]

use std::io;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_PRESHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_PRESHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOP_PENDING, SERVICE_STOPPED,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW,
};

use crate::{done, wide};

/// The error a service that failed gives: "look at my own exit code".
const SERVICE_SPECIFIC: u32 = 1066;
/// How long Windows is asked to wait for the stop, in milliseconds.
const STOP_WITHIN: u32 = 20_000;

type Work = Box<dyn FnOnce() -> u8 + Send>;

static WORK: Mutex<Option<Work>> = Mutex::new(None);
static ON_STOP: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static HANDLE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static STATE: AtomicU32 = AtomicU32::new(SERVICE_START_PENDING);

/// Runs `work` as this process's service until it returns its exit code
/// (0: it stopped as asked). `on_stop` is called when Windows wants it to
/// stop; `work` should then return. Fails when Windows did not start this
/// process as a service. Once per process.
pub fn run(
    on_stop: impl Fn() + Send + Sync + 'static,
    work: impl FnOnce() -> u8 + Send + 'static,
) -> io::Result<()> {
    let _ = ON_STOP.set(Box::new(on_stop));
    *WORK.lock().expect("not poisoned") = Some(Box::new(work));
    // The name does not matter to a process with one service.
    let mut name = wide("koma");
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: a table ended by an empty entry; it returns once the service
    // has stopped.
    done(unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) })
}

fn tell(state: u32, exit: u8) {
    STATE.store(state, Ordering::Release);
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_PRESHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: if exit == 0 {
            NO_ERROR
        } else {
            SERVICE_SPECIFIC
        },
        dwServiceSpecificExitCode: exit.into(),
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_STOP_PENDING {
            STOP_WITHIN
        } else {
            0
        },
    };
    // SAFETY: the handle Windows gave this service, and a whole status.
    unsafe { SetServiceStatus(HANDLE.load(Ordering::Acquire), &status) };
}

unsafe extern "system" fn main(_: u32, _: *mut windows_sys::core::PWSTR) {
    let name = wide("koma");
    // SAFETY: a zero-ended name and a handler that lives as long as we do.
    let handle =
        unsafe { RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(asked), std::ptr::null()) };
    if handle.is_null() {
        return;
    }
    HANDLE.store(handle, Ordering::Release);
    tell(SERVICE_RUNNING, 0);
    let work = WORK.lock().ok().and_then(|mut w| w.take());
    // A panic must not leave through Windows' own frames.
    let exit = work.map_or(1, |w| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(w)).unwrap_or(101)
    });
    tell(SERVICE_STOPPED, exit);
}

unsafe extern "system" fn asked(
    what: u32,
    _: u32,
    _: *mut core::ffi::c_void,
    _: *mut core::ffi::c_void,
) -> u32 {
    match what {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_PRESHUTDOWN => {
            tell(SERVICE_STOP_PENDING, 0);
            if let Some(stop) = ON_STOP.get() {
                stop();
            }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}
