//! External Plugins: connection to the plugin service's loopback listener.
//!
//! The session exchange and the forwarder are Share's. Only the audiences and the
//! reply bound differ. Delegated tokens and keys never reach the browser.

use linchpin_auth_client::{Result as AuthResult, Secret, Server, Trust, session_bridge::SessionBridge};

pub use crate::share::{ShareExchange as PluginExchange, ShareForward as PluginForward, Upstream};

pub use linchpin_auth_client::admission::PLUGINS_STAFF_AUDIENCE as STAFF_AUDIENCE;
pub const AUDIENCE: &str = "linchpin:plugins:management";
/// Largest plugin-service reply. The inventory lists every uploaded digest.
pub const MAX_REPLY: u64 = 256 * 1024;

pub fn bridge(server: Server, credential: Secret, audience: &str, installation: &str, trust: &Trust) -> AuthResult<SessionBridge> {
    SessionBridge::new(server, trust, credential, audience, installation)
}

/// Validates `plugins.origin`: `http://` plus a literal loopback IP and port, root path only.
pub fn check_origin(origin: &str) -> Result<(), &'static str> {
    if crate::share::is_loopback_origin(origin) { Ok(()) } else { Err("plugins.origin must be an http:// loopback IP address and port") }
}
