//! The identity store: one SQLite database under the operator's data directory.
//! Phase A owns open, the migrations and the one-time bootstrap. Every mutation is
//! one write transaction, and the schema's own constraints backstop the application
//! checks: bootstrap-once rests on the singleton primary key and the email unique
//! index, not on check-then-insert logic.

use crate::clock::Clock;
use crate::error::AuthError;
use crate::{ids, validate};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroizing;

/// Migrations, in order. Entry `n` takes the database from version `n` to `n + 1`.
/// This module is the only place schema changes are defined (plan: one migration
/// authority).
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("schema_v2.sql"),
    include_str!("schema_v3.sql"),
    include_str!("schema_v4.sql"),
    include_str!("schema_v5.sql"),
    include_str!("schema_v6.sql"),
    include_str!("schema_v7.sql"),
    include_str!("schema_v8.sql"),
    include_str!("schema_v9.sql"),
    include_str!("schema_v10.sql"),
    include_str!("schema_v11.sql"),
    include_str!("schema_v12.sql"),
    include_str!("schema_v13.sql"),
];

/// The email-code challenge, verification and session core (#183).
pub mod challenge;
pub mod mail_change;

/// The new-device notice queue and its delivery worker (#183, plan D6).
pub mod notice;

/// Membership administration: create, disable and re-enable staff (#184).
pub mod membership;

/// Passkey registration, sign-in, removal and administrator recovery (#185).
pub mod passkey;

/// One-time sign-in link for the first administrator (ADR 0012 amendment).
pub mod bootstrap_link;

/// Installation identity, audience-bound delegation, service credentials and
/// the online admission check (ADR 0013).
pub mod admission;

/// The database file name inside the data directory.
const DATABASE_FILE: &str = "auth.db";

/// The code/CSRF HMAC key file, beside the database and outside SQLite (plan
/// D3): generated once, owner-only, loaded on every open. Loss of the key
/// invalidates pending codes, not firm membership.
const HMAC_KEY_FILE: &str = "code-hmac.key";

/// 256 bits of HMAC key material.
const HMAC_KEY_BYTES: usize = 32;

/// A firm user record. Phase A only ever creates the first administrator.
#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub active: bool,
    pub is_admin: bool,
    pub created_at: i64,
}

/// Row counts across the identity tables, for the CLI report and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub firms: i64,
    pub users: i64,
    pub admins: i64,
    pub audit_events: i64,
}

/// The resume-relevant identity rows, read together by [`Store::resume_snapshot`].
#[derive(Debug, Clone)]
pub struct ResumeSnapshot {
    pub counts: Counts,
    pub user: Option<UserRecord>,
    pub installation_id: Option<String>,
}

/// The identity store. Not `Clone`: concurrent bootstraps each open their own
/// connection, which is exactly how the competing-bootstrap invariant is proven.
pub struct Store {
    conn: Connection,
    clock: Arc<dyn Clock>,
    /// The challenge HMAC key, zeroized on drop. Lives outside SQLite so a
    /// copied database alone cannot enumerate the code space offline.
    hmac_key: Zeroizing<Vec<u8>>,
    /// The audiences and operations this service admits. Built-in by default.
    registry: Arc<admission::Registry>,
    /// Ordinary stores share the directory lock; fresh initialization holds it exclusively.
    _data_lock: std::fs::File,
}

