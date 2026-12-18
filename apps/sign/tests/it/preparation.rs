//! #164 draft version 3, recipient contact email, and field placement on the preparation model.
//! Synthetic PDF bytes and temp paths only; no network, no service, no UI.

use crate::{synthetic_pdf, temp_file};
use linchpin_sign::geometry::{PageBox, PdfRect};
use linchpin_sign::preparation::{Error, FieldKind, Placement, Preparation};
use std::fs;

/// A letter-size crop box, origin at (0, 0), one user unit per point.
fn letter(rotation: u16) -> PageBox {
    PageBox::new([0.0, 0.0, 612.0, 792.0], rotation, 1.0).expect("letter page box")
}

/// Places `field` on a letter-size unrotated page, where a 30x15 point field fits.
pub(crate) fn place_valid(prep: &mut Preparation, field: u32) {
    let rect = PdfRect { x0: 72.0, y0: 700.0, x1: 102.0, y1: 715.0 };
    prep.set_placement(field, letter(0), rect).expect("valid placement accepted");
}

/// Builds an assigned single-field draft, saved to `path` in the current draft version.
fn assigned_draft(tag: &str, path: &std::path::Path) -> Preparation {
    let mut prep = Preparation::new(synthetic_pdf(tag));
    let who = prep.add_recipient("Hana").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    assert!(prep.save(path).is_ok());
    prep
}

