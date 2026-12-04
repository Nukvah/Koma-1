# Page copies, redesigned: originals first

A plan for the owner's review: nothing here is built yet. It replaces the
page-copy chain of M5 and M9 (`variants.rs`, described in
[development.md](../development.md)), and moves the book converter
(`convert.rs`) from rav1e to libaom.

## Why

- Up to ten files per page: 720, 1080 and 1440 wide, each in JPEG (q85),
  WebP (q80) and AVIF (q70 at rav1e's fastest speed), plus a 240 thumbnail.
  JPEG and WebP alone measured about 1.7 times the originals' space; AVIF
  came on top.
- The reader shows a copy, not the original, on almost every screen, so
  what is read is a second, lossy encode, and after the converter a third.
- The converter's AVIF (quality 70, speed 6) was chosen by testing libaom,
  but it runs on rav1e, which behaves differently: its speeds do not trade
  quality for time as libaom's do (speeds 3 to 8 take about as long; 9 and
  10 wreck the image), so the output does not match what was tested.
- Every copy is state to keep in step: widths per library, format bits,
  versions, retries, `<picture>` choice in the browser. That is where the
  mixed results come from.

## The decision

The original is what is shown. A copy is made only where the original is
too heavy to show, or cannot be shown at all.

| What | When | Size | Encoder |
|---|---|---|---|
| Cover | every book: its cover page | 600 wide | jpegli, quality 98, 4:4:4 |
| Thumbnail | every page | 240 wide | jpegli, distance 1.0, 4:4:4 |
| Screen copy | a page whose long edge is over the library's threshold, or that browsers cannot show (JPEG XL, BMP) | the library's size, long edge | jpegli, distance 0.8, 4:4:4 |

- No WebP, no AVIF copies: one format, the fastest to decode everywhere.
- Every copy is made from the original, once: never from another copy.
- A copy no smaller than the original is dropped, as now.
- Grayscale pages get grayscale copies (one channel).
- Cover at 600: cards are at most about 300 CSS px wide, so 600 covers a
  2x screen; the 720 copy used now is replaced. Quality 98 on the cover
  only: one file a book, so a few MB a library. On the 240 thumbnails
  (every page, shown small in the scrubber and set grids) distance 1.0 is
  already beyond what can be seen, and 98 would about double them.
- The screen copy size is a library setting ("Screen copies"), as page
  copy widths were, with two choices:

  | Choice | Copy made when the long edge is over | Copy's long edge |
  |---|---|---|
  | 2560 (default) | 3000 | 2560 |
  | 3200 | 3700 | 3200 |

  Changing it makes a job for that library: each screen copy of the old
  size is deleted (row, then file) and one of the new size made from the
  original; pages now under the threshold just lose theirs. A page in
  books of several libraries gets one screen copy, at the largest size any
  of them asks for; it changes only when that largest size changes.
  Covers and thumbnails do not depend on the setting.

Measured, not guessed, before wave 2 is merged: on made-up pages (a 50 MP
photo, a 1600 x 2400 scan, a line-art PNG) the size and encode time of each
copy, recorded in this file as the M9 numbers were.

## Reader and grids

- A page with no screen copy: `<img src=/p/<hash>.<ext>>`, the original.
  No `<picture>`, no `srcset`.
- A page with a screen copy: the copy; zooming in past it, or "Original"
  in the page menu, loads the original.
- Next pages are fetched ahead as now, so originals arrive before they are
  turned to.
- Covers: the cover copy when made, else the original (as now, but that
  path must be fixed: covers of photo sets show broken today, see wave 1).
- `reader.js` loses its format detection and `srcset` building.

## Catalogue (schema 27)

- New table `copies (hash, kind, width, height, length)`, kind `cover`,
  `thumb` or `screen`, files `blobs/ab/<hash>.<kind>.c1.jpg`.
- `variants` and `variant_pages` dropped; `variant_failures` kept for
  retries, renamed `copy_failures`.
- `libraries.widths` becomes `libraries.screen` (2560 or 3200), and
  `setting_changes.widths` (accounts) likewise. Libraries that kept no
  page copies at all get 2560: screen copies are only made where the
  original is too big to read on.
- `cover_colours` stays; the colour is taken from the cover copy.

## Getting the space back

- After the migration the worker deletes old copy files
  (`<hash>.<width>.v<n>.<ext>`) in batches of a few thousand, idle first,
  logging what it freed. The Storage page shows "old page copies" until
  they are gone.
- `koma scrub` learns the new names and treats any old-style copy as
  unneeded.
- Old copies are deleted only after the new cover and thumbnail of their
  page exist, so the library never shows blank while the worker catches up.

## The converter: libaom instead of rav1e

The converter stays as it is (Default: AVIF quality 70, speed 6,
black-and-white pages in grayscale; Lossless: PNG and BMP to lossless WebP)
and stays the job for heavy encoding, but encodes with libaom, which the
quality 70, speed 6 preset was tested on.

- Through `libavif-sys` with `default-features = false` and only
  `codec-aom`: libavif 1.4 and libaom 3.15 built from their C source and
  linked in, encoder only. Both BSD-2-Clause, already allowed by
  `deny.toml`; they need cmake and nasm, which the build already needs
  (jpegli, rav1d). Decoding stays on rav1d.
- Grayscale pages as YUV 4:0:0, which libavif writes natively, instead of
  luma with flat chroma.
- rav1e and ravif leave the build entirely (the page copies no longer make
  AVIF either).
- To check before merging: libaom's memory on a 50 MP photo within the
  1 GB budget container (tiling, threads), and its time per page at
  speed 6, recorded here; the converter's estimates (`estimate.rs`)
  re-measured, since they were timed on rav1e.
- A converted page gets its cover, thumbnail and screen copy made again
  from the new original.

## Waves

| Wave | What |
|---|---|
| 1 | Find and fix why covers of photo sets show broken with no copies (a scan packed a photo folder into a `.cbz` and freed its images while testing; to check whether covers then point at what was freed). A test for it, before anything else changes |
| 2 | `koma-jpegli`: distance (bind `jpegli_set_distance`) and 4:4:4. The new copies module: cover, thumbnail, screen copy; measurements above |
| 3 | Schema 27, the worker making the new copies, serving them; reader and grids on originals; old tables gone |
| 4 | Old copy files deleted in the background; Storage and scrub updated |
| 5 | Settings: "page copies" becomes "Screen copies" (2560 or 3200), its change job deleting the old size and making the new (screen approved first, AGENTS.md) |
| 6 | The converter on libaom; rav1e and ravif removed; estimates re-measured; docs (`development.md`, README, licences) |

Each wave one pull request, green before the next.

## Settled with the owner

1. Screen copies are a per-library setting, 2560 or 3200; changing it
   removes the old ones.
2. The converter keeps lossy AVIF as the heavy-encoding job, on libaom.
3. Covers at quality 98; thumbnails at distance 1.0 unless the owner asks
   for 98 there too.
