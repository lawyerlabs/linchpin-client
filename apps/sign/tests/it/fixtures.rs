//! Synthetic PDFs generated in code. Original work (MIT OR Apache-2.0); no third-party content,
//! no client data. Every fixture is deterministic, so a digest identifies it.
//!
//! Each page carries asymmetric markers (red at the visible top-left, blue at the bottom-right) so
//! a test can tell rotation, crop and flips apart from pixel positions alone.
//!
//! Provenance: ported from `investigations/shared-ui/sign-pdf-preview/src/fixtures.rs`
//! in this repository. That file is original synthetic work; no third-party PDF samples are used.

/// A page described in user-space units.
#[derive(Clone, Debug)]
pub struct PageSpec {
    pub media: [f32; 4],
    pub crop: Option<[f32; 4]>,
    pub rotate: Option<i32>,
    pub user_unit: Option<f32>,
    pub content: Vec<u8>,
    /// Gray 8-bit image drawn over the whole visible box: width, height, samples.
    pub image: Option<(u32, u32, Vec<u8>)>,
}

impl PageSpec {
    /// Markers and a label inside `visible` (the crop box when there is one, else the media box).
    pub fn marked(media: [f32; 4], label: &str) -> Self {
        Self { media, crop: None, rotate: None, user_unit: None, content: markers(media, label), image: None }
    }

    pub fn rotated(mut self, degrees: i32) -> Self {
        self.rotate = Some(degrees);
        self
    }

    pub fn cropped(mut self, crop: [f32; 4], label: &str) -> Self {
        self.content = markers(crop, label);
        self.crop = Some(crop);
        self
    }

    pub fn with_user_unit(mut self, unit: f32) -> Self {
        self.user_unit = Some(unit);
        self
    }
}

pub const LETTER: [f32; 4] = [0.0, 0.0, 612.0, 792.0];
const A4_LANDSCAPE: [f32; 4] = [0.0, 0.0, 842.0, 595.0];
const A5: [f32; 4] = [0.0, 0.0, 420.0, 595.0];

fn markers(b: [f32; 4], label: &str) -> Vec<u8> {
    let (x0, y0, x1, y1) = (b[0], b[1], b[2], b[3]);
    let mut c = String::new();
    // Red marker: top-left of the visible box.
    c.push_str(&format!("0.8 0.1 0.1 rg {} {} 60 40 re f\n", x0 + 10.0, y1 - 50.0));
    // Blue marker: bottom-right of the visible box.
    c.push_str(&format!("0.1 0.2 0.8 rg {} {} 60 40 re f\n", x1 - 70.0, y0 + 10.0));
    // Border around visible area.
    c.push_str(&format!("0 G 2 w {} {} {} {} re S\n", x0 + 4.0, y0 + 4.0, (x1 - x0) - 8.0, (y1 - y0) - 8.0));
    // Label text in the centre.
    c.push_str(&format!("0 g BT /F1 28 Tf {} {} Td ({label}) Tj ET\n", x0 + 24.0, (y0 + y1) / 2.0));
    c.into_bytes()
}

fn num(v: f32) -> String {
    format!("{v}")
}

fn array(b: [f32; 4]) -> String {
    format!("[{} {} {} {}]", num(b[0]), num(b[1]), num(b[2]), num(b[3]))
}

/// Assemble a classic-xref PDF from page specs.
pub fn build(pages: &[PageSpec]) -> Vec<u8> {
    // Objects: 1=catalog, 2=pages, 3=font; then per page: [image xobj,] content stream, page dict.
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(Vec::new()); // placeholder; filled after we know kids
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());

    let mut kids = Vec::new();
    for spec in pages {
        let mut resources = String::from("/Font << /F1 3 0 R >>");
        let mut content = spec.content.clone();
        if let Some((w, h, samples)) = &spec.image {
            let visible = spec.crop.unwrap_or(spec.media);
            let header = format!(
                "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} \
                 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n",
                samples.len()
            );
            let mut data = header.into_bytes();
            data.extend_from_slice(samples);
            data.extend_from_slice(b"\nendstream");
            objects.push(data);
            let image_id = objects.len();
            resources.push_str(&format!(" /XObject << /Im0 {image_id} 0 R >>"));
            let draw = format!("q {} 0 0 {} {} {} cm /Im0 Do Q\n", visible[2] - visible[0], visible[3] - visible[1], visible[0], visible[1]);
            let mut full = draw.into_bytes();
            full.extend_from_slice(&content);
            content = full;
        }
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(&content);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
        let content_id = objects.len();

        let mut page =
            format!("<< /Type /Page /Parent 2 0 R /MediaBox {} /Resources << {resources} >> /Contents {content_id} 0 R", array(spec.media));
        if let Some(crop) = spec.crop {
            page.push_str(&format!(" /CropBox {}", array(crop)));
        }
        if let Some(r) = spec.rotate {
            page.push_str(&format!(" /Rotate {r}"));
        }
        if let Some(u) = spec.user_unit {
            page.push_str(&format!(" /UserUnit {}", num(u)));
        }
        page.push_str(" >>");
        objects.push(page.into_bytes());
        kids.push(format!("{} 0 R", objects.len()));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes();
    assemble(&objects, "")
}

