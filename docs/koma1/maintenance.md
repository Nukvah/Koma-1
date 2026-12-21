# Maintenance

## The data folder

| In `/data` | Holds |
|---|---|
| `koma.db` | the catalogue: every book's name, folder, series and details. It is the library |
| `blobs/` | the books' files and the page copies (covers, thumbnails and screen copies, in AVIF and JPEG), named by their hash |
| `accounts.db` | the accounts, with their reading positions and settings |
| `changes.last` | the last change the worker took up, so that none is made twice if `koma.db` is replaced |
| `uploads/` | uploads waiting to be filed |
| `logs/` | the upload log, one file a month (`uploads-YYYY-MM.log`) |
| `library/` | books to take in [at the very first start](adding-books.md#start-with-books-in-datalibrary), if you put any there |

Do not change these files by hand, other than your own in `library/`. One
worker or `koma scan` can use a data folder at a time; a second one exits with
an error.

## Health and logs

- `GET /healthz` answers `ok`. The image's health check uses it, so
  `docker ps` shows the server as healthy. The worker answers no HTTP, so its
  check is turned off in the [Compose file](install.md#start-it-with-docker-compose).
- Logs are JSON lines: `docker compose logs serve`, `docker compose logs worker`.
- A scan ends with a `scan: done` line. It counts the books indexed,
  unchanged, failed and removed, the folders read and skipped, and the pages
  given copies, with the time it took (`ms`) and the CPU time it used
  (`cpu_ms`).

## Stopping and restarting

`docker stop` stops the server within a second, and the worker after the book
it is on. A worker killed in the middle of a book picks that book up again
when it starts. A book that stops the worker three times in a row is skipped
and logged.

## Sharing the CPU

The worker makes page copies on every CPU it may use, as many pages at once as
fit in half its memory, at the lowest priority (nice 19). Nice only orders the
threads of one container. Between containers the kernel shares CPU by weight,
which is why the Compose file gives the worker `cpu_shares: 256` (the server
keeps the default 1024). A CPU limit (`cpus:`) caps the worker too, and
`--concurrency` sets the number of pages by hand.

## Check the stored books

`koma scrub` reads every stored book, page and chapter again and checks it
against its hash. Stop the worker first:

```sh
docker compose stop worker
docker compose run --rm worker scrub
docker compose start worker
```

It logs a file whose bytes changed (a linked book edited in place, or a bad
disk) and one that is missing, each with the books it belongs to. It changes
neither. It also frees what nothing needs any more, as the worker does, but
never a book the catalogue does not know.

It exits with 0 when everything matches (or nothing is stored yet), 3 when
something changed or is missing, and 1 when a worker or a scan is running.

## If koma.db is lost

`koma.db` holds every book's name, folder and series; the files in `blobs/`
are named only by their hash. If it is lost, or an older copy is put back, no
book's file is deleted:

- The worker keeps the files it does not know and logs how many there are
  (`blobs: stored books the catalogue does not know, kept`). They take space
  but are not shown.
- Changes made after an older copy are not made again: they show on **Jobs**
  as failed, with the reason.

To have the books back, stop Koma-1 and put back a `koma.db` that lists them,
with its `koma.db-wal` if there is one. With none, what is still in
`/data/library` is taken in again at the next start. For the rest, copy the book files
(`.cbz`, `.epub`…) out of `blobs/` to another folder and
[import](adding-books.md#import-a-folder) it. The books come back named by
their hash until you rename them.
