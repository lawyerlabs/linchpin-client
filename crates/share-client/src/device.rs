//! The device (spec §7, §8.2): enrolment, status, forgetting the device, and an access token that
//! is fresh. A refresh runs under the credential file's cross-process lock and re-reads the file
//! first, so the app and the CLI never both spend the same refresh token.

use crate::credentials::{CredentialFile, Credentials};
use crate::error::{ClientError, Result};
use crate::server::ServerUrl;
use crate::transport::{Method, Transport};
use linchpin_share_workflow::keys::ShareId;
use linchpin_share_workflow::wire::{
    EnrolRequest, EnrolResponse, ErrorCode, RefreshRequest, RefreshResponse, Scheme, ShareList, Token, authorization, route,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Refresh the access token when it has less than this many seconds left.
const REFRESH_MARGIN: i64 = 60;

/// The current time in Unix seconds. Tests pass their own.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

fn system_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// What `status` reports. It never contains a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceStatus {
    NotEnrolled,
    Enrolled { server: String, device_id: String, access_expires_at: i64 },
}

impl DeviceStatus {
    fn of(creds: &Credentials) -> Self {
        Self::Enrolled { server: creds.server.clone(), device_id: creds.device_id.clone(), access_expires_at: creds.access_expires_at }
    }
}

/// The sender's side of the service, for one device.
pub struct Client {
    file: CredentialFile,
    now: Clock,
}

impl Client {
    pub fn new(file: CredentialFile) -> Self {
        Self::with_clock(file, Arc::new(system_now))
    }

    pub fn with_clock(file: CredentialFile, now: Clock) -> Self {
        Self { file, now }
    }

    /// Enrols this device with a single-use code from the firm's admin. Refuses if the device is
    /// already enrolled: forget it first.
    pub fn enrol(&self, server: &str, code: &str, device_name: &str) -> Result<DeviceStatus> {
        let server = ServerUrl::parse(server)?;
        let request = EnrolRequest { code: code.to_owned(), device_name: device_name.to_owned() };
        request.validate()?;
        let _lock = self.file.lock()?;
        if self.file.load()?.is_some() {
            return Err(ClientError::AlreadyEnrolled);
        }
        let reply: EnrolResponse = Transport::new(server.clone()).json(Method::Post, route::ENROL, None, Some(&request), &[201])?;
        reply.validate().map_err(|_| ClientError::Protocol)?;
        let creds = Credentials {
            server: server.as_str().to_owned(),
            device_id: reply.device_id.clone(),
            access_token: reply.access_token.clone(),
            refresh_token: reply.refresh_token.clone(),
            access_expires_at: reply.access_expires_at.unix(),
        };
        self.file.save(&creds)?;
        Ok(DeviceStatus::of(&creds))
    }

    /// The device's state from the credential file. It makes no network call.
    pub fn status(&self) -> Result<DeviceStatus> {
        Ok(self.file.load()?.as_ref().map_or(DeviceStatus::NotEnrolled, DeviceStatus::of))
    }

    /// Deletes this device's credentials. The device stays registered at the service until the
    /// admin revokes it; without its tokens nobody can use it.
    pub fn forget_device(&self) -> Result<()> {
        let _lock = self.file.lock()?;
        self.file.remove()
    }

    /// Refreshes the access token if it is about to expire, and reports the device.
    pub fn ensure_fresh(&self) -> Result<DeviceStatus> {
        Ok(DeviceStatus::of(&self.fresh(None)?))
    }

    /// The sender's shares, newest first.
    pub fn list(&self) -> Result<ShareList> {
        let list: ShareList = self.authorized(|transport, auth| transport.json(Method::Get, route::SHARES, Some(auth), None::<&()>, &[200]))?;
        list.validate().map_err(|_| ClientError::Protocol)?;
        Ok(list)
    }

    /// Deletes one of the sender's shares and its ciphertext. The ID can never be used again.
    pub fn delete(&self, share_id: &str) -> Result<()> {
        let id = ShareId::parse(share_id)?;
        self.authorized(|transport, auth| transport.empty(Method::Delete, &route::share(&id), Some(auth), None::<&()>))
    }

    /// Runs `call` with a fresh access token. If the service says `unauthorized` (another
    /// process refreshed first, or the clock was off), it gets a fresh token once and retries.
    pub(crate) fn authorized<T>(&self, call: impl Fn(&Transport, &str) -> Result<T>) -> Result<T> {
        let creds = self.fresh(None)?;
        let transport = Transport::new(ServerUrl::parse(&creds.server).map_err(|_| ClientError::CorruptCredentials)?);
        match call(&transport, &bearer(&creds)?) {
            Err(ClientError::Service { code: ErrorCode::Unauthorized, .. }) => {
                let creds = self.fresh(Some(&creds.access_token))?;
                call(&transport, &bearer(&creds)?)
            }
            other => other,
        }
    }

    /// Credentials with a usable access token. Under the lock, re-reads the file: if another
    /// process already replaced the token (`stale`), or the token has time left, no refresh.
    fn fresh(&self, stale: Option<&str>) -> Result<Credentials> {
        let _lock = self.file.lock()?;
        let creds = self.file.load()?.ok_or(ClientError::NotEnrolled)?;
        let usable = match stale {
            Some(stale) => creds.access_token != stale,
            None => creds.access_expires_at - (self.now)() > REFRESH_MARGIN,
        };
        if usable {
            return Ok(creds);
        }
        let server = ServerUrl::parse(&creds.server).map_err(|_| ClientError::CorruptCredentials)?;
        let request = RefreshRequest { refresh_token: creds.refresh_token.clone() };
        let reply: RefreshResponse = Transport::new(server).json(Method::Post, route::REFRESH, None, Some(&request), &[200])?;
        reply.validate().map_err(|_| ClientError::Protocol)?;
        let renewed = Credentials {
            server: creds.server.clone(),
            device_id: creds.device_id.clone(),
            access_token: reply.access_token.clone(),
            refresh_token: reply.refresh_token.clone(),
            access_expires_at: reply.access_expires_at.unix(),
        };
        self.file.save(&renewed)?;
        Ok(renewed)
    }
}

fn bearer(creds: &Credentials) -> Result<String> {
    let token = Token::parse(&creds.access_token).map_err(|_| ClientError::CorruptCredentials)?;
    Ok(authorization(Scheme::Bearer, &token))
}
