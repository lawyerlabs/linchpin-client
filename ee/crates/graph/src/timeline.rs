//! Timeline view: one entry per event, sorted by resolved day, and a
//! Markdown rendering with held-for-review and ambiguous-name sections.

use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

use crate::resolve::ambiguous_names;
use crate::{Graph, Id, When};

/// One timeline entry: a resolved event with participant names and the
/// source paths backing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    pub day: NaiveDate,
    pub when: When,
    pub label: String,
    /// Entity names of the event's participants.
    pub participants: Vec<String>,
    /// Source paths from the event's mentions, deduplicated and sorted.
    pub sources: Vec<String>,
    pub event: Id,
}

fn sort_time(entry: &TimelineEntry) -> NaiveDateTime {
    match &entry.when {
        When::Exact { at } => at.naive_local(),
        _ => entry.day.and_time(NaiveTime::from_hms_opt(23, 59, 59).unwrap_or_default()),
    }
}

/// Every event in the graph, resolved to a day and sorted by day, then
/// exact time (end of day for non-exact), then label, then event id.
pub fn timeline(graph: &Graph) -> Vec<TimelineEntry> {
    let mut entries: Vec<TimelineEntry> = graph
        .events
        .values()
        .filter_map(|event| {
            let day = graph.resolve(&event.when)?;
            let participants = event.participants.iter().filter_map(|id| graph.entities.get(id).map(|e| e.name.clone())).collect();
            let sources: Vec<String> = event
                .mentions
                .iter()
                .filter_map(|m| graph.sources.get(&m.source).map(|s| s.path.clone()))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            Some(TimelineEntry { day, when: event.when.clone(), label: event.label.clone(), participants, sources, event: event.id.clone() })
        })
        .collect();
    entries.sort_by(|a, b| {
        a.day.cmp(&b.day).then_with(|| sort_time(a).cmp(&sort_time(b))).then_with(|| a.label.cmp(&b.label)).then_with(|| a.event.cmp(&b.event))
    });
    entries
}

/// Markdown timeline: entries, then held abstentions, then ambiguous
/// party names awaiting review.
pub fn to_markdown(graph: &Graph) -> String {
    let mut out = String::from("# Matter timeline\n");
    for entry in timeline(graph) {
        let mut line = format!("- **{}** {}", entry.day, entry.label);
        if !entry.participants.is_empty() {
            line.push_str(&format!(" \u{2014} {}", entry.participants.join(", ")));
        }
        if !entry.sources.is_empty() {
            line.push_str(&format!(" \u{2014} {}", entry.sources.join(", ")));
        }
        out.push('\n');
        out.push_str(&line);
    }
    out.push_str("\n\n## Held for review\n");
    for abstention in &graph.abstentions {
        out.push_str(&format!("\n- {}: {}", abstention.reason.label(), abstention.what));
    }
    out.push_str("\n\n## Ambiguous names\n");
    for (alias, ids) in ambiguous_names(graph) {
        let ids: Vec<String> = ids.iter().map(|id| id.0.clone()).collect();
        out.push_str(&format!("\n- {alias}: {}", ids.join(", ")));
    }
    out.push('\n');
    out
}
