//! Start-up configuration and the limits of spec §6.6.

use crate::net::IpNet;
use axum::http::Uri;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

const MIB: u64 = 1 << 20;

/// Limits the firm can change. The defaults are the spec's.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Longest expiry a sender can ask for. The admin can only lower it.
    pub max_expiry_secs: u64,
    /// Most ciphertext bytes in one share.
    pub max_share_bytes: u64,
    /// Most uncommitted shares one device can hold.
    pub max_uncommitted_shares: u32,
    /// Most uncommitted part bytes one device can hold.
    pub max_uncommitted_bytes: u64,
    /// Wrong passwords before a share locks.
    pub max_wrong_attempts: u32,
    /// Public requests one client address (an IPv6 /64) may make in one minute.
    pub public_requests_per_minute: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_expiry_secs: 2_592_000,
            // 100 MiB of plaintext plus a 1 MiB note, with tags and the manifest.
            max_share_bytes: 102 * MIB,
            max_uncommitted_shares: 3,
            max_uncommitted_bytes: 300 * MIB,
            max_wrong_attempts: 10,
            public_requests_per_minute: 120,
        }
    }
}

impl Limits {
    /// The value of the named limit, for the admin commands.
    pub fn value(&self, name: &str) -> Option<u64> {
        Some(match name {
            "max_expiry_secs" => self.max_expiry_secs,
            "max_share_bytes" => self.max_share_bytes,
            "max_wrong_attempts" => u64::from(self.max_wrong_attempts),
            "public_requests_per_minute" => u64::from(self.public_requests_per_minute),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub db: PathBuf,
    pub blobs: PathBuf,
    pub listen: SocketAddr,
    /// Optional recipient-only socket; the combined socket must then be loopback.
    pub recipient_listen: Option<SocketAddr>,
    pub public_url: String,
    /// Proxies whose `X-Forwarded-For` is believed (spec §6.9). Empty: the socket address is
    /// the client.
    pub trusted_proxies: Vec<IpNet>,
    /// The compiled viewer module (spec §10.2): `viewer.js` and `viewer_bg.wasm`.
    pub viewer_dir: PathBuf,
    pub plan_config: Option<PathBuf>,
    pub plan_management_config: Option<PathBuf>,
    /// The private sender management listener (share-admin-proposed §Operation matrix).
    pub sender_management_config: Option<PathBuf>,
    /// The private staff share listener (share-admin-proposed; staff-operations.md). Unset: no staff routes.
    pub staff_config: Option<PathBuf>,
}

/// The public URL must be `https://`. The one exception is a literal loopback address, for tests.
pub fn check_public_url(url: &str) -> Result<(), String> {
    let uri: Uri = url.parse().map_err(|_| "--public-url is not a valid URL".to_string())?;
    let authority = uri.authority().ok_or("--public-url needs a host")?;
    if authority.as_str().contains('@') {
        return Err("--public-url must not carry credentials".into());
    }
    if uri.query().is_some() || !matches!(uri.path(), "" | "/") {
        return Err("--public-url must be an origin: scheme and host only".into());
    }
    let host = uri.host().unwrap_or_default();
    match uri.scheme_str() {
        Some("https") if !host.is_empty() => Ok(()),
        Some("http") => {
            let literal = host.trim_start_matches('[').trim_end_matches(']');
            match literal.parse::<IpAddr>() {
                Ok(ip) if ip.is_loopback() => Ok(()),
                _ => Err("--public-url must use https:// (http:// only for a literal loopback address)".into()),
            }
        }
        _ => Err("--public-url must use https:// (http:// only for a literal loopback address)".into()),
    }
}

pub const USAGE: &str =
    "usage: share-server serve --db FILE --blobs DIR --listen ADDR --public-url URL --viewer-dir DIR [--recipient-listen ADDR] [--trusted-proxy ADDR[/BITS]]... [--plan-config FILE] [--plan-management-config FILE] [--sender-management-config FILE] [--staff-config FILE]
       share-server admin --db FILE COMMAND (share-server admin --help lists the commands)";

/// Parses `serve` arguments (everything after the program name).
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Config, String> {
    let mut args = args.into_iter();
    if args.next().as_deref() != Some("serve") {
        return Err(USAGE.into());
    }
    let (mut db, mut blobs, mut listen, mut public_url, mut viewer_dir) = (None, None, None, None, None);
    let mut recipient_listen = None;
    let mut plan_config = None;
    let mut plan_management_config = None;
    let mut sender_management_config = None;
    let mut staff_config = None;
    let mut trusted_proxies = Vec::new();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--db" => db = Some(PathBuf::from(value)),
            "--blobs" => blobs = Some(PathBuf::from(value)),
            "--listen" => listen = Some(value.parse::<SocketAddr>().map_err(|_| "--listen is not an address:port".to_string())?),
            "--recipient-listen" if recipient_listen.is_none() => {
                recipient_listen = Some(value.parse::<SocketAddr>().map_err(|_| "--recipient-listen is not an address:port".to_string())?);
            }
            "--public-url" => public_url = Some(value),
            "--viewer-dir" => viewer_dir = Some(PathBuf::from(value)),
            "--plan-config" if plan_config.is_none() => plan_config = Some(PathBuf::from(value)),
            "--plan-management-config" if plan_management_config.is_none() => plan_management_config = Some(PathBuf::from(value)),
            "--sender-management-config" if sender_management_config.is_none() => sender_management_config = Some(PathBuf::from(value)),
            "--staff-config" if staff_config.is_none() => staff_config = Some(PathBuf::from(value)),
            "--trusted-proxy" => trusted_proxies.push(IpNet::parse(&value).ok_or("--trusted-proxy is not an address or ADDR/BITS block")?),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    let public_url = public_url.ok_or("--public-url is required")?;
    check_public_url(&public_url)?;
    let listen = listen.ok_or("--listen is required")?;
    if let Some(recipient) = recipient_listen {
        if !listen.ip().is_loopback() {
            return Err("--listen must be loopback with --recipient-listen".into());
        }
        if recipient.ip().is_unspecified() || recipient.port() == 0 || recipient == listen {
            return Err("--recipient-listen must be a concrete, distinct address with a nonzero port".into());
        }
    }
    Ok(Config {
        db: db.ok_or("--db is required")?,
        blobs: blobs.ok_or("--blobs is required")?,
        listen,
        recipient_listen,
        public_url,
        trusted_proxies,
        viewer_dir: viewer_dir.ok_or("--viewer-dir is required")?,
        plan_config,
        plan_management_config,
        sender_management_config,
        staff_config,
    })
}

/// Operator-owned public verification configuration. The ID is provisioned
/// out of band and never inferred from the public origin or a staff session.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanConfig {
    deployment_id: String,
    keys: BTreeMap<String, String>,
}

pub fn bind_plan(store: crate::store::Store, path: &std::path::Path) -> Result<crate::store::Store, &'static str> {
    const LIMIT: u64 = 8192;
    let mut data = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(LIMIT + 1).read_to_end(&mut data)).map_err(|_| "cannot read plan configuration")?;
    if data.len() as u64 > LIMIT {
        return Err("plan configuration is too large");
    }
    let config: PlanConfig = serde_json::from_slice(&data).map_err(|_| "invalid plan configuration")?;
    let keys = config
        .keys
        .into_iter()
        .map(|(id, key)| {
            let key = URL_SAFE_NO_PAD.decode(key).map_err(|_| "invalid plan verification key")?;
            Ok((id, key.try_into().map_err(|_| "invalid plan verification key length")?))
        })
        .collect::<Result<_, &'static str>>()?;
    store.with_plan_authority(config.deployment_id, keys).map_err(|_| "invalid plan deployment ID")
}
