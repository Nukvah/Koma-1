# Koma-1

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="crates/koma/assets/brand/logo-on-dark.svg">
  <img src="crates/koma/assets/brand/logo-on-light.svg" alt="Koma-1" height="64">
</picture>

A self-hosted server for manga, comics, books and cosplay sets: one Rust
binary, with a web library and reader that should feel instant.
Where it is going: [DIRECTION.md](DIRECTION.md). Contributing: [AGENTS.md](AGENTS.md).

**Status: the prototype (M0 to M9) is done, and its UI is rebuilt from the
ground up (milestone U); what comes next is in [docs/GOALS.md](docs/GOALS.md).** What it does today:
`koma worker` indexes a library of CBZ, ZIP, CB7, CBR, PDF and EPUB files and photo
folders into SQLite and keeps it up to date, and `koma serve` shows it in a
browser, in six colour themes, on a desktop, a tablet or a phone: libraries
and collections as an endless grid or a sortable table, what was read and
added lately, search as you type from anywhere (`/`), series pages,
downloads of the originals, and a reader: pages one or two at a time or as a
strip, with a scrubber, thumbnails and zoom, and EPUB books as text with
their contents. Pages are shown as they are; the worker makes an AVIF cover and
thumbnail of each (with a JPEG for browsers without AVIF), and a screen-sized copy of a page too large to read on
(over 3000 or 3700 px, as each library's settings say). Everyone signs in (a password, a passkey, or a sign-in proxy); each account
keeps its own reading positions and reader settings across devices, and has a private folder,
`/data/library/~name`, that nobody else sees. The admin (in the shared libraries) and users (in their own
folder) move, merge, rename and delete series
and books, and edit their details: each change is planned first, journaled, and undoable, and
a delete goes to a trash that keeps it for 30 days. A series or a library can be renamed to the
naming standard (`(Event) [Circle (Author)] Series - Ch. 003 [EN].cbz`) from a plan, with a
fix-up queue for what is ambiguous, and cosplay libraries keep themselves in
`Cosplayer / Set /` folders. Files and whole folders can be dropped into the browser: the server
shows where each lands and under what name first, uploads resume after a dropped connection,
and a drop is filed as one undoable change, with a monthly upload log.

## Run

```sh
docker build -t koma .
docker run --read-only --cap-drop ALL -p 8080:8080 koma serve
curl http://localhost:8080/healthz   # ok

# Everything in one volume: the books in /data/library, the catalogue and blobs next to them
docker run --read-only --cap-drop ALL -v koma-data:/data koma scan
docker run --read-only --cap-drop ALL -v koma-data:/data \
    -p 8080:8080 koma serve        # then open http://localhost:8080
docker logs <container>            # the setup code for the first account, the admin
```

One binary, three modes:

| Command | Does |
|---|---|
| `koma serve` | HTTP server: the library, series and reader pages, page images, `/healthz`. |
| `koma worker` | Indexes the library once at start, then makes page copies and carries out the changes made in the UI. |
| `koma scan` | Scans the library once and exits (3 if some books could not be read). |
| `koma import <folder> --into <library> [--apply]` | Plans bringing a folder of books into a library, once (an unpacked takeout needs no `--into`); `--apply` hands it to the worker (undoable on `/jobs`). Hard links where possible, copies otherwise; the folder is only read. |
| `koma scrub` | With the worker stopped: frees what nothing needs, re-hashes every stored book and page, and reports any changed or missing (exit 3). |
| `koma account link <name>` | Prints a sign-in link for an account (made if missing): a lost password, or the first account. |
| `koma healthcheck` | Exits 0 if the local server is healthy; the image's `HEALTHCHECK`. |

`--listen <ip:port>` or `KOMA_LISTEN` sets the address (default `0.0.0.0:8080`);
`--data` / `KOMA_DATA` (default `/data`) sets the data folder, which holds
the library in `library/`. `--trust-header` and `--trust-proxy` sign
people in through a sign-in proxy (see [docs/running.md](docs/running.md)).
Logs are JSON lines on stderr.

## Licence

Koma-1 is licensed under either of the [MIT licence](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option. The H.264 and
HEVC decoders in `crates/koma-h26x` come from threers, under the
[MIT licence](crates/koma-h26x/LICENSE-threers).

Unless you say otherwise, any contribution you submit for inclusion in Koma-1,
as defined in the Apache-2.0 licence, is dual licensed as above, without any
additional terms or conditions.

## Third-party notices

This software is based in part on the work of the Independent JPEG Group
(through jpegli, built with libjpeg's headers).
It includes jpegli (from libjxl), Copyright (c) the JPEG XL Project Authors,
and Highway, Copyright (c) the Highway Project Authors, both under the BSD
3-Clause licence, for JPEG; libwebp, Copyright (c) 2010, Google Inc., under the BSD
3-Clause licence; and libavif, Copyright (c) 2019 its authors, and libaom,
Copyright (c) 2016, Alliance for Open Media, both under the BSD 2-Clause
licence (libaom also under the Alliance for Open Media Patent License 1.0),
for AVIF. AVIF pages are read with rav1d, Copyright (c) 2018-2024,
VideoLAN, the dav1d authors and the Internet Security Research Group, under
the BSD 2-Clause licence, and avif-decode, Copyright (c) 2021 its authors,
under the BSD 3-Clause licence; avif-parse, which reads their boxes, is under
the Mozilla Public License 2.0, its source unmodified on crates.io. Video
thumbnails are decoded with rav1d (AV1) and with threers' H.264 and HEVC
decoders, from threers-codec 0.1.2, under the MIT licence, vendored in
`crates/koma-h26x` with their notice. PDF pages
are drawn with hayro, which includes the standard PDF fonts from PDFium,
Copyright 2014 PDFium Authors (original code Copyright 2014 Foxit Software
Inc.), and Adobe's CMap resources, Copyright 1990-2023 Adobe, both under the
BSD 3-Clause licence. Every
other dependency is under the MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause,
Zlib, Unicode-3.0 or CC0-1.0 licence; `cargo deny check` lists them.

The interface's fonts, Inter Tight (Copyright 2022 The Inter Project
Authors), Literata (Copyright 2017 The Literata Project Authors) and
JetBrains Mono (Copyright 2020 The JetBrains Mono Project Authors), are under
the SIL Open Font License 1.1. Its icons are Lucide's, Copyright (c) Lucide
Icons and Contributors, under the ISC licence, some derived from the Feather
project, under the MIT licence. Their licence texts and copyright notices
are in `crates/koma/assets/ui/`.

## Docs

- [docs/running.md](docs/running.md): running Koma-1 with Docker or Compose: folders, accounts, scans, health
- [docs/development.md](docs/development.md): building, testing, budgets, test libraries
- [docs/naming.md](docs/naming.md): what Koma-1 reads from file names and metadata files
- [docs/GOALS.md](docs/GOALS.md): what comes next
- [docs/video-thumbnails.md](docs/video-thumbnails.md): the plan for video thumbnails without ffmpeg, and what was tried
- [docs/ui-progress.md](docs/ui-progress.md): the UI rebuild (milestone U), wave by wave, and the decisions it took
- [docs/UI/](docs/UI/README.md): the UI's design pages (Afterglow) and its colour themes
- [docs/prototype/](docs/prototype/README.md): the prototype (M0 to M9), its roadmap, M9's log and its UI design pages
