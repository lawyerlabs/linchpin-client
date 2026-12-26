//! Request and response bodies for the sender API and the public surface (share-v1 §2–§4).
//! Every type rejects unknown fields; parse with [`crate::strict_json`] to reject duplicates.

use crate::header::Header;
use crate::keys::{Proof, ShareId};
use crate::stream::SEALED_CHUNK;
use crate::{Error, RandomSource, Result, b64};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

/// Expiry choices in seconds: 1 hour, 1 day, 7 days, 30 days.
pub const EXPIRY_CHOICES: [u64; 4] = [3600, 86_400, 604_800, 2_592_000];
/// Display labels paired with [`EXPIRY_CHOICES`], in the same order.
pub const EXPIRY_LABELS: [&str; EXPIRY_CHOICES.len()] = ["1 hour", "1 day", "7 days", "30 days"];
/// The default expiry: 7 days.
pub const DEFAULT_EXPIRY: u64 = 604_800;

/// The display label for an expiry in seconds, or `None` when it is not a known choice.
pub fn expiry_label(secs: u64) -> Option<&'static str> {
    EXPIRY_CHOICES.iter().position(|&choice| choice == secs).map(|index| EXPIRY_LABELS[index])
}

/// A human size, 1000-based: "12 KB", and one decimal from MB up. Used in the review and in Sent.
pub fn size_label(bytes: u64) -> String {
    const STEP: f64 = 1000.0;
    let b = bytes as f64;
    if b < STEP {
        return format!("{bytes} B");
    }
    let kb = b / STEP;
    if kb.round() < STEP {
        return format!("{} KB", kb.round() as u64);
    }
    let mb = kb / STEP;
    if mb < STEP {
        return format!("{mb:.1} MB");
    }
    format!("{:.1} GB", mb / STEP)
}
/// Most whole ciphertext chunks in one upload part.
pub const MAX_PART_CHUNKS: u64 = 127;
/// The size in bytes of every upload part except the last of an object.
pub const PART_BYTES: u64 = SEALED_CHUNK as u64 * MAX_PART_CHUNKS;
/// Longest accepted device name, in characters.
pub const MAX_DEVICE_NAME: usize = 64;
/// Longest accepted enrolment code as typed, in characters.
pub const MAX_ENROL_CODE: usize = 64;
/// The largest serialized [`ShareList`] response, in bytes. The sender API bounds its list to it,
/// and the web proxy and the browser module read at most it too, so one number governs all three.
pub const MAX_SHARE_LIST_BYTES: usize = 64 * 1024;

/// The wire time format: UTC, whole seconds, `Z` suffix. Example: `2026-12-13T10:00:00Z`.
const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

fn bad(field: &str) -> Error {
    Error::Json(field.into())
}

/// A point in time on the wire (share-v1 §2): RFC 3339, UTC, whole seconds, `Z` suffix, years
/// 1970 to 9999. Any other spelling is rejected, so every host reads and writes one form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// From seconds since the Unix epoch, if the time is in the accepted range.
    pub fn from_unix(secs: i64) -> Option<Self> {
        let t = chrono::DateTime::from_timestamp(secs, 0)?;
        let year = chrono::Datelike::year(&t);
        (1970..=9999).contains(&year).then_some(Self(secs))
    }

    /// Seconds since the Unix epoch.
    pub fn unix(self) -> i64 {
        self.0
    }

    /// Parses the wire form. It accepts nothing else.
    pub fn parse(text: &str) -> Result<Self> {
        let naive = chrono::NaiveDateTime::parse_from_str(text, TIME_FORMAT).map_err(|_| bad("time"))?;
        let t = Self::from_unix(naive.and_utc().timestamp()).ok_or_else(|| bad("time"))?;
        if t.to_string() != text {
            return Err(bad("time"));
        }
        Ok(t)
    }
}

