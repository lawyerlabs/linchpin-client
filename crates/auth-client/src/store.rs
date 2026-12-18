//! OS-protected refresh credential storage and the cross-process credential lock.
//!
//! Linux: freedesktop Secret Service, default collection only, which must be persistent and
//! unlocked. No prompts, no fallback; anything else is `StorageUnavailable`.

use crate::{Error, Result};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Exclusive OS file lock serializing load/refresh/save across processes. The file holds no secret.
pub struct CredentialLock {
    _file: File,
}

impl CredentialLock {
    /// Waits at most thirty seconds for another credential operation.
    pub fn acquire(dir: &Path) -> Result<Self> {
        Self::acquire_until(dir, Instant::now() + Duration::from_secs(30), &AtomicBool::new(false))
    }

    pub(crate) fn acquire_until(dir: &Path, deadline: Instant, cancel: &AtomicBool) -> Result<Self> {
        std::fs::create_dir_all(dir).map_err(|_| Error::Platform)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|_| Error::Platform)?;
        }
        let file =
            File::options().create(true).read(true).write(true).truncate(false).open(dir.join("credential.lock")).map_err(|_| Error::Platform)?;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::TimedOut);
            }
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return Err(Error::Platform),
            }
        }
    }
}

pub use imp::SecretStore;