impl Store {
    /// Opens (and migrates) the identity database inside `data_dir`, creating the
    /// directory and database file owner-only when they do not exist yet. The
    /// HMAC key file is created on first open and reloaded on every restart;
    /// any unsafe or unusable key file fails the open.
    pub fn open(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuthError> {
        let dir = prepare_data_dir(data_dir)?;
        let lock = std::fs::File::open(&dir).map_err(|_| AuthError::DataDirectory("cannot open the data directory"))?;
        lock.try_lock_shared().map_err(|_| AuthError::DataDirectory("initialization is in progress; retry after it finishes"))?;
        Self::open_prepared(dir, clock, false, lock)
    }

    fn open_prepared(dir: PathBuf, clock: Arc<dyn Clock>, fresh: bool, lock: std::fs::File) -> Result<Self, AuthError> {
        let db_path = dir.join(DATABASE_FILE);
        prepare_database_file(&db_path)?;
        prepare_journal_sidecars(&db_path)?;
        let mut conn = Connection::open(&db_path)?;
        // The busy timeout lets independent connections (competing bootstraps now,
        // the service and admin commands later) serialize on SQLite's own write lock.
        // WAL is a serving-era decision (#183): flipping journal mode here returns
        // SQLITE_BUSY immediately under competing first opens, so Phase A keeps the
        // default journal and one serialized write transaction at a time.
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")?;
        // Key first: a bad key file fails the open before any schema write.
        let hmac_key = load_or_create_hmac_key(&mut conn, &dir, fresh)?;
        migrate(&mut conn)?;
        Ok(Self { conn, clock, hmac_key, registry: Arc::new(admission::Registry::builtin()), _data_lock: lock })
    }

    /// Opens a store that setup already created. A mistyped or empty directory
    /// fails without creating anything, so it stays usable for `fresh-init`.
    pub fn open_existing(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuthError> {
        let dir = verify_existing_data_dir(data_dir)?;
        verify_existing_database_file(&dir.join(DATABASE_FILE))?;
        Self::open(&dir, clock)
    }

    /// Opens an empty directory and reserves it against other Auth store opens.
    /// The advisory lock cannot prevent unrelated processes changing the directory;
    /// the caller must protect the directory and ancestors from such changes.
    /// A failed or interrupted open can leave files; a retry refuses them.
    pub fn open_fresh(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuthError> {
        let dir = prepare_data_dir(data_dir)?;
        let lock = std::fs::File::open(&dir).map_err(|_| AuthError::DataDirectory("cannot open the data directory"))?;
        lock.try_lock().map_err(|_| AuthError::DataDirectory("the data directory is in use"))?;
        if std::fs::read_dir(&dir).map_err(|_| AuthError::DataDirectory("cannot inspect the data directory"))?.next().is_some() {
            return Err(AuthError::NotFresh);
        }
        let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(DATABASE_FILE)).map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists { AuthError::NotFresh } else { AuthError::DataDirectory("cannot create the database file") }
        })?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|_| AuthError::DataDirectory("cannot protect the database file"))?;
        Self::open_prepared(dir, clock, true, lock)
    }

    /// Opens an existing store for read-only recovery inspection. Unlike `open`
    /// it creates nothing — no data directory, database or HMAC key — never
    /// migrates, and requires the database to be at exactly the current schema
    /// version. A missing path, database or key, or any other schema version,
    /// fails closed without writing. Used by `resume-init`, which must not
    /// bootstrap identity from a mistyped path.
    pub fn open_existing_read_only(data_dir: &Path, clock: Arc<dyn Clock>) -> Result<Self, AuthError> {
        let dir = verify_existing_data_dir(data_dir)?;
        let lock = std::fs::File::open(&dir).map_err(|_| AuthError::DataDirectory("cannot open the data directory"))?;
        lock.try_lock_shared().map_err(|_| AuthError::DataDirectory("initialization is in progress; retry after it finishes"))?;
        let db_path = dir.join(DATABASE_FILE);
        verify_existing_database_file(&db_path)?;
        let conn = Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if usize::try_from(version).ok() != Some(MIGRATIONS.len()) {
            return Err(AuthError::DataDirectory("the store is not at the current schema version"));
        }
        let hmac_key = read_existing_hmac_key(&dir)?;
        Ok(Self { conn, clock, hmac_key, registry: Arc::new(admission::Registry::builtin()), _data_lock: lock })
    }

    /// Replaces the audience registry. Each product registers its own audience
    /// and operations; the admission model itself is shared.
    pub fn with_registry(mut self, registry: admission::Registry) -> Self {
        self.registry = Arc::new(registry);
        self
    }

    /// Creates the firm, the first active administrator and the bootstrap audit
    /// event in one write transaction. Refuses — without changing any row — when a
    /// firm or administrator already exists, including when another connection wins
    /// the race. The command never opens a network listener; this is the only write
    /// path of Phase A.
    pub fn bootstrap(&mut self, email: &str, display_name: &str) -> Result<UserRecord, AuthError> {
        let email = validate::email(email)?;
        let display_name = validate::display_name(display_name)?;
        let id = ids::random_id()?;
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let firms: i64 = tx.query_row("SELECT COUNT(*) FROM firm", [], |row| row.get(0))?;
        let admins: i64 = tx.query_row("SELECT COUNT(*) FROM users WHERE is_admin = 1", [], |row| row.get(0))?;
        if firms > 0 || admins > 0 {
            // The transaction drops here: nothing was written, not even an audit row.
            return Err(AuthError::AlreadyBootstrapped);
        }
        let user = insert_bootstrap(&tx, id, email, display_name, now)?;
        tx.commit()?;
        Ok(user)
    }

    /// Initializes both identities, or leaves every row untouched. Any existing
    /// row, including retained SQLite sequence evidence, makes the state ambiguous.
    pub fn fresh_init(&mut self, email: &str, display_name: &str) -> Result<String, AuthError> {
        let email = validate::email(email)?;
        let display_name = validate::display_name(display_name)?;
        let user_id = ids::random_id()?;
        let installation_id = format!("lpa_{}", ids::random_id()?);
        let now = self.clock.now();
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
            let tables = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for table in tables {
                let name = table?.replace('"', "\"\"");
                let occupied: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM \"{name}\")"), [], |row| row.get(0))?;
                if occupied {
                    return Err(AuthError::NotFresh);
                }
            }
        }
        insert_bootstrap(&tx, user_id, email, display_name, now)?;
        admission::insert_installation(&tx, &installation_id, now)?;
        tx.commit()?;
        Ok(installation_id)
    }

    /// Records validated configuration loading before serving, including an
    /// operator's RP/origin change on restart. No configuration value is logged.
    pub fn record_configuration_loaded(&mut self) -> Result<(), AuthError> {
        self.conn
            .execute("INSERT INTO audit_events (at, event, outcome) VALUES (?1, 'configuration_loaded', 'succeeded')", params![self.clock.now()])?;
        Ok(())
    }

    /// Records one audit event with fixed labels and no actor or subject. This is
    /// the high-severity audit path for an emergency public-bind override. Labels are fixed phrases and
    /// the caller must never pass personal data, codes or tokens.
    pub fn record_public_bind_override(&mut self) -> Result<(), AuthError> {
        let now = self.clock.now();
        self.conn.execute(
            "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id, severity) \
             VALUES (?1, 'public_bind_override', 'applied', NULL, NULL, 'high')",
            params![now],
        )?;
        Ok(())
    }

    /// Row counts across the identity tables.
    pub fn counts(&self) -> Result<Counts, AuthError> {
        self.conn
            .query_row(
                "SELECT \
                 (SELECT COUNT(*) FROM firm), \
                 (SELECT COUNT(*) FROM users), \
                 (SELECT COUNT(*) FROM users WHERE is_admin = 1), \
                 (SELECT COUNT(*) FROM audit_events)",
                [],
                |row| Ok(Counts { firms: row.get(0)?, users: row.get(1)?, admins: row.get(2)?, audit_events: row.get(3)? }),
            )
            .map_err(AuthError::from)
    }

    /// The first user row, if any. Phase A stores at most the bootstrap administrator.
    pub fn first_user(&self) -> Result<Option<UserRecord>, AuthError> {
        let mut stmt =
            self.conn.prepare("SELECT id, email, display_name, active, is_admin, created_at FROM users ORDER BY created_at, id LIMIT 1")?;
        let mut rows = stmt.query([])?;
        match rows.next()? {
            Some(row) => Ok(Some(user_from_row(row)?)),
            None => Ok(None),
        }
    }

    /// Reads the counts, the first user and the installation id in one deferred
    /// transaction, so `resume-init` cannot see a torn state if a writer commits
    /// between the individual reads. The transaction takes a read lock for the
    /// whole snapshot; the store is opened read-only for this path.
    pub fn resume_snapshot(&self) -> Result<ResumeSnapshot, AuthError> {
        let tx = self.conn.unchecked_transaction()?;
        let counts = tx.query_row(
            "SELECT \
             (SELECT COUNT(*) FROM firm), \
             (SELECT COUNT(*) FROM users), \
             (SELECT COUNT(*) FROM users WHERE is_admin = 1), \
             (SELECT COUNT(*) FROM audit_events)",
            [],
            |row| Ok(Counts { firms: row.get(0)?, users: row.get(1)?, admins: row.get(2)?, audit_events: row.get(3)? }),
        )?;
        let user = {
            let mut stmt = tx.prepare("SELECT id, email, display_name, active, is_admin, created_at FROM users ORDER BY created_at, id LIMIT 1")?;
            let mut rows = stmt.query([])?;
            match rows.next()? {
                Some(row) => Some(user_from_row(row)?),
                None => None,
            }
        };
        let installation_id = tx.query_row("SELECT auth_installation_id FROM installation WHERE id = 1", [], |row| row.get(0)).optional()?;
        tx.commit()?;
        Ok(ResumeSnapshot { counts, user, installation_id })
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Release the directory lock now rather than leaving it to the open file
        // description's refcount. A concurrent `Command::spawn` forks a short-lived
        // child that copies this fd (posix_spawn/CLONE_VFORK) and references the same
        // open file description until it `exec`s, so closing our fd alone would leave
        // the flock held and a following open would spuriously read as "in progress".
        // `LOCK_UN` drops the lock from the description immediately.
        let _ = self._data_lock.unlock();
    }
}

