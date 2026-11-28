# Running Koma-1

Koma-1 is one image with two long-running modes that share one folder,
`/data`:

| In `/data` | Holds |
|---|---|
| `library/` | your books: CBZ, ZIP, CB7 (7z) and EPUB files, and folders of images. Koma-1 keeps them (manifesto, principle 9): books come in by upload, and only the worker writes here, carrying out the changes you make in the UI (moves, renames, the trash, `metadata.json`), each journaled and undoable. |
| `koma.db`, `blobs/` | the catalogue and the blob store (page copies, pages that were compressed) |
| `accounts.db` | the accounts |
| `uploads/`, `logs/` | uploads waiting to be filed, and the monthly upload log (`uploads-YYYY-MM.log`) |

`koma worker` indexes `/data/library` and makes its page copies. `koma serve`
reads all of it and answers HTTP on port 8080; the only things it writes are
`accounts.db` and uploads in `/data/uploads`. Uploads and the library are on
the same volume, so filing an upload is a rename. Run them as two containers
on the same volume, or run `koma scan` once and then only `serve`.

Nothing else should write in `/data/library`: Koma-1 does not follow changes
made there from outside (see [Scanning](#scanning)). Books come in by upload,
or, for books you already have, by an import, once.

## Importing books you already have

`koma import <folder>` plans bringing a folder of books into the library and
prints the plan: each book, new, already in the library (the same bytes,
left out) or with its name taken (it goes in with a “(2)”), and whether hard
links work, or why not and how much space the copies take. Nothing changes.
`koma import <folder> --apply` then hands it to the running worker as one
change, under the admin's name: it shows on `/jobs`, and **undo** sends the
books it brought to the trash. The folder is only read, never changed; the
folder's layout is kept (its top-level folders are libraries, as below).

```sh
docker compose exec worker /koma import /data/import           # the plan
docker compose exec worker /koma import /data/import --apply   # do it
```

A hard link makes the library's file the folder's own: the books take no
more space. It needs two things, or each book is copied instead:

- **One mount.** The folder must be inside the `/data` mount: give `/data` a
  host folder (`/srv/koma:/data`) and put the books in `/srv/koma/import`.
  Two volumes or bind mounts are two mounts, even on one disk.
- **The books' owner.** Most systems allow a hard link only to one's own
  files (`fs.protected_hardlinks`): run the containers as the user who owns
  the books (Compose: `user: "1000:1000"`), not as the image's `65532`.

A book hard-linked is still the folder's file too: leave it alone, or delete
the folder's copy once the import is done. A book changed in place there
changes in the library, which `koma scrub` will find (M11).

## Laying out the library

Each top-level folder of `/data/library` that holds series folders is a
**library**; a folder of series folders inside a library is a
**collection**. Series folders, loose books and photo folders straight in
`/data/library` go in the default library,
"Library", so a flat layout works as it is.

```text
/data/library/
  Starfall/Starfall v01.cbz               series Starfall, in "Library"
  Lone Comet.cbz                          a loose book, in "Library"
  manga/Moonforge/Moonforge v01.cbz       series Moonforge, in library "Manga"
  manga/Starfall Saga/Starfall Zero/…     collection "Starfall Saga", in "Manga"
  comics/Harbor Lights/…                  library "Comics"
```

A library's settings come from its folder's name: the name, capitalised; the
type: comics if the name says "comic", cosplay if it says "cosplay", manga
otherwise; the reading direction: right to left for manga, left to right for
the others (a book's own metadata wins); and a colour. `/settings` shows them,
and the admin can change them there: Koma-1 keeps the change in its catalogue
(the worker writes it within a few seconds when idle) and renames nothing.

A top-level folder named `~` and an account's name is that account's own:

```text
/data/library/
  ~mirelle/sketchbooks/Moonforge/…        library "Sketchbooks", seen by mirelle alone
  ~mirelle/Quiet Orbit/…                  a series straight in it: library "~mirelle"
```

Nobody else sees those libraries, the admin included; their owner edits their
settings. A folder whose account does not exist (yet, or any more) is seen by
nobody.

## Docker Compose

```yaml
services:
  serve:
    image: koma
    command: serve
    ports: ["8080:8080"]
    volumes:
      - koma-data:/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: unless-stopped

  worker:
    image: koma
    command: worker
    healthcheck:
      disable: true   # the image's check probes HTTP, which only serve answers
    volumes:
      - koma-data:/data             # the books are in it, in /data/library
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: unless-stopped
    # Readers first: when both are busy, serve gets four times the CPU.
    cpu_shares: 256

volumes:
  koma-data:
```

Build the image first with `docker build -t koma .`, then run
`docker compose up -d` and open <http://localhost:8080>.

## Plain Docker

```sh
docker build -t koma .
docker run --rm --read-only --cap-drop ALL -v koma-data:/data koma scan
docker run -d --name koma --read-only --cap-drop ALL \
    -v koma-data:/data -p 8080:8080 koma serve
```

`koma scan` exits 0 when every book was read and 3 when some could not be;
the log names each one.

## The data folder

The image runs as user `65532:65532`, never as root.

- **A named volume** (`koma-data` above) needs nothing more: the image
  ships an empty `/data` owned by that user, and Docker gives a new volume
  the same owner.
- **A folder on the host** must be writable by the container's user. Either
  give it to that user (`sudo chown 65532:65532 /srv/koma-data`) or run the
  containers as your own user with `--user "$(id -u):$(id -g)"` (Compose:
  `user: "1000:1000"`).

The library only needs to be readable by the container's user.

## Accounts

Every page needs an account; only page images, stylesheets and scripts, and
`/healthz` do not.

- **The first start.** With no account, every page leads to `/setup`, which
  makes the admin. It asks for a setup code that `koma serve` prints in its log
  when it starts (`docker logs koma`), so nobody else on the network can claim
  the server first. `koma account link <name>` (below) works too.
- **Adding people.** The admin adds an account on `/users` and gets a sign-in
  link to pass on; it works once, for 24 hours, and lets the person choose
  their password. A forgotten password: a new link. Roles: **guest** (read and
  download the shared libraries; every new account starts as one), **user**
  (also keep private libraries in their own folder, and do anything there),
  **admin** (the shared libraries, their uploads, organising and settings, and
  the accounts). There is one admin, who can hand the role to any account and
  becomes a user.
- **Taking libraries away.** A guest keeps no library: making a user a guest,
  or removing an account, sends its private libraries to the trash for the
  keep time, after the admin is shown how many and how big (never what is in
  them; nobody sees them in the trash, the admin included). The guest is told
  on its next visit, until when they are kept; made a user again before
  then, it has them back.
- **Passkeys** can be added on `/account` and used to sign in, where the site
  is on HTTPS (or `localhost`): browsers allow them nowhere else. Over plain
  HTTP on a home network, passwords work and the passkey buttons are hidden.
- **Sessions** last 90 days from the last visit with "keep me signed in";
  otherwise until the browser closes, and at most a day unused. `/account`
  lists every device and signs any of them out. After 5 wrong passwords in a
  row, a name waits a minute before each next try.
- **A lost admin password**, from the server's shell:

  ```sh
  docker exec koma /koma account link mirelle
  ```

  prints `/join/…`: open it on your server's address. With no account yet,
  it makes the admin.
- **A sign-in proxy** (oauth2-proxy, Authelia, …) in front of Koma-1:

  ```sh
  koma serve --trust-header Remote-User --trust-proxy 172.18.0.5
  ```

  The header names the account and is believed only from those addresses
  (comma-separated; networks as `10.0.0.0/8`): list only the proxy's own,
  and let nothing else reach `koma serve` from them. A name the proxy
  sends that has no account gets one, as a guest (the very first, the
  admin). Variables: `KOMA_TRUST_HEADER`, `KOMA_TRUST_PROXY`.
- **HTTPS.** Run Koma-1 behind a proxy that terminates TLS (Caddy, say) and
  sends `X-Forwarded-Proto: https`; the session cookie is then `Secure`.

Reading positions and reader settings belong to the account and follow it to
every device. What a browser kept before accounts (M4 kept them in the
browser) is added to the account at its first sign-in there, where the
account has nothing for that book or series, then cleared from the browser.

## Organising and the trash

The admin organises the shared libraries, and a user their own `~name`
folder; a guest only reads. On a series page, **select** picks books to mark
read or unread (anyone, for their own reading), move to another series or
a new one, edit, or delete; **move or rename** moves the series' folder to
another library or collection, renames it, or merges it into another
series.

- Every move is shown first as a plan: each file's old and new place, and
  “(2)” where a name is taken (or skip that one). Nothing changes until it
  is applied.
- `koma serve` only queues the change; `koma worker` carries it out within
  a moment. A short change shows at once;
  a long one runs on `/jobs`, live, with pause, resume and cancel, and goes
  on after a restart. Without a running worker, nothing is changed.
- Books and series keep their ids, reading positions, edits and dates
  through every move. Every file touched is written in an append-only
  journal; **undo** puts it all back, as long as the files are as the change
  left them.
- **Delete** moves the files to `/data/library/.koma-trash` (same drive, so it
  is instant), and the books leave the library at once. `/trash` restores
  them (making any folder that has gone since, and adding “(2)” if the name
  is taken) or deletes them for good. The worker erases what is older than
  the keep time: 30 days unless the admin chooses 7, 14, 90 or “until
  emptied”. Moving between two drives (a `~name` folder mounted apart, say)
  is refused.
- **Details** (title, number, year, people, genres, tags, summary,
  direction, cover) are kept in the catalogue and win over the files at
  every scan. On request they are written as `metadata.json` next to the
  book (`Starfall v07.metadata.json`; inside a photo folder), which Koma-1
  reads at the next index too; an archive's own bytes are never rewritten.

## Naming

A series' page (and, from there, its library's) has **naming**: the plan of renaming its books to the naming
standard, `(Event) [Circle (Author)] Series - Ch. 003 [EN].cbz`, numbers padded to the series' largest (see
[naming.md](naming.md)). Untick what you want left; applying it is one journaled change with undo. Books
Koma-1 cannot name safely (no number in a series of several, or two that would get one name) go to the
**fix-up queue** (`/fixup`): fill what it could not read and rename, or keep the name a file has.

A **cosplay library** (by its name or its settings) is kept in `Cosplayer / Set /` folders by the worker
itself, after each scan and after each change: a journaled change of its own on `/jobs`, with undo. A set
with no cosplayer in its name is left where it is, in the fix-up queue. A tidy undone is not done again.

## Scanning

The worker indexes the library once, when it starts, and then only carries
out what you ask for in the UI: uploads, moves, renames, the trash, settings,
and the page copies they call for, at once. It does not rescan: Koma-1 keeps
the library and nothing else writes there, so there is nothing to look for.
`serve` picks up the new catalogue on the next request; it does not need a
restart.

The scan at start is cheap: a folder whose modification time hasn't changed
is not read again, and a book whose size and modification time haven't
changed is never re-indexed, so a restart re-reads nothing. Books and series
keep their ids, progress and dates through every move Koma-1 makes, since
each is journaled. A change made from outside is not followed until the
worker restarts, and then as it is found: a book renamed or moved outside is
a new book there, without the old one's progress, and a book that vanished
is forgotten.

The worker makes page copies on every CPU it may use (`--concurrency`), as
many pages at once as fit in half its memory, and at the lowest priority
(nice 19), so that it takes what is left over. Nice only orders the threads
of one container, though: between containers the kernel shares CPU by
weight, which is why the Compose file gives the worker `cpu_shares: 256`
(serve keeps the default 1024). A CPU limit (`cpus:`) caps the worker too;
`--concurrency` follows it.

Only one worker or `koma scan` can use a data folder at a time; a second one
exits with an error. A worker that is stopped or killed in the middle of a
book picks that book up again when it restarts. A book that stops the worker
three times in a row is skipped and logged.

Until the first scan has finished, `/` answers 503.

## Health and logs

- `GET /healthz` answers `ok`. The image's `HEALTHCHECK` runs
  `koma healthcheck`, so `docker ps` shows the server as healthy. The worker
  answers no HTTP, so turn the check off for it, as the Compose file does.
- Logs are JSON lines on stderr (`docker logs koma`). A scan ends with a
  `scan: done` line that counts the books indexed, unchanged, failed and
  removed, the folders read and skipped and the pages given copies, with the
  time it took (`ms`) and the CPU time it used (`cpu_ms`).
- `SIGTERM` (`docker stop`) stops `serve` cleanly within a second, and the
  worker after the book it is indexing.

## Settings

| Flag | Variable | Default |
|---|---|---|
| `--listen <ip:port>` | `KOMA_LISTEN` | `0.0.0.0:8080` |
| `--data <dir>` | `KOMA_DATA` | `/data` |
| `--concurrency <pages>` (worker, scan) | `KOMA_CONCURRENCY` | `auto`: one page per CPU koma may use |
| `--trust-header <name>` (serve) | `KOMA_TRUST_HEADER` | off |
| `--trust-proxy <addresses>` (serve) | `KOMA_TRUST_PROXY` | none |

A flag wins over its variable.
