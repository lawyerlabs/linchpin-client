//! The automation roots (AGENTS.md rule 18) and the one file Capture opens inside them.

use rusqlite::{Connection, OpenFlags};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: CAPTURE_DB=FILE capture-mcp --automation-read-root DIR --automation-write-root DIR";

/// Both roots, canonical. The tools write nothing, so the write root is only checked.
#[derive(Debug)]
pub struct Roots {
    read: PathBuf,
}

impl Roots {
    /// Both options are required, once each, and must name existing folders.
    pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let (mut read, mut write) = (None, None);
        let mut args = args.into_iter();
        while let Some(option) = args.next() {
            let slot = match option.to_str() {
                Some("--automation-read-root") => &mut read,
                Some("--automation-write-root") => &mut write,
                _ => return Err(format!("unknown argument\n{USAGE}")),
            };
            let value = args.next().ok_or_else(|| format!("an automation root has no folder\n{USAGE}"))?;
            if slot.replace(PathBuf::from(value)).is_some() {
                return Err(format!("an automation root is given twice\n{USAGE}"));
            }
        }
        let (Some(read), Some(write)) = (read, write) else {
            return Err(format!("both automation roots are required\n{USAGE}"));
        };
        canonical_dir(&write, "--automation-write-root")?;
        Ok(Self { read: canonical_dir(&read, "--automation-read-root")? })
    }

    /// Open the database read-only, only if it really is inside the read root. It is never created.
    /// SQLite refuses a symlink anywhere in the checked path, so replacing part of the path with
    /// one after the check cannot redirect the open.
    pub fn open_database(&self, path: &Path) -> Result<Connection, String> {
        let path = path.canonicalize().map_err(|_| "the Capture database does not exist or cannot be read".to_string())?;
        if !path.starts_with(&self.read) {
            return Err("the Capture database is outside --automation-read-root".into());
        }
        let open = || {
            let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
            connection.execute_batch("PRAGMA query_only = ON")?;
            Ok::<_, rusqlite::Error>(connection)
        };
        open().map_err(|_| "the Capture database could not be opened read-only".into())
    }
}

fn canonical_dir(path: &Path, option: &str) -> Result<PathBuf, String> {
    path.canonicalize().ok().filter(|path| path.is_dir()).ok_or_else(|| format!("{option}: not a readable folder"))
}
