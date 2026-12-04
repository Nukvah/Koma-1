# Page copies, redesigned: originals first

A plan, agreed with the owner, built in waves (status below). It replaces the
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
| Cover | every book: its cover page | fills 600 x 900 | jpegli, quality 98 (distance 0.28), 4:4:4 |
| Thumbnail | every page | fills 240 x 360 | jpegli, quality 90 (distance 1.0), 4:4:4 |
| Screen copy | a page whose long edge is over the library's threshold, or that browsers cannot show (JPEG XL, BMP) | the library's size, long edge | jpegli, quality 96 (distance 0.46), 4:4:4 |

- No WebP, no AVIF copies: one format, the fastest to decode everywhere.
- Every copy is made from the original, once: never from another copy.
- A copy no smaller than the original is dropped, as now.
- Grayscale pages get grayscale copies (one channel).
- Cover and thumbnail "fill" their box: brought down until both sides are
  at least the box's, as cards crop to 2:3 (`object-fit: cover`), so a
  landscape photo's cover is 1350 x 900, as sharp in its card as a page's
  600 x 900. Cards are at most about 300 CSS px wide: 600 covers a 2x
  screen; the 720 copy used now is replaced.
- A strip (long edge at least 3 times the short one: webtoons, panoramas)
  is measured by its short edge for the screen copy, so it is not brought
  down to a sliver.
- jpegli takes a whole quality and turns it into its distance,
  `0.1 + (100 - quality) * 0.09`; the `jpegli` crate offers no direct
  distance. Screen copies were planned at distance 0.8 (quality 92); the
  owner saw its faults and chose 96. Quality 98 on the cover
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

### Measured (wave 2)

Made-up pages (`copies::tests::measure`), one thread, optimised build
(`--profile local`); time is decode, resize and every copy of the page.
The photo is drawn with heavy grain, harder to compress than most real
photos: real ones should come out smaller.

| Page | Original | Cover | Thumbnail | Screen 2560 | Screen 3200 | Time |
|---|---|---|---|---|---|---|
| 50 MP photo, 8688 x 5792, JPEG q92 | 17.4 MB | 1350 x 900, 312 KB | 540 x 360, 25 KB | 2560 x 1707, 608 KB | 3200 x 2133, 1083 KB | 0.8 s |
| scan, 1600 x 2400, JPEG q92 | 1.3 MB | 160 KB | 9 KB | none | none | 0.05 s |
| line art, 1600 x 2400, PNG | 3.7 MB | 157 KB | 25 KB | none | none | 0.01 s |

(Time measured with screen copies at quality 92; 96 costs a little more.)
For the 50 MP gallery: about 0.9 MB of copies for a 17 MB photo, 5%. At
quality 98 a cover costs about three times what a screen copy does per
pixel.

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
  `thumb` or `screen`, files `blobs/ab/<hash>.<kind>.<width>.c1.jpg` (the
  width in the name, so a screen copy of another size never shares a URL
  with the old one).
- `copy_pages (hash, version, error, screen, cover)`: what each page was
  made for. `old_copies (hash, width, version, format)`: the old chain's
  copies, listed by the upgrade, until their files are removed.
- `variants` and `variant_pages` dropped; `variant_failures` kept for
  retries under its name (emptied by the upgrade).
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
- `koma scrub` learns the new names and treats an old-style copy as
  unneeded once its page has none listed (while listed, it may still be
  shown as a cover).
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

### As built (wave 6)

- `crates/koma-avif`: `libavif-sys` 0.18 with only `codec-aom` (libavif
  1.4.2, libaom 3.15.3). Colour pages in 4:4:4 (as before), gray in 4:0:0;
  full range, BT.601; one thread, one tile, auto-tiling off.
