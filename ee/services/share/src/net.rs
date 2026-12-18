//! Client addresses and the public rate limit (spec §6.9). The client address comes from
//! `X-Forwarded-For` only when the connection comes from a trusted proxy. The header is read from
//! the right: trusted proxies are skipped, and the first other address is the client. A caller
//! cannot forge the address that goes into the audit.

use axum::http::HeaderMap;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, PoisonError};

/// An address block: an address and a prefix length, such as `10.0.0.0/8` or `2001:db8::/32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

fn bits(ip: IpAddr) -> (u128, u8) {
    match ip.to_canonical() {
        IpAddr::V4(v4) => (u128::from(u32::from(v4)), 32),
        IpAddr::V6(v6) => (u128::from(v6), 128),
    }
}

fn masked(value: u128, width: u8, prefix: u8) -> u128 {
    if prefix == 0 { 0 } else { value >> (width - prefix) }
}

impl IpNet {
    /// Parses `ADDR` (a single address) or `ADDR/BITS`.
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, bits)) => (addr.parse::<IpAddr>().ok()?.to_canonical(), Some(bits.parse::<u8>().ok()?)),
            None => (text.parse::<IpAddr>().ok()?.to_canonical(), None),
        };
        let width = bits(addr).1;
        let prefix = prefix.unwrap_or(width);
        (prefix <= width).then_some(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let (net, width) = bits(self.addr);
        let (ip, ip_width) = bits(ip);
        width == ip_width && masked(net, width, self.prefix) == masked(ip, width, self.prefix)
    }
}

fn trusted(list: &[IpNet], ip: IpAddr) -> bool {
    list.iter().any(|net| net.contains(ip))
}

/// The client's address for a connection from `peer`.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, proxies: &[IpNet]) -> IpAddr {
    let peer = peer.to_canonical();
    if !trusted(proxies, peer) {
        return peer;
    }
    let mut values = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        match value.to_str() {
            Ok(text) => values.push(text),
            // A header we cannot read: trust nothing in it.
            Err(_) => return peer,
        }
    }
    let mut last = peer;
    for entry in values.iter().flat_map(|v| v.split(',')).rev() {
        match forwarded_addr(entry) {
            Some(ip) if trusted(proxies, ip) => last = ip.to_canonical(),
            Some(ip) => return ip.to_canonical(),
            // An entry that is not an address: stop at the last hop we trust.
            None => return last,
        }
    }
    last
}

/// One `X-Forwarded-For` entry: an address, an address with a port (`203.0.113.7:4711`,
/// `[2001:db8::1]:443`), or a bracketed IPv6 address.
fn forwarded_addr(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    entry
        .parse::<IpAddr>()
        .ok()
        .or_else(|| entry.parse::<SocketAddr>().ok().map(|s| s.ip()))
        .or_else(|| entry.strip_prefix('[')?.strip_suffix(']')?.parse::<IpAddr>().ok())
}

/// The rate-limit group of an address: the address for IPv4, its /64 for IPv6.
fn group(ip: IpAddr) -> u128 {
    prefix_key(ip, 32, 64)
}

/// The address block of an address: its /24 for IPv4, its /48 for IPv6. A block gets
/// [`BLOCK_FACTOR`] times the group limit, so one allocation of many addresses cannot fill the
/// group table and lock out everyone else.
fn block(ip: IpAddr) -> u128 {
    prefix_key(ip, 24, 48)
}

/// The first `v4` or `v6` bits of `ip`, tagged so IPv4 and IPv6 keys never collide.
fn prefix_key(ip: IpAddr, v4: u8, v6: u8) -> u128 {
    match ip.to_canonical() {
        IpAddr::V4(a) => masked(u128::from(u32::from(a)), 32, v4),
        IpAddr::V6(a) => masked(u128::from(a), 128, v6) | (1 << 127),
    }
}

/// How many times the group limit one address block may use in a minute.
const BLOCK_FACTOR: u32 = 16;

/// Groups and blocks tracked in one minute, each. When the group table is full, a new group is
/// judged by its block alone. When the block table is full, new blocks are refused until the
/// minute ends. Neither table can grow without end.
const MAX_GROUPS: usize = 65_536;

#[derive(Debug, Default)]
struct Window {
    minute: i64,
    groups: HashMap<u128, u32>,
    blocks: HashMap<u128, u32>,
}

