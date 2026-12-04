//! JPEG XL pages, decoded on the worker (not in the sandbox), within small
//! limits: never a panic, never pixels over the limit.
#![no_main]

use koma::variants::{Limits, decode};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_pixels: 2_000_000,
        max_alloc: 64 * 1024 * 1024,
    };
    if let Ok(p) = decode(data, &limits) {
        let px = u64::from(p.width) * u64::from(p.height);
        assert!(px <= limits.max_pixels);
        assert_eq!(p.data.len() as u64, px * if p.gray { 1 } else { 3 });
    }
});
