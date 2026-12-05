//! Video key frames (video thumbnails): H.264 and HEVC frames through
//! threers' decoders, vendored (`koma-h26x`), from a configuration record
//! and a frame. Safe Rust: a panic is a bug, not a crash the sandbox has to
//! contain. (AV1 is left to rav1d's own fuzzing: its C-style API aborts on
//! a panic.)
#![no_main]

use koma::variants::Limits;
use koma::video::{Codec, KeyFrame};
use koma::video_frame::decode;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // First byte: the codec and the turn; second: the configuration
    // record's length; then the record and the frame.
    let [kind, len, rest @ ..] = data else {
        return;
    };
    let (config, frame) = rest.split_at(usize::from(*len).min(rest.len()));
    let key = KeyFrame {
        codec: if kind & 1 == 0 { Codec::H264 } else { Codec::Hevc },
        config: config.to_vec(),
        offset: 0,
        length: frame.len() as u64,
        turn: u16::from(kind >> 1 & 3) * 90,
    };
    let limits = Limits {
        max_pixels: 1 << 20,
        ..Limits::default()
    };
    if let Ok(p) = decode(&key, frame, &limits) {
        assert!(p.width > 0 && p.height > 0);
        assert_eq!(p.data.len(), (p.width * p.height * if p.gray { 1 } else { 3 }) as usize);
    }
});
