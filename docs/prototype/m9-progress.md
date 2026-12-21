# M9 progress: optimize and storage

> Since the page copies rework (docs/prototype/page-copies-plan.md, wave 6), the UI
> calls the converter "✨Optimize Pages" (its buttons "✨Optimize…", Settings
> "Optimize new uploads"), and its Default preset encodes with libaom
> (`crates/koma-avif`) instead of rav1e; this page keeps what it was built with.

Where milestone 9 ([ROADMAP.md](ROADMAP.md#m9--optimize-and-storage)) stands, for
whoever picks it up next. Update this file as waves land; remove it when M9 is done.

## The plan, in waves

Each wave is a few small pull requests, each green before the next starts.

| Wave | What | State |
|---|---|---|
| 1a | AVIF page variants next to WebP and JPEG | done (PR 35) |
| 1b | Variant widths as a library setting | done (PR 35) |
| 1c | jpegli (`koma-jpegli`) against `jpeg-encoder`, measured on made-up pages; switch only if it wins | done: switched (variants version 2) |
| 1d | The worker in parallel: `--concurrency`, low priority, pages on every core with the same bytes (see [Threading](#threading)) | done |
| 1e | A worker throughput budget: pages a minute at 2 CPUs and at all of them | done |
| 2a | Roles: admin, user, guest (see [Libraries](#managed-storage)) | done |
| 2b | Koma-1 owns the library folder: `<data>/library`, nothing else writes there; no rescans, nothing guessed about outside changes | done |
| 2b′ | The import job: a folder brought in once, dry run first; hard links or copies; journaled, undoable | done |
| 2d | Originals by hash, in three pull requests (owner's choice: before 2c, so the path-based library code is replaced once) | done |
| 2d-1 | Every book's bytes in the blob store, hard-linked (an archive's file as its original, photo images as page blobs); pages, downloads and variants read from there | done |
| 2d-2 | Names and folders only in the catalogue: organising, renames, the trash and naming change rows, not files; uploads and imports store blobs; the library folder taken in once, then never read; writing `metadata.json` dropped | done |
| 2d-3 | Duplicates stored once and never reported across libraries; erased trash frees blobs nothing else needs | done |
| 2c-1 | Taking private libraries away: a user made a guest, an account removed (the warning, the trash, the guest's notice, back if made a user again) | done |
| 2c-2a | Libraries as catalogue rows (`libraries`, schema 20), owners by account id: who sees and organises a library is its row's to say | done |
| 2c-2b | Libraries made in the UI: setup's second step makes the first, `/settings` makes more (private, or shared for the admin), an empty one is removed; renamed in its settings | done |
| 2c-2c | An import goes into a library chosen first (`--into`); no default library: what the intake finds loose at the top goes into a shared library “Library” of its own | done |
| 2d-4 | One file per book: a folder of images the intake or an import finds is packed by the worker into one stored archive (CBZ, or ZIP in a cosplay library), as uploads already are; its loose images freed | done |
| 2e | Takeout: stored ZIPs under 4 GiB streamed, nothing written; checksum manifest, byte ranges; the takeout offers of 2c; the exit check (three pull requests, below) | done |
| 2F-1 | Owner's corrections: full-width pages (more covers a row), the sign-in centered; an email as a name (what comes before the @); a library's type from its name as typed, and a Books type; an empty library leads to add files; the libraries above the go menu | done |
| 2F-2 | The reader: no stray frame on the thumbnails, thumbnails before the small copies are made, the mouse wheel turns pages | done |
| 2F-3 | Cosplay: names `[Photographer] Cosplayer - Set - Variant`, a set's variants found from the names of its files; cosplay libraries counted in cosplayers, sets and variants | done |
| 3a | Presets and the book converter, with kept originals and Undo | done (see [The converter as built](#the-converter-as-built)) |
| 3b | Auto-convert new uploads; a night window with Run now | done |
| 4a | The optimize sheet: per series, collection, selection or library; estimates per preset from sample pages; a before-and-after compare | done (see [Estimates and storage as built](#estimates-and-storage-as-built)) |
| 4b | The storage page; README, roadmap and docs | done |

## Decisions already taken

- **AVIF encoder:** `ravif` on rav1e, pure Rust. The image builds rav1e's
  assembly (`--features asm`, `nasm` in the Dockerfile for x86_64); tests
  run without it. BSD-2-Clause is allowed in `deny.toml` for it.
- **AVIF variants:** quality 70, speed 10, one thread per encode (pages run
  in parallel from wave 1d). On a made-up
  1440-wide line-art page speed 10 took 0.8 s against 4.1 s for speed 6,
  for a file 13% bigger that is still smaller than the WebP one. The
  converter (wave 3) uses the presets' speed 6.
- **Covers** stay WebP and JPEG: another `<source>` on every card costs the
  library page's 15 KiB budget.
- **Kept originals** (owner's choice): kept like the trash. The admin picks
  7, 14, 30 or 90 days or until removed, 30 by default; Undo works while
  they are kept, and the storage page shows them and can free them early.
  Reuse the trash's keep-time setting pattern (`curate.rs`, `/trash`).
- **ffmpeg** is M10's question. Recommendation for then: video thumbnails
  only when ffmpeg is present, through an optional separate media image.

## How 1a and 1b work

See [development.md](../development.md#page-variants). In short:

- `variant_pages.formats` (bits 1 JPEG, 2 WebP, 4 AVIF) says which formats a
  page's variants were tried in; `variant_pages.widths` (bits 1 720, 2 1080,
  4 1440) which widths they were made for. Catalogue schema 16 (17: see
  below), accounts
  schema 4.
- `variants::run_job` does, per book: new pages (`make_some` at the widths
  wanted), old pages lacking AVIF, old pages lacking a thumbnail, pages made
  for other widths than wanted now (`other_widths`). `scan::run_jobs` queues
  books for each of these once the queue is empty.
- The library setting goes through the usual path: `POST /settings` queues a
  `SettingChange` in accounts.db (with `widths`), the worker writes it into
  `library_settings`.

## Wave 1c: jpegli measured

Made-up pages drawn at 2880 x 4320 and brought down with Lanczos3 as the
worker does: gray line art with screentone and text-like strokes, a flat
colour page with gradients, a photo-like page with grain. `jpeg-encoder` at
today's settings (quality 82, optimised Huffman tables) sets a SSIMULACRA2
score; jpegli's quality was searched for the same score or better. Every
file was decoded with libjpeg-turbo, as browsers do.

| Page | Width | jpeg-encoder KB | jpegli KB (progressive) | Size | Encode time |
|---|---|---|---|---|---|
| gray line art | 1440 / 1080 / 720 | 438 / 286 / 147 | 411 / 266 / 139 | −6% | −35% |
| colour | 1440 / 1080 / 720 | 237 / 159 / 88 | 180 / 105 / 62 | −24 to −34% | −30% |
| photo-like | 1440 / 1080 / 720 | 219 / 96 / 31 | 164 / 61 / 21 | −25 to −36% | −33% |

- Gray pages gain only through progressive mode; baseline jpegli is the
  same size there.
- Binary: about +0.2 MB (encoder, static, stripped). The 40 MiB budget is
  far off.
- Build: jpegli is C++ (libjxl 0.10.2 through `jpegli-sys`, with highway),
  built with CMake.
- The IJG notice stays: jpegli is built against libjpeg-turbo's
  `jpeglib.h` and `jmorecfg.h`, under the IJG licence. libjxl (BSD-3-Clause)
  and highway would join the notices.
- `jpegli-sys`'s errors unwind through the C++ code (`resume_unwind` in
  `extern "C-unwind"`).
- Switching raises `variants::VERSION`, which makes every copy again in
  every format, AVIF included: hours to days of worker time on a large
  library. JPEG is the reader's last choice after AVIF and WebP, so the gain
  is disk, not what readers download.

**Switched (owner's choice).** One quality for every page: at 85,
progressive, each made-up page scored at least as well as `jpeg-encoder`'s
at 82 (worst −0.1):

| Page | Size against `jpeg-encoder` 82 | SSIMULACRA2 |
|---|---|---|
| gray line art | −6 to −7% | +0.0 to +0.2 |
| colour | +9 to +12% | +8 to +13 |
| photo-like | −25 to −36% | −0.1 to +1.2 |

`jpeg-encoder` scores low on flat colour (its 4:2:0 chroma on saturated
edges): to look as good, a colour page costs a little more, but looks far
better than before. 84 would save 2 to 3 points more on gray and photos
while losing up to 0.7 on gray.

- `koma-jpegli` wraps the `jpegli` crate: no `unsafe` of its own, libjpeg
  errors caught at its one function.
- `variants::VERSION` is 2: the worker makes every page again (all formats,
  thumbnails included), and removes each page's version 1 files as it goes.
- The Alpine stage installs `cmake`, `make` and `g++`; libstdc++ is linked
  statically into the musl binary.
- README: jpegli (libjxl) and Highway notices; the IJG one stays.

### Found on the way: thumbnails of colour pages

With optimised Huffman tables `jpeg-encoder` writes a baseline JPEG with one
scan per component, and its quantisation tables after the frame header. Both
are allowed; browsers and libjpeg-turbo read the files right. zune-jpeg
0.5.15 (`image`'s JPEG decoder) misreads them in colour (nearly black and
green), and jpegli's decoder refuses them. Koma decoded only one of its own
JPEGs: the 720 copy, to add thumbnails to pages made before thumbnails were
(PR 34). Those thumbnails are now made from the 720 WebP; schema 17 drops
every thumbnail row so the worker makes them again, and stale thumbnail
files are replaced. Thumbnails a browser already cached keep their old URL
for a year (the URL changes only with `VERSION`).

## Threading

Owner's decision (manifesto, principle 10): work that can run in parallel
does, on every core the worker is given; 2 CPUs and 1 GB is the floor every
release must still meet, not the target. Until now the worker did one book,
one page and one encode at a time, and the `nice 19, ionice idle` the
manifesto promised was not done.

What changes, in order:

1. **Pages in parallel (wave 1d).** The variants job runs up to N pages at
   once, N from `--concurrency` / `KOMA_CONCURRENCY`, by default
   `std::thread::available_parallelism()` (which follows the container's CPU
   quota). Each page is still encoded on one thread, so every copy comes out
   byte for byte as now: no `VERSION` change, nothing made again. The
   catalogue keeps one writer: encoder threads hand finished pages to the
   thread holding the connection, which writes blobs' rows as now (blobs can
   be written by the encoder threads). A page's decoded pixels are its
   biggest cost, so N is also capped by memory: a page starts only while the
   decoded sizes of the pages in flight (from each page's stored width and
   height) fit a memory budget for the worker. A manga page (about 8 MP,
   24 MB as RGB) runs many at once; a 64 MP photo (`Limits::max_pixels`,
   about 190 MB) may run alone on the 1 GB floor. Capping by
   `Limits::max_alloc` (512 MiB a page) instead would allow only one page on
   the floor.
2. **The worker yields to `serve`.** Lower the worker's CPU and I/O priority
   at start (nice 19, idle I/O class), so more worker threads never slow a
   reader down. The workspace forbids `unsafe` outside `koma-webp`:
   `rustix` has a safe `setpriority`, not `ioprio_set` (see "As built").
3. **Budgets.** The 2 CPU / 1 GB checks stay as they are, as the floor. Add
   a measure of worker throughput (pages a minute on a made-up library) at 2
   CPUs and at all the runner's cores, and a budget that it grows with them.
4. **Within one encode (converter, wave 3, and M10 photo sets).** Not for
   variants: ravif sets as many AVIF tiles as threads, so the bytes would
   depend on the machine and files grow a little. Where one huge page is
   the whole job (a 50 MP photo converted at speed 6), use threads inside
   the encode with a fixed tile count, and the owner's `rav1e-fae` patch,
   whose parallel loop filters give the same bytes as one thread. Measure
   then; it needs rav1e's threading on and a tile count ravif does not take
   from its thread count.

**As built (1d).**
- `--concurrency` / `KOMA_CONCURRENCY` on `worker` and `scan`: `auto` (one
  per CPU, `available_parallelism()`) or 1 to 1024 pages at once.
- The memory budget is half the cgroup's limit (else the machine's memory);
  a page counts twice its decoded pixels (3 bytes each), one of unknown size
  as the largest allowed, and one page always runs.
- A job the worker died on (its second attempt on) runs one page at a time,
  so `give_up_page` still gives up the page that kills it.
- A decoder or encoder that panics is that page's error, not the worker's
  end.
- Priority: nice 19 at the worker's start, before any thread. The idle I/O
  class is not set: `ioprio_set` has no safe wrapper (`rustix` lacks it, the
  `ioprio` crate pulls in `nix`), and with no class set Linux gives a nice 19
  thread the lowest best-effort I/O priority anyway. Between containers,
  CPU goes by weight, not nice: https://nukvah.github.io/koma1/docs/maintenance/ gives the worker
  `cpu_shares: 256`.
- **Found: AVIF tiles followed the machine.** Without its `threading`
  feature, ravif still cut each picture into as many tiles as
  `available_parallelism()`, encoded one after another: AVIF bytes depended
  on the CPUs of the machine making them, and were a little bigger
  (251,826 bytes in one tile against 253,117 in four, on a made-up page).
  `encode_avif` now asks for one thread, so one tile. No `VERSION` change:
  version 2 is not deployed anywhere yet.
- `tests/parallel.rs`: one page at a time and four at once make the same
  rows and bytes. AVIF is slow in test builds (no assembly: about 25 s for a
  page 1440 wide), so its pages are just over 720 wide.

Consequences: step 1 changes no output, so the library is not made again for
it. `VERSION` 2 (wave 1c) makes every page again anyway: landing 1d before
that is deployed lets that remake run on every core.

Code that says "one thread" today, to update with step 1: `variants::run_job`
(the page loop), the `AVIF_QUALITY` / `AVIF_SPEED` comment in
`crates/koma/src/variants.rs`, `scan::run_jobs` (one job at a time), and
docs/development.md (page variants).

## Managed storage

Owner's decision (manifesto, principle 9): Koma-1 keeps the books, stored by
hash where nothing else writes; plain files come back through takeout. No
folder is mounted for Koma-1 to follow: what came from outside comes in once,
by import.

**What it removes.** Koma-1 no longer guesses what changed while it was not
looking: no rescans to find changes, no stable ids through outside renames
and moves (`scan.rs`'s matching, `tests/stable_ids.rs`), no grace period for
missing folders. Every change is one Koma-1 made, in the journal. The
periodic scan becomes `scrub`: rehash and repair.

**What changes.**
- Originals are blobs (`blobs/ab/<hash>.<ext>`), next to the variants. Zero
  copy serving stays: a stored CBZ is still a file to `sendfile()` a byte
  range of.
- A book is a catalogue row pointing at its original's hash, with its
  library, folder and file name. Organising and the naming standard (M6, M7)
  edit rows; the journal records old and new rows; the trash is rows with a
  date, and their blob goes when no row points at it after the keep time.
- Uploads (M8): `filing.rs` stores into the blob store instead of moving into
  `/library`.
- The converter (wave 3) gets simpler: a converted book is a new blob, the
  book row points at it, the old blob is the kept original; Undo points back.
- Identical books, uploaded twice or in two libraries, are stored once.

**Import (2b′).** A job the admin starts (from the server's shell) reads a
mounted folder once, with today's reading of folders and names. Its dry run
says how many books, whether hard links will work or why not ("the folder and
/data are separate mounts"), and the space a copy would take. Then it stores
each book: `link()` when the folder is on the
same mount as `/data`, a copy otherwise (`link()` fails across mount points,
two Docker bind mounts included, with `EXDEV`). A hard-linked file is still
the user's: one edited in place changes the stored book, which `scrub` finds
by its hash.

**No upgrade path (owner's decision).** There are no installs: the only
library holds test books. Managed storage starts from an empty catalogue, and
test books are imported again. Its catalogue schema can start over too:
older catalogues are dropped and rebuilt, as those before schema 7 were, so
no in-place migration is written for it.

**Libraries (owner's decision).** A library is a catalogue row, not a
folder: name, kind (manga, comics, cosplay: how names are read, the reading
direction) and either an owner (an account id) or shared. The folder rules
of `libraries.rs` go: the default `""` library for books loose at the top,
`~name` folders for private libraries, the kind read from the folder name.
- Setup (`docs/prototype/design/setup.html`): after the admin's account, a second step
  makes its first library, private by default with "shared" as a choice;
  until then every page leads there, as for the account today. Then the
  library page offers upload, or import into it.
- Roles (owner's decision), replacing `reader` and `curator`. The read-only
  role is "guest", not "reader": the reader is the page-reading screen. One rule
  under them: a shared library is the admin's to keep, a private one its
  owner's.

  | | Admin (one) | User | Guest |
  |---|---|---|---|
  | Read and download shared libraries | yes | yes | yes |
  | Make, organise and set up shared libraries (upload, import, rename, move, edit, convert, settings) | yes | no | no |
  | Own private libraries and do anything in them (upload, rename, move, edit, convert, takeout) | yes | yes | no |
  | Take out a shared library | yes | no | no |
  | Add and remove accounts, make guests users and users guests | yes | no | no |

  - A private library is seen by its owner alone; the admin does not see
    others'.
  - Every account after the admin starts as a guest.
  - The admin hands the role to any account, a guest included, and becomes
    a user, in one step. There is always exactly one admin, who cannot be
    removed or demoted any other way.
  - Import reads a folder on the server, so it is the admin's, into a shared
    library or the admin's own; users add books by upload.
  - `curate::may_organise` becomes: the library is the viewer's own private
    one, or it is shared and the viewer is the admin.
  - accounts.db schema 5 renames the roles in place (a reader becomes a
    guest, a curator a user): one statement, and test accounts and passkeys
    are kept, where starting over would have lost them.
- Taking libraries away (owner's decision). Nothing is deleted outright:
  - Making a user a guest: if they have private libraries, the admin is
    warned first, with how many and their size (never what is in them):
    they go to the trash for the keep time. The guest is told at next
    sign-in that they were made a guest, until when their libraries are
    kept, and offered a takeout of them meanwhile. Made a user again before
    the keep time ends, they get them back from the trash.
  - Removing an account: its private libraries go to the trash for the keep
    time the same way, and its owner is offered a takeout first.
  - **Built (2c-1).** `/users/role` and `/users/remove` answer first with
    the warning (`pages::Ask`: libraries, series, size, the keep time) and
    act on `confirm=yes`. The trash is one ordinary `trash` change of the
    admin's (`Catalog::owned_series` gives the series). Making a user a
    guest records it in accounts.db (`meta`, `demoted/<id>`:
    `accounts::Demotion`); the guest sees `pages::demotion_notice` on `/`
    and `/account` while the trash keeps them; made a user again, an `undo`
    of that change is queued and the record goes. The takeout offers wait
    for 2e. Until 2c-2 private libraries are still `~name` folders.
- Every upload and import goes into a library chosen first.
- A book stored once for two libraries is never mentioned to anyone: saying
  "already there" across accounts would tell what is in a private library.
  Duplicates are only reported within the library being added to.

**Other apps (owner's decision).** Two ways out, nothing else: takeout, for
everything at once, and OPDS (M12), for reader apps, one book at a time and
always current. No mirror folder, no WebDAV; nothing outside Koma-1 sees the
stored files. Takeout's resumable downloads and M12's download API share the
same byte ranges.

**Takeout (2e).** The plan of a takeout puts books into chunks of under
4 GiB (classic ZIP, stored: books are compressed already), in library and
series order, with fewer than 65,535 entries each; a book bigger than a chunk
gets a chunk of its own, in ZIP64. In each chunk: the folder tree with the
standard names and each book's `metadata.json` (edits included). A manifest
lists the chunks, their files and BLAKE3 hashes. Chunks are streamed, not
written to disk first: their layout is fixed when planned (CRC-32s computed
then by the worker), so each can be served with byte ranges and resumed.
`download.rs` streams whole downloads today, without ranges: ranges are new
here, and M12's sync API wants them too. `archive::zipout` (M8) writes ZIP
and ZIP64 already.

Decided with the owner (2e):
- **Nothing written on the server.** A takeout takes compute and a little
  memory, never disk: making one saves only its plan (which books go in
  which chunk, under which path); each chunk is a stored ZIP made while it
  is downloaded (`zipstream::Layout`), from the blob store. Every book is
  one file (2d-4), so a chunk holds book files and their `metadata.json`.
- **Resumable.** Each original's CRC-32 is kept in the catalogue (schema
  21), so every header of a chunk is known without reading a byte and any
  byte range is sent at once.
- **Kept 7 days.** A takeout can be downloaded for 7 days; meanwhile the
  blob store keeps its books' bytes even if they are erased.
- **Reading progress goes in**: the taker's own, never anyone else's (the
  admin taking out a shared library gets only the admin's).
- **Who.** The admin takes out anything; a user their private libraries; a
  guest only one who was made a guest and had private libraries, those
  libraries, while the trash keeps them.
- **Downloads are not takeouts**: reading copies for anyone who may read a
  library, guests too. A book downloads as its file, a series as one ZIP
  of its books made while it is sent (`/d/s/<series>`), both resumable.
- **PDF and CBR** (M11): pages extracted once at ingest, the fastest to
  serve; the file kept as the book's original, for downloads and takeouts.

The 2e pull requests:

| Wave | What | State |
|---|---|---|
| 2e-1 | CRC-32 per original (schema 21); `zipstream`: a stored ZIP laid out from the catalogue, any byte range written at once; byte ranges on book downloads; a series download | done |
| 2e-2 | Takeouts: the plan (chunks under 4 GB), the chunks streamed with `metadata.json`, progress and a manifest, the 7-day keep, who may take out what, the offers of 2c | done |
| 2e-3 | A takeout imported back (`koma import` of the unpacked parts: libraries made as they were, books checked against the manifest); M9's storage exit check (`tests/takeout.rs`). Reading progress in the manifest is not restored yet | done |

**Exit check.** A made-up library imported by hard links takes no new space
for originals; its takeout, imported into an empty Koma-1, gives the same
books (hashes), names and metadata.

## The next pull requests

One pull request a row, each green and leaving Koma-1 working, in this
order. Each screen that is new or changed gets its design page in
`docs/prototype/design/` first, in the same pull request (the roadmap's "design
before build").

1. **1d, parallel worker** and **1e, its throughput budget** (both done):
   `cargo xtask budgets` times `koma scan` on two books of 16 made-up pages
   at 2 CPUs and at all of the runner's; with all of them it must keep at
   least 0.75 of them busy (0.87 on a 4-CPU machine, where it made 47 pages
   a minute at 2 CPUs and 84 at 4). A first version held the speed-up per
   CPU to 0.7, and failed at 0.68 on GitHub's x86_64 runner, whose 4 CPUs
   are 2 cores with hyperthreads: the share of CPUs kept busy does not
   depend on that. `scan: done` now logs `cpu_ms`. Books still run one after another, so small books scale less well:
   to look at if photo sets of a few images (M10) turn out slow.
2. **2a, roles (done).** `Role` is admin, user, guest; a new account (added
   by the admin, made by a sign-in proxy or by `koma account link`) is a
   guest; the admin hands the role to any account and becomes a user. One
   rule, `curate::may_organise`, also used for library settings: a shared
   library is the admin's, a private one (still a `~name` folder until 2c)
   its owner's if a user or the admin. A guest still sees what is in its
   `~name` folder, read-only, until 2c takes private libraries from guests.
   The organising pages' script keeps its name, `curator.js`, and its budget
   "Curator pages JS".
3. **2b, Koma-1 owns the library folder (done).** The library is
   `<data>/library` (`cli::Paths::in_data`); `--library`, `KOMA_LIBRARY`
   and `--rescan` are gone, and one volume holds everything. The worker
   indexes once at start, then carries out settings and changes, and runs
   the jobs they call for at once (page copies of an upload, a library's
   new widths), where it used to wait for the next rescan. Nothing is
   guessed about outside changes: `Catalog::gone_match` and the 30-day
   grace period went, with `tests/stable_ids.rs`; a book found at a new path
   is a new book, one that vanished is forgotten when the scan ends.
   Koma-1's own moves keep ids through the journal (`Catalog::relink`).
   **2b′, the import job (done):** `koma import <folder>` prints the plan:
   each book new, already there (by its bytes) or with its place taken (a
   “(2)”), whether hard links work and why not (two mounts; another user's
   files under `fs.protected_hardlinks`), and the space copies take.
   `--apply` queues it under the admin's name; the worker places each book
   (a hard link, else a copy), indexes and journals it, and undo sends the
   books to the trash. The folder is only read. Started from the server's
   shell only (`docker compose exec worker /koma import …`): a page to start
   one from the browser would take a server path from a form, so it waits
   for a reason. The folder's layout is kept, top-level folders being
   libraries, until 2c lets an import go into a library chosen first.
   **Order changed (owner's choice): 2d before 2c.** Both rewrite how a
   book's library is found (from its folder path, in some 60 places); with
   2d first, books get their library, folder and name as catalogue columns,
   and 2c then adds what was decided (the setup step, the library pages,
   owners by account id, the demotion flow) without folder rules to keep.
4. **2c, explicit libraries.** A `libraries` table (name, kind, owner
   account or shared, the settings now in `library_settings`); series point
   at a library id, and `libraries.rs`' folder rules go. Setup's second
   step; pages to make, rename and remove libraries (shared ones the
   admin's, private ones their owner's). Making a user a guest, or removing
   an account, sends their private libraries to the trash with the warning
   and the notice; the takeout offer waits for 2e.
5. **2d, originals by hash.** Books point at their original's blob; folders
   and names live only in the catalogue, so `organise.rs` and `rename.rs`
   change rows, and the journal records rows. The trash keeps rows; a blob
   goes when nothing points at it after the keep time. A book already
   stored is stored once, and never reported across libraries. Pages are
   served from the blob as they were from the file.
6. **2e, takeout.** Byte ranges in `download.rs` (shared with M12); the
   takeout job, its chunks and manifest; the takeout offers of 2c; import
   reads a takeout. M9's storage exit check: a library imported by hard
   links takes no new space; its takeout, imported into an empty Koma-1,
   gives the same books, names and metadata.

Then wave 3 (the converter, on 2d's blobs) and wave 4.

Why 2b before 2c and 2d: owning the folder first keeps every M6 to M8
feature working unchanged, and deletes the guessing code early; 2c and 2d
then change how libraries and names are kept, one at a time.

## Notes for the converter (wave 3)

- jpegli's JPEGs decode right with `image`; version 1 ones (from
  `jpeg-encoder`) did not in colour (see above). Test pages are still made
  with `jpeg-encoder` (a dev-dependency).
- The converter needs to decode AVIF pages (to check each written page).
  Done ahead of wave 3: `variants::decode` reads AVIF through `avif-decode`
  on `rav1d` (BSD; `zenavif` is AGPL), so AVIF pages get page copies,
  thumbnails and a cover colour; schema 23 retries those given up on.
- Lossless preset: `koma-webp` has lossy encoding only; add a lossless
  function there (libwebp's `WebPEncodeLosslessRGB`).
- A converted book is a new file with new page hashes: write it to a
  temporary file, check every page, store it as a blob and point the book at
  it through the journal, so it keeps its id and progress; the old blob is
  the kept original (see [Managed storage](#managed-storage)).

## The converter as built

Waves 3a and 3b, in one pull request. The code is `convert.rs` (the
worker's side) and `optimise.rs` (the pages and settings in `koma serve`).

- **Presets.** Default: AVIF at quality 70, speed 6, one thread per page,
  gray pages as gray (4:0:0 in look: flat chroma, BT.601, full range).
  Lossless: WebP lossless (`koma_webp::encode_lossless_rgb`/`_rgba`) of PNG
  and BMP pages only; JPEG, WebP, GIF and AVIF pages are lossy or animated
  already and stay. AVIF pages are never encoded again; JPEG XL is left (not
  decoded yet).
- **Per page.** A page is converted only if its new bytes are smaller. Each
  one is read back: AVIF the same size, gray if the page was, a mean
  difference of at most 12 per channel; lossless WebP every pixel equal. A
  page that fails a check, or whose encoder panics, stays as it is and is
  logged (`convert: page left as it is`).
- **Per book.** Pages run in parallel under the variants' memory budget.
  Each finished page is recorded (`convert_pages`), so a stop goes on where
  it was. The new file is every member of the old one in order (pages under
  their names with the new extension, `ComicInfo.xml` and the rest as they
  are), all stored, written to a temporary file in the blob store, then read
  back and every page checked against its hash. The book is checked again
  (not changed, trashed or converted meanwhile), the file committed, and the
  book pointed at it with its new pages in one transaction: id, place,
  details and readers' progress stay. Its page copies are made again.
  Left as they are: EPUBs, CB7s and RARs (only CBZ/ZIP for now), books
  still stored as loose pages, books converted already (Undo first), and
  books where no page gets smaller.
- **Kept originals.** `kept_originals` and `kept_pages` hold the book's old
  file and pages; the blob is kept from `free_unused`. Kept 7, 14, 30
  (default), 90 days or until removed, set on Jobs; expired with the trash.
  Undo (on the change, from Jobs) puts the old file and pages back, bit for
  bit, while the original is kept and the book still has the converted file.
- **The change.** `convert` ops in accounts.db: `{books, preset}` from
  Convert pages (a series' ⋯ menu, or its select mode), or `{after, preset}`
  for a library's new uploads (the books the upload op added). The worker
  takes one up into `convert_queue` (state `queued`), then converts a book
  at a time when no other job waits; progress is in pages. Pause, Resume and
  Cancel work as for other changes; what was converted before a cancel stays.
- **Night window.** One for the server, in the admin's browser's time when
  set (hours and the UTC offset are stored). Outside it a conversion waits
  (`waiting for the night window, 01:00–06:00`); Run now (control `now`)
  starts it at once. A window closing mid-book stops between pages.
- **New uploads.** A library's editor has "Convert new uploads": Off or a
  preset (accounts.db setting `convert/<folder>`, kept at once). The upload
  and its conversion are queued together.
- **Audit fixes, in the same pull request.** Page copies that failed are
  tried again after 1, 2, 4 and 8 days (`variant_failures`), or at once with
  "Try failed pages again" on Jobs. JPEG XL pages are logged as served as
  they are, not as failures. A job that fails on a disk error is released,
  not counted as an attempt, and the worker looks again in five minutes; a
  job that made progress has its attempts reset, so a slow job killed now
  and then is not given up on. Jobs shows the page copies: made, waiting,
  failed (with why) and served as they are.
- **Not done here.** The optimize sheet with estimates and a compare, and
  the storage page (wave 4, below); CB7/RAR and EPUB conversion.

## Estimates and storage as built

Waves 4a and 4b, in one pull request, from the design pages
[organise/Optimize.html](../UI/organise/Optimize.html) and
[settings/Storage.html](../UI/settings/Storage.html). The code is
`preview.rs` (bits per pixel and the preview, both sides; was `estimate.rs`), `optimise.rs` (Convert pages) and
`storage.rs` (the Storage page).

- **Scopes.** Convert pages takes the books picked on a series (`b=…`), a
  series (`s=`), a collection (`l=<folder>&c=<collection>`) or a library
  (`l=<folder>`); a switch at the top moves between those that apply. Only
  books the viewer may organise and can see are counted. A library's
  toolbar has "Convert…" next to Organise.
- **Bits per pixel, not estimates** (schema 28, replacing the sample
  estimates of schema 25). Each preset shows the bits per pixel of the
  pages it would convert (their bytes × 8 ÷ their pixels, read from the
  catalogue, nothing converted), and the books are listed heaviest first,
  each with a tick box (all ticked) and quick picks (above 4, 2 or 1 bpp,
  or all); only the ticked books are converted (`only` and `pick` in the
  form). The heavier a page for its pixels, the more there is to take off.
  The converter's own check still leaves any page that would not get
  smaller.
- **Preview** (`preview.rs`). The heaviest pages for their pixels (a
  quarter megapixel or more) in a strip; the one picked at 1:1, one pixel
  of the page to one of the screen, in a window: as it is left of a line,
  as the preset makes it right of it. Dragging moves around the page (the
  arrow keys too) and the line; where the page is let go, the part in view
  is asked for again. `koma serve` does not encode: the page asks
  (`/convert/preview`, which puts the part in the accounts.db setting
  `convert-previews`, a 15-second lease renewed as the page looks every
  quarter second, at most 8 parts), the worker encodes it on its
  quarter-second look with the preset's encoder (on every thread: someone
  waits) and keeps the last 64 parts in `convert_previews`, served by
  `/convert/preview/part`. Only while the worker is idle: during a scan or
  a conversion the part waits. Measured, release build, 4 threads: a
  800 × 600 part in AVIF about 1.2 s; a 1500 × 900 one about 2 s.
- **Converted books.** `converted` (schema 25) keeps each converted book's
  bytes before and after, after its original is freed, so the savings stay
  known; filled from the converter's queue for books converted before.
- **Storage** (`/storage`, admin): the data drive's use and what takes it
  (books, page copies, kept originals, trash, catalogue), saved by
  converting and by storing once, each library's books and savings, the
  five biggest books not converted (`?all` for fifty), the trash. Kept
  originals are listed per conversion, each freed early with "Free now…"
  or all at once (a `free-kept` change, journaled); the keep time moved
  here from Jobs, whose converter card links to it.
