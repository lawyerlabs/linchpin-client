//! Exact fixed-point values: an i64 count of 10^-scale units. All products go through i128.
use crate::ledger::Error;

pub const CENTS: u32 = 2;
pub const RATE: u32 = 10;
pub const QTY: u32 = 6;
pub const PRICE: u32 = 8;
pub const PERCENT: u32 = 2;

/// Parses a plain decimal. Refuses values finer than `scale` and values too large to store.
pub fn parse(s: &str, scale: u32) -> Result<i64, Error> {
    let bad = || Error::Invalid(format!("{s:?} is not a decimal with at most {scale} places, or is too large"));
    let (neg, body) = s.strip_prefix('-').map_or((false, s), |b| (true, b));
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    let frac = frac.trim_end_matches('0');
    if whole.is_empty() || frac.len() > scale as usize || !whole.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let digits = format!("{whole}{frac:0<width$}", width = scale as usize);
    let v: i64 = digits.parse().map_err(|_| bad())?;
    Ok(if neg { -v } else { v })
}

/// Shortest decimal text, as the Go reference prints it.
pub fn text(v: i64, scale: u32) -> String {
    let u = v.unsigned_abs();
    let p = 10u64.pow(scale);
    let s = format!("{}{}.{:0w$}", if v < 0 { "-" } else { "" }, u / p, u % p, w = scale as usize);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Divides by 10^places. Half rounds away from zero.
fn round_div(n: i128, places: u32) -> Result<i64, Error> {
    let p = 10i128.pow(places);
    let q = (n.abs() + p / 2) / p;
    i64::try_from(if n < 0 { -q } else { q }).map_err(|_| Error::Invalid("amount is too large".into()))
}

fn product(factors: &[i64]) -> Result<i128, Error> {
    factors.iter().try_fold(1i128, |a, f| a.checked_mul(i128::from(*f))).ok_or_else(|| Error::Invalid("amount is too large to calculate exactly".into()))
}

pub fn to_base(cents: i64, rate: i64) -> Result<i64, Error> {
    round_div(product(&[cents, rate])?, RATE)
}

/// Invoice line: subtotal, tax and total in cents. Each is rounded per line.
pub fn invoice_line(qty: i64, price: i64, discount: i64, tax_rate: i64) -> Result<[i64; 3], Error> {
    let subtotal = round_div(product(&[qty, price, 10_000 - discount])?, QTY + PRICE + PERCENT + 2 - CENTS)?;
    let tax = round_div(product(&[subtotal, tax_rate])?, PERCENT + 2)?;
    let total = subtotal.checked_add(tax).ok_or_else(|| Error::Invalid("amount is too large".into()))?;
    Ok([subtotal, tax, total])
}
