//! Video headers (M10): length and picture size from MP4, MOV, WebM and MKV.
#![no_main]

use koma::video::probe;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let p = probe(data, 0, data.len() as u64);
    if let Some(size) = p.size {
        assert!(size.width > 0 && size.height > 0);
    }
});
