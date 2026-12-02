//! Made-up PDFs for tests, written by hand: pages that are one JPEG (a
//! scan), pages drawn with shapes and text, and a scan with an invisible
//! text layer over it (as OCR leaves).

/// A page of a test PDF, 600 by 900 points.
pub enum Page<'a> {
    /// One JPEG of `width` by `height` pixels covering the page.
    Scan {
        jpeg: &'a [u8],
        width: u32,
        height: u32,
        /// Invisible text over it, as OCR leaves.
        ocr: bool,
    },
    /// A red square and a line of text on white.
    Drawn(&'a str),
}

/// A PDF of `pages`, with a correct cross-reference table.
pub fn write(pages: &[Page<'_>]) -> Vec<u8> {
    // Objects: 1 catalog, 2 page tree, 3 font, then per page: page,
    // contents, and an image for a scan.
    let mut objects: Vec<Vec<u8>> = vec![Vec::new(), Vec::new(), Vec::new()];
    let mut kids = Vec::new();
    for page in pages {
        let page_id = objects.len() + 1;
        let contents_id = page_id + 1;
        kids.push(format!("{page_id} 0 R"));
        let (resources, content, image) = match page {
            Page::Scan {
                jpeg,
                width,
                height,
                ocr,
            } => {
                let image_id = page_id + 2;
                let mut content = b"q 600 0 0 900 0 0 cm /Im0 Do Q".to_vec();
                if *ocr {
                    content.extend_from_slice(b" BT 3 Tr /F1 12 Tf 50 800 Td (Starfall) Tj ET");
                }
                let mut image = format!(
                    "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
                     /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode \
                     /Length {} >>\nstream\n",
                    jpeg.len()
                )
                .into_bytes();
                image.extend_from_slice(jpeg);
                image.extend_from_slice(b"\nendstream");
                (
                    format!("<< /Font << /F1 3 0 R >> /XObject << /Im0 {image_id} 0 R >> >>"),
                    content,
                    Some(image),
                )
            }
            Page::Drawn(text) => (
                "<< /Font << /F1 3 0 R >> >>".to_owned(),
                format!(
                    "1 0 0 rg 100 500 200 200 re f BT /F1 36 Tf 0 g 100 300 Td ({}) Tj ET",
                    text.replace('\\', "\\\\")
                        .replace('(', "\\(")
                        .replace(')', "\\)")
                )
                .into_bytes(),
                None,
            ),
        };
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 900] \
                 /Resources {resources} /Contents {contents_id} 0 R >>"
            )
            .into_bytes(),
        );
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(&content);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
        if let Some(image) = image {
            objects.push(image);
        }
    }
    objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
    objects[1] = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    )
    .into_bytes();
    objects[2] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec();

    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for at in offsets {
        out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}
