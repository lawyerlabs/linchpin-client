//! Spike tests for linchpin-graph: dictated schema, provenance per
//! fact, abstention instead of invention. Fixtures are synthetic.

use linchpin_graph::{AbstentionReason, ExtractError, Extraction, FieldKind, FieldSpec, ProvenanceKind, Schema, SourceRef, TextUnit, extract};

fn unit(file: &str, page: usize, text: &str) -> TextUnit {
    TextUnit {
        text: text.to_owned(),
        source: SourceRef { file: file.to_owned(), page, bbox: None },
        provenance: ProvenanceKind::NativeText,
        confidence: None,
    }
}

fn receipt_schema() -> Schema {
    Schema {
        name: "receipt".to_owned(),
        fields: vec![
            FieldSpec { name: "Vendor".into(), kind: FieldKind::Text, required: true },
            FieldSpec { name: "Date".into(), kind: FieldKind::Date, required: true },
            FieldSpec { name: "Amount".into(), kind: FieldKind::Amount, required: true },
            FieldSpec { name: "Invoice".into(), kind: FieldKind::Identifier, required: false },
        ],
    }
}

#[test]
fn labelled_lines_yield_facts_with_provenance() {
    let units = vec![
        unit("receipt-1.txt", 0, "Vendor: Sample Store"),
        unit("receipt-1.txt", 0, "Date: 2026-12-19"),
        unit("receipt-1.txt", 0, "Amount: $42.50"),
        unit("receipt-1.txt", 0, "Invoice: INV-1042"),
    ];
    let out = extract(&receipt_schema(), &units).expect("extract");
    assert_eq!(out.facts.len(), 4);
    assert!(out.abstentions.is_empty());
    let amount = out.facts.iter().find(|f| f.field == "Amount").expect("Amount");
    assert_eq!(amount.source.file, "receipt-1.txt");
    assert_eq!(amount.provenance, ProvenanceKind::NativeText);
}

#[test]
fn missing_optional_field_is_abstention_not_invention() {
    let units = vec![
        unit("receipt-2.txt", 0, "Vendor: Sample Store"),
        unit("receipt-2.txt", 0, "Date: 2026-12-19"),
        unit("receipt-2.txt", 0, "Amount: $9.99"),
    ];
    let out = extract(&receipt_schema(), &units).expect("extract");
    assert_eq!(out.facts.len(), 3);
    assert_eq!(out.abstentions.len(), 1);
    assert_eq!(out.abstentions[0].field, "Invoice");
    assert_eq!(out.abstentions[0].reason, AbstentionReason::NotFound);
}

#[test]
fn missing_required_field_is_an_error() {
    let units = vec![unit("receipt-3.txt", 0, "Vendor: Sample Store")];
    let err = extract(&receipt_schema(), &units).expect_err("missing required");
    assert!(matches!(err, ExtractError::MissingRequired(_)), "got {err:?}");
}

#[test]
fn unparseable_amount_abstains_instead_of_guessing() {
    let schema = Schema { name: "amount-only".into(), fields: vec![FieldSpec { name: "Amount".into(), kind: FieldKind::Amount, required: false }] };
    let out = extract(&schema, &[unit("r.txt", 0, "Amount: free")]).expect("extract");
    assert!(out.facts.is_empty());
    assert_eq!(out.abstentions[0].reason, AbstentionReason::Unparseable);
}

#[test]
fn duplicate_schema_field_is_rejected() {
    let schema = Schema {
        name: "bad".into(),
        fields: vec![
            FieldSpec { name: "Amount".into(), kind: FieldKind::Amount, required: false },
            FieldSpec { name: "Amount".into(), kind: FieldKind::Amount, required: false },
        ],
    };
    assert!(matches!(extract(&schema, &[]), Err(ExtractError::DuplicateField(_))));
}

#[test]
fn spike_baseline_on_synthetic_corpus() {
    // 20 synthetic receipts, 2 shapes: labelled (extractable) and
    // unlabelled prose (must abstain, never invent). Measures the
    // deterministic baseline the local-model spike must beat.
    let mut units = Vec::new();
    for i in 0..20 {
        let file = format!("receipt-{i}.txt");
        if i % 2 == 0 {
            units.push(unit(&file, 0, &format!("Vendor: Store {i}")));
            units.push(unit(&file, 0, "Date: 2026-12-19"));
            units.push(unit(&file, 0, "$10.00"));
        } else {
            units.push(unit(&file, 0, &format!("Bought things at Store {i} for ten dollars")));
        }
    }
    let mut labelled_ok = 0;
    let mut prose_abstained = 0;
    for i in 0..20 {
        let file = format!("receipt-{i}.txt");
        let doc_units: Vec<TextUnit> = units.iter().filter(|u| u.source.file == file).cloned().collect();
        let schema = Schema { name: "vendor".into(), fields: vec![FieldSpec { name: "Vendor".into(), kind: FieldKind::Text, required: false }] };
        let out: Extraction = extract(&schema, &doc_units).expect("extract");
        if i % 2 == 0 {
            if out.facts.iter().any(|f| f.field == "Vendor") {
                labelled_ok += 1;
            }
        } else if out.facts.is_empty() && !out.abstentions.is_empty() {
            prose_abstained += 1;
        }
    }
    assert_eq!(labelled_ok, 10, "labelled receipts should all extract Vendor");
    assert_eq!(prose_abstained, 10, "prose receipts must abstain, not invent");
}
