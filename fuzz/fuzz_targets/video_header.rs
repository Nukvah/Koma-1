//! Video headers (M10): length and picture size from MP4, MOV, WebM and MKV,
//! and where the first key frame is (video thumbnails).
#![no_main]

use koma::video::{MAX_FRAME, key_frame, probe};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let p = probe(data, 0, data.len() as u64);
    if let Some(size) = p.size {
        assert!(size.width > 0 && size.height > 0);
    }
    if let Some(f) = key_frame(data, 0, data.len() as u64) {
        assert!(f.length > 0 && f.length <= MAX_FRAME);
        assert!(f.offset + f.length <= data.len() as u64);
    }
});
