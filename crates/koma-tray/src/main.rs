//! Koma-1's icon by the clock, on Windows. The server is a service, with no
//! window: this opens it in the browser, starts it and stops it.
//!
//! `Koma-1.exe` (the Start menu's) opens the browser, and shows the icon if
//! it is not there yet; `Koma-1.exe --icon` (at sign-in) only shows the icon.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    windows::main(std::env::args().any(|a| a == "--icon"));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This is Koma-1's icon for Windows. Here, run: koma run");
}
