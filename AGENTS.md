# AGENTS.md

Quick orientation for any agent contributing to Koma-1. Direction: [DIRECTION.md](DIRECTION.md). Repository rules:
[CLAUDE.md](CLAUDE.md) — they apply to every agent, not only Claude.

## What Koma-1 is

A self-hosted server for manga, comics, books and cosplay sets, shipped as Docker on Linux, with a web library and
reader. What matters, in order: **the speed of the UI and of every interaction, then memory, then size.** Devices, in
order: desktop QHD (2560 × 1440), tablet (1600 × 2560), phone (1216 × 2640).

## The UI

The UI was rebuilt from the ground up ([docs/ui-progress.md](docs/ui-progress.md)), to the design pages in
[docs/UI/](docs/UI/README.md). Design it to be good to use on the
devices above; there is **no size limit** on CSS, JavaScript or pages, and no rule against frameworks, fonts, icons
or motion. Judge a choice by how fast the UI answers (measured in a browser on every pull request) and how well it
works, never by its size. The prototype's UI and its design pages ([docs/prototype/](docs/prototype/README.md)) were
built under old size rules: use them for what they show works, not as constraints.

## The engine (keep it)

- **One Rust binary** (axum + tokio) with modes `serve`, `worker`, `scan`, `import`. Static musl build, `FROM
  scratch` image.
- **Ingest does the work, serving does not.** The worker hashes (BLAKE3), indexes archives and makes page copies
  (widths, JPEG/WebP/AVIF) once; nothing is resized or converted on request.
- **Content-addressed, immutable page URLs** (`/p/<hash>.<width>.<format>`, cached for a year).
- **SQLite** (WAL, FTS5 trigram search) for the catalogue; a content-addressed blob store for books.
- **Managed storage:** only the worker writes the blob store; organising is journaled worker jobs (plan, dry run,
  apply, undo); deletes go to a trash.
- **Hardened archive parsing:** fuzzed, size/ratio/pixel limits, no path traversal.

## Not planned

- On-the-fly image resizing or transcoding at request time.
- Writes to the stored books from `koma serve` or from outside Koma-1, or any write that skips the journal.
- Scrapers or downloaders of other sites; recommendations and social features.

## Budgets (CI-enforced)

[budgets.toml](budgets.toml) holds the budgets — image size, idle RAM, time to first byte, cold start, the worker's use
of its CPUs, and the UI's speed in a browser, every screen — checked by `cargo xtask budgets` on every pull request in a container capped at 2 CPUs and
1 GB (the floor, not the machine to tune for). Raise one only with a `Budget change:` line in the pull request saying
why. The UI has no size budget. Every theme's text contrast is checked on the real pages in the same run (WCAG AA).

## Commands

See [docs/development.md](docs/development.md) for build, test and budget commands.

## Before you start

1. Read [DIRECTION.md](DIRECTION.md) and check [docs/GOALS.md](docs/GOALS.md) for the goal your work belongs to.
2. For UI work: design pages for desktop QHD come first, approved by the owner before code.
3. Follow CLAUDE.md: no personal data, no real titles or people (use made-up names like "Starfall"), check your diff
   before pushing.
