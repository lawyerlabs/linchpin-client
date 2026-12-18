//! Enrolment codes are 128 random bits shown as grouped base32 (RFC 4648 alphabet, no padding),
//! for example `ABCD-EFGH-IJKL-MNOP-QRST-UV`. Typed codes ignore case, spaces and hyphens.

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const LEN: usize = 26;

/// Encodes 16 bytes as 26 characters in groups of four.
pub fn encode_grouped(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(LEN + LEN / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut count = 0;
    let mut push = |index: u32, out: &mut String| {
        if count > 0 && count % 4 == 0 {
            out.push('-');
        }
        count += 1;
        if let Some(&c) = ALPHABET.get(index as usize) {
            out.push(c as char);
        }
    };
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            push((acc >> bits) & 31, &mut out);
        }
    }
    if bits > 0 {
        push((acc << (5 - bits)) & 31, &mut out);
    }
    out
}

/// Decodes a typed code. `None` unless it is exactly 26 alphabet characters with zero padding bits.
pub fn decode(text: &str) -> Option<[u8; 16]> {
    let mut symbols = Vec::with_capacity(LEN);
    for c in text.chars().filter(|c| !matches!(c, '-' | ' ')) {
        let upper = c.to_ascii_uppercase();
        symbols.push(ALPHABET.iter().position(|&a| a as char == upper)? as u32);
    }
    if symbols.len() != LEN {
        return None;
    }
    let mut out = [0u8; 16];
    let (mut acc, mut bits, mut n) = (0u32, 0u32, 0usize);
    for s in symbols {
        acc = (acc << 5) | s;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            *out.get_mut(n)? = ((acc >> bits) & 0xff) as u8;
            n += 1;
        }
    }
    (n == 16 && acc & ((1 << bits) - 1) == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_ignore_case_and_separators() {
        let bytes: [u8; 16] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
        let text = encode_grouped(&bytes);
        assert_eq!(decode(&text), Some(bytes));
        assert_eq!(decode(&text.to_lowercase().replace('-', " ")), Some(bytes));
        assert_eq!(decode(&text[..text.len() - 1]), None, "short");
        assert_eq!(decode(&format!("{text}A")), None, "long");
        assert_eq!(decode(&text.replace('A', "1")), None, "outside the alphabet");
    }
}
