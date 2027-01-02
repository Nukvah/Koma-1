# Development

## Layout

| Path | What |
|---|---|
| `crates/koma` | The `koma` binary and its library: CLI, server, archives, catalogue, scan |
| `crates/koma-fixtures` | Made-up test material: PNG pages, zip and 7z writers, a test library |
| `crates/koma-av1` | One AV1 frame decoded for a video's thumbnail: rav1d on one thread behind one safe function, run only in the sandbox's child |
| `crates/koma-windows` | What the server asks of Windows: the sandbox, the service, the machine's figures. Empty elsewhere |
| `crates/koma-tray` | `Koma-1.exe`: the icon by the clock on Windows |
| `crates/koma-update` | Whether an update is genuine: a release's signed text and its installer |
| `packaging/windows` | The Windows installer, and its checks |
| `fuzz` | Fuzz targets for every parser of hostile input (nightly, own lock file) |
| `xtask` | Project tasks: `cargo xtask budgets`, `cargo xtask fixtures`; the browser checks in `xtask/speed` |
| `budgets.toml` | The budgets: image, memory, latency, worker, and the UI's speed |

Only the crates that call C or Windows are allowed `unsafe`: koma-av1,
koma-windows and koma-tray.

## Checks

These are what CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check                        # licences, advisories, sources
(cd fuzz && cargo +nightly fuzz run zip_index -- -max_total_time=60)   # and each target
docker build -t koma:dev . && cargo xtask budgets --image koma:dev
```

## Releasing

1. In a pull request: set `version` in `crates/koma/Cargo.toml` (it is what
   `koma --version` and the settings menu show), then keep the release's
   databases, which later versions' tests upgrade:
   `cargo test -p koma --test releases -- --ignored make_a_release`.
   If a schema changes after that, run it again.
2. Merge it, and wait for `ci` and `windows` to pass on main.
3. Tag that commit: `git tag v1.0.0 && git push origin v1.0.0`.

`.github/workflows/release.yml` then checks those three things, builds the
image on an x86_64 and an ARM64 machine, runs each, and publishes both as
`ghcr.io/nukvah/koma-1:1.0.0`, `:1.0` and `:latest`. A version with a dash
(`1.1.0-rc.1`) gets its own tag alone. It builds the Windows installer too, and
installs it on Windows. It ends with a draft release on GitHub, the installer
and its SHA-256 attached, with the signed text below, for someone to read over
and publish: from then on, installed Koma-1s find it.

### When a virus scanner flags the installer

The installer has no Windows code signature, and it is new to every scanner
each time, so one that guesses may call it a trojan (names that end in `!ml`
or `ml.score` are guesses). First make sure that it is the file the release
workflow built: its SHA-256 is in `koma-update.txt`, signed. Then report it to
the scanner's maker: [Microsoft](https://www.microsoft.com/en-us/wdsi/filesubmission)
first, as Defender is on every Windows computer, and the others through
[VirusTotal's list](https://docs.virustotal.com/docs/false-positive-contacts).
A report clears that one file, not the next release's.

### The update key

A server looks once a day for `koma-update.txt` in the last release
(`crates/koma/src/update.rs`) and tells the admin if it names a newer version.
On Windows it then downloads the installer when asked, and the icon runs it as
administrator once the person at the computer agrees. A checksum beside the
file would not do: whoever can change a release can change both. So the text is
signed (Ed25519), and the programs hold the public key (`KEYS` in
`crates/koma-update/src/lib.rs`). Without a key there, Koma-1 looks for
nothing, and a release fails.

The private key is the secret `KOMA_UPDATE_KEY` of the GitHub environment
`release`, which should ask the owner before a job may use it. It is made with

```sh
openssl genpkey -algorithm ed25519 -out koma-update-key.pem   # the secret
openssl pkey -in koma-update-key.pem -pubout                  # for KEYS
```

Keep a copy of it offline: if it is lost, installed Koma-1s believe no later
release, and everyone has to download the installer by hand once. To change it,
add the new public key to `KEYS` in a release signed with the old one.

To try it: `packaging/update-file.sh <version> <installer>` signs as the
release does, and `cargo run -p koma-update --example check` checks as Koma-1
does.

## Windows

`packaging/windows/build.sh <folder>` makes `Koma-1-<version>-setup.exe`, on
Linux: it needs `mingw-w64`, `nasm`, `nsis` and
`rustup target add x86_64-pc-windows-gnu`. `.github/workflows/windows.yml` runs
it for every pull request, then on Windows itself:

- `run-tests.ps1` runs the test suite, built on Linux too;
- `check.ps1` installs Koma-1 on a made-up library, makes an account, installs
  it over itself, makes two updates fail, ends it, uninstalls it, and checks
  what each should leave;
- `look.ps1` clicks through the installer and keeps a picture of every page
  (the run's `windows-installer-pictures`): look at them after a change to it.

The installer (`koma.nsi`) is for people who have never set up a server, so
its words are plain, and `koma check-folder` (`folder.rs`) says why a folder
will not do before anything is installed: one with other files in it, on a
network or a USB stick, on FAT or exFAT, of Windows' own, or on a full drive.
The folder is chosen once. The service, `koma service`, is `koma run` logging
to `<data>/logs/koma.log` (set aside at 10 MB, one kept). It runs as `NT
SERVICE\Koma-1`, an account Windows makes for it, and only it and
administrators may open the folder. `<data>/start` and `<data>/logs` can be
read by whoever uses the computer: the icon finds the setup code in the first,
until there is an account. They may also start and stop the service.

Over an installed Koma-1, the new files are unpacked while the old one still
runs, then change places with it. If they cannot, or the new one does not
start, the old files are put back and started. A database the new version has
upgraded by then stays upgraded: its copy is in `<data>/backups`.

Neither the installer nor the programs are signed, so Windows warns of an
unknown publisher when the installer is first run.

On Windows, `koma run` tells its worker to stop by closing the worker's
standard input, which also closes if the server is killed. An open database
cannot be deleted there: close it before removing its folder, in
tests too.

## Budgets

[budgets.toml](../budgets.toml) holds the budgets: image size, idle memory, time
to first byte, cold start, how the worker's speed grows with CPUs, and the
UI's speed in a browser. CI builds
the image on ARM64 and x86_64 and runs `cargo xtask budgets` in a container
capped at 2 CPUs and 1 GB; any budget exceeded fails the pull request. A budget
may be raised only with a `Budget change:` line in the pull request saying why.

The UI has no size budget: the size of its CSS, JavaScript and pages is not
checked at all (size comes last: DIRECTION.md). Its speed has budgets
(`[speed]`): `xtask/speed/speed.cjs` (Playwright), run by `cargo xtask
budgets` when `KOMA_SPEED_SCRIPT` names it, opens every screen in a real
browser at 2560 × 1440, against the image serving the speed run's library
(`cargo xtask fixtures <dir> --speed`: the made-up library, with a
collection, a longer book, an EPUB and a cosplay set beside it). Each number
it prints has a kind, and each kind its budget:

| Kind | What | Budget |
|---|---|---|
| `first_byte` | a page's first byte, opened cold (the library, sign in) | `first_byte_ms` |
| `paint` | a page opened cold, painted: first and largest paint, ready | `paint_ms` |
| `screen` | a click to the next screen painted, or a screen opened: the table, a filter, Recent, Collections, all results, organise mode, a series and select mode, another library, a collection, the reader, the end of a volume, an EPUB, a cosplay library and set, the organise flows and the fix-up queue, every settings page, a dead sign-in link | `screen_ms` |
| `key` | a key to its result on screen, in place: the quick search panel (median of three), the reader's settings sheet, page turns (median and slowest of ten) | `key_ms` |
| `typed` | typing to the results in place: quick search, Move's targets | `typed_ms` |
| `interaction` | the slowest interaction the browser saw on the reader (Event Timing) | `interaction_ms` |

Clicks are timed without hover prefetch, which a header set by Playwright
cannot reach: the slower case, as in a browser without Speculation Rules. A
number that could not be measured fails, and so does a run that measured
fewer than 40.

Every theme's contrast is checked on the same pages, after the speed run:
`xtask/speed/contrast.cjs` opens every screen (and the quick search panel)
in each of the six themes, at 1600 × 1000 and at a phone's 390 × 844, and
measures every text against what is painted under it (the elements at its
middle, their backgrounds laid over each other). Each must reach WCAG AA:
4.5:1, or 3:1 for large text. Text over a picture, disabled, or hidden is
left out. Any text too faint fails the budgets, named with its theme, page,
element and colours.

To run either locally against any server: `NODE_PATH=<where playwright is>
node xtask/speed/speed.cjs http://127.0.0.1:9001 Remote-User <account>` (or
`contrast.cjs`), with `--trust-header Remote-User` and the library from
`cargo xtask fixtures <dir> --speed` scanned.

The image checks run on real data. `koma worker` scans the speed run's
library (the made-up test library, below, and its extras) into a data folder, then `koma serve` reads the same library and data
folder. Time to first byte is timed on a reader page and on a page image found
by following links from `/`. The containers run as the host's user so the runner can clean up
what they write.

The worker's speed is timed apart, on a library of its own: two books of 16
made-up pages, 1600 x 2400, gray line art and colour, so every width of copy
is made. `koma scan` makes their copies at 2 CPUs, then at all of the
runner's, with 1 GB both times; the report shows pages a minute at each and
the speed-up. The budget holds the share of the CPUs it keeps busy with all
of them (`[worker] busy_min`): the `cpu_ms` of its `scan: done` line, over
its `ms`, over the CPUs. Not the speed-up: GitHub's x86_64 runners have 4
CPUs on 2 cores with hyperthreads, where twice the CPUs cannot make it twice
as fast. On a 4-CPU machine: 47 pages a minute at 2 CPUs, 84 at 4 (1.78
times as fast), 0.87 of the 4 CPUs busy; one page at a time would be about
0.25. Pages run
in parallel within a book, and books one after another, so a book's last
pages run on fewer threads than there are CPUs: books of a few pages scale
less well.

## Test libraries

```sh
cargo xtask fixtures /tmp/koma-library
```

writes a small library of made-up series as CBZ files. It includes the awkward
cases real libraries have: unpadded and full-width page numbers, pages written
out of order, deflated pages, Zip64, pages in a sub-folder, a double-page
spread, code page 437 names, `ComicInfo.xml` and macOS junk files. Tests use
the same library through the `koma-fixtures` crate, together with the reading
order each book must have.

Never use real titles, authors or files in tests, even when a bug was found
on one: rebuild the case with made-up names.

