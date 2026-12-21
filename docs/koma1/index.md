# Koma-1

A self-hosted server for manga, comics, books and cosplay sets. You run it on
your own machine and read in a browser, on a desktop, a tablet or a phone.

> **Before 1.0.** Koma-1 has no release yet. There is no ready-made image or
> installer: you [build the Docker image](install.md) from the source.

## Set it up

- [Install](install.md): build the image, start it, make the first account
- [Adding books](adding-books.md): uploads, importing a folder, how libraries are laid out
- [Accounts](accounts.md): people, roles, private libraries, passkeys, sign-in proxies

## Use it

- [Reading](reading.md): the library, search, the reader and its keys
- [Organising](organising.md): moving, renaming, details, the trash, undo
- [Names and metadata](naming.md): what is read from file names and metadata files, and the naming standard
- [Downloads and takeout](takeout.md): getting your books back out as plain files

## Look after it

- [Maintenance](maintenance.md): the data folder, logs, health, checking stored books, a lost catalogue
- [Commands and settings](reference.md): every command, flag and variable

## What it does

- **Reads** CBZ, ZIP, CB7, CBR, PDF and EPUB files and folders of images.
- **Shows** them as a grid or a table, in six colour themes, with search as
  you type.
- **Reads on** where you stopped: positions and reader settings belong to
  your account and follow it to every device.
- **Takes files and whole folders** dropped into the browser, and shows where
  each goes, and under what name, before anything is sent.
- **Organises without risk:** every change is shown first, written in a
  journal and can be undone. Deleted books wait in a trash.
- **Keeps libraries apart:** shared ones for everybody, private ones that only
  their owner sees.

The source is at [github.com/Nukvah/Koma-1](https://github.com/Nukvah/Koma-1),
under the MIT licence or the Apache License 2.0, at your option.
