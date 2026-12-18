//! Sign-in, refresh, session and sign-out. Blocking: callers run these off the UI thread.

use crate::callback::Pending;
use crate::transport::{Delegated, Server, SessionInfo, Tokens, Transport, Trust};
use crate::{CredentialLock, Error, Result, Secret, SecretStore};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Server answers last 600 s; refresh earlier to absorb clock and transit skew.
const ACCESS_LIFETIME: Duration = Duration::from_secs(540);

pub struct Config {
    pub server: Server,
    pub trust: Trust,
    /// Non-secret state for an isolated Secret Service bus.
    pub state_dir: PathBuf,
    pub device_name: String,
    /// Explicit Secret Service bus; `None` uses the session bus.
    pub bus_address: Option<String>,
}

pub struct Client {
    transport: Transport,
    credential_lock_dir: PathBuf,
    device_name: String,
    bus_address: Option<String>,
    access: Option<(Secret, Instant)>,
    callback_failures: Arc<AtomicUsize>,
}

impl Client {
    pub fn new(config: Config) -> Result<Self> {
        if !crate::PLATFORM_QUALIFIED {
            return Err(Error::Unsupported);
        }
        let credential_lock_dir = if config.bus_address.is_some() { config.state_dir } else { credential_lock_dir().ok_or(Error::Platform)? };
        Ok(Self {
            transport: Transport::new(config.server, &config.trust)?,
            credential_lock_dir,
            device_name: config.device_name,
            bus_address: config.bus_address,
            access: None,
            callback_failures: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn server(&self) -> &Server {
        self.transport.server()
    }

    fn store(&self) -> Result<SecretStore> {
        match &self.bus_address {
            Some(address) => SecretStore::connect(address),
            None => SecretStore::open(),
        }
    }

    /// Checks protected storage before any browser flow, so sign-in never succeeds unsaved.
    pub fn check_storage(&self) -> Result<()> {
        self.store().map(drop)
    }

    /// Opens the loopback port and builds the authorize URL.
    pub fn begin(&self) -> Result<Pending> {
        self.callback_failures.store(0, Ordering::Relaxed);
        Pending::bind_with_counter(self.server(), self.callback_failures.clone())
    }

    /// Non-authorizing progress shared with the native UI; values contain no proof material.
    pub fn callback_failures(&self) -> Arc<AtomicUsize> {
        self.callback_failures.clone()
    }

    /// Waits for an authentic callback, then persists its credential before success.
    pub fn complete(&mut self, pending: Pending, timeout: Duration, cancel: &AtomicBool) -> Result<SessionInfo> {
        self.complete_with_launcher(pending, timeout, cancel, None)
    }

    fn complete_with_launcher(
        &mut self,
        pending: Pending,
        timeout: Duration,
        cancel: &AtomicBool,
        launcher: Option<&Receiver<bool>>,
    ) -> Result<SessionInfo> {
        let deadline = Instant::now().checked_add(timeout).ok_or(Error::TimedOut)?;
        pending.run_until(deadline, cancel, || self.complete_loop(&pending, deadline, cancel, launcher))
    }

    fn complete_loop(&mut self, pending: &Pending, deadline: Instant, cancel: &AtomicBool, launcher: Option<&Receiver<bool>>) -> Result<SessionInfo> {
        let store = self.store()?;
        loop {
            let remaining = flow_remaining(deadline, cancel)?;
            let callback = pending.wait_with_launcher(remaining, cancel, launcher)?;
            let body = json!({
                "code": callback.code().expose(), "state": pending.state().expose(),
                "redirect_uri": pending.redirect_uri(), "code_verifier": pending.verifier().expose(),
                "device_name": self.device_name,
            });
            let result = self.exchange(&store, &body, cancel, deadline);
            callback.finish(matches!(result, Ok(Some(_))));
            match result {
                // Only a rejection BEFORE issuance is a stray callback.
                Ok(None) => {
                    pending.note_invalid_callback();
                    continue;
                }
                Ok(Some(info)) => return Ok(info),
                Err(error) => return Err(error),
            }
        }
    }

    fn exchange(&mut self, store: &SecretStore, body: &serde_json::Value, cancel: &AtomicBool, deadline: Instant) -> Result<Option<SessionInfo>> {
        let _lock = CredentialLock::acquire_until(&self.credential_lock_dir, deadline, cancel)?;
        let previous = store.load(self.server())?;
        let remaining = flow_remaining(deadline, cancel)?;
        let tokens: Tokens = match self.transport.post_with_timeout("native/exchange", body, remaining) {
            Ok(Some(tokens)) => tokens,
            Ok(None) => return Err(Error::Protocol),
            Err(error) => {
                flow_remaining(deadline, cancel)?;
                return if error == Error::Rejected { Ok(None) } else { Err(error) };
            }
        };
        let until = access_deadline(&tokens).map_err(|error| self.discard_new(&tokens.refresh_token, error))?;
        if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
            let error = if cancel.load(Ordering::SeqCst) { Error::Cancelled } else { Error::TimedOut };
            return Err(self.discard_new(&tokens.refresh_token, error));
        }
        if let Some(previous) = previous {
            flow_remaining(deadline, cancel)
                .and_then(|remaining| self.revoke_with_timeout(&previous, remaining))
                .map_err(|error| self.discard_new(&tokens.refresh_token, error))?;
        }
        if let Err(error) = store.save(self.server(), &tokens.refresh_token) {
            self.access = None;
            let error = self.discard_new(&tokens.refresh_token, error);
            let _ = store.delete(self.server());
            return Err(error);
        }
        self.access = Some((Secret::new(tokens.access_token.expose().to_owned()), until));
        let result = self.fetch_session();
        if matches!(result, Err(Error::AccountDisabled | Error::DeviceRevoked | Error::Expired | Error::Rejected)) {
            self.access = None;
            store.delete(self.server())?;
        }
        if let Err(error) = flow_remaining(deadline, cancel) {
            self.access = None;
            let error = self.discard_new(&tokens.refresh_token, error);
            let _ = store.delete(self.server());
            return Err(error);
        }
        result.map(Some)
    }

    fn discard_new(&self, refresh: &Secret, error: Error) -> Error {
        match self.revoke_with_timeout(refresh, Duration::from_secs(1)) {
            Ok(()) => error,
            Err(_) => Error::CleanupIncomplete,
        }
    }

    /// Full browser sign-in. The launcher is monitored without waiting for the user's browser to exit.
    pub fn sign_in(&mut self, timeout: Duration, cancel: &AtomicBool) -> Result<SessionInfo> {
        let deadline = Instant::now().checked_add(timeout).ok_or(Error::TimedOut)?;
        self.check_storage()?;
        let remaining = flow_remaining(deadline, cancel)?;
        if let Err(error) = self.transport.probe(remaining) {
            flow_remaining(deadline, cancel)?;
            return Err(error);
        }
        flow_remaining(deadline, cancel)?;
        let pending = self.begin()?;
        let launcher = open_browser(pending.authorize_url())?;
        self.complete_with_launcher(pending, deadline.saturating_duration_since(Instant::now()), cancel, Some(&launcher))
    }

    /// Rotates the stored refresh credential under the cross-process lock.
    pub fn refresh(&mut self) -> Result<()> {
        let store = self.store()?;
        let _lock = CredentialLock::acquire(&self.credential_lock_dir)?;
        let refresh = store.load(self.server())?.ok_or(Error::NotSignedIn)?;
        let tokens: Tokens = match self.transport.post("native/refresh", &json!({ "refresh_token": refresh.expose() })) {
            Ok(tokens) => tokens.ok_or(Error::Protocol)?,
            Err(e @ (Error::DeviceRevoked | Error::AccountDisabled | Error::Expired | Error::Rejected)) => {
                // The credential is dead server-side; drop it so status is honest.
                self.access = None;
                store.delete(self.server())?;
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        let until = access_deadline(&tokens).map_err(|error| self.discard_new(&tokens.refresh_token, error))?;
        if let Err(error) = store.save(self.server(), &tokens.refresh_token) {
            self.access = None;
            let error = self.discard_new(&tokens.refresh_token, error);
            let _ = store.delete(self.server());
            return Err(error);
        }
        self.access = Some((tokens.access_token, until));
        Ok(())
    }

    /// Current identity. Refreshes first when no fresh access credential is held.
    pub fn session(&mut self) -> Result<SessionInfo> {
        if !self.access.as_ref().is_some_and(|(_, until)| Instant::now() < *until) {
            self.refresh()?;
        }
        let result = self.fetch_session();
        if matches!(result, Err(Error::AccountDisabled | Error::DeviceRevoked | Error::Expired | Error::Rejected)) {
            self.access = None;
        }
        result
    }

    /// Read the active staff directory as an authorized firm administrator.
    pub fn staff_directory(&mut self) -> Result<Vec<crate::StaffUser>> {
        self.session()?;
        let mut after = String::new();
        let mut users = Vec::new();
        for _ in 0..100 {
            let (access, _) = self.access.as_ref().ok_or(Error::NotSignedIn)?;
            let page = self.transport.staff_page(access, &after)?;
            if page.users.iter().any(|user| {
                user.user_id.is_empty()
                    || user.user_id.len() > 128
                    || user.user_id.chars().any(char::is_control)
                    || user.display_name.is_empty()
                    || user.display_name.len() > 200
                    || user.display_name.chars().any(char::is_control)
                    || user.email.is_empty()
                    || user.email.len() > 320
                    || user.email.chars().any(char::is_control)
            }) {
                return Err(Error::Protocol);
            }
            if page.users.windows(2).any(|pair| pair[0].user_id >= pair[1].user_id)
                || page.users.first().is_some_and(|user| user.user_id <= after)
                || page.next_after.as_ref().is_some_and(|cursor| page.users.last().is_none_or(|user| &user.user_id != cursor))
            {
                return Err(Error::Protocol);
            }
            users.extend(page.users);
            if users.len() > 1600 {
                return Err(Error::Protocol);
            }
            match page.next_after {
                None => return Ok(users),
                Some(next) if !next.is_empty() && next > after && next.len() <= 128 && !next.chars().any(char::is_control) => after = next,
                Some(_) => return Err(Error::Protocol),
            }
        }
        Err(Error::Protocol)
    }

    /// A delegated credential for one audience, from the signed-in device. The native access and
    /// refresh credentials never leave this crate; only the audience-bound result does.
    pub fn delegate(&mut self, audience: &str) -> Result<Delegated> {
        if !self.access.as_ref().is_some_and(|(_, until)| Instant::now() < *until) {
            self.refresh()?;
        }
        let (access, _) = self.access.as_ref().ok_or(Error::NotSignedIn)?;
        let result = self.transport.delegate(access, audience).and_then(|d| check_delegated(d, audience));
        if matches!(result, Err(Error::AccountDisabled | Error::DeviceRevoked | Error::Expired | Error::Rejected)) {
            self.access = None;
        }
        result
    }

    fn fetch_session(&self) -> Result<SessionInfo> {
        let (access, _) = self.access.as_ref().ok_or(Error::NotSignedIn)?;
        self.transport.session(access)
    }

    fn revoke(&self, refresh: &Secret) -> Result<()> {
        self.revoke_with_timeout(refresh, Duration::from_secs(20))
    }

    fn revoke_with_timeout(&self, refresh: &Secret, timeout: Duration) -> Result<()> {
        match self.transport.post_with_timeout::<serde_json::Value>("native/revoke", &json!({ "refresh_token": refresh.expose() }), timeout)? {
            None => Ok(()),
            Some(_) => Err(Error::Protocol),
        }
    }

    /// Revokes this device remotely, then deletes the local credential. A failed revoke keeps the
    /// credential so sign-out can be retried; an already-dead credential is just deleted.
    pub fn sign_out(&mut self) -> Result<()> {
        self.access = None;
        let store = self.store()?;
        let _lock = CredentialLock::acquire(&self.credential_lock_dir)?;
        let Some(refresh) = store.load(self.server())? else {
            return Err(Error::NotSignedIn);
        };
        match self.revoke(&refresh) {
            Ok(()) | Err(Error::DeviceRevoked | Error::AccountDisabled | Error::Expired | Error::Rejected) => store.delete(self.server()),
            Err(e) => Err(e),
        }
    }
}

/// Opens `url` in the user's browser. Linux uses `xdg-open`; nothing else is qualified.
///
/// The launcher's exit status arrives on the returned channel; dropping the receiver never blocks
/// the caller and never closes the browser.
pub fn open_browser(url: &str) -> Result<Receiver<bool>> {
    if !cfg!(target_os = "linux") {
        return Err(Error::Unsupported);
    }
    let child = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| Error::Browser)?;
    monitor_browser(child)
}

fn monitor_browser(mut child: std::process::Child) -> Result<Receiver<bool>> {
    let (tx, rx) = channel();
    // Reap the launcher separately: cancellation must not kill the user's browser.
    std::thread::Builder::new()
        .name("auth-browser-launcher".into())
        .spawn(move || {
            let ok = child.wait().is_ok_and(|status| status.success());
            let _ = tx.send(ok);
        })
        .map_err(|_| Error::Browser)?;
    Ok(rx)
}

fn flow_remaining(deadline: Instant, cancel: &AtomicBool) -> Result<Duration> {
    if cancel.load(Ordering::SeqCst) {
        return Err(Error::Cancelled);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() { Err(Error::TimedOut) } else { Ok(remaining) }
}

fn access_deadline(tokens: &Tokens) -> Result<Instant> {
    if !crate::secret::is_hex64(tokens.access_token.expose())
        || !crate::secret::is_hex64(tokens.refresh_token.expose())
        || tokens.device_id.len() != 32
        || !tokens.device_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(Error::Protocol);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| Error::Platform)?.as_secs();
    let expires = u64::try_from(tokens.access_expires_at).map_err(|_| Error::Protocol)?;
    let remaining = expires.checked_sub(now).filter(|seconds| *seconds > 0).ok_or(Error::Expired)?;
    Ok(Instant::now() + Duration::from_secs(remaining).min(ACCESS_LIFETIME))
}

/// Accepts only the audience asked for, a well-formed bearer and installation ID, and a future expiry.
fn check_delegated(delegated: Delegated, audience: &str) -> Result<Delegated> {
    let id_ok = delegated
        .auth_installation_id
        .strip_prefix("lpa_")
        .is_some_and(|rest| rest.len() == 32 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| Error::Platform)?.as_secs();
    let live = u64::try_from(delegated.expires_at).is_ok_and(|expires| expires > now);
    if delegated.audience != audience || !crate::secret::is_hex64(delegated.token.expose()) || !id_ok {
        return Err(Error::Protocol);
    }
    if !live {
        return Err(Error::Expired);
    }
    Ok(delegated)
}

/// Native apps share one lock because Secret Service keys refresh credentials by Auth origin.
fn credential_lock_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    // Reuse the original Sign lock so older Sign installs serialize credential rotation too.
    Some(base.join("linchpin-sign"))
}

/// Saved server address (non-secret) in `state_dir`, if one was saved.
pub fn load_server(state_dir: &Path) -> Option<Server> {
    let text = std::fs::read_to_string(state_dir.join("server")).ok()?;
    Server::parse(&text).ok()
}

pub fn save_server(state_dir: &Path, server: &Server) -> Result<()> {
    std::fs::create_dir_all(state_dir).map_err(|_| Error::Platform)?;
    std::fs::write(state_dir.join("server"), server.as_str()).map_err(|_| Error::Platform)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_a_launcher_does_not_block_flow_cancellation() {
        let child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        struct Cleanup(u32);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::process::Command::new("kill").args(["-TERM", &self.0.to_string()]).status();
            }
        }
        let cleanup = Cleanup(pid);
        let launcher = monitor_browser(child).unwrap();
        let server = Server::parse("https://auth.localhost").unwrap();
        let pending = Pending::bind(&server).unwrap();
        let cancelled = AtomicBool::new(true);
        assert!(matches!(pending.wait_with_launcher(Duration::from_secs(1), &cancelled, Some(&launcher)), Err(Error::Cancelled)));
        drop(cleanup);
        assert!(!launcher.recv_timeout(Duration::from_secs(2)).unwrap());
    }

