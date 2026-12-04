//! Page copies, originals first (docs/prototype/page-copies-plan.md): the
//! reader shows a page's own file, and a copy is made only where that file
//! is too heavy to show or cannot be shown at all.
//!
//! - A **cover** ([`Kind::Cover`]) for a book's cover page, and a
//!   **thumbnail** ([`Kind::Thumb`]) for every page: each brought down until
//!   it just fills its box ([`COVER_BOX`], [`THUMB_BOX`]), as cards crop
//!   covers to 2:3 (`object-fit: cover`), so a landscape photo is as sharp
//!   in its card as a portrait page.
//! - A **screen copy** ([`Kind::Screen`]) for a page bigger than its
//!   library's [`Screen`] threshold, or in a format browsers cannot show
//!   ([`shown_by_browsers`]): brought down to the setting's edge.
//! - Every copy is a JPEG through jpegli, chroma at full resolution
//!   (4:4:4), at its kind's quality ([`Kind::quality`]); gray pages as gray.
//!   Each is made from the original, once: never from another copy.
//! - A copy no smaller than the original is dropped, the original serves,
//!   unless browsers cannot show the original.
//!
//! Pages are decoded by [`variants::decode`], with its [`Limits`].

use std::fmt;

use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

use crate::variants::{self, Error, Limits, Pixels};

/// Raised when what copies are made, or how, changes: older ones are made
/// again.
pub const VERSION: i64 = 1;

/// The box a cover fills: a card at most about 300 CSS pixels wide, 2:3,
/// on a 2x screen.
pub const COVER_BOX: (u32, u32) = (600, 900);

/// The box a thumbnail fills: the reader's scrubber and page grids.
pub const THUMB_BOX: (u32, u32) = (240, 360);

/// jpegli quality of covers: distance 0.28. One a book, looked at most.
pub const COVER_QUALITY: f32 = 98.0;

/// jpegli quality of thumbnails: distance 1.0, beyond what can be seen at
/// their size; there is one for every page.
pub const THUMB_QUALITY: f32 = 90.0;

/// jpegli quality of screen copies: distance 0.46 (jpegli's distance is
/// `0.1 + (100 - quality) * 0.09`). The owner chose it over 92 (0.82), whose
/// faults could be seen on photos.
pub const SCREEN_QUALITY: f32 = 96.0;

/// A page whose long edge is at least this many times its short one is a
/// strip (a webtoon) or a panorama: the screen copy is sized by its short
/// edge, so a strip is not brought down to a sliver.
pub const STRIP_RATIO: u32 = 3;

/// What a copy is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cover,
    Thumb,
    Screen,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Cover, Kind::Thumb, Kind::Screen];

    /// Its name in the catalogue and in blob file names.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Cover => "cover",
            Kind::Thumb => "thumb",
            Kind::Screen => "screen",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Kind::ALL.into_iter().find(|k| k.name() == s)
    }

    /// jpegli quality (1 to 100).
    pub fn quality(self) -> f32 {
        match self {
            Kind::Cover => COVER_QUALITY,
            Kind::Thumb => THUMB_QUALITY,
            Kind::Screen => SCREEN_QUALITY,
        }
    }
}

/// A library's screen copy setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Screen {
    /// Long edge 2560, for pages over 3000.
    #[default]
    Edge2560,
    /// Long edge 3200, for pages over 3700: for reading on a 4K screen.
    Edge3200,
}

impl Screen {
    pub const ALL: [Screen; 2] = [Screen::Edge2560, Screen::Edge3200];

    /// The copy's edge (long, or short for a strip).
    pub fn edge(self) -> u32 {
        match self {
            Screen::Edge2560 => 2560,
            Screen::Edge3200 => 3200,
        }
    }

    /// A page whose edge is over this gets a copy.
    pub fn threshold(self) -> u32 {
        match self {
            Screen::Edge2560 => 3000,
            Screen::Edge3200 => 3700,
        }
    }

    /// The setting whose [`Screen::edge`] is `edge`, as stored.
    pub fn from_edge(edge: u32) -> Option<Self> {
        Screen::ALL.into_iter().find(|s| s.edge() == edge)
    }
}

/// Formats every browser Koma-1 serves shows as they are. Others (JPEG XL,
/// BMP) are read through their copies.
pub fn shown_by_browsers(format: &str) -> bool {
    matches!(format, "jpg" | "png" | "webp" | "gif" | "avif")
}

/// A copy to make: its kind and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
}

