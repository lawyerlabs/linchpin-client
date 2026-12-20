//! Step 4 acceptance: deterministic entity resolution.
//! All data is synthetic.

use linchpin_graph::email::ingest_eml;
use linchpin_graph::resolve::{ContactCard, ambiguous_names, apply_contacts};
use linchpin_graph::{Added, Graph, Id, Locator, Mention, Provenance, Source, SourceKind};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/it/fixtures/thread/{name}", env!("CARGO_MANIFEST_DIR"))).expect(name)
}

fn ingest_thread() -> (Graph, Vec<Id>) {
    let mut g = Graph::new();
    let ids: Vec<Id> = ["1-root.eml", "2-reply.eml", "3-reply-to-reply.eml"]
        .iter()
        .map(|name| ingest_eml(&mut g, &format!("thread/{name}"), &fixture(name)).unwrap())
        .collect();
    (g, ids)
}

fn party_by_name<'g>(g: &'g Graph, name: &str) -> &'g linchpin_graph::Entity {
    g.entities().values().find(|e| e.name == name).expect(name)
}

fn mention(source: &Id, text: &str) -> Mention {
    Mention {
        source: source.clone(),
        locator: Locator::Header { name: "From".to_owned() },
        text: text.to_owned(),
        provenance: Provenance::Header,
        confidence: None,
    }
}

#[test]
fn same_address_merges_via_email_fixtures() {
    let (g, _) = ingest_thread();
    let alice = party_by_name(&g, "alice@example.com");
    assert!(alice.mentions.len() >= 2);
    assert_eq!(g.entities().values().filter(|e| e.type_name == "party" && e.name == "alice@example.com").count(), 1);
}

#[test]
fn same_display_name_on_two_addresses_stays_two_entities_and_is_ambiguous() {
    let mut g = Graph::new();
    let src = g.add_source(Source::new(SourceKind::Contact, "contacts.vcf", "hash-c")).unwrap();
    let first = match g.add_entity("party", "jsmith1@example.com", vec![mention(&src, "J. Smith")]).unwrap() {
        Added::Recorded(id) => id,
        Added::Held(_) => panic!("held"),
    };
    let second = match g.add_entity("party", "jsmith2@example.com", vec![mention(&src, "J. Smith")]).unwrap() {
        Added::Recorded(id) => id,
        Added::Held(_) => panic!("held"),
    };
    assert_ne!(first, second);
    g.add_alias(&first, "J. Smith").unwrap();
    g.add_alias(&second, " j. smith ").unwrap();
    assert_eq!(g.entities().len(), 2);

    let ambiguous = ambiguous_names(&g);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].0, "j. smith");
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(ambiguous[0].1, expected);
}

#[test]
fn contact_card_adds_alias_and_mention_to_matching_entity_only() {
    let (mut g, ids) = ingest_thread();
    let before_alice_mentions = party_by_name(&g, "alice@example.com").mentions.len();
    let before_bob_mentions = party_by_name(&g, "bob@example.org").mentions.len();
    let card = ContactCard {
        name: "Alicia Example".to_owned(),
        addresses: vec!["Alice@Example.com".to_owned()],
        mention: mention(&ids[0], "Alicia Example <alice@example.com>"),
    };
    apply_contacts(&mut g, &[card]).unwrap();

    let alice = party_by_name(&g, "alice@example.com");
    assert!(alice.aliases.contains(&"Alicia Example".to_owned()), "aliases: {:?}", alice.aliases);
    assert_eq!(alice.mentions.len(), before_alice_mentions + 1);
    assert!(alice.mentions.last().is_some_and(|m| m.text == "Alicia Example <alice@example.com>"));
    // Bob and Carol are untouched.
    assert_eq!(party_by_name(&g, "bob@example.org").mentions.len(), before_bob_mentions);
    assert!(!party_by_name(&g, "bob@example.org").aliases.contains(&"Alicia Example".to_owned()));
    assert_eq!(g.entities().values().filter(|e| e.type_name == "party").count(), 3);
}

#[test]
fn apply_contacts_rejects_bad_mentions_without_mutation() {
    let (mut g, ids) = ingest_thread();
    let before = g.to_json().unwrap();
    let bad = ContactCard {
        name: "Evil".to_owned(),
        addresses: vec!["alice@example.com".to_owned()],
        mention: Mention {
            source: Id("src_missing".to_owned()),
            locator: Locator::Header { name: "From".to_owned() },
            text: "x".to_owned(),
            provenance: Provenance::Header,
            confidence: None,
        },
    };
    assert!(apply_contacts(&mut g, &[bad]).is_err());
    assert_eq!(g.to_json().unwrap(), before, "no mutation on validation failure");
    let bad_conf = Mention {
        source: ids[0].clone(),
        locator: Locator::Header { name: "From".to_owned() },
        text: "x".to_owned(),
        provenance: Provenance::Header,
        confidence: Some(1.5),
    };
    let card = ContactCard { name: "Evil".to_owned(), addresses: vec!["alice@example.com".to_owned()], mention: bad_conf };
    assert!(apply_contacts(&mut g, &[card]).is_err());
    assert_eq!(g.to_json().unwrap(), before);
}
