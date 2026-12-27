//! Phase A behaviour tests: the durable identity store, the data-directory
//! contract and the `bootstrap` CLI. All identities are synthetic
//! `example.invalid` addresses, all storage lives in temporary directories and
//! time is injected.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use linchpin_auth_server::clock::ManualClock;
use linchpin_auth_server::error::AuthError;
use linchpin_auth_server::store::membership::ActorProof;
use linchpin_auth_server::store::{Counts, Store};

const T0: i64 = 1_800_000_000;

/// A base directory whose whole ancestor chain passes the store's safety walk:
/// real directories, not group- or world-writable, owned by the test user or
/// root. The system temp directories are world-writable and are rightly
/// refused as ancestors, so the harness probes purpose-made or session-private
/// candidates and uses the first clean one.
fn temp_base() -> PathBuf {
    let mut candidates = Vec::new();
    if let Some(target) = std::env::var_os("CARGO_TARGET_TMPDIR") {
        candidates.push(PathBuf::from(target));
    }
    candidates.push(PathBuf::from(format!("/run/user/{}", rustix::process::geteuid().as_raw())));
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home));
    }
    for base in candidates {
        let mut clean = base.is_absolute();
        let mut walked = PathBuf::from("/");
        for component in base.components().skip(1) {
            walked.push(component);
            match std::fs::symlink_metadata(&walked) {
                Ok(meta)
                    if meta.is_dir()
                        && !meta.is_symlink()
                        && meta.permissions().mode() & 0o022 == 0
                        && (meta.uid() == rustix::process::geteuid().as_raw() || meta.uid() == 0) => {}
                _ => {
                    clean = false;
                    break;
                }
            }
        }
        if clean {
            return base;
        }
    }
    panic!("no candidate test base has a clean ancestor chain");
}

/// A temporary, owner-only directory under a clean base. The default tempdir
/// mode follows the process umask, so the tests tighten the root first, like
/// an operator would.
fn temp_root() -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(temp_base()).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

/// A store in a temporary directory with a movable clock.
struct Harness {
    _dir: tempfile::TempDir,
    /// The data directory, a subdir of the owner-only root.
    data: std::path::PathBuf,
    store: Store,
}

fn harness() -> Harness {
    let dir = temp_root();
    let data = dir.path().join("data");
    let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
    Harness { _dir: dir, data, store }
}

fn counts(firms: i64, users: i64, admins: i64, audit_events: i64) -> Counts {
    Counts { firms, users, admins, audit_events }
}

fn file_mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn first_bootstrap_creates_exactly_one_firm_admin_and_audit() {
    let mut h = harness();
    assert_eq!(h.store.counts().unwrap(), counts(0, 0, 0, 0));
    let admin = h.store.bootstrap("ada@example.invalid", "Ada Lovelace").unwrap();
    assert_eq!(admin.email, "ada@example.invalid");
    assert!(admin.active && admin.is_admin);
    assert_eq!(admin.created_at, T0);
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 1));
    let stored = h.store.first_user().unwrap().unwrap();
    assert_eq!(stored.id, admin.id);
    assert_eq!(stored.email, "ada@example.invalid");
    assert_eq!(stored.display_name, "Ada Lovelace");
}

#[test]
fn fresh_init_is_atomic_and_refuses_existing_or_ambiguous_state() {
    let mut h = harness();
    let db = rusqlite::Connection::open(h.data.join("auth.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_install BEFORE INSERT ON installation BEGIN SELECT RAISE(ABORT, 'failure'); END;").unwrap();
    assert!(h.store.fresh_init("ada@example.invalid", "Ada").is_err());
    assert_eq!(h.store.counts().unwrap(), counts(0, 0, 0, 0));
    assert!(h.store.installation_id().unwrap().is_none());
    db.execute_batch("DROP TRIGGER fail_install;").unwrap();
    h.store.fresh_init("ada@example.invalid", "Ada").unwrap();
    let id = h.store.installation_id().unwrap().unwrap();
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 2));
    assert!(h.store.fresh_init("other@example.invalid", "Other").is_err());
    assert_eq!(h.store.installation_id().unwrap().as_deref(), Some(id.as_str()));
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 2));

    let mut partial = harness();
    partial.store.init_installation().unwrap();
    let existing = partial.store.installation_id().unwrap();
    assert!(partial.store.fresh_init("ada@example.invalid", "Ada").is_err());
    assert_eq!(partial.store.installation_id().unwrap(), existing);
    assert_eq!(partial.store.counts().unwrap(), counts(0, 0, 0, 1));

    let mut bootstrapped = harness();
    let admin = bootstrapped.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    assert!(bootstrapped.store.fresh_init("other@example.invalid", "Other").is_err());
    assert_eq!(bootstrapped.store.first_user().unwrap().unwrap().id, admin.id);
    assert!(bootstrapped.store.installation_id().unwrap().is_none());
    assert_eq!(bootstrapped.store.counts().unwrap(), counts(1, 1, 1, 1));

    let mut ambiguous = harness();
    ambiguous.store.record_configuration_loaded().unwrap();
    assert!(ambiguous.store.fresh_init("ada@example.invalid", "Ada").is_err());
    assert_eq!(ambiguous.store.counts().unwrap(), counts(0, 0, 0, 1));
    assert!(ambiguous.store.installation_id().unwrap().is_none());
}

