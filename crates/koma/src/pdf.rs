//! PDF books (M11), read with `hayro` in the sandbox: each page becomes one
//! picture. A page that is one picture covering it (a scan) keeps that
//! picture, its JPEG bytes as they are where it can; any other page is
//! drawn once, as a PNG. Run only in the child ([`crate::sandbox`]): a
//! hostile PDF can make the parser loop or allocate without end.

use std::io;

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_syntax::object::{Array, Dict, Name, Stream};
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::hayro_syntax::{Filter, LoadPdfError, Pdf};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, DummyDevice, Image, ImageData,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro::kurbo::{BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

/// The longer side of a drawn page, in pixels: enough for the page copies
/// the worker makes from it, at every width they are kept.
const DRAWN_LONG_SIDE: f32 = 2400.0;

/// The pages of the PDF in `bytes`, in order, each handed to `each` as a
/// file name (`00001.jpg`, `00002.png`…) and its bytes. With `check`, each
/// page is only read through (its contents parsed, nothing drawn or
/// decoded) and handed on empty: what an upload's check needs, quickly.
pub fn pages(
    bytes: Vec<u8>,
    check: bool,
    mut each: impl FnMut(&str, &[u8]) -> io::Result<()>,
) -> Result<(), String> {
    // hayro mends what it can of a broken file, as browsers do; a file cut
    // off would come out short of pages, so one with no end is refused.
    let tail = &bytes[bytes.len().saturating_sub(1024)..];
    if !tail.windows(5).any(|w| w == b"%%EOF") {
        return Err("it was cut off: it has no end (%%EOF)".into());
    }
    let pdf = Pdf::new(bytes).map_err(|e| match e {
        LoadPdfError::Decryption(_) => "it is encrypted".to_owned(),
        _ => "not a PDF it can read".to_owned(),
    })?;
    let settings = InterpreterSettings::default();
    let cache = RenderCache::new();
    for (i, page) in pdf.pages().iter().enumerate() {
        if check {
            let (w, h) = page.render_dimensions();
            if !(w > 0.0 && h > 0.0) {
                return Err("a page with no size".into());
            }
            let cache = InterpreterCache::new();
            let mut context = Context::new(
                page.initial_transform(true).to_kurbo(),
                Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
                &cache,
                page.xref(),
                settings.clone(),
            );
            interpret_page(page, &mut context, &mut DummyDevice);
            each(&format!("{:05}.png", i + 1), &[]).map_err(|e| e.to_string())?;
            continue;
        }
        let (ext, data) = match scan_of(page, &settings) {
            Some(Picture::Jpeg(bytes)) => ("jpg", bytes),
            Some(Picture::Pixels(png)) => ("png", png),
            None => ("png", draw(page, &cache, &settings)?),
        };
        each(&format!("{:05}.{ext}", i + 1), &data).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A page drawn at [`DRAWN_LONG_SIDE`], on white.
fn draw<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
) -> Result<Vec<u8>, String> {
    let (w, h) = page.render_dimensions();
    if !(w > 0.0 && h > 0.0) {
        return Err("a page with no size".into());
    }
    let scale = (DRAWN_LONG_SIDE / w.max(h)).min(16.0);
    let pixmap = render(
        page,
        cache,
        settings,
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // Drawn on white: every pixel is opaque, so premultiplied is plain.
    let rgb: Vec<u8> = pixmap
        .data_as_u8_slice()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    png(pw, ph, image::ColorType::Rgb8, &rgb)
}

fn png(w: u32, h: u32, color: image::ColorType, data: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(data, w, h, color.into())
        .map_err(|e| format!("cannot write a page: {e}"))?;
    Ok(out)
}

/// The one picture of a scanned page.
enum Picture {
    /// Its JPEG, as stored in the PDF.
    Jpeg(Vec<u8>),
    /// Its pixels, as a PNG.
    Pixels(Vec<u8>),
}

/// The page's picture, if the page is one picture covering it and nothing
/// visible besides (invisible text, as from OCR, is allowed).
fn scan_of(page: &Page<'_>, settings: &InterpreterSettings) -> Option<Picture> {
    let (w, h) = page.render_dimensions();
    let area = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        area,
        &cache,
        page.xref(),
        settings.clone(),
    );
    let mut probe = Probe {
        area,
        picture: None,
        pictures: 0,
        other: false,
    };
    interpret_page(page, &mut context, &mut probe);
    if probe.other || probe.pictures != 1 {
        return None;
    }
    probe.picture
}

/// Watches a page being drawn: how many pictures, and anything else.
struct Probe {
    area: Rect,
    picture: Option<Picture>,
    pictures: usize,
    other: bool,
}

impl Device<'_> for Probe {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {
        self.other = true;
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, mask: Option<SoftMask<'_>>, _: BlendMode) {
        if mask.is_some() {
            self.other = true;
        }
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, '_>, _: DrawProps<'_>, mode: &DrawMode) {
        if !matches!(mode, DrawMode::Invisible) {
            self.other = true;
        }
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn draw_image(&mut self, image: Image<'_, '_>, props: ImageDrawProps<'_>) {
        self.pictures += 1;
        if self.pictures > 1 || self.other || props.soft_mask.is_some() {
            self.other = true;
            return;
        }
        let Image::Raster(raster) = image else {
            self.other = true;
            return;
        };
        // It must cover the page (nine tenths of it, at least). Its
        // transform is from its pixels.
        let pixels = Rect::new(
            0.0,
            0.0,
            f64::from(raster.width()),
            f64::from(raster.height()),
        );
        let at = props.transform.transform_rect_bbox(pixels);
        if at.intersect(self.area).area() < 0.9 * self.area.area() {
            self.other = true;
            return;
        }
        if let Some(jpeg) = plain_jpeg(raster.stream()) {
            self.picture = Some(Picture::Jpeg(jpeg));
            return;
        }
        raster.with_rgba(
            |image, alpha| {
                if alpha.is_some() {
                    return; // see-through: drawn instead
                }
                self.picture = match image {
                    ImageData::Rgb(p) => png(p.width, p.height, image::ColorType::Rgb8, &p.data),
                    ImageData::Luma(p) => png(p.width, p.height, image::ColorType::L8, &p.data),
                }
                .ok()
                .map(Picture::Pixels);
            },
            None,
        );
        if self.picture.is_none() {
            self.other = true;
        }
    }
}

/// The bytes of an image stored as a plain JPEG a browser shows as the PDF
/// does: only DCT-coded, in grey or RGB, not inverted, with no mask.
fn plain_jpeg(stream: &Stream<'_>) -> Option<Vec<u8>> {
    if stream.filters().as_slice() != [Filter::DctDecode] {
        return None;
    }
    let dict = stream.dict();
    if ["Decode", "SMask", "Mask", "ImageMask"]
        .iter()
        .any(|k| dict.contains_key(k))
    {
        return None;
    }
    if !grey_or_rgb(dict) {
        return None;
    }
    let bytes = stream.raw_data();
    bytes.starts_with(&[0xFF, 0xD8]).then(|| bytes.into_owned())
}

fn grey_or_rgb(dict: &Dict<'_>) -> bool {
    if let Some(name) = dict.get::<Name>("ColorSpace") {
        return matches!(&*name, b"DeviceRGB" | b"DeviceGray");
    }
    // [/ICCBased <<… /N 1 or 3 …>>]
    let Some(space) = dict.get::<Array>("ColorSpace") else {
        return false;
    };
    let mut items = space.flex_iter();
    let is_icc = items.next::<Name>().is_some_and(|n| &*n == b"ICCBased");
    is_icc
        && items
            .next::<Stream>()
            .and_then(|s| s.dict().get::<u32>("N"))
            .is_some_and(|n| n == 1 || n == 3)
}
