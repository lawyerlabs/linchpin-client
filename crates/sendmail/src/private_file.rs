//! Fail-closed read of a secret file: the bytes are returned only when the
//! file they come from is private to the calling user.

use std::io;
use std::path::Path;

use zeroize::Zeroizing;

/// Largest secret file read.
const MAX_BYTES: u64 = 64 * 1024;

fn refused(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, why)
}

/// Reads `path`. It must be a regular file with one link, owned by this user
/// or root, with no group or other access. A symbolic link is refused. The
/// checks and the read use one handle.
#[cfg(unix)]
pub fn read_private(path: &Path) -> io::Result<Zeroizing<Vec<u8>>> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    use rustix::fs::OFlags;

    // Without NONBLOCK, opening a FIFO would wait for a writer.
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed();
    let file = std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path)?;
    let meta = file.metadata()?;
    let owner = meta.uid();
    if !meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o077 != 0 || (owner != 0 && owner != rustix::process::geteuid().as_raw()) {
        return Err(refused("the file is not private to this user"));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(usize::try_from(meta.len().min(MAX_BYTES)).unwrap_or_default() + 1));
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(refused("the file is too large"));
    }
    Ok(bytes)
}

/// Reads `path`. It must not be a link, must be owned by this user, and must
/// give access to no other account than SYSTEM. The access list and the bytes
/// come from one handle.
#[cfg(windows)]
pub fn read_private(path: &Path) -> io::Result<Zeroizing<Vec<u8>>> {
    use craft_platform::owner_only;

    if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(refused("the file is a link"));
    }
    let (sddl, bytes) = owner_only::read_with_sddl(path, MAX_BYTES)?;
    let bytes = Zeroizing::new(bytes);
    if owner_only::foreign_access(&sddl, &owner_only::current_user_sid()?).is_some() {
        return Err(refused("the file is not private to this user"));
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err(refused("the file is too large"));
    }
    Ok(bytes)
}

/// Other systems have no ownership check, so nothing is read.
#[cfg(not(any(unix, windows)))]
pub fn read_private(_path: &Path) -> io::Result<Zeroizing<Vec<u8>>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "private file reads are unavailable on this platform"))
}