fn user_from_row(row: &rusqlite::Row<'_>) -> Result<UserRecord, rusqlite::Error> {
    Ok(UserRecord {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        active: row.get::<_, i64>(3)? != 0,
        is_admin: row.get::<_, i64>(4)? != 0,
        created_at: row.get(5)?,
    })
}

fn insert_bootstrap(conn: &Connection, id: String, email: String, display_name: String, now: i64) -> Result<UserRecord, AuthError> {
    conn.execute("INSERT INTO firm (id, strict_new_device, created_at) VALUES ('firm', 0, ?1)", params![now])?;
    conn.execute(
        "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES (?1, 'firm', ?2, ?3, 1, 1, ?4)",
        params![id, email, display_name, now],
    )?;
    conn.execute(
        "INSERT INTO audit_events (at, event, outcome, actor_id, subject_id) VALUES (?1, 'bootstrap', 'succeeded', NULL, ?2)",
        params![now, id],
    )?;
    Ok(UserRecord { id, email, display_name, active: true, is_admin: true, created_at: now })
}

/// Applies pending migrations. Each entry is applied in one immediate transaction
/// with the version read inside it, so competing first opens serialize: whoever
/// commits version `n` first makes the loser re-read and skip.
fn migrate(conn: &mut Connection) -> Result<(), AuthError> {
    loop {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let version = usize::try_from(version).map_err(|_| AuthError::DataDirectory("database version is out of range"))?;
        if version > MIGRATIONS.len() {
            // A newer service wrote this database. Do not touch it.
            return Err(AuthError::DataDirectory("database was written by a newer service version"));
        }
        let Some(sql) = MIGRATIONS.get(version) else {
            // The database is at the newest version this service knows.
            return Ok(());
        };
        if version == 8 {
            let has_link_id: bool =
                tx.query_row("SELECT EXISTS (SELECT 1 FROM pragma_table_info('audit_events') WHERE name = 'link_id')", [], |row| row.get(0))?;
            if !has_link_id {
                tx.execute_batch("ALTER TABLE audit_events ADD COLUMN link_id TEXT;")?;
            }
        } else {
            tx.execute_batch(sql)?;
        }
        tx.execute_batch(&format!("PRAGMA user_version = {}", version + 1))?;
        tx.commit()?;
    }
}

