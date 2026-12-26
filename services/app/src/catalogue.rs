//! The signed Linchpin plugin catalogue (`plugin-catalogue-v1.md`).
//!
//! The app reads it only for the Available and review pages. An entry is not an approval. When the
//! catalogue is not reachable or a check fails, there are no entries and everything else continues.

use linchpin_plugin_contract::{Manifest, catalogue::verify_catalogue, sha256_hex};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const MAX_ENVELOPE: usize = 256 * 1024;
const MAX_MANIFESTS: usize = 64;
const MAX_REVISION: u64 = (1 << 53) - 1;

/// How long the app uses a good index before it asks again.
pub const KEEP: Duration = Duration::from_secs(5 * 60);
/// How long the app waits after a failure, so that a page load does not wait for the timeout each time.
pub const RETRY: Duration = Duration::from_secs(30);

/// Trusted public keys by key ID.
pub type Keys = BTreeMap<String, [u8; 32]>;

/// There is no catalogue that the app can trust now. The log has the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unavailable;

/// Gets the envelope bytes. The error text goes to the log only.
pub trait CatalogueSource: Send + Sync {
    fn fetch(&self) -> Result<Vec<u8>, &'static str>;
}

/// Reads the envelope over HTTPS without a credential or firm data.
pub struct HttpSource {
    url: String,
    agent: ureq::Agent,
}

impl HttpSource {
    pub fn new(url: &str) -> Result<Self, &'static str> {
        const MESSAGE: &str = "plugins.catalogue.url must be an https:// URL without a user name, password, query or fragment";
        let parsed = url::Url::parse(url).map_err(|_| MESSAGE)?;
        let plain = parsed.username().is_empty() && parsed.password().is_none() && parsed.query().is_none() && parsed.fragment().is_none();
        if parsed.scheme() != "https" || parsed.host_str().is_none() || !plain {
            return Err(MESSAGE);
        }
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(3)))
            .timeout_global(Some(Duration::from_secs(5)))
            .http_status_as_error(false)
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into();
        Ok(Self { url: parsed.into(), agent })
    }
}

impl CatalogueSource for HttpSource {
    fn fetch(&self) -> Result<Vec<u8>, &'static str> {
        let mut response = self.agent.get(&self.url).call().map_err(|_| "the server cannot be reached")?;
        if response.status().as_u16() != 200 {
            return Err("the server did not send a catalogue");
        }
        // One byte more than the limit, so that `Index::verify` sees and refuses a larger body.
        response.body_mut().with_config().limit(MAX_ENVELOPE as u64 + 1).read_to_vec().map_err(|_| "the answer cannot be read")
    }
}

/// Reads the `plugins.catalogue.keys` configuration.
pub fn parse_keys(configured: &BTreeMap<String, String>) -> Result<Keys, &'static str> {
    use base64::Engine as _;
    if configured.is_empty() {
        return Err("plugins.catalogue.keys must have at least one key");
    }
    configured
        .iter()
        .map(|(id, key)| {
            if !valid_key_id(id) {
                return Err("plugins.catalogue.keys has a key ID that is not valid");
            }
            let key = base64::engine::general_purpose::STANDARD.decode(key).ok().and_then(|key| key.try_into().ok());
            Ok((id.clone(), key.ok_or("each plugins.catalogue.keys value must be the base64 of a 32-byte Ed25519 public key")?))
        })
        .collect()
}

fn valid_key_id(id: &str) -> bool {
    let start = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    id.len() <= 64 && id.bytes().next().is_some_and(start) && id.bytes().all(|b| start(b) || matches!(b, b'.' | b'_' | b'-'))
}

pub struct Entry {
    /// The exact text that the digest covers.
    pub text: String,
    pub digest: String,
    pub manifest: Manifest,
}

/// A verified index.
pub struct Index {
    revision: u64,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    key_id: String,
    #[serde(borrow)]
    catalogue: &'a RawValue,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    schema: u32,
    revision: u64,
    manifests: Vec<String>,
}

/// Serde also reads a struct from an array, which the contract does not allow.
fn is_object(json: &[u8]) -> bool {
    json.trim_ascii_start().first() == Some(&b'{')
}

impl Index {
    /// Applies reader rules 1 to 4 of the contract. The signature is checked before the index is read.
    pub fn verify(raw: &[u8], keys: &Keys) -> Result<Self, &'static str> {
        use base64::Engine as _;
        if raw.len() > MAX_ENVELOPE {
            return Err("the envelope is too large");
        }
        let envelope: Envelope = serde_json::from_slice(raw).ok().filter(|_| is_object(raw)).ok_or("the envelope is not valid")?;
        let key = keys.get(&envelope.key_id).ok_or("the key is not known")?;
        let signature: [u8; 64] = base64::engine::general_purpose::STANDARD
            .decode(&envelope.signature)
            .ok()
            .and_then(|signature| signature.try_into().ok())
            .ok_or("the signature is not valid")?;
        let signed = envelope.catalogue.get().as_bytes();
        if !verify_catalogue(signed, &signature, key) {
            return Err("the signature is not valid");
        }
        let body: Body = serde_json::from_slice(signed).ok().filter(|_| is_object(signed)).ok_or("the index is not valid")?;
        if body.schema != 1 || !(1..=MAX_REVISION).contains(&body.revision) || body.manifests.len() > MAX_MANIFESTS {
            return Err("the index is not valid");
        }
        let mut packages = HashSet::new();
        let mut entries = Vec::with_capacity(body.manifests.len());
        for text in body.manifests {
            let manifest = Manifest::parse(text.as_bytes()).map_err(|_| "a manifest is not valid")?;
            if !packages.insert(manifest.id().to_owned()) {
                return Err("a package is in the index twice");
            }
            entries.push(Entry { digest: sha256_hex(text.as_bytes()), text, manifest });
        }
        Ok(Self { revision: body.revision, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find(&self, digest: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.digest == digest)
    }
}

type Answer = Result<Arc<Index>, Unavailable>;

#[derive(Default)]
struct Cache {
    /// The highest revision that this process accepted. A restart clears it.
    highest: u64,
    last: Option<(Instant, Answer)>,
}

pub struct Catalogue {
    source: Box<dyn CatalogueSource>,
    keys: Keys,
    keep: Duration,
    retry: Duration,
    cache: Mutex<Cache>,
}

impl Catalogue {
    pub fn new(source: Box<dyn CatalogueSource>, keys: Keys, keep: Duration, retry: Duration) -> Self {
        Self { source, keys, keep, retry, cache: Mutex::default() }
    }

    /// The current index. This can wait for the network, so do not call it on an async thread.
    pub fn current(&self) -> Answer {
        // One refresh at a time, so a late answer cannot replace a newer one. A request waits here only
        // when there is no usable answer in the cache, and at most for the timeout of the source.
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((read, answer)) = &cache.last {
            let lifetime = if answer.is_ok() { self.keep } else { self.retry };
            if read.elapsed() < lifetime {
                return answer.clone();
            }
        }
        let answer = self
            .source
            .fetch()
            .and_then(|raw| Index::verify(&raw, &self.keys))
            .and_then(|index| if index.revision < cache.highest { Err("the revision is too low") } else { Ok(Arc::new(index)) });
        let answer = match answer {
            Ok(index) => {
                cache.highest = index.revision;
                Ok(index)
            }
            Err(reason) => {
                log::warn!("plugin catalogue is not available: {reason}");
                Err(Unavailable)
            }
        };
        cache.last = Some((Instant::now(), answer.clone()));
        answer
    }
}