- Measured (`koma_avif::tests::measure`, optimised, one core of the dev
  container, made-up pages with heavy grain, harder than real ones):

  | Page | AVIF | Time | Peak memory |
  |---|---|---|---|
  | photo 8688 x 5792, colour | 9.1 MB | 17.8 s | about 1.2 GB in libaom (1.4 GB with the page and its YUV copy) |
  | scan 1600 x 2400, gray | 0.96 MB | 2.1 s | |
  | the same at 10 bits, tune IQ (the owner's ask, schema 30): photo | 9.2 MB | 24.1 s | about 1.9 GB for the whole run |
  | scan, 10 bits, tune IQ | 0.98 MB | 3.7 s | |

  Tiling (2 x 2, 4 x 4) changes nothing in memory; 4:2:0 would take about
  40% less (0.7 GB) at the cost of colour detail, so it is not used.
- So a 50 MP colour page does not fit the 1 GB budget container. The
  converter counts 40 bytes a pixel (28 at 8 bits) for the encoder when it runs pages side
  by side, and runs alone a page that needs more. A page whose encode would
  need more than all the process may use is optimized all the same: the
  owner ruled out leaving pages behind, so ✨Optimize Pages warns of such
  pages and asks for "Optimize them anyway" before Default goes (or
  Cancel). More memory is the fix.
- The estimates need no new constants (they time sample pages on the
  machine); schema 29 forgets the samples made with rav1e.

## Waves

| Wave | What |
|---|---|
| 1 | Find and fix why covers of photo sets show broken with no copies (a scan packed a photo folder into a `.cbz` and freed its images while testing; to check whether covers then point at what was freed). A test for it, before anything else changes |
| 2 | `koma-jpegli`: distance (bind `jpegli_set_distance`) and 4:4:4. The new copies module: cover, thumbnail, screen copy; measurements above |
| 3 | Schema 27, the worker making the new copies, serving them; reader and grids on originals; old tables gone |
| 4 | Old copy files deleted in the background; Storage and scrub updated |
| 5 | Settings: "page copies" becomes "Screen copies" (2560 or 3200), its change job deleting the old size and making the new (screen approved first, AGENTS.md) |
| 6 | The converter on libaom; rav1e and ravif removed; estimates re-measured; docs (`development.md`, README, licences) |

All waves go on one branch, each green before the next (the owner's
choice, instead of a pull request a wave).

| Wave | Status |
|---|---|
| 1 | Skipped: the broken covers were not reproduced (AVIF covers at 8, 10 and 12 bits, 50 MP, were served and drawn), and the owner saw them come back after a refresh. To look at again if seen after the rework |
| 2 | Done. `jpegli_set_distance` cannot be bound without `unsafe` (the crate keeps its `cinfo` private), so qualities are whole numbers, mapped as above |
| 3 | Done. Also: copies of a page made with another `VERSION` have their files removed when it is made again; a page too small for any copy is recorded without being read; covers show the old 720 JPEG until their page's new copies are made. The Settings select already reads "Screen copies of large pages" (2560 or 3200), ahead of wave 5's approval |
| 4 | Done. Old copies are removed only once their page's copies are made without an error (a page whose copies fail keeps showing its old ones). Schema 28 keeps the old copies' lengths for the Storage page ("Old page copies", until none is left; those listed by a catalogue already at 27 count at 0 bytes). `koma scrub` and the worker's sweep remove unlisted old-style files and copies of another version |
| 5 | Done: the owner approved the select as built in wave 3 ("Screen copies of large pages", 2560 or 3200) |
| 6 | Done, see below. Also, at the owner's request, the converter is "✨Optimize Pages" in the UI |

## Settled with the owner

1. Screen copies are a per-library setting, 2560 or 3200; changing it
   removes the old ones.
2. The converter keeps lossy AVIF as the heavy-encoding job, on libaom.
3. Covers at quality 98; thumbnails at distance 1.0 unless the owner asks
   for 98 there too.

### As built (wave 7: AVIF covers and thumbnails)

- The owner's settings: covers AVIF quality 91, thumbnails 85, both at
  speed 6 (first speed 1, thumbnails at 80, changed for the time below),
  10-bit, tune IQ, each with a JPEG at quality 90 for browsers without
  AVIF (covers' JPEG down from 98). Screen copies stay JPEG 96. Copies
  version 2; a page serves its version 1 JPEGs until it is made again.
- Measured (`koma_avif::tests::measure`, optimised, one core, heavy grain):

  | Copy | Speed 1 | Speed 4 | Speed 6 |
  |---|---|---|---|
  | thumbnail 254 x 360, smooth page | 4 KB, 1.2 s | 4 KB, 0.27 s | 4 KB, 0.06 s |
  | thumbnail 254 x 360, heavy grain | 40 KB, 4.1 to 4.8 s | | quality 85: 37 KB, 0.08 s |
  | cover 635 x 900, smooth page | 115 KB, 11.5 s | 121 KB, 2.6 s | 123 KB, 0.29 s |
  | cover 635 x 900, heavy grain | 553 KB, 20 to 21 s | | |

  Speed 1 saves about 5% over speed 6 at the same quality, at 40 times the
  time; every page has a thumbnail, so at speed 1 a library of 500,000
  pages would take days of one core. Thumbnails went to quality 85 at
  speed 6, and covers to speed 6 at 91 (92 looks no different and is a
  fifth bigger).
- The Default preset of ✨Optimize Pages is 10-bit, tune IQ too (quality 70,
  speed 6): see the wave 6 table.
- Copies version 3: covers and thumbnails are kept even when not smaller
  than their page. The owner found manga with no AVIF cover: pages already
  in WebP or AVIF (1280 x 1810, 2880 x 2161) whose cover came out bigger in
  bytes than the page, so the card showed the whole page. Only screen
  copies still have to be smaller.

