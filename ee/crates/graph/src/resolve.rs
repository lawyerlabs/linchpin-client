//! Deterministic entity resolution.
//!
//! Parties are merged by lowercase email address at ingest time. Contact
//! cards may add a display name (alias) and supporting mention to the
//! party entity for each listed address, but never merge two different
//! addresses into one entity. Name variants shared by different addresses
//! are reported for review instead of being merged.

use std::collections::BTreeMap;

use crate::{Graph, GraphError, Id, Mention};

/// A contact card: a display name for one or more email addresses, with
/// the mention that supports it.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactCard {
    pub name: String,
    pub addresses: Vec<String>,
    pub mention: Mention,
}

/// Apply contact cards to party entities keyed by lowercase address.
/// For each card, each party whose name equals one of the card's
/// addresses (lowercased) gains the card name as an alias and the card
/// mention. Different addresses stay different entities.
pub fn apply_contacts(graph: &mut Graph, cards: &[ContactCard]) -> Result<(), GraphError> {
    // Validate every card before mutating anything, so a bad mention
    // cannot leave aliases/mentions half-applied.
    for card in cards {
        graph.validate_mentions(std::slice::from_ref(&card.mention))?;
    }
    for card in cards {
        let mut matched: Vec<Id> = Vec::new();
        for address in &card.addresses {
            let key = address.trim().to_lowercase();
            if key.is_empty() {
                continue;
            }
            for entity in graph.entities.values() {
                if entity.type_name == "party" && entity.name == key && !matched.contains(&entity.id) {
                    matched.push(entity.id.clone());
                }
            }
        }
        for id in matched {
            graph.add_alias(&id, &card.name)?;
            if let Some(entity) = graph.entities.get_mut(&id) {
                entity.mentions.push(card.mention.clone());
            }
        }
    }
    Ok(())
}

/// Party aliases (case-insensitive, trimmed) shared by two or more
/// different party entities, sorted by alias. These are listed for
/// review, never merged.
pub fn ambiguous_names(graph: &Graph) -> Vec<(String, Vec<Id>)> {
    let mut by_alias: BTreeMap<String, Vec<Id>> = BTreeMap::new();
    for entity in graph.entities.values() {
        if entity.type_name != "party" {
            continue;
        }
        for alias in &entity.aliases {
            let key = alias.trim().to_lowercase();
            if key.is_empty() {
                continue;
            }
            let ids = by_alias.entry(key).or_default();
            if !ids.contains(&entity.id) {
                ids.push(entity.id.clone());
            }
        }
    }
    let mut out: Vec<(String, Vec<Id>)> = by_alias
        .into_iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(alias, mut ids)| {
            ids.sort();
            (alias, ids)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
