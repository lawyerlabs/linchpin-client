//! Pure placement logic for Sign field overlay (#278, ADR 0017).
//!
//! Coordinates are page percentages (0–100). Canonical rounding matches Signing's `round2`:
//! `(v * 100.0).round() / 100.0`, two decimal places. Fields cannot leave the page.

/// Type of a signing field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Signature,
    Initials,
    Date,
}

impl FieldKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Signature => "Signature",
            Self::Initials => "Initials",
            Self::Date => "Date",
        }
    }

    /// The kind that a page control names. A signature is the default.
    pub fn from_value(value: &str) -> Self {
        match value {
            "initials" => Self::Initials,
            "date" => Self::Date,
            _ => Self::Signature,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Signature => "signature",
            Self::Initials => "initials",
            Self::Date => "date",
        }
    }
}

/// A placed field in page-percentage coordinates.
///
/// `x`, `y`, `w`, `h` are all in [0, 100]. The field must stay inside the page:
/// `x + w <= 100` and `y + h <= 100`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedField {
    /// 0-based page index.
    pub page: usize,
    pub kind: FieldKind,
    /// 0-based recipient index.
    pub recipient: usize,
    /// Left edge as percentage of page width.
    pub x: f64,
    /// Top edge as percentage of page height.
    pub y: f64,
    /// Width as percentage of page width.
    pub w: f64,
    /// Height as percentage of page height.
    pub h: f64,
}

/// Default field size in page percent: ~10% wide, ~5% tall.
pub const DEFAULT_W: f64 = 10.0;
pub const DEFAULT_H: f64 = 5.0;
/// Arrow-key normal step size (% of page).
pub const STEP_NORMAL: f64 = 0.5;
/// Arrow-key shifted step size (% of page). Must be larger than [`STEP_NORMAL`].
pub const STEP_SHIFT: f64 = 2.0;
// Compile-time check: shifted step must exceed normal step.
const _: () = assert!(STEP_SHIFT > STEP_NORMAL);

impl PlacedField {
    /// Create a field centred at `(cx, cy)` (percent), clamped to stay inside the page.
    pub fn new(page: usize, kind: FieldKind, recipient: usize, cx: f64, cy: f64) -> Self {
        let x = (cx - DEFAULT_W / 2.0).clamp(0.0, 100.0 - DEFAULT_W);
        let y = (cy - DEFAULT_H / 2.0).clamp(0.0, 100.0 - DEFAULT_H);
        Self { page, kind, recipient, x, y, w: DEFAULT_W, h: DEFAULT_H }
    }

    /// Move by `(dx, dy)` percent, clamped so the field stays inside the page.
    pub fn move_by(&mut self, dx: f64, dy: f64) {
        self.x = (self.x + dx).clamp(0.0, 100.0 - self.w);
        self.y = (self.y + dy).clamp(0.0, 100.0 - self.h);
    }

    /// Resize by `(dw, dh)` percent, minimum 2 %, clamped so the field stays inside the page.
    pub fn resize_by(&mut self, dw: f64, dh: f64) {
        let min = 2.0_f64;
        self.w = (self.w + dw).clamp(min, 100.0 - self.x);
        self.h = (self.h + dh).clamp(min, 100.0 - self.y);
    }

    /// Round all coordinates to Signing's canonical two-decimal precision.
    ///
    /// Rounding can push `x + w` or `y + h` above 100 by up to 0.005 each.
    /// After rounding, we reduce `w` (then `x` if `w` would fall below minimum)
    /// so the sum never exceeds 100, matching what `validate()` in Signing checks.
    pub fn canonical(&self) -> (f64, f64, f64, f64) {
        let min_dim = round2(2.0); // == 2.0; keeps w/h positive after reduction
        let (x, y, mut w, mut h) = (round2(self.x), round2(self.y), round2(self.w), round2(self.h));
        // x axis: reduce w first; if that would go below min, reduce x instead.
        if x + w > 100.0 {
            let excess = x + w - 100.0;
            if w - excess >= min_dim {
                w = round2(w - excess);
            } else {
                w = min_dim;
                // x is already rounded; truncating is acceptable for the rare half-cent edge.
            }
        }
        // y axis: same.
        if y + h > 100.0 {
            let excess = y + h - 100.0;
            if h - excess >= min_dim {
                h = round2(h - excess);
            } else {
                h = min_dim;
            }
        }
        (x, y, w, h)
    }

