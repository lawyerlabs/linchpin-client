//! Anchor file format: a text record that binds a protected directory's volume and file identity.
//!
//! Format: `v1\n<volume_serial as 16 lowercase hex>\n<file_id as 32 lowercase hex>\n`
//!
//! The format and parser live in a plain (no `cfg(windows)`) module so that round-trip tests run on Linux.

/// Serialises a `FileIdentity`-equivalent `(volume_serial, file_id)` pair into anchor text.
pub fn anchor_text(volume_serial: u64, file_id: [u8; 16]) -> String {
    let mut out = String::with_capacity(3 + 1 + 16 + 1 + 32 + 1);
    out.push_str("v1\n");
    for b in volume_serial.to_be_bytes() {
        write_hex_byte(&mut out, b);
    }
    out.push('\n');
    for b in file_id {
        write_hex_byte(&mut out, b);
    }
    out.push('\n');
    out
}

fn write_hex_byte(s: &mut String, b: u8) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    s.push(HEX[(b >> 4) as usize] as char);
    s.push(HEX[(b & 0xf) as usize] as char);
}

/// Parses an anchor byte slice produced by `anchor_text`.
///
/// Returns `(volume_serial, file_id)` on success, or `None` for any malformed input.
pub fn parse_anchor(bytes: &[u8]) -> Option<(u64, [u8; 16])> {
    // Expected: "v1\n<16 hex>\n<32 hex>\n"
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.splitn(4, '\n');
    let version = lines.next()?;
    if version != "v1" {
        return None;
    }
    let vol_hex = lines.next()?;
    let id_hex = lines.next()?;
    let trailing = lines.next()?;
    if !trailing.is_empty() {
        return None;
    }
    if vol_hex.len() != 16 || id_hex.len() != 32 {
        return None;
    }
    let volume_serial = parse_u64_hex(vol_hex)?;
    let file_id = parse_16_bytes_hex(id_hex)?;
    Some((volume_serial, file_id))
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn parse_u64_hex(s: &str) -> Option<u64> {
    if s.len() != 16 {
        return None;
    }
    let mut value: u64 = 0;
    for b in s.bytes() {
        value = (value << 4) | (hex_digit(b)? as u64);
    }
    Some(value)
}

fn parse_16_bytes_hex(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 16];
    for (i, [h, l]) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_digit(*h)?;
        let lo = hex_digit(*l)?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let vol: u64 = 0x0102_0304_aabb_ccdd;
        let id: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let text = anchor_text(vol, id);
        let (v2, id2) = parse_anchor(text.as_bytes()).expect("parse");
        assert_eq!(v2, vol);
        assert_eq!(id2, id);
    }

    #[test]
    fn zero_identity_round_trips() {
        let text = anchor_text(0, [0u8; 16]);
        assert_eq!(text, "v1\n0000000000000000\n00000000000000000000000000000000\n");
        let (v, id) = parse_anchor(text.as_bytes()).expect("parse");
        assert_eq!(v, 0);
        assert_eq!(id, [0u8; 16]);
    }

    #[test]
    fn reject_wrong_version() {
        let text = "v2\n0000000000000000\n00000000000000000000000000000000\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_wrong_volume_length() {
        // 15 hex digits instead of 16
        let text = "v1\n000000000000000\n00000000000000000000000000000000\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_wrong_file_id_length() {
        // 31 hex digits instead of 32
        let text = "v1\n0000000000000000\n0000000000000000000000000000000\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_non_hex_in_volume() {
        let text = "v1\n000000000000000g\n00000000000000000000000000000000\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_non_hex_in_file_id() {
        let text = "v1\n0000000000000000\n0000000000000000000000000000000G\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_uppercase_hex() {
        // Anchor format requires lowercase only
        let text = "v1\n000000000000000A\n00000000000000000000000000000000\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_trailing_data_after_last_newline() {
        let text = "v1\n0000000000000000\n00000000000000000000000000000000\nextra\n";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }

    #[test]
    fn reject_empty() {
        assert!(parse_anchor(b"").is_none());
    }

    #[test]
    fn reject_missing_trailing_newline() {
        // No final \n means the last component is not empty after splitn
        let text = "v1\n0000000000000000\n00000000000000000000000000000000";
        assert!(parse_anchor(text.as_bytes()).is_none());
    }
}
