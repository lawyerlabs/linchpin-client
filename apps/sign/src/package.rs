//! Provider-neutral signing-service field mapping, bound to the current local review.
use crate::preparation::{Error, FieldKind, Preparation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceField {
    pub recipient: usize,
    #[serde(rename = "type")]
    pub kind: String,
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Coordinates are percent of the displayed crop box, top-left origin, on a 1-based page.
/// Round edges before deriving extents so a field touching the page edge stays inside it.
/// The Go adapter formats the provider payload at the same two-decimal precision.
pub fn service_fields(preparation: &Preparation) -> Result<Vec<ServiceField>, Error> {
    let review = preparation.review_snapshot().ok_or(Error::NoReview)?;
    review
        .fields
        .iter()
        .map(|field| {
            let recipient = field
                .recipient
                .and_then(|id| review.recipients.iter().position(|recipient| recipient.id == id))
                .ok_or(Error::UnassignedField(field.id))?;
            let page = preparation.page_geometry(field.page)?;
            let percent = page.to_percent(preparation.field_rect(field.id)?);
            let rounded = |value: f64| (value.clamp(0.0, 100.0) * 100.0).round() / 100.0;
            let x = rounded(percent.x);
            let y = rounded(percent.y);
            let width = ((rounded(percent.x + percent.w) - x) * 100.0).round() / 100.0;
            let height = ((rounded(percent.y + percent.h) - y) * 100.0).round() / 100.0;
            if width <= 0.0 || height <= 0.0 {
                return Err(Error::Format(format!("Field {} is too small at signing-service precision. Increase its size.", field.id)));
            }
            Ok(ServiceField {
                recipient,
                kind: match field.kind {
                    FieldKind::Signature => "signature",
                    FieldKind::Initials => "initials",
                    FieldKind::Date => "date",
                }
                .into(),
                page: field.page,
                x,
                y,
                width,
                height,
            })
        })
        .collect()
}
