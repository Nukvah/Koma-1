# Page copies, redesigned: originals first

A plan for the owner's review: nothing here is built yet. It replaces the
page-copy chain of M5 and M9 (`variants.rs`, described in
[development.md](../development.md)) and the lossy default of the book
converter (`convert.rs`).

## Why

- Up to ten files per page: 720, 1080 and 1440 wide, each in JPEG (q85),
  WebP (q80) and AVIF (q70 at rav1e's fastest speed), plus a 240 thumbnail.
  JPEG and WebP alone measured about 1.7 times the originals' space; AVIF
  came on top.
- The reader shows a copy, not the original, on almost every screen, so
  what is read is a second, lossy encode. After the converter's Default
  preset (lossy AVIF q70 over the original) it is a third.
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
| Screen copy | a page whose long edge is over 3000 px, or that browsers cannot show (JPEG XL, BMP) | long edge 2560 | jpegli, distance 0.8, 4:4:4 |

- No WebP, no AVIF copies: one format, the fastest to decode everywhere.
- Every copy is made from the original, once: never from another copy.
- A copy no smaller than the original is dropped, as now.
- Grayscale pages get grayscale copies (one channel).
- Cover at 600: cards are at most about 300 CSS px wide, so 600 covers a
  2x screen; the 720 copy used now is replaced. Quality 98 on the cover
  only: one file a book, so a few MB a library. On the 240 thumbnails
  (every page, shown small in the scrubber and set grids) distance 1.0 is
  already beyond what can be seen, and 98 would about double them.
- Threshold 3000 and size 2560 are constants first; a setting only if the
  owner asks.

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
- `libraries.widths` and `setting_changes.widths` (accounts) dropped, and
  the "page copies" setting with them.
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

## The converter

- Default preset (lossy AVIF q70 over the original) is removed.
- What stays: Lossless (PNG and BMP to lossless WebP: same pixels, smaller)
  and JPEG XL to a lossless or visually lossless form browsers show.
- Anything lossy over an original only as an explicit choice with its
  quality shown, if the owner wants one at all (open question 2).

## Waves

| Wave | What |
|---|---|
| 1 | Find and fix why covers of photo sets show broken with no copies (a scan packed a photo folder into a `.cbz` and freed its images while testing; to check whether covers then point at what was freed). A test for it, before anything else changes |
| 2 | `koma-jpegli`: distance (bind `jpegli_set_distance`) and 4:4:4. The new copies module: cover, thumbnail, screen copy; measurements above |
| 3 | Schema 27, the worker making the new copies, serving them; reader and grids on originals; old tables gone |
| 4 | Old copy files deleted in the background; Storage and scrub updated |
| 5 | Settings: the page copies setting removed (screen approved first, AGENTS.md); converter presets reworked; docs (`development.md`, README) |

Each wave one pull request, green before the next.

## Open questions for the owner

1. Thresholds: copies over a 3000 px long edge, at 2560. 3200 if reading on
   a 4K screen (about half as big again each).
2. The converter: drop lossy entirely, or keep one opt-in lossy preset
   (jpegli distance 0.8, say)?
3. Covers at quality 98 and thumbnails at distance 1.0, as above, or both
   at 98?
