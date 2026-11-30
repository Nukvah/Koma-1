# U progress: the UI, from the ground up

Where milestone U (the first goal in [GOALS.md](GOALS.md)) stands, for whoever
picks it up next. The design is [UI/](UI/README.md) (Afterglow). Update this
file as waves land; remove it when U is done. The prototype's remaining M
work ([GOALS.md](GOALS.md#left-from-m9)) is finished once the UI is
rebuilt.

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
| 3-1 | Reader: top bar and dock, scrubber with page preview, visible previous and next, a page number to type, key hints, bars kept off the page | — | to do |
| 3-2 | Settings sheet (mode, fit, direction, shift, background, kept per series); thumbnails that don't cover the controls; double page; first-open tap zones | — | to do |
| 3-3 | End of volume; webtoon strip | — | to do |
| 3-4 | EPUB: chapter bar, text settings sheet, contents | — | to do |
| 4-1 | Quick search (`/` from anywhere), as you type, with keys | a fast endpoint for the panel | to do |
| 4-2 | All results; recent searches | recent searches per account | to do |
| 5-1 | Settings shell; Account and devices, Appearance, Reading | the series with their own reader settings, with Reset | to do |
| 5-2 | Admin: Libraries, Users and roles | — | to do |
| 5-3 | Jobs (live), Trash, Upload log, Takeout | — | to do |
| 6-0 | Designs from the owner: organising many at once (whole libraries, collections, cosplayers, sets and variants: trash, move, rename); browsing a cosplay library | — | to do |
| 6-1 | The organise flow layout; Move | — | to do |
| 6-2 | Naming standard, Fix-up queue, Details | — | to do |
| 6-3 | Add files: drop and review, sending, undo note | Pause on an upload in progress | to do |
| 7-1 | Clean-up: the prototype's UI removed; the speed run covers every screen and its numbers become budgets; every theme's contrast checked on the real components | `budgets.toml` | to do |
| 7-2 | README, GOALS, the design README's "new compared to the current code" | — | to do |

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
  removed in wave 7-1.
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
  with the account page in wave 5-1.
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
- **Designs asked for when needed:** organising many at once and browsing a
  cosplay library get design pages from the owner when wave 6-0 is reached.
