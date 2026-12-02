# The prototype (M0 to M9)

Koma-1's first phase, kept as it was when it stopped. Its UI was built for
the wrong priorities: small pages and scripts first, a document more than an
app, the 2 CPU / 1 GB floor as the main target. The owner reset them
([../../DIRECTION.md](../../DIRECTION.md): the speed of the UI and of every
interaction, then memory, then size; desktop QHD first, then tablet, then
phone), and the UI is rebuilt from the ground up. The engine underneath stays.

Nothing in this folder binds new work. Its size budgets, its "no JavaScript"
rules and its manifesto (which is in the `prototype` tag, MANIFESTO.md) are
history.

- The code as it was: the git tag `prototype` (`git checkout prototype`).
- [ROADMAP.md](ROADMAP.md): the prototype's milestones, M0 to M13, as planned
  then. M0 to M9 were done; M10 is under way.
- [design/](design/README.md): the prototype's UI design pages, made under
  its size rules.
- [m9-progress.md](m9-progress.md): M9 wave by wave, with the owner's
  decisions (managed storage, libraries and roles, one file per book,
  takeout, the corrections of wave 2F).
- [m10-progress.md](m10-progress.md): M10 wave by wave: videos in photo
  sets.
- [m11-progress.md](m11-progress.md): M11 wave by wave: hostile formats
  in a sandbox, and integrity.

What was left undone, and what comes next, is in [../GOALS.md](../GOALS.md).

## What the prototype leaves to keep building on

- One binary: `serve`, `worker`, `scan`, `import`. The worker makes page
  copies on every core, at low priority.
- Managed storage: every book one file in a content-addressed blob store,
  hard-linked on import; names, folders and libraries only in the catalogue,
  so organising moves no bytes; a journal that undoes every change; a trash.
- Libraries as rows, owned by account id or shared; roles admin, user,
  guest.
- Uploads with server-side checks and packing; imports from a folder or a
  takeout; takeouts streamed in ZIP parts, nothing written on the server;
  resumable downloads.
- Page copies (WebP, JPEG through jpegli, AVIF) made once, served by hash,
  cached forever; server response p99 under 10 ms.