## Archives

`koma::archive::zip` reads a CBZ's index: for every page, where its bytes are
in the file. It reads the central directory, checks each local header, and
decompresses nothing. It rejects archives whose offsets point outside the file
or into the central directory, whose members overlap, that have data before
the archive or after its end record, that span several disks, or that exceed
the entry, name and directory size limits. Zip64 archives, code page 437 names
and the Info-ZIP Unicode path field are supported.

`koma::archive::sevenz` reads CB7 (and `.7z`) books with `sevenz-rust2`, pure
Rust, LZMA and LZMA2 only. 7z is usually solid, so a book is read once, front
to back, at ingest, and every page goes to the blob store. Before anything is
decoded it checks the member count (50,000), the decoder memory an archive asks
for (128 MiB; LZMA dictionaries can ask for gigabytes), the total declared size
(8 GiB) and its ratio to the file's size (1000:1). Each member is cut at its
own limit while decoding (256 MiB a page, 1 MiB a metadata file), and the
decoder checks every member's size and CRC. Encrypted archives are rejected.
It runs in the sandbox, below.

### The sandbox

Formats whose decoders do real work on hostile bytes (7z, RAR and PDF) are
read by `koma::sandbox`: the worker runs the binary again as
`koma decode <format> <file> …` (not a command for people), and the child
opens its one file, then shuts itself in before it decodes anything. On Linux:

- rlimits: 1 GiB of address space, 300 s of CPU time (then SIGXCPU), no file
  writing, no core files;
- on Linux (x86_64 and aarch64), a seccomp filter allowing reading, writing,
  memory, futexes, time, `getrandom` and signal returns; every other system
  call (opening a file, a socket, running a program, signalling another
  process) fails with EPERM.

On Windows (`koma_windows::sandbox`) the child is started shut in, and its file
is its standard input, opened by the parent:

- a token whose groups and user only deny, restricted to nobody, without
  privileges, at the untrusted integrity level: it opens nothing. A process
  cannot load its DLLs with one, so its first thread borrows a wider token,
  and gives it back before it reads the file;
- a job: the same memory and CPU time, no other process, nothing of the
  desktop, ended with the parent;
- no calls to the window system.

