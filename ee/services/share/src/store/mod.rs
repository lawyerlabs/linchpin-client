//! SQLite metadata and the rules on it. One connection behind a mutex: every operation is one
//! `BEGIN IMMEDIATE` transaction, so checks and writes cannot interleave with another request.
//! The hot paths still use single atomic statements (spec §6.5), so the rules hold if the
//! connection model changes later.

mod admin;
mod credentials;
mod entitlement;
mod limits;
mod public;
mod shares;
mod staff;
mod sweep;
mod usage;
mod verification;

pub use admin::{AddLinkedOutcome, DeviceInfo, EnrolCode, EventKind, EventRow, SenderInfo, SenderLink, SenderPage};
pub use credentials::TokenPair;
pub use entitlement::PlanStatus;
pub use limits::LIMIT_NAMES;
pub use public::{CLAIM_TTL, ClaimOutcome, ObjectRead, ShareInfo};
pub(crate) use shares::prepare_create;
pub use shares::{CreateOutcome, PartPlan};
pub(crate) use staff::Staff;
pub use sweep::{DEFAULT_RETENTION_DAYS, MAX_RETENTION_DAYS, UNCOMMITTED_TTL};
pub use usage::{ShareUsage, ShareUsageModules};

use crate::ApiError;
use crate::blob::Blobs;
use crate::clock::Clock;
use crate::config::Limits;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::{ErrorCode, Timestamp, Token};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// The contract's bound from a check's send to the write transaction that depends on it.
pub const GATE: Duration = Duration::from_millis(2000);

/// Why a gated write did not commit: its check outlived [`GATE`], or the store failed.
#[derive(Debug)]
pub enum Gated {
    Expired,
    Failed(ApiError),
}

impl From<ApiError> for Gated {
    fn from(e: ApiError) -> Self {
        Gated::Failed(e)
    }
}

/// Migrations, in order. Entry `n` takes the database from version `n` to `n + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("schema2.sql"),
    include_str!("schema3.sql"),
    include_str!("schema4.sql"),
    include_str!("schema5.sql"),
    include_str!("schema6.sql"),
    include_str!("schema7.sql"),
    include_str!("schema8.sql"),
];

pub type Result<T> = std::result::Result<T, ApiError>;

#[derive(Clone)]
pub struct Store {
    plan: Option<Arc<usage::PlanAuthority>>,
    conn: Arc<Mutex<Connection>>,
    clock: Arc<dyn Clock>,
    /// `None` for the admin commands, which work on the database only.
    blobs: Option<Blobs>,
    /// The limits the service started with, before the firm's stored changes.
    base: Arc<Limits>,
    /// `base` with the stored changes applied. The sweeper reloads it.
    limits: Arc<RwLock<Limits>>,
}

impl Store {
    /// Opens (and migrates) the database file, and the blob folder.
    pub fn open(db: &Path, blobs: &Path, clock: Arc<dyn Clock>, limits: Limits) -> Result<Self> {
        Self::with_connection(Connection::open(db)?, Some(blobs), clock, limits)
    }

    /// Opens (and migrates) the database file without the blob folder. The admin commands use
    /// this: they never touch ciphertext.
    pub fn open_database(db: &Path, clock: Arc<dyn Clock>) -> Result<Self> {
        Self::with_connection(Connection::open(db)?, None, clock, Limits::default())
    }

    /// A store on an in-memory database, for tests.
    pub fn open_in_memory(blobs: &Path, clock: Arc<dyn Clock>, limits: Limits) -> Result<Self> {
        Self::with_connection(Connection::open_in_memory()?, Some(blobs), clock, limits)
    }

    fn with_connection(mut conn: Connection, blobs: Option<&Path>, clock: Arc<dyn Clock>, base: Limits) -> Result<Self> {
        // WAL and a busy timeout let the admin commands use the database while the service runs.
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")?;
        migrate(&mut conn)?;
        let mut limits = base.clone();
        limits::apply_stored(&conn, &mut limits)?;
        let blobs = blobs.map(|b| Blobs::open(b.to_path_buf())).transpose()?;
        Ok(Self { plan: None, conn: Arc::new(Mutex::new(conn)), clock, blobs, base: Arc::new(base), limits: Arc::new(RwLock::new(limits)) })
    }