#[test]
fn fresh_init_excludes_other_store_opens_until_initialization_finishes() {
    let dir = temp_root();
    let data = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(T0));
    let mut fresh = Store::open_fresh(&data, clock.clone()).unwrap();
    assert!(Store::open(&data, clock.clone()).is_err());
    assert!(Store::open_fresh(&data, clock.clone()).is_err());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_auth-server"))
        .args(["bootstrap", "--data-dir", data.to_str().unwrap(), "--admin-email", "other@example.invalid", "--admin-name", "Other"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    fresh.fresh_init("ada@example.invalid", "Ada").unwrap();
    let identity = fresh.installation_id().unwrap();
    assert!(Store::open(&data, clock.clone()).is_err());
    drop(fresh);
    let reopened = Store::open(&data, clock).unwrap();
    assert_eq!(reopened.installation_id().unwrap(), identity);
    assert_eq!(reopened.counts().unwrap(), counts(1, 1, 1, 2));
}

#[test]
fn repeated_bootstrap_refuses_and_preserves_exact_state() {
    let mut h = harness();
    let first = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    for _ in 0..3 {
        assert!(matches!(h.store.bootstrap("grace@example.invalid", "Grace"), Err(AuthError::AlreadyBootstrapped)));
    }
    // Same connection: the refused attempts added no row and changed no row.
    let stored = h.store.first_user().unwrap().unwrap();
    assert_eq!(stored.id, first.id);
    assert_eq!(stored.email, first.email);
    assert_eq!(stored.display_name, first.display_name);
    assert_eq!(stored.created_at, first.created_at);
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 1));
    // A fresh connection reads the same logical state from disk.
    let reopened = Store::open(&h.data, Arc::new(ManualClock::new(T0))).unwrap();
    assert_eq!(reopened.counts().unwrap(), counts(1, 1, 1, 1));
    assert_eq!(reopened.first_user().unwrap().unwrap().id, first.id);
}

#[test]
fn concurrent_bootstraps_create_exactly_one_firm_admin_and_audit() {
    let dir = temp_root();
    let clock = Arc::new(ManualClock::new(T0));
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let path = dir.path().join("data");
            let clock = clock.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&path, clock).unwrap();
                store.bootstrap(&format!("admin{i}@example.invalid"), "Bootstrap Racer")
            })
        })
        .collect();
    let mut winners = 0;
    for outcome in handles {
        match outcome.join().unwrap() {
            Ok(_) => winners += 1,
            Err(AuthError::AlreadyBootstrapped) => {}
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(winners, 1);
    let store = Store::open(&dir.path().join("data"), Arc::new(ManualClock::new(T0))).unwrap();
    assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 1));
}

#[test]
fn email_is_normalized_before_storage() {
    let mut h = harness();
    let admin = h.store.bootstrap("  Ada@Example.INVALID\t", "Ada").unwrap();
    assert_eq!(admin.email, "ada@example.invalid");
    assert_eq!(h.store.first_user().unwrap().unwrap().email, "ada@example.invalid");
}

#[test]
fn rejected_input_leaves_the_store_empty() {
    let mut h = harness();
    let long_email = format!("{}@example.invalid", "a".repeat(255));
    let bad_emails = [
        "",
        "   ",
        "nodomain@",
        "@nolocal",
        "two@at@example.invalid",
        "space inside@example.invalid",
        "con\ntrol@example.invalid",
        "ta\tb@example.invalid",
        "ünïcode@example.invalid",
        long_email.as_str(),
    ];
    for email in bad_emails {
        assert!(matches!(h.store.bootstrap(email, "Ada"), Err(AuthError::InvalidEmail)));
        assert_eq!(h.store.counts().unwrap(), counts(0, 0, 0, 0));
    }
    let long_name = "a".repeat(129);
    let bad_names = ["", "   ", "ada\nlovelace", "name\x7f", long_name.as_str()];
    for name in bad_names {
        assert!(matches!(h.store.bootstrap("ada@example.invalid", name), Err(AuthError::InvalidDisplayName)));
        assert_eq!(h.store.counts().unwrap(), counts(0, 0, 0, 0));
    }
    // The 254-byte address is the accepted length boundary; one more byte is refused.
    let boundary_email = format!("{}@example.invalid", "a".repeat(238));
    h.store.bootstrap(&boundary_email, "Ada").unwrap();
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 1));
    // A 255-byte address is refused even on an empty store.
    let mut h2 = harness();
    let over_email = format!("{}@example.invalid", "a".repeat(239));
    assert!(matches!(h2.store.bootstrap(&over_email, "Ada"), Err(AuthError::InvalidEmail)));
    assert_eq!(h2.store.counts().unwrap(), counts(0, 0, 0, 0));
}

