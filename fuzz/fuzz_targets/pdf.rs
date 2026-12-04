//! PDF pages, as the sandbox's child reads them: read through (an upload's
//! check) and, for small inputs, drawn. hayro runs in a sandbox because a
//! hostile PDF may still make it loop; here a crash or a panic is a bug.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = koma::pdf::pages(data.to_vec(), true, |_, bytes| {
        assert!(bytes.is_empty(), "a checked page is sent empty");
        Ok(())
    });
    // Drawing is slow: only on inputs small enough to keep runs quick.
    if data.len() <= 4096 {
        let _ = koma::pdf::pages(data.to_vec(), false, |name, bytes| {
            assert!(name.ends_with(".jpg") || name.ends_with(".png"), "{name}");
            assert!(!bytes.is_empty(), "{name} is empty");
            Ok(())
        });
    }
});
