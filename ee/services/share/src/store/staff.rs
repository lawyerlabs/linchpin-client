//! Staff-side share writes and reads: the Auth user's linked sender, resolved in the same
//! transaction as the write it authorises. The device-token routes call the same bodies through
//! `authenticate`; this module only changes how the caller is found.

use super::admin::add_linked_sender_in;
use super::credentials::{staff_read_caller, staff_sender, staff_write_caller};
use super::shares::{CreateOutcome, PartPlan, PreparedCreate, delete_in, list_in, plan_part_in};
use super::{Gated, Result, Store};
use crate::ApiError;
use crate::admission::Identity;
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::{CreateShareRequest, ErrorCode, ShareList, ShareState};
use std::path::Path;
use std::time::Instant;

/// The Auth user and device that an admitted staff check named. Read from the allow decision,
/// never from the request body.
pub(crate) struct Staff<'a> {
    pub auth_installation: &'a str,
    pub identity: &'a Identity,
}

impl Store {
    /// Test only: how many device rows exist, to prove a read created none.
    #[cfg(test)]
    pub(crate) fn device_rows(&self) -> Result<i64> {
        self.tx(|tx, _| Ok(tx.query_row("SELECT COUNT(*) FROM devices", [], |r| r.get(0))?))
    }

    /// Test only: how many share rows exist, to prove a refusal wrote none.
    #[cfg(test)]
    pub(crate) fn share_rows(&self) -> Result<i64> {
        self.tx(|tx, _| Ok(tx.query_row("SELECT COUNT(*) FROM shares", [], |r| r.get(0))?))
    }

