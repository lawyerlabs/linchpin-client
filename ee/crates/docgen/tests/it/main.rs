use linchpin_docgen::{DocgenError, GenerationRequest, Provenance, MAX_FACTS_BYTES, MAX_TEMPLATE_ID_CHARS};

fn valid_request() -> GenerationRequest {
    GenerationRequest {
        request_id: "req-1".to_string(),
        matter_ref: "matter-1".to_string(),
        template_id: "tpl-1".to_string(),
        facts: serde_json::json!({"party": "Acme"}),
        requested_by: "user-1".to_string(),
    }
}

#[test]
fn valid_request_passes_and_round_trips_through_serde_json() {
    let request = valid_request();
    assert_eq!(request.validate(), Ok(()));
    let serialized = serde_json::to_string(&request).expect("serialize");
    let decoded: GenerationRequest = serde_json::from_str(&serialized).expect("deserialize");
    assert_eq!(decoded, request);
}

#[test]
fn oversized_facts_are_rejected() {
    let mut request = valid_request();
    request.facts = serde_json::json!({"blob": "x".repeat(MAX_FACTS_BYTES)});
    assert!(serde_json::to_string(&request.facts).unwrap().len() > MAX_FACTS_BYTES);
    assert_eq!(request.validate(), Err(DocgenError::FactsTooLarge));
}

#[test]
fn template_id_over_limit_is_rejected() {
    let mut request = valid_request();
    request.template_id = "t".repeat(MAX_TEMPLATE_ID_CHARS + 1);
    assert_eq!(request.validate(), Err(DocgenError::TemplateIdTooLong));
}

#[test]
fn empty_matter_ref_is_rejected() {
    let mut request = valid_request();
    request.matter_ref = "   ".to_string();
    assert_eq!(request.validate(), Err(DocgenError::EmptyMatterRef));
}

#[test]
fn provenance_round_trips() {
    let provenance = Provenance { source: "legalx".to_string(), verified: false };
    let serialized = serde_json::to_string(&provenance).unwrap();
    assert_eq!(serde_json::from_str::<Provenance>(&serialized).unwrap(), provenance);
}
