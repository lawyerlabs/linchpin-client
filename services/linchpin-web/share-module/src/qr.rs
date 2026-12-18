//! The recipient-link QR code, drawn as an inline SVG. It encodes the link only; the password is
//! never passed in, so it cannot reach the code.
use qrcode::{Color, QrCode};

const QUIET: usize = 4;

/// Returns an SVG of `link` as a QR code with a 4-module quiet zone, black on white, or `None`
/// if the link is too long to encode.
pub fn svg(link: &str) -> Option<String> {
    let code = QrCode::new(link.as_bytes()).ok()?;
    let n = code.width();
    let size = n + 2 * QUIET;
    let mut path = String::new();
    for (i, c) in code.to_colors().into_iter().enumerate() {
        if c == Color::Dark {
            path.push_str(&format!("M{} {}h1v1h-1z", QUIET + i % n, QUIET + i / n));
        }
    }
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" width=\"200\" height=\"200\" shape-rendering=\"crispEdges\" aria-hidden=\"true\" focusable=\"false\"><rect width=\"{size}\" height=\"{size}\" fill=\"#fff\"/><path d=\"{path}\" fill=\"#000\"/></svg>"
    ))
}

#[cfg(test)]
mod tests {
    use super::{QUIET, svg};
    use qrcode::{Color, QrCode};

    /// Reads the dark modules back out of the SVG path as (x, y) pairs.
    fn dark_modules(svg: &str) -> Vec<(usize, usize)> {
        let path = svg.split("<path d=\"").nth(1).and_then(|p| p.split('"').next()).unwrap_or_default();
        path.split('M')
            .filter(|m| !m.is_empty())
            .filter_map(|m| {
                let (x, rest) = m.split_once(' ')?;
                let y = rest.split('h').next()?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .collect()
    }

    #[test]
    fn the_code_holds_the_link_and_nothing_else() -> Result<(), &'static str> {
        let link = "https://example.test/s/abc#1.key";
        let out = svg(link).ok_or("link does not encode")?;
        let code = QrCode::new(link.as_bytes()).map_err(|_| "link does not encode")?;
        let n = code.width();
        let expected: Vec<(usize, usize)> =
            code.to_colors().into_iter().enumerate().filter(|(_, c)| *c == Color::Dark).map(|(i, _)| (QUIET + i % n, QUIET + i / n)).collect();
        assert_eq!(dark_modules(&out), expected, "the drawn modules are the link's code");
        assert!(
            dark_modules(&out).iter().all(|&(x, y)| x >= QUIET && y >= QUIET && x < QUIET + n && y < QUIET + n),
            "dark modules stay inside the quiet zone"
        );
        assert!(out.contains(&format!("viewBox=\"0 0 {} {}\"", n + 2 * QUIET, n + 2 * QUIET)));
        assert!(out.contains("fill=\"#fff\"") && out.contains("fill=\"#000\""), "dark on light in any theme");
        assert_ne!(out, svg(&format!("{link}password")).ok_or("comparison does not encode")?, "a different payload draws a different code");
        Ok(())
    }
}
