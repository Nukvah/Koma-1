# syntax=docker/dockerfile:1
#
# Koma-1: one static binary in an empty image.
#   docker build -t koma .
#   docker build --build-arg PROFILE=local -t koma .   # about twice as quick to build
#   docker run --read-only --cap-drop ALL -p 9001:9001 koma

FROM rust:1.98-alpine AS build
WORKDIR /src
COPY . .
# The rust:alpine image ships musl-dev and gcc. On Alpine the native target is
# musl, and Rust links musl statically, so the binary needs nothing at runtime.
# nasm: the x86_64 assembly of libaom (AVIF encoding, ✨Optimize Pages) and
# rav1d (AVIF decoding). cmake, make, g++: jpegli (page copies, C++) and
# libavif with libaom (C) are built with CMake; Rust links them, and
# libstdc++, statically like the rest. perl: libaom's CMake build runs
# Perl scripts (its CPU feature tables) and stops without it.
RUN apk add --no-cache nasm cmake make g++ perl
# `release` (fat LTO, the smallest and fastest binary) or `local` (thin LTO,
# a much quicker build): see Cargo.toml.
ARG PROFILE=release
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --locked --profile "$PROFILE" --package koma \
 && cp "target/$PROFILE/koma" /koma \
 && mkdir /data /licenses \
 && cargo run --locked --package xtask -- notices \
        --target "$(rustc -vV | sed -n 's/^host: //p')" > /licenses/THIRD-PARTY-LICENCES.txt \
 && cp LICENSE-MIT LICENSE-APACHE NOTICE THIRD-PARTY-NOTICES.md /licenses/

FROM scratch
LABEL org.opencontainers.image.title="Koma-1" \
      org.opencontainers.image.description="A self-hosted server for manga, comics, books and cosplay sets" \
      org.opencontainers.image.source="https://github.com/Nukvah/Koma-1" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"
COPY --from=build /koma /koma
# The licences of Koma-1 and of everything built into it.
COPY --from=build /licenses /licenses
# An empty /data owned by koma's user: a named volume mounted there starts
# with this owner, so `-v koma-data:/data` is writable without a chown.
COPY --from=build --chown=65532:65532 /data /data
# Non-root. 65532 is the conventional "nonroot" id of distroless images.
USER 65532:65532
ENV KOMA_LISTEN=0.0.0.0:9001
EXPOSE 9001
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --start-interval=1s \
    CMD ["/koma", "healthcheck"]
ENTRYPOINT ["/koma"]
CMD ["run"]
