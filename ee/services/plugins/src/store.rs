use crate::{Failure, Outcome};
use linchpin_plugin_contract::sha256_hex;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{path::Path, sync::Mutex};

pub(crate) struct Store(Mutex<Connection>);

pub(crate) struct ActiveInstall {
    pub digest: String,
    pub epoch: i64,
    pub manifest: Vec<u8>,
    pub approval: Vec<u8>,
}

pub(crate) struct Confirmation<'a> {
    pub actor: &'a str,
    pub package: &'a str,
    pub epoch: i64,
    pub action: &'a str,
    pub request_hash: &'a str,
}

impl Store {
    pub(crate) fn open(path: &Path) -> Outcome<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(include_str!("schema.sql"))?;
        Ok(Self(Mutex::new(conn)))
    }

    fn connection(&self) -> Outcome<std::sync::MutexGuard<'_, Connection>> {
        self.0.lock().map_err(|_| Failure::Unavailable)
    }

    pub(crate) fn upload(&self, actor: &str, package: &str, digest: &str, manifest: &[u8]) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT OR IGNORE INTO packages VALUES (?1, ?2, ?3)", params![package, digest, manifest])?;
        audit(&tx, actor, package, Some(digest), "uploaded")?;
        tx.commit()?;
        Ok(())
    }

    /// Records a shipped (release) package.
    ///
    /// Audit history is never used as state: a deleted audit row must not
    /// wipe a valid install. Old rows are cleared only when no install for
    /// the package holds a valid app manifest for it (a stale external
    /// package). The `shipped` audit is written
    /// only on the first insert of this digest.
    pub(crate) fn record_shipped(&self, package: &str, digest: &str, manifest: &[u8]) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let first_insert =
            !tx.query_row("SELECT EXISTS(SELECT 1 FROM packages WHERE package=?1 AND digest=?2)", params![package, digest], |r| r.get::<_, bool>(0))?;
        let valid_install = tx
            .prepare("SELECT p.manifest FROM installs i JOIN packages p USING (package, digest) WHERE i.package=?1")?
            .query_map([package], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .any(|stored| is_app_manifest(stored, package));
        if !valid_install {
            // Confirmations first: they reference installs.
            let confirmations = tx.execute("DELETE FROM confirmations WHERE package=?1", [package])?;
            tx.execute("DELETE FROM key_changes WHERE package=?1", [package])?;
            tx.execute("DELETE FROM template_publishers WHERE package=?1", [package])?;
            let grants = tx.execute("DELETE FROM access_grants WHERE package=?1", [package])?;
            let installs = tx.execute("DELETE FROM installs WHERE package=?1", [package])?;
            if confirmations + grants + installs > 0 {
                audit(&tx, "release", package, Some(digest), "shipped_cleared")?;
            }
        }
        tx.execute("INSERT OR IGNORE INTO packages VALUES (?1, ?2, ?3)", params![package, digest, manifest])?;
        if first_insert {
            audit(&tx, "release", package, Some(digest), "shipped")?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn manifest(&self, package: &str, digest: &str) -> Outcome<Vec<u8>> {
        self.connection()?
            .query_row("SELECT manifest FROM packages WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotFound)
    }

    pub(crate) fn approve(&self, actor: &str, package: &str, digest: &str, approval: &[u8]) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO approvals VALUES (?1, ?2, ?3) ON CONFLICT(package,digest) DO UPDATE SET approval=excluded.approval",
            params![package, digest, approval],
        )?;
        tx.execute("UPDATE installs SET epoch=epoch+1 WHERE package=?1 AND digest=?2", params![package, digest])?;
        audit(&tx, actor, package, Some(digest), "approved")?;
        tx.commit()?;
        Ok(())
    }

    /// Empties the approval bytes, keeping the row so `installs` foreign keys stay valid.
    /// A ready install of this digest is disabled in the same transaction. A second
    /// revoke of an already-empty approval is a no-op with no audit event.
    pub(crate) fn revoke(&self, actor: &str, package: &str, digest: &str) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<Vec<u8>> =
            tx.query_row("SELECT approval FROM approvals WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0)).optional()?;
        let Some(current) = current else { return Err(Failure::NotFound) };
        if current.is_empty() {
            return Ok(());
        }
        tx.execute("UPDATE approvals SET approval=X'' WHERE package=?1 AND digest=?2", params![package, digest])?;
        tx.execute("UPDATE installs SET state='disabled', epoch=epoch+1 WHERE package=?1 AND digest=?2 AND state='ready'", params![package, digest])?;
        audit(&tx, actor, package, Some(digest), "approval_revoked")?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn approval(&self, package: &str, digest: &str) -> Outcome<Vec<u8>> {
        self.connection()?
            .query_row("SELECT approval FROM approvals WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotReady)
    }

    pub(crate) fn enable(&self, actor: &str, package: &str, digest: &str, checked_approval: &[u8]) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Vec<u8> = tx
            .query_row("SELECT approval FROM approvals WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotReady)?;
        if current != checked_approval {
            return Err(Failure::NotReady);
        }
        tx.execute(
            "INSERT INTO installs VALUES (?1, ?2, 'ready', 1)
             ON CONFLICT(package) DO UPDATE SET digest=excluded.digest, state='ready', epoch=installs.epoch+1",
            params![package, digest],
        )?;
        audit(&tx, actor, package, Some(digest), "ready")?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn stop(&self, actor: &str, package: &str, remove: bool) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state = if remove { "removed" } else { "disabled" };
        let digest: String = tx
            .query_row(
                "UPDATE installs SET state=?2, epoch=epoch+1 WHERE package=?1 AND state!='removed' RETURNING digest",
                params![package, state],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Failure::NotFound)?;
        if remove {
            tx.execute("DELETE FROM template_publishers WHERE package=?1", [package])?;
            tx.execute("DELETE FROM access_grants WHERE package=?1", [package])?;
            tx.execute("DELETE FROM key_changes WHERE package=?1", [package])?;
        }
        audit(&tx, actor, package, Some(&digest), state)?;
        tx.commit()?;
        Ok(())
    }

    /// Records an administrator's request and blocks calls until `finish_key_change`
    /// or `stop` completes it. An empty `secret` means the whole package.
    pub(crate) fn begin_key_change(&self, actor: &str, package: &str, secret: &str, decision: &str) -> Outcome<()> {
        self.key_change(actor, package, secret, decision, "INSERT OR IGNORE INTO key_changes VALUES (?1, ?2)")
    }

    pub(crate) fn finish_key_change(&self, actor: &str, package: &str, secret: &str, decision: &str) -> Outcome<()> {
        self.key_change(actor, package, secret, decision, "DELETE FROM key_changes WHERE package=?1 AND secret=?2")
    }

    fn key_change(&self, actor: &str, package: &str, secret: &str, decision: &str, change: &str) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digest: String = tx
            .query_row("UPDATE installs SET epoch=epoch+1 WHERE package=?1 AND state!='removed' RETURNING digest", [package], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotFound)?;
        tx.execute(change, params![package, secret])?;
        audit(&tx, actor, package, Some(&digest), decision)?;
        tx.commit()?;
        Ok(())
    }

    /// Any unfinished key change or uninstall for the package.
    pub(crate) fn changing(&self, package: &str) -> Outcome<bool> {
        changing(&*self.connection()?, package)
    }

    /// An unfinished change to this key, or an unfinished uninstall.
    pub(crate) fn key_changing(&self, package: &str, secret: &str) -> Outcome<bool> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS (SELECT 1 FROM key_changes WHERE package=?1 AND secret IN (?2, ''))",
            params![package, secret],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn installed(&self, package: &str) -> Outcome<bool> {
        Ok(self
            .connection()?
            .query_row("SELECT EXISTS (SELECT 1 FROM installs WHERE package=?1 AND state!='removed')", [package], |row| row.get(0))?)
    }

    pub(crate) fn removed_packages(&self) -> Outcome<Vec<String>> {
        let conn = self.connection()?;
        let mut query = conn.prepare("SELECT package FROM installs WHERE state='removed'")?;
        let rows = query.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn grant(&self, actor: &str, package: &str, staff: &str, allow: bool) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digest: String = tx
            .query_row("UPDATE installs SET epoch=epoch+1 WHERE package=?1 AND state!='removed' RETURNING digest", [package], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotFound)?;
        if allow {
            if tx.execute("INSERT OR IGNORE INTO access_grants VALUES (?1, ?2)", params![package, staff])? > 0 {
                // New access starts without the right to publish templates.
                tx.execute("DELETE FROM template_publishers WHERE package=?1 AND staff=?2", params![package, staff])?;
            }
        } else {
            tx.execute("DELETE FROM template_publishers WHERE package=?1 AND staff=?2", params![package, staff])?;
            tx.execute("DELETE FROM access_grants WHERE package=?1 AND staff=?2", params![package, staff])?;
        }
        audit(&tx, actor, package, Some(&digest), if allow { "access_granted" } else { "access_revoked" })?;
        tx.commit()?;
        Ok(())
    }

    /// Gives or removes the right to publish templates. Only a person with access can get it.
    pub(crate) fn publisher(&self, actor: &str, package: &str, staff: &str, allow: bool) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digest: String = tx
            .query_row("SELECT digest FROM installs WHERE package=?1 AND state!='removed'", [package], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotFound)?;
        if allow {
            let granted: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM access_grants WHERE package=?1 AND staff=?2)", params![package, staff], |row| row.get(0))?;
            if !granted {
                return Err(Failure::Changed);
            }
            tx.execute("INSERT OR IGNORE INTO template_publishers VALUES (?1, ?2)", params![package, staff])?;
        } else {
            tx.execute("DELETE FROM template_publishers WHERE package=?1 AND staff=?2", params![package, staff])?;
        }
        audit(&tx, actor, package, Some(&digest), if allow { "publisher_granted" } else { "publisher_revoked" })?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn publishers(&self, package: &str) -> Outcome<Vec<String>> {
        let conn = self.connection()?;
        let mut query = conn.prepare("SELECT staff FROM template_publishers WHERE package=?1 ORDER BY staff")?;
        let rows = query.query_map([package], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn active(&self, package: &str) -> Outcome<ActiveInstall> {
        self.connection()?
            .query_row(
                "SELECT i.digest,i.epoch,p.manifest,a.approval FROM installs i
             JOIN packages p USING(package,digest) JOIN approvals a USING(package,digest)
             WHERE i.package=?1 AND i.state='ready'",
                [package],
                |row| Ok(ActiveInstall { digest: row.get(0)?, epoch: row.get(1)?, manifest: row.get(2)?, approval: row.get(3)? }),
            )
            .optional()?
            .ok_or(Failure::NotReady)
    }

    pub(crate) fn install_manifest(&self, package: &str) -> Outcome<Vec<u8>> {
        self.connection()?
            .query_row(
                "SELECT p.manifest FROM installs i JOIN packages p USING (package, digest) WHERE i.package=?1 AND i.state!='removed'",
                [package],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Failure::NotFound)
    }

    pub(crate) fn check_access(&self, package: &str, actor: &str, epoch: i64) -> Outcome<()> {
        let conn = self.connection()?;
        authorized_digest(&conn, package, actor, epoch).map(|_| ())
    }

    /// The ready installs that this person can use, from one read of the database.
    pub(crate) fn staff_installs(&self, actor: &str) -> Outcome<Vec<(String, ActiveInstall)>> {
        let conn = self.connection()?;
        let mut query = conn.prepare(
            "SELECT i.package,i.digest,i.epoch,p.manifest,a.approval FROM installs i JOIN access_grants g USING(package)
             JOIN packages p USING(package,digest) JOIN approvals a USING(package,digest)
             WHERE g.staff=?1 AND i.state='ready' ORDER BY i.package",
        )?;
        let rows = query
            .query_map([actor], |row| {
                Ok((row.get(0)?, ActiveInstall { digest: row.get(1)?, epoch: row.get(2)?, manifest: row.get(3)?, approval: row.get(4)? }))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn inventory(&self) -> Outcome<Vec<serde_json::Value>> {
        let conn = self.connection()?;
        let mut query = conn.prepare(
            "SELECT p.package, p.digest,
            CASE WHEN i.state IS NOT NULL THEN i.state WHEN a.digest IS NOT NULL AND length(a.approval) > 0 THEN 'approved' ELSE 'uploaded' END
            FROM packages p LEFT JOIN approvals a USING (package, digest)
            LEFT JOIN installs i ON i.package=p.package AND i.digest=p.digest ORDER BY p.package, p.digest",
        )?;
        let rows = query
            .query_map([], |row| {
                let package: String = row.get(0)?;
                let digest: String = row.get(1)?;
                let state: String = row.get(2)?;
                Ok(serde_json::json!({"package": package, "digest": digest, "state": state}))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn package_detail(&self, package: &str, digest: &str) -> Outcome<(Vec<u8>, String)> {
        let conn = self.connection()?;
        let manifest: Vec<u8> = conn
            .query_row("SELECT manifest FROM packages WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0))
            .optional()?
            .ok_or(Failure::NotFound)?;
        let state: Option<String> =
            conn.query_row("SELECT state FROM installs WHERE package=?1 AND digest=?2", params![package, digest], |row| row.get(0)).optional()?;
        let approved: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM approvals WHERE package=?1 AND digest=?2 AND length(approval) > 0)",
            params![package, digest],
            |row| row.get(0),
        )?;
        let state = match state {
            Some(state) => state,
            None if approved => "approved".to_owned(),
            None => "uploaded".to_owned(),
        };
        Ok((manifest, state))
    }

    pub(crate) fn access_list(&self, package: &str) -> Outcome<Vec<String>> {
        if !self.installed(package)? {
            return Err(Failure::NotFound);
        }
        let conn = self.connection()?;
        let mut query = conn.prepare("SELECT staff FROM access_grants WHERE package=?1 ORDER BY staff")?;
        let rows = query.query_map([package], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn audit_list(&self) -> Outcome<Vec<serde_json::Value>> {
        let conn = self.connection()?;
        let mut query = conn.prepare("SELECT at,actor,package,digest,decision FROM audit_events ORDER BY id DESC LIMIT 500")?;
        let rows = query
            .query_map([], |row| {
                let at: i64 = row.get(0)?;
                let actor: String = row.get(1)?;
                let package: String = row.get(2)?;
                let digest: Option<String> = row.get(3)?;
                let decision: String = row.get(4)?;
                Ok(serde_json::json!({"time": at, "actor": actor, "package": package, "digest": digest, "decision": decision}))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub(crate) fn audit_refusal(&self, actor: &str, package: &str) -> Outcome<()> {
        let conn = self.connection()?;
        let known: Option<(String, String)> =
            conn.query_row("SELECT package,digest FROM installs WHERE package=?1", [package], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        let (package, digest) = known.as_ref().map_or(("unknown", None), |(id, digest)| (id.as_str(), Some(digest.as_str())));
        audit(&conn, actor, package, digest, "refused")
    }

    pub(crate) fn audit(&self, actor: &str, package: &str, digest: Option<&str>, decision: &str) -> Outcome<()> {
        let conn = self.connection()?;
        audit(&conn, actor, package, digest, decision)
    }

    pub(crate) fn confirm(&self, token: &str, confirmation: &Confirmation<'_>, now: i64) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM confirmations WHERE expires_at <= ?1", [now])?;
        let updated = tx.execute(
            "INSERT INTO confirmations
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
             WHERE (SELECT COUNT(*) FROM confirmations WHERE staff=?2) < 32",
            params![
                sha256_hex(token.as_bytes()),
                confirmation.actor,
                confirmation.package,
                confirmation.epoch,
                confirmation.action,
                confirmation.request_hash,
                now + 300
            ],
        )?;
        if updated != 1 {
            return Err(Failure::Rejected);
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn begin_dispatch(&self, confirmation: &Confirmation<'_>, token: Option<&str>) -> Outcome<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digest = authorized_digest(&tx, confirmation.package, confirmation.actor, confirmation.epoch)?;
        if changing(&tx, confirmation.package)? {
            return Err(Failure::SetupRequired);
        }
        if let Some(token) = token {
            let deleted = tx.execute(
                "DELETE FROM confirmations WHERE token_hash=?1 AND staff=?2 AND package=?3 AND epoch=?4 AND action=?5
                 AND request_hash=?6 AND expires_at>?7",
                params![
                    sha256_hex(token.as_bytes()),
                    confirmation.actor,
                    confirmation.package,
                    confirmation.epoch,
                    confirmation.action,
                    confirmation.request_hash,
                    chrono::Utc::now().timestamp()
                ],
            )?;
            if deleted != 1 {
                return Err(Failure::Rejected);
            }
        }
        audit(&tx, confirmation.actor, confirmation.package, Some(&digest), "dispatching")?;
        tx.commit()?;
        Ok(())
    }
}

/// Structural check only: the stored bytes must be an app manifest for this
/// package. Signature verification happens before `record_shipped` is called.
fn is_app_manifest(raw: &[u8], package: &str) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(raw) else { return false };
    let app = match linchpin_plugin_contract::app::AppPlugin::from_package_id(package) {
        Some(app) => app,
        None => return false,
    };
    value.get("schema").and_then(serde_json::Value::as_u64) == Some(2)
        && value.get("type").and_then(serde_json::Value::as_str) == Some("app")
        && value.get("id").and_then(serde_json::Value::as_str) == Some(package)
        && value.get("app").and_then(serde_json::Value::as_str) == Some(app.name())
        && value.get("version").and_then(serde_json::Value::as_str).is_some_and(|v| !v.is_empty())
        && value.get("label").and_then(serde_json::Value::as_str).is_some_and(|v| !v.is_empty())
}

fn changing(conn: &Connection, package: &str) -> Outcome<bool> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM key_changes WHERE package=?1)", [package], |row| row.get(0))?)
}

fn authorized_digest(conn: &Connection, package: &str, actor: &str, epoch: i64) -> Outcome<String> {
    conn.query_row(
        "SELECT i.digest FROM access_grants g JOIN installs i USING (package)
         WHERE g.package=?1 AND g.staff=?2 AND i.epoch=?3 AND i.state='ready'",
        params![package, actor, epoch],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(Failure::Denied)
}

fn audit(conn: &Connection, actor: &str, package: &str, digest: Option<&str>, decision: &str) -> Outcome<()> {
    conn.execute(
        "INSERT INTO audit_events (at,actor,package,digest,decision) VALUES (?1,?2,?3,?4,?5)",
        params![chrono::Utc::now().timestamp(), actor, package, digest, decision],
    )?;
    Ok(())
}
