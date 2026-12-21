# Commands and settings

One program, `koma`, does everything. In the image it is `/koma`, so with
Compose a command runs as `docker compose exec worker /koma <command>`.

## Commands

| Command | Does |
|---|---|
| `koma serve` | Serves the library to browsers. |
| `koma worker` | Takes in books, makes page copies and carries out the changes made in the browser, until stopped. |
| `koma scan` | Takes in [`/data/library`](adding-books.md#start-with-books-in-datalibrary) if that has not been done, makes the page copies, and exits: 3 if some books could not be read. |
| `koma import <folder> --into <library> [--apply]` | Plans [bringing in a folder of books](adding-books.md#import-a-folder); `--apply` does it. A [takeout](takeout.md#importing-from-a-shell) needs no `--into`. |
| `koma scrub` | [Checks the stored books](maintenance.md#check-the-stored-books), with the worker stopped. |
| `koma account link <name>` | Prints a [sign-in link](accounts.md#a-lost-admin-password) for an account, made if there is none. |
| `koma healthcheck` | Exits with 0 if the local server is healthy. |
| `koma --help`, `koma --version` | Show the help and the version. |

## Settings

| Flag | Variable | Default |
|---|---|---|
| `--listen <ip:port>` (serve, healthcheck) | `KOMA_LISTEN` | `0.0.0.0:8080` |
| `--data <dir>` (all but healthcheck) | `KOMA_DATA` | `/data` |
| `--concurrency <pages>` (worker, scan) | `KOMA_CONCURRENCY` | `auto`: one page per CPU it may use |
| `--trust-header <name>` (serve) | `KOMA_TRUST_HEADER` | off |
| `--trust-proxy <addresses>` (serve) | `KOMA_TRUST_PROXY` | none |

A flag wins over its variable. The last two go together, for a
[sign-in proxy](accounts.md#a-sign-in-proxy).
