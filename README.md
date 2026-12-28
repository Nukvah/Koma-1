# Koma-1

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="crates/koma/assets/brand/logo-on-dark.svg">
  <img src="crates/koma/assets/brand/logo-on-light.svg" alt="Koma-1" height="64">
</picture>

A self-hosted server for manga, comics, books and cosplay sets. It runs on your
own machine, and you read in the browser on a desktop, a tablet or a phone.

<a href="https://github.com/Nukvah/Koma-1/releases/latest"><img src="docs/img/windows.svg" alt="Download for Windows" height="44"></a>
<a href="https://nukvah.github.io/koma1/demo/"><img src="docs/img/demo.svg" alt="Try the demo" height="44"></a>
<a href="https://nukvah.github.io/koma1/"><img src="docs/img/website.svg" alt="Visit the website" height="44"></a>

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/koma-1/)

## What it does

- **Reads** CBZ, ZIP, CB7, CBR, PDF, EPUB and folders of images.
- **Remembers** everyone's place and reader settings, on every device.
- **Takes in** files and folders dropped into the browser, or a folder you
  already have.
- **Undoes** any move, rename or delete: each is shown first, and deleted books
  wait in a trash.
- **Keeps** private libraries private, beside the shared ones.
- **Gives back** your books as plain files, whenever you want.

## Try it

**On Windows**, download the installer from the
[latest release](https://github.com/Nukvah/Koma-1/releases/latest) and run it. It asks where
your library should go, then opens Koma-1 in your browser. Windows may say it
does not know the publisher: choose **More info**, then **Run anyway**.

**With Docker**, you need at least 2 CPUs and 1 GB of memory (x86_64 or ARM64).

```sh
docker run -d --name koma --restart unless-stopped --read-only --cap-drop ALL \
    -v koma-data:/data -p 9001:9001 ghcr.io/nukvah/koma-1
docker logs koma    # shows the setup code
```

Open <http://localhost:9001>, enter the setup code, and make your account and
your first library. [Install](https://nukvah.github.io/koma1/docs/install/) has a
Compose file, which runs the server and its worker as two containers instead.

### Build the image yourself

Only to run a change of your own. You need Git too. It takes minutes, and gives the image the name used above.

```sh
git clone https://github.com/Nukvah/Koma-1.git
cd Koma-1
docker build -t ghcr.io/nukvah/koma-1 .
```

## Documentation

The user docs are on the [website](https://nukvah.github.io/koma1/docs/).

- **Set up:** [Install](https://nukvah.github.io/koma1/docs/install/) ·
  [Adding books](https://nukvah.github.io/koma1/docs/adding-books/) ·
  [Accounts](https://nukvah.github.io/koma1/docs/accounts/)
- **Use:** [Reading](https://nukvah.github.io/koma1/docs/reading/) ·
  [Organising](https://nukvah.github.io/koma1/docs/organising/) ·
  [Names and metadata](https://nukvah.github.io/koma1/docs/naming/) ·
  [Downloads and takeout](https://nukvah.github.io/koma1/docs/takeout/)
- **Look after:** [Maintenance](https://nukvah.github.io/koma1/docs/maintenance/) ·
  [Commands and settings](https://nukvah.github.io/koma1/docs/reference/)
- **Contribute:** [Direction](DIRECTION.md) ·
  [How it is put together](AGENTS.md) ·
  [Build and test](docs/development.md) ·
  [What comes next](docs/GOALS.md) · [More project notes](docs/README.md)

## Licence

Koma-1 is licensed under either of the [MIT licence](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.

Unless you say otherwise, any contribution you submit for inclusion in Koma-1,
as defined in the Apache-2.0 licence, is dual licensed as above, without any
additional terms or conditions.

If you pass on Koma-1 or a program that contains it, please give credit: keep
the copyright line and the text of the licence you chose. With the Apache
License, [NOTICE](NOTICE) belongs to it too.

The libraries, fonts and icons Koma-1 is built with are credited in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