    /// Staff create, a gated write. On first publish an admitted user with no sender gets a linked
    /// one, named by the Auth user ID; a disabled sender stays refused. The Share device is made
    /// here too. Both happen only after the `effect` check was sent within the gate.
    pub(crate) fn staff_create_gated(
        &self,
        sent: Instant,
        who: &Staff<'_>,
        req: &CreateShareRequest,
        prepared: &PreparedCreate,
    ) -> std::result::Result<CreateOutcome, Gated> {
        self.tx_gated(sent, |tx, now| {
            if let Err(ApiError(ErrorCode::NotAvailable)) = staff_sender(tx, who.auth_installation, &who.identity.user_id) {
                add_linked_sender_in(tx, now, who.auth_installation, &who.identity.user_id, &who.identity.user_id)?;
            }
            let caller = staff_write_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id, now)?;
            self.create_in(tx, now, &caller, req, prepared)
        })
    }

    /// Staff part store, a gated write. The check that planned the part ran earlier.
    pub(crate) fn staff_finish_part_gated(
        &self,
        sent: Instant,
        who: &Staff<'_>,
        id: &ShareId,
        at: (u32, u32, u64),
        temp: &Path,
    ) -> std::result::Result<(), Gated> {
        self.tx_gated(sent, |tx, now| {
            let caller = staff_write_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id, now)?;
            self.finish_part_in(tx, &caller, id, at, temp)
        })
    }

    /// Staff part plan, a read. It never creates a device.
    pub(crate) fn staff_plan_part(&self, who: &Staff<'_>, id: &ShareId, object: u32, part: u32, declared_len: Option<u64>) -> Result<PartPlan> {
        self.tx(|tx, _| {
            let caller = staff_read_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id)?;
            plan_part_in(tx, &caller, id, object, part, declared_len)
        })
    }

    /// Staff commit, a gated write. Same result as `commit_share`: `AllowanceExceeded` when the
    /// plan refuses.
    pub(crate) fn staff_commit_gated(
        &self,
        sent: Instant,
        who: &Staff<'_>,
        id: &ShareId,
        idempotency_key: &str,
    ) -> std::result::Result<(ShareState, i64), Gated> {
        let ready = self.tx_gated(sent, |tx, now| {
            let caller = staff_write_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id, now)?;
            self.commit_in(tx, now, &caller, id, idempotency_key)
        })?;
        ready.ok_or(Gated::Failed(crate::ApiError(ErrorCode::AllowanceExceeded)))
    }

    /// Staff list, a read. Lists only the linked sender's shares and never creates a device.
    pub(crate) fn staff_list(&self, who: &Staff<'_>) -> Result<ShareList> {
        self.tx(|tx, _| {
            let caller = staff_read_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id)?;
            list_in(tx, &caller)
        })
    }

    /// Staff delete, a gated write. Ciphertext is removed after the commit, as on the device path.
    pub(crate) fn staff_delete_gated(&self, sent: Instant, who: &Staff<'_>, id: &ShareId) -> std::result::Result<(), Gated> {
        let id_text = id.encode();
        self.tx_gated(sent, |tx, now| {
            let caller = staff_write_caller(tx, who.auth_installation, &who.identity.user_id, &who.identity.device_id, now)?;
            delete_in(tx, now, &caller, &id_text)
        })?;
        self.remove_ciphertext(&[id_text]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::config::Limits;
    use crate::error::{Checked, Must};
    use std::sync::Arc;

    const AUTH_INSTALLATION: &str = "lpa_00000000000000000000000000000001";

    fn store() -> Checked<(tempfile::TempDir, Store)> {
        let dir = tempfile::tempdir().must()?;
        let store = Store::open_in_memory(dir.path(), Arc::new(ManualClock::new(1_800_000_000)), Limits::default()).must()?;
        Ok((dir, store))
    }

    fn identity(user: &str, device: &str) -> Identity {
        Identity { firm_id: "firm-test".to_owned(), user_id: user.to_owned(), device_id: device.to_owned() }
    }

    fn device_count(store: &Store) -> Checked<i64> {
        store.device_rows().must()
    }

    /// The write resolver, as a gated write uses it.
    fn staff_device(store: &Store, id: &Identity) -> Result<Option<String>> {
        store.tx(|tx, now| {
            let caller = staff_write_caller(tx, AUTH_INSTALLATION, &id.user_id, &id.device_id, now)?;
            Ok(Some(caller.device_id))
        })
    }

    #[test]
    fn an_unlinked_user_is_refused_and_no_device_is_made() -> Checked<()> {
        let (_dir, store) = store()?;
        let who = identity("usr_unlinked", "dvc_auth_1");
        let staff = Staff { auth_installation: AUTH_INSTALLATION, identity: &who };
        let before = device_count(&store)?;
        let id = ShareId::parse("AAAAAAAAAAAAAAAAAAAAAA").must()?;
        let err = store.staff_plan_part(&staff, &id, 0, 0, None);
        assert!(err.is_err());
        assert_eq!(device_count(&store)?, before);
        Ok(())
    }

    #[test]
    fn a_disabled_sender_is_refused() -> Checked<()> {
        let (_dir, store) = store()?;
        let sender = store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "Synthetic").must()?;
        store.disable_sender(&sender).must()?;
        let who = identity("usr_one", "dvc_auth_1");
        assert!(staff_device(&store, &who).is_err());
        Ok(())
    }

    #[test]
    fn a_device_linked_to_another_sender_is_refused() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let other = store.add_linked_sender(AUTH_INSTALLATION, "usr_two", "Two").must()?;
        store
            .conn
            .lock()
            .must()?
            .execute("INSERT INTO devices (id, sender_id, name, created_at, auth_device_id) VALUES ('dev_other', ?1, 'x', 0, 'dvc_shared')", [&other])
            .must()?;
        let who = identity("usr_one", "dvc_shared");
        assert!(staff_device(&store, &who).is_err(), "an auth device owned by another sender must not be used");
        Ok(())
    }

    #[test]
    fn a_read_never_creates_a_device() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let before = device_count(&store)?;
        let listed = store.tx(|tx, _| staff_read_caller(tx, AUTH_INSTALLATION, "usr_one", "dvc_fresh"));
        assert!(listed.is_ok(), "a fresh Auth device can read its sender's shares");
        assert_eq!(device_count(&store)?, before);
        Ok(())
    }

    #[test]
    fn a_read_refuses_a_revoked_or_foreign_device() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let other = store.add_linked_sender(AUTH_INSTALLATION, "usr_two", "Two").must()?;
        let mine = staff_device(&store, &identity("usr_one", "dvc_mine")).must()?.must()?;
        store.revoke_device(&mine).must()?;
        store
            .conn
            .lock()
            .must()?
            .execute("INSERT INTO devices (id, sender_id, name, created_at, auth_device_id) VALUES ('dev_other', ?1, 'x', 0, 'dvc_shared')", [&other])
            .must()?;
        for device in ["dvc_mine", "dvc_shared"] {
            let read = store.tx(|tx, _| staff_read_caller(tx, AUTH_INSTALLATION, "usr_one", device));
            assert!(read.is_err(), "{device} must not read");
        }
        Ok(())
    }

    #[test]
    fn a_write_makes_the_device_once_and_reuses_it() -> Checked<()> {
        let (_dir, store) = store()?;
        store.add_linked_sender(AUTH_INSTALLATION, "usr_one", "One").must()?;
        let make = || {
            store.tx(|tx, now| {
                let caller = staff_write_caller(tx, AUTH_INSTALLATION, "usr_one", "dvc_first", now)?;
                Ok(caller.device_id)
            })
        };
        let first = make().must()?;
        let second = make().must()?;
        assert_eq!(first, second, "the same auth device maps to one Share device");
        assert_eq!(device_count(&store)?, 1);
        Ok(())
    }
}
