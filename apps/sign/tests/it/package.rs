//! Cross-language service mapping: actual PDF page geometry, local review and the Go fixture.
use crate::fixtures::{self, LETTER, PageSpec};
use linchpin_sign::geometry::{DisplayRect, PageBox};
use linchpin_sign::package::{ServiceField, service_fields};
use linchpin_sign::preparation::{Error, FieldKind, Pdf, Preparation};
use linchpin_sign::preview::{engine::with_document, source::PdfSource};

#[test]
fn reviewed_fields_match_the_shared_service_contract() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = fixtures::build(&[
        PageSpec::marked(LETTER, "PAGE 1"),
        PageSpec::marked(LETTER, "PAGE 2").cropped([36.0, 36.0, 576.0, 756.0], "PAGE 2").rotated(90),
    ]);
    let source = PdfSource::new(bytes.clone());
    let pages = with_document(&source, |document| (0..document.page_count()).map(|index| document.geometry(index)).collect::<Result<Vec<_>, _>>())??;
    let mut preparation = Preparation::new(Pdf::from_bytes("synthetic.pdf".into(), bytes)?);
    let first = preparation.add_recipient("Hana")?;
    let second = preparation.add_recipient("Mina")?;
    let inputs = [
        (1, FieldKind::Signature, first, 10.0, 20.0, 30.0, 10.0),
        (2, FieldKind::Initials, second, 10.0, 20.0, 30.0, 10.0),
        (2, FieldKind::Date, second, 33.335, 50.0, 66.665, 10.0),
    ];
    for (page_number, kind, recipient, x, y, width, height) in inputs {
        let geometry = &pages[page_number as usize - 1];
        let page = PageBox::new(geometry.crop_box, geometry.rotation_degrees, f64::from(geometry.user_unit)).ok_or("geometry")?;
        let (w, h) = page.display_size();
        let rect = page.to_pdf(DisplayRect { x: w * x / 100.0, y: h * y / 100.0, w: w * width / 100.0, h: h * height / 100.0 });
        let field = preparation.add_field(page_number, kind)?;
        preparation.assign(field, recipient)?;
        preparation.set_placement(field, page, rect)?;
    }
    assert_eq!(service_fields(&preparation), Err(Error::NoReview));
    preparation.review()?;
    let actual = service_fields(&preparation)?;
    let expected: Vec<ServiceField> = serde_json::from_str(include_str!("../../../../linchpin/contracts/sign/native-placement-fields.json"))?;
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!((actual.recipient, actual.page, actual.kind.as_str()), (expected.recipient, expected.page, expected.kind.as_str()));
        for (a, b) in [(actual.x, expected.x), (actual.y, expected.y), (actual.width, expected.width), (actual.height, expected.height)] {
            assert!((a - b).abs() <= 0.01, "wire position must agree within the service tolerance");
        }
        assert!(actual.x + actual.width <= 100.0 && actual.y + actual.height <= 100.0, "rounding must preserve page containment");
    }
    preparation.set_message("changed".into());
    assert_eq!(service_fields(&preparation), Err(Error::NoReview));
    Ok(())
}