#[test]
fn schema_constraints_enforce_singleton_firm_and_email_uniqueness() {
    let mut h = harness();
    let admin = h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
    // An independent raw connection, like any other process reading the same file.
    let conn = rusqlite::Connection::open(h.data.join("auth.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    // A second firm row violates the checked singleton primary key.
    assert!(conn.execute("INSERT INTO firm (id, strict_new_device, created_at) VALUES ('firm', 0, 1)", []).is_err());
    // A second user with the same normalized email violates the unique index.
    assert!(
        conn.execute(
            "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) \
             VALUES ('u2', 'firm', 'ada@example.invalid', 'Dup', 1, 1, 1)",
            []
        )
        .is_err()
    );
    // A user without a firm violates the foreign key.
    assert!(
        conn.execute(
            "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) \
             VALUES ('u3', 'nofirm', 'x@example.invalid', 'X', 1, 1, 1)",
            []
        )
        .is_err()
    );
    assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 1));
    // The audit row carries the fixed labels and opaque identifiers, and no personal input.
    let (event, outcome, actor, subject): (String, String, Option<String>, Option<String>) = conn
        .query_row("SELECT event, outcome, actor_id, subject_id FROM audit_events", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap();
    assert_eq!((event.as_str(), outcome.as_str()), ("bootstrap", "succeeded"));
    assert_eq!(actor, None);
    // The subject identifier is compared exactly, never by substring: it is
    // random hex, and any hex substring (such as "ada") can appear by chance.
    assert_eq!(subject.as_deref(), Some(admin.id.as_str()));
    // The fixed labels themselves carry no personal input.
    let labels = format!("{event}{outcome}");
    assert!(!labels.contains("ada"));
    assert!(!labels.contains("example.invalid"));
    assert!(!labels.contains("Ada Lovelace"));
}

#[test]
fn data_directory_must_be_absolute() {
    // Checked before anything is created, so the relative path never materializes.
    let Err(error) = Store::open(Path::new("not-absolute-auth-data"), Arc::new(ManualClock::new(T0))) else {
        panic!("relative path must be refused");
    };
    assert!(matches!(error, AuthError::DataDirectory(_)));
}

#[test]
fn symlinked_data_directory_is_refused() {
    let outer = temp_root();
    let real = outer.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = outer.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let Err(error) = Store::open(&link, Arc::new(ManualClock::new(T0))) else {
        panic!("symlinked directory must be refused");
    };
    assert!(matches!(error, AuthError::DataDirectory(_)));
}

#[test]
fn created_directory_and_database_are_owner_only() {
    let h = harness();
    assert_eq!(file_mode(&h.data), 0o700);
    assert_eq!(file_mode(&h.data.join("auth.db")), 0o600);
}

#[test]
fn loose_existing_permissions_are_refused() {
    let outer = temp_root();
    // An existing directory with access for group or others.
    let loose = outer.path().join("loose");
    std::fs::create_dir(&loose).unwrap();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(Store::open(&loose, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    // An existing database file that someone loosened after creation.
    let tight = outer.path().join("tight");
    drop(Store::open(&tight, Arc::new(ManualClock::new(T0))).unwrap());
    let db = tight.join("auth.db");
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(Store::open(&tight, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
}

#[test]
fn unsafe_writable_parent_is_refused() {
    let outer = temp_root();
    let open_parent = outer.path().join("open");
    std::fs::create_dir(&open_parent).unwrap();
    std::fs::set_permissions(&open_parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    let target = open_parent.join("auth-data");
    assert!(matches!(Store::open(&target, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    assert!(!target.exists(), "nothing may be created under a writable parent");
}

mod fs_safety {
    use super::*;

    fn prepared_dir(path: &Path) {
        std::fs::create_dir(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn parent_dir_components_are_resolved_without_creating_strays() {
        let outer = temp_root();
        let data = outer.path().join("sub/../data");
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.counts().unwrap(), counts(0, 0, 0, 0));
        assert!(outer.path().join("data").is_dir());
        assert!(!outer.path().join("sub").exists(), "the `..` component must not materialize a stray directory");
    }

    #[test]
    fn symlinked_ancestor_is_refused_without_creating_behind_it() {
        let outer = temp_root();
        let real = outer.path().join("real");
        prepared_dir(&real);
        let link = outer.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let target = link.join("data");
        assert!(matches!(Store::open(&target, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
        assert!(!real.join("data").exists(), "nothing may be created behind a symlinked ancestor");
    }

    #[test]
    fn writable_intermediate_ancestor_is_refused_without_creating_below() {
        let outer = temp_root();
        let mid = outer.path().join("mid");
        prepared_dir(&mid);
        std::fs::set_permissions(&mid, std::fs::Permissions::from_mode(0o757)).unwrap();
        let target = mid.join("deep/auth-data");
        assert!(matches!(Store::open(&target, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
        assert!(!mid.join("deep").exists(), "no missing intermediate may be created under a writable ancestor");
    }

    #[test]
    fn missing_intermediates_are_created_owner_only() {
        let outer = temp_root();
        let data = outer.path().join("deep/nested/data");
        let _store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(file_mode(&outer.path().join("deep")), 0o700);
        assert_eq!(file_mode(&outer.path().join("deep/nested")), 0o700);
        assert_eq!(file_mode(&data), 0o700);
    }

    #[test]
    fn hard_linked_database_file_is_refused() {
        let outer = temp_root();
        let data = outer.path().join("data");
        prepared_dir(&data);
        let db = data.join("auth.db");
        std::fs::write(&db, []).unwrap();
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::hard_link(&db, outer.path().join("link.db")).unwrap();
        assert!(matches!(Store::open(&data, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    }

    #[test]
    fn symlinked_database_file_is_refused() {
        let outer = temp_root();
        let data = outer.path().join("data");
        prepared_dir(&data);
        let real = outer.path().join("elsewhere.db");
        std::fs::write(&real, []).unwrap();
        std::os::unix::fs::symlink(&real, data.join("auth.db")).unwrap();
        assert!(matches!(Store::open(&data, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    }

    #[test]
    fn database_file_that_is_a_directory_is_refused() {
        let outer = temp_root();
        let data = outer.path().join("data");
        prepared_dir(&data);
        std::fs::create_dir(data.join("auth.db")).unwrap();
        assert!(matches!(Store::open(&data, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
    }

    #[test]
    fn planted_journal_sidecar_symlink_is_refused_without_touching_the_victim() {
        let outer = temp_root();
        let data = outer.path().join("data");
        prepared_dir(&data);
        std::fs::write(data.join("auth.db"), []).unwrap();
        std::fs::set_permissions(data.join("auth.db"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let victim = outer.path().join("victim");
        std::fs::write(&victim, b"innocent").unwrap();
        std::os::unix::fs::symlink(&victim, data.join("auth.db-journal")).unwrap();
        assert!(matches!(Store::open(&data, Arc::new(ManualClock::new(T0))), Err(AuthError::DataDirectory(_))));
        assert_eq!(std::fs::read(&victim).unwrap(), b"innocent");
        assert!(data.join("auth.db-journal").is_symlink(), "the store must not rewrite or remove a planted sidecar");
    }

    #[test]
    fn existing_journal_sidecar_permissions_are_tightened() {
        let outer = temp_root();
        let data = outer.path().join("data");
        prepared_dir(&data);
        std::fs::write(data.join("auth.db"), []).unwrap();
        std::fs::set_permissions(data.join("auth.db"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let sidecar = data.join("auth.db-journal");
        std::fs::write(&sidecar, []).unwrap();
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o644)).unwrap();
        // Keep the inode observable even if SQLite unlinks its empty journal.
        let journal = std::fs::File::open(&sidecar).unwrap();
        Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(journal.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
}

mod schema {
    use super::*;

    /// An independent raw connection, like any other process reading the same file.
    fn raw_connection(data: &Path) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn
    }

    #[test]
    fn text_primary_keys_reject_null() {
        let mut h = harness();
        h.store.bootstrap("ada@example.invalid", "Ada").unwrap();
        let conn = raw_connection(&h.data);
        // SQLite's TEXT PRIMARY KEY alone would admit NULL; the schema must
        // refuse it explicitly.
        assert!(conn.execute("INSERT INTO firm (id, strict_new_device, created_at) VALUES (NULL, 0, 1)", []).is_err());
        assert!(
            conn.execute(
                "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) \
                 VALUES (NULL, 'firm', 'n@example.invalid', 'N', 1, 1, 1)",
                []
            )
            .is_err()
        );
        assert_eq!(h.store.counts().unwrap(), counts(1, 1, 1, 1));
    }

    #[test]
    fn audit_insert_failure_rolls_back_the_whole_bootstrap() {
        let mut h = harness();
        let conn = raw_connection(&h.data);
        conn.execute("DROP TABLE audit_events", []).unwrap();
        drop(conn);
        assert!(matches!(h.store.bootstrap("ada@example.invalid", "Ada"), Err(AuthError::Database(_))));
        // The firm and administrator inserts must not survive the failed audit
        // row: bootstrap is one transaction, whole or nothing.
        let conn = raw_connection(&h.data);
        let firms: i64 = conn.query_row("SELECT COUNT(*) FROM firm", [], |row| row.get(0)).unwrap();
        let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0)).unwrap();
        assert_eq!((firms, users), (0, 0), "no identity row may survive a failed audit insert");
    }

    #[test]
    fn failed_migration_rolls_back_to_the_prior_version() {
        let outer = temp_root();
        let data = outer.path().join("data");
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
        // Plant a `users` table at version 0: the migration's first statement
        // (firm) then succeeds, the second collides, and the whole transaction —
        // including the version bump — must roll back.
        let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
        conn.execute_batch("CREATE TABLE users (id TEXT PRIMARY KEY NOT NULL)").unwrap();
        drop(conn);
        std::fs::set_permissions(data.join("auth.db"), std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(Store::open(&data, Arc::new(ManualClock::new(T0))), Err(AuthError::Database(_))));
        let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, 0, "a failed migration must not advance the version");
        let partial: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('firm', 'audit_events')", [], |row| row.get(0))
            .unwrap();
        assert_eq!(partial, 0, "partial DDL must roll back");
    }

    #[test]
    fn database_written_by_a_newer_service_is_refused_untouched() {
        let dir = temp_root();
        let data = dir.path().join("data");
        drop(Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap());
        let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
        conn.execute_batch("PRAGMA user_version = 99").unwrap();
        drop(conn);
        let outcome = Store::open(&data, Arc::new(ManualClock::new(T0)));
        assert!(matches!(outcome, Err(AuthError::DataDirectory(_))));
        let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, 99, "a refused database must not be modified");
    }

    #[test]
    fn v8_database_upgrades_audit_link_id() {
        let dir = temp_root();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = data.join("auth.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        for schema in [
            include_str!("../../src/store/schema.sql"),
            include_str!("../../src/store/schema_v2.sql"),
            include_str!("../../src/store/schema_v3.sql"),
            include_str!("../../src/store/schema_v4.sql"),
            include_str!("../../src/store/schema_v5.sql"),
            include_str!("../../src/store/schema_v6.sql"),
            include_str!("../../src/store/schema_v7.sql"),
        ] {
            conn.execute_batch(schema).unwrap();
        }
        conn.execute_batch(include_str!("../fixtures/schema_v8_before_link_id.sql")).unwrap();
        conn.execute_batch("PRAGMA user_version = 8;").unwrap();
        drop(conn);

        drop(Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap());
        let conn = rusqlite::Connection::open(&path).unwrap();
        let has_link_id: i64 =
            conn.query_row("SELECT COUNT(*) FROM pragma_table_info('audit_events') WHERE name = 'link_id'", [], |row| row.get(0)).unwrap();
        assert_eq!(has_link_id, 1);
    }
}

#[test]
fn populated_v1_upgrade_preserves_identity_and_backfills_audit_severity() {
    let root = temp_root();
    let data = root.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = data.join("auth.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    conn.execute_batch(include_str!("../../src/store/schema.sql")).unwrap();
    conn.execute_batch(
        "INSERT INTO firm VALUES ('firm', 0, 1);
        INSERT INTO users VALUES ('synthetic-admin', 'firm', 'admin@example.invalid', 'Synthetic Admin', 1, 1, 1);
        INSERT INTO audit_events (at,event,outcome,subject_id) VALUES (1,'bootstrap','succeeded','synthetic-admin');
        INSERT INTO audit_events (at,event,outcome) VALUES (2,'public_bind_override','applied');
        PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(conn);
    for _ in 0..2 {
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));
        let user = store.first_user().unwrap().unwrap();
        assert_eq!(user.id, "synthetic-admin");
        assert_eq!(user.email, "admin@example.invalid");
        assert!(user.active && user.is_admin);
        let conn = rusqlite::Connection::open(&path).unwrap();
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT event, severity FROM audit_events ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, vec![("bootstrap".into(), "info".into()), ("public_bind_override".into(), "high".into())]);
    }
}

mod admission;
mod challenge;
mod config;
mod membership;
mod notices;
mod passkey;
mod serve;
mod staff_front_door;

mod cli {
    use super::*;
    use std::process::Command;

    fn run(args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_auth-server")).args(args).output().unwrap()
    }

    fn init_args(command: &str, data: &Path, email: &str, name: &str) -> Vec<String> {
        vec![
            command.into(),
            "--data-dir".into(),
            data.to_str().unwrap().into(),
            "--admin-email".into(),
            email.into(),
            "--admin-name".into(),
            name.into(),
        ]
    }

    fn std_args(data: &Path, email: &str, name: &str) -> Vec<String> {
        init_args("bootstrap", data, email, name)
    }

    fn resume_args(data: &Path, email: &str, name: &str) -> Vec<String> {
        init_args("resume-init", data, email, name)
    }

    /// Runs one statement batch against a store's database, to build the partial
    /// and ambiguous states the CLI must refuse.
    fn sql(data: &Path, statement: &str) {
        rusqlite::Connection::open(data.join("auth.db")).unwrap().execute_batch(statement).unwrap();
    }

    fn run_args(args: &[String]) -> std::process::Output {
        run(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn fresh_init(data: &Path, email: &str, name: &str) {
        let out = run_args(&init_args("fresh-init", data, email, name));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn bootstrap_command_creates_store_and_returns_without_listening() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let args = std_args(&data, "cli-admin@example.invalid", "Cli Admin");
        // The process exits with success: no listener can outlive it.
        let out = run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("bootstrap complete"));
        assert!(!stdout.contains("cli-admin@example.invalid"), "no personal input in output");
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 1));
        // A second run refuses, keeps the state and still echoes no email.
        let args = std_args(&data, "second@example.invalid", "Second Admin");
        let out = run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("second@example.invalid"));
        assert!(stderr.contains("bootstrap refuses"));
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 1));
    }

    #[test]
    fn fresh_init_command_creates_both_and_refuses_existing_data() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let d = data.to_str().unwrap();
        let args = ["fresh-init", "--data-dir", d, "--admin-email", "cli@example.invalid", "--admin-name", "Synthetic Admin"];
        let out = run(&args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let output = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!output.contains("cli@example.invalid") && !output.contains("Synthetic Admin"));
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        let id = store.installation_id().unwrap();
        assert!(id.is_some());
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));
        let out = run(&args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("inspect"));
        assert_eq!(store.installation_id().unwrap(), id);
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));

        let legacy = dir.path().join("legacy");
        let legacy_dir = legacy.to_str().unwrap();
        assert!(run(&["bootstrap", "--data-dir", legacy_dir, "--admin-email", "old@example.invalid", "--admin-name", "Old"]).status.success());
        let out = run(&["fresh-init", "--data-dir", legacy_dir, "--admin-email", "new@example.invalid", "--admin-name", "New"]);
        assert!(!out.status.success());
        let legacy_store = Store::open(&legacy, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(legacy_store.counts().unwrap(), counts(1, 1, 1, 1));
        assert!(legacy_store.installation_id().unwrap().is_none());
    }

    #[test]
    fn fresh_init_survives_a_restrictive_umask() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let out = Command::new("sh")
            .args(["-c", "umask 0777; exec \"$@\"", "sh", env!("CARGO_BIN_EXE_auth-server")])
            .args(["fresh-init", "--data-dir", data.to_str().unwrap(), "--admin-email", "cli@example.invalid", "--admin-name", "Synthetic Admin"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(file_mode(&data.join("auth.db")), 0o600);
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert!(store.installation_id().unwrap().is_some());
    }

    #[test]
    fn installation_and_credential_commands_keep_the_secret_in_an_owner_only_file() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let d = data.to_str().unwrap();
        let out = run(&["bootstrap", "--data-dir", d, "--admin-email", "a@example.invalid", "--admin-name", "A"]);
        assert!(out.status.success());
        let out = run(&["installation", "init", "--data-dir", d]);
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("lpa_"));
        assert!(!run(&["installation", "init", "--data-dir", d]).status.success(), "the identity is minted once");
        let file = dir.path().join("share.cred");
        let product = "lps_00000000000000000000000000000001";
        let args =
            ["admission", "credential", "--data-dir", d, "--audience", "linchpin:share:management", "--product-installation-id", product, "--out"];
        let out = run(&[&args[..], &[file.to_str().unwrap()]].concat());
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let secret = std::fs::read_to_string(&file).unwrap();
        assert_eq!(secret.len(), 64);
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let shown = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!shown.contains(&secret), "the value never reaches the output");
        // An existing file is never overwritten, and a bad audience leaves no file behind.
        assert!(!run(&[&args[..], &[file.to_str().unwrap()]].concat()).status.success());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), secret);
        let bad = dir.path().join("bad.cred");
        let out = run(&[
            "admission",
            "credential",
            "--data-dir",
            d,
            "--audience",
            "nope",
            "--product-installation-id",
            product,
            "--out",
            bad.to_str().unwrap(),
        ]);
        assert!(!out.status.success() && !bad.exists());
    }

    #[test]
    fn unknown_missing_and_unimplemented_commands_fail_honestly() {
        assert_eq!(run(&[]).status.code(), Some(2));
        let out = run(&["frobnicate"]);
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: auth-server bootstrap"));
        // Serving and configuration are later issues; there is no silent stand-in.
        assert_eq!(run(&["serve"]).status.code(), Some(2));
        assert_eq!(run(&["bootstrap", "--data-dir"]).status.code(), Some(2));
        assert_eq!(run(&["bootstrap", "--data-dir", "/tmp/x-unused"]).status.code(), Some(2));
    }

    #[test]
    fn bootstrap_rejects_invalid_input_without_creating_the_directory() {
        let dir = temp_root();
        let data = dir.path().join("data");
        let args = std_args(&data, "bad email@example.invalid", "X");
        let out = run(&args.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(!out.status.success());
        assert!(!data.exists(), "invalid input must not create the data directory");
    }

    #[test]
    fn non_utf8_identity_is_rejected_without_echo_or_creation() {
        use std::os::unix::ffi::OsStringExt;
        let dir = temp_root();
        let data = dir.path().join("data");
        let out = Command::new(env!("CARGO_BIN_EXE_auth-server"))
            .arg("bootstrap")
            .arg("--data-dir")
            .arg(&data)
            .arg("--admin-email")
            .arg(std::ffi::OsString::from_vec(b"private-input-\xff@example.invalid".to_vec()))
            .args(["--admin-name", "Synthetic"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_ne!(out.status.code(), Some(101));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-input"));
        assert!(!data.exists());
    }

    #[test]
    fn bootstrap_requires_an_absolute_data_dir() {
        let dir = temp_root();
        let mut command = Command::new(env!("CARGO_BIN_EXE_auth-server"));
        command.current_dir(dir.path());
        command.args(["bootstrap", "--data-dir", "relative-data", "--admin-email", "a@example.invalid", "--admin-name", "A"]);
        let out = command.output().unwrap();
        assert!(!out.status.success());
        assert!(!dir.path().join("relative-data").exists());
    }

    #[test]
    fn resume_init_returns_the_existing_id_and_repeats_without_mutation() {
        let dir = temp_root();
        let data = dir.path().join("data");
        fresh_init(&data, "owner@example.invalid", "Owner Name");
        let expected = {
            let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
            assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));
            store.installation_id().unwrap().unwrap()
        };
        for _ in 0..2 {
            let out = run_args(&resume_args(&data, "owner@example.invalid", "Owner Name"));
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert_eq!(stdout.trim(), format!("auth installation id: {expected}"));
            assert!(!stdout.contains("owner@example.invalid") && !stdout.contains("Owner Name"));
        }
        // Read-only: the identity, counts and audit trail are unchanged.
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.installation_id().unwrap().unwrap(), expected);
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));
    }

    #[test]
    fn resume_init_matches_the_normalized_owner() {
        let dir = temp_root();
        let data = dir.path().join("data");
        fresh_init(&data, "owner@example.invalid", "Owner Name");
        // Case and surrounding whitespace normalize to the stored owner.
        let out = run_args(&resume_args(&data, "  OWNER@Example.Invalid  ", "  Owner Name  "));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).contains("auth installation id: "));
    }

    #[test]
    fn resume_init_recovers_a_completed_bootstrap_and_installation() {
        let dir = temp_root();
        let data = dir.path().join("data");
        assert!(run_args(&std_args(&data, "owner@example.invalid", "Owner Name")).status.success());
        assert!(run(&["installation", "init", "--data-dir", data.to_str().unwrap()]).status.success());
        let out = run_args(&resume_args(&data, "owner@example.invalid", "Owner Name"));
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("auth installation id: lpa_"));
    }

    #[test]
    fn resume_init_refuses_a_different_owner_without_echoing_input() {
        let dir = temp_root();
        let data = dir.path().join("data");
        fresh_init(&data, "owner@example.invalid", "Owner Name");
        let expected = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap().installation_id().unwrap().unwrap();
        for (email, name) in [("other@example.invalid", "Owner Name"), ("owner@example.invalid", "Other Name")] {
            let out = run_args(&resume_args(&data, email, name));
            assert!(!out.status.success());
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!stderr.contains(email) && !stderr.contains(name), "no personal input in output");
        }
        let store = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap();
        assert_eq!(store.installation_id().unwrap().unwrap(), expected);
        assert_eq!(store.counts().unwrap(), counts(1, 1, 1, 2));
    }

    #[test]
    fn resume_init_refuses_partial_bootstrap_and_installation_only_state() {
        // Bootstrap without an installation identity.
        let dir = temp_root();
        let boot = dir.path().join("boot");
        let out = run_args(&std_args(&boot, "owner@example.invalid", "Owner Name"));
        assert!(out.status.success());
        assert!(!run_args(&resume_args(&boot, "owner@example.invalid", "Owner Name")).status.success());

        // Installation identity without a bootstrap.
        let inst = dir.path().join("inst");
        assert!(run(&["installation", "init", "--data-dir", inst.to_str().unwrap()]).status.success());
        assert!(!run_args(&resume_args(&inst, "owner@example.invalid", "Owner Name")).status.success());
    }

    #[test]
    fn resume_init_refuses_inactive_non_admin_and_extra_user_state() {
        let dir = temp_root();
        for (label, statement) in [
            ("inactive", "UPDATE users SET active = 0;"),
            ("non-admin", "UPDATE users SET is_admin = 0;"),
            (
                "extra-user",
                "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES ('extra', 'firm', 'extra@example.invalid', 'Extra', 1, 0, 1);",
            ),
            (
                "extra-admin",
                "INSERT INTO users (id, firm_id, email, display_name, active, is_admin, created_at) VALUES ('extra', 'firm', 'extra@example.invalid', 'Extra', 1, 1, 1);",
            ),
        ] {
            let data = dir.path().join(label);
            fresh_init(&data, "owner@example.invalid", "Owner Name");
            sql(&data, statement);
            assert!(!run_args(&resume_args(&data, "owner@example.invalid", "Owner Name")).status.success(), "{label} must not resume");
        }
    }

    #[test]
    fn resume_init_refuses_a_malformed_installation_identity() {
        let dir = temp_root();
        let data = dir.path().join("data");
        fresh_init(&data, "owner@example.invalid", "Owner Name");
        // Passes the schema's length/prefix CHECK but is not lowercase hex.
        let bad = format!("lpa_{}", "G".repeat(32));
        sql(&data, &format!("UPDATE installation SET auth_installation_id = '{bad}';"));
        assert!(!run_args(&resume_args(&data, "owner@example.invalid", "Owner Name")).status.success());
    }

    #[test]
    fn resume_init_creates_nothing_when_the_store_is_missing_or_incomplete() {
        let dir = temp_root();

        // A missing data directory, including a missing intermediate, is never created.
        let absent = dir.path().join("missing/data");
        assert!(!run_args(&resume_args(&absent, "owner@example.invalid", "Owner Name")).status.success());
        assert!(!dir.path().join("missing").exists(), "the recovery open must not create a data directory");

        // An existing but empty directory (no auth.db) is not populated.
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        std::fs::set_permissions(&empty, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!run_args(&resume_args(&empty, "owner@example.invalid", "Owner Name")).status.success());
        assert!(std::fs::read_dir(&empty).unwrap().next().is_none(), "an empty directory stays empty");

        // A valid store whose HMAC key file is missing fails without recreating it.
        let data = dir.path().join("data");
        fresh_init(&data, "owner@example.invalid", "Owner Name");
        std::fs::remove_file(data.join("code-hmac.key")).unwrap();
        assert!(!run_args(&resume_args(&data, "owner@example.invalid", "Owner Name")).status.success());
        assert!(!data.join("code-hmac.key").exists(), "the recovery open must not create the key");
    }

    #[test]
    fn resume_init_refuses_other_schema_versions_without_migrating() {
        let dir = temp_root();
        for (label, version) in [("older", 8), ("newer", 99)] {
            let data = dir.path().join(label);
            fresh_init(&data, "owner@example.invalid", "Owner Name");
            sql(&data, &format!("PRAGMA user_version = {version};"));
            assert!(!run_args(&resume_args(&data, "owner@example.invalid", "Owner Name")).status.success(), "{label} schema must be refused");
            let conn = rusqlite::Connection::open(data.join("auth.db")).unwrap();
            let after: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
            assert_eq!(after, version, "the recovery open must not migrate the store");
        }
    }
}

mod bootstrap_link;
mod browser;
mod mail_change;
