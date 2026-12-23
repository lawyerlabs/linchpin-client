//! Behaviour every store depends on. All data is synthetic.

use linchpin_sealed_store::{
    Cipher, KEY_LEN, StoreError, acquire_state_lock, atomic_write, check_id, ensure_private_dir, load_or_create_key, new_id, read_capped,
    remove_leftovers,
};

const ID: &str = "0123456789abcdef0123456789abcdef";

/// Key bytes 0..=31, nonce bytes 0..=11, associated data `ID`; made with Python `cryptography`, not with this crate.
const FIXED_RECORD: [u8; 45] = [
    0x01, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x34, 0x7b, 0xb8, 0x6f, 0xad, 0x80, 0xb6, 0x72, 0xee, 0x61, 0xe5,
    0xee, 0xd2, 0x86, 0x0a, 0x09, 0x5b, 0x77, 0x69, 0x20, 0xd9, 0x13, 0xaa, 0x0c, 0x98, 0xbb, 0x48, 0xa4, 0x74, 0xb2, 0x99, 0xc2,
];

fn cipher() -> Cipher {
    let mut key = [0u8; KEY_LEN];
    for (i, b) in key.iter_mut().enumerate() {
        *b = i as u8;
    }
    Cipher::new(&key)
}

#[test]
fn opens_a_record_made_outside_this_crate() {
    assert_eq!(&*cipher().open(&FIXED_RECORD, ID.as_bytes()).unwrap(), b"synthetic record");
}

#[test]
fn seal_round_trips_with_a_new_nonce_each_time() {
    let c = cipher();
    let (a, b) = (c.seal(b"text", b"id").unwrap(), c.seal(b"text", b"id").unwrap());
    assert_ne!(a[1..13], b[1..13]);
    assert_eq!(&*c.open(&a, b"id").unwrap(), b"text");
}

#[test]
fn open_refuses_any_change() {
    let c = cipher();
    assert_eq!(c.open(&FIXED_RECORD, b"another id").unwrap_err(), StoreError::Corrupt);
    assert_eq!(Cipher::new(&[9; KEY_LEN]).open(&FIXED_RECORD, ID.as_bytes()).unwrap_err(), StoreError::Corrupt);
    for i in 0..FIXED_RECORD.len() {
        let mut changed = FIXED_RECORD;
        changed[i] ^= 1;
        assert_eq!(c.open(&changed, ID.as_bytes()).unwrap_err(), StoreError::Corrupt, "byte {i}");
        assert_eq!(c.open(&FIXED_RECORD[..i], ID.as_bytes()).unwrap_err(), StoreError::Corrupt, "length {i}");
    }
}

#[test]
fn key_is_created_once_and_a_bad_key_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.key");
    let first = load_or_create_key(&path, dir.path()).unwrap();
    assert_eq!(*first, *load_or_create_key(&path, dir.path()).unwrap());
    std::fs::write(&path, b"short").unwrap();
    assert!(matches!(load_or_create_key(&path, dir.path()), Err(StoreError::BadKey(_))));
}

#[cfg(unix)]
#[test]
fn unsafe_permissions_and_symlinks_are_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.key");
    load_or_create_key(&path, dir.path()).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let link = dir.path().join("link.key");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(load_or_create_key(&link, dir.path()), Err(StoreError::BadKey(_))));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(load_or_create_key(&path, dir.path()), Err(StoreError::BadKey(_))));

    let open = dir.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(ensure_private_dir(&open), Err(StoreError::Io(_))));
}

#[test]
fn only_one_holder_of_the_state_lock() {
    let dir = tempfile::tempdir().unwrap();
    let held = acquire_state_lock(dir.path()).unwrap();
    assert_eq!(acquire_state_lock(dir.path()).unwrap_err(), StoreError::InUse);
    drop(held);
    assert!(acquire_state_lock(dir.path()).is_ok());
}

#[test]
fn write_replaces_and_read_is_capped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.bin");
    assert_eq!(read_capped(&path, 4).unwrap_err(), StoreError::NotFound);
    atomic_write(dir.path(), &path, b"old").unwrap();
    atomic_write(dir.path(), &path, b"four").unwrap();
    assert_eq!(&**read_capped(&path, 4).unwrap(), b"four");
    assert_eq!(read_capped(&path, 3).unwrap_err(), StoreError::TooLarge);
    std::fs::write(dir.path().join(".tmp-crashed"), b"x").unwrap();
    remove_leftovers(dir.path(), ".tmp-").unwrap();
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["a.bin"]);
}

#[test]
fn ids_cannot_name_another_path() {
    assert!(check_id(&new_id().unwrap()).is_ok());
    for bad in ["", "../../../../../../../../etc/passwd", "0123456789ABCDEF0123456789abcdef", "0123456789abcdef0123456789abcde/"] {
        assert_eq!(check_id(bad), Err(StoreError::InvalidId), "{bad}");
    }
}
