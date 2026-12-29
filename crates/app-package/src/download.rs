//! The download of an app from the licensing service. Only a firm with an active licence gets a pass.
//! The service sends the signed packages with it, so each archive is checked against a signature.

use crate::{Archive, KEYS, Key, MAX_ENVELOPE_BYTES, Package, PackageId, hex, verify_with};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek as _, SeekFrom, Write as _},
    path::Path,
    time::Duration,
};

/// An interrupted download continues this many times.
const TRIES: u32 = 5;
/// The service closes a download after one hour.
const TRANSFER: Duration = Duration::from_secs(3600);

/// The connection of this installation to the licensing service.
pub struct Licence<'a> {
    pub origin: &'a str,
    pub deployment: &'a str,
    /// The enrolment credential, as base64url.
    pub credential: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The licence is absent or has ended, or the service does not know the installation.
    Licence,
    /// The service has no active package of this app.
    Absent,
    RateLimited,
    /// The service did not answer correctly, or the connection stopped.
    Unavailable,
    /// The answer has a package or an archive that is not correct.
    Package,
    /// The download folder could not be written.
    Storage,
}

/// What the firm can download now: the packages that the app requires, then the app.
pub struct Offer {
    pub packages: Vec<(String, Package)>,
    pass: String,
}

impl Offer {
    pub fn app(&self) -> Option<&Package> {
        self.packages.last().map(|(_, package)| package)
    }

    pub fn bytes(&self) -> u64 {
        self.packages.iter().map(|(_, package)| package.service.archive.bytes).sum()
    }
}

/// The HTTP client for the licensing service. It trusts the certificate authorities of this computer, and
/// follows no redirect, because a request has the enrolment credential or a pass.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(30)))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// Ask for an app. This changes nothing.
pub fn offer(agent: &ureq::Agent, licence: &Licence<'_>, app: PackageId) -> Result<Offer, Refused> {
    offer_with(agent, licence, app, KEYS)
}

pub fn offer_with(agent: &ureq::Agent, licence: &Licence<'_>, app: PackageId, keys: &[Key]) -> Result<Offer, Refused> {
    #[derive(Deserialize)]
    struct Answer {
        packages: Vec<String>,
        pass: String,
    }
    let body = serde_json::json!({"deployment": licence.deployment, "credential": licence.credential}).to_string();
    let url = format!("{}/v1/apps/{}/download", licence.origin, app.name());
    let mut answer = agent
        .post(&url)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|_| Refused::Unavailable)?;
    status(answer.status().as_u16(), 200)?;
    // JSON can write one byte of an envelope as six.
    let limit = (PackageId::ALL.len() * MAX_ENVELOPE_BYTES * 6) as u64;
    let raw = answer.body_mut().with_config().limit(limit).read_to_vec().map_err(|_| Refused::Unavailable)?;
    let answer: Answer = serde_json::from_slice(&raw).map_err(|_| Refused::Unavailable)?;
    let packages = answer
        .packages
        .into_iter()
        .map(|envelope| verify_with(envelope.as_bytes(), keys).map(|package| (envelope, package)).map_err(|_| Refused::Package))
        .collect::<Result<Vec<_>, _>>()?;
    // Each package comes after the ones that it requires, and the app is last.
    let complete = packages.iter().enumerate().all(|(index, (_, package))| {
        package.requires.iter().all(|(id, lowest)| packages[..index].iter().any(|(_, other)| other.id == *id && other.revision >= *lowest))
    });
    if !complete || packages.last().is_none_or(|(_, package)| package.id != app) || !answer.pass.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Refused::Package);
    }
    Ok(Offer { packages, pass: answer.pass })
}

