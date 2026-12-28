# Third-party notices

This software is based in part on the work of the Independent JPEG Group
(through jpegli, built with libjpeg's headers). It includes jpegli (from
libjxl), Copyright (c) the JPEG XL Project Authors, and Highway, Copyright (c)
the Highway Project Authors, both under the BSD 3-Clause licence, for JPEG; and
libavif, Copyright (c) 2019 its authors, and libaom, Copyright (c) 2016,
Alliance for Open Media, both under the BSD 2-Clause licence (libaom also under
the Alliance for Open Media Patent License 1.0), for AVIF. JPEG, PNG, GIF,
WebP, HEIC and JPEG XL are read with the libraries named after them (jpeg-tracer,
png-tracer, gif-tracer, webp-tracer, heic-tracer and jxl-tracer), BMP with
image-tracer, and videos with
mp4-tracer, mkv-tracer, r264-tracer (H.264), r265-tracer (HEVC) and vpx-tracer
(VP8 and VP9), all under the MIT or Apache-2.0 licence. Parts of three come from
elsewhere, under the BSD 3-Clause licence: some of webp-tracer's tables and its
quality curve from libwebp, Copyright (c) 2010, Google Inc.; tables of vpx-tracer
from libvpx, Copyright (c) 2010, The WebM Project authors; and parts of jxl-tracer
from libjxl, Copyright (c) the JPEG XL Project Authors. AVIF pages are read with rav1d, Copyright (c) 2018-2024,
VideoLAN, the dav1d authors and the Internet Security Research Group, under the
BSD 2-Clause licence, and avif-decode, Copyright (c) 2021 its authors, under the
BSD 3-Clause licence; avif-parse, which reads their boxes, is under the Mozilla
Public License 2.0, its source unmodified on crates.io. The key frames of AV1
videos are decoded with rav1d too. PDF pages are drawn with hayro, which includes the standard PDF
fonts from PDFium, Copyright 2014 PDFium Authors (original code Copyright 2014
Foxit Software Inc.), and Adobe's CMap resources, Copyright 1990-2023 Adobe,
both under the BSD 3-Clause licence. Every other dependency is under the MIT,
Apache-2.0, BSD-2-Clause, BSD-3-Clause, Zlib, Unicode-3.0 or CC0-1.0 licence;
`cargo deny check` lists them. SQLite is in the public domain.

The published binary also holds Rust's standard library (MIT or Apache-2.0),
musl, Copyright (c) 2005-2020 Rich Felker, et al., under the MIT licence, and
GCC's libstdc++ and libgcc, Copyright (c) Free Software Foundation, Inc., under
the GPL 3.0 with the GCC Runtime Library Exception 3.1, which lets a program
built with GCC hold them under its own licence. The Windows programs hold
those two and the MinGW-w64 runtime, Copyright (c) the mingw-w64 project,
under its permissive licence (ZPL 2.1 and public domain). The Windows
installer is made with NSIS, Copyright (c) 1999-2023 Contributors, under the
zlib licence.

The interface's fonts, Inter Tight (Copyright 2022 The Inter Project
Authors), Literata (Copyright 2017 The Literata Project Authors) and
JetBrains Mono (Copyright 2020 The JetBrains Mono Project Authors), are under
the SIL Open Font License 1.1. Its icons are Lucide's, Copyright (c) Lucide
Icons and Contributors, under the ISC licence, some derived from the Feather
project, under the MIT licence. Their licence texts and copyright notices
are in `crates/koma/assets/ui/`.

The Docker image holds every licence in full in `/licenses`
(`docker cp <container>:/licenses .`); `cargo xtask notices` prints them.