/// Validates and prepares the data directory, returning the lexically
/// normalized absolute path the database lives under. Every existing ancestor
/// of the path is checked — a real directory, not group- or world-writable,
/// owned by the service user or root — and missing intermediates are created
/// owner-only. The final directory must additionally be owned by the service
/// user with owner-only permissions.
///
/// Trust limit: these are pathname checks. `rusqlite` opens the database by
/// path and exposes no descriptor-based open, so a concurrent attacker with
/// write access to an ancestor could still swap a component between a check
/// and the open. This pilot documents — and does not claim — race-free
/// protection against hostile concurrent filesystem mutation; the deployment
/// requirement is an operator-owned machine on a private network (ADR 0012),
/// not a hostile local account.
fn prepare_data_dir(raw: &Path) -> Result<PathBuf, AuthError> {
    resolve_data_dir(raw, true)
}

/// The read-only sibling of `prepare_data_dir`: the same absolute-path
/// normalization, ancestor, symlink, ownership and permission rules, but a
/// missing directory or intermediate fails instead of being created, so a
/// recovery open can never bootstrap a data directory.
fn verify_existing_data_dir(raw: &Path) -> Result<PathBuf, AuthError> {
    resolve_data_dir(raw, false)
}

/// Walks the normalized absolute path, checking every component. When
/// `create_missing` is set a missing component is created owner-only (the normal
/// open); otherwise a missing component fails the walk (the recovery open).
fn resolve_data_dir(raw: &Path, create_missing: bool) -> Result<PathBuf, AuthError> {
    if !raw.is_absolute() {
        return Err(AuthError::DataDirectory("path must be absolute"));
    }
    let normalized = normalize_absolute(raw)?;
    let mut walked = PathBuf::from("/");
    for component in normalized.components().skip(1) {
        walked.push(component);
        match std::fs::symlink_metadata(&walked) {
            Ok(meta) => check_ancestor_meta(&meta)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if !create_missing {
                    return Err(AuthError::DataDirectory("the data directory does not exist"));
                }
                match std::fs::DirBuilder::new().mode(0o700).create(&walked) {
                    Ok(()) => {
                        // Normalize explicitly: the umask can only tighten the
                        // request, but the re-check below must see the truth.
                        std::fs::set_permissions(&walked, std::fs::Permissions::from_mode(0o700))
                            .map_err(|_| AuthError::DataDirectory("cannot secure the data directory"))?;
                        let meta = std::fs::symlink_metadata(&walked).map_err(|_| AuthError::DataDirectory("cannot inspect the data directory"))?;
                        check_ancestor_meta(&meta)?;
                    }
                    // Lost a creation race: the winner is checked like any other entry.
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                        let meta = std::fs::symlink_metadata(&walked).map_err(|_| AuthError::DataDirectory("cannot inspect the data directory"))?;
                        check_ancestor_meta(&meta)?;
                    }
                    Err(_) => {
                        return Err(AuthError::DataDirectory("cannot create an ancestor of the data directory"));
                    }
                }
            }
            Err(_) => return Err(AuthError::DataDirectory("cannot inspect the data directory ancestors")),
        }
    }
    // The state directory itself is held to the strictest rules, independent
    // of what the walk above saw on the way down.
    let meta = std::fs::symlink_metadata(&walked).map_err(|_| AuthError::DataDirectory("cannot inspect the data directory"))?;
    check_data_dir_meta(&meta)?;
    Ok(walked)
}

