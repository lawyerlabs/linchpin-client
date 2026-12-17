//! #164 field placement geometry: pure coordinate math, no IO and no UI.
//!
//! PDF user space has y up; the displayed page (crop box, scaled by `user_unit`, rotated
//! clockwise) has its origin top-left with y down. Percent is the signing service's format.

/// Minimum usable field size in displayed points: (width, height).
pub const MIN_FIELD_PT: (f64, f64) = (24.0, 12.0);

/// The signing service rounds percents to two decimals.
pub const TOLERANCE_PERCENT: f64 = 0.01;

/// The visible page: crop box in user space (y up), rotation and user unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    /// Crop box [x0, y0, x1, y1] in user space, normalised so x0 < x1 and y0 < y1.
    crop: [f64; 4],
    /// Clockwise page rotation in degrees: 0, 90, 180 or 270.
    rotation: u16,
    /// User units per point scale: displayed points = user space units * user_unit.
    user_unit: f64,
}

/// Absolute rectangle in PDF user space of the page (y up), x0 < x1, y0 < y1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl PdfRect {
    pub fn is_valid(&self) -> bool {
        [self.x0, self.y0, self.x1, self.y1].iter().all(|value| value.is_finite())
            && self.x1 > self.x0
            && self.y1 > self.y0
            && (self.x1 - self.x0).is_finite()
            && (self.y1 - self.y0).is_finite()
    }
}

/// Rectangle in displayed page coordinates in points, origin top-left, x right, y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Rectangle as percent (0..=100) of the displayed page width/height from the top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Percent {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl PageBox {
    /// Rejects a crop with zero or negative area, a rotation outside {0, 90, 180, 270} and a
    /// non-finite or non-positive `user_unit`; normalises the crop so x0 < x1 and y0 < y1.
    pub fn new(crop: [f64; 4], rotation: u16, user_unit: f64) -> Option<Self> {
        if !matches!(rotation, 0 | 90 | 180 | 270) || !user_unit.is_finite() || user_unit <= 0.0 {
            return None;
        }
        if crop.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let (x0, x1) = if crop[0] <= crop[2] { (crop[0], crop[2]) } else { (crop[2], crop[0]) };
        let (y0, y1) = if crop[1] <= crop[3] { (crop[1], crop[3]) } else { (crop[3], crop[1]) };
        let width = (x1 - x0) * user_unit;
        let height = (y1 - y0) * user_unit;
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some(Self { crop: [x0, y0, x1, y1], rotation, user_unit })
    }

    pub fn crop(&self) -> [f64; 4] {
        self.crop
    }

    pub fn rotation(&self) -> u16 {
        self.rotation
    }

    pub fn user_unit(&self) -> f64 {
        self.user_unit
    }

    /// Displayed page size in points: (w*u, h*u) for 0/180, (h*u, w*u) for 90/270.
    pub fn display_size(&self) -> (f64, f64) {
        let (w, h) = (self.crop[2] - self.crop[0], self.crop[3] - self.crop[1]);
        match self.rotation {
            90 | 270 => (h * self.user_unit, w * self.user_unit),
            _ => (w * self.user_unit, h * self.user_unit),
        }
    }

    /// Exact inverse of [`Self::to_display`].
    pub fn to_pdf(&self, d: DisplayRect) -> PdfRect {
        let (ax, ay) = self.point_to_user(d.x, d.y);
        let (bx, by) = self.point_to_user(d.x + d.w, d.y + d.h);
        PdfRect { x0: ax.min(bx), y0: ay.min(by), x1: ax.max(bx), y1: ay.max(by) }
    }

    /// Maps a user-space rect to the displayed page; maps both corners, then normalises.
    pub fn to_display(&self, r: PdfRect) -> DisplayRect {
        let (ax, ay) = self.point_to_display(r.x0, r.y0);
        let (bx, by) = self.point_to_display(r.x1, r.y1);
        DisplayRect { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs(), h: (ay - by).abs() }
    }

    /// Percent of the displayed page, via display coordinates.
    pub fn to_percent(&self, r: PdfRect) -> Percent {
        let (w, h) = self.display_size();
        let d = self.to_display(r);
        Percent { x: d.x / w * 100.0, y: d.y / h * 100.0, w: d.w / w * 100.0, h: d.h / h * 100.0 }
    }

    /// Exact inverse of [`Self::to_percent`].
    pub fn from_percent(&self, p: Percent) -> PdfRect {
        let (w, h) = self.display_size();
        self.to_pdf(DisplayRect { x: p.x / 100.0 * w, y: p.y / 100.0 * h, w: p.w / 100.0 * w, h: p.h / 100.0 * h })
    }

    /// Moves `r` inside the crop box without shrinking it if it fits; shrinks to the crop box
    /// on any axis where it is larger.
    pub fn clamp(&self, r: PdfRect) -> Option<PdfRect> {
        if !r.is_valid() {
            return None;
        }
        let [cx0, cy0, cx1, cy1] = self.crop;
        let axis = |a0: f64, a1: f64, c0: f64, c1: f64| {
            if a1 - a0 >= c1 - c0 {
                (c0, c1)
            } else {
                let lo = a0.clamp(c0, c1 - (a1 - a0));
                (lo, lo + (a1 - a0))
            }
        };
        let (x0, x1) = axis(r.x0, r.x1, cx0, cx1);
        let (y0, y1) = axis(r.y0, r.y1, cy0, cy1);
        Some(PdfRect { x0, y0, x1, y1 })
    }

    fn point_to_display(&self, ux: f64, uy: f64) -> (f64, f64) {
        let (px, py) = (ux - self.crop[0], uy - self.crop[1]);
        let (w, h) = (self.crop[2] - self.crop[0], self.crop[3] - self.crop[1]);
        let u = self.user_unit;
        match self.rotation {
            0 => (px * u, (h - py) * u),
            90 => (py * u, px * u),
            180 => ((w - px) * u, py * u),
            _ => ((h - py) * u, (w - px) * u), // 270; new() excludes other values
        }
    }

    fn point_to_user(&self, dx: f64, dy: f64) -> (f64, f64) {
        let (w, h) = (self.crop[2] - self.crop[0], self.crop[3] - self.crop[1]);
        let u = self.user_unit;
        match self.rotation {
            0 => (self.crop[0] + dx / u, self.crop[1] + h - dy / u),
            90 => (self.crop[0] + dy / u, self.crop[1] + dx / u),
            180 => (self.crop[0] + w - dx / u, self.crop[1] + dy / u),
            _ => (self.crop[0] + w - dy / u, self.crop[1] + h - dx / u),
        }
    }
}

/// Enlarges `d` to at least [`MIN_FIELD_PT`] about its top-left; never shrinks.
pub fn fit_min(d: DisplayRect) -> DisplayRect {
    DisplayRect { x: d.x, y: d.y, w: d.w.max(MIN_FIELD_PT.0), h: d.h.max(MIN_FIELD_PT.1) }
}

/// True when every component of `a` and `b` differs by at most [`TOLERANCE_PERCENT`].
pub fn same_position(a: Percent, b: Percent) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].iter().all(|d| d.abs() <= TOLERANCE_PERCENT)
}