/// Download the archives into a folder, then write the package files. `linchpin-stack` checks all of
/// them again. `progress` gets the bytes that are in the folder.
pub fn fetch(agent: &ureq::Agent, origin: &str, offer: &Offer, folder: &Path, mut progress: impl FnMut(u64)) -> Result<(), Refused> {
    // Old packages would use the disk for no purpose.
    let wanted: Vec<_> = offer.packages.iter().map(|(_, package)| format!("{}.tar", package.service.archive.sha256)).collect();
    for entry in fs::read_dir(folder).map_err(|_| Refused::Storage)? {
        let entry = entry.map_err(|_| Refused::Storage)?;
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|name| name.ends_with(".tar") || name.ends_with(".part"));
        if ours && !wanted.iter().any(|wanted| name == wanted.as_str() || name == format!("{wanted}.part").as_str()) {
            fs::remove_file(entry.path()).map_err(|_| Refused::Storage)?;
        }
    }
    let mut done = 0;
    for (_, package) in &offer.packages {
        let archive = &package.service.archive;
        let target = folder.join(format!("{}.tar", archive.sha256));
        // An earlier download can be complete.
        if !is_archive(&target, archive) {
            let part = folder.join(format!("{}.tar.part", archive.sha256));
            transfer(agent, origin, &offer.pass, archive, &part, &mut |bytes| progress(done + bytes))?;
            if !is_archive(&part, archive) {
                let _ = fs::remove_file(&part);
                return Err(Refused::Package);
            }
            fs::rename(&part, &target).map_err(|_| Refused::Storage)?;
        }
        done += archive.bytes;
        progress(done);
    }
    for (envelope, package) in &offer.packages {
        write(folder, &format!("{}.json", package.id.name()), envelope.as_bytes()).map_err(|_| Refused::Storage)?;
    }
    Ok(())
}

/// Replace a file in one operation, so that no reader sees a part of it.
pub fn write(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let pending = folder.join(format!("{name}.new"));
    let mut file = File::create(&pending)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(pending, folder.join(name))
}

fn transfer(agent: &ureq::Agent, origin: &str, pass: &str, archive: &Archive, part: &Path, progress: &mut dyn FnMut(u64)) -> Result<(), Refused> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(part).map_err(|_| Refused::Storage)?;
    let mut at = file.seek(SeekFrom::End(0)).map_err(|_| Refused::Storage)?;
    if at > archive.bytes {
        file.set_len(0).map_err(|_| Refused::Storage)?;
        at = file.seek(SeekFrom::Start(0)).map_err(|_| Refused::Storage)?;
    }
    let url = format!("{origin}/v1/apps/archive/{}", archive.sha256);
    for attempt in 0.. {
        if at == archive.bytes {
            return file.sync_all().map_err(|_| Refused::Storage);
        }
        if attempt == TRIES {
            break;
        }
        let request = agent
            .get(&url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(TRANSFER))
            .build()
            .header("Authorization", format!("Bearer {pass}"))
            .header("Range", format!("bytes={at}-"));
        let Ok(mut answer) = request.call() else { continue };
        status(answer.status().as_u16(), 206)?;
        let mut body = answer.body_mut().as_reader().take(archive.bytes - at);
        let mut bytes = vec![0; 256 * 1024];
        while let Ok(count) = body.read(&mut bytes) {
            if count == 0 {
                break;
            }
            file.write_all(&bytes[..count]).map_err(|_| Refused::Storage)?;
            at += count as u64;
            progress(at);
        }
    }
    Err(Refused::Unavailable)
}

fn status(found: u16, good: u16) -> Result<(), Refused> {
    match found {
        _ if found == good => Ok(()),
        403 => Err(Refused::Licence),
        404 => Err(Refused::Absent),
        429 => Err(Refused::RateLimited),
        _ => Err(Refused::Unavailable),
    }
}

fn is_archive(path: &Path, archive: &Archive) -> bool {
    let hash = || -> io::Result<String> {
        let (mut file, mut hash, mut bytes) = (File::open(path)?, Sha256::new(), vec![0; 1024 * 1024]);
        if file.metadata()?.len() != archive.bytes {
            return Ok(String::new());
        }
        loop {
            match file.read(&mut bytes)? {
                0 => return Ok(hex(&hash.finalize())),
                count => hash.update(&bytes[..count]),
            }
        }
    };
    hash().is_ok_and(|hash| hash == archive.sha256)
}
