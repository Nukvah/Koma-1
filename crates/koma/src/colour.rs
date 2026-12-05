//! A cover's colour (U wave 1-2): taken once by the worker from the cover
//! page, kept in the catalogue (`cover_colours`), and used by the library's
//! banner (tinted by it) and by a cover until its picture is in.
//!
//! The colour is the page's, weighted toward its more vivid pixels, so that
//! a cover of a small red figure on white comes out red rather than pale
//! pink, and a gray page gray. Read from the page's thumbnail where it has
//! one (small, cheap), else from the page itself.

use std::fs;
use std::path::Path;

use crate::blobs::BlobStore;
use crate::catalog::Catalog;
use crate::log;
use crate::scan::ScanError;
use crate::variants::{self, Limits, Pixels};

/// How many pixels are looked at, at most, spread over the page.
const SAMPLES: usize = 4096;

/// The colour of `p`, as `#rrggbb`.
pub fn of(p: &Pixels) -> String {
    let px = (p.width as usize) * (p.height as usize);
    let step = (px / SAMPLES).max(1);
    let (mut r, mut g, mut b, mut weight) = (0f64, 0f64, 0f64, 0f64);
    let mut i = 0;
    while i < px {
        let (pr, pg, pb) = if p.gray {
            let v = p.data.get(i).copied().unwrap_or(0);
            (v, v, v)
        } else {
            let at = i * 3;
            match p.data.get(at..at + 3) {
                Some(c) => (c[0], c[1], c[2]),
                None => break,
            }
        };
        let (max, min) = (pr.max(pg).max(pb), pr.min(pg).min(pb));
        // Saturation-ish: how far from gray; paper and ink count little.
        let w = 0.05 + f64::from(max - min) / 255.0;
        r += f64::from(pr) * w;
        g += f64::from(pg) * w;
        b += f64::from(pb) * w;
        weight += w;
        i += step;
    }
    if weight == 0.0 {
        return "#2a2e39".to_owned();
    }
    let c = |v: f64| (v / weight).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
}

/// Takes the colour of every cover that has none yet, a few at a time,
/// until there are none or `should_stop` says so. Returns how many.
pub fn fill(
    library: &Path,
    blobs: &BlobStore,
    catalog: &mut Catalog,
    should_stop: &dyn Fn() -> bool,
) -> Result<usize, ScanError> {
    let limits = Limits::default();
    let mut done = 0;
    while !should_stop() {
        // Pages first; then the videos standing as covers of sets without
        // photos, which have no place to read but their thumbnail.
        let mut batch: Vec<_> = catalog
            .covers_lacking_colour(64)?
            .into_iter()
            .map(|(h, p)| (h, Some(p)))
            .collect();
        if batch.is_empty() {
            batch = catalog
                .video_covers_lacking_colour(64)?
                .into_iter()
                .map(|h| (h, None))
                .collect();
        }
        if batch.is_empty() {
            break;
        }
        for (hash, place) in batch {
            // Its thumbnail, a small picture to decode, where the page may
            // be a 50-megapixel photo.
            // Its JPEG, quicker to decode than the AVIF.
            let version = catalog
                .copies_version(&hash)?
                .unwrap_or(crate::copies::VERSION);
            let thumb = catalog
                .copies_of(&hash)?
                .into_iter()
                .find(|c| c.0 == crate::copies::Kind::Thumb)
                .and_then(|(kind, width, _)| {
                    fs::read(blobs.copy_path_of(&hash, kind, width, version, "jpg")).ok()
                });
            let bytes = match (thumb, &place) {
                (Some(b), _) => Ok(b),
                (None, Some(place)) => {
                    variants::read_page(library, blobs, &hash, place).map_err(|e| e.to_string())
                }
                (None, None) => Err("the video's thumbnail is missing".to_owned()),
            };
            let colour =
                bytes.and_then(|b| variants::decode(&b, &limits).map_err(|e| e.to_string()));
            match colour {
                Ok(p) => catalog.set_cover_colour(&hash, Some(&of(&p)))?,
                Err(e) => {
                    let path = place.as_ref().map_or("a video", |p| p.book_path.as_str());
                    log::error(
                        "colour: no colour for a cover",
                        &[("path", path), ("error", &e)],
                    );
                    catalog.set_cover_colour(&hash, None)?;
                }
            }
            done += 1;
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Pixels {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&f(x, y));
            }
        }
        Pixels {
            width: w,
            height: h,
            gray: false,
            data,
        }
    }

    #[test]
    fn a_vivid_figure_on_paper_gives_its_colour() {
        // A red square, a ninth of a white page.
        let p = rgb(90, 90, |x, y| {
            if (30..60).contains(&x) && (30..60).contains(&y) {
                [200, 30, 30]
            } else {
                [250, 250, 250]
            }
        });
        let c = of(&p);
        let r = u8::from_str_radix(&c[1..3], 16).unwrap();
        let g = u8::from_str_radix(&c[3..5], 16).unwrap();
        assert!(r > 180 && g < 110, "{c}");
    }

    #[test]
    fn gray_stays_gray() {
        let p = Pixels {
            width: 4,
            height: 4,
            gray: true,
            data: vec![100; 16],
        };
        assert_eq!(of(&p), "#646464");
        assert_eq!(of(&rgb(2, 2, |_, _| [10, 20, 30])).len(), 7);
    }
}
