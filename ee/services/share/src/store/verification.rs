//! Private, short-lived identities for the service-owned synthetic verification.

use super::{Gated, Result, Store, new_id, purge_ciphertext, token_hash};
use crate::ApiError;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::{ErrorCode, Token};
use rusqlite::{Transaction, params};
use std::time::Instant;

/// A run cannot keep an internal device alive indefinitely after a crash.
pub(super) const RUN_TTL: i64 = 1800;

pub(crate) struct VerificationDevice {
    pub token: Token,
    pub share_id: ShareId,
}

impl Store {
    /// The effect check's gate is tested after acquiring the write transaction, before any write.
    pub(crate) fn begin_verification(&self, sent: Instant, share_id: ShareId) -> std::result::Result<VerificationDevice, Gated> {
        let sender = new_id("snd")?;
        let device = new_id("dev")?;
        let family = new_id("fam")?;
        let token = Token::random(&mut linchpin_share_workflow::os_random).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        let share = share_id.encode();
        self.tx_gated(sent, |tx, now| {
            let expires_at = now.checked_add(RUN_TTL).ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
            // Do not start an overlapping run; an interrupted run is retired by the sweeper.
            let busy: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM verification_runs)", [], |row| row.get(0))?;
            if busy {
                return Err(ErrorCode::Conflict.into());
            }
            let occupied: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM shares WHERE id = ?1 UNION ALL SELECT 1 FROM tombstones WHERE share_id = ?1)",
                [&share],
                |row| row.get(0),
            )?;
            if occupied {
                return Err(ErrorCode::Conflict.into());
            }
            let plan = self.plan.as_deref().ok_or(ApiError(ErrorCode::ServiceUnavailable))?;
            plan.snapshot(tx, now)?;
            tx.execute("INSERT INTO senders (id, display_name, email, created_at) VALUES (?1, 'Share verification', '', ?2)", params![sender, now])?;
            tx.execute(
                "INSERT INTO devices (id, sender_id, name, created_at) VALUES (?1, ?2, 'Share verification', ?3)",
                params![device, sender, now],
            )?;
            tx.execute(
                "INSERT INTO tokens (hash, device_id, kind, family_id, family_expires_at, expires_at) VALUES (?1, ?2, 'access', ?3, ?4, ?4)",
                params![token_hash(&token), device, family, expires_at],
            )?;
            tx.execute(
                "INSERT INTO verification_runs (share_id, sender_id, device_id, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![share, sender, device, now],
            )?;
            Ok(())
        })?;
        Ok(VerificationDevice { token, share_id })
    }

    pub(crate) fn finish_verification(&self, device: VerificationDevice) -> Result<()> {
        let id = device.share_id.encode();
        self.tx(|tx, now| remove_run(tx, now, &id))?;
        self.remove_ciphertext(&[id]);
        Ok(())
    }
}

