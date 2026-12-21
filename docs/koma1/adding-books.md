# Adding books

Koma-1 keeps its own store of books. Books come in by an upload in the
browser, or by an import of a folder you already have. It does not watch a
folder.

## What it reads

| Kind | Files |
|---|---|
| Comics and manga | CBZ, ZIP, CB7 (7z), CBR (RAR), PDF |
| Books | EPUB. One whose every page is a single picture opens as a comic |
| Folders of images | packed into one archive: a CBZ, or a ZIP in a cosplay library |
| Pages | JPEG, PNG, WebP, GIF, AVIF, BMP, JPEG XL. HEIC is not read |
| Videos, in cosplay sets | MP4, M4V, WebM, MKV, MOV, played between the photos |

Encrypted archives and PDFs cannot be read.

## Upload in the browser

**Add files** takes files and whole folders, dropped or picked. Before
anything is sent, it shows where each one lands and under what name; switch
the standard names off to keep the names you dropped.

- A folder of images becomes one chapter; a folder of such folders, a series.
- An upload carries on after a dropped connection. One left untouched for a
  day is cleared away.
- A CB7 is stored as a CBZ, and so is a CBR in a cosplay library. Every other
  book is stored as it is.
- A book already in the series (the same bytes) is skipped. A different one
  with the same name gets a “(2)”.
- The whole drop is one change on **Jobs**, with undo.
- **Uploads** shows a log for each month: what went in, and why anything
  failed.

## Import a folder

`koma import` brings a folder of books into a library, once. The folder must
be somewhere the worker's container can see. Without `--apply` it only prints
the plan:

```sh
docker compose exec worker /koma import /data/import --into Manga           # the plan
docker compose exec worker /koma import /data/import --into Manga --apply   # do it
```

`--into` names a shared library or one of the admin's own; without it, they
are listed. The plan says, for each book, whether it is new, already in the
library (the same bytes, left out) or has its name taken (it goes in with a
“(2)”). It also says whether hard links work, or why not, and how much space
the copies take.

`--apply` hands the import to the running worker as one change, under the
admin's name. It shows on **Jobs**, and undo sends the books it brought to the
trash.

The folder is only read, never changed, and its layout is kept inside the
library:

- `Starfall/Starfall v01.cbz` is the series Starfall.
- A book straight in the folder gets a series folder of its own:
  `Lone Comet.cbz` becomes `Lone Comet/Lone Comet.cbz`.
- A folder of images is packed into one archive (`Chapter 1/` becomes
  `Chapter 1.cbz`). That is a new file, so it takes the folder's size again.

### Hard links: no second copy

A hard link makes Koma-1's stored file and the folder's file the same one, so
the book takes no more space. It needs two things, or each book is copied:

- **One mount.** The folder must be inside the `/data` mount: give `/data` a
  host folder (`/srv/koma:/data`) and put the books in `/srv/koma/import`. Two
  volumes or bind mounts are two mounts, even on one disk.
- **The books' owner.** Most systems allow a hard link only to one's own files
  (`fs.protected_hardlinks`): run the containers as the user who owns the
  books (`user: "1000:1000"` in Compose), not as the image's `65532`.

Do not edit a linked file in place: it is the library's file too, and the
book changes with it. [`koma scrub`](maintenance.md#check-the-stored-books)
finds such a change. Deleting the folder's copy is fine once the import shows
as done on **Jobs** with nothing failed.

## Start with books in `/data/library`

Books already in `/data/library` when the worker first starts are taken in
too. This happens once: after that the folder is not read again, whatever is
put in it. `koma scan` does the same and then exits, with 0 when every book
was read and 3 when some could not be.

The files stay as they are. Where hard links work they take no extra space,
so there is no hurry to delete them. **Before you delete the folder**, check
that everything was taken in:

- With the worker stopped, `docker compose run --rm worker scan` exits with 0
  (`echo $?` shows it). A 3 means that some books could not be read.
- The worker's log from that first start names them: look for `scan: skipped a
  book`, `scan: skipped a folder` and `scan: a book's bytes are not in the blob
  store yet`. The `scan: done` lines of later starts count nothing from the
  folder, so they do not tell.

A book that could not be read is only in `/data/library`, and deleting the
folder loses it. Files that are not books (notes, a cover image beside the
volumes) are not taken in either.

## How folders become libraries

Uploads and imports go into a library you choose. In `/data/library`, the
folders decide:

```text
/data/library/
  manga/Moonforge/Moonforge v01.cbz       series Moonforge, in library "Manga"
  manga/Starfall Saga/Starfall Zero/…     collection "Starfall Saga", in "Manga"
  comics/Harbor Lights/…                  library "Comics"
  Starfall/Starfall v01.cbz               series Starfall, in "Library"
  Lone Comet.cbz                          a loose book, in "Library"
  ~mirelle/sketchbooks/Moonforge/…        library "Sketchbooks", seen by mirelle alone
  ~mirelle/Quiet Orbit/…                  a series straight in it: library "~mirelle"
```

- A top-level folder that holds series folders is a **library**; a folder of
  series folders inside it is a **collection**.
- Series and books straight at the top go in a shared library named
  "Library", so a flat layout works as it is.
- A top-level folder named `~` and an account's name is that account's own.
  Nobody else sees it, the admin included. A folder whose account does not
  exist is seen by nobody.

These paths are the catalogue's from then on: moving a book in Koma-1 changes
its place there, never a file on disk.

## A library's settings

The type, direction and colour are chosen for you, from its name, until you
change them:

- **Type:** comics if the name says "comic", cosplay if it says "cosplay",
  books if it says "book" or "novel", manga otherwise.
- **Reading direction:** right to left for manga, left to right for the
  others. A book's own metadata wins.
- **Colour.**
- **Screen copies of large pages.** Pages are read as they are. One too large to
  read on (over 3000 pixels, or over 3700 for 4K screens) is read from a
  screen-sized copy, and zooming in loads the page itself.

Change them under **Settings → Libraries**. New libraries are made there too,
and an empty one can be removed.
