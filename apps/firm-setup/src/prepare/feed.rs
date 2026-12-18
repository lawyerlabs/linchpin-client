//! Fresh, authenticated access to the v2 release envelope. No origin or credential store is supplied.

use std::io::Read;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

use crate::{
    enrolment::{https::trusted_https, valid_deployment},
    release::MAX_ENVELOPE_BYTES,
};

/// A feed already bound to a deployment and its protected credential capability.
pub trait ReleaseFeed {
    fn fetch_current(&self) -> Result<Vec<u8>, FeedError>;
}

/// Secret-free failure classes; response content and underlying errors are never exposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedError {
    InvalidOrigin,
    InvalidDeployment,
    CredentialUnavailable,
    Denied,
    Unavailable,
    InvalidResponse,
}

/// Secret-free credential retrieval failure.
#[derive(Debug, Clone, Copy)]
pub struct CredentialError;

/// Capability for reading the enrolled credential from protected storage.
/// Implementations must bind it to the requested deployment and fail closed when
/// unavailable, unprotected, missing, ambiguous, or not enrolled. This trait
/// does not itself provide a protected storage implementation.
pub trait CredentialSource {
    fn load(&self, deployment: &str) -> Result<[u8; 32], CredentialError>;
}

/// A fixed HTTPS origin and deployment; the caller is responsible for trusting the origin.
pub struct HttpsReleaseFeed<C> {
    endpoint: ureq::http::Uri,
    agent: ureq::Agent,
    deployment: String,
    credential: C,
}

impl<C: CredentialSource> HttpsReleaseFeed<C> {
    pub fn new(origin: &str, deployment: &str, credential: C) -> Result<Self, FeedError> {
        if !valid_deployment(deployment) {
            return Err(FeedError::InvalidDeployment);
        }
        let (endpoint, agent) = trusted_https(origin, "/v2/firm/release").map_err(|_| FeedError::InvalidOrigin)?;
        Ok(Self { endpoint, agent, deployment: deployment.to_owned(), credential })
    }
}

impl<C: CredentialSource> ReleaseFeed for HttpsReleaseFeed<C> {
    fn fetch_current(&self) -> Result<Vec<u8>, FeedError> {
        let credential = Zeroizing::new(self.credential.load(&self.deployment).map_err(|_| FeedError::CredentialUnavailable)?);
        let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
        let authorization = Zeroizing::new(format!("Bearer {}", encoded.as_str()));
        let mut response = self
            .agent
            .get(self.endpoint.clone())
            .header("X-Linchpin-Deployment", &self.deployment)
            .header("Authorization", authorization.as_str())
            .header("Cache-Control", "no-store")
            .call()
            .map_err(|_| FeedError::Unavailable)?;
        classify_status(response.status().as_u16())?;
        read_bounded(response.body_mut().as_reader(), MAX_ENVELOPE_BYTES)
    }
}

fn classify_status(status: u16) -> Result<(), FeedError> {
    match status {
        200 => Ok(()),
        401 | 403 => Err(FeedError::Denied),
        429 | 500..=599 => Err(FeedError::Unavailable),
        _ => Err(FeedError::InvalidResponse),
    }
}

fn read_bounded(reader: impl Read, limit: usize) -> Result<Vec<u8>, FeedError> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|_| FeedError::Unavailable)?;
    if bytes.len() > limit {
        return Err(FeedError::InvalidResponse);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