A child not started so refuses to decode (Wine has no such tokens: there, CB7,
CBR, PDF and videos' thumbnails fail).

It streams the members it was asked for on stdout, each framed with its name
and size; the parent checks each against its own limits (only wanted names,
each within its size, 100,000 members and 256 GiB in all), hands it on as it
comes, and kills the child after 600 s of wall-clock time. A crash, a hang or
a blow-up fails that book, with why, and nothing else. The child is the
running `koma`, else `$KOMA_DECODER`, else the `koma` beside the running
program (tests run from `target/<profile>/deps`).

`koma decode check-walls <any file> 1073741824 10` prints, framed, what the
child may do: in a working sandbox it cannot open, make, connect or run
anything. `tests/sandbox.rs` checks this, and that a decoder that hangs or
asks for too much memory is stopped.

CBR (and `.rar`) books are read with `rars`, pure Rust, RAR 1.3 to 7, read
only, in the sandbox like 7z: once, front to back (RAR is often solid), every
page into the blob store; the `.cbr` stays the book's original. A dictionary
over 512 MiB is refused (RAR 5 can ask for 4 GiB, RAR 7 for more), and
names that are not Unicode (old RARs) are decoded from the code page they
were written in. Its extractor says a member's size only after its bytes, so
the child holds each wanted member (within its limit) until the extractor
has checked it and moved on. Encrypted archives fail.

PDF books are read with `hayro`, pure Rust, in the sandbox (`koma::pdf`):
once, every page into the blob store as one picture, the `.pdf` kept as the
original. A page that is one picture covering it, with nothing else visible
(invisible OCR text is fine), is a scan: it keeps that picture, its JPEG
bytes as they are when it is a plain JPEG (DCT only, grey or RGB, not
inverted, no mask), else its pixels as a PNG. Any other page is drawn once,
on white, 2,400 pixels on its longer side, as a PNG; the worker makes its
page copies from that as from any page. Text in a font the PDF does not
carry is drawn in the standard fonts built in. A PDF is held whole in the
child, so its memory cap is 1 GiB plus the file (up to 4 GiB); its CPU time
grows with it, a second for every 64 KiB (an hour at most). A file with no
`%%EOF` in its last KiB is refused as cut off (`hayro` would mend it, short
of pages); encrypted ones fail. `tests/pdf.rs` checks a scan, a drawn page
and broken files, on PDFs `koma_fixtures::pdf` writes by hand.

Pages are image members (`jpg`, `jpeg`, `png`, `webp`, `gif`, `avif`, `bmp`,
`jxl`, `heic`, `heif`, `hif`), skipping directories, encrypted members, hidden files and `__MACOSX`.
They are put in reading order with `koma::natsort`: numbers by value
(`2 < 10`, full-width digits too), letters case-insensitively, folder by
folder, with the extension only breaking ties.

## Fuzzing

Every parser of hostile input has a fuzz target in `fuzz/` (cargo-fuzz,
nightly): `zip_index`, `sevenz`, `page_size`, `video_header`, `metadata`, `names`,
`variants` (decoding, resizing and encoding a page's copies), `epub` (the
package, the contents, and the chapter cleaner, whose output must keep to
its allowlist of tags and attributes) and `webauthn` (what a browser sends
to add or use a passkey: client data, CBOR, COSE keys, DER signatures). The
formats of M11 have theirs too: `rar` (the sandbox child's RAR reader, its
frames read back by the parent), `pdf` (read through, and small inputs
drawn), `jxl` (JPEG XL pages), `heic` (HEIC pages: their size and pixels), `epub_picture` (whether a fixed-layout page
is one picture) and `sandbox_frames` (the parent's reader of what a child
sends). CI runs each for 60 seconds on every pull request, seeded with the
made-up library and `cargo xtask fixtures <dir> --fuzz` (a folder of seeds
per newer target), and keeps any crashing input as a build artifact. To run one locally:

```sh
cargo install cargo-fuzz
cd fuzz && cargo +nightly fuzz run sevenz -- -max_total_time=60
```

A crash is saved under `fuzz/artifacts/<target>/`; `cargo +nightly fuzz run
<target> <file>` replays it. Fix the bug and add the case as a regular test.

## Page sizes

`koma::archive::size` reads every page's width and height from its header at
ingest, without decoding it: JPEG (frame header, with the EXIF orientation:
5 to 8 swap width and height), PNG, GIF, WebP (lossy, lossless, extended),
BMP, AVIF (the largest `ispe`, turned by `irot`), HEIC (as its decoder reads
it, from the `meta` box) and JPEG XL (codestream or container). Sizes are stored as displayed (`pages.width`, `pages.height`), so
the reader can lay pages out before they load. A header that can't be read
gives no size (NULL); the reader falls back to a default shape. A page wider
than 1.2 times its height is a spread (`Size::is_spread`); one at least three
times as tall as wide is a tall strip, as in webtoons (`Size::is_tall_strip`).

## Page copies

Originals first: the reader, the grids and downloads show a page as it is.
The worker makes a copy only where the original is too heavy to show, or
cannot be shown (`koma::copies`; the plan and the measurements are in
[prototype/page-copies-plan.md](prototype/page-copies-plan.md)):

| Copy | Made for | Size | AVIF quality (av1-tracer) | JPEG quality (jpeg-tracer) |
|---|---|---|---|---|
| cover | a present book's cover page | fills 600 x 900 | 93 | 88 gray, 90 colour, for browsers without AVIF |
| thumbnail | every page | fills 240 x 360 | 88 | 88 gray, 90 colour, for browsers without AVIF |
| screen | a page whose long edge is over the library's threshold, or that browsers cannot show (JPEG XL, HEIC, BMP) | the library's edge, long side | none | 94 |

- Covers and thumbnails (copies version 2) are AVIF (`copies::COVER_AVIF`,
  `THUMB_AVIF`), each with a
  JPEG next to it: pages offer both in a `<picture>` (`<source
  type="image/avif">`, then the `<img>`), and the reader's script asks for
  the AVIF once a 1x1 one has decoded. They are kept whatever their bytes
  (copies version 3): a page already small on disk, a WebP or AVIF, could
  have an AVIF cover bigger than itself, and grids then decoded whole
  pages (a 2880 x 2161 WebP is six times a cover's pixels). Making every
  page again for version 2 takes the worker a while; meanwhile each page
  keeps serving its version 1 JPEGs (the catalogue and the reader carry
  the version each page was made with), and the sweep keeps them.
- Every AVIF is made with `av1-tracer` (`encode.rs`), pure Rust taken from
  its repository at a pinned commit: speed 6, 10-bit, one thread, so the
  bytes do not depend on the machine; colour in YUV 4:4:4, gray in 4:0:0.
  It replaced libaom (speed 6, tune IQ), whose qualities the owner had
  chosen: 91 for covers, 85 for thumbnails, 70 for the converter. Each was
  matched on 36 pages (12 gray drawn ones, 6 of printed dots, 6 colour
  drawings, 12 photos) by SSIMULACRA2 and Butteraugli. Averages, libaom then
  av1-tracer; size is av1-tracer's against libaom's:

  | Use | Pages | Size | SSIMULACRA2 | Butteraugli (3-norm) |
  |---|---|---|---|---|
  | cover, 91 then 93 | gray drawings | 0.88 | 94.2, 93.7 | 0.284, 0.283 |
  | | colour drawings | 0.87 | 92.2, 91.5 | 0.295, 0.289 |
  | | photos | 1.00 | 92.4, 92.2 | 0.359, 0.338 |
  | thumbnail, 85 then 88 | gray drawings | 0.92 | 92.6, 92.1 | 0.428, 0.418 |
  | | colour drawings | 0.89 | 89.8, 88.9 | 0.436, 0.436 |
  | | photos | 1.07 | 89.3, 89.9 | 0.552, 0.476 |
  | Optimize, 70 then 78 | gray drawings | 0.96 | 85.0, 85.2 | 0.711, 0.679 |
  | Optimize, 70 then 75 | colour drawings | 0.90 | 79.8, 78.7 | 0.832, 0.843 |
  | | photos | 1.07 | 81.7, 83.4 | 0.871, 0.780 |

  With AVX-512 it takes half of libaom's time or less on most pages (a
  thumbnail 0.02 to 0.05 s on one core, a 50 MP photo 8 s instead of 16).
  Regular printed dots are the exception, as it searches them for repeats: the
  made-up gray cover of the budgets takes 0.8 s instead of 0.3, and a 19 MP page
  26 s instead of 9. It has vector code for x86 only. Without it, as on ARM,
  that cover takes about 2.5 s and the others 1.3 to 2.7 times as long as with
  AVX-512. Copies libaom made
  are as good, so `copies::VERSION` stayed and they are kept. When
  av1-tracer changes, its qualities may mean something else: measure again.
- JPEGs are made with `jpeg-tracer` (`encode.rs`), progressive, 4:4:4 or
  one gray component. It replaced jpegli, whose qualities the owner had
  chosen: 96 (distance 0.46) for screen copies, 90 (1.0) for the JPEGs
  beside AVIFs. Matched as the AVIFs above; jpegli then jpeg-tracer:

  | Use | Pages | Size | SSIMULACRA2 | Butteraugli (3-norm) |
  |---|---|---|---|---|
  | screen, 96 then 94 | printed dots | 0.99 | 90.8, 91.6 | 0.377, 0.365 |
  | | photos | 1.01 | 89.3, 89.3 | 0.437, 0.428 |
  | cover, 90 then 88 | gray drawings | 0.91 | 86.0, 87.0 | 0.737, 0.724 |
  | cover, 90 then 90 | colour drawings | 1.06 | 82.4, 84.6 | 0.681, 0.616 |
  | | photos | 1.17 | 85.0, 86.9 | 0.698, 0.613 |

  Its values 89 and 90 are far apart at 4:4:4 (half the size again on
  photos), so colour takes 90, a little better than before. A screen copy
  takes 0.17 to 0.19 s to encode instead of 0.09 to 0.11.
- "Fills" (`copies::wanted`): brought down until both sides are at least
  the box's, as cards crop to 2:3 (`object-fit: cover`); a landscape
  photo's cover is 1350 x 900. A page that already does not fill the box
  gets none, and the original serves.
- A strip (long edge at least 3 times the short one: webtoons, panoramas)
  is measured by its short edge for the screen copy.
- Every copy is made from the original, decoded once. A screen copy no
  smaller than the original is dropped (clean line art saved as PNG often
  beats any lossy copy), unless browsers cannot show the original; covers
  and thumbnails are always kept. A page known from
  its size to need none is not read at all; it is still recorded as done.
- Screen copies are a library setting (Settings, "Screen copies of large
  pages"; `libraries.screen`, `copies::Screen`): 2560 for pages over 3000
  (the default), or 3200 for pages over 3700 (4K screens). A page in books
  of several libraries is made for the largest any of them asks for.
  `copy_pages.screen` records what a page was made for; once the queue is
  empty, books with pages made for another edge get a copies job. A page
  whose screen copy would be the same is not decoded again, only marked
  (`set_copies_screen`); otherwise its copies are made again, the files of
  those no longer wanted removed (`remove_replaced`), its cover and
  thumbnail written over with the same bytes. While no library's setting
  differs from the default this check costs two lookups.
- A page that becomes a book's cover (a new cover page chosen, a book
  added) is made again with its cover copy.
- Pages are decoded in Rust (`jpeg-tracer`, `png-tracer`, `gif-tracer` and
  `webp-tracer`, an animation's first frame, the size read before anything
  is decoded; `image-tracer`: BMP; `avif-decode` on rav1d, a Rust port of dav1d: AVIF,
  8 to 12 bits, gray, alpha) and resized with Lanczos3 (`fast_image_resize`). An AVIF
  page's size is read from its AV1 sequence header (`avif-parse`) before
  anything is decoded; its `irot` and `imir` boxes are not applied. rav1d
  builds its assembly on x86_64 with `nasm`, tests included, so `nasm` is
  needed to build at all there. JPEG XL pages (M11) are decoded with
  `jxl-tracer`: their size from the header first, all it allocates counted
  against the decoder's memory limit, a panic the page's error; CMYK ones
  are left out. Most browsers cannot show JPEG XL, so such
  a page always gets a screen copy, and the reader shows it in the page's
  place (`PageImage::url`, `itself` in `reader.js`); the book converter
  offers to make such pages AVIF.
- The `*-tracer` libraries (https://github.com/Xzpy909) are pure Rust,
  without `unsafe` but for x86-64's vector instructions in jpeg-tracer
  (`src/avx2.rs`) and png-tracer (`src/x86.rs`; r265-tracer's are left out),
  and not on crates.io: `crates/koma/Cargo.toml` names each one's commit, and it changes only when that line does (then both lock
  files, `Cargo.lock` and `fuzz/Cargo.lock`). Videos' thumbnails use them
  too ([video-thumbnails.md](video-thumbnails.md)).
- HEIC pages (`heic`; `heif` and `hif` are stored as `heic`) are decoded with
  [heic-tracer](https://github.com/Xzpy909/heic-tracer), on one thread, as
  the worker decodes a page per CPU already. The decoder applies the
  file's rotation, mirroring and cropping, so the orientation in the EXIF is
  left alone: applying it too would turn photos twice. It takes up to 10
  bytes a pixel, counted before decoding and against the worker's memory
  budget. HDR gain maps are ignored (the standard picture is shown), colour
  profiles are not applied, as for other formats, and image sequences and
  AVC-coded files are left without copies. Most browsers cannot show HEIC
  either: such a page always gets a screen copy. The test pictures in
  `crates/koma/tests/heic` are made-up ones from heic-tracer.
- EXIF orientation is applied, so copies have none; transparency is
  flattened onto white. A page whose every pixel has its channels within 8 of
  each other is neutral gray and is encoded as 8-bit gray; a tinted page
  (sepia, yellowed paper) keeps its colour.
- Limits before decoding: 64 million pixels and 512 MiB for the decoder.
  A page over them, or one that can't be decoded, is logged and kept
  without copies (`copy_pages.error`).
- Page copies that failed are tried again after 1, 2, 4 and 8 days
  (`variant_failures`), or at once from Jobs' "Try failed pages again";
  Jobs shows how many are made, waiting and failed.
- Copies belong to page content, not to books: `copies` and `copy_pages`
  (catalogue schema 27; 28 adds `old_copies.length`) are keyed by the page's hash, so a page in two
  books, or a book moved, is not redone. Their bytes are blobs next to the
  page, `<data>/blobs/ab/<hash>.<kind>.<width>.c<version>.<format>`, served
  at `/p/<hash>.<kind>.<width>.c<version>.<format>` (`copies::url`; the
  formats of each kind and version in `copies::formats`); a copy's length
  is that of all its files. Copies of a
  page that leaves the library are removed when the worker frees unused
  blobs (or by `koma scrub`).
- Once the job queue is empty, every present book with a page lacking
  copies gets a copies job (kind `variants` in `jobs`). Index jobs always go
  first, so a new book is readable before its copies exist. A job records
  each page as soon as it is made, so a stop (checked before each page is
  started; those under way are finished, and the job goes back in the queue
  without counting the attempt) or a kill redoes at most the pages that
  were under way. If the worker dies on the same page three times, that
  page alone is given up. The test `tests/copies.rs` kills `koma worker`
  with SIGKILL mid-book and checks that a restart finishes, redoing nothing
  else.
- `copies::VERSION` names the settings (sizes, qualities) and is part of
  every copy's file name and URL. Raising it makes the worker redo every
  page, at new URLs: copies cached for a year under the old URLs are never
  wrong, only old. A page's files of an older version are removed when it
  is made again, and by the sweep.
- The chain before schema 27 (`variants`, M5 and M9: 720, 1080 and 1440
  wide, in JPEG, WebP and AVIF) is gone. The upgrade lists its copies in
  `old_copies` (with their lengths from schema 28); until a book's cover
  page has its new copies, its card shows the old 720 JPEG
  (`Catalog::book_cover`), served at its old URL while listed. Once the
  queue is empty, the worker removes the old copies of every page made
  with this version without an error (`copies::remove_old`): 2,000 at a
  time, rows first (no longer served), then files, logging what it freed.
  A page whose copies failed keeps its old ones. Storage shows "Old page
  copies" until none is left.
- The sweep (`BlobStore::sweep`, at the worker's start, after an erase,
  and in `koma scrub`) keeps a page copy only if its page is in a book and
  it is of this version, or of the older one the page still serves, and an old-style one only while its page still
  has old copies listed: files left by a kill, or by an older Koma-1, go.
- The book converter's Default preset makes AVIFs of quality 78 for gray
  pages and 75 for colour ones (`convert::AVIF_GRAY_QUALITY`,
  `AVIF_COLOUR_QUALITY`; line art needs more than photos to look as good).
  The encoder takes about 30 bytes a pixel on a 50 MP photo and up to 39
  on drawn pages of 1 to 2 MP, so the
  converter counts 40 a pixel when it runs pages side by side; a page that needs more runs
  alone. No page is left out for memory: when a book has pages whose encode
  would take more than all the memory the process may use, ✨Optimize Pages
  warns of it (how many, the largest, what it needs and what there is) and
  Default goes only once "Optimize them anyway" is ticked, which the server
  checks too; otherwise the page is shown again with the warning marked.
- The book converter (M9 wave 3, `convert.rs`; "✨Optimize Pages" in the
  UI since the page copies rework, its URLs still `/convert`) is described in
  [prototype/m9-progress.md](prototype/m9-progress.md#the-converter-as-built);
  its bits per pixel and preview, and the Storage page (wave 4, `preview.rs`,
  `storage.rs`, catalogue schemas 25 and 31) in
  [Estimates and storage as built](prototype/m9-progress.md#estimates-and-storage-as-built).
- The Lossless preset's WebP is made with `webp-tracer`, a pure-Rust crate
  taken from its repository at a pinned commit. It takes 13 to 17
  bytes a pixel from 1 MP up (a 3.8 MP page: about 50 MB), and the
  converter counts 20 when it runs pages side by side; a smaller page can
  take up to about 3 MB more than that. The memory warning above is for
  Default only.
- Animated pages (a GIF of more than one frame, an animated WebP, an APNG;
  `motion.rs`, catalogue schema 32, `page_motion` by page content) are left
  as they are by the converter, whose still AVIF would keep only their
  first frame, and left out of its bits per pixel. The worker reads each
  page of those formats once after it is scanned: the start of a PNG or
  WebP, a GIF whole.
- Books Optimize has done what it can with are not offered again (the
  Optimize page and Storage's biggest books leave them out): those
  converted (`converted`), and those Default went through with no page
  getting smaller (`convert_nothing`, catalogue schema 33), as long as the
  book's file is the one it had then.
- Pages in parallel (DIRECTION.md, "Use the whole machine"): `copies::run_job` makes
  `--concurrency` pages at once (by default one per CPU the process may
  use), as many as fit in half its memory, counting twice a page's decoded
  pixels each. Each page is made on one thread, so the
  bytes are the same whatever the number (`tests/parallel.rs`). Only the
  job's thread writes the catalogue; the others read pages and write blobs.
  A job the worker died on runs one page at a time, so the page that kills
  it is the one given up. The worker runs at nice 19.

## Catalogue and scan

`koma worker` (once, at start) and `koma scan` index the library, `<data>/library`, into
`<data>/koma.db`, a SQLite database in WAL mode (`koma::catalog`); `koma serve`
only reads it. Its connections plan each statement once (SQLite's query
planner stability guarantee): otherwise a statement that carries a
parameter into an ORDER BY or a join is planned again at every call.

- A series is a folder, and each CBZ, ZIP, CB7, CBR, PDF or EPUB in it is a book. Books loose in
  the library root group by the series their file name names (see
  [naming.md](koma1/naming.md)). Hidden files and symbolic links are skipped.
- Each book's details (title, number, chapter or volume, authors, genres,
  tags…) come from `metadata.json` over `ComicInfo.xml`, with gaps filled
  from the file name (`koma::meta`, `koma::names`; rules and every example in
  [naming.md](koma1/naming.md), checked by `tests/naming_baseline.rs`). Authors,
  publishers, genres and tags are in `book_terms`.
- A photo folder is a folder that holds page images and nothing else that is
  read (no archives, no subfolders): it is one book, named as the folder, in
  the series of the folder above it. `cover.*` is its first page, then the
  images in natural order. Each image is served in place from its own file
  (`pages.file`). Its stamp is the images' total size and the latest time of
  the folder and its images. A series folder with a `cover.jpg` next to its
  volumes is not a photo folder.
- Every page gets a BLAKE3 hash and has its CRC-32 and size checked against
  the archive.
- Stored pages are recorded in place as (book file, offset, length), so they
  can be served straight from the archive.
- Every book's bytes are in the blob store too (M9, wave 2d;
  `scan::store_blobs`): an archive's file is its original,
  `<data>/blobs/ab/<hash>.<ext>` (`books.original`, `books.original_ext`),
  and a photo folder's images are their pages' blobs (`pages.offset` NULL,
  `pages.file` kept as the image's name). Each is a hard link to the
  library's file, so it takes no more space (a copy where a link fails).
  Pages, downloads and page copies are read from there; a book stored before
  this (catalogue schema 17) gets its blobs at the next scan
  (`scan::store_missing_blobs`), and is read from the library meanwhile.
  `tests/read.rs` reads the made-up library front to back with the
  library's files deleted.
- Deflated pages are inflated once, at scan time, into the blob store
  `<data>/blobs/ab/<hash>.<ext>`; identical pages share one blob. Inflating
  stops at the declared size, at 256 MiB, or if the declared ratio is over
  1000:1.
- The scan is incremental. A folder whose modification time is unchanged
  since it was last read in full is not listed again, only its known
  subfolders are visited (`folders` table). A folder modified less than two
  seconds before it is read is read again next time, for file systems with
  coarse times. A `Check::Files` scan (worker start, `koma scan`) also stats
  every known book, to catch files overwritten in place.
- A book whose size and modification time haven't changed is skipped; books
  whose files are gone are removed, and empty series with them.
- Stable ids. Koma-1 keeps the library (DIRECTION.md, "Your books stay yours") and moves
  books itself, through the journal, which keeps each book's id and date
  added (`books.added`); a series whose last book moves goes with it and
  keeps its id. Nothing is guessed about changes made from outside: the
  library folder is taken in once (`scan::intake`, the catalogue's `meta`
  `intake` row, schema 19) and never read again: the catalogue is the
  library. Ids are never reused (`AUTOINCREMENT`). (Before M9 a book renamed
  outside Koma-1 was matched to its old self by size and time, and a
  vanished one kept for 30 days.)
- The scan only queues an index job per changed book (`jobs` table);
  `scan::run_jobs` works through the queue. Each job is one transaction, so
  a killed worker leaves the catalogue as it was. On start, jobs left running
  are queued again; a job claimed three times without finishing is given up
  and recorded as an error. A job that made progress before it was killed
  has its count reset, and one that failed on a disk error is put back
  without counting (the worker looks again in five minutes). `tests/kill.rs` kills `koma worker` with SIGKILL
  partway through indexing and checks that a restart reads only what was not
  stored yet and gets every page back byte for byte. A lock file (`<data>/worker.lock`) keeps a second
  worker or scan out.
- A file or folder that can't be read is logged, stored in `scan_errors`
  with the reason (and the file's size and time), and skipped; it never stops
  the scan, and is retried only once it changes.
- Schema 10 adds `series.collection` (generated) and the shelf indexes;
  schema 12 makes a library in an account's folder its first two folders
  (`~mirelle/sketchbooks`) and adds `library_settings`; older ones from 7
  on are upgraded in place.
- The catalogue's schema version is in `PRAGMA user_version`. From 7 on, an
  older version is upgraded in place, one step at a time, since remaking page
  copies is costly; before 7 it is dropped and rebuilt by the next scan.
  Either database is copied first, into `<data>/backups/before-upgrade-…`
  (the last three of each are kept); without the copy there is no upgrade.

### Other versions' databases

`schema.rs` says how a database's version differs. A newer one is refused
before either database is opened for writing, so neither changes: the worker
does not start, and the server answers its pages and `/healthz` with 503 and
the reason. While the server waits for the worker to upgrade `koma.db`, they
say that.

`tests/releases/<version>/` keeps each release's two databases, with a small
made-up library in them, and `tests/releases.rs` upgrades every one. For a
new release, once its schemas are final:

```sh
cargo test -p koma --test releases -- --ignored make_a_release
```

### Backups

`koma backup` (`backup.rs`) copies `koma.db` and `accounts.db` with SQLite's
backup, both reads begun together, into `koma-backup-<time>` (UTC), while
serve and the worker go on. The folder has its name only once it is whole.
The books are the files in `<data>/blobs`, never changed once written, so any
tool copies them; after the databases, so that no book in the catalogue is
missing its file.

`koma restore` holds the worker's lock, but cannot tell if serve runs: stop
both. It checks the backup first (damaged, or from a newer Koma-1: nothing is
changed), copies what it replaces to `backups/before-restore-…`, and then
makes the two databases agree: files the old catalogue had let go of are not
freed, changes queued but not made at the time of the backup are made, and
with only the accounts put back new changes are numbered after those already
made. `tests/backup.rs` restores a library elsewhere, books and accounts.

Order is natural everywhere: SQL uses the `natsort` collation, which is
`koma::natsort::compare_paths`.

## Libraries

`koma::libraries`. A library is not stored: it is the first folder of a
series' path, kept as a generated column (`series.library`, indexed). A
series whose path has one part (a folder in the root, a root photo folder, or
books loose in the root grouped by name) is in the default library, `''`,
"Library". So a top-level folder holding books directly is a series, one
holding series folders is a library, and no series changes group or id when a
folder gains a subfolder. A collection is the folder between the library and
the series (`manga/Starfall Saga/Starfall`), found from the path
(`libraries::collection_of`).

Settings come from the folder name (`Library::from_folder`): name
capitalised; type comics if it contains "comic", cosplay if "cosplay", else
manga; direction right to left for manga, else left to right; colour from a
fixed list in library order (the default first, then natural order). A change
made on `/settings` is queued by `koma serve` in accounts.db
(`setting_changes`); the worker copies it into the catalogue's
`libraries` row (with the id of the last change it applied) when a pass
starts, between jobs and every 5 seconds while idle, so the worker stays the
catalogue's only writer. `Library::all` lays them over the folder's.

**Libraries are rows** (M9, wave 2c-2; schema 20 renames
`library_settings` to `libraries` and adds `owner`). Each library's row
holds its settings and its owner, an account id, or NULL for a shared
library. The worker makes a row for every library that has none
(`libraries::ensure`, at its start and after changes), its settings from
the folder name. Libraries are also made in the UI (`/libraries/new`, a
`library` change: `Catalog::create_library`), at a folder the catalogue
alone knows (`libraries::folder_for`: the name, in `~name/` for a private
one, numbered when taken); `Library::all` lists them while they are still
empty, and an empty one can be removed (`Catalog::remove_library`, refused
while a book of it is in the library or the trash). Setup's second step
makes the admin's first: until there is one, `/` leads the admin there.

**Private libraries** are kept under a top-level folder `~name`: there a
library is the first two folders (`~mirelle/sketchbooks`), and a series
straight in `~mirelle` is in the library `~mirelle`, so nothing in it ever
lands in a shared library (`libraries::library_of`, and the same rule in
SQL for the generated column). The folder's name only says whose row to
make: once the account `name` exists, its row gets that account's id, and
from then on the row alone decides. An account removed and another made
with its name sees nothing of the first's; a `~name` folder with no such
account yet has no row, and no one sees it. Each request reads the rows'
owners once (`Viewer::owners`); `Viewer::sees`, `Library::visible_to` and
`curate::may_organise` decide by id, and the catalogue's SQL by
`libraries.owner`. `koma serve` filters libraries, series, books, search
hits and people counts by it, and answers 404 for anything hidden, as for
something that does not exist.

Books loose directly in a library folder (`manga/Ch. 12.cbz`) are a series
named after that folder, in the default library: put them in a series folder.
The default library `''` is left only by catalogues from before: after the
intake's jobs, the worker moves what is in it into a shared library of its
own, "Library" (`libraries::rehome_default`: a series folder whole, a loose
book or a root photo folder into a series folder of its own, as
`libraries::place_in` says; ids kept). An import goes into a library chosen
first (`--into`), its layout inside it, placed the same way.

**One file per book** (M9, wave 2d-4; `koma::pack`). A folder of images the
intake or an import finds is indexed as a photo folder, then packed by the
worker (at its start, and after an import) into one stored archive made from
its page blobs: `<folder>.cbz`, or `.zip` in a cosplay library. Written to a
temporary file, synced and put in the blob store under its hash; then
`Catalog::packed` makes it the book's original, points each page at its
offset in it and moves the book to `<folder>.cbz`, keeping its id. Images go
in unchanged under their own names, or each with its page number in front
where natural order would read them otherwise (a `cover` first), so every
reader shows Koma-1's order. No times are written: the same folder always
packs to the same bytes. `blobs::free_unused` then frees the loose images:
a page's own blob is kept only while it is read from the blob store, its
copies while any book has the page. Undoing an add checks the book by id,
so an import is undone after its folders were packed.

Schema 7 is upgraded in place to 8 (one generated column and its index), so
the catalogue and its page copies are kept; older versions are rebuilt by
the next scan, as before.

## Downloads

`koma::download`. `GET /d/{book}` streams the book's original: a blocking
thread reads 256 KiB chunks into a short queue that the response body
drains, so nothing is held whole in memory or written to disk. A photo
folder is not one file, so it goes out as a stored (uncompressed) ZIP of its
images, in reading order, made while it is sent: each image is read once,
its CRC-32 taken, then sent; its exact size is known before the first byte.
Folders that would need ZIP64 (over 4 GiB or 65,535 images) are not offered.
A file that changed since the scan ends the download with an error, never as
if complete. Every book card on a series page has a download link with the
size.

Byte ranges (M9, wave 2e): `serve::ranged` answers a single `Range` with
206 and `Content-Range` (one outside the file 416; several ranges get the
whole), so a download resumes. `GET /d/s/{series}` sends the series' books
as one stored ZIP made while it is sent: `zipstream::Layout` lays the ZIP
out from the catalogue (each member's name, length, CRC-32 and file), so its
size and every header are known before a byte is read, and
`Layout::write(from, to)` writes any range of it reading only the files it
covers. Each original's CRC-32 is `books.original_crc` (schema 21), taken
when it is stored (`BlobStore::store_original`, `pack`), and by
`blobs::fill_crcs` at the worker's start for those stored before. Takeout
chunks are the same layouts.

**Takeouts** (`koma::takeout`, M9 wave 2e-2). Making one writes only its
plan, in accounts.db (`takeouts`, schema 6: account, title, made, expires,
plan as JSON), so `koma serve` makes it, as it writes other account data.
`takeout::gather` lists the books of the libraries chosen (or, for a guest,
`gather_trash` those of its demotion's trash items, at the place they were
taken from), each at `<Library name>/<path in the library>`
(`library_names`: each name once), with its `metadata.json`
(`takeout::metadata_json`, the format `meta::metadata_json` reads) and the
taker's position (`Accounts::positions`). `takeout::plan` fills chunks up to
`CHUNK_BYTES` (4 GB) and `CHUNK_ENTRIES`, a book with its details, room kept
in each for `koma-takeout.json` (every book's path, chunk, size and BLAKE3,
and the progress; the same in every chunk). `Plan::layout(n)` is the
chunk's `zipstream::Layout`. The plan lives `KEEP_DAYS` (7): until then
`blobs::free_unused` keeps its books' blobs (`Plan::hashes`), so an erase
meanwhile does not break a download. Expired plans are dropped when a
takeout is made. The manifest also lists the libraries (`takeout::Shelf`:
name, kind, shared).

**A takeout imported back** (2e-3): `koma import <folder>` finds
`koma-takeout.json` at its top (`import::manifest`) and imports each
library's folder into the library of that name, shared or the admin's own
(`lib::import_takeout`); one there is none of is made first, a `library`
change queued before the import's. `import::unlike` checks every book
against the manifest's size and BLAKE3, and `--apply` is refused if one
differs. Details come back through each book's `metadata.json`, read at
index as the strongest layer. `tests/takeout.rs` is M9's storage exit
check: a library with an edit, taken out, unpacked and imported into an
empty Koma-1, gives the same books by hash, names and details, its library
made as it was, the books hard-linked. Reading progress (in the manifest)
is not restored: the worker would have to write accounts.db.

**A takeout restored from the browser**: the admin's restore card on
`/takeout` (assets/ui/settings.js) sends the takeout's ZIP parts as file
uploads with `"restore": true` (filed under `restore::LIBRARY`, no library),
then `POST /takeout/restore` `{uploads}` queues a `takeout` change. The
worker (`Run::restore_takeout`) unpacks each part into
`<data>/uploads/restore-<op>/` (`restore::unpack`: stored members only,
plain paths, CRC checked), deleting the part once unpacked; checks
`import::unlike`; then per library (`import::takeout_steps`, shared with
`koma import`) makes the library if needed and runs the import, each book's
journal entry keyed by `<library>/<path>`; all under the one change, so its
undo trashes what it added. The reading progress of the manifest is matched
to the new books by bytes (`Catalog::present_book_by_hash`) and handed to
`koma serve` in `<data>/restored/<op>.json`, since the worker does not write
accounts.db; `serve` checks that folder every 5 seconds and from its start,
keeps the positions for the account (`restore::apply_progress`) and deletes
the file. `tests/takeout.rs` restores a takeout this way into an empty
Koma-1.

## Reader

`GET /r/{book}/{n}` (`ui::reader`), designed in docs/UI/ (wave 3 of
[ui-progress.md](ui-progress.md)), styled by the bundled stylesheet's
`assets/ui/reader.css`, with its own module `assets/ui/reader.js`. It opens
with the top bar (back, the book, the page number, thumbnails, settings,
fullscreen) and the dock (previous and next, the scrubber, the time left,
the keys) showing, the page laid out in the room between them; a turn hides
them. The page is an `<img>` of the page itself; a page with a screen copy
(see Page copies) shows the copy, with a `srcset` of the copy and the page
and `sizes` set to the width a whole page takes, so the browser loads the
page itself only where the copy would not be sharp (a high-resolution
screen, a zoom). Without JavaScript it still reads: the tap thirds are links (in
right-to-left books the left third goes forward), previous and next are
links, and the page number is a form to `GET /r/{book}?n=`, which sends to
that page (clamped to the book). The reader is dark in every theme.

The script loads the book's pages and their copies once from
`GET /b/{book}` (JSON) and turns pages in place, keeping the URL in step:
arrows and `h`/`l` in the book's direction, space / `j` / `k` /
PageDown / PageUp, tap thirds, swipes, and the mouse wheel where the page
fits the screen (one turn a gesture: events less than 300 ms apart are one;
in the strip, zoomed or at fit width or height it scrolls); `m` or Enter
shows the bars, Escape hides them, `g` goes to the page number, `o` opens
the settings. A tap leaves no focus ring on its zone
(keys do). Thumbnails and the scrubber preview use a page's thumbnail, else
its screen copy, else the page itself (no bigger than a thumbnail, or no
copy made yet) (lazy: only those in view
load). Back past the first page it goes to the series. The direction is the
book's own (from its metadata), else its library's, and can be switched in
the settings sheet for the series. That choice and the position are kept
with the account (see Accounts, `kept`), and the server writes the series'
settings into the page. The tap zones are shown on an account's first book,
with what each does; any tap or key puts them away without turning.

Three ways to read, chosen per series in the settings sheet and kept with the account:
**single**; **double**, two pages side by side, both on screen (each at
most half the window wide), the first on the right in right-to-left books:
the cover alone, then pairs, a wide page (wider than 1.2 times its height,
a spread already) alone with the pairs starting again after it, and `s`
shifting every pair by one page; and **strip**, every page in one column at
most 800 px wide, scrolled (space / `j` / `k` move by most of a screen, a
tap shows the bars), where only pages within two screens hold their
picture and the URL follows the page at the top. **Auto**, the default,
reads a book as a strip when most of its pages are tall strips (at least
three times as tall as wide), else one page at a time.

Turns are instant because pages are made ahead. Each coming page is an image
of its own with the page's `srcset` (with Save-Data, its screen copy
only), fetched at low
priority and decoded (`img.decode()`) before it is needed; a turn swaps the
decoded image in, at high priority if it is still loading. How far ahead
follows the reading speed: enough pages for two seconds, from the last five
times between turns (pauses over a minute left out), 2 to 8 pages, plus the
page before; pages outside that are dropped. Measured in Chromium with the
network throttled to 1.6 Mbit/s and 150 ms round trips, reading a page every
4 s and then every 0.6 s: at every turn the page on screen was already
loaded and decoded (at most 3 ms waiting on `decode()`), and no page was
fetched at the turn. That is M4's exit check for pictures; EPUB's (its
position on another device) is in `tests/accounts.rs`.

**Fit**, per series in the settings sheet: the whole **page** in the window (the
default), its **width** or its **height**. A page larger than the window
scrolls, and a turn first scrolls by most of a screen (down for width;
for height towards the reading direction) before it turns; a new page
starts at its start (top; left, or right in right-to-left books), and going
back, at its end. `sizes` follows the fit, so the picture picked is the one
sharp at that size. The page's **background** (black, grey, white) is the
sheet's last setting. **Zoom** (`z`) doubles the pages on
screen, with `sizes` set to the new width so a sharper picture loads;
scrolling or dragging pans, and `z`, Escape, a double click or a turn
zooms out. On phones the browser's own pinch works too, and while pinched
in, taps and swipes don't turn.

The dock also has a **scrubber** (a range input, in the reading
direction): while it moves, a preview of the page under it (its smallest
picture: its thumbnail, else the page); let go, it turns there. **Thumbnails**
(`t`, or the top bar) are a row of every page's smallest picture, loaded
lazily as the row scrolls, the current one marked, the pages already read
dimmed; a click turns there. The row grows the dock, so the page shrinks
rather than being covered. Both need the script and stay hidden without it.

**At the end** of a book, its own page, `GET /r/{book}/end` (the turn past
the last page; prefetched on the last page): the next book in the series
with its cover, its length and the time it takes, and whether the account
started it, with a button to read it from where it was left (the forward
key, space or Enter) and one back to the series (Escape); the series as one
segment a book; up to two other series the account is reading. For the last
book, the way back and "Read it again". It writes nothing.

## EPUB

`koma::epub`, at ingest (`scan::index_epub`). `META-INF/container.xml` names
the package (OPF): its metadata (title, creators, subjects as tags,
language, date, description, series and position from EPUB 3
`belongs-to-collection` or Calibre's tags, `page-progression-direction`),
its files and their order. That metadata is the weakest layer, under
`ComicInfo.xml` and `metadata.json`. The contents come from the EPUB 3
navigation document (its `epub:type="toc"` list), else the EPUB 2 NCX.

An EPUB whose every page (spine document) is only one picture, an `<img>`
or an SVG `<image>` with no text beside it (`epub::only_picture`), is a
comic (M11), fixed-layout (`rendition:layout` `pre-paginated`) or not: its
pictures in spine order, the cover first if the spine leaves it out, are its
pages, it has no chapters, and it opens in the page reader like a CBZ (in
its `page-progression-direction`). A picture missing or not a page format
fails the book. Any other EPUB, fixed-layout with text too, is read as
text. `Book::text` (it has chapters) is what the server goes by, not the
file's extension.

The book's pictures (JPEG, PNG, GIF, WebP) are its **pages**, the cover
first, so covers, page copies, `/p/` and downloads work as for any book.
Its **chapters** (the spine) are rewritten by `epub::clean` and stored in
the blob store as `<hash>.html` (`chapters` table); `toc` holds the
contents. A book's `page_count` is its number of chapters.

`clean` tokenizes the XHTML (quick-xml, forgiving: end tags need not
match, HTML's named entities are known) and writes the body back from an
allowlist: headings, paragraphs, emphasis, lists, tables, figures, ruby,
links and pictures; `section`, `article` and the like become `div`; unknown
elements are unwrapped (their text kept); `script`, `style`, forms, frames,
objects, media, MathML and `hidden` content are dropped with what is in
them; of SVG only `<image>` is kept, as a picture. Attributes kept: `id`
(as `e-<id>`, so it cannot clash with the reader's own), `lang`, `dir`,
`colspan`/`rowspan`, `ol` `start`/`type`, and `href`/`src` rewritten: a
link to another chapter becomes its number (relative to `/e/<book>/`), to a
picture its `/p/` URL; links out keep `http(s):` and `mailto:` only and
open in a new tab without a referrer. Everything is written by `clean`
itself, every text and value escaped, and output stays well-formed
whatever the input. The book's CSS and fonts are not kept: every book reads
in the reader's typography.

**Reading** (`GET /e/{book}/{n}`, `ui::epub`, designed in docs/UI/): a
column of text, one chapter a page, scrolled. The page is complete without
JavaScript: where it is (the series, the contents at `#contents`, chapter n
of N), the chapter, the chapter bar (a segment a chapter, sized by its
length) and the chapters before and after; the last one's "Finish" leads to
the end of the book (`/r/{book}/end`). The next chapter is prefetched. It is sent
with a Content-Security-Policy that allows only Koma-1's own stylesheets,
script and pictures: the cleaner is the first wall, this the second.
`/r/` sends an EPUB to `/e/`.

The text is drawn in the account's settings from the start (the server
writes them into the page). `assets/ui/epub.js` adds the text settings
sheet (Aa): size (16 to 26 px), font (serif, sans, classic), width (narrow,
medium, wide), spacing (tight, normal, loose), page colour (night, dim,
sepia, paper) and justification, kept with the account for every book; how
far through the chapter and the time left in it; the bars hiding as the
text scrolls on, back on scrolling back, a tap or `m`; the contents as a
panel on `c`; the next and previous chapters on the arrow keys,
and the next on space at the end of one. The position is the chapter and
the first block of text on screen (`epos:<book>`), kept with the account;
a book opened from outside it (the series, a search) goes back there, and
`/r/<book>/1` sends an EPUB straight to that chapter. Vertical writing (Japanese books) comes later;
every book reads horizontally for now.

## Search

`koma::search` and the `search` table: SQLite FTS5 with the trigram
tokenizer, so any part of a word matches, in any case, and Japanese and
Korean titles need no word splitter. One row per present series (its name,
and its books' people, genres and tags, so a tag finds the series) and per
present book (its title, else its file name). The worker rebuilds it in one
transaction once indexing is done and before page copies start, when the scan
indexed, removed or moved a book, or when the index is empty (just upgraded).

A query is words and `"quoted phrases"`, each maybe after `author:`, `tag:`
or `genre:`; every term must match. A term is passed to FTS5 as a quoted
string, so nothing typed is read as query syntax. Trigrams need three
characters: a shorter term (`港`) is matched with LIKE on the same rows
instead. `GET /search?q=…&l=…` shows series (cards with covers), books,
then people, genres and tags named like the first plain term, with the
matches in `<mark>`, in every library or one.

Schema 8 is upgraded in place to 9 (the empty index, filled by the next scan).

## Accounts

`koma::accounts`, `koma::auth`, `koma::admin`, `koma::pages`; design in
docs/prototype/design (signin, setup, join, account, users, settings).

- **accounts.db** (`<data>/accounts.db`, SQLite, WAL) is the only thing
  `koma serve` writes: accounts (name, role, argon2id password), sessions,
  sign-in links, passkeys, passkey challenges, wrong-password counts, what
  each account keeps (`kept`), and queued library-setting changes. Tokens
  (sessions, links) are 32 random bytes stored only as their BLAKE3 hash.
  Several `koma serve` can share it; the worker only reads it.
- Passwords are checked or hashed two at a time in the whole process
  (`password::turn`), as each takes 19 MiB: others wait without a thread or
  that memory, and after 5 s are told to try again (`tests/signins.rs`).
- **The gate** (`auth::gate`, a middleware on every route) works out who is
  asking: the sign-in proxy's header when the request comes from a trusted
  address (`--trust-header`, `--trust-proxy`), else the `koma` cookie,
  `<token>.<mac>` with the MAC a keyed BLAKE3 under a key kept in
  accounts.db, so a forged cookie is refused before any lookup. Only
  assets (`/a/`) and `/healthz` are public. A page image, a cover (`/p/`) or
  a video (`/v/`) goes to someone who may see a library with it
  (`Catalog::page_seen`), and only the browser may cache it. The ways in
  (`/signin`, `/setup`, `/join/…`, passkey sign-in) are open. Anything else
  without an account goes to `/setup` (no account yet) or `/signin?next=…`;
  data routes (`/b/`, `/p/`, `/v/`, `/kept`) and form posts get 401. A request that is
  not a GET must come from Koma-1's own pages (`Origin`, else
  `Sec-Fetch-Site`), and the cookie is `SameSite=Lax`.
- **Roles.** Reader, curator, admin (`accounts::Role`). The first account is
  the admin, and there is never a second: `create` makes the first one admin
  and refuses to make another; `hand_over` swaps the role in one
  transaction. The admin manages accounts and the shared libraries'
  settings; each account the settings of its own libraries. Curators get
  their actions from M6 on. `tests/accounts.rs` is M5's exit check: a reader
  is refused (403) on every write, and two accounts never see each other's
  libraries (every page, the reader, downloads, search).
- **Passwords**: argon2id with its default settings (19 MiB, 2 passes), on a
  blocking thread; a name that does not exist is checked against a decoy
  hash, so it takes as long. Five wrong in a row and a name waits a minute.
- **Passkeys** (`koma::webauthn`): ES256 and EdDSA keys, "none" attestation,
  discoverable credentials (sign in without typing a name). The browser's
  answer is checked for its type, a fresh challenge (stored hashed, used
  once, 5 minutes), the origin (`https://<Host>`, or plain HTTP on
  localhost only), the site's id hash, user presence, the signature and a
  rising counter. CBOR, COSE and DER are read by Koma-1's own small, bounded
  readers, fuzzed; signatures are checked with the RustCrypto `p256` and
  `ed25519-dalek` crates (pure Rust).
- **What an account keeps** (`koma::kept`): reading positions (`pos:<book>`,
  `epos:<book>`), reader settings per series (`dir:`, `mode:`, `shift:`,
  `fit:`, `bg:`) and the readers' own (`seen`, `esize`, `efont`, `ewidth`,
  `espace`, `epage`, `ejustify`). The
  reader and EPUB pages carry the account's values for that book in
  `<html data-kept>`; the scripts send changes in a `sendBeacon` to
  `POST /kept` (batched for 1–2 seconds, and when the page is left). Keys and
  values are checked against that list. At sign-in, the form brings what
  the browser kept in `localStorage` before accounts; it is added where the
  account has nothing, and the answer clears the browser's storage
  (`Clear-Site-Data: "storage"`).
- `koma account link <name>` prints a sign-in link from the shell (making
  the account, the admin if it is the first).

## Organising

`koma::organise` (plans, the worker's side), `koma::journal` (the
catalogue's side), `koma::curate` (pages and requests); design in
docs/prototype/design (select, move, jobs, trash, details).

- **One write path.** `koma serve` checks who may make a change
  (`curate::may_organise`: the admin in shared libraries, the owner, by
  account id, in a private one), shows its plan, and queues it in accounts.db
  (`ops`: kind, JSON payload, title, and a `control` the pages set to pause
  or cancel). The worker looks every 250 ms (between scan jobs too, on a
  second connection) and carries out each change in order
  (`organise::run`), recording its state and progress in the catalogue
  (`ops`), so serve still never writes the catalogue. A request waits up to
  3 seconds for its change, so quick ones show at once; then it redirects
  with `?done=<change>` for the undo note.
- **Kinds**: `move` (books to a series, or a new series folder), `series`
  (move or rename a series folder), `merge`, `trash`, `restore`, `erase`,
  `details` and `undo`, and `rename`, `tidy`, `upload`, `import`.
- **Plans** (`organise::plan`) only look: every step's old and new path,
  numbered “(2)” where the catalogue (`Catalog::path_taken`) or an earlier
  step has the name. The worker
  makes the plan again when it applies it, and each step first checks
  whether it is already done, so a change cut short by a stop or a kill is
  finished on the next start.
- **Only rows move** (M9, wave 2d). A book's bytes are in the blob store
  (its original, or its photo pages), so a move or rename changes the
  catalogue alone: the book (`Catalog::move_book`, through `relink`, so its
  id, progress, edits and date added stay) or the folder
  (`Catalog::move_folder`: every series and book under it), and a journal
  line (`journal`: change, action, book, series, from, to).
- **Undo** (`undo` change) checks every line first, in the catalogue: each
  book or folder still at `to`, each old place free, each trash item still
  there; then replays the journal backwards. An erase cannot be undone.
- **The trash** is the paths `.koma-trash/<change>/<old path>` in the
  catalogue. A trashed book stays there, gone and marked with its trash
  item (`books.trash`), so it is not forgotten; restoring puts its path
  back keeping its id. Erasing forgets its rows, and then
  `blobs::free_unused` removes every blob whose hash no book (in the
  library or the trash) still has: originals, pages, chapters, and the
  copies made from them (`BlobStore::sweep`, by the hash in the name).
  It runs after an erase or an empty, after the keep time erases, and
  once when the worker starts. A book's file goes only if the catalogue
  let go of it: triggers write its hash in `released` when a book is
  erased or its file replaced, or a kept original is freed. One the
  catalogue never knew (koma.db lost, or an older one put back) is kept
  and counted. The worker also notes the last change it took up in
  `<data>/changes.last`, and never makes one again that a newer catalogue
  made: its ids may be other books' (`tests/lost_catalogue.rs`). A blob two books share stays while either
  is kept, and is never mentioned to anyone (a duplicate is reported only
  in the folder it is added to). The worker erases items past the keep time
  (accounts.db `meta` `trash-days`, 30 by default, 0 for never) once a
  minute.
- **Edits** are `edits (book, field, JSON value)`, written over the
  details after every index (`journal::apply_edits`), so a rescan keeps
  them. A `<name>.metadata.json` next to an archive taken in or imported
  is read at index as the strongest layer; Koma-1 no longer writes one
  (takeout, wave 2e, will).
- **Jobs**: `/jobs` lists changes (the admin sees everyone's, others their
  own), and `GET /jobs/events` streams their state as server-sent events
  every half second; `assets/ui/settings.js`
  updates the page from it.
- **Progress** on series pages comes from what the account keeps
  (`pos:`, `epos:`): the edge strip and corner tag of each book, Read on
  to the one read last (`ui::series::Start`), and read or unread from
  select mode. Marking keeps what the positions were (`marked`), so its
  note's Undo (`POST /marked/undo`) puts the last marking back.
- Schema 13 adds `books.trash`, `ops`, `journal`, `trash` and `edits`;
  accounts.db schema 2 adds `ops`. `tests/organise.rs` is M6's exit check:
  a series moved and renamed keeps its id, progress and edits through a
  rescan, and comes back from the trash with its progress after its
  folder's parent was removed.

## Naming standard

Every example in the tables of [koma1/naming.md](koma1/naming.md) is a test: `tests/naming_baseline.rs` reads
that file and checks each row, so the tables and the code can't drift apart. Add a row there to pin a new
case, and keep the headings and table layout. A new metadata format is one parser added to `PARSERS` in
`crates/koma/src/meta.rs`, placed by strength.

`koma::naming` (names and plans), `koma::rename` (pages); rules and examples in koma1/naming.md, whose
"Naming standard" table `tests/naming_baseline.rs` checks: each name built, and read back by
`names::book_name` as what it was made from.

- `naming::build` makes `(Event) [Circle (Author)] Series - Ch. 003 [EN]` from `Parts`; `Widths::of` pads
  to the digits of the series' largest chapter and volume. The author, circle and language a book lacks are
  the series' most common; the event is kept from its old name; the language from its details or its old
  name's last brackets.
- `naming::series_rows` / `library_rows` give every book's status: `Same`, `Rename`, or `Fixup(why)` (no
  number in a series of several, or a clash: two targets alike, or one taken in the catalogue by a book not moving,
  without case). Names kept as they are (accounts.db `kept_names`, from the fix-up queue; catalogue
  `name_keep`, from an undone tidy) are left out.
- A rename is an ordinary change (`rename`: book ids and new file names), carried out and undone by
  `koma::organise` like a move. A fix-up first queues the answers as details (so the catalogue and the name
  agree, and a rescan reads the same), then the rename.
- **The cosplay tidy** (`organise::tidy`) runs after each worker pass and after each batch of changes: for
  every cosplay library (`naming::cosplay_libraries`: by its settings or its folder name), every book not
  under `<library>/<Cosplayer>/<Set>/` moves there (`naming::tidy_rows`, reading `names::cosplay_name`). It
  is the worker's own change, with a negative id and its kind and title in the catalogue's `ops` (schema
  14), listed on `/jobs` for curators and the admin and undone like any other; undone, its books' paths go
  in `name_keep`, so it is not done again.
- `tests/naming.rs` is M7's exit check: 500 made-up messy files in five series renamed through the naming
  page, then undone, give back byte-identical paths, contents and folders. It also covers padding, clashes,
  the fix-up queue, and the tidy.

## Uploads

`koma::drops` plans what a drop becomes (rules in docs/prototype/design/README.md, "Uploads"): a pure function of
the dropped paths and sizes, the text of any `metadata.json` or `ComicInfo.xml` among them, where it was
dropped (a library, a collection or cosplayer, a series or set) and the library's kind. Nothing is read
from the disk, so the plan the browser shows is the one the worker carries out.

- `drops::plan` gives the jobs: a dropped file sent as it is (`File`), or images packed into one archive
  (`Pack`: pages in natural order, metadata files after), each with its place (an existing series, or
  `[collection/]folder` in the library); and the files refused (videos outside cosplay
  libraries) and ignored (hidden, `__MACOSX`, `Thumbs.db`, `..`, other files). Folders are read in natural
  order, so the plan does not depend on the order the browser listed them in.
- Cosplay sets are placed by `drops::where_set` from the folders down to them: the first name that says
  `Cosplayer - Set`, else the last three folders as cosplayer, set and variant.
- `drops::name_to_standard` gives each job its name under the naming standard, from its own name, its
  metadata, the other files landing with it and what the library already knows there (`Known`), or a note
  why it keeps its dropped name (no number in a series of several, two files alike, a set with no
  cosplayer). A cosplay name reads back through `names::cosplay_name` as the place it lands in, so the tidy
  leaves it there. CB7 lands as CBZ either way.
- `koma::staging` keeps uploads in `<data>/uploads` until the worker files them: `<id>.part` (the bytes so
  far) and `<id>.json` (owner, library, kind, name, size, drop). A file is sent in pieces, each at the
  offset the server has; a body cut off keeps what arrived. A pack is a stored ZIP built as its images
  arrive (`archive::zipout`, ZIP64 when an offset or the directory needs it): each image goes to a file of
  its own first (its CRC and size go before it), so one cut off is dropped and sent again. Uploads
  untouched for a day are swept when the next starts.
- `koma::upload` is the JSON API over it (`/up`, see the module). Only the account that started an upload
  sees it; adding needs a library the viewer may organise. Bytes are written by a task of their own, so a
  dropped request leaves the upload whole; until it ends the upload answers 409 “busy”.
- `POST /up/plan` answers the plan for a drop with, for each file, the folder it lands in (`path`), whether
  that series is new, and its standard name (`to`) from what the catalogue knows there (`Known`: the
  series' name, its most common author, circle and language, its numbers). `POST /up/commit` hands
  finished uploads to the worker as one `upload` change (`{upload, path, name}` each, checked: a safe place
  in the library, an upload of the viewer's for that library), with what failed in the browser.
- The worker files a drop (`organise`, kind `upload`; `koma::filing`): each upload checked as ingest reads
  a book (the ZIP index, every page's size and CRC; an EPUB's container; a CBR read whole in the
  sandbox, a PDF read through there (nothing drawn: ingest draws it), both then filed as they are), a CB7 rewritten as a stored CBZ first, skipped when a file with the same bytes is in the folder already (sizes, then BLAKE3), numbered
  `(2)` on a clash of names, moved in (a rename, or a copy synced to disk across drives), indexed at once
  (`scan::index_now`) and journaled as `add`. Undo sends each added book to the trash. A damaged archive
  says what is wrong: an index that points to the wrong places, a page cut off, or a page whose bytes
  differ from its checksum.
- **Importing a folder** (`koma::import`, M9): `import::plan` finds the books of a folder by the
  scan's rules (`scan::list_folder`), at the same places in the library, each new, already there
  (`filing::same_file_in`) or with its place taken (a `(2)`), and tries one real hard link from the
  folder into the library to say whether links work (`EXDEV`: two mounts; `EPERM`: another user's
  files under `fs.protected_hardlinks`). `koma import <folder>` prints it; `--apply` queues an
  `import` change under the admin's name. The worker plans it again and places each book
  (`import::place`: a hard link, else a copy synced before it gets its name), indexes it at once and
  journals it as `add` with the book's place in the folder, so a change taken up again after a stop
  skips what it placed; undo sends the books to the trash. The folder is only read.
  `tests/import.rs`: the plan, the links (same inode), the folder untouched, the undo.
- `koma::uplog` writes the upload log, `<data>/logs/uploads-YYYY-MM.log`: one entry per drop, files that
  went in fine only counted, every failure (the worker's and the browser's) on a line with its reason.
  The change's message on `/jobs` is the same summary.
- The pages: `GET /add?l=<library>[&c=<collection>]` or `?s=<series>` is the drop zone (also file and
  folder pickers); `assets/ui/add.js` reads the drop by name, asks `/up/plan`, shows the review
  sheet (each file's place and name, a switch for the standard names, a box per file), then sends files in
  8 MiB pieces and packs image by image, retrying with backoff and resuming at the server's offset (Pause
  waits between pieces), and commits; the note it ends with has the change's Undo. `GET /uploads[?m=YYYY-MM]` shows the log: each account its own drops and those to libraries it
  may organise. Not built yet: dropping straight onto a library or series page (the series page links to
  `/add?s=`), and a log entry for an upload the browser never finished (it is swept after a day).
- `tests/upload.rs` is the other half of M8's exit check: a 2 GB upload cut twice (at 700 MB and 1.5 GB)
  and resumed arrives byte for byte (`koma_fixtures::bulk` makes bytes from their offset, so nothing is
  kept in memory); also packs, refusals and privacy, and a drop planned, sent, filed (CB7 converted, a
  duplicate skipped, a damaged archive refused, the log written), shown on the pages and undone.
- `tests/drops.rs` is half of M8's exit check: the golden set `tests/drops_golden.json` (25 made-up drops)
  gives exactly the expected plans; it also checks the standard names.

## The new UI

Milestone U ([ui-progress.md](ui-progress.md)) rebuilt the UI to the design
pages in [UI/](UI/README.md), one screen at a time; `koma::ui` holds it.
The prototype's pages are gone (wave 7-1); `koma::html` keeps only the
small helpers every page uses (escaping, sizes, dates).

- **Pages** are maud templates (`html!`, checked when the code compiles).
  `ui::page::document` is every page: `<html>` with the account's theme
  (`data-theme`, and `data-follow` to follow the system), the font preload,
  the stylesheet and the Speculation Rules that fetch a page when the
  pointer rests on a link to it (not downloads, page images, assets,
  uploads, live events or takeouts; not a link marked `data-no-prefetch`).
- **One stylesheet**, `ui::assets::css_url()`: the `@font-face` rules,
  `assets/ui/tokens.css` (the six themes, each setting the same eight
  properties, and the tokens every theme shares) and `assets/ui/base.css`.
  Screens add their own stylesheets and scripts next to it.
- **Fonts** in `assets/ui/fonts`: Inter Tight, Literata (with italics) and
  JetBrains Mono, Fontsource's variable cuts (weights 100 to 900) in Latin,
  Latin Extended, Cyrillic, Greek and Vietnamese subsets; a browser fetches
  only the subsets a page's text needs. Each is served at
  `/a/<file>.<hash>.woff2`, cached for good.
- **The shell** (`ui::shell::page`): the sidebar (Library, Ingest for
  those who may add, the libraries with their colour and series count, a
  slot for the ingest card), the top bar (search, `/` to go to it) and the
  account menu, a `popover` with the theme picker. On a phone (720 CSS
  pixels and narrower) the sidebar is a drawer behind the menu button (a
  checkbox, no script); a tablet gets the desktop layout.
- **Themes** are kept with the account (accounts.db schema 7: `theme`,
  `follow`), read with it on every request (`Viewer::theme`), so a page is
  in its theme from its first byte. `POST /theme` (`theme`, `follow`,
  `back`) saves a choice; the shell's script applies it at once and posts
  it with `X-Koma-Fetch` (204), a plain form comes back to `back` (a path on
  this server only).
- **Components** (`assets/ui/components.css`, `ui::parts`): buttons
  (`.btn`, `.primary`, `.light`, `.danger`), pills, the segmented switch,
  chips, tags, progress bars (`--p`), cards and panels, the note after a
  change with its Undo (`parts::done_note`), the floating action bar
  (`.actions`), sheets (a `<dialog class=sheet>`), and the empty and error
  states (`parts::state`, in four tones).
- **The pages before the library** (`ui::gate`): sign in (a passkey first
  where the browser can, then name and password), the first start's two
  steps (`/setup`, then `/libraries/new`), a sign-in link (`/join/<token>`),
  a link that no longer works, and a refusal (403). A tilted mosaic of
  coloured tiles beside the form; on a phone or a narrow window, a strip of
  them over it. Their fields and the passkey hooks (`assets/ui/account.js`)
  are the prototype's.
- **Preview**: `cargo run -p koma --example ui_preview -- 127.0.0.1:8090`
  serves the shell and every component with made-up libraries
  (`/?theme=paper` for another theme) and the pages before the library
  (`/signin`, `/setup`, `/first`, `/join`, `/dead`, `/refusal`), the
  library (`/l/manga`), the collections (`/collections`) and a series
  (`/s/4`, `?select` for select mode), to look at a wave's work at desktop,
  tablet and phone sizes.
- **Icons**: Lucide's, in `assets/ui/icons` (only those used), written into
  the page as inline SVG by `ui::icons::icon`. To add one, copy its file
  from the `lucide-static` package and name it in `icons!`.

## Both together

`koma run` (`together.rs`), the image's default, serves in its own process and
keeps `koma worker` as a child: its low priority is a process's, and the
system may stop it for its memory without taking the server along (it is made
the first to go). A worker that stops is started again, after 1 s, then twice
as long each time, up to 60 s. On SIGTERM it gets 8 s to finish its job. If
the server is killed, the kernel tells the worker to stop. `koma serve` and
`koma worker` in two containers work as before.

The pages know whether a worker runs from its lock on `<data>/worker.lock`,
tried for a moment; without one, the library pages, Add files, Jobs and
Libraries say so. `tests/together.rs` kills each of the two.

## Serving

`koma serve` (`koma::serve`) opens the catalogue read-only and answers with
finished HTML from `koma::ui` (above): each screen is a page of its own, and
adds its own script for what is interactive. Every form works without it.

A library page (`ui::library`) shows a library's collections first (as
stacks, when browsing All by title), then its series: a grid that scrolls
on, in chunks of `GRID_CHUNK` (60, whole rows at every width) appended by
`assets/ui/library.js` (without the script, the chunks are `?page=` pages),
or `?view=table`, a real `<table>` of `TABLE_PAGE` (50) rows a page with
Previous and Next, each heading a link to `&sort=<column>` (`-<column>` the
other way round, `aria-sort` says which). Each cover is the cover copy
(filling 600 x 900, see Page copies) of the first page of the series' first
book (or the page its metadata names); else its screen copy, or the page
itself if it needs none; until its copies are made after the upgrade to
schema 27, the old 720 JPEG copy. Covers are looked up only for the cards on the page.
Covers are neither lazy nor decoded asynchronously: the script appends a
chunk three screens before its end, so its covers are in before they are
in view, and the first `EAGER_COVERS` (18, about a screen) of each are
fetched first. With `loading="lazy"` and `decoding="async"`, Chrome at
times left a loaded cover unpainted until the pointer went over its card,
which showed only its colour. Cards stay in the page once appended (the
browser drops the pictures it no longer shows); a chunk that fails to load
is asked for again.

The shelf is paged in SQL: `series.collection` is a generated column
(schema 10) and `series_shelf (library, collection, name)` and
`series_names (library, name)` are indexes in natural order, so a chunk
reads its rows without sorting the library on each request; the table
counts books in one pass and looks up people and genres only for the rows
shown.

M3's exit check: `tests/exit_m3.rs` serves 10,000 made-up series and walks
every grid chunk and every table page by their plain links, every series
once.

| Route | |
|---|---|
| `GET /` | the first library with something in it: its banner (Read on), then its collections and series |
| `GET /l/{folder}` | a library (folder name percent-encoded); both take `?c={collection}` (one collection's series), `?show=` (a filter), `?sort=`, `?page={n}`, and `?view=table` |
| `GET /recent` | what the account read lately, then what came in lately, across its libraries |
| `GET /collections` (`?l={folder}`) | the collections of one library, or of every library |
| `GET /settings` | the settings menu, as a page of its own (a phone's way in) |
| `GET /appearance`, `POST /theme` | the colour themes; saving one (see The new UI) |
| `GET /reading`, `POST /reading`, `POST /reading/reset` | reader defaults, and the series with settings of their own |
| `GET /libraries` (`?l={folder}`), `POST /libraries` | the libraries and their settings; a change is queued for the worker |
| `GET /takeout`, `POST /takeout` | the viewer's takeouts, and making one (`l`: library folders, or `trash` for a guest's kept ones) |
| `GET /takeout/<id>/<n>` | the `n`th chunk of one of the viewer's takeouts, a stored ZIP made while it is sent, with byte ranges |
| `POST /takeout/remove` | forget a takeout's plan |
| `POST /takeout/restore` | the admin's takeout, its parts sent as uploads (`{uploads}`), restored as one change |
| `GET /d/s/<series>` (`?b=<book>`…) | the series' books (or those picked) in one stored ZIP made while it is sent (`zipstream`), with byte ranges |
| `GET /libraries/new`, `POST /libraries/new` | make a library (name, type; shared for the admin, else private); before any library, setup's second step |
| `POST /libraries/remove` | remove an empty library |
| `GET /signin`, `POST /signin`, `POST /signout` | signing in and out |
| `GET /setup`, `POST /setup` | the first account, the admin, with the setup code from the log |
| `GET /join/{token}`, `POST /join/{token}` | a sign-in link: choose a password |
| `GET /account`, `POST /account/{password,signout,passkey}` | one's own account |
| `GET /users`, `POST /users/{add,role,link,remove,handover}` | accounts, the admin's |
| `POST /passkey/{new,add}`, `POST /passkey/signin/{begin,finish}` | passkeys (JSON) |
| `POST /kept` | what the account keeps (form fields from `sendBeacon`) |
| `GET /s/{id}?select` (`=all`, `=unread`), `POST /organise` | select mode: mark read or unread, move, details, delete |
| `POST /marked/undo` | put back the positions the last marking changed |
| `GET /move`, `POST /move` | where to move books or a series, the plan, and applying it |
| `GET /l/{folder}?select` (`=all`), `POST /many` | a library's organise mode: collections and series picked, then mark read or unread, naming, rename, move, trash |
| `GET /many/move`, `POST /many/move` | moving (or renaming a collection of) the series picked, folder by folder: one `series` change with `many` |
| `GET /details`, `POST /details` | editing one or several books' details |
| `GET /trash`, `POST /trash` | the trash: restore, delete for good, keep time |
| `GET /naming?s=…` (several `s` for those picked) or `?l=…`, `POST /naming` | the rename plan of a series, several, or a library, and applying it |
| `GET /fixup`, `POST /fixup` | the fix-up queue: rename from answers, or keep the name |
| `GET /jobs`, `GET /jobs/events`, `POST /jobs/{id}/{pause,resume,cancel,undo}` | changes, live |
| `GET /search?q={query}&l={folder}` (`&k=`) | all results, in every library or one (see Search) |
| `GET /search/quick?q=&l=`, `POST /search/recent` | the quick search panel's results, as HTML; a search kept as recent |
| `GET /add` (`?l=`, `?c=`, `?s=`), `GET /uploads` | adding files (see Uploads), and the upload log |
| `GET /s/{id}` (`?order=desc`) | a series: its banner, facts and books, each with its cover; More by its author |
| `GET /a/{name}.{hash}.{ext}` | the stylesheet, the scripts and the fonts (`ui::assets`), cached for a year |
| `GET /d/{book}` | the book's original: the file as it is, or a photo folder as a stored ZIP of its images in reading order |
| `GET /r/{book}/{n}` | the reader, page `n` (1-based): see Reader |
| `GET /r/{book}?n=` | to page `n`, clamped (the page number typed without the script) |
| `GET /r/{book}/end` | the end of a book: what is next |
| `GET /e/{book}/{n}` | an EPUB's chapter `n` (1-based): see EPUB |
| `GET /b/{book}` | the reader's JSON: the book's pages with their sizes, screen copy and thumbnail |
| `GET /p/{hash}.{ext}` | a page's bytes, for who may see its library, `Cache-Control: private, max-age=31536000, immutable`, `ETag` = hash |
| `GET /p/{hash}.{kind}.{width}.c{version}.jpg` | a page copy (`cover`, `thumb` or `screen`; `copies::url`), cached the same way; 404 if that copy was not made, or not with this version |
| `GET /p/{hash}.{width}.v{version}.{format}` | a copy of the chain before schema 27, while `old_copies` lists it |
| `GET /healthz` | health check: 200, or 503 and why pages cannot be answered |

Page bytes come from the book's original in the blob store at the recorded
offset (stored pages), or from the page's own blob (pages that were
compressed, photo folders' images, and copies): nothing is
decompressed or resized at request time. The reader shows them through
`<img>` and, where a page has a screen copy, `srcset` (see Reader). Each
page is read with one positioned read; a true
`sendfile()` path can replace it later if the budgets ask for it. Until the
first scan, `/` answers 503.

The test `crates/koma/tests/read.rs` is M1's done-test: it scans the made-up
library, then walks it over HTTP from the library to the last page of every
book and checks every image against the original bytes.
