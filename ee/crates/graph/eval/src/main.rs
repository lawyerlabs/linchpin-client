//! Print the Step 11 evaluation report as JSON.
//! Usage: `graph-eval [corpus-dir]` (defaults to the bundled corpus).
//! Scores the deterministic pipeline only; body facts stay pending.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("corpus"));
    let reports = linchpin_graph_eval::score_corpus(&dir)?;
    let out = serde_json::json!({
        "per_matter": reports,
        "aggregate": linchpin_graph_eval::aggregate(&reports),
        "note": "Deterministic adapters only. Evidence is verified against hash-checked source bytes under each matter dir; body_facts are pending model integration and gate_applicable remains false. Not a spike result.",
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