impl std::fmt::Display for Timestamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match chrono::DateTime::from_timestamp(self.0, 0) {
            Some(t) => write!(f, "{}", t.format(TIME_FORMAT)),
            None => Err(std::fmt::Error),
        }
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// A 32-byte bearer secret: an access token, a refresh token or a claim token. It is wiped on
/// drop and never shown by `Debug`.
pub struct Token(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// A fresh random token.
    pub fn random(rng: RandomSource<'_>) -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        rng(bytes.as_mut())?;
        Ok(Self(bytes))
    }

    /// Parses the 43-character base64url form.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() != 43 {
            return Err(bad("a token must be 32 bytes"));
        }
        b64::decode_array(text).map(|b| Self(Zeroizing::new(b))).ok_or_else(|| bad("a token must be 32 bytes"))
    }

    /// The 43-character base64url form.
    pub fn encode(&self) -> String {
        b64::encode(self.0.as_ref())
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// The two `Authorization` schemes (share-v1 §2, §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// `Bearer <access token>`, on the sender API.
    Bearer,
    /// `Claim <claim token>`, on object download and `complete`.
    Claim,
}

impl Scheme {
    fn name(self) -> &'static str {
        match self {
            Scheme::Bearer => "Bearer",
            Scheme::Claim => "Claim",
        }
    }
}

/// The `Authorization` header value for `token`.
pub fn authorization(scheme: Scheme, token: &Token) -> String {
    format!("{} {}", scheme.name(), token.encode())
}

/// Reads an `Authorization` header value. It accepts exactly the scheme name (case as written
/// here), one space and a valid token, and nothing else.
pub fn parse_authorization(scheme: Scheme, value: &str) -> Result<Token> {
    let rest = value.strip_prefix(scheme.name()).and_then(|r| r.strip_prefix(' ')).ok_or_else(|| bad("authorization"))?;
    Token::parse(rest)
}

/// Paths (share-v1 §2, §3). The `*` constants are the route templates for a server router and
/// for access-log labels; the functions build the path for a request.
pub mod route {
    use crate::keys::ShareId;

    /// Base path of the sender API.
    pub const API: &str = "/api/v1";
    /// Base path of the public JSON surface.
    pub const PUBLIC: &str = "/v1";

    pub const ENROL: &str = "/api/v1/devices/enrol";
    pub const REFRESH: &str = "/api/v1/devices/refresh";
    /// `POST` creates, `GET` lists.
    pub const SHARES: &str = "/api/v1/shares";
    /// `DELETE`.
    pub const SHARE: &str = "/api/v1/shares/{id}";
    pub const PART: &str = "/api/v1/shares/{id}/objects/{i}/parts/{p}";
    pub const COMMIT: &str = "/api/v1/shares/{id}/commit";
    pub const VIEWER: &str = "/s/{id}";
    pub const INFO: &str = "/v1/shares/{id}/info";
    pub const CLAIM: &str = "/v1/shares/{id}/claim";
    pub const OBJECT: &str = "/v1/shares/{id}/objects/{i}";
    pub const COMPLETE: &str = "/v1/shares/{id}/complete";

    pub fn share(id: &ShareId) -> String {
        format!("/api/v1/shares/{}", id.encode())
    }
    pub fn part(id: &ShareId, object: u32, part: u32) -> String {
        format!("/api/v1/shares/{}/objects/{object}/parts/{part}", id.encode())
    }
    pub fn commit(id: &ShareId) -> String {
        format!("/api/v1/shares/{}/commit", id.encode())
    }
    pub fn viewer(id: &ShareId) -> String {
        format!("/s/{}", id.encode())
    }
    pub fn info(id: &ShareId) -> String {
        format!("/v1/shares/{}/info", id.encode())
    }
    pub fn claim(id: &ShareId) -> String {
        format!("/v1/shares/{}/claim", id.encode())
    }
    pub fn object(id: &ShareId, object: u32) -> String {
        format!("/v1/shares/{}/objects/{object}", id.encode())
    }
    pub fn complete(id: &ShareId) -> String {
        format!("/v1/shares/{}/complete", id.encode())
    }
}

/// Where one upload part sits inside its object's ciphertext.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSpan {
    pub offset: u64,
    pub len: u64,
}

/// The number of upload parts of an object with `size` ciphertext bytes.
pub fn part_count(size: u64) -> u64 {
    size.div_ceil(PART_BYTES).max(1)
}

/// The span of part `part` of an object with `size` ciphertext bytes: every part is
/// [`PART_BYTES`] long except the last, which holds the rest. `None` if the part does not exist.
pub fn part_span(size: u64, part: u32) -> Option<PartSpan> {
    let part = u64::from(part);
    if part >= part_count(size) {
        return None;
    }
    let offset = part * PART_BYTES;
    Some(PartSpan { offset, len: (size - offset).min(PART_BYTES) })
}

