# Koma-1

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="crates/koma/assets/brand/logo-on-dark.svg">
  <img src="crates/koma/assets/brand/logo-on-light.svg" alt="Koma-1" height="64">
</picture>

A self-hosted server for manga, comics, books and cosplay sets, with a web
library and reader that should feel instant. You run it on your own machine
and read on a desktop, a tablet or a phone.

> **Before 1.0.** Koma-1 works, but has no release yet: no ready-made image and
> no installer. For now you build the Docker image yourself, as below.

## What it does

- **Reads** CBZ, ZIP, CB7, CBR, PDF and EPUB files and folders of images.
- **Shows** them in an endless grid or a table, in six colour themes, with
  search as you type from anywhere (`/`).
- **Opens** comics one page or two at a time or as a strip, and EPUB books as
  text. Everyone's place and settings follow them to every device.
- **Takes in** files and whole folders dropped into the browser, or a folder
  you already have.
- **Organises safely:** every change is planned first, journaled and undoable,
  and deleted books wait in a trash for 30 days.
- **Has accounts:** passwords, passkeys or a sign-in proxy, with shared
  libraries and private ones that only their owner sees.
- **Gives everything back:** download any book as its stored file, or take out
  whole libraries as plain folders.

## Try it

You need Docker, Git, and at least 2 CPUs and 1 GB of memory. The first build
takes minutes.

```sh
git clone https://github.com/Nukvah/Koma-1.git
cd Koma-1
docker build -t koma .

# Two containers share one volume: the worker takes books in and makes changes,
# serve answers the browser. Both are needed.
docker run -d --name koma-worker --no-healthcheck --read-only --cap-drop ALL \
    -v koma-data:/data koma worker
docker run -d --name koma --read-only --cap-drop ALL \
    -v koma-data:/data -p 8080:8080 koma serve
docker logs koma    # shows the setup code
```

Open <http://localhost:8080>, enter the setup code, and make your account and
your first library. To keep it running, use the Compose file in
[Install](docs/koma1/install.md).

## Documentation

- [Install](docs/koma1/install.md): Docker Compose, where the data is kept, HTTPS
- [Adding books](docs/koma1/adding-books.md): uploads, importing a folder, how libraries are laid out
- [Reading](docs/koma1/reading.md): the library, search, the reader and its keys
- [Accounts](docs/koma1/accounts.md): people, roles, passkeys, sign-in proxies
- [Organising](docs/koma1/organising.md): moving, renaming, the trash, undo
- [Names and metadata](docs/koma1/naming.md): what is read from file names, and the naming standard
- [Downloads and takeout](docs/koma1/takeout.md): getting your books back out
- [Maintenance](docs/koma1/maintenance.md): the data folder, logs, checking stored books
- [Commands and settings](docs/koma1/reference.md): every command, flag and variable

## Contributing

Koma-1 is one Rust binary. Start with [DIRECTION.md](DIRECTION.md) for where it
is going, [AGENTS.md](AGENTS.md) for how it is put together, and
[docs/development.md](docs/development.md) to build and test it. What comes next
is in [docs/GOALS.md](docs/GOALS.md), and [docs/](docs/README.md) lists the rest.

## Licence

Koma-1 is licensed under either of the [MIT licence](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option. The H.264 and
HEVC decoders in `crates/koma-h26x` come from threers, under the
[MIT licence](crates/koma-h26x/LICENSE-threers).

Unless you say otherwise, any contribution you submit for inclusion in Koma-1,
as defined in the Apache-2.0 licence, is dual licensed as above, without any
additional terms or conditions.

The libraries, fonts and icons Koma-1 is built with are credited in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