#[test]
fn legacy_draft_without_version_loads_fields_as_not_placed() {
    let path = temp_file("v1-legacy.json");
    assigned_draft("legacy", &path);

    // Strip this build's v3 marks: the version and the placement, leaving a legacy draft.
    let mut v1: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read draft")).expect("saved draft is JSON");
    assert_eq!(v1["version"], serde_json::json!(3));
    v1.as_object_mut().expect("draft object").remove("version");
    v1["fields"][0].as_object_mut().expect("field object").remove("placement");
    fs::write(&path, serde_json::to_vec(&v1).expect("json")).expect("write legacy draft");

    let reopened = Preparation::reopen(synthetic_pdf("legacy"), &path).expect("legacy draft reopens");
    assert_eq!(reopened.fields()[0].placement, None);
    assert_eq!(reopened.fields()[0].recipient, Some(1));
    // A legacy draft still refuses a mismatched PDF.
    assert_eq!(Preparation::reopen(synthetic_pdf("other"), &path).map(|_| ()), Err(Error::DigestMismatch));
    // Saving the reopened legacy draft upgrades it to the stated version 3.
    assert!(reopened.save(&path).is_ok());
    let upgraded: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read draft")).expect("upgraded draft is JSON");
    assert_eq!(upgraded["version"], serde_json::json!(3));
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn newer_draft_is_never_overwritten_removed_or_reopened() {
    let path = temp_file("newer-guard.json");
    let prep = assigned_draft("guard", &path);
    let bytes = fs::read(&path).expect("read draft");

    for version in [4u64, 9_007_199_254_740_999] {
        let mut newer: serde_json::Value = serde_json::from_slice(&bytes).expect("saved draft is JSON");
        newer["version"] = serde_json::json!(version);
        fs::write(&path, serde_json::to_vec(&newer).expect("json")).expect("write newer draft");
        let refused = Err(Error::UnsupportedVersion(version));

        assert_eq!(Preparation::reopen(synthetic_pdf("guard"), &path).map(|_| ()), refused);
        assert_eq!(prep.save(&path), refused, "save must not overwrite a newer draft");
        assert_eq!(Preparation::discard(&path), refused, "discard must not remove a newer draft");
        // The file is untouched: it still states the newer version.
        let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read draft")).expect("draft is JSON");
        assert_eq!(after["version"], serde_json::json!(version));
    }
    fs::remove_file(&path).expect("clean up newer draft");
}

#[test]
fn autosave_refuses_to_replace_a_newer_draft_and_reports_it() {
    let path = temp_file("newer-autosave.json");
    fs::write(&path, br#"{"version":4}"#).expect("write newer draft");
    let mut prep = Preparation::new(synthetic_pdf("newer-auto")).with_autosave(path.clone());

    // The first edit tries to autosave and must leave the newer draft untouched.
    prep.set_message("edit".to_owned());
    assert!(matches!(prep.autosave_error(), Some(Error::UnsupportedVersion(4))));
    assert_eq!(prep.retry_autosave().map(|_| ()), Err(Error::UnsupportedVersion(4)));
    assert!(matches!(prep.autosave_error(), Some(Error::UnsupportedVersion(4))));
    assert_eq!(fs::read(&path).expect("read draft"), br#"{"version":4}"#.to_vec());
    assert_eq!(Preparation::discard(&path), Err(Error::UnsupportedVersion(4)));
    assert!(path.exists(), "a newer draft must survive every path this app has");

    fs::remove_file(&path).expect("clean up newer draft");
}

#[test]
fn placement_round_trips_through_save_and_reopen() {
    let path = temp_file("placement-roundtrip.json");
    let mut prep = assigned_draft("roundtrip", &path);
    let field = prep.fields()[0].id;

    // On a 90-degree page the stored rectangle stays unrotated and crop-relative.
    let rect = PdfRect { x0: 50.0, y0: 100.0, x1: 90.0, y1: 200.0 };
    assert!(prep.set_placement(field, letter(90), rect).is_ok());
    let placed = prep.fields()[0].placement.clone().expect("field is placed");
    assert_eq!(placed, Placement { x0: 50.0, y0: 100.0, x1: 90.0, y1: 200.0, user_unit: 1.0 });
    assert!(prep.save(&path).is_ok());

    let mut reopened = Preparation::reopen(synthetic_pdf("roundtrip"), &path).expect("reopen");
    assert_eq!(reopened.fields()[0].placement, Some(placed));
    // A reopened draft has no review, but the placed draft can be reviewed again.
    assert!(reopened.review_snapshot().is_none());
    assert_eq!(reopened.review().map(|_| ()), Err(Error::PageGeometryUnavailable(1)));
    reopened.set_page_geometry(1, letter(90)).expect("derived page metadata");
    assert!(reopened.review().is_ok());
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn set_placement_refuses_small_out_of_bounds_and_malformed_rects() {
    let mut prep = Preparation::new(synthetic_pdf("placement-refuse"));
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");

    // 30x13 and 13x30 user-space rectangles swap displayed sizes under 90-degree rotation.
    let flat = PdfRect { x0: 0.0, y0: 0.0, x1: 30.0, y1: 13.0 };
    assert!(prep.set_placement(field, letter(0), flat).is_ok(), "displays 30x13");
    assert_eq!(prep.set_placement(field, letter(90), flat), Err(Error::PlacementTooSmall(field)), "displays 13x30");
    let narrow = PdfRect { x0: 0.0, y0: 0.0, x1: 13.0, y1: 30.0 };
    assert_eq!(prep.set_placement(field, letter(0), narrow), Err(Error::PlacementTooSmall(field)), "displays 13x30");
    assert!(prep.set_placement(field, letter(90), narrow).is_ok(), "displays 30x13");

    // Outside the crop box, on either axis or in either direction.
    let beyond = PdfRect { x0: 600.0, y0: 0.0, x1: 620.0, y1: 30.0 };
    assert_eq!(prep.set_placement(field, letter(0), beyond), Err(Error::PlacementOutsidePage(field)));
    let negative = PdfRect { x0: -10.0, y0: 0.0, x1: 30.0, y1: 30.0 };
    assert_eq!(prep.set_placement(field, letter(0), negative), Err(Error::PlacementOutsidePage(field)));

    // Malformed input is refused before any placement is stored.
    let infinite = PdfRect { x0: 0.0, y0: 0.0, x1: f64::INFINITY, y1: 30.0 };
    assert!(matches!(prep.set_placement(field, letter(0), infinite), Err(Error::Format(_))));
    let inverted = PdfRect { x0: 30.0, y0: 0.0, x1: 10.0, y1: 30.0 };
    assert!(matches!(prep.set_placement(field, letter(0), inverted), Err(Error::Format(_))));
    assert_eq!(prep.set_placement(99, letter(0), flat), Err(Error::UnknownField(99)));
    assert_eq!(prep.clear_placement(99), Err(Error::UnknownField(99)));
    // The refusals above left the last valid placement in place.
    assert!(prep.fields()[0].placement.is_some());
}

#[test]
fn placement_edits_invalidate_review_and_autosave_like_other_edits() {
    let path = temp_file("placement-edits.json");
    let _ = fs::remove_file(&path);
    let mut prep = Preparation::new(synthetic_pdf("placement-edits")).with_autosave(path.clone());
    let who = prep.add_recipient("Ivy").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());

    // Assigned but not placed: review refuses and names the field.
    assert_eq!(prep.review().map(|_| ()), Err(Error::UnplacedField(field)));

    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    assert!(prep.review_snapshot().is_some());
    assert!(prep.autosave_error().is_none());

    // Removing the placement is an edit: the review goes stale and the autosave records it.
    assert!(prep.clear_placement(field).is_ok());
    assert!(prep.review_snapshot().is_none());
    assert_eq!(prep.review().map(|_| ()), Err(Error::UnplacedField(field)));
    let reopened = Preparation::reopen(synthetic_pdf("placement-edits"), &path).expect("autosaved draft");
    assert_eq!(reopened.fields()[0].placement, None);

    // A moved placement also invalidates a fresh review.
    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    let moved = PdfRect { x0: 72.0, y0: 650.0, x1: 102.0, y1: 665.0 };
    assert!(prep.set_placement(field, letter(0), moved).is_ok());
    assert!(prep.review_snapshot().is_none());
    assert!(prep.review().is_ok());

    // Clearing an already unplaced field is not an edit: nothing is autosaved again.
    assert!(prep.clear_placement(field).is_ok());
    let before = fs::read(&path).expect("read draft");
    assert!(prep.clear_placement(field).is_ok());
    assert_eq!(fs::read(&path).expect("read draft"), before);
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn corrupted_or_missing_drafts_do_not_block_save_and_discard() {
    // Bytes that are not a draft of any version are not protected: this app may replace them.
    let path = temp_file("not-json.json");
    fs::write(&path, b"not json at all").expect("write corrupt draft");
    let mut prep = Preparation::new(synthetic_pdf("corrupt"));
    let who = prep.add_recipient("Joss").expect("recipient added");
    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    assert!(prep.save(&path).is_ok());
    assert!(Preparation::reopen(synthetic_pdf("corrupt"), &path).is_ok());
    assert!(Preparation::discard(&path).is_ok());
    // Discarding a missing draft still reports the missing file.
    assert!(matches!(Preparation::discard(&path), Err(Error::Io(_))));
}

#[test]
fn legacy_versions_do_not_trust_carried_placement() {
    let path = temp_file("legacy-carried-placement.json");
    let mut prep = assigned_draft("legacy-carried", &path);
    let field = prep.fields()[0].id;
    place_valid(&mut prep, field);
    prep.save(&path).expect("save placed draft");
    let record: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("draft")).expect("json");
    for version in [None, Some(1)] {
        let mut legacy = record.clone();
        if let Some(version) = version {
            legacy["version"] = serde_json::json!(version);
        } else {
            legacy.as_object_mut().expect("object").remove("version");
        }
        fs::write(&path, serde_json::to_vec(&legacy).expect("json")).expect("write legacy");
        let mut reopened = Preparation::reopen(synthetic_pdf("legacy-carried"), &path).expect("legacy opens");
        assert!(reopened.fields()[0].placement.is_none());
        assert_eq!(reopened.review().map(|_| ()), Err(Error::UnplacedField(field)));
    }
    Preparation::discard(&path).expect("discard legacy draft");
}

#[test]
fn reopened_placement_is_checked_against_loaded_page_and_delete_invalidates_review() {
    let path = temp_file("placement-revalidation.json");
    let mut prep = assigned_draft("revalidation", &path);
    let field = prep.fields()[0].id;
    place_valid(&mut prep, field);
    prep.save(&path).expect("placed draft");
    let mut reopened = Preparation::reopen(synthetic_pdf("revalidation"), &path).expect("reopen");
    assert_eq!(reopened.review().map(|_| ()), Err(Error::PageGeometryUnavailable(1)));
    reopened.set_page_geometry(1, PageBox::new([0.0, 0.0, 100.0, 100.0], 0, 1.0).expect("small page")).expect("metadata");
    assert_eq!(reopened.review().map(|_| ()), Err(Error::PlacementOutsidePage(field)));
    reopened.set_page_geometry(1, letter(0)).expect("actual page");
    reopened.review().expect("verified review");
    reopened.remove_field(field).expect("delete");
    assert!(reopened.review_snapshot().is_none());
    assert!(reopened.fields().is_empty());
    assert_eq!(reopened.review().map(|_| ()), Err(Error::NoFields));
    Preparation::discard(&path).expect("discard");
}

#[test]
fn v2_draft_keeps_placements_and_defaults_missing_email() {
    let path = temp_file("v2-migration.json");
    let mut prep = assigned_draft("v2-migration", &path);
    let field = prep.fields()[0].id;
    place_valid(&mut prep, field);
    assert!(prep.set_recipient_email(1, "hana@example.com").is_ok());
    assert!(prep.save(&path).is_ok());

    // Rewrite the saved v3 draft as a v2 draft from before the email field existed.
    let mut v2: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read draft")).expect("saved draft is JSON");
    assert_eq!(v2["version"], serde_json::json!(3));
    v2["version"] = serde_json::json!(2);
    v2["recipients"][0].as_object_mut().expect("recipient object").remove("email");
    fs::write(&path, serde_json::to_vec(&v2).expect("json")).expect("write v2 draft");

    // A v2 draft keeps its placements and defaults the missing email to empty.
    let mut reopened = Preparation::reopen(synthetic_pdf("v2-migration"), &path).expect("v2 draft reopens");
    assert!(reopened.fields()[0].placement.is_some());
    assert_eq!(reopened.recipients()[0].email, "");
    assert!(reopened.review_snapshot().is_none());
    reopened.set_page_geometry(1, letter(0)).expect("derived page metadata");
    assert!(reopened.review().is_ok());

    // Saving the reopened v2 draft upgrades it to this build's version 3, email still empty.
    assert!(reopened.save(&path).is_ok());
    let upgraded: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read draft")).expect("upgraded draft is JSON");
    assert_eq!(upgraded["version"], serde_json::json!(3));
    assert_eq!(upgraded["recipients"][0]["email"], serde_json::json!(""));
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn recipient_email_saves_reopens_and_invalidates_review_like_other_edits() {
    let path = temp_file("recipient-email.json");
    let _ = fs::remove_file(&path);
    let mut prep = Preparation::new(synthetic_pdf("email")).with_autosave(path.clone());
    let who = prep.add_recipient("Hana").expect("recipient added");
    // add_recipient is unchanged: a new recipient starts with no email.
    assert_eq!(prep.recipients()[0].email, "");

    let field = prep.add_field(1, FieldKind::Signature).expect("field added");
    assert!(prep.assign(field, who).is_ok());
    place_valid(&mut prep, field);
    assert!(prep.review().is_ok());
    assert!(prep.review_snapshot().is_some());

    // Input is trimmed; the edit clears the review and autosaves like every other edit.
    assert!(prep.set_recipient_email(who, "  hana@example.com  ").is_ok());
    assert_eq!(prep.recipients()[0].email, "hana@example.com");
    assert!(prep.review_snapshot().is_none());
    assert!(prep.autosave_error().is_none());
    assert!(prep.review().is_ok());

    // The email round-trips through the autosaved draft.
    let reopened = Preparation::reopen(synthetic_pdf("email"), &path).expect("autosaved draft");
    assert_eq!(reopened.recipients()[0].email, "hana@example.com");
    assert!(Preparation::discard(&path).is_ok());
}

#[test]
fn set_recipient_email_refuses_control_characters_excess_length_and_unknown_ids() {
    let mut prep = Preparation::new(synthetic_pdf("email-refuse"));
    let who = prep.add_recipient("Hana").expect("recipient added");
    assert_eq!(prep.set_recipient_email(99, "hana@example.com"), Err(Error::UnknownRecipient(99)));

    // The limit is 254 bytes, checked after trimming; anything longer is refused.
    let edge = "a".repeat(254);
    assert!(prep.set_recipient_email(who, &edge).is_ok());
    assert_eq!(prep.set_recipient_email(who, &format!("{edge}a")), Err(Error::InvalidEmail));

    // Control characters are refused wherever they sit inside the address.
    for bad in ["h\u{0}ana@example.com", "hana@example.com\u{7f}x", "h\u{1b}ana@example.com", "hana@example.com\n"] {
        assert_eq!(prep.set_recipient_email(who, bad), Err(Error::InvalidEmail));
    }

    // The refusals above left the last accepted email in place.
    assert_eq!(prep.recipients()[0].email, edge);
    // An empty email stays allowed for local preparation; sending checks it later.
    assert!(prep.set_recipient_email(who, "   ").is_ok());
    assert_eq!(prep.recipients()[0].email, "");
}

#[test]
fn reopened_contact_rejects_invalid_stored_input_without_rewriting_it() {
    let path = temp_file("email-load-invalid.json");
    assigned_draft("email-load-invalid", &path);
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("draft")).expect("JSON");
    for email in ["hana@example.test\n".to_owned(), "a".repeat(255)] {
        let mut record = original.clone();
        record["recipients"][0]["email"] = serde_json::json!(email);
        let bytes = serde_json::to_vec(&record).expect("JSON");
        fs::write(&path, &bytes).expect("write hostile local draft");
        assert_eq!(Preparation::reopen(synthetic_pdf("email-load-invalid"), &path).map(|_| ()), Err(Error::InvalidEmail));
        assert_eq!(fs::read(&path).expect("draft remains"), bytes);
    }
    fs::remove_file(path).expect("cleanup");
}