fn assemble(objects: &[Vec<u8>], trailer_extra: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R {trailer_extra}>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

// --- fixture builders ----------------------------------------------------------------

/// `count` letter portrait pages labelled PAGE 1..N.
pub fn portrait(count: usize) -> Vec<u8> {
    build(&(1..=count).map(|n| PageSpec::marked(LETTER, &format!("PAGE {n}"))).collect::<Vec<_>>())
}

pub fn landscape() -> Vec<u8> {
    build(&[PageSpec::marked(A4_LANDSCAPE, "LANDSCAPE")])
}

/// Letter portrait, A4 landscape, A5 portrait, then a very tall narrow page.
pub fn mixed_sizes() -> Vec<u8> {
    build(&[
        PageSpec::marked(LETTER, "LETTER"),
        PageSpec::marked(A4_LANDSCAPE, "A4 LANDSCAPE"),
        PageSpec::marked(A5, "A5"),
        PageSpec::marked([0.0, 0.0, 300.0, 1200.0], "TALL"),
    ])
}

pub fn rotated(degrees: i32) -> Vec<u8> {
    build(&[PageSpec::marked(LETTER, &format!("ROTATE {degrees}")).rotated(degrees)])
}

/// Media box 612x792 with a 300x300 crop box that does not start at the origin.
pub fn cropped() -> Vec<u8> {
    build(&[PageSpec::marked(LETTER, "").cropped([100.0, 200.0, 400.0, 500.0], "CROP")])
}

/// 200x300 media box with `/UserUnit 2`: displayed 400x600 points.
pub fn user_unit() -> Vec<u8> {
    build(&[PageSpec::marked([0.0, 0.0, 200.0, 300.0], "UNIT 2").with_user_unit(2.0)])
}

/// Media box origin not at zero, rotated and cropped together.
pub fn rotated_cropped_offset() -> Vec<u8> {
    build(&[PageSpec::marked([-50.0, -50.0, 562.0, 742.0], "").cropped([0.0, 100.0, 300.0, 400.0], "BOTH").rotated(90)])
}

/// Deterministic gray "scan": paper noise with dark line bars. `w`×`h` samples on a letter page.
pub fn scan(pages: usize, w: u32, h: u32) -> Vec<u8> {
    let specs: Vec<PageSpec> = (0..pages)
        .map(|p| {
            let mut samples = Vec::with_capacity((w * h) as usize);
            let mut state = 0x9e37_79b9_u32 ^ p as u32;
            for y in 0..h {
                for x in 0..w {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = ((state >> 24) & 0x1f) as u8;
                    let bar = (y / 24) % 3 == 0 && (x / 7) % 5 != 0 && x > w / 10 && x < w - w / 10;
                    samples.push(if bar { 40 + noise } else { 215 + noise });
                }
            }
            PageSpec { image: Some((w, h, samples)), ..PageSpec::marked(LETTER, &format!("SCAN {}", p + 1)) }
        })
        .collect();
    build(&specs)
}

/// One page of `segments` stroked line segments (vector-heavy).
pub fn vector_heavy(segments: usize) -> Vec<u8> {
    let mut c = String::from("0.2 w 0 0 0 RG\n");
    let mut state = 12345_u32;
    let mut next = move || -> f32 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0
    };
    for _ in 0..segments {
        c.push_str(&format!("{:.1} {:.1} m {:.1} {:.1} l S\n", next() * 612.0, next() * 792.0, next() * 612.0, next() * 792.0,));
    }
    let mut spec = PageSpec::marked(LETTER, "VECTOR");
    spec.content.extend_from_slice(c.as_bytes());
    build(&[spec])
}

// --- inputs that must fail truthfully ------------------------------------------------

pub fn not_a_pdf() -> Vec<u8> {
    b"PK\x03\x04 this is not a PDF".to_vec()
}

pub fn truncated() -> Vec<u8> {
    let full = portrait(2);
    full[..full.len() / 3].to_vec()
}

pub fn no_pages() -> Vec<u8> {
    assemble(&[b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()], "")
}

/// Declares standard encryption it does not implement; the reader must not pretend to render it.
pub fn declares_encryption() -> Vec<u8> {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>".to_vec(),
        b"<< /Filter /Standard /V 1 /R 2 \
          /O (0123456789abcdef0123456789abcdef) \
          /U (0123456789abcdef0123456789abcdef) /P -4 >>"
            .to_vec(),
    ];
    assemble(
        &objects,
        "/Encrypt 4 0 R \
         /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>] ",
    )
}

/// A page whose media box has zero area.
pub fn zero_area_page() -> Vec<u8> {
    build(&[PageSpec::marked([0.0, 0.0, 0.0, 0.0], "ZERO")])
}
