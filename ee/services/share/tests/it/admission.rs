//! Admission phase A (share-admin-proposed §Enrolment codes): at most one pending enrolment code
//! per sender, and the version 2 to version 3 migration on an existing database.

use super::*;
use linchpin_share_workflow::wire::ErrorCode;

#[test]
fn issuing_a_code_invalidates_the_previous_pending_one() {
    let h = harness();
    let sender = h.store.add_sender("Test Sender", "sender@example.test").unwrap();

    let first = h.store.create_enrol_code(&sender).unwrap();
    let second = h.store.create_enrol_code(&sender).unwrap();

    assert_eq!(h.store.enrol(&first.code, "Lost laptop").unwrap_err().0, ErrorCode::Unauthorized, "the retired code no longer enrols");
    let (device_id, _pair) = h.store.enrol(&second.code, "Kept laptop").unwrap();
    assert!(!device_id.is_empty(), "the new code enrols a device");
    assert_eq!(h.store.enrol(&second.code, "Again").unwrap_err().0, ErrorCode::Unauthorized, "the new code is single-use");
}

#[test]
fn a_version_two_database_migrates_to_version_three() {
    logging::init();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("share.sqlite");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(include_str!("../../src/store/schema.sql")).unwrap();
        conn.execute_batch(include_str!("../../src/store/schema2.sql")).unwrap();
        conn.execute_batch("PRAGMA user_version = 2").unwrap();
        conn.execute("INSERT INTO senders (id, display_name, email, created_at) VALUES ('snd_existing', 'Existing', 'e@example.test', 1)", [])
            .unwrap();
        conn.execute("INSERT INTO enrol_codes (code_hash, sender_id, expires_at) VALUES (X'00', 'snd_existing', 999)", []).unwrap();
        conn.execute("INSERT INTO enrol_codes (code_hash, sender_id, expires_at) VALUES (X'01', 'snd_existing', 999)", []).unwrap();
    }

    let clock = ManualClock::new(T0);
    let store = Store::open_database(&db, Arc::new(clock)).unwrap();

    let senders = store.senders(None).unwrap().senders;
    assert_eq!(senders.len(), 1, "the existing sender survives the migration");
    assert_eq!(senders[0].sender_id, "snd_existing");

    // The backfill kept only the newest legacy pending code; the older legacy code is retired.
    let conn = rusqlite::Connection::open(&db).unwrap();
    let retired: i64 =
        conn.query_row("SELECT COUNT(*) FROM enrol_codes WHERE code_hash = X'00' AND invalidated_at IS NOT NULL", [], |r| r.get(0)).unwrap();
    let kept: i64 = conn.query_row("SELECT COUNT(*) FROM enrol_codes WHERE code_hash = X'01' AND invalidated_at IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!((retired, kept), (1, 1));
    drop(conn);

    // The version 3 code-invalidation rule works on the migrated database.
    let first = store.create_enrol_code("snd_existing").unwrap();
    let second = store.create_enrol_code("snd_existing").unwrap();
    assert_eq!(store.enrol(&first.code, "Lost").unwrap_err().0, ErrorCode::Unauthorized);
    assert!(store.enrol(&second.code, "Kept").is_ok());

    let version: i64 = rusqlite::Connection::open(&db).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, 8);
}
