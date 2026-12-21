# Accounts

Every page needs an account. Only page images (at addresses made from their
content's hash), stylesheets, scripts and the health check answer without one.

## Roles

| Role | May |
|---|---|
| **Guest** | read and download the shared libraries. Every new account starts here |
| **User** | also make private libraries of their own, and do anything in them |
| **Admin** | run the shared libraries, their uploads, organising and settings, and the accounts |

There is one admin, who can hand the role to any account and then becomes a
user. Private libraries are seen by their owner alone, not by the admin.

## Adding people

The admin adds an account on **Users and roles** and gets a sign-in link to pass on. It
works once, for 24 hours, and lets the person choose their password. For a
forgotten password, make a new link.

An email can stand for a name wherever a name is typed: the part before the @
counts, so `mirelle@example.com` signs in as `mirelle` and a password manager
can keep the email. The email itself is not stored.

## Signing in

- **Passkeys** are added on **Account and devices**, where the site is on HTTPS (or
  `localhost`). Over plain HTTP on a home network, passwords work and the
  passkey buttons are hidden.
- **Sessions** last 90 days from the last visit with "keep me signed in";
  otherwise until the browser closes, and at most a day unused. **Account
  and devices** lists every device and signs any of them out.
- After 5 wrong passwords in a row, a name waits a minute before each next try.

## A lost admin password

From the server's shell:

```sh
docker compose exec serve /koma account link mirelle
```

This prints an address, `/join/…`: open it on your server. If the server has
no account yet, it makes the admin. An account that does not exist is made, so
check the spelling.

## Making a user a guest, or removing an account

A guest keeps no library, so both send the account's private libraries to the
trash for the keep time. The admin is first shown how many and how big they
are, never what is in them, and is reminded that they can be
[taken out](takeout.md) first.

- A user made a guest is told on their next visit until when the libraries are
  kept, and can still take them out. Made a user again before then, they have
  them back.
- What a removed account left can be deleted for good by the admin before the
  keep time is up, unseen.

## A sign-in proxy

With oauth2-proxy, Authelia or similar in front of Koma-1:

```sh
koma serve --trust-header Remote-User --trust-proxy 172.18.0.5
```

The header names the account, and is believed only from those addresses
(comma-separated; networks as `10.0.0.0/8`). List only the proxy's own
address, and let nothing else reach `koma serve` from it. A name that has no
account gets one, as a guest; the very first becomes the admin. The variables
are `KOMA_TRUST_HEADER` and `KOMA_TRUST_PROXY`.