/// The copies a page of `width` x `height` in `format` gets: its cover if
/// `cover`, its thumbnail, and its screen copy at `screen`, if any.
pub fn wanted(width: u32, height: u32, format: &str, screen: Screen, cover: bool) -> Vec<Wanted> {
    let mut out = Vec::new();
    if width == 0 || height == 0 {
        return out;
    }
    let shown = shown_by_browsers(format);
    let mut add = |kind, (w, h): (u32, u32)| {
        // JPEG stops at 65,500: no copy, the original serves (or, if
        // browsers cannot show it, the page has none: its error says so).
        if w <= koma_jpegli::MAX_DIMENSION && h <= koma_jpegli::MAX_DIMENSION {
            out.push(Wanted {
                kind,
                width: w,
                height: h,
            });
        }
    };
    if cover && let Some(size) = filling(width, height, COVER_BOX, shown) {
        add(Kind::Cover, size);
    }
    if let Some(size) = filling(width, height, THUMB_BOX, shown) {
        add(Kind::Thumb, size);
    }
    let (long, short) = (width.max(height), width.min(height));
    let edge = if long >= short.saturating_mul(STRIP_RATIO) {
        short
    } else {
        long
    };
    if edge > screen.threshold() {
        add(Kind::Screen, scaled(width, height, screen.edge(), edge));
    } else if !shown {
        // A page browsers cannot show: its copy at its own size, or
        // brought down to the setting's edge if it is between that and the
        // threshold.
        add(
            Kind::Screen,
            scaled(width, height, screen.edge().min(edge), edge),
        );
    }
    out
}

/// The size of `width` x `height` brought down until it just fills `bx`
/// (both sides at least the box's), or `None` if it already does not
/// (then the original serves), unless it must be made anyway (`!shown`),
/// at its own size.
fn filling(width: u32, height: u32, (bw, bh): (u32, u32), shown: bool) -> Option<(u32, u32)> {
    // Scale: max(bw / width, bh / height), compared without floats.
    let by_width = u64::from(bw) * u64::from(height) >= u64::from(bh) * u64::from(width);
    let (target, of) = if by_width { (bw, width) } else { (bh, height) };
    if target < of {
        Some(scaled(width, height, target, of))
    } else if !shown {
        Some((width, height))
    } else {
        None
    }
}

/// `width` x `height` scaled by `to / of`, each side rounded, at least 1.
fn scaled(width: u32, height: u32, to: u32, of: u32) -> (u32, u32) {
    let side = |s: u32| {
        let v = (u64::from(s) * u64::from(to) * 2 + u64::from(of)) / (u64::from(of) * 2);
        u32::try_from(v.max(1)).unwrap_or(u32::MAX)
    };
    (side(width), side(height))
}

/// One made copy.
#[derive(Clone)]
pub struct Copy {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
    /// A JPEG.
    pub bytes: Vec<u8>,
}

impl fmt::Debug for Copy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}x{} ({} bytes)",
            self.kind.name(),
            self.width,
            self.height,
            self.bytes.len()
        )
    }
}

/// The copies of a page, from its bytes in `format`: those of [`wanted`],
/// but for any no smaller than the page (when browsers can show it).
pub fn make(
    bytes: &[u8],
    format: &str,
    limits: &Limits,
    screen: Screen,
    cover: bool,
) -> Result<Vec<Copy>, Error> {
    let pixels = variants::decode(bytes, limits)?;
    let wanted = wanted(pixels.width, pixels.height, format, screen, cover);
    // A page browsers cannot show keeps its copies whatever their size.
    let original_len = if shown_by_browsers(format) {
        bytes.len()
    } else {
        usize::MAX
    };
    from_pixels(pixels, &wanted, original_len)
}