/// Lexically resolves `.` and `..` components of an absolute path, so the walk
/// above checks the components the kernel will actually traverse (assuming no
/// symlinked ancestor, which the walk refuses).
fn normalize_absolute(path: &Path) -> Result<PathBuf, AuthError> {
    let mut normalized = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Prefix(_) => return Err(AuthError::DataDirectory("path must be absolute")),
        }
    }
    Ok(normalized)
}

/// The rules for every existing component of the data directory path.
fn check_ancestor_meta(meta: &std::fs::Metadata) -> Result<(), AuthError> {
    if meta.is_symlink() {
        return Err(AuthError::DataDirectory("no component of the data directory path may be a symlink"));
    }
    if !meta.is_dir() {
        return Err(AuthError::DataDirectory("every component of the data directory path must be a directory"));
    }
    if meta.permissions().mode() & 0o022 != 0 {
        return Err(AuthError::DataDirectory("no component of the data directory path may be group- or world-writable"));
    }
    let uid = meta.uid();
    if uid != rustix::process::geteuid().as_raw() && uid != 0 {
        return Err(AuthError::DataDirectory("every component of the data directory path must be owned by the service user or root"));
    }
    Ok(())
}

/// The rules for the state directory itself: like any component, but strictly
/// owned by the service user and never readable by anyone else.
fn check_data_dir_meta(meta: &std::fs::Metadata) -> Result<(), AuthError> {
    if meta.is_symlink() {
        return Err(AuthError::DataDirectory("path must not be a symlink"));
    }
    if !meta.is_dir() {
        return Err(AuthError::DataDirectory("path is not a directory"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(AuthError::DataDirectory("directory must be owner-only"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(AuthError::DataDirectory("directory must be owned by the service user"));
    }
    Ok(())
}

/// Creates the database file owner-only when missing (losing a creation race to
/// another connection is fine), and refuses one that exists as anything but a
/// regular, singly-linked, service-user-owned, owner-only file: a symlink or
/// hard link would redirect SQLite's reads and writes, and a foreign owner
/// could rewrite or replace the identity data. SQLite then opens the existing
/// file by path.
fn prepare_database_file(db: &Path) -> Result<(), AuthError> {
    match std::fs::symlink_metadata(db) {
        Ok(meta) => check_database_meta(&meta),
        Err(_) => match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(db) {
            Ok(file) => {
                drop(file);
                std::fs::set_permissions(db, std::fs::Permissions::from_mode(0o600))
                    .map_err(|_| AuthError::DataDirectory("cannot secure the database file"))?;
                let meta = std::fs::symlink_metadata(db).map_err(|_| AuthError::DataDirectory("cannot inspect the database file"))?;
                check_database_meta(&meta)
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                let meta = std::fs::symlink_metadata(db).map_err(|_| AuthError::DataDirectory("cannot inspect the database file"))?;
                check_database_meta(&meta)
            }
            Err(_) => Err(AuthError::DataDirectory("cannot create the database file")),
        },
    }
}

/// Requires an existing database file that passes the same regular,
/// singly-linked, service-user-owned, owner-only rules as
/// `prepare_database_file`, creating nothing. A missing file fails closed.
fn verify_existing_database_file(db: &Path) -> Result<(), AuthError> {
    let meta = std::fs::symlink_metadata(db).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            AuthError::DataDirectory("the database file does not exist")
        } else {
            AuthError::DataDirectory("cannot inspect the database file")
        }
    })?;
    check_database_meta(&meta)
}

/// The rollback-journal and WAL sidecars SQLite creates beside the database.
/// A planted symlink or hard link under one of these names would redirect
/// SQLite's writes, so an existing sidecar must be a regular, singly-linked,
/// service-user-owned file; its permissions are tightened to owner-only
/// (SQLite controls their creation mode, and the owner-only data directory
/// already gates reachability).
const JOURNAL_SIDECARS: [&str; 3] = ["auth.db-journal", "auth.db-wal", "auth.db-shm"];

fn prepare_journal_sidecars(db: &Path) -> Result<(), AuthError> {
    for name in JOURNAL_SIDECARS {
        let sidecar = db.with_file_name(name);
        match std::fs::symlink_metadata(&sidecar) {
            Ok(meta) => {
                check_sidecar_meta(&meta)?;
                match std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600)) {
                    Ok(()) => {}
                    // A concurrent SQLite commit can remove its rollback journal.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(_) => return Err(AuthError::DataDirectory("cannot secure a database sidecar file")),
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(AuthError::DataDirectory("cannot inspect a database sidecar file")),
        }
    }
    Ok(())
}

fn check_sidecar_meta(meta: &std::fs::Metadata) -> Result<(), AuthError> {
    if meta.is_symlink() {
        return Err(AuthError::DataDirectory("a database sidecar file must not be a symlink"));
    }
    if !meta.is_file() {
        return Err(AuthError::DataDirectory("a database sidecar file must be a regular file"));
    }
    // The count is 0 while a concurrent SQLite commit removes the file.
    if meta.nlink() > 1 {
        return Err(AuthError::DataDirectory("a database sidecar file must not be hard-linked"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(AuthError::DataDirectory("a database sidecar file must be owned by the service user"));
    }
    Ok(())
}

fn check_database_meta(meta: &std::fs::Metadata) -> Result<(), AuthError> {
    if meta.is_symlink() {
        return Err(AuthError::DataDirectory("database file must not be a symlink"));
    }
    if !meta.is_file() {
        return Err(AuthError::DataDirectory("database file must be a regular file"));
    }
    if meta.nlink() != 1 {
        return Err(AuthError::DataDirectory("database file must not be hard-linked"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(AuthError::DataDirectory("database file must be owned by the service user"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(AuthError::DataDirectory("database file must be owner-only"));
    }
    Ok(())
}

/// Loads the HMAC key file, creating it with fresh random material on first
/// open. Like the database file: a symlink or hard link would redirect reads
/// of the secret, a foreign owner could rewrite it, and loose permissions
/// would expose it — every one of those fails the open instead of being
/// repaired. Only a missing file triggers creation. The whole load-or-create
/// runs inside one immediate transaction on the database connection, so
/// competing opens serialize on SQLite's write lock: none can read a key
/// file mid-creation or use a key before it is persisted. Every successful
/// load, created or existing, fsyncs the file and its directory entry before
/// the transaction commits. A malformed
/// key (for example, left by a crash mid-write) fails closed and is never
/// regenerated. Key material lives in zeroizing memory from the first read or
/// fill onward, including on every error path.
fn load_or_create_hmac_key(conn: &mut Connection, dir: &Path, fresh: bool) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let key = if fresh { create_key_file(dir, &dir.join(HMAC_KEY_FILE))?.ok_or(AuthError::NotFresh)? } else { load_or_create_key_file(dir)? };
    tx.commit()?;
    Ok(key)
}

/// The key file half of `load_or_create_hmac_key`; the caller holds the write lock.
fn load_or_create_key_file(dir: &Path) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let path = dir.join(HMAC_KEY_FILE);
    let key = match std::fs::symlink_metadata(&path) {
        Ok(meta) => {
            check_key_file_meta(&meta)?;
            read_key_file(dir, &path)?
        }
        Err(error) if error.kind() == ErrorKind::NotFound => match create_key_file(dir, &path)? {
            Some(key) => key,
            None => {
                // Lost a creation race to a competing open: the winner's file
                // is checked and read like any other.
                let meta = std::fs::symlink_metadata(&path).map_err(|_| AuthError::DataDirectory("cannot inspect the HMAC key file"))?;
                check_key_file_meta(&meta)?;
                read_key_file(dir, &path)?
            }
        },
        Err(_) => return Err(AuthError::DataDirectory("cannot inspect the HMAC key file")),
    };
    if key.len() != HMAC_KEY_BYTES {
        return Err(AuthError::DataDirectory("HMAC key file has the wrong length"));
    }
    Ok(key)
}

/// Reads the existing key file into zeroizing memory. The metadata rules are
/// re-checked on the opened handle, not only on the path. The file is
/// persisted before any byte is read, so a key left unsynced by a crashed
/// creator is durable before it is used. At most one byte past the key length
/// is read, so an oversized file is never loaded whole, and the read buffer is
/// zeroized on every path.
fn read_key_file(dir: &Path, path: &Path) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let file = std::fs::File::open(path).map_err(|_| AuthError::DataDirectory("cannot read the HMAC key file"))?;
    let meta = file.metadata().map_err(|_| AuthError::DataDirectory("cannot inspect the HMAC key file"))?;
    check_key_file_meta(&meta)?;
    persist_key_file(dir, &file)?;
    read_key_bytes(file)
}

/// Reads at most one byte past the key length from an already-open, already
/// metadata-checked key file into zeroizing memory; the read buffer is zeroized
/// on every path.
fn read_key_bytes(file: std::fs::File) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let mut buf = Zeroizing::new([0u8; HMAC_KEY_BYTES + 1]);
    let mut filled = 0;
    let mut reader = file.take(buf.len() as u64);
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(AuthError::DataDirectory("cannot read the HMAC key file")),
        }
    }
    Ok(Zeroizing::new(buf[..filled].to_vec()))
}

/// Reads the existing HMAC key file for the read-only recovery open. The same
/// symlink, hard-link, ownership and permission rules as the normal load apply,
/// but a missing key fails closed and nothing is created, tightened or fsynced.
fn read_existing_hmac_key(dir: &Path) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let path = dir.join(HMAC_KEY_FILE);
    let meta = std::fs::symlink_metadata(&path).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            AuthError::DataDirectory("the HMAC key file does not exist")
        } else {
            AuthError::DataDirectory("cannot inspect the HMAC key file")
        }
    })?;
    check_key_file_meta(&meta)?;
    let file = std::fs::File::open(&path).map_err(|_| AuthError::DataDirectory("cannot read the HMAC key file"))?;
    let handle_meta = file.metadata().map_err(|_| AuthError::DataDirectory("cannot inspect the HMAC key file"))?;
    check_key_file_meta(&handle_meta)?;
    let key = read_key_bytes(file)?;
    if key.len() != HMAC_KEY_BYTES {
        return Err(AuthError::DataDirectory("HMAC key file has the wrong length"));
    }
    Ok(key)
}

