//! Page copies: decoding a hostile page (JPEG, PNG, WebP, GIF, BMP, AVIF,
//! JPEG XL), then resizing and encoding it, must never panic or overrun a
//! limit.
#![no_main]

use koma::copies::{Screen, make};
use koma::variants::Limits;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Small limits keep each run fast; a page over 240 x 360 still gets a
    // thumbnail and, as a cover, a cover copy, so resizing and the encoder
    // run too. "bmp": browsers cannot show it, so its copies are kept.
    let limits = Limits {
        max_pixels: 2_000_000,
        max_alloc: 64 * 1024 * 1024,
    };
    if let Ok(copies) = make(data, "bmp", &limits, Screen::default(), true) {
        for c in copies {
            assert!(c.width <= 2_000_000 && c.height <= 2_000_000 && !c.bytes.is_empty());
        }
    }
});
