# Downloads and takeout

Your books can always leave as plain files.

## Downloads

A book downloads as its stored file. A series downloads as one ZIP of its
books, with **Download all** on its page. Both pick up where they were cut
off, so a download manager or `curl -C -` can finish a large one. Anyone who
may read a library may download from it.

## Taking a library out

**Take out…**, beside each library in **Settings → Libraries**, writes the
library out as folders of plain files. **Account and devices** leads to the
same page. You get:

- every book as it is
- its details beside it (`<book>.metadata.json`)
- `koma-takeout.json`, a list of every book (its size and hash) with your
  reading progress

They come in ZIP files of under 4 GB that any tool opens, and each resumes if
cut off. A book of 4 GiB or more is left out, and the page says so: download
it on its own. A takeout can be downloaded for 7 days; until then its books
are kept, even if they are deleted for good meanwhile.

The admin can take out any library, a user their own. A guest who was a user
can take out their former private libraries while the trash keeps them.

A takeout is not a full backup: it does not hold the accounts, or anyone
else's reading progress.

## Restoring in the browser

For the admin, on that same page, under "Restore a takeout":

1. Choose every ZIP of one takeout, as downloaded. Do not unpack them.
2. Press Restore, and keep the page open until they are all sent. A dropped
   connection picks up again.

The worker then checks every book against the list. If one is missing or
changed, nothing is restored. Each library goes back under its name, with its
details, and your reading progress is kept for you. **Undo** on Jobs sends
what it restored to the trash. The server needs free space for the books and
one ZIP more.

## Importing from a shell

Unpack all the ZIPs into one folder inside `/data`, with `koma-takeout.json`
at the top, then:

```sh
docker compose exec worker /koma import /data/takeout           # the plan
docker compose exec worker /koma import /data/takeout --apply   # do it
```

No `--into` is needed: the takeout says which libraries. Each goes into the
library of that name, made if there is none. Books, names and details come
back as they were. Reading progress does not: only the restore page brings it
back.
