//! The machine's figures, and this process's priority and CPU time.

#![allow(unsafe_code)]

use std::io;
use std::path::Path;
use std::time::Duration;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetDiskFreeSpaceExW, GetDriveTypeW, GetFileInformationByHandle,
    GetVolumeInformationW, GetVolumePathNameW,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::SystemServices::FILE_PERSISTENT_ACLS;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, IDLE_PRIORITY_CLASS, SetPriorityClass,
};

use crate::{done, wide};

/// The CPU time this process has used, all its threads together.
pub fn cpu_time() -> Duration {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: four FILETIMEs to write to, and this process's own handle.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut made,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return Duration::ZERO;
    }
    // In steps of 100 ns.
    let steps = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Duration::from_nanos((steps(kernel) + steps(user)).saturating_mul(100))
}

/// Gives this process the lowest priority: it runs when nothing else needs
/// the CPU.
pub fn lowest_priority() -> io::Result<()> {
    // SAFETY: this process's own handle, and a class Windows names.
    done(unsafe { SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS) })
}

/// The machine's memory in bytes.
pub fn memory() -> Option<u64> {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: a MEMORYSTATUSEX that says its own size.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.ullTotalPhys)
}

/// The bytes free to this user on the drive holding `path`, and its size.
pub fn disk(path: &Path) -> Option<(u64, u64)> {
    let path = wide(path);
    let (mut free, mut size) = (0u64, 0u64);
    // SAFETY: a zero-ended path, and two numbers to write to.
    let ok =
        unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut size, std::ptr::null_mut()) };
    (ok != 0).then_some((free, size))
}

/// What tells the file at `path` from every other on its drive: two hard
/// links to one file have the same.
pub fn file_id(path: &Path) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    let file = std::fs::File::open(path)?;
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: an open file, and a structure to write to.
    done(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut i) })?;
    Ok(u64::from(i.nFileIndexHigh) << 32 | u64::from(i.nFileIndexLow))
}

/// What kind of drive a folder is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// Inside the computer, or as good as (an external disk says so too).
    Fixed,
    /// A stick or a card.
    Removable,
    /// Another computer's.
    Network,
    /// A disc, a RAM disk, or one Windows does not know.
    Other,
}

/// The top of the drive `path` is on, ended by a zero (`path` need not be
/// there yet).
fn root(path: &Path) -> Option<[u16; 512]> {
    let path = wide(path);
    let mut root = [0u16; 512];
    // SAFETY: a zero-ended path, and a buffer with its length.
    let ok = unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    (ok != 0).then_some(root)
}

/// The kind of drive `path` is on (`path` need not be there yet).
pub fn drive(path: &Path) -> Drive {
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const REMOTE: u32 = 4;
    // SAFETY: a zero-ended path.
    match root(path).map(|r| unsafe { GetDriveTypeW(r.as_ptr()) }) {
        Some(FIXED) => Drive::Fixed,
        Some(REMOVABLE) => Drive::Removable,
        Some(REMOTE) => Drive::Network,
        _ => Drive::Other,
    }
}

/// Whether the drive `path` is on keeps who may open each file, as NTFS and
/// ReFS do, and FAT and exFAT do not.
pub fn keeps_permissions(path: &Path) -> bool {
    let Some(root) = root(path) else {
        return false;
    };
    let mut flags = 0;
    let none = std::ptr::null_mut();
    // SAFETY: a zero-ended path, a number to write to, and nothing asked for
    // where nothing is given.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            none,
            0,
            none.cast(),
            none.cast(),
            &mut flags,
            none,
            0,
        )
    };
    ok != 0 && flags & FILE_PERSISTENT_ACLS != 0
}
