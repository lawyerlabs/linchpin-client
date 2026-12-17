//! Review and reopen preserve placements on actual supported PDF geometries.
use crate::fixtures;
use linchpin_sign::geometry::{DisplayRect, PageBox};
use linchpin_sign::preparation::{FieldKind, Pdf, Preparation};
use linchpin_sign::preview::{engine::with_document, source::PdfSource};

#[test]
fn all_supported_preview_geometries_survive_draft_reopen_and_review() -> Result<(), Box<dyn std::error::Error>> {
    use linchpin_sign::geometry::same_position;
    let cases = [
        fixtures::portrait(2),
        fixtures::landscape(),
        fixtures::mixed_sizes(),
        fixtures::rotated(90),
        fixtures::rotated(180),
        fixtures::rotated(270),
        fixtures::cropped(),
        fixtures::user_unit(),
        fixtures::rotated_cropped_offset(),
        fixtures::scan(2, 32, 32),
        fixtures::vector_heavy(200),
        fixtures::zero_area_page(),
    ];
    let root = crate::temp_dir("placement-all-geometries");
    for (case, bytes) in cases.into_iter().enumerate() {
        let source = PdfSource::new(bytes.clone());
        let geometry =
            with_document(&source, |document| (0..document.page_count()).map(|index| document.geometry(index)).collect::<Result<Vec<_>, _>>())??;
        let mut preparation = Preparation::new(Pdf::from_bytes(format!("case-{case}.pdf"), bytes.clone())?);
        let recipient = preparation.add_recipient("Synthetic signer")?;
        let mut pages = Vec::new();
        for metadata in geometry {
            let page = PageBox::new(metadata.crop_box, metadata.rotation_degrees, f64::from(metadata.user_unit)).ok_or("page")?;
            let (width, height) = page.display_size();
            let field = preparation.add_field(u32::try_from(metadata.index + 1)?, FieldKind::Signature)?;
            preparation.assign(field, recipient)?;
            preparation.set_placement(field, page, page.to_pdf(DisplayRect { x: width * 0.1, y: height * 0.2, w: width * 0.3, h: height * 0.1 }))?;
            pages.push(page);
        }
        let reviewed = preparation.review()?.fields.clone();
        let path = root.join(format!("case-{case}.json"));
        preparation.save(&path)?;
        let mut reopened = Preparation::reopen(Pdf::from_bytes(format!("case-{case}.pdf"), bytes)?, &path)?;
        assert!(reopened.review_snapshot().is_none());
        for (index, page) in pages.iter().enumerate() {
            reopened.set_page_geometry(u32::try_from(index + 1)?, *page)?;
        }
        assert_eq!(reopened.review()?.fields, reviewed, "saved placements and assignments survive reopen");
        for (field, page) in reviewed.iter().zip(pages) {
            assert!(
                same_position(page.to_percent(preparation.field_rect(field.id)?), page.to_percent(reopened.field_rect(field.id)?)),
                "reopened visual position remains within service tolerance"
            );
        }
    }
    std::fs::remove_dir_all(root)?;
    Ok(())
}
