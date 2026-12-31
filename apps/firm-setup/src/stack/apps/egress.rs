//! The optional Assistant relay accepts TLS from the Assistant bridge address only.
use std::{
    fs,
    io::{ErrorKind, Read},
    net::Ipv4Addr,
    path::Path,
};

use serde::Deserialize;

use super::{Error, Host, PackageId, open_file, place};

pub(super) const RELAY_PLACE: u32 = 6;
pub(super) const SETTINGS: &str = "assistant-egress.json";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Egress {
    openrouter: Option<Ipv4Addr>,
    custom: Option<Endpoint>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Endpoint {
    host: String,
    ipv4: Ipv4Addr,
}

impl Egress {
    pub(super) fn read(directory: &Path) -> Result<Self, Error> {
        let path = directory.join(SETTINGS);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(Error::Storage),
            Ok(_) => {}
        }
        let invalid = || Error::Package("assistant-egress.json contains an invalid provider hostname or address");
        let mut raw = Vec::new();
        open_file(&path)?.take(2049).read_to_end(&mut raw).map_err(|_| Error::Storage)?;
        if raw.len() > 2048 {
            return Err(invalid());
        }
        let settings: Self = serde_json::from_slice(&raw).map_err(|_| invalid())?;
        if settings.openrouter.is_some_and(|ip| !public(ip))
            || settings.custom.as_ref().is_some_and(|entry| {
                !hostname(&entry.host)
                    || entry.host == "openrouter.ai"
                    || !(public(entry.ipv4) || entry.host.ends_with(".ts.net") && tailscale(entry.ipv4))
            })
        {
            return Err(invalid());
        }
        Ok(settings)
    }

    fn endpoints(&self) -> impl Iterator<Item = (&str, Ipv4Addr)> {
        self.openrouter.into_iter().map(|ip| ("openrouter.ai", ip)).chain(self.custom.iter().map(|custom| (custom.host.as_str(), custom.ipv4)))
    }

    pub(super) fn enabled(&self) -> bool {
        self.openrouter.is_some() || self.custom.is_some()
    }

    pub(super) fn hosts(&self, host: &Host) -> String {
        let mut text = String::from("127.0.0.1 localhost\n::1 localhost\n");
        for (name, _) in self.endpoints() {
            text.push_str(&format!("{} {name}\n", host.address(RELAY_PLACE)));
        }
        text
    }

    pub(super) fn nginx(&self, host: &Host) -> String {
        let relay = host.address(RELAY_PLACE);
        let caller = host.address(place(PackageId::Assistant));
        let upstreams: String = self.endpoints().map(|(name, ip)| format!("        {name} {ip}:443;\n")).collect();
        // An empty upstream closes the stream. Rejects produce no connection or request logs.
        format!(
            "pid /tmp/nginx.pid;\nerror_log stderr emerg;\nevents {{}}\nstream {{\n    map $ssl_preread_server_name $upstream {{\n        default \"\";\n{upstreams}    }}\n    server {{\n        listen {relay}:443;\n        allow {caller};\n        deny all;\n        ssl_preread on;\n        preread_timeout 5s;\n        proxy_connect_timeout 5s;\n        proxy_pass $upstream;\n    }}\n}}\n"
        )
    }
}

fn hostname(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.rsplit('.').next().is_some_and(|label| label.bytes().any(|byte| byte.is_ascii_lowercase()))
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

fn tailscale(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [100, 64..=127, _, _])
}

fn public(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, _, _, _]
            | [169, 254, _, _]
            | [172, 16..=31, _, _]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, _, _]
            | [198, 18 | 19, _, _]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    ) && !tailscale(ip)
}
