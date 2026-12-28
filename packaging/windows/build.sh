#!/bin/sh
# Builds Koma-1 for Windows and its installer, on Linux:
#   packaging/windows/build.sh <folder for the installer>
# Needs mingw-w64, nasm, cmake, nsis, and
#   rustup target add x86_64-pc-windows-gnu
set -eu
out="$1"
cd "$(dirname "$0")/../.."
target=x86_64-pc-windows-gnu
built="${CARGO_TARGET_DIR:-target}/$target/release"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/koma/Cargo.toml | head -1)"

cargo build --locked --release --target "$target" -p koma -p koma-tray

# Nothing but what every Windows has: MinGW's own libraries are inside.
for exe in koma.exe Koma-1.exe; do
    if x86_64-w64-mingw32-objdump -p "$built/$exe" \
        | grep -iE 'DLL Name: (libgcc|libstdc|libwinpthread)'; then
        echo "$exe needs a library Windows does not have" >&2
        exit 1
    fi
done

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/licences"
cp "$built/koma.exe" "$built/Koma-1.exe" "$stage/"
cp LICENSE-MIT LICENSE-APACHE NOTICE THIRD-PARTY-NOTICES.md "$stage/licences/"
cargo run --quiet --locked -p xtask -- notices --target "$target" \
    > "$stage/licences/THIRD-PARTY-LICENCES.txt"

mkdir -p "$out"
out="$(cd "$out" && pwd)"
# A version with a dash (1.1.0-rc.1) has no place in a Windows file's own.
makensis -V2 -DVERSION="$version" -DNUMBER="${version%%-*}" -DBIN="$stage" \
    -DOUT="$out/Koma-1-$version-setup.exe" packaging/windows/koma.nsi
ls -l "$out"