/// Retire the token and remove every temporary artifact, including after a service restart.
pub(super) fn remove_run(tx: &Transaction<'_>, now: i64, share_id: &str) -> Result<()> {
    let mut stmt = tx.prepare("SELECT sender_id, device_id FROM verification_runs WHERE share_id = ?1")?;
    let mut rows = stmt.query([share_id])?;
    let Some(row) = rows.next()? else { return Ok(()) };
    let sender: String = row.get(0)?;
    let device: String = row.get(1)?;
    drop(rows);
    drop(stmt);
    let foreign: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM shares WHERE id = ?1 AND (sender_id != ?2 OR device_id != ?3))",
        params![share_id, sender, device],
        |row| row.get(0),
    )?;
    if foreign {
        return Err(ErrorCode::Conflict.into());
    }
    purge_ciphertext(tx, now, share_id)?;
    tx.execute("DELETE FROM claims WHERE share_id = ?1", [share_id])?;
    tx.execute("DELETE FROM shares WHERE id = ?1", [share_id])?;
    tx.execute("DELETE FROM tokens WHERE device_id = ?1", [&device])?;
    tx.execute("DELETE FROM devices WHERE id = ?1", [&device])?;
    tx.execute("DELETE FROM senders WHERE id = ?1", [&sender])?;
    tx.execute("DELETE FROM verification_runs WHERE share_id = ?1", [share_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clock::ManualClock, config::Limits};
    use std::{collections::BTreeMap, sync::Arc, time::Duration};

    #[test]
    fn expired_effect_gate_cannot_create_a_verification_identity() -> Result<()> {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let store = Store::open_in_memory(dir.path(), Arc::new(ManualClock::new(1_800_000_000)), Limits::default())?;
        let id = ShareId::random(&mut linchpin_share_workflow::os_random)?;
        assert!(matches!(store.begin_verification(Instant::now() - Duration::from_secs(3), id), Err(Gated::Expired)));
        assert!(store.senders(None)?.senders.is_empty());
        Ok(())
    }

    #[test]
    fn interrupted_identity_is_removed_by_the_sweeper_after_restart() -> Result<()> {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let db = dir.path().join("share.sqlite");
        let blobs = dir.path().join("blobs");
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let store = Store::open(&db, &blobs, clock.clone(), Limits::default())?.with_plan_authority(deployment.into(), BTreeMap::new())?;
        store.provision_free_plan(deployment)?;
        let id = ShareId::random(&mut linchpin_share_workflow::os_random)?;
        let _device = store.begin_verification(Instant::now(), id).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        drop(store);
        clock.advance(RUN_TTL + 1);
        let reopened = Store::open(&db, &blobs, clock, Limits::default())?.with_plan_authority(deployment.into(), BTreeMap::new())?;
        reopened.sweep()?;
        let connection = rusqlite::Connection::open(db)?;
        let remaining: i64 = connection.query_row("SELECT COUNT(*) FROM verification_runs", [], |row| row.get(0))?;
        let devices: i64 = connection.query_row("SELECT COUNT(*) FROM devices", [], |row| row.get(0))?;
        assert_eq!(remaining, 0);
        assert_eq!(devices, 0);
        Ok(())
    }

    #[test]
    fn only_one_verification_can_hold_a_device_at_a_time() -> Result<()> {
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let store = Store::open_in_memory(dir.path(), clock, Limits::default())?.with_plan_authority(deployment.into(), BTreeMap::new())?;
        store.provision_free_plan(deployment)?;
        let id = ShareId::random(&mut linchpin_share_workflow::os_random)?;
        let device = store.begin_verification(Instant::now(), id).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        let another = ShareId::random(&mut linchpin_share_workflow::os_random)?;
        assert!(matches!(store.begin_verification(Instant::now(), another), Err(Gated::Failed(ApiError(ErrorCode::Conflict)))));
        store.finish_verification(device)?;
        let retry = store.begin_verification(Instant::now(), another).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        store.finish_verification(retry)?;
        Ok(())
    }

    #[test]
    fn verification_reservations_cannot_overwrite_or_remove_an_ordinary_share() -> Result<()> {
        use linchpin_share_workflow::workflow::{SourceFile, Workflow};
        let dir = tempfile::tempdir().map_err(ApiError::from)?;
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let deployment = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let store = Store::open_in_memory(dir.path(), clock, Limits::default())?.with_plan_authority(deployment.into(), BTreeMap::new())?;
        store.provision_free_plan(deployment)?;
        let sender = store.add_sender("Synthetic sender", "sender@example.test")?;
        let code = store.create_enrol_code(&sender)?;
        let (_, credentials) = store.enrol(&code.code, "Synthetic device")?;
        let mut workflow = Workflow::new();
        workflow.add_file(SourceFile { name: "sample.txt".into(), media_type: "text/plain".into(), bytes: b"synthetic".to_vec() })?;
        workflow.review(1024)?;
        let plan = workflow.prepare_upload(&mut linchpin_share_workflow::os_random)?;
        let reserved = store.begin_verification(Instant::now(), plan.id).map_err(|_| ApiError(ErrorCode::ServiceUnavailable))?;
        assert!(matches!(store.create_share(&credentials.access, &plan.create_request()), Err(ApiError(ErrorCode::Conflict))));
        store.finish_verification(reserved)?;

        let mut other = Workflow::new();
        other.add_file(SourceFile { name: "other.txt".into(), media_type: "text/plain".into(), bytes: b"synthetic".to_vec() })?;
        other.review(1024)?;
        let plan = other.prepare_upload(&mut linchpin_share_workflow::os_random)?;
        assert_eq!(store.create_share(&credentials.access, &plan.create_request())?, super::super::CreateOutcome::Created);
        assert!(matches!(store.begin_verification(Instant::now(), plan.id), Err(Gated::Failed(ApiError(ErrorCode::Conflict)))));
        assert!(matches!(store.create_share(&credentials.access, &plan.create_request())?, super::super::CreateOutcome::Existing(_)));
        Ok(())
    }
}
