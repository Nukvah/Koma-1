# syntax=docker/dockerfile:1
#
# Koma-1: one static binary in an empty image.
#   docker build -t koma .
#   docker build --build-arg PROFILE=local -t koma .   # about twice as quick to build
#   docker run --read-only --cap-drop ALL -p 8080:8080 koma serve

FROM rust:1.97-alpine AS build
WORKDIR /src
COPY . .
# The rust:alpine image ships musl-dev and gcc. On Alpine the native target is
# musl, and Rust links musl statically, so the binary needs nothing at runtime.
# nasm: rav1e's x86_64 assembly (AVIF encoding several times faster).
# cmake, make, g++: jpegli (JPEG variants) is C++, built with CMake; Rust
# links its libstdc++ statically like the rest.
RUN apk add --no-cache nasm cmake make g++
# `release` (fat LTO, the smallest and fastest binary) or `local` (thin LTO,
# a much quicker build): see Cargo.toml.
ARG PROFILE=release
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --profile "$PROFILE" --package koma --features asm \
 && cp "target/$PROFILE/koma" /koma \
 && mkdir /data

FROM scratch
COPY --from=build /koma /koma
# An empty /data owned by koma's user: a named volume mounted there starts
# with this owner, so `-v koma-data:/data` is writable without a chown.
COPY --from=build --chown=65532:65532 /data /data
# Non-root. 65532 is the conventional "nonroot" id of distroless images.
USER 65532:65532
ENV KOMA_LISTEN=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --start-interval=1s \
    CMD ["/koma", "healthcheck"]
ENTRYPOINT ["/koma"]
CMD ["serve"]
