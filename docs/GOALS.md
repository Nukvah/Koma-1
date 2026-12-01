# Goals

What Koma-1 still has to do, after the prototype ([prototype/](prototype/README.md))
and its new UI. Not in order and not promised yet; each becomes a plan with
the owner before it is built.

The direction is in [../DIRECTION.md](../DIRECTION.md): the speed of the UI
and of every interaction, then memory, then size; desktop QHD (2560 × 1440)
first, then tablet (1600 × 2560), then phone (1216 × 2640).

## Done: the UI, from the ground up

Milestone U, wave by wave: [ui-progress.md](ui-progress.md). Every screen
was designed first ([UI/](UI/README.md)), approved, then built for desktop,
tablet and phone together; the prototype's UI is gone. Its speed in a
browser has budgets (`budgets.toml`, `[speed]`) and every theme's contrast
is checked, both on every pull request. What it set out to fix:

- organising from where the books are, alone or many at once (in a cosplay
  library: cosplayers, sets and variants);
- the reader, from the prototype's audit: controls from the start, visible
  previous and next, a page number to type, the bars and the thumbnails
  kept off the page, mode, fit and direction in a sheet of their own.

Open from it: a passkey made from a sign-in link; tablet layouts beyond
what the fluid pages already do.

## Left from M9

- Wave 3: presets and the book converter, with kept originals and undo;
  auto-convert for new uploads, a night window with Run now. It also brings
  pages the worker cannot decode today (AVIF) into page copies and
  thumbnails.
- Wave 4: the optimize sheet; the storage page.
- The cosplay tidy for private libraries: it finds cosplay libraries by the
  first folder of their paths, which for a private one is `~name`.
- Reading progress from an imported takeout (it is in the manifest, not
  restored yet: the worker does not write accounts.db).

## Later milestones (from the prototype's roadmap)

- Photo sets and video (M10): videos in a set played between photos; video
  thumbnails.
- Hostile formats and integrity (M11): CBR, PDF (pages extracted once,
  the file kept as the original) and fixed-layout EPUB in a sandbox; HEIC
  and JPEG XL; `koma scrub`.
- Sync and offline (M12): a change feed, the download API, OPDS, offline
  chapters.
- Ship 1.0 (M13): metrics and alerts, load and chaos tests, browser tests,
  signed images.

## Open questions

- Vertical writing in EPUBs (`writing-mode: vertical-rl`).
- ffmpeg for video thumbnails: bigger than the image budget.
- AVIF conversion is lossy: is keeping originals for a set number of days
  enough?
