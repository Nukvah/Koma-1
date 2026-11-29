# Goals

What Koma-1 still has to do, after the prototype ([prototype/](prototype/README.md)).
Not in order and not promised yet, except the first section, which comes
first. Each becomes a plan with the owner before it is built.

The direction is in [../DIRECTION.md](../DIRECTION.md): the speed of the UI
and of every interaction, then memory, then size; desktop QHD (2560 × 1440)
first, then tablet (1600 × 2560), then phone (1216 × 2640).

## First: the UI, from the ground up

Milestone U, wave by wave: [ui-progress.md](ui-progress.md).

- Design pages first, for desktop QHD, approved by the owner before code;
  then tablet and phone. No size limit on CSS, JavaScript or pages, and any
  tool that makes the UI better and faster is allowed; the prototype's
  design pages are for reference, not a template.
- Speed measured in a browser at 2560 × 1440 on every pull request
  (`xtask/speed/speed.cjs`, shown in the budgets report); once the new UI
  exists, its numbers become budgets.
- Organising from where the books are: trash, move or rename whole
  libraries, collections, series and books (in a cosplay library:
  cosplayers, sets and variants), alone or many at once.
- The reader, made easy to control. From the prototype's audit:
  - it opens with no controls at all, and nothing says how to get them;
  - the page is three invisible buttons (left and right thirds turn, the
    middle shows the bars), so a click meant for something else turns;
  - its controls are tiny on a desktop (18 to 22 px tall, 13 px text);
  - mode, fit, direction and shift sit in the main bar beside navigation;
  - there are no visible previous and next buttons, and no page number to
    type;
  - the thumbnails cover the controls;
  - the bars cover the page;
  - "‹ series" and "close" do the same thing.

## Left from M9

- Wave 3: presets and the book converter, with kept originals and undo;
  auto-convert for new uploads, a night window with Run now.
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
