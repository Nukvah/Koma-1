# M10 progress: photo sets and video

How milestone 10 ([ROADMAP.md](ROADMAP.md#m10--photo-sets-and-video)) was built,
wave by wave, with the owner's decisions. M10 is done; this stays as the record.

The cosplay library type (`[Photographer] Cosplayer - Set - Variant`, sets as
plain `.zip`) was done in M9 (wave 2F-3). What is left is video.

## The plan, in waves

One pull request per wave, each green before the next starts. New screens
are designed first and approved by the owner before code (AGENTS.md).

| Wave | What | State |
|---|---|---|
| 1 | Videos in the catalogue: stored, between their set's photos, their length read from the header, served with byte ranges | done |
| 2 | Design pages: a video in the reader (the bar as player controls), video tiles and counts on the set page; desktop QHD first, then tablet and phone | done ([UI/video/](../UI/README.md)) |
| 3 | The design built; the exit check: a made-up set with photos and a video plays through and continues into the next set | done |

## Decisions already taken

- **No ffmpeg, no video thumbnails for now** (owner's choice): a video shows
  a placeholder tile with a play mark and its length. Koma-1 will get its
  own frame extractor later ([video-thumbnails.md](../video-thumbnails.md));
  until then nothing in the image decodes video.
- **A video is never converted** and never re-encoded: it is served as it is.
  The browser plays what it can (MP4 with H.264 and WebM nearly everywhere;
  MKV and MOV depend on the browser).
- **Videos only in cosplay libraries**, as uploads already said.

## How wave 1 works

- **Where they are.** A video is not a page: nothing is made from it, so
  the page code (variants, the converter, estimates) never sees one. The
  `videos` table (catalogue schema 26) holds each one of a book: its name,
  BLAKE3, format, length, `at` (how many photos come before it: it plays
  after page `at - 1`), its length in milliseconds and picture size when
  the header says, and where its bytes are, like a page: an offset in the
  book's stored ZIP, or its own blob `<hash>.<ext>`.
- **Indexing.** A set's archive: stored videos are read in place (Koma-1
  packs sets stored, so a video takes no space twice); a deflated one, or
  one in a 7z, is put in the blob store. A photo folder (the intake, an
  import): videos count with its images, and a folder of videos alone is a
  set too; then the worker packs them into the set's ZIP between the
  photos, like the images. An upload packs a set's videos with its photos,
  also when there are no photos: no video is left a loose file. A video
  over 8 MB is uploaded in 8 MB pieces written straight into the set's ZIP
  at the offset the server has, so the bar moves and a dropped connection
  costs one piece; its CRC goes into the local header after the last.
- **Up to 128 GB.** A video may be up to 128 GB
  ([`crate::video::MAX_VIDEO_BYTES`]); a member of 4 GiB or more gets its
  sizes in ZIP64 fields ([`crate::archive::zipout`]), when uploading,
  packing, converting and in series downloads. A takeout still leaves out a
  set of 4 GiB or more (download it on its own).
- **Headers** ([`video.rs`](../../crates/koma/src/video.rs)): the length and
  picture size from MP4, MOV and M4V (`moov/mvhd`, the first `tkhd` with a
  picture) and from WebM and MKV (EBML `Info` and the first video track),
  read with bounded steps from the file's bytes, never decoded. A header
  that cannot be read leaves them unknown; the video still plays.
- **Serving.** `GET /v/<hash>.<ext>`, for anyone who may read a book that
  holds it: the bytes as they are, in byte ranges (`Range`, 206) as players
  ask, cached for good (`private, immutable`) like a page. `GET /b/<book>`
  lists a set's videos under `vid` (`h`, `f`, `at`, `n`, `d`, `w`, `ht`) for
  the reader of wave 3.
- **Keeping them.** The blobs a video needs are kept like a page's
  ([`crate::blobs::free_unused`]). The converter copies a set's videos into
  the new file as they are, streamed, and finds them again there
  ([`crate::scan::relocate_videos`]), as Undo does when the original comes
  back. Downloads and takeouts send the set's file, videos and all.

## How wave 3 works

- **A video is a place in the book.** `books.page_count` counts what the
  reader shows: pages and videos. `/r/<book>/<n>` is the n-th of them in the
  set's order ([`crate::pack::media_order`]), a page or a video; the
  reading position, Mark read and the end of a volume count the same way.
  The converter's page counts leave videos out.
- **The reader** ([reader.js](../../crates/koma/assets/ui/reader.js)) puts
  the `vid` list of `/b/<book>` among the pages. A video shown plays; one
  turned away from stops. Space plays or pauses, `j` and `l` go 5 s back
  or on, `v` turns the sound on or off; the dock's scrubber is the video's
  (with what is loaded), and Loop plays it again. In two pages a video is
  alone, as a spread is; in the strip it has the browser's own controls.
- **On into the next set.** At the end of a set's last variant, the end
  page offers the next set of the library, in its order (natural, by path):
  the cosplayer's next set, else the next cosplayer's first, said as "Next
  set · Mirelle". The forward key goes there, as to a next volume. The
  library's last set goes back to its page.
- **The set page** shows a video as a placeholder tile (a play mark and its
  length), counts photos and videos apart, and the banner adds their number
  and length in all.

