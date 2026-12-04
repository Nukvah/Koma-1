//! RAR (CBR), read as the sandbox's child reads it, with a small decoder
//! workspace so a run stays fast; its frames must read back in the parent.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = koma::sandbox::fuzz_rar(data.to_vec(), 16 << 20);
});
