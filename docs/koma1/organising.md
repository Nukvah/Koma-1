# Organising

The admin organises the shared libraries, and a user their own private ones. A
guest only reads.

No change moves or rewrites a stored book. Names, folders and details are in
the catalogue, so a change is quick however big the books are.

## Moving, renaming and merging

On a series page, **Select** picks books to move to another series or a new
one, edit, download or delete. The series' own menu moves it to another
library or collection, renames it, or merges it into another series. In a
library, **Organise** does the same for many series at once.

- Every move is shown first as a plan: each book's old and new place, and a
  “(2)” where a name is taken (or skip that one). Nothing changes until you
  apply it.
- The worker carries the change out within a moment. A long one runs on
  **Jobs**, with pause, resume and cancel, and goes on after a restart.
- Books and series keep their reading positions, edits and dates.
- **Undo** puts it all back, as long as the books are as the change left them.

## Details

Title, number, year, people, genres, tags, summary, direction and cover can be
edited, for one book or several at once. Your edits win over what the files
say. They are kept in the catalogue; the book's file is never rewritten. A
[takeout](takeout.md) writes them out beside the books.

## The trash

**Delete** sends books to the trash, and they leave the library at once.
**Trash** restores them or deletes them for good.

The worker erases what is older than the keep time: 30 days, unless the admin
chooses 7, 14, 90 or "until emptied". An erased book's space is freed, unless
another book has the same bytes: those are stored once, for both.

## Naming books to the standard

**Naming**, from a series' or a library's page, plans the renaming of its
books to one form:

```text
(Event) [Circle (Author)] Series - Ch. 003 [EN].cbz
```

Untick what you want left. Applying it is one change, with undo. Books that
cannot be named safely (no number in a series of several, or two that would
get one name) go to the **fix-up queue**: fill in what could not be read, or
keep the name the file has. The rules are in
[Names and metadata](naming.md#naming-standard).

## Cosplay libraries

The worker keeps a cosplay library in `Cosplayer / Set /` folders by itself,
after each change. Each tidy shows on **Jobs** with undo, and one undone is
not done again. A set with no cosplayer in its name stays where it is, in the
fix-up queue.

## Making books smaller

The admin can have a series, a selection or a library's new uploads
**optimized** (✨ in the app): pages encoded again to take less space. It works on CBZ and ZIP
books.

- **Default** makes AVIF pages, which loses a little quality. **Lossless**
  makes WebP of PNG and BMP pages, with the same pixels.
- Only pages that get smaller are changed.
- The original is kept, 30 days by default, and undo brings it back exactly.
  Once it is gone, a lossy conversion cannot be undone.

**Settings → Storage** shows what takes space and what this saved.
