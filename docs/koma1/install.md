# Install

Koma-1 runs in Docker on Linux. There is no published image yet, so you build
it from the source. You need Docker, Git, and at least 2 CPUs and 1 GB of
memory for the server.

## Build the image

```sh
git clone https://github.com/Nukvah/Koma-1.git
cd Koma-1
docker build -t koma .
```

This takes minutes, and again after every update: the release build optimises
the whole program at once, on one CPU thread. For your own server,
`docker build --build-arg PROFILE=local -t koma .` takes about half as long,
for a binary a little larger and a little less tuned.

## Start it with Docker Compose

Koma-1 is one image that runs as two containers sharing one folder, `/data`:

- `serve` answers the browser.
- `worker` takes books in, makes the page copies and carries out the changes
  made in the browser. Without it nothing changes: not even the first library
  can be made.

Save this as `compose.yaml`:

```yaml
services:
  serve:
    image: koma
    command: serve
    ports: ["8080:8080"]
    volumes:
      - koma-data:/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: unless-stopped

  worker:
    image: koma
    command: worker
    healthcheck:
      disable: true   # the image's check probes HTTP, which only serve answers
    volumes:
      - koma-data:/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: unless-stopped
    # Readers first: when both are busy, serve gets four times the CPU.
    cpu_shares: 256

volumes:
  koma-data:
```

Then:

```sh
docker compose up -d
docker compose logs serve    # shows the setup code
```

## Or with plain Docker

```sh
docker run -d --name koma-worker --no-healthcheck --cpu-shares 256 \
    --read-only --cap-drop ALL -v koma-data:/data koma worker
docker run -d --name koma --read-only --cap-drop ALL \
    -v koma-data:/data -p 8080:8080 koma serve
docker logs koma             # shows the setup code
```

## The first account and library

1. Open <http://localhost:8080>. With no account yet, every page leads to the
   setup page.
2. Enter the setup code from the log, and choose a name and a password. The
   code is there so that nobody else on the network can claim the server first.
   This account is the admin.
3. Make the first library. It is private unless you tick shared.
4. [Add books](adding-books.md).

## Where the data is kept

Everything is in `/data`: the books, the catalogue and the accounts. The
[data folder](maintenance.md#the-data-folder) page says what each file is.
The image runs as user `65532:65532`, never as root.

- **A named volume** (`koma-data` above) needs nothing more: the image ships
  an empty `/data` owned by that user, and Docker gives a new volume the same
  owner.
- **A folder on the host** must be writable by the container's user. Either
  give it to that user (`sudo chown 65532:65532 /srv/koma`) or run both
  containers as your own user, with `user: "1000:1000"` in Compose or
  `--user "$(id -u):$(id -g)"`.

If you plan to [import a folder of books](adding-books.md#import-a-folder),
use a folder on the host: the books can then be linked instead of copied, and
take no more space.

## HTTPS

Run Koma-1 behind a proxy that handles TLS (Caddy, say). The proxy must:

- send `X-Forwarded-Proto: https`; the session cookie is then `Secure`
- pass on the `Host` the browser sent, or Koma-1 refuses changes as coming
  from another site

Passkeys need HTTPS (or `localhost`): browsers allow them nowhere else.
