//! A fixed-layout EPUB page: whether it is only one picture, and which.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(path) = koma::epub::only_picture("OEBPS/text/p001.xhtml", data) {
        assert!(!path.is_empty());
    }
});