    #[test]
    fn delegated_credentials_must_match_the_audience_asked_for() {
        let value = |audience: &str, id: &str| {
            serde_json::from_value::<Delegated>(json!({
                "delegated_token": "a".repeat(64), "audience": audience, "auth_installation_id": id, "expires_at": i64::MAX
            }))
            .unwrap()
        };
        let id = format!("lpa_{}", "0".repeat(32));
        assert!(check_delegated(value("x", &id), "x").is_ok());
        assert_eq!(check_delegated(value("y", &id), "x").err(), Some(Error::Protocol));
        assert_eq!(check_delegated(value("x", "lpa_short"), "x").err(), Some(Error::Protocol));
        let mut stale = value("x", &id);
        stale.expires_at = 1;
        assert_eq!(check_delegated(stale, "x").err(), Some(Error::Expired));
        assert!(
            serde_json::from_value::<Delegated>(json!({"delegated_token":"a","audience":"x","auth_installation_id":"b","expires_at":1,"extra":1}))
                .is_err()
        );
    }

    #[test]
    fn token_metadata_requires_an_integer_expiry_and_valid_bearers() {
        let mut value = json!({"device_id":"a".repeat(32), "access_token":"b".repeat(64), "refresh_token":"c".repeat(64), "access_expires_at":{}});
        assert!(serde_json::from_value::<Tokens>(value.clone()).is_err());
        value["access_expires_at"] = json!(i64::MAX);
        let tokens: Tokens = serde_json::from_value(value.clone()).unwrap();
        assert!(access_deadline(&tokens).unwrap() <= Instant::now() + ACCESS_LIFETIME);
        value["access_token"] = json!("not-a-bearer");
        assert_eq!(access_deadline(&serde_json::from_value(value).unwrap()).err(), Some(Error::Protocol));
    }
}
