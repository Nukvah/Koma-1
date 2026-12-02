# M11 progress: hostile formats and integrity

Where milestone 11 ([ROADMAP.md](ROADMAP.md#m11--hostile-formats-and-integrity))
stands, for whoever picks it up next. Update this file as waves land.

Goal: every remaining format, without letting a bad file hurt the server.
Exit: a corpus of malformed archives crashes no more than its own job.

## The plan, in waves

One pull request per wave, each green before the next starts. New screens
are designed first and approved by the owner before code (AGENTS.md); this
milestone has none planned (it changes what the worker can read, not what
the UI shows).

| Wave | What | State |
|---|---|---|
| 1 | The sandbox: `koma decode`, the binary run again as a child with no network, no files but the one it reads, and caps on memory, CPU time and output; the worker reads a hostile format only through it, so a crash, a hang or a blow-up fails that book, not the worker. CB7 (ingest and uploads) goes through it first | done |
| 2 | CBR: read with `rars` in the sandbox; its pages extracted once into the blob store at ingest, like a CB7's; the `.cbr` kept as the book's original (downloads, takeouts). Uploads and imports take CBR | done |
| 3 | PDF: read with `hayro` in the sandbox; a page that is one picture (a scan) keeps that picture, any other page is drawn once as an image; the `.pdf` kept as the original | done |
| 4 | Fixed-layout EPUB: a book whose every page is one picture is read as a comic (its pictures in spine order); any other stays in the EPUB reader | done |
| 5 | JPEG XL pages decoded (`jxl-oxide`), so they get page copies and thumbnails, with the offer to optimise them to AVIF | done |
| 6 | Integrity: `koma scrub` (re-hash every blob, remove page copies of pages no longer in the library, check the journal against the disk); every parser fuzzed in CI; the exit check, a made-up corpus of malformed archives | **next**, not started in code |

## The libraries

Each one pure Rust and under a licence `deny.toml` already allows, so the
binary stays one static file with nothing new to install:

| Format | Crate | Licence | Why |
|---|---|---|---|
| RAR (CBR), RAR 1.5 to 7 | `rars` | Apache-2.0 | pure Rust; the C `unrar` is under its own non-free licence |
| PDF | `hayro` | Apache-2.0 or MIT | pure Rust, renders what Chrome and Firefox render; its author says timeouts and out-of-memory are still possible on hostile files, which is what the sandbox is for |
| JPEG XL | `jxl-oxide` | MIT or Apache-2.0 | pure Rust |

HEIC has no pure-Rust decoder: `libheif` with `libde265` is C under
LGPL-3.0, which a static binary can only use if it ships its object files for
relinking. The owner decided against it for now: HEIC pages are not read.

## How wave 1 works

See [development.md, The sandbox](../development.md#the-sandbox): the child
opens its file, caps itself (rlimits), installs a seccomp filter, and streams
framed members; the parent checks every frame and kills it on time.

## How wave 2 works

A CBR is read like a CB7: in the sandbox, once, every page and its
metadata into the blob store. An upload is read whole in the sandbox first
(it must hold pages) and filed as it is, not rewritten. RAR 1.3 to 7 are
read (`tests/cbr.rs` checks RAR 1.5, 2.9, 5 and 7, solid and not, made by
`koma_fixtures::rar`), encrypted ones fail, and a dictionary over 512 MiB is
refused.

## How wave 3 works

See [development.md, The sandbox](../development.md#the-sandbox). A PDF is
read once at ingest: scans keep their own JPEG (the same bytes), other pages
are drawn at 2,400 pixels on the longer side, as PNG. An upload is only read
through in the sandbox (every page's contents parsed, nothing drawn), since
ingest draws it right after. A PDF's time and memory caps grow with its
size; one cut off (no `%%EOF` at its end) or encrypted fails.

## How wave 4 works

See [development.md, EPUB](../development.md#epub). Whether an EPUB is a
comic is decided by its pages, not its layout flag: every spine document
only one picture and no text. Such a book is pages, in the page reader; a
fixed-layout book with text in it is read as text rather than refused.
Nothing here decodes anything new, so it is not sandboxed: the pictures are
read like a CBZ's pages.

## How wave 5 works

JPEG XL pages are decoded on the worker like AVIF ones, not in the
sandbox: `jxl-oxide` is safe Rust, its size is checked before decoding and
its allocations are capped, and a panic is caught as the page's error. So
they get page copies and thumbnails, and the book converter makes them AVIF.
Browsers that cannot show JPEG XL are given the largest copy in its place.

## Wave 6: picking it up

Waves 1 to 5 are done (PR 89: waves 1 to 3; PR 90: waves 4 and 5). Wave 6
is next, for whoever takes over. What was worked out before stopping (a
first draft of `scrub.rs` along these lines, not built or tested, is in the
project's files, `m11/scrub.rs`):

**`koma scrub`.** Today it is a stub (`Command::Scrub` in `cli.rs`, a log
line in `lib.rs`). The plan:

- It takes `--data` like `scan` and holds the worker's lock
  (`open_for_writing` in `lib.rs`), so it runs with the worker stopped:
  freeing blobs while the worker stores one would lose it. If the worker
  holds the lock it says so and exits 1.
- First `blobs::free_unused(data, catalog)`: it already removes blobs no
  book needs and page copies of pages no longer in the library
  (`Catalog::forget_unused_variants`, `used_hashes`, `BlobStore::sweep`).
- Then it reads every content blob again (`blobs/ab/<hash>.<ext>`, one
  dot; page copies, `<hash>.<width>.v<n>.<format>`, are named after their
  page and skipped) and checks its BLAKE3 against its name. A mismatch is
  a book changed in place (an imported file is a hard link to its blob) or
  a bad disk. It is logged with the books it touches (a new
  `Catalog::books_using(hash)`: books whose original, a page, a video or a
  chapter has that hash, library and trash) and **not changed**.
- Every hash in `used_hashes().0` with no blob on disk is logged as
  missing, with its books.
- "The journal against the disk": changes left running or paused
  (`Catalog::unfinished_ops`) are counted and logged; the worker takes them
  up when it starts. The library folder is not checked: it is taken in
  once and may be deleted after (running.md), so the blobs are the truth.
- One summary line (`scrub: done`, blobs, bytes, changed, missing,
  unfinished, ms); exit 0 when clean, 3 when something changed or is
  missing, like `scan`.
- Tests: a data folder from `koma::scan::scan` on a made-up library; flip a
  byte of a page blob and of an original, delete one, add an orphan copy;
  scrub finds each and frees the orphan.

**Fuzzing.** `fuzz/fuzz_targets/` has targets for ZIP, 7z, EPUB, metadata,
names, page sizes, variants, video headers and WebAuthn; CI runs each for
60 s seeded from the made-up library (`.github/workflows/ci.yml`, job
`fuzz`). Add: `rar` (`rars` reading in memory, as `sandbox::rar` does),
`pdf` (`koma::pdf::pages` on the bytes, `check` true and false), `jxl`
(`variants::decode` on JPEG XL bytes), `epub_picture`
(`epub::only_picture`), and `sandbox_frames` (the parent's frame reader,
`sandbox::frames`, made `pub(crate)` or tested through a `#[doc(hidden)]`
wrapper). Seed them from `koma_fixtures::rar::write`,
`koma_fixtures::pdf::write` and a `zune-jpegxl` page.

**The exit check.** A test (say `tests/malformed.rs`) that writes a made-up
library of hostile books: cut and garbage CBZ, CB7, CBR, PDF and EPUB; a
ZIP bomb (a tiny deflated page claiming gigabytes); members claiming sizes
they do not have; a PDF with a page tree that loops; an EPUB whose spine
points at itself; and a sandbox check that hangs and one that eats memory
(`koma decode check-hang`, `check-memory`). One scan must finish, index
the good books, fail each bad one with a reason, and leave the worker
running. Then M11's exit is met.

## Decisions already taken

- **No HEIC for now** (M11): no pure-Rust decoder exists, and the C one
  would bring LGPL relinking duties to the static binary.
- **Extracted once, the file kept** (M9): a CBR's or a PDF's pages are put in
  the blob store at ingest, so serving them is as fast as a CBZ's; the file
  itself stays the book's original.
