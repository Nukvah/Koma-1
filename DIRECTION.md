# Koma-1: where it is going

A self-hosted server for manga, comics, books and cosplay sets, with a web
library and reader that feel instant.

This is the project's general direction, not a rulebook. It sets the
priorities; how the UI looks and how it is built is decided by its design,
with the owner.

## What matters, in order

1. **The speed of the UI and of every interaction.** Pages appear at once,
   a click or a key answers within a frame, a page turn shows a page already
   decoded.
2. **Memory (RAM).**
3. **Size** (of the image, the binary, the pages, the CSS and the
   JavaScript). It comes last: it is never a reason to make the UI worse or
   slower, and the UI has no size budget.

A trade between them is decided in that order.

## The devices, in order

1. Desktop, QHD (2560 × 1440).
2. Tablet (1600 × 2560).
3. Phone (1216 × 2640).

## The UI

Designed for the devices above, from the ground up, to be good to use:
easy to control, clear, and fast. Any CSS, JavaScript, framework, font,
icon or motion that makes it better is allowed; it is judged by how fast it
answers and how well it works, measured in a real browser on every pull
request (`xtask/speed/speed.cjs`, held to the budgets in `budgets.toml`),
never by its size.

## The engine underneath (kept from the prototype)

- **Work once, serve fast.** Page copies (widths and formats) are made once,
  by the worker, when a book comes in; serving never resizes or converts.
- **Content-addressed.** Pages and books are stored by their hash, at URLs
  that never change, cached for good.
- **One binary** in a few modes (`serve`, `worker`, `scan`, `import`), on
  SQLite and a blob store. `serve` is stateless and can be scaled out.
- **Your books stay yours.** Books come in by upload or a one-time import
  and are kept by their hash, where only the worker writes. Libraries,
  names and folders live in the catalogue, so organising moves no bytes.
  Every change is a job: planned, previewed, journaled, undoable. Nothing is
  deleted outright: it goes to a trash. A takeout gives everything back as
  plain files.
- **Archives are hostile input:** parsers are fuzzed and bounded.
- **Use the whole machine, run on the smallest.** Work that can run in
  parallel does, on every core it is given; 2 CPUs and 1 GB is the floor a
  release must still meet. Serving comes first: the worker yields to it.

## Not planned

- Resizing or converting images on request.
- Scrapers or downloaders that fetch from other sites (downloading your own
  books from Koma-1 is a feature).
- Recommendations and social features.
