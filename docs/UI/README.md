# Koma-1 UI — Afterglow

The design for the rebuilt UI: every screen, in the chosen direction (**Afterglow**: dark, cinematic, rounded, one
accent), with colour themes on top. Open [index.html](index.html) in a browser to page through them; each screen is a
standalone HTML file with no script.

These are design pages, not the app's code. The made-up titles, people and numbers are placeholders. Screens were drawn
at 1440 px wide (390 for phones) and are fluid: they fill the desktop QHD target ( 2560 × 1440) with the same
layout and wider grids. Where a screen was interactive in the design (theme picker, select mode, EPUB text settings,
Appearance), it is shown here in its first state.

**Fonts:** Inter Tight (interface), Literata (EPUB text) and JetBrains Mono (paths and file names), all under the SIL
Open Font License, bundled with Koma-1. These design pages load them from Google Fonts.

Every screen here is built (milestone U, [../ui-progress.md](../ui-progress.md)); where the built screen differs from
its drawing, the reason is in that file's decisions.

The four directions considered for the library are kept for reference: `Main.html` (A · Ink & Paper),
`Afterglow.html` (B, chosen), `FlightDeck.html` (C, an update of the prototype's flight deck) and `Bento.html`
(D · Soft Bento).

## Screens

| Area | Screen | Drawn at |
|---|---|---|
| Library | [A · Ink & Paper](Main.html) | 1440×1360 |
| Library | [B · Afterglow](Afterglow.html) | 1440×1360 |
| Library | [C · Flight Deck II](FlightDeck.html) | 1440×1360 |
| Library | [D · Soft Bento](Bento.html) | 1440×1360 |
| Library | [B · library as a table](library/Table.html) | 1440×1000 |
| Library | [B · library on a phone](library/Phone.html) | 390×1300 |
| Reader | [Reader · bars + scrubber](reader/Bars.html) | 1440×900 |
| Reader | [Reader · double page, first-open tap zones](reader/Double.html) | 1440×900 |
| Reader | [Reader · thumbnails + settings sheet](reader/Settings.html) | 1440×900 |
| Reader | [Reader · end of volume](reader/End.html) | 1440×900 |
| Reader | [Reader · webtoon strip (phone)](reader/Strip.html) | 390×844 |
| Reader | [Reader · fullscreen on phones and tablets (proposal, not built)](reader/Fullscreen.html) | 1440×1500 |
| Reader | [EPUB · reading, bars shown](reader/Epub.html) | 1440×900 |
| Reader | [EPUB · text settings](reader/EpubText.html) | 1440×900 |
| Reader | [EPUB · phone, contents open](reader/EpubPhone.html) | 390×844 |
| Themes | [Theme picker in the user menu](themes/Picker.html) | 1440×900 |
| Themes | [Theme tokens](themes/Palettes.html) | 1440×900 |
| Series | [Series · default](series/Series.html) | 1440×1240 |
| Series | [Series · select mode](series/Select.html) | 1440×1240 |
| Series | [Series · phone](series/Phone.html) | 390×1680 |
| Search | [Search · quick search as you type ( / )](search/Quick.html) | 1440×900 |
| Search | [Search · all results](search/Results.html) | 1440×1200 |
| Search | [Search · phone](search/Phone.html) | 390×844 |
| Settings & admin | [Settings · your account](settings/Account.html) | 1440×1000 |
| Settings & admin | [Admin · libraries](settings/Libraries.html) | 1440×1000 |
| Settings & admin | [Admin · users and roles](settings/Users.html) | 1440×1260 |
| Settings & admin | [Admin · jobs and journal](settings/Jobs.html) | 1440×1060 |
| Settings & admin | [Admin · trash](settings/Trash.html) | 1440×1000 |
| Settings & admin | [Admin · storage (M9)](settings/Storage.html) | 1440×1300 |
| Settings & admin | [Settings · appearance](settings/Appearance.html) | 1440×1000 |
| Settings & admin | [Settings · reading](settings/Reading.html) | 1440×1000 |
| Settings & admin | [Admin · upload log](settings/Uploads.html) | 1440×1000 |
| Settings & admin | [Takeout](settings/Takeout.html) | 1440×1000 |
| Settings & admin | [Settings menu (phone)](settings/PhoneMenu.html) | 390×844 |
| Settings & admin | [Jobs (phone)](settings/PhoneJobs.html) | 390×844 |
| Settings & admin | [Users (phone)](settings/PhoneUsers.html) | 390×844 |
| Settings & admin | [Trash (phone)](settings/PhoneTrash.html) | 390×844 |
| Organise | [Move · where to, then the plan as a dry run](organise/Move.html) | 1440×1000 |
| Organise | [Naming standard · rename plan](organise/Rename.html) | 1440×1100 |
| Organise | [Details · three volumes at once](organise/Details.html) | 1440×1100 |
| Organise | [Details · a cosplay variant](organise/DetailsCosplay.html) | 1440×1150 |
| Organise | [Fix-up queue](organise/FixUp.html) | 1440×1000 |
| Organise | [Organising many at once (select mode on a library)](organise/Many.html) | 1440×1000 |
| Organise | [Moving many at once, folder by folder](organise/ManyMove.html) | 1440×1000 |
| Organise | [Convert pages · estimates per preset and a compare (M9)](organise/Optimize.html) | 1440×1000 |
| Cosplay | [A cosplay library: cosplayers, then sets](cosplay/Library.html) | 1440×1000 |
| Cosplay | [A set with its variants as tabs](cosplay/Set.html) | 1440×1000 |
| Cosplay | [Cosplay on a phone](cosplay/Phone.html) | 390×844 |
| Video (M10) | [Reader · a set's video, the dock as its player](video/Reader.html) | 1440×900 |
| Video (M10) | [A set with videos: tiles, counts, Photos and videos](video/Set.html) | 1440×1100 |
| Video (M10) | [Videos on a phone](video/Phone.html) | 2 × 390×844 |
| Add files | [Add files · the drop and the review sheet](add/Drop.html) | 1440×1000 |
| Add files | [Add files · sending, then the undo note](add/Sending.html) | 1440×900 |
| Collections | [Collections · as stacks](collections/Collections.html) | 1440×1000 |
| Collections | [Collection · what one holds](collections/Collection.html) | 1440×1000 |
| Sign-in | [Sign in](signin/SignIn.html) | 1440×900 |
| Sign-in | [First start · claim the admin account](signin/Setup.html) | 1440×900 |
| Sign-in | [Sign-in link · choose a password](signin/Join.html) | 1440×900 |
| Sign-in | [Sign in · phone](signin/Phone.html) | 390×844 |
| Empty & error states | [Empty and error states](states/States.html) | 1440×1300 |

## Decision
- Library direction **B · Afterglow** chosen (dark, cinematic, streaming-app feel). The other directions (A Ink & Paper, C Flight Deck II, D Soft Bento) stay here for reference.
- Colours are not final: they become **colour themes**, picked from the user menu.
- The reader follows B's style, softened with D's rounded shapes and cards.

## Afterglow base tokens (dark default theme)
| Role | Value |
|---|---|
| page bg | `#0B0C10` (reader stage `#050608`) |
| surface / raised | `#15171D` / `#1A1D25` / `#232631` |
| line / track | `#2A2E39` |
| text / dim | `#EDEEF2` / `#9097A3` (secondary `#C9CDD6`) |
| accent | `#8EA2FF` (hover `#B4C0FF`) |
| bars | `rgba(21,23,29,.86)` + 20px backdrop blur |
| library colours | manga `#FF8A65`, comics `#8EA2FF`, webtoon `#5DD39E`, cosplay `#E58FE0` |
| search match / new part of a name | `<mark>` on `rgba(142,162,255,.22–.28)` (accent at 22–28%) |
| status | success `#5DD39E` on `#1E2A22`; warning `#E8C468` on `#2A2416`; danger `#FF8F80` on `#2A1A1A` |

Font: Inter Tight (interface), Literata (EPUB text), JetBrains Mono (paths and file names). Radii: covers 12px, cards 16–20px, panels 24–32px, pills 999px. Touch targets ≥44px.

## Colour themes
Every theme sets the same eight custom properties; one `[data-theme]` on `<html>` swaps them. The server writes the account's choice into the page (no flash, no script). "Follow system" uses `prefers-color-scheme`: Paper when light, the chosen dark theme otherwise.

| Theme | --bg | --surface | --raised | --line | --text | --dim | --accent | --on-accent |
|---|---|---|---|---|---|---|---|---|
| Afterglow (default) | `#0B0C10` | `#15171D` | `#1A1D25` | `#2A2E39` | `#EDEEF2` | `#9097A3` | `#8EA2FF` | `#0B0C10` |
| Ember | `#0F0B09` | `#1A1411` | `#221A16` | `#3A2D26` | `#F2ECE8` | `#A3958C` | `#FF9A5C` | `#170C05` |
| Moss | `#090D0B` | `#121915` | `#18211C` | `#2A3830` | `#E8F0EB` | `#8FA197` | `#6FD8A0` | `#06130C` |
| Sakura | `#0E0A0D` | `#1A1318` | `#221920` | `#3A2C35` | `#F3EBF0` | `#A694A0` | `#F59AC4` | `#1A0711` |
| Ink black (OLED) | `#000000` | `#0E0E10` | `#151518` | `#26262B` | `#F2F2F4` | `#8E8E96` | `#E8C468` | `#141006` |
| Paper (light) | `#EFEDE8` | `#FFFFFF` | `#F5F3EF` | `#DEDAD3` | `#1E1F24` | `#5E616B` | `#3D55D6` | `#FFFFFF` |

Same in every theme: library colours, cover colours, the hero banner (tinted by its cover), the manga reader's page background (black / dim / paper) and the EPUB page colours (night / dim / sepia / paper).

**Picker:** in the user menu under the account row — "Theme" heading, a "Follow system" checkbox, a 3×2 grid of theme tiles (mini preview + name, selected one ringed in the accent), then the settings pages grouped as the Settings menu groups them (You: Account and devices, Appearance, Reading; Admin, or Your libraries for a user: Libraries, Users and roles, Jobs, Trash, Uploads), then Sign out. Also as its own page (Settings › Appearance).

## Library (B)
Sidebar (Library / Recent / Ingest, libraries with colour dots and counts, ingest status card); search with `/`; hero banner tinted by the cover colour with Read on (R); "Also reading" cards with progress; toolbar with filter pills, sort, grid/table switch; cover grid with bottom progress strip, NEW/READ tags, finished covers dimmed; collections as stacked covers.

## Collections
- **Collections** — per library (pills: Manga, Comics, All libraries): each collection as a fanned stack of three covers in a card, with series, volumes and reading counts; the sidebar lists the library's collections.
- **One collection** — breadcrumb, a card with the stack, name, counts and size, Read on in this collection, Add files, ⋯; then its series as the usual cover grid with grid/table switch.

## Series page
1. **Default** — the top of the page is a banner tinted by the cover (like the library hero): breadcrumb (library / collection / series), search, account. Big cover, title, chips (author as a link, volumes, pages, status, size, reading direction as the one solid chip), summary clipped with "More", genre tags. Actions: **Read on · Vol n, p m (R)** (or "Read from the start"), Select, Download all · size, and ⋯ for the organise actions (move or rename, naming standard, add files, edit details, delete series in red; only for accounts that may organise). Below: "Volumes", "n of N read" with a bar, order 1→N / N→1, volume grid with the number on the cover, READ / % / NEW tags, progress strip, the current volume ringed, a download button per volume. Sidebar adds "More by <author>".
2. **Select mode** — the banner folds into a slim header (cover, "Select volumes", Select all, Select unread, Done). Undo note for the last change. Volumes become checkboxes (selected: accent ring, slight shrink). Floating action bar: "n selected · size", Mark read, Mark unread, Download, Edit details, Move to… (primary), Delete.
3. **Phone** — stacked and centred: back, breadcrumb, ⋯; cover, title, author, facts on one line; full-width Read on; Select and Download all; summary, genres; 3-column volume grid.

## Search
Matches the server: series, then books, then people / genres / tags; optional library filter (`l=`); field words `author:` `genre:` `tag:` `name:` and "exact words". Every match is highlighted.
1. **Quick search** (`/` from anywhere) — a centred panel over the blurred page: big field, library picker, esc. Grouped results as you type: Series (cover, name, progress, library dot), Volumes, People/genres/tags as chips with book counts. First result selected (↵ opens, `r` reads on), ↑↓ to move, hint for the field words, "All n results" (⇧↵).
2. **All results** (`/search?q=`) — field at the top, library pills with counts (All · Manga · Comics · Webtoon), the field-word hint. Series as a cover grid with library badge and progress; Volumes as a list (cover, name, series, library, read state) with "Show n more"; People and tags as cards (author initials or #, kind, book count). Sidebar shows recent searches.
3. **Phone** — field with Cancel, kind tabs with counts (All · Series · Volumes · Tags), series as a 3-column grid, volumes as rows, "All n volumes".

## Reader screens
1. **Controls** — floating top bar (back, series/volume, page n/N, thumbnails, settings, fullscreen); bottom dock: scrubber (fills in reading direction) with page preview, Mode (Auto/Single/Double/Strip), Fit (Page/Width/Height), Direction (RTL/LTR), time left, key hints.
2. **Double page + tap zones** — RTL spread; first-open tap zones (next / controls / previous, follow direction).
3. **Thumbnails + settings** — right sheet: mode, fit, direction, one-page shift, background (black/dim/paper), "saved for this series on every device"; thumbnail strip with jump to chapter.
4. **End of volume** — next volume card with volume progress segments, Start (→), back to series, other in-progress series, read again.
5. **Webtoon strip (phone)** — compact top bar, scroll progress line, prev / episodes / next.

## EPUB reader
1. **Reading** — one column of text (Literata 19px / 1.7, ~660px), chapter label in the accent, chapter title. Floating top bar: back, Contents, book + chapter title centred, Aa (text settings), fullscreen. Bottom dock: ‹ previous chapter, a chapter bar with one segment per chapter (sized by length, read ones filled, the current one part-filled), "Chapter n of N · %", "min left in chapter", next chapter ›.
2. **Text settings** (right sheet) — size (A / A, 16–26px steps), font (Serif · Sans · the book's own), column width (Narrow 540 · Medium 660 · Wide 820), line spacing (Tight 1.5 · Normal 1.7 · Loose 1.95), page (Night · Dim · Sepia · Paper), justify with hyphenation, Reset; kept for every EPUB on the account. The page colours are the reader's own, separate from the interface theme.
3. **Phone, contents** — bottom sheet over the dimmed text: chapters with number, name and length; read ones dimmed with ✓, the current one highlighted with time left.

## Settings and admin
One settings shell: "Back to library", then a menu in two groups — **You**: Account and devices, Appearance, Reading; **Admin**: Libraries, Users and roles, Jobs, Trash, Uploads (badges: accounts, running jobs, items in the trash). The current item is marked with an accent edge. Guests and users see only the You group, plus their own libraries, jobs and trash where they may.
1. **Account and devices** — name, role badge, how you signed in; password (changing it signs out the other devices); passkeys (add, remove, last used); devices signed in (this device, sign out one, sign out everywhere else); your reading (progress kept with the account) and a takeout link.
2. **Appearance** — the six themes as large tiles with a preview, "Follow the system's light and dark" with which theme each side uses, and a note on what a theme leaves alone, linking to Reading.
3. **Reading** — where a series starts: comics and manga page mode (Auto / Single / Double / Strip), fit, background (black / dim / paper), direction from the library; the EPUB setting as a summary with Reset; the series that have their own settings, each with Reset, and Reset all.
4. **Libraries** — intro (every top-level folder of `/data/library`), Scan all, New library; a note for a change queued for the worker with a link to Jobs. List of libraries (colour, type, series, size, Shared or Private · yours); the selected one's editor: name, type, reading direction (RTL / LTR), colour from a fixed list, who sees it (Shared / Private), Save, Rescan, Take out, last scan.
5. **Users and roles** — new account by name → a one-time sign-in link to copy; accounts with a Guest/User switch, sign-in link, remove; the admin row has an ADMIN badge. Making a user a guest asks first, inline: how many private libraries and how big, that they go to the trash for the keep time, a takeout is offered, and they come back if made a user again. The three roles explained in three cards. Hand over the admin role (to, your password) in a red-edged card.
6. **Jobs** — "Live" marker (server-sent events). Now: running (progress bar, files, size, time left, Pause, Cancel), paused (Resume, Cancel), queued (Cancel). Journal filtered Everyone / Mine / The worker: each change with who and when and Undo, or why it can't (in the trash, a file changed since).
7. **Trash** — total items and size, Empty trash; keep time (7 · 14 · 30 · 90 days · Until emptied); items with what and where they were, size, who deleted them, days left (red in the last 3 days), Restore and Delete for good, checkboxes with Restore selected; whole series and removed accounts' libraries shown as stacks.
8. **Upload log** — month switch, the file name in the data folder, one entry per drop (time, who, where; counts of what went in fine), failures listed in red with their reason (CBR not taken yet, a damaged page, a drop that stopped reporting and was written after 30 quiet minutes).
9. **Takeout** — pick a library you may take out; its parts as ZIPs, each made while it downloads (downloaded / downloading with progress / Download ZIP); folders, names, metadata.json and covers kept, progress not included.

## Organise flows
A focused page with no sidebar: back to where it was opened, title and what it acts on, a step marker, and a floating action bar at the bottom with the one main action. Every flow ends in one journaled change with Undo.
1. **Move** (from select mode or a series' ⋯) — left, **Where to**: library pills, collection, a series found by name (current one marked "where they are now") or a new series by name. Right, **The plan** as a dry run: Now → After for each file in monospace, the new part highlighted; count, size, "same drive, instant". A clash is an amber row with its choice: keep both as "(2)" or skip this file. Note that progress, details and edits go with the books. Bar: "n volumes · n clash decided", Back to selection, **Move n volumes**.
2. **Naming standard** (a series' or library's "naming") — the standard `(Event) [Circle (Author)] Series - Ch. 003 [EN].cbz` with how it is filled and padded; counts as pills (to rename · already named · for the fix-up queue). The plan: every row ticked, old → new name with the added parts highlighted (decimals kept), already-named rows greyed, then the rows going to the fix-up queue with their reason and a Fix up button. Note on details being kept and on the automatic cosplay tidy. Bar: ticked count, Fix-up queue · n, **Rename n files**.
3. **Details** (one book or several) — left: covers of the books, the changed one marked, Use a page…, Upload an image, Back to the first page, and what was read from the files (source, pages, size). Right: title, series, number and kind (Volume / Chapter; numbers one book at a time), authors, circle or publisher, language, genres, tags (as chips), summary, released. "Mixed — each keeps its own" in a field means untouched; changed fields get an accent border and a "changed" tag. Checkbox: also write `metadata.json` next to each book (archives are never rewritten; details here win over the files). Bar: "n fields changed", Discard, **Save details**.
4. **Fix-up queue** — filter pills by reason (no number · same name · no cosplayer). One card per file: its name and where it is, the reason as an amber pill, what was read as fields to fill in (series, number, kind, author, circle, language; for cosplay: cosplayer, set, variant), the field that needs an answer edged amber, and the name it will get with the missing part highlighted. Keep the name it has (out of the queue until the file changes) and **Save and rename** (answers kept as details, then the rename).

## Add files
1. **Drop and review** — a dashed drop zone (formats, Choose files…, Choose a folder…, "nothing is sent until you've seen where each one goes"), then **What this drop becomes**: summary pills (new series, into an existing series, already there, not taken), "Names to the standard" switch, and a row per item: what was dropped → where it goes and its name, with a badge (Packed from n images · Ready · Becomes CBZ · Already there · Not taken). Bar: count and size to send, Clear the drop, **Add n**.
2. **Sending** — overall ring with size and time left; a row per file (packed on the server image by image, sending in 8 MB pieces, waiting; a note when it carried on after a dropped connection). Bar: keep the page open, Pause, Cancel. Then the undo note on the page it was dropped on, with Undo and a link to the upload log.

## Sign-in
Covers as a tilted mosaic on the left, the form on the right (stacked on a phone).
- **Sign in** — passkey first (light button), then name and password; the wrong-password message includes the 5-tries rule; "Forgot it? Ask the admin for a new sign-in link."
- **First start** — two steps (the admin account, your first library); code from the server's log, your name, password, Claim and continue; what comes next (first library private by default, or shared).
- **Sign-in link** — greeting by name, who made the account and its role, make a passkey or choose a password, Start reading; the link works once.
- **Phone** — the same sign-in under a strip of covers.

## Empty and error states
One card per state: where it appears, an icon in a tone (blue nothing yet · green all done · amber retry · red wrong or not allowed), a plain title, one or two sentences, and the next step. Drawn: empty library, search with no match, empty filter, a page that failed to load, a damaged volume, server unreachable, not allowed, not found, empty trash, no jobs running, fix-up queue clear, quiet upload log.

## New compared to the prototype

Built in the UI rebuild, on top of what the prototype's server already did:

- Recent searches in the search sidebar (kept per account).
- Pause on an upload in progress.
- The language as a detail to edit, kept in the journal.
- The list of series with their own reader settings, with Reset, on the Reading page (the reader already keeps them).
- Colour themes and the theme picker.

## Contrast

Every theme's text is checked on the real pages, at a desktop's and a phone's size, to WCAG AA (4.5:1, 3:1 for large
text), on every pull request (`xtask/speed/contrast.cjs`). The check made Paper's status colours darker than first
drawn:

| Paper | text | on |
|---|---|---|
| success | `#18754C` | `#DCF1E5` |
| warning | `#855800` | `#F6EBC9` |
| danger | `#B23426` | `#F8DEDA` |

and the accent's lighter shade (links in search, the primary button's hover) is the accent mixed with the text colour,
not with white: the same on the dark themes, darker on Paper.

## Still to decide

- Tablet layouts (1600 × 2560) beyond what the fluid pages already do.