/// A fixed one-minute window per address group and per address block.
#[derive(Debug, Default)]
pub struct RateLimiter {
    window: Mutex<Window>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts one request from `ip` at `now` (Unix seconds), against `per_minute` requests a
    /// minute for its group. `false` means refuse it. The caller passes the limit each time, so a
    /// changed limit applies at once.
    pub fn allow(&self, ip: IpAddr, now: i64, per_minute: u32) -> bool {
        let minute = now.div_euclid(60);
        let mut w = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if w.minute != minute {
            *w = Window { minute, ..Window::default() };
        }
        let (group, block) = (group(ip), block(ip));
        let block_limit = per_minute.saturating_mul(BLOCK_FACTOR);
        let group_count = w.groups.get(&group).copied().unwrap_or(0);
        let block_count = w.blocks.get(&block).copied();
        let refused = group_count >= per_minute || block_count.unwrap_or(0) >= block_limit || (block_count.is_none() && w.blocks.len() >= MAX_GROUPS);
        if refused {
            return false;
        }
        *w.blocks.entry(block).or_insert(0) += 1;
        if group_count > 0 || w.groups.len() < MAX_GROUPS {
            *w.groups.entry(group).or_insert(0) += 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::net::Ipv6Addr;

    fn xff(values: &[&'static str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn forwarded_for_is_read_from_the_right_and_only_from_trusted_proxies() -> Result<(), Box<dyn std::error::Error>> {
        let proxies = [IpNet::parse("10.0.0.0/8").ok_or("invalid IPv4 test proxy")?, IpNet::parse("2001:db8::1").ok_or("invalid IPv6 test proxy")?];
        let trusted_peer = "10.0.0.2".parse::<IpAddr>()?;
        let untrusted_peer = "192.0.2.5".parse::<IpAddr>()?;
        let client = "203.0.113.7".parse::<IpAddr>()?;
        let forged = xff(&["198.51.100.9, 203.0.113.7, 10.1.1.1"]);
        // From a trusted proxy: skip trusted hops, take the first other address.
        assert_eq!(client_ip(trusted_peer, &forged, &proxies), client);
        // Values spread over several headers read as one list.
        assert_eq!(client_ip(trusted_peer, &xff(&["198.51.100.9", "203.0.113.7"]), &proxies), client);
        // Not from a proxy: the header is ignored.
        assert_eq!(client_ip(untrusted_peer, &forged, &proxies), untrusted_peer);
        // Garbage stops at the last trusted hop.
        assert_eq!(client_ip(trusted_peer, &xff(&["203.0.113.7, junk, 10.0.0.9"]), &proxies), "10.0.0.9".parse::<IpAddr>()?);
        // An IPv4-mapped peer counts as its IPv4 address.
        assert_eq!(client_ip("::ffff:10.0.0.2".parse::<IpAddr>()?, &forged, &proxies), client);
        // Entries with a port, and bracketed IPv6, name the client too.
        assert_eq!(client_ip(trusted_peer, &xff(&["203.0.113.7:4711, 10.0.0.9:80"]), &proxies), client);
        assert_eq!(client_ip(trusted_peer, &xff(&["[2001:db8::7]:443"]), &proxies), "2001:db8::7".parse::<IpAddr>()?);
        assert_eq!(client_ip(trusted_peer, &xff(&["[2001:db8::7]"]), &proxies), "2001:db8::7".parse::<IpAddr>()?);
        assert!(IpNet::parse("10.0.0.0/33").is_none());
        assert!(IpNet::parse("not-an-ip").is_none());
        Ok(())
    }

    #[test]
    fn rate_limit_groups_ipv6_by_64_and_resets_each_minute() -> Result<(), std::net::AddrParseError> {
        let limiter = RateLimiter::new();
        assert!(limiter.allow("2001:db8:1:2::1".parse::<IpAddr>()?, 0, 2));
        assert!(limiter.allow("2001:db8:1:2::ffff".parse::<IpAddr>()?, 0, 2));
        assert!(!limiter.allow("2001:db8:1:2:abcd::1".parse::<IpAddr>()?, 59, 2));
        assert!(limiter.allow("2001:db8:1:3::1".parse::<IpAddr>()?, 59, 2));
        assert!(limiter.allow("2001:db8:1:2::1".parse::<IpAddr>()?, 60, 2));
        Ok(())
    }

    #[test]
    fn one_address_block_cannot_lock_out_other_clients() -> Result<(), std::net::AddrParseError> {
        let limiter = RateLimiter::new();
        // One IPv6 /48 sends from every one of its /64s.
        let allowed = (0..=u16::MAX).filter(|n| limiter.allow(Ipv6Addr::new(0x2001, 0xdb8, 1, *n, 0, 0, 0, 1).into(), 0, 1)).count();
        assert!(allowed < usize::from(u16::MAX), "the /48 is limited as a block");
        assert!(limiter.allow("2001:db8:2::1".parse::<IpAddr>()?, 0, 1), "another /48 is still served");
        assert!(limiter.allow("192.0.2.1".parse::<IpAddr>()?, 0, 1), "an IPv4 client is still served");

        // Many blocks fill the group table; a new client is then judged by its block alone.
        let limiter = RateLimiter::new();
        for b in 0..4096_u16 {
            for g in 0..16_u16 {
                assert!(limiter.allow(Ipv6Addr::new(0x2001, 0xdb8, b, g, 0, 0, 0, 1).into(), 0, 1));
            }
        }
        assert!(limiter.allow("2001:db9::1".parse::<IpAddr>()?, 0, 1), "a new block is served when the group table is full");
        Ok(())
    }
}