/// `pixels` at each size of `wanted`, but for those no smaller than
/// `original_len` bytes.
fn from_pixels(pixels: Pixels, wanted: &[Wanted], original_len: usize) -> Result<Vec<Copy>, Error> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let pixel_type = if pixels.gray {
        PixelType::U8
    } else {
        PixelType::U8x3
    };
    let (page_width, page_height, gray) = (pixels.width, pixels.height, pixels.gray);
    let src = Image::from_vec_u8(page_width, page_height, pixels.data, pixel_type)
        .map_err(|e| Error::Encode(e.to_string()))?;
    let mut resizer = Resizer::new();
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    let mut out = Vec::with_capacity(wanted.len());
    for w in wanted {
        let data = if (w.width, w.height) == (page_width, page_height) {
            src.buffer().to_vec()
        } else {
            let mut dst = Image::new(w.width, w.height, pixel_type);
            resizer
                .resize(&src, &mut dst, &options)
                .map_err(|e| Error::Encode(e.to_string()))?;
            dst.into_vec()
        };
        let bytes =
            koma_jpegli::encode(&data, w.width, w.height, gray, w.kind.quality()).map_err(|e| {
                match e {
                    koma_jpegli::Error::Dimensions => Error::Limit("too large for JPEG"),
                    e => Error::Encode(e.to_string()),
                }
            })?;
        if bytes.len() >= original_len {
            continue;
        }
        out.push(Copy {
            kind: w.kind,
            width: w.width,
            height: w.height,
            bytes,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(w: &[Wanted]) -> Vec<(Kind, u32, u32)> {
        w.iter().map(|w| (w.kind, w.width, w.height)).collect()
    }

    #[test]
    fn a_scan_page_gets_a_cover_and_a_thumbnail_only() {
        assert_eq!(
            kinds(&wanted(1600, 2400, "jpg", Screen::Edge2560, true)),
            [(Kind::Cover, 600, 900), (Kind::Thumb, 240, 360)]
        );
        assert_eq!(
            kinds(&wanted(1600, 2400, "jpg", Screen::Edge2560, false)),
            [(Kind::Thumb, 240, 360)]
        );
    }

    #[test]
    fn covers_fill_their_box_whatever_the_shape() {
        // A landscape photo: its height fills the card's.
        assert_eq!(
            kinds(&wanted(8688, 5792, "jpg", Screen::Edge2560, true))[0],
            (Kind::Cover, 1350, 900)
        );
        // Small enough already: the original serves as its cover.
        assert_eq!(
            kinds(&wanted(500, 700, "png", Screen::Edge2560, true)),
            [(Kind::Thumb, 257, 360)]
        );
    }

    #[test]
    fn a_big_photo_gets_a_screen_copy_at_the_libraries_edge() {
        let w = wanted(8688, 5792, "avif", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2560, 1707));
        let w = wanted(5792, 8688, "jpg", Screen::Edge3200, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2133, 3200));
    }

    #[test]
    fn the_threshold_is_the_settings() {
        let screen = |w, h, s| {
            wanted(w, h, "jpg", s, false)
                .iter()
                .any(|w| w.kind == Kind::Screen)
        };
        assert!(!screen(2000, 3000, Screen::Edge2560));
        assert!(screen(2000, 3001, Screen::Edge2560));
        assert!(!screen(2400, 3600, Screen::Edge3200));
        assert!(screen(2600, 3900, Screen::Edge3200));
    }

    #[test]
    fn a_strip_is_measured_by_its_width() {
        // A webtoon strip: no screen copy, however long.
        assert!(
            !wanted(800, 60_000, "jpg", Screen::Edge2560, false)
                .iter()
                .any(|w| w.kind == Kind::Screen)
        );
        // A very wide one: brought to 2560 wide.
        let w = wanted(4000, 40_000, "jpg", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 2560, 25_600));
    }

    #[test]
    fn what_browsers_cannot_show_gets_copies_at_any_size() {
        assert_eq!(
            kinds(&wanted(200, 300, "jxl", Screen::Edge2560, true)),
            [
                (Kind::Cover, 200, 300),
                (Kind::Thumb, 200, 300),
                (Kind::Screen, 200, 300)
            ]
        );
        // Between the edge and the threshold: brought to the edge.
        let w = wanted(1900, 2850, "bmp", Screen::Edge2560, false);
        assert_eq!(kinds(&w)[1], (Kind::Screen, 1707, 2560));
    }

    #[test]
    fn nothing_jpeg_cannot_hold() {
        let w = wanted(20_000, 70_000, "jpg", Screen::Edge2560, false);
        assert!(w.iter().all(|w| w.height <= koma_jpegli::MAX_DIMENSION));
    }

    #[test]
    fn screen_settings_round_trip() {
        for s in Screen::ALL {
            assert_eq!(Screen::from_edge(s.edge()), Some(s));
            assert!(s.threshold() > s.edge());
        }
        assert_eq!(Screen::from_edge(1440), None);
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.name()), Some(k));
        }
    }

    fn photo(w: u32, h: u32) -> Vec<u8> {
        koma_fixtures::png::rgb(w, h, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 27;
            [(x * 255 / w) as u8, (y * 255 / h) as u8, (n * 8) as u8]
        })
    }

    #[test]
    fn makes_full_colour_jpegs_of_the_wanted_sizes() {
        let png = photo(1300, 3200);
        let copies = make(&png, "png", &Limits::default(), Screen::Edge2560, true).unwrap();
        let got: Vec<_> = copies.iter().map(|c| (c.kind, c.width, c.height)).collect();
        assert_eq!(
            got,
            [
                (Kind::Cover, 600, 1477),
                (Kind::Thumb, 240, 591),
                (Kind::Screen, 1040, 2560)
            ]
        );
        for c in &copies {
            let j = &c.bytes;
            assert!(j.starts_with(&[0xff, 0xd8]));
            // SOF2, 3 components, each sampled 1x1: 4:4:4.
            let sof = j.windows(2).position(|w| w == [0xff, 0xc2]).unwrap();
            assert_eq!(j[sof + 9], 3);
            for c in 0..3 {
                assert_eq!(j[sof + 11 + c * 3], 0x11, "component {c} sampling");
            }
        }
    }

    #[test]
    fn gray_pages_stay_gray() {
        let png = koma_fixtures::png::page(1600, 2400, 3);
        let copies = make(&png, "png", &Limits::default(), Screen::Edge2560, true).unwrap();
        assert!(!copies.is_empty());
        for c in &copies {
            let sof = c.bytes.windows(2).position(|w| w == [0xff, 0xc2]).unwrap();
            assert_eq!(c.bytes[sof + 9], 1, "{c:?}");
        }
    }

    #[test]
    fn a_copy_no_smaller_than_the_page_is_dropped() {
        // A flat page: its PNG is tiny, every JPEG of it bigger.
        let png = koma_fixtures::png::gray(1600, 2400, |_, _| 255);
        let tiny = crate::variants::decode(&png, &Limits::default()).unwrap();
        let w = wanted(tiny.width, tiny.height, "png", Screen::Edge2560, true);
        let copies = from_pixels(tiny, &w, 100).unwrap();
        assert!(copies.is_empty());
    }

    /// Sizes and times of each copy of made-up pages, for the plan's
    /// table: `cargo test --release -p koma copies::tests::measure --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure() {
        use std::time::Instant;
        let grain = |x: u32, y: u32| {
            let n = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
            (n >> 26) as i32 - 32
        };
        let clamp = |v: i32| v.clamp(0, 255) as u8;
        let photo = |w: u32, h: u32| {
            let px: Vec<u8> = (0..h)
                .flat_map(|y| {
                    (0..w).flat_map(move |x| {
                        let g = grain(x, y) / 2;
                        let cx = (x as i32 - w as i32 / 2) as f32 / w as f32;
                        let cy = (y as i32 - h as i32 / 2) as f32 / h as f32;
                        let skin = ((cx * cx + cy * cy).sqrt() < 0.25) as i32;
                        [
                            clamp(90 + (x * 120 / w) as i32 + skin * 80 + g),
                            clamp(70 + (y * 100 / h) as i32 + skin * 60 + g),
                            clamp(110 - skin * 40 + (((x / 7 + y / 5) % 40) as i32) + g),
                        ]
                    })
                })
                .collect();
            let mut out = Vec::new();
            jpeg_encoder::Encoder::new(&mut out, 92)
                .encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
                .unwrap();
            out
        };
        let pages: [(&str, &str, Vec<u8>); 3] = [
            ("50 MP photo (JPEG q92)", "jpg", photo(8688, 5792)),
            ("scan page 1600x2400 (JPEG q92)", "jpg", photo(1600, 2400)),
            (
                "line art 1600x2400 (PNG)",
                "png",
                koma_fixtures::png::gray(1600, 2400, |x, y| {
                    if (x % 97 < 3) || (y % 131 < 2) || (x + y) % 211 < 2 {
                        20
                    } else {
                        clamp(250 + grain(x, y) / 16)
                    }
                }),
            ),
        ];
        for (name, format, bytes) in &pages {
            for screen in Screen::ALL {
                let t = Instant::now();
                let copies = make(bytes, format, &Limits::default(), screen, true).unwrap();
                let ms = t.elapsed().as_millis();
                let list: Vec<String> = copies
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {}x{} {} KB",
                            c.kind.name(),
                            c.width,
                            c.height,
                            c.bytes.len() / 1024
                        )
                    })
                    .collect();
                println!(
                    "{name}, {} KB, screen {}: {} ms: {}",
                    bytes.len() / 1024,
                    screen.edge(),
                    ms,
                    list.join(", ")
                );
            }
        }
    }
}
