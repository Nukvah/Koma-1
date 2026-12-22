//! What Koma-1 asks of Windows itself, as safe functions: the sandbox its
//! decoders run in ([`sandbox`]), the service it runs as ([`service`]), and
//! the machine's figures and the process's priority ([`machine`]). On other
//! systems this crate is empty.

#![cfg(windows)]

pub mod machine;
pub mod sandbox;
pub mod service;

use std::os::windows::ffi::OsStrExt;

/// `s` as Windows takes text: UTF-16, ended by a zero.
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

/// What a call that answers with a BOOL says.
fn done(ok: i32) -> std::io::Result<()> {
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
