#!/bin/sh
# Writes and signs the text Koma-1 reads to learn of a release
# (crates/koma-update), on standard output:
#   KOMA_UPDATE_KEY="$(cat key.pem)" packaging/update-file.sh <version> <installer>
# The key is an Ed25519 private key in PEM: docs/development.md, "The update
# key". Needs OpenSSL 3.
set -eu
version="$1"
installer="$2"
: "${KOMA_UPDATE_KEY:?the update key is missing}"
umask 077
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
printf '%s\n' "$KOMA_UPDATE_KEY" > "$work/key.pem"
{
    echo 'koma-1 update'
    echo "version $version"
    echo "size $(wc -c < "$installer" | tr -d ' ')"
    echo "sha256 $(sha256sum < "$installer" | cut -d' ' -f1)"
} > "$work/text"
openssl pkeyutl -sign -rawin -inkey "$work/key.pem" -in "$work/text" -out "$work/signature"
cat "$work/text"
echo "signature $(od -An -v -tx1 "$work/signature" | tr -d ' \n')"