    /// The store's clock, in Unix seconds.
    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    /// The limits in force now.
    pub fn limits(&self) -> Limits {
        self.limits.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn blobs(&self) -> Result<&Blobs> {
        self.blobs.as_ref().ok_or_else(|| {
            log::error!("blob folder not open");
            ApiError(ErrorCode::ServiceUnavailable)
        })
    }

    /// Removes a share's ciphertext after the transaction that purged it has committed. If the
    /// folder cannot be removed now, the sweeper removes it later.
    fn remove_ciphertext(&self, ids: &[String]) {
        let Some(blobs) = &self.blobs else { return };
        for id in ids {
            if let Ok(id) = ShareId::parse(id)
                && let Err(e) = blobs.remove_share(&id)
            {
                log::error!("blob cleanup failed: {:?}", e.kind());
            }
        }
    }

    /// Runs `f` in one deferred, read-only transaction: one consistent snapshot that takes no
    /// write lock, so the service can keep writing while a long read runs.
    fn read<T, E: From<ApiError>>(&self, f: impl FnOnce(&Transaction<'_>) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred).map_err(ApiError::from)?;
        f(&tx)
    }

    /// Runs `f` in one immediate transaction. An `Err` rolls everything back.
    fn tx<T>(&self, f: impl FnOnce(&Transaction<'_>, i64) -> Result<T>) -> Result<T> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Use the time at write admission, after waiting on other database connections.
        let out = f(&tx, self.clock.now())?;
        tx.commit()?;
        Ok(out)
    }

    /// Like [`Store::tx`], for management writes. The gate is checked after the immediate
    /// transaction starts, before `f` reads the target, so a slow wait for the lock cannot let an
    /// expired check write. `sent` is when the `effect` check was sent.
    fn tx_gated<T>(&self, sent: Instant, f: impl FnOnce(&Transaction<'_>, i64) -> Result<T>) -> std::result::Result<T, Gated> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| Gated::Failed(e.into()))?;
        if sent.elapsed() > GATE {
            return Err(Gated::Expired);
        }
        let out = f(&tx, self.clock.now())?;
        tx.commit().map_err(|e| Gated::Failed(e.into()))?;
        Ok(out)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > MIGRATIONS.len() {
        // A newer service wrote this database. Do not touch it.
        log::error!("database version {version} is newer than this service ({})", MIGRATIONS.len());
        return Err(ErrorCode::ServiceUnavailable.into());
    }
    for (n, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", n + 1))?;
        tx.commit()?;
    }
    Ok(())
}

/// Drops a share's ciphertext records and keeps its ID from being used again. The caller removes
/// the files with [`Store::remove_ciphertext`] once the transaction commits.
pub(crate) fn purge_ciphertext(tx: &Transaction<'_>, now: i64, id: &str) -> Result<()> {
    for table in ["share_parts", "share_objects"] {
        tx.execute(&format!("DELETE FROM {table} WHERE share_id = ?1"), [id])?;
    }
    tx.execute("INSERT OR IGNORE INTO tombstones (share_id, purged_at) VALUES (?1, ?2)", rusqlite::params![id, now])?;
    Ok(())
}

pub(crate) fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

pub(crate) fn token_hash(token: &Token) -> Vec<u8> {
    sha256(token.as_bytes())
}

pub(crate) fn ts(secs: i64) -> Result<Timestamp> {
    Timestamp::from_unix(secs).ok_or_else(|| ErrorCode::ServiceUnavailable.into())
}

/// A random identifier: `prefix` and 128 random bits in hex.
pub(crate) fn new_id(prefix: &str) -> Result<String> {
    let mut b = [0u8; 16];
    linchpin_share_workflow::os_random(&mut b).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
    Ok(format!("{prefix}_{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()))
}