/// Checks an upload of `len` bytes as part `part` of object `object` against the header's
/// declared sizes. The server and the client both call it.
///
/// Errors: an unknown object, a part past the end or a part that is too short for its place is
/// `invalid_request`; a part longer than its place is `too_large`.
pub fn check_part(header: &Header, object: u32, part: u32, len: u64) -> std::result::Result<PartSpan, ErrorCode> {
    let entry = header.objects.get(object as usize).ok_or(ErrorCode::InvalidRequest)?;
    let span = part_span(entry.size, part).ok_or(ErrorCode::InvalidRequest)?;
    match len.cmp(&span.len) {
        std::cmp::Ordering::Equal => Ok(span),
        std::cmp::Ordering::Greater => Err(ErrorCode::TooLarge),
        std::cmp::Ordering::Less => Err(ErrorCode::InvalidRequest),
    }
}

fn check_token(text: &str) -> Result<()> {
    Token::parse(text).map(drop)
}

fn check_share_id(text: &str) -> Result<()> {
    ShareId::parse(text).map(drop).map_err(|_| bad("share_id"))
}

fn check_idempotency_key(text: &str) -> Result<()> {
    b64::decode_array::<16>(text).map(drop).ok_or_else(|| bad("idempotency_key"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrolRequest {
    pub code: String,
    pub device_name: String,
}

impl EnrolRequest {
    /// The code is not empty and not absurdly long; the device name is 1 to 64 characters.
    pub fn validate(&self) -> Result<()> {
        if self.code.is_empty() || self.code.chars().count() > MAX_ENROL_CODE {
            return Err(bad("code"));
        }
        if !(1..=MAX_DEVICE_NAME).contains(&self.device_name.chars().count()) {
            return Err(bad("device_name"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrolResponse {
    pub device_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub access_expires_at: Timestamp,
}

impl EnrolResponse {
    pub fn validate(&self) -> Result<()> {
        if self.device_id.is_empty() {
            return Err(bad("device_id"));
        }
        check_token(&self.access_token)?;
        check_token(&self.refresh_token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

impl RefreshRequest {
    pub fn validate(&self) -> Result<()> {
        check_token(&self.refresh_token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefreshResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub access_expires_at: Timestamp,
}

impl RefreshResponse {
    pub fn validate(&self) -> Result<()> {
        check_token(&self.access_token)?;
        check_token(&self.refresh_token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateShareRequest {
    pub share_id: String,
    pub idempotency_key: String,
    pub header: Header,
    pub link_proof: String,
    pub open_proof: String,
    pub expires_in_secs: u64,
    pub read_once: bool,
}

impl CreateShareRequest {
    /// Checks the values a receiver must check before storing anything.
    pub fn validate(&self) -> Result<()> {
        check_share_id(&self.share_id)?;
        check_idempotency_key(&self.idempotency_key)?;
        Proof::parse(&self.link_proof)?;
        Proof::parse(&self.open_proof)?;
        if !EXPIRY_CHOICES.contains(&self.expires_in_secs) {
            return Err(bad("expires_in_secs"));
        }
        self.header.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareState {
    Uploading,
    Ready,
    Claimed,
    Consumed,
    Locked,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateShareResponse {
    pub share_id: String,
    pub state: ShareState,
}

impl CreateShareResponse {
    pub fn validate(&self) -> Result<()> {
        check_share_id(&self.share_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitRequest {
    pub idempotency_key: String,
}

impl CommitRequest {
    pub fn validate(&self) -> Result<()> {
        check_idempotency_key(&self.idempotency_key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitResponse {
    pub share_id: String,
    pub state: ShareState,
    pub expires_at: Timestamp,
}

impl CommitResponse {
    pub fn validate(&self) -> Result<()> {
        check_share_id(&self.share_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub at: Timestamp,
    pub ip: String,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareSummary {
    pub share_id: String,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
    pub read_once: bool,
    pub has_password: bool,
    pub total_size: u64,
    pub state: ShareState,
    pub opens: Vec<Open>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareList {
    pub shares: Vec<ShareSummary>,
    /// How many matching shares are not in `shares`, because the whole list would exceed
    /// [`MAX_SHARE_LIST_BYTES`]. `shares` is the newest-first prefix that fits.
    #[serde(default)]
    pub omitted: usize,
}

impl ShareList {
    pub fn validate(&self) -> Result<()> {
        self.shares.iter().try_for_each(|s| check_share_id(&s.share_id))
    }

    /// Bounds a list to [`MAX_SHARE_LIST_BYTES`]. `candidates` are the newest shares first and
    /// `total` is how many shares match in all. Keeps the longest whole prefix whose serialised
    /// list, carrying a truthful `omitted`, fits; the first summary that cannot fit ends the list.
    pub fn bounded(candidates: Vec<ShareSummary>, total: usize) -> Result<Self> {
        let mut kept = 0usize;
        let mut sum = 0usize;
        for candidate in &candidates {
            let text = serde_json::to_string(candidate).map_err(|_| bad("share summary"))?;
            // Exact size of `{"shares":[...],"omitted":N}`: 24 fixed bytes, the entries' JSON, one
            // comma between kept entries, and the digits of `omitted`.
            let omitted = total.saturating_sub(kept + 1);
            let size = 24 + sum + text.len() + kept + omitted_digits(omitted);
            if size > MAX_SHARE_LIST_BYTES {
                break;
            }
            sum += text.len();
            kept += 1;
        }
        Ok(Self { shares: candidates.into_iter().take(kept).collect(), omitted: total.saturating_sub(kept) })
    }
}

/// The digits in `n`'s decimal form, at least one.
fn omitted_digits(n: usize) -> usize {
    n.checked_ilog10().map_or(1, |d| d as usize + 1)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfoRequest {
    pub link_proof: String,
}

impl InfoRequest {
    pub fn validate(&self) -> Result<()> {
        Proof::parse(&self.link_proof).map(drop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfoResponse {
    pub header: Header,
    pub expires_at: Timestamp,
    pub read_once: bool,
    pub has_password: bool,
}

impl InfoResponse {
    /// Checks the header, which comes from a server the client does not trust.
    pub fn validate(&self) -> Result<()> {
        self.header.validate().map(drop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRequest {
    pub link_proof: String,
    pub open_proof: String,
}

impl ClaimRequest {
    pub fn validate(&self) -> Result<()> {
        Proof::parse(&self.link_proof)?;
        Proof::parse(&self.open_proof).map(drop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimResponse {
    pub claim_token: String,
    pub claim_expires_at: Timestamp,
}

impl ClaimResponse {
    pub fn validate(&self) -> Result<()> {
        check_token(&self.claim_token)
    }
}

/// Error codes (share-v1 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    Unauthorized,
    DeviceRevoked,
    Forbidden,
    WrongProof,
    NotFound,
    NotAvailable,
    Conflict,
    TooLarge,
    /// The device holds too much in unfinished uploads. Cancel or commit one.
    TooManyUploads,
    AllowanceExceeded,
    RateLimited,
    ServiceUnavailable,
}

impl ErrorCode {
    /// The HTTP status for this code.
    pub fn status(self) -> u16 {
        match self {
            ErrorCode::InvalidRequest => 400,
            ErrorCode::Unauthorized | ErrorCode::DeviceRevoked => 401,
            ErrorCode::Forbidden | ErrorCode::WrongProof => 403,
            ErrorCode::NotFound | ErrorCode::NotAvailable => 404,
            ErrorCode::Conflict => 409,
            ErrorCode::TooLarge => 413,
            ErrorCode::TooManyUploads | ErrorCode::AllowanceExceeded | ErrorCode::RateLimited => 429,
            ErrorCode::ServiceUnavailable => 503,
        }
    }
}

/// An error body. `attempts_remaining` appears only with `wrong_proof`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub error: ErrorCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts_remaining: Option<u32>,
}

impl ErrorBody {
    /// Checks that `attempts_remaining` appears exactly with `wrong_proof`.
    pub fn validate(&self) -> Result<()> {
        if (self.error == ErrorCode::WrongProof) != self.attempts_remaining.is_some() {
            return Err(bad("attempts_remaining must come with wrong_proof only"));
        }
        Ok(())
    }
}
