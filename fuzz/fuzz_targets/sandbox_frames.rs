//! The frames a sandboxed child sends, read by the parent: a child taken
//! over by a hostile file may send anything.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = koma::sandbox::fuzz_frames(data);
});
