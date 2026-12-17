//! Plan and usage presentation until the owning services expose staff reads.

use crate::Availability;

pub const PRODUCTS: [(&str, &str); 2] = [("Sign", "Free · 2 sends used · 3 remaining of 5"), ("Share", "Free · 4 creations used · 1 remaining of 5")];
pub const SYNTHETIC_OBSERVATION: &str = "Synthetic observation: 2026-12-14 12:00 UTC. Resets January 1, 2027 at 00:00 UTC.";

pub fn status_label(state: Availability) -> &'static str {
    match state {
        Availability::Unavailable => "Live plan and usage are unavailable. Firm sign-in and authorized service connections are required.",
        Availability::Idle => "Ready to check synthetic usage.",
        Availability::Loading => "Checking synthetic usage…",
        Availability::Empty => "The synthetic services returned no usage observations.",
        Availability::Denied => "The synthetic services denied access to plan and usage.",
        Availability::Failed => "The synthetic usage check failed. Try again.",
        Availability::FixtureReachable => "Synthetic usage loaded.",
    }
}

pub fn usage_label(state: Availability, example: &'static str) -> &'static str {
    if state == Availability::FixtureReachable { example } else { "Usage unavailable" }
}
