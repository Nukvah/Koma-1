# Video thumbnails: one frame, without ffmpeg

Videos in cosplay sets (M10) first showed a placeholder tile, because
nothing in the image decoded video and ffmpeg stays out (owner's choice,
[prototype/m10-progress.md](prototype/m10-progress.md)). Koma-1 now takes one
frame from a video for its tile. This page says how, and what stays a
placeholder.

## What gets a thumbnail

| Container | Codec | Thumbnail |
|---|---|---|
| MP4, M4V, MOV, also fragmented | H.264, HEVC, AV1, VP8, VP9 | yes |
| WebM, MKV | H.264, HEVC, AV1, VP8, VP9 | yes |
| any of these | H.264 with 4:4:4 colour (some editors' files) | placeholder |
| anything else, or a frame that does not decode | | placeholder |

A placeholder is never an error. The video still plays, if the browser can.

## How it works

1. **Find the frame** (`crates/koma/src/video.rs`). `mp4-tracer` and
   `mkv-tracer` read the file through `ReadAt`, over a region: a video stored
   in a set's ZIP, or its own blob. `probe` gives the length and the picture's
   size, `codec` the codec, and `key_frame` the first key frame's bytes, the
   codec's configuration (`avcC`, `hvcC`, `av1C`, `CodecPrivate`) and the MP4
   track's quarter turn (phones' upright videos). Only the index and that
   frame are read, never the whole video. An MP4's index is read whole (about
   6 MB for two hours); one over 64 MiB is refused before it is read
   (`index_fits`).
2. **Decode it** (`crates/koma/src/video_frame.rs`), on one thread. A key frame
   needs no other picture. H.264 goes through `r264-tracer`, HEVC through
   `r265-tracer`, VP8 and VP9 through `vpx-tracer`, and AV1 through rav1d
   (`crates/koma-av1`), which AVIF pages need anyway.
3. **To RGB** (`to_rgb`): BT.601, 709, 2020, SMPTE 240, FCC or identity,
   limited or full range, 8 to 12 bits. Unspecified colours are taken as
   players take them: BT.709 from 720 lines up.
4. **In the sandbox** (`koma decode video-frame`, `video_frame::in_sandbox`):
   the child does all of the above, turns the frame, brings it down to the
   thumbnail's size and sends a PNG. A bug in a decoder fails one video,
   never the worker.
5. **Kept like a page's copies** (`copies::make_video`), by the video's BLAKE3,
   in `copies` / `copy_pages`, served at the copies' URLs. Shown on the set's
   tile (`ui::series::video_tile`), as the reader's `poster`, and in its
   thumbnails and scrubber preview.

Videos left as unsupported by an earlier version are tried again once
(`VIDEOS_NEEDING` matches their error).

A frame of 4K takes 0.2 to 0.4 s to decode on one thread of a 2.1 GHz server,
and 45 to 100 MB.

Later: a frame from about 10 % in, at the key frame before it, instead of the
first, which is often black.

## Tests

`crates/koma/tests/clips/`, a few KB each, made with ffmpeg from a made-up
picture of four flat colours (96 x 64, 1 s, no metadata; `geq` source, x264,
x265, libaom, libvpx). In the MP4 and the MOV of H.264 and the MKV of HEVC the
sound track comes first; `av1-turned.mp4` is turned a quarter turn
(`ffmpeg -display_rotation 90`); `h264-fragments.mp4` is fragmented
(`-movflags +frag_keyframe+empty_moov`); `h264-full-range.mp4` is BT.709 in the
full range; `h264-422.mp4` is 4:2:2 in 10 bits. A frame with any byte changed is a picture or an error
(`tests/videos.rs`), and the fuzz targets `video_header` and `video_frame` cover
the readers and the decoders.
