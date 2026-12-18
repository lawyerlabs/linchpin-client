//! Private staff identity pilot: durable storage, local bootstrap, browser
//! email-code and passkey sign-in, membership administration, revocable sessions
//! and queued sendmail delivery.

pub mod clock;
pub mod config;
pub mod error;
pub mod ids;
pub mod mail;
pub mod router;
pub mod store;
pub mod validate;
