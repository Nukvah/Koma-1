# U progress: the UI, from the ground up

Milestone U (the first goal in [GOALS.md](GOALS.md)) is done: every screen of
the design, [UI/](UI/README.md) (Afterglow), is built, and the prototype's UI
is gone. This file is its log: the waves, and the decisions they took, kept
for whoever changes a screen next. The prototype's remaining M work
([GOALS.md](GOALS.md#left-from-m9)) comes after it.

## The plan, in waves

Each wave is a few small pull requests, each green before the next starts.
Every wave builds its screens for desktop QHD, tablet and phone together, and
adds them to the browser speed run (`xtask/speed/speed.cjs`).

| Wave | What | New on the server | State |
|---|---|---|---|
| 0-1 | Groundwork: templates checked at compile time, one token stylesheet with the six themes, the three fonts bundled (content-addressed, preloaded), one icon set, hover prefetch (Speculation Rules) | — | done |
| 0-2 | The shell: sidebar, top bar, user menu with the theme picker; the components (buttons, pills, chips, cards, sheets, floating action bar, undo note, empty and error state cards) | the theme kept on the account, written into the page (no flash) | done |
| 0-3 | Sign in, first start (both steps), sign-in link; the dead-link and not-allowed pages | — | done |
| 1-1 | Library: sidebar with libraries and counts, ingest card, filter pills, sort, grid/table switch, covers with progress strip and NEW/READ tags; the table | — | done |
| 1-2 | Hero banner with Read on (R), "Also reading", Recent | a colour per cover, taken once by the worker (catalogue schema bump, backfilled) | done |
| 1-3 | Collections as stacks; one collection | — | done |
| 2-1 | Series page: banner, chips, summary with More, volume grid, current volume ringed, a download per volume, order switch, More by the author | — | done |
| 2-2 | Select mode, the floating action bar, the undo note | marking read or unread undoable; some of a series as one ZIP | done |
| 3-1 | Reader: top bar and dock, scrubber with page preview, visible previous and next, a page number to type, key hints, bars kept off the page | `GET /r/<book>?n=` (the page number to type, without the script) | done |
| 3-2 | Settings sheet (mode, fit, direction, shift, background, kept per series); thumbnails that don't cover the controls; double page; first-open tap zones | the background kept per series; the settings written into the page | done |
| 3-3 | End of volume; webtoon strip | `GET /r/<book>/end` | done |
| 3-4 | EPUB: chapter bar, text settings sheet, contents | a chapter's length; font, page colour and justification kept on the account | done |
| 4-1 | Quick search (`/` from anywhere), as you type, with keys | a fast endpoint for the panel | done |
| 4-2 | All results; recent searches | recent searches per account | done |
| 5-1 | Settings shell; Account and devices, Appearance, Reading | the series with their own reader settings, with Reset; reader defaults on the account | done |
| 5-2 | Admin: Libraries, Users and roles | each library's size | done |
| 5-3 | Jobs (live), Trash, Upload log, Takeout | — | done |
| 6-0 | Designs from the owner: organising many at once (whole libraries, collections, cosplayers, sets and variants: trash, move, rename); browsing a cosplay library | moving many series as one change | done |
| 6-1 | The organise flow layout; Move | — | done |
| 6-2 | Naming standard, Fix-up queue, Details | the language kept as a detail | done |
| 6-3 | Add files: drop and review, sending, undo note | Pause on an upload in progress | done |
| 7-1 | Clean-up: the prototype's UI removed; the speed run covers every screen and its numbers become budgets; every theme's contrast checked on the real components | `budgets.toml` | done |
| 7-2 | README, GOALS, the design README's "new compared to the current code" | — | done |

## Decisions already taken

- **Server-rendered pages** (owner's choice, over a client-side app or a
  mix): the server sends finished HTML; each screen gets its own script
  modules for what is interactive (the reader, quick search, select mode,
  organise and upload flows). Fastest first paint, no Node toolchain, the
  existing handlers and HTML tests kept. Chromium's Speculation Rules
  prefetch on hover make clicks feel instant; other browsers load normally.
  If a heavy screen becomes painful in plain scripts, it can become a
  self-contained island later.
- **Swapped one screen at a time:** each wave replaces the prototype's
  routes for its screens; the prototype's CSS, scripts and templates are
  removed in wave 7-1 (done: `koma::html` keeps only small helpers).
- **Phone and tablet in each wave**, not at the end. A tablet (1600 × 2560,
  800 × 1280 CSS pixels) gets the desktop layout (owner's choice); each wave
  shows the owner a preview at that size, and at the desktop's and the
  phone's, from `cargo run -p koma --example ui_preview` or the real pages.
- **Status colours per theme:** the design's status colours are dark-page
  ones; Paper (and following a light system) has its own light pair of
  each, so notes and state icons read on paper.
- **Lucide icons** (owner's choice, over Material Symbols): the design
  pages are drawn in stroked icons like Lucide's. Inline SVG, not an icon
  font: nothing to wait for.
- **The sign-in mosaic is coloured tiles, not covers:** nothing of a
  library shows before signing in.
- **A passkey from a sign-in link** (the design's "Make a passkey" on the
  link page) is not built yet: a passkey needs a signed-in account today,
  so the link page sets a password and says a passkey can be added in the
  account. Open: build it (the link would authorise making the passkey),
  still open after wave 5-1, which left the link page as it was.
- **Library tags and filters** (wave 1-1): a series is *Reading* once a
  book of it is begun and not all are finished; its tag is how far the book
  read last is (or "n read" when every book begun is finished), *READ* when
  every book is finished (dimmed), *NEW* when nothing is read and a book of
  it came in within 14 days. *Unread* is nothing read. The positions are the
  account's, read once per page.
- **Collections as stacks only when browsing** (wave 1-1): the grid shows a
  library's collections first only for All by title; another filter or sort
  lists every series, its collection named under it, and the table always
  does (with a Collection column). Collections get their own pages in 1-3.
- **The grid scrolls on, the table has pages:** the grid comes in chunks of
  60 (whole rows at 2 to 6, 10 and 12 across), appended by the library's
  script, with the cover-dropping camera of the prototype; without the
  script the chunks are pages. The table has 50 rows a page with Previous
  and Next, as drawn.
- **A cover's colour** (wave 1-2): the worker takes it once, when its queue
  is empty, from the cover page's thumbnail (else the page itself): the
  page's average weighted toward its vivid pixels, so a small red figure on
  white comes out red. Kept in the catalogue (schema 22, `cover_colours`);
  a catalogue from before fills itself in the same way. It tints the banner
  and stands for a cover until its picture is in.
- **The banner and "Also reading"** (wave 1-2): on the grid's first page of
  a whole library, the series read last and not finished, then up to three
  more. R reads on from anywhere but a field.
- **Recent** (wave 1-2): what the account read lately, then what came in
  lately, 24 series each, across every library it sees.
- **Collections** (wave 1-3): `/collections` shows the collections of one
  library (`?l=`) or of every library, as fanned covers; a collection's own
  page (`?c=` on its library) gets a card over its series with its size,
  where to read on and Add files, and the sidebar lists the library's
  collections.
- **A series' facts** (wave 2-1): from its books' details: the summary is
  the first book's that has one (clipped to three lines with More when it
  is long), the authors (up to three, each a link to an `author:` search)
  and genres (`genre:` searches) in the order first given. The reading
  direction is the library's. The design's status chip (Ongoing) is left
  out: nothing in the catalogue says whether a series is finished. A
  volume's cover carries its number when its details have one.
- **Read on on a series** (wave 2-1): the volume read last and not
  finished, at its page; when every volume begun is finished, the first
  unread one after the last finished, from its start; with nothing read,
  or everything, "Read from the start". That volume is the one ringed.
- **The order switch** (wave 2-1) is a link (`?order=desc`), not kept for
  the account: a series opens first to last.
- **More by** (wave 2-1): the first author's other series, up to six, that
  the account sees, in the sidebar.
- **A series on a phone** (wave 2-1): as drawn, back, the breadcrumb and ⋯
  take the top bar's place, so the menu button and the account menu are not
  on that page; back leads to the library or collection.
- **The ⋯ menu** (wave 2-1), for whoever may organise: Move or rename,
  Naming standard, Add files, Edit details (every book) and Delete series.
  They open the prototype's pages until wave 6 rebuilds them.
- **Select mode keeps the sidebar** (wave 2-2): the design draws it without
  one; here the banner folds into the slim header and the rest of the shell
  stays, so leaving it is one click. Select all and Select unread are links
  that work without the script; with it they pick in place, the bar counts
  what is picked and its size, and shift-click picks a run. Download sends
  what is picked as one ZIP (`/d/s/<series>?b=…`, made while it is sent).
- **Undo for marking read or unread** (wave 2-2): marking is not a change
  to the library, so it is not in the journal. Instead the account keeps
  what the positions were before its last marking (`marked` in its kept
  values, written only by the server), and Undo puts them back as they were,
  times included. Only the last marking can be undone. Deleting from select
  mode goes to the trash, and its note's Undo is the journal's.
- **The reader's bars** (wave 3-1): a book opens with the top bar and the
  dock showing, and the page is laid out in the room between them, never
  under them; a turn hides them and the page takes the whole screen, a tap
  in the middle (m, Enter) brings them back. The dock has previous and next
  as buttons beside the scrubber (drawn as arrows in the corners), "page n
  of N" with the time left, and the key hints on a screen with a keyboard.
  The page number in the top bar is a field: type a number and Enter (g);
  without the script it is a form to `GET /r/<book>?n=`, which sends to the
  page, clamped to the book.
- **The time left** (waves 3-1, 3-4): in a book of pages, from how long
  this reader has spent on its last pages (18 s a page until there are
  three), counted for what is left of the volume; in an EPUB, from the
  chapter's length in characters at 230 words a minute (7 characters a
  word). A book of pages marks its estimate with "~".
- **The reader is always dark** (wave 3-1): the page is what is lit, so the
  reader's chrome is the dark Afterglow in every theme (Paper reads in
  Afterglow); the page's background is a setting of its own.
- **Mode, fit and direction live in the settings sheet** (wave 3-2), not in
  the top bar, which keeps the book, the page number and four buttons
  (back, thumbnails, settings, fullscreen). They are kept for the series
  on the account (`mode:`, `fit:`, `dir:`, `shift:`, and new, `bg:`), and
  the server writes them into the page, so a book never opens in one mode
  and jumps to another. The sheet's keys: `o` opens it, `s` shifts a
  double page by one.
- **Thumbnails grow the dock** (wave 3-2) instead of covering it: the strip
  of pages sits above the scrubber, the page above shrinks to make room,
  and every control stays where it was.
- **Double page** (wave 3-2): two pages side by side when the screen is
  wider than tall and the pages are portrait; a wide page (a spread) is
  alone; Shift moves the pairing by one. No gutter shadow between the
  pages: scans already carry their own.
- **Tap zones on the first book** (wave 3-2): the first book an account
  opens shows the three zones with what each does (and, in a library read
  right to left, a note saying so); any tap or key puts them away and is
  not a turn. Shown once per account (`seen`), on every device.
- **The end of a volume is its own page** (wave 3-3), `/r/<book>/end`: the
  turn past the last page goes there (prefetched while on the last page),
  and it writes nothing, so opening it by mistake costs nothing; the
  volume just read counts as finished on it. It shows what is next (the
  next volume, ringed, with its length and the time it takes), the series
  as one segment a volume (a plain bar past 60), and up to two other
  series the account is reading. Without a next volume: "Back to series"
  and "Read it again". The design's "Jump to chapter" is left out: a
  volume of pages has no chapters in the catalogue.
- **The webtoon strip** (wave 3-3): the pages one under another with no
  gaps, the dock keeping its height and showing how far through the
  chapter (a thin line on the side too) and the previous and next chapter
  beside "Episodes" (the series).
- **The EPUB page** (wave 3-4) allows no inline style or script (its own
  strict policy), so the chapter bar's segments are sized by the script
  from each chapter's length. The text settings sheet keeps size, font,
  width, spacing, page colour and justification for every EPUB on the
  account (`esize`, `efont`, `ewidth`, `espace`, `epage`, `ejustify`). The
  third font is "Classic" (the system's Georgia) instead of the book's own:
  a book's fonts are not served to the page. A line "Chapter n of N" opens
  each chapter. The contents open as a panel on the left (a sheet from
  below on a phone), with each chapter's time and the ones read ticked.
  The bars hide as the text scrolls on and come back as it scrolls back.
  The last chapter's "Finish" leads to the end of the volume.
- **Quick search** (wave 4-1) is a `<dialog>` in every shell page: `/`
  from anywhere but a field opens it, and so do the top bar's field and,
  on a phone, the search button (there it fills the screen, with Cancel).
  Each keystroke asks `GET /search/quick?q=&l=` at once (a few
  milliseconds on the server), which answers with the panel's results as
  HTML; a request still under way is cancelled, and what was fetched is
  kept for the page's life. The library picker starts at All libraries.
  The first result is selected, ↵ opens it and ⇧↵ shows every result;
  ↑ ↓ move the focus onto the results, where `r` reads on (a series where
  its page's Read on goes, a volume where the account is in it) and any
  letter goes back to the field. With nothing typed it shows the recent
  searches. The page behind is blurred once with `filter`, not with a
  backdrop filter: that one was drawn again at every keystroke (100 to
  300 ms without a GPU, against about 40).
- **What a search shows** (waves 4-1, 4-2): series, volumes, then people,
  genres and tags (named like the first plain word, with their books). A
  volume found only by its file's name, whose series was found too, is
  left out: its series stands for it. A volume with a title shows as "Vol
  3: The title". `name:` (or `title:`) looks in names and titles only.
- **All results** (wave 4-2), `/search?q=&l=&k=`: the field is the top
  bar's; library pills count the series and volumes found in each; twelve
  series, five volumes ("Show n more") and eight people and tags, each
  kind in full with `k=series|volumes|tags` (a phone's tabs, shown on a
  larger screen once a kind is open). Nothing found anywhere is the
  design's "no match" state, with "Search all libraries" when one library
  was asked.
- **Recent searches** (wave 4-2) are kept per account in the accounts
  database (schema 8, `searches`), the last eight: when the results page
  is opened (not when a browser only prefetches it), and when a result is
  opened from the panel (`POST /search/recent`). They are in the results
  page's sidebar, with Clear, and in the panel with nothing typed.
- **The settings pages** (wave 5): one shell, the menu on the left with
  counts; `/settings` is the menu as a page of its own (a phone's way in,
  a list on a larger screen too). Each page has its own address:
  `/account`, `/appearance`, `/reading`, `/libraries`, `/users`, `/jobs`,
  `/trash`, `/uploads`, `/takeout`. A user's menu has "Your libraries"
  (Libraries, Jobs, Trash, Uploads); a guest's only the You pages. The
  account menu under the avatar lists the same groups and pages.
- **Deleting a library**: "Delete library…" on its Libraries editor, asked
  first in a panel saying how much goes. Its series go to the trash for the
  keep time and the library goes from the list, in one change (`drop`) that
  Jobs can undo, settings and all; nothing is erased then.
- **Reading defaults** (wave 5-1): mode, fit and background kept on the
  account (`mode`, `fit`, `bg`, without a series) for any series without
  its own; direction stays the library's. With the script a choice is
  saved as it is made; without it, a Save button. The series with settings
  of their own are listed with Reset (one, or all), and the EPUB settings
  have Reset too.
- **The account page** (wave 5-1) keeps the password's "again" field and
  leaves out renaming a passkey (the endpoint stays). "Your reading" counts
  the books started and finished.
- **Libraries** (wave 5-2) moved from `/settings` to `/libraries` (`?l=` the
  one open). Scan all, Rescan and Last scan are left out: the library is
  managed, and the worker scans when it starts; there is nothing for the
  server to start. "Who sees it" is a fact, not a setting: changing it
  means moving the folder. A change is queued for the worker (a Queued
  tag), with no link to Jobs: a settings change is not a job. Remove is
  offered only for an empty library.
- **Users and roles** (wave 5-2): Guest and User are a two-button switch on
  each row; a guest and a user get no private library from the start.
  Handing over the admin role stays a card on a phone.
- **Jobs** (wave 5-3) show what is running with Pause, Cancel and Resume,
  moving live from `/jobs/events` (the page is read again when a job
  starts, stops or finishes), and the journal of changes with Undo, by
  operation rather than file by file: whether a file changed since is only
  known when Undo is tried. Filters: everyone's, mine, the worker's.
- **Trash** (wave 5-3): fifty items, newest first, then "Show all"; each
  with Restore and Delete, or picked with Restore selected and Delete
  selected; a series looks like a stack. Thumbnails are the cover's colour.
  Empty the trash asks first in a popover, without a script.
- **Takeout** (wave 5-3) is of one library at a time. Whether a part was
  downloaded is not tracked, so the design's "Downloaded" and
  "Downloading n%" are left out.
- **Organising many at once** (wave 6-0, from the drafts the owner
  approved): Organise beside the sort (or `e`) turns the library page into
  organise mode, every cover a checkbox, a collection picked whole. The bar:
  Mark read, Naming standard, Rename (one thing picked: a series opens its
  Move page, a collection gets a new name), Trash and Move to. Moving many is
  one `series` change with `many` steps, folder by folder; a name taken in
  the target is numbered “(2)” and said so (merging stays a series' own
  Move). Collections that meet in the target go together, with a note.
  Mark read has no Undo here (it does on a series). A whole library is
  still organised from Settings › Libraries.
- **A cosplay library** (wave 6-0): browsed, it opens on its cosplayers
  as cards (their three latest sets), then every set as a portrait cover
  with its variants and photos. A set's page is the series page with the
  photos in a grid under a tab per variant (`?v=`), each photo opening in
  the reader; "Read" says "View". The slideshow is the reader as it is.
  Videos came with M10 (see below).
- **Long names** (after wave 6): a name that does not fit its place (the
  Read on button, the breadcrumb, a book's name under its cover) stays on
  one line cut with "…", and slides there and back to show the rest: always
  in a button or the breadcrumb, on hover or focus under a cover, never when
  the system asks for less motion. A long series title is set smaller.
- **Cover size** (after wave 6): on a desktop a cover is at least 232 px
  wide, about a trading card held in the hand, so a wide screen shows fewer
  and bigger covers; the tablet's and phone's sizes are unchanged.
- **Reader thumbnails** (after wave 6): the strip scrolls sideways only,
  with its own thin track and handle in place of the browser's bars; the
  wheel scrolls it sideways.
- **The organise flows** (wave 6-1) leave the sidebar out: a header with
  Back, the title and the steps, the page, and the bar with the main action.
  Every form works without the script; with it, Move's targets and plan
  follow the choice as it is made.
- **Move** (wave 6-1): the collection picked narrows the list, typing
  searches the whole library, forty are listed at most. A series moved gets
  a collection and a name; merging into another series is a choice in the
  same list. A clash in the plan is skipped or kept as both, per file.
- **Naming standard and fix-up** (wave 6-2): the files already named fold
  into one line; the fix-up queue filters by reason and comes back to where
  it was opened from.
- **Details** (wave 6-2): the language can be edited (the journal keeps it
  with the other fields). The series is shown, not edited: moving a book to
  another series is Move. "Upload an image" as a cover and "Also write
  metadata.json" are left out: the server has neither (takeout writes the
  metadata.json).
- **Details of a cosplay variant**: Cosplayer (the library's cosplayers
  offered as it is typed, or a new one), Photographer / Publisher, Set,
  Variant, Characters, Original work, Tags, Summary, Released. A changed
  cosplayer, photographer, set or variant renames the variants to the
  standard; the tidy then files the set under the cosplayer and set it
  names (a cosplayer left with no set is gone), and Save goes back to the
  set where it is now. What was not edited is read from the variant's name
  (`[Photographer] Cosplayer - Set - Variant`), since the scan reads names
  the manga way. Saved, the cosplayers are the book's authors, the
  photographer its publisher and the variant its title, which the set's
  variant tabs then show; characters and works are search terms.
- **Add files** (wave 6-3): "Already there" is not shown before sending:
  the worker finds the same bytes after the upload and says so in the note.
  Pause waits between the resumable upload's parts, in the page; the server
  keeps an unfinished upload for a day, so no new endpoint was needed. The
  undo note is shown on the add page itself, its Undo goes to the job.
- **The speed budgets** (wave 7-1): each number the speed run prints has a
  kind (a first byte, a cold page's paint, a screen, a key, typing, the
  slowest interaction), and each kind one budget in `budgets.toml`
  (`[speed]`), set from what CI saw on its runners over waves 4 to 6, with
  room for a slow runner. One budget a kind rather than one a screen: a new
  screen is held to its kind's at once. The run reads a library of its own
  (`cargo xtask fixtures <dir> --speed`), so a collection, a reader with
  ten turns, an EPUB and a cosplay set are measured too. Not measured: the
  webtoon strip (a setting kept per series, not a screen of its own) and
  the flows that need a POST first (organising many, sending files).
- **Contrast** (wave 7-1) is checked in the browser on the real pages, not
  on the token table: what text sits on is often a mix (a pill's tint, a
  bar over the page). `xtask/speed/contrast.cjs` runs with the speed run, in
  every theme at a desktop's and a phone's size, to WCAG AA. It found
  Paper's status colours too light on their own backgrounds (now `#18754C`,
  `#855800`, `#B23426`) and the accent lightened with white on Paper (now
  mixed with the text colour, nearly white on the dark themes, so they
  look as before).

## M10: videos in photo sets

Drawn in [UI/video/](UI/README.md) and approved, then built
([prototype/m10-progress.md](prototype/m10-progress.md)). Where the built
screens differ from the drawings:

- **The reader:** the video's place counts like a page's (`3 / 4`), and it
  plays when shown; the dock's scrubber becomes its own. The "Video · 1 of
  2" chip in the top bar is left out: the dock already says it is a video.
  On a phone the dock keeps one row (Previous, play, the scrubber, sound,
  Next): the times and Loop give way.
- **Sound** is kept with the account (`vmute`), on every set. A browser that
  will not start sound without a tap starts the video muted.
- **The set page:** Photos and videos · Photos · Videos is three radios and
  CSS, so it is not remembered per set.
- **A video that cannot be played** (some MKV and MOV) says so in its place,
  with Download.


## Renaming and merging cosplayers

A cosplayer spelt two ways (often only in capitals) was two cosplayers, and
nothing could put them together for good: the tidy files every set by the
cosplayer its file names spell, so a set moved to the other spelling, a set
merged into the other's, or the cosplayer's folder renamed (organise mode)
was moved back after each change. Mock-ups on the real pages approved; built
as drawn, with these decisions:

- **Where:** a cosplayer's page has **Rename or merge…** beside Add files;
  the Cosplayers page has a note over the cards when names differ only in
  capitals, whose **Merge them…** opens the same page with the spelling with
  the most sets already typed.
- **What it does:** each variant moves to the new cosplayer's folder, the
  cosplayer in its file name written the new way, so the plan lists files,
  not folders. The old spelling (in lower case: every capitalisation of it)
  is remembered for the library, so the tidy, and the plan of files added
  later, file it under the new name. A name another cosplayer has merges
  them: a set both have becomes one, its variants side by side; a file name
  already taken gets a “(2)”.
- **Undo** (in Jobs) moves every file back and forgets the spelling.