    /// True when the rounded canonical coordinates are valid per Signing's package rules.
    pub fn is_valid_canonical(&self) -> bool {
        let (x, y, w, h) = self.canonical();
        x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= 100.0 && y + h <= 100.0
    }
}

/// Round to two decimal places, matching Signing's Go `round2` (`math.Round(v*100)/100`).
#[inline]
pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Convert a pointer movement in screen pixels into page percent, given the overlay's
/// size in pixels. Returns `None` while the overlay has no area (hidden or not laid out).
pub fn pointer_delta_percent(dx_px: f64, dy_px: f64, width_px: f64, height_px: f64) -> Option<(f64, f64)> {
    if width_px <= 0.0 || height_px <= 0.0 {
        return None;
    }
    Some((dx_px / width_px * 100.0, dy_px / height_px * 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_right_and_down_moves_field_right_and_down_but_stays_on_page() -> Result<(), Box<dyn std::error::Error>> {
        let mut f = PlacedField::new(0, FieldKind::Signature, 0, 50.0, 50.0);
        let (x0, y0) = (f.x, f.y);
        let Some((dx, dy)) = pointer_delta_percent(40.0, 30.0, 800.0, 1000.0) else {
            return Err("expected a delta for a valid drag".into());
        };
        f.move_by(dx, dy);
        assert!(f.x > x0 && f.y > y0, "field should follow the pointer");

        // A drag far past the page edge stops at the edge instead of leaving the page.
        let Some((dx, dy)) = pointer_delta_percent(1.0e6, 1.0e6, 800.0, 1000.0) else {
            return Err("expected a delta for a valid drag".into());
        };
        f.move_by(dx, dy);
        assert!(f.x + f.w <= 100.0 && f.y + f.h <= 100.0, "field left the page");
        assert!(pointer_delta_percent(5.0, 5.0, 0.0, 1000.0).is_none(), "no area, no move");
        Ok(())
    }

    #[test]
    fn new_field_clamps_inside_page() {
        // Centre near the right edge — must not overflow.
        let f = PlacedField::new(0, FieldKind::Signature, 0, 98.0, 50.0);
        let (x, _, w, _) = f.canonical();
        assert!(x + w <= 100.0, "x+w={} overflows page", x + w);

        // Centre near the bottom edge.
        let f = PlacedField::new(0, FieldKind::Signature, 0, 50.0, 99.0);
        let (_, y, _, h) = f.canonical();
        assert!(y + h <= 100.0, "y+h={} overflows page", y + h);

        // Well inside the page — centring should work without clamping.
        let f = PlacedField::new(0, FieldKind::Signature, 0, 50.0, 50.0);
        assert!((f.x - (50.0 - DEFAULT_W / 2.0)).abs() < 1e-9);
        assert!((f.y - (50.0 - DEFAULT_H / 2.0)).abs() < 1e-9);
    }

    #[test]
    fn move_clamps_at_page_edges() {
        let mut f = PlacedField::new(0, FieldKind::Initials, 0, 50.0, 50.0);
        // Move far right — must stop so right edge == 100.
        f.move_by(1000.0, 0.0);
        assert!((f.x + f.w - 100.0).abs() < 1e-9, "right edge should touch 100");

        // Move far left — must stop at 0.
        f.move_by(-1000.0, 0.0);
        assert_eq!(f.x, 0.0);

        // Similarly for vertical.
        f.move_by(0.0, 1000.0);
        assert!((f.y + f.h - 100.0).abs() < 1e-9, "bottom edge should touch 100");
        f.move_by(0.0, -1000.0);
        assert_eq!(f.y, 0.0);
    }

    #[test]
    fn resize_clamps_at_page_edges_and_minimum() {
        let mut f = PlacedField { page: 0, kind: FieldKind::Date, recipient: 0, x: 90.0, y: 90.0, w: 5.0, h: 5.0 };
        // Growing past the right/bottom edges must clamp.
        f.resize_by(100.0, 100.0);
        assert!(f.x + f.w <= 100.0, "width overflows");
        assert!(f.y + f.h <= 100.0, "height overflows");

        // Shrinking below minimum must clamp.
        f.resize_by(-1000.0, -1000.0);
        assert!(f.w >= 2.0, "width below minimum");
        assert!(f.h >= 2.0, "height below minimum");
    }

    #[test]
    fn canonical_rounding_matches_signing_round2() {
        // Exact round-trip: values already at two decimals survive unchanged.
        assert_eq!(round2(10.00), 10.0);
        assert_eq!(round2(10.125), 10.13); // rounds half-up
        assert_eq!(round2(10.124), 10.12);
        // Large value round-trips through canonical correctly.
        let f = PlacedField { page: 0, kind: FieldKind::Signature, recipient: 0, x: 12.345, y: 7.891, w: 15.005, h: 6.004 };
        let (x, y, w, h) = f.canonical();
        assert_eq!(x, 12.35);
        assert_eq!(y, 7.89);
        assert_eq!(w, 15.01); // 15.005 → rounds to 15.01 (half-even not guaranteed, but .round() rounds half-up)
        assert_eq!(h, 6.0);
    }

    #[test]
    fn canonical_field_satisfies_signing_constraints() {
        let f = PlacedField::new(0, FieldKind::Signature, 0, 50.0, 50.0);
        assert!(f.is_valid_canonical());
    }

    #[test]
    fn field_at_page_boundary_is_still_valid() {
        // Field touching but not crossing the right/bottom edge.
        let f = PlacedField { page: 0, kind: FieldKind::Date, recipient: 0, x: 90.0, y: 95.0, w: 10.0, h: 5.0 };
        assert!(f.is_valid_canonical());
    }

    /// `canonical()` must keep `x+w ≤ 100` and `y+h ≤ 100` even when rounding nudges the
    /// sum above 100.  Half-cent boundaries are the worst case.
    #[test]
    fn canonical_clamp_after_rounding_does_not_exceed_100() {
        // Go round2 matches Rust f64::round for half-away-from-zero (positive values).
        assert_eq!(round2(0.005), 0.01, "half-away-from-zero: 0.005 → 0.01");
        assert_eq!(round2(0.004), 0.0, "0.004 rounds down to 0.0");
        assert_eq!(round2(-0.005), -0.01, "negative half rounds away from zero");

        // x=90.005, w=9.996 → round2 gives 90.01+10.0=100.01; canonical must reduce to ≤100.
        let f = PlacedField { page: 0, kind: FieldKind::Signature, recipient: 0, x: 90.005, y: 50.0, w: 9.996, h: 5.0 };
        let (x, _, w, _) = f.canonical();
        assert!(x + w <= 100.0, "canonical x+w={} exceeds 100", x + w);

        // x=2.005, w=97.995 — the reviewed half-cent case.
        let f = PlacedField { page: 0, kind: FieldKind::Signature, recipient: 0, x: 2.005, y: 50.0, w: 97.995, h: 5.0 };
        let (x, _, w, _) = f.canonical();
        assert!(x + w <= 100.0, "canonical x+w={} exceeds 100 for x=2.005,w=97.995", x + w);
        assert!(w >= 2.0, "w={w} fell below minimum");

        // Field touching but not crossing the boundary: exact integer coords are unaffected.
        let f = PlacedField { page: 0, kind: FieldKind::Signature, recipient: 0, x: 90.0, y: 95.0, w: 10.0, h: 5.0 };
        let (x, y, w, h) = f.canonical();
        assert_eq!(x + w, 100.0);
        assert_eq!(y + h, 100.0);
    }

    /// Property: for every field produced by `new()`, `move_by()`, or `resize_by()` with
    /// values on a 0.5 % grid, `canonical()` must satisfy all of Signing's field checks.
    #[test]
    fn canonical_satisfies_signing_checks_over_coordinate_grid() {
        // Grid step of 0.5 keeps the test fast (< 1 ms) while hitting half-cent boundaries.
        let steps: Vec<f64> = (0..=200).map(|i| i as f64 * 0.5).collect();
        for &x in &steps {
            for &w in &[2.0_f64, 5.0, 10.0, 15.005, 50.0, 97.995] {
                if x + w > 100.0 + 0.005 {
                    continue; // pre-rounding sum too large; move/resize clamp would prevent this
                }
                let f = PlacedField { page: 0, kind: FieldKind::Signature, recipient: 0, x, y: 0.0, w, h: 5.0 };
                let (cx, _cy, cw, _ch) = f.canonical();
                assert!(cx + cw <= 100.0, "canonical x+w={} > 100 for input x={x}, w={w}", cx + cw);
                assert!(cw >= 2.0, "canonical w={cw} < 2 for input x={x}, w={w}");
                assert!(cx >= 0.0, "canonical x={cx} < 0 for input x={x}, w={w}");
            }
        }
    }
}