/// Creates the key file with fresh random material and persists it; `Ok(None)`
/// when a competing open created the file first.
fn create_key_file(dir: &Path, path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, AuthError> {
    let mut key = Zeroizing::new(vec![0u8; HMAC_KEY_BYTES]);
    getrandom::fill(&mut key).map_err(|_| AuthError::Random)?;
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(None),
        Err(_) => return Err(AuthError::DataDirectory("cannot create the HMAC key file")),
    };
    file.write_all(&key).map_err(|_| AuthError::DataDirectory("cannot write the HMAC key file"))?;
    file.sync_all().map_err(|_| AuthError::DataDirectory("cannot persist the HMAC key file"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|_| AuthError::DataDirectory("cannot secure the HMAC key file"))?;
    persist_key_file(dir, &file)?;
    let meta = std::fs::symlink_metadata(path).map_err(|_| AuthError::DataDirectory("cannot inspect the HMAC key file"))?;
    check_key_file_meta(&meta)?;
    Ok(Some(key))
}

/// Makes the key file durable and its directory entry durable. Called on every
/// successful load, so no opener can use a key a crashed creator left unsynced.
/// The fsynced contents are not enough on their own: without a durable
/// directory entry a crash could leave the key file missing, and with it every
/// pending code it protects.
fn persist_key_file(dir: &Path, file: &std::fs::File) -> Result<(), AuthError> {
    file.sync_all().map_err(|_| AuthError::DataDirectory("cannot persist the HMAC key file"))?;
    std::fs::File::open(dir).and_then(|handle| handle.sync_all()).map_err(|_| AuthError::DataDirectory("cannot persist the data directory"))
}

/// The rules for the existing HMAC key file, mirroring the database file's.
fn check_key_file_meta(meta: &std::fs::Metadata) -> Result<(), AuthError> {
    if meta.is_symlink() {
        return Err(AuthError::DataDirectory("HMAC key file must not be a symlink"));
    }
    if !meta.is_file() {
        return Err(AuthError::DataDirectory("HMAC key file must be a regular file"));
    }
    if meta.nlink() != 1 {
        return Err(AuthError::DataDirectory("HMAC key file must not be hard-linked"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(AuthError::DataDirectory("HMAC key file must be owned by the service user"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(AuthError::DataDirectory("HMAC key file must be owner-only"));
    }
    Ok(())
}

#[cfg(test)]
mod drop_lock {
    use super::*;

    /// A dropped `Store` must release its directory lock at once, not when the last
    /// duplicate of its open file description closes: a concurrent `Command::spawn`
    /// forks a child that copies the lock fd and holds the description until it
    /// `exec`s. `try_clone` shares the description the same way, so this pins the
    /// drop-releases-the-lock invariant without depending on that race.
    #[test]
    fn dropping_a_store_releases_the_directory_lock_despite_a_shared_description() {
        // The store only accepts a data directory whose ancestors are clean, so the
        // session-private base is the one a temporary root can live under; elsewhere
        // (no /run/user) the invariant cannot be exercised and is skipped.
        let base = PathBuf::from(format!("/run/user/{}", rustix::process::geteuid().as_raw()));
        let root = match tempfile::tempdir_in(&base) {
            Ok(root) => root,
            Err(_) => return,
        };
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let data = root.path().join("data");
        let clock = Arc::new(crate::clock::ManualClock::new(0));
        let store = Store::open_fresh(&data, clock.clone()).unwrap();
        let shared = store._data_lock.try_clone().unwrap();
        drop(store);
        assert!(Store::open(&data, clock).is_ok(), "the lock is released the moment the Store drops");
        drop(shared);
    }
}

#[cfg(test)]
mod tests {
    use super::check_sidecar_meta;

    #[test]
    fn a_sidecar_can_vanish_during_the_check_but_not_have_a_second_name() {
        let dir = tempfile::tempdir().unwrap();
        let (path, other) = (dir.path().join("auth.db-journal"), dir.path().join("other"));
        let file = std::fs::File::create(&path).unwrap();
        std::fs::hard_link(&path, &other).unwrap();
        assert!(check_sidecar_meta(&file.metadata().unwrap()).is_err());
        std::fs::remove_file(&other).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(check_sidecar_meta(&file.metadata().unwrap()).is_ok());
    }
}
