# Video thumbnails: Koma-1's own frame extractor

Being built. Videos in cosplay sets (M10) showed a placeholder tile,
because nothing in the image decoded video and ffmpeg stays out (owner's
choice, [prototype/m10-progress.md](prototype/m10-progress.md)). This page
says how Koma-1 takes one frame from a video for its tile, what was tried
before deciding, and what stays a placeholder.

## Progress

| Step | What | Status |
|---|---|---|
| 1 | The container reader finds the codec, its configuration and the first key frame (`video::key_frame`): MP4, MOV, M4V (not fragmented), WebM, MKV; with the MP4 track's quarter turn (phones' upright videos), applied to the frame | done |
| 2 | AV1 frames decoded through rav1d on one thread (`crates/koma-av1`, safe behind one function), converted to RGB by `video_frame::to_rgb` (BT.601/709/2020, SMPTE 240, FCC, identity; limited or full range; 8 to 12 bits) | done |
| 3 | The worker makes a video's thumbnail with the page copies' job (`copies::make_video`), kept by the video's hash in `copies` / `copy_pages`; served at the copies' URLs; kept by the blob sweep | done |
| 4 | Shown: the set's tile (`ui::series::video_tile`), the reader's `poster`, its thumbnails and scrubber preview | done |
| 5 | The decode in the sandbox (`koma decode video-frame`, `video_frame::in_sandbox`): the child finds the frame again, decodes, turns and brings it down to the thumbnail's size, and sends a PNG. A frame with any byte changed is a picture or an error, never the worker's end (tests/videos.rs). A 4K 10-bit frame: 0.23 s, 62 MiB in the child (optimised build) | done |
| 6 | H.264 and HEVC: threers' decoders vendored (`crates/koma-h26x`, safe Rust, no threads), run in the sandbox like AV1 (unspecified colours as players take them: BT.709 from 720 lines up). Videos left as unsupported before are tried again (`VIDEOS_NEEDING` matches their error). A 4K frame, H.264 8-bit or HEVC 10-bit: about 2 s, under 80 MiB with the child | done |
| 7 | A frame from about 10 % in instead of the first | later |

Test clips: `crates/koma/tests/clips/`, a few KB each, made with ffmpeg
from a made-up picture of four flat colours (96 x 64, 1 s, no metadata;
`geq` source, x264, x265, libaom, libvpx-vp9). In the MP4 of H.264 and the
MKV of HEVC the sound track comes first; `av1-turned.mp4` is turned a quarter
turn (`ffmpeg -display_rotation 90`).

## What gets a thumbnail

| Container | Codec | Thumbnail |
|---|---|---|
| MP4, M4V | H.264, HEVC (8 and 10 bit), AV1 | yes |
| WebM, MKV | AV1 | yes |
| MKV | H.264, HEVC | yes |
| WebM, MKV | VP8, VP9 | placeholder |
| MOV | any | placeholder |
| anything else, or a frame that does not decode | | placeholder |

VP8 and VP9 are mostly found in files from large streaming sites, rarely
in sets. MOV is left as a placeholder by container, whatever its codec.
That keeps the first version to the two containers Koma-1 already reads in
`video.rs`. A placeholder is never an error. The video still plays, as it
does today.

## How it works

1. **Find the frame with Koma-1's own reader.** `video.rs` already walks MP4
   boxes and Matroska elements through `ReadAt`, bounded and without panics,
   in a set's stored ZIP or a blob. It grows to return the codec, its
   configuration (`avcC`, `hvcC`, `av1C` / `CodecPrivate`) and where the
   first key frame's bytes are. Only those bytes are read, never the whole
   video, so the worker's memory stays flat whatever the file's size.
2. **Decode that one frame.** A key frame decodes on its own, with no
   reference pictures:
   - AV1: rav1d, already in the image for AVIF pages. No new decoder.
   - H.264 and HEVC: decoders taken from threers (MIT, see below), vendored
     into a crate of Koma-1's own, with credit in the README's third-party
     notices.
3. **Make the tile like a page.** The YUV picture goes to RGB, then
   through the same resize and the same JPEG / WebP / AVIF copies as a
   photo. A thumbnail is made once by the worker, as a page copy is.
   It is kept by the video's BLAKE3, so it does not change after that.

Later: a frame from a little way in (about 10 % of the length, at the key
frame before it) instead of the first, which is often black. This needs
the reader to find key frames by time. It changes nothing else.

## What was tried (December 2026)

