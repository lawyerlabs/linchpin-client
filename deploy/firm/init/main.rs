//! Offline synthetic layout preflight; not an installer.
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    NotReady,
}

/// The caller must exclusively control the root and its ancestors throughout the
/// operation. This portable prototype does not protect against concurrent renames.
pub fn preflight(root: &Path) -> Result<Outcome, &'static str> {
    let spelling = root.to_str().ok_or("invalid root")?;
    if !root.is_absolute()
        || spelling == "/"
        || spelling.split('/').skip(1).any(|part| part.is_empty() || part == "." || part == "..")
        || root.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("invalid root");
    }
    let mut current = PathBuf::new();
    for component in root.components() {
        current.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&current).map_err(|_| "root unavailable")?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("root is not a real directory");
        }
    }
    for name in ["auth", "share", "linchpin-web", "tailscale-staff", "tailscale-recipient", "share/blobs"] {
        let path = root.join(name);
        match fs::create_dir(&path) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err("cannot create layout"),
        }
        let metadata = fs::symlink_metadata(&path).map_err(|_| "layout unavailable")?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("layout is not a real directory");
        }
        // Never overwrite an existing file, including a probe left by interruption.
        let probe = path.join(format!(".firm-init-probe-{}", std::process::id()));
        let file = OpenOptions::new().write(true).create_new(true).open(&probe).map_err(|_| "writability not established")?;
        drop(file);
        fs::remove_file(probe).map_err(|_| "probe cleanup failed")?;
    }
    Ok(Outcome::NotReady)
}

#[cfg(not(test))]
fn main() {
    let mut args = std::env::args_os();
    let _ = args.next();
    let root = match (args.next(), args.next(), args.next()) {
        (Some(flag), Some(root), None) if flag == "--synthetic-root" => root,
        _ => {
            eprintln!("usage: firm-init --synthetic-root EXISTING_ABSOLUTE_DIRECTORY");
            std::process::exit(2);
        }
    };
    match preflight(Path::new(&root)) {
        Ok(Outcome::NotReady) => {
            println!("NOT_READY: synthetic layout checked; configuration, identities and deployment are not provisioned");
            std::process::exit(3);
        }
        Err(reason) => {
            eprintln!("NOT_READY: {reason}");
            std::process::exit(2);
        }
    }
}
