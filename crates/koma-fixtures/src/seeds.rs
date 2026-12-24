//! Seeds for the fuzz targets of the formats read since M11, one folder per
//! target under the folder given: `rar`, `pdf`, `jxl`, `heic`, `epub_picture`
//! and `sandbox_frames`. Small on purpose: the fuzzer grows its own corpus from
//! them.

use std::fs;
use std::io;
use std::path::Path;

use crate::{pdf, png, rar};

/// Writes the seeds under `root`; returns how many.
pub fn write(root: &Path) -> io::Result<usize> {
    let mut n = 0;
    let mut put = |target: &str, name: &str, bytes: &[u8]| -> io::Result<()> {
        let dir = root.join(target);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(name), bytes)?;
        n += 1;
        Ok(())
    };
    let pages: Vec<Vec<u8>> = (1..=2).map(|s| png::page(16, 24, s)).collect();

    for version in rar::VERSIONS {
        for solid in [false, true] {
            let bytes = rar::write(
                &[
                    ("Starfall/2.png", &pages[1]),
                    ("Starfall/1.png", &pages[0]),
                    (
                        "ComicInfo.xml",
                        b"<ComicInfo><Title>Starfall</Title></ComicInfo>",
                    ),
                ],
                version,
                solid,
            );
            put("rar", &format!("{version:?}-{solid}.rar"), &bytes)?;
        }
    }

    let scan = jpeg(24, 36);
    put(
        "pdf",
        "drawn.pdf",
        &pdf::write(&[pdf::Page::Drawn("Moonforge")]),
    )?;
    put(
        "pdf",
        "scans.pdf",
        &pdf::write(&[
            pdf::Page::Scan {
                jpeg: &scan,
                width: 24,
                height: 36,
                ocr: false,
            },
            pdf::Page::Scan {
                jpeg: &scan,
                width: 24,
                height: 36,
                ocr: true,
            },
        ]),
    )?;

    put("jxl", "gray.jxl", &jxl(24, 36, true))?;
    put("jxl", "rgb.jxl", &jxl(36, 24, false))?;

    // Made-up pictures of the tests: one, one in tiles, one with alpha.
    let heic: [(&str, &[u8]); 3] = [
        (
            "plain.heic",
            include_bytes!("../../koma/tests/heic/plain.heic"),
        ),
        (
            "grid.heic",
            include_bytes!("../../koma/tests/heic/grid_10bit_rotated.heic"),
        ),
        (
            "alpha.heic",
            include_bytes!("../../koma/tests/heic/alpha.heic"),
        ),
    ];
    for (name, bytes) in heic {
        put("heic", name, bytes)?;
        put("page_size", name, bytes)?;
    }

    let page = |body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" \
             xmlns:svg=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\
             <head><title>Mirelle</title><style>img {{ width: 100% }}</style></head><body>{body}</body></html>"
        )
    };
    put(
        "epub_picture",
        "img.xhtml",
        page("<div><img src=\"../images/p001.jpg\" alt=\"\"/></div>").as_bytes(),
    )?;
    put(
        "epub_picture",
        "svg.xhtml",
        page(
            "<svg:svg viewBox=\"0 0 600 900\"><svg:image width=\"600\" height=\"900\" \
             xlink:href=\"../images/p002.png\"/></svg:svg>",
        )
        .as_bytes(),
    )?;
    put(
        "epub_picture",
        "text.xhtml",
        page("<p>Lone Comet</p><img src=\"p.png\"/>").as_bytes(),
    )?;

    let mut frames = Vec::new();
    frame(&mut frames, "1.png", &pages[0]);
    frame(&mut frames, "ComicInfo.xml", b"<ComicInfo/>");
    frame(&mut frames, "2.png", &pages[1]);
    frames.extend_from_slice(&0xFFFFu16.to_le_bytes());
    put("sandbox_frames", "three", &frames)?;
    put("sandbox_frames", "none", &0xFFFFu16.to_le_bytes())?;
    Ok(n)
}

/// One frame of the sandbox's stream: name length, name, size, bytes.
fn frame(out: &mut Vec<u8>, name: &str, bytes: &[u8]) {
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn jpeg(w: u16, h: u16) -> Vec<u8> {
    let rgb: Vec<u8> = (0..u32::from(w) * u32::from(h))
        .flat_map(|i| [(i % 251) as u8, (i / 7 % 253) as u8, 90])
        .collect();
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 80)
        .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
        .expect("jpeg");
    out
}

fn jxl(w: usize, h: usize, gray: bool) -> Vec<u8> {
    use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
    let channels = if gray { 1 } else { 3 };
    let data: Vec<u8> = (0..w * h * channels).map(|i| (i * 7 % 256) as u8).collect();
    let space = if gray {
        ColorSpace::Luma
    } else {
        ColorSpace::RGB
    };
    let mut out = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(&data, EncoderOptions::new(w, h, space, BitDepth::Eight))
        .encode(&mut out)
        .expect("jxl");
    out
}