threers (MIT, [`threers-codec` on crates.io](https://crates.io/crates/threers-codec)) is a Rust 3D engine
whose `threers-codec` crate has pure-Rust H.264, HEVC, VP9 and AV1
decoders. Its crates.io release 0.1.2 was tried with only its `decode`
feature, on x86_64, in a release build with fat LTO and stripping like
Koma-1's.

**Run, and the results:**

- Made-up 1280x720 clips encoded with ffmpeg (x264, x265, libvpx,
  SVT-AV1). The decoded frames were compared with ffmpeg's decode of the
  same frames, byte for byte. Frame 1 and frame 45 (after P and B frames)
  were **bit-exact** for these:
  - H.264 High in MP4
  - HEVC 8-bit in MOV
  - HEVC 10-bit in MP4
  - VP9 in WebM
  - AV1 in WebM and MP4
- Refused with an error: VP8 in WebM, and H.264 in MKV (its own Matroska
  reader does not take `V_MPEG4/ISO/AVC`. Koma-1's reader would hand the
  decoder the frame itself).
- Time to the first frame: 10 to 20 ms at 720p, 90 to 130 ms at 4K
  (one thread).
- Peak memory of the whole test program: 17 MiB at 720p, about 130 MiB
  at 4K. That was with the whole file read in and an extra RGBA copy, so a
  decoder fed one frame needs less. It still needs to be measured against
  the worker's budget.
- Binary size: +1.8 MiB for all four decoders and its demuxers.
- 240 corrupted or truncated copies of the test files: errors only, with no
  panic, hang or crash. That was a small sample, not fuzzing.
- It needs Rust 1.99. It refused to build on 1.97, and Koma-1 is on 1.98.

**Read in the source, not run:**

- Dependencies: only its own `threers-captions` (MIT), and nothing else
  with the `decode` feature.
- H.264: says it is written from scratch. No sign of copied code was seen.
- HEVC: its CABAC tables were "taken from a shipped libavcodec". They are
  the standard's tables, so the risk is low.
- AV1: "a port of dav1d 1.5.1". dav1d's BSD-2 notice is not reproduced
  in the crate. Not a concern for Koma-1, which uses rav1d instead.
- **VP9: "a port of ffmpeg 7.1's native vp9 decoder"**. That code is LGPL,
  and the crate's MIT label does not change that. This is why VP9 is not
  taken.
- A little `unsafe`: VP9 (not taken) and its file mapping (not needed).
  The parts taken can keep Koma-1's `unsafe_code = "forbid"`.
- It is one month old with one author, inside a large repository about
  something else. That is why the code is vendored and owned here rather
  than depended on.

Not tried: arm64, and the musl build in the Dockerfile.

## Before it is built

- Raise the toolchain to Rust 1.99 (Dockerfile, `rust-version`) if the
  vendored code needs it.
- Decide the vendored crate's tests: the decoders' own bit-exact checks
  against ffmpeg-made clips, run where ffmpeg is installed, like threers
  does. The image never contains ffmpeg.
- Measure the worker's memory at 4K, and the image size against the 40 MiB
  budget (`budgets.toml`). All four decoders together added 1.8 MiB.
  H.264 and HEVC alone have not been measured.
- A fuzz target for the extended reader and for each decoder fed hostile
  frames, like `video_header` today.

## Picking it up: where the code is

For whoever builds this. Steps 1 to 6 are done (see Progress); the decision above
(threers' H.264 and HEVC vendored, AV1 through rav1d, no VP8/VP9, MOV a
placeholder) is the plan to follow.

- **Reading the container.** `crates/koma/src/video.rs`: `probe(src, start,
  len)` walks MP4 boxes (`mp4`, `mvhd`, `tkhd`) and Matroska elements
  (`matroska`, `elements`, `vint`) through `ReadAt` over a region (a video
  stored in a set's ZIP, or its own blob) and returns `Probe` (length,
  picture size). Extend it, or add a sibling, to return the codec, its
  configuration record (`avcC`, `hvcC`, `av1C` in `stsd`; `CodecPrivate`
  in Matroska) and the offset and length of the first key frame (MP4:
  `stss`/`stsz`/`stco`/`co64`/`stsc`; Matroska: the first `SimpleBlock`
  with the key flag). Keep it bounded and panic-free like the rest: the
  `video_header` fuzz target covers it (`fuzz/fuzz_targets/video_header.rs`).
- **Decoding.** AV1: `rav1d` is already a dependency (through
  `avif-decode`, see `variants::decode_avif`); feed it the `av1C` OBUs and
  the frame. H.264 and HEVC: a new workspace crate (say `crates/koma-h26x`)
  holding the vendored threers decoders, `#![forbid(unsafe_code)]`, MIT
  notice kept, credited in the README's third-party notices. Untrusted
  bytes: run the decode in the M11 sandbox (`crate::sandbox`, a new
  `Format` whose child sends the frame's RGB as one framed member), like
  PDF pages (`crate::pdf`), so a decoder bug fails one video, not the
  worker.
- **Making the tile.** Page copies are made in `copies.rs`
  (`make(bytes, format, limits, screen, cover)` gives the cover, the
  thumbnail filling `THUMB_BOX` = 240 x 360 and the screen copy, in JPEG;
  `make_page`/`run_job` store them as
  `<hash>.<kind>.<width>.c<VERSION>.jpg` next to the page's blob and record
  them in `copies`/`copy_pages`, keyed by hash). A video's frame can go the
  same way keyed by the video's BLAKE3 (`videos.hash`), once decoded to
  pixels (`variants::Pixels`); add the videos lacking a thumbnail to the
  queue the way `queue_copies` does for pages.
  `blobs::free_unused`/`Catalog::used_hashes` must then keep a video's
  copies (add `SELECT hash FROM videos` to the `made` set).
- **Showing it.** The placeholder tile is `ui::series::video_tile`
  (`a.vid`, play mark and length); the reader shows a video in
  `assets/ui/reader.js` (`film`, `vsrc`). Both take the thumbnail URL from
  `variants::url(hash, width, format)` when the copy exists and keep the
  placeholder otherwise. No new screen: the tile's design is in
  `docs/UI/video/`.
- **Toolchain.** threers asks for Rust 1.99; the part vendored builds on
  the workspace's 1.98 (`rust-version` in `Cargo.toml`, `FROM
  rust:1.98-alpine` in the Dockerfile). Raise both together if a later
  version of it needs more.
- **Checks to pass.** `cargo test -p koma`, clippy, `cargo deny check`, the
  image budgets (`budgets.toml`: image 40 MiB, idle RAM 64 MiB), and a
  test with made-up clips (generate them in the test with an encoder crate,
  or commit tiny ones made from made-up pictures; never real footage).