#[cfg(target_os = "linux")]
mod imp {
    use crate::{Error, Result, Secret, Server};
    use std::collections::HashMap;
    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};
    use zeroize::Zeroizing;

    const DEST: &str = "org.freedesktop.secrets";
    const SERVICE_PATH: &str = "/org/freedesktop/secrets";
    const SERVICE: &str = "org.freedesktop.Secret.Service";
    const COLLECTION: &str = "org.freedesktop.Secret.Collection";
    const ITEM: &str = "org.freedesktop.Secret.Item";
    const APPLICATION: &str = "linchpin-auth-refresh";

    fn unavailable(why: &'static str) -> Error {
        Error::StorageUnavailable(why)
    }

    /// An open Secret Service session bound to a persistent, unlocked default collection.
    pub struct SecretStore {
        conn: Connection,
        session: OwnedObjectPath,
        collection: OwnedObjectPath,
    }

    impl SecretStore {
        /// Uses the user's session bus.
        pub fn open() -> Result<Self> {
            Self::with(Connection::session().map_err(|_| unavailable("no session bus"))?)
        }

        /// Uses an explicit D-Bus address, for an isolated session bus.
        pub fn connect(address: &str) -> Result<Self> {
            let conn = zbus::blocking::connection::Builder::address(address).and_then(|b| b.build()).map_err(|_| unavailable("no session bus"))?;
            Self::with(conn)
        }

        fn with(conn: Connection) -> Result<Self> {
            // shortcut: "plain" relies on the per-user session bus for transport confidentiality; upgrade to "dh" if the bus is ever shared.
            let (_, session): (OwnedValue, OwnedObjectPath) = call(&conn, SERVICE_PATH, SERVICE, "OpenSession", &("plain", Value::from("")))
                .map_err(|_| unavailable("Secret Service not running"))?;
            let collection: OwnedObjectPath = call(&conn, SERVICE_PATH, SERVICE, "ReadAlias", &("default",))?;
            let store = Self { conn, session, collection };
            let path = store.collection.as_str();
            if path == "/" {
                return Err(unavailable("no default collection"));
            }
            if path.ends_with("/collection/session") {
                return Err(unavailable("default collection is not persistent"));
            }
            let locked: OwnedValue = call(&store.conn, path, "org.freedesktop.DBus.Properties", "Get", &(COLLECTION, "Locked"))?;
            if bool::try_from(locked).map_err(|_| unavailable("unexpected Secret Service reply"))? {
                return Err(unavailable("default collection is locked"));
            }
            Ok(store)
        }

        fn items(&self, server: &Server) -> Result<Vec<OwnedObjectPath>> {
            let attributes = HashMap::from([("application", APPLICATION), ("server", server.as_str())]);
            call(&self.conn, self.collection.as_str(), COLLECTION, "SearchItems", &(attributes,))
        }

        pub fn load(&self, server: &Server) -> Result<Option<Secret>> {
            let items = self.items(server)?;
            let item = match items.as_slice() {
                [] => return Ok(None),
                [item] => item,
                _ => return Err(unavailable("duplicate stored credentials")),
            };
            let (_, _, value, _): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) =
                call(&self.conn, item.as_str(), ITEM, "GetSecret", &(&self.session,))?;
            let value = Zeroizing::new(value);
            let text = std::str::from_utf8(&value).map_err(|_| unavailable("stored credential is malformed"))?;
            if !crate::secret::is_hex64(text) {
                return Err(unavailable("stored credential is malformed"));
            }
            Ok(Some(Secret::new(text.to_owned())))
        }

        /// Replaces the stored credential and reads it back before reporting success.
        pub fn save(&self, server: &Server, refresh: &Secret) -> Result<()> {
            let attributes = HashMap::from([("application", APPLICATION), ("server", server.as_str())]);
            let properties = HashMap::from([
                ("org.freedesktop.Secret.Item.Label", Value::from("Linchpin sign-in")),
                ("org.freedesktop.Secret.Item.Attributes", Value::from(attributes)),
            ]);
            let secret = (&self.session, &[] as &[u8], refresh.expose().as_bytes(), "text/plain");
            let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
                call(&self.conn, self.collection.as_str(), COLLECTION, "CreateItem", &(properties, secret, true))?;
            if prompt.as_str() != "/" {
                return Err(unavailable("storage requires an interactive prompt"));
            }
            match self.load(server)? {
                Some(stored) if crate::secret::same(stored.expose(), refresh.expose()) => Ok(()),
                _ => Err(unavailable("saved credential could not be verified")),
            }
        }

        pub fn delete(&self, server: &Server) -> Result<()> {
            for item in self.items(server)? {
                let prompt: OwnedObjectPath = call(&self.conn, item.as_str(), ITEM, "Delete", &())?;
                if prompt.as_str() != "/" {
                    return Err(unavailable("storage requires an interactive prompt"));
                }
            }
            Ok(())
        }
    }

    impl Drop for SecretStore {
        fn drop(&mut self) {
            let _ = self.conn.call_method(Some(DEST), self.session.as_str(), Some("org.freedesktop.Secret.Session"), "Close", &());
        }
    }

    fn call<B, R>(conn: &Connection, path: &str, iface: &str, method: &str, body: &B) -> Result<R>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: for<'d> serde::Deserialize<'d> + Type,
    {
        let reply = conn.call_method(Some(DEST), path, Some(iface), method, body).map_err(|_| unavailable("Secret Service call failed"))?;
        reply.body().deserialize::<R>().map_err(|_| unavailable("unexpected Secret Service reply"))
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use crate::{Error, Result, Secret, Server};

    /// Not qualified on this platform; never constructed.
    pub struct SecretStore {
        never: std::convert::Infallible,
    }

    impl SecretStore {
        pub fn open() -> Result<Self> {
            Err(Error::Unsupported)
        }

        pub fn connect(_address: &str) -> Result<Self> {
            Err(Error::Unsupported)
        }

        pub fn load(&self, _: &Server) -> Result<Option<Secret>> {
            match self.never {}
        }

        pub fn save(&self, _: &Server, _: &Secret) -> Result<()> {
            match self.never {}
        }

        pub fn delete(&self, _: &Server) -> Result<()> {
            match self.never {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_credential_lock_can_be_cancelled_or_timed_out_without_stealing_it() {
        let dir = std::env::temp_dir().join(format!("linchpin-auth-lock-deadline-{}", std::process::id()));
        let held = CredentialLock::acquire(&dir).unwrap();
        assert!(matches!(
            CredentialLock::acquire_until(&dir, Instant::now() + Duration::from_secs(1), &AtomicBool::new(true)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(CredentialLock::acquire_until(&dir, Instant::now(), &AtomicBool::new(false)), Err(Error::TimedOut)));
        drop(held);
        assert!(CredentialLock::acquire_until(&dir, Instant::now() + Duration::from_secs(1), &AtomicBool::new(false)).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
