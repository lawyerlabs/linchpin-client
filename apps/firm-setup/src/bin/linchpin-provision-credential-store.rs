//! Administrator command that provisions the Windows firm credential store for one account.
//!
//! Usage: `linchpin-provision-credential-store --account <DOMAIN\user | S-1-...>`
//! See `linchpin/contracts/firm-apps/windows-credential-store.md`. Exit codes: 0 success, 1 error, 2 usage.

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("The credential store provisioner runs on Windows.");
    std::process::ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(flag), Some(account), None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    if flag != "--account" {
        return usage();
    }
    match provision(&account) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Provisioning failed: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn usage() -> std::process::ExitCode {
    eprintln!("Usage: linchpin-provision-credential-store --account <DOMAIN\\user | S-1-...>");
    std::process::ExitCode::from(2)
}

#[cfg(windows)]
fn provision(account: &str) -> Result<(), String> {
    use linchpin_firm_setup::enrolment::{anchor::anchor_text, windows_store::anchor_name};
    use linchpin_windows_store::{DirError, Policy, Sid, VerifiedDir, open_trusted_chain};
    use std::io::Write as _;

    let user = if account.starts_with("S-1-") { Sid::parse(account) } else { Sid::lookup_account(account) }
        .map_err(|error| format!("the account could not be resolved: {error}"))?;
    // A name was already required to be a user; a raw SID must be one too, not a group or a SID nobody holds.
    user.require_user().map_err(|error| format!("the account is not usable: {error}"))?;
    println!("Resolved account to {user}.");

    // An existing directory must already satisfy the ancestor policy; a squatted one is never repaired.
    let open_or_create = |parent: &VerifiedDir, name: &str| -> Result<VerifiedDir, String> {
        match parent.create_dir_protected(name, &Policy::Ancestor) {
            Ok(dir) => {
                println!("Created {name}.");
                Ok(dir)
            }
            Err(DirError::AlreadyExists { .. }) => {
                let dir = parent.open_dir(name, &Policy::Ancestor).map_err(|error| format!("{name} exists but is not safe: {error}"))?;
                println!("Verified existing {name}.");
                Ok(dir)
            }
            Err(error) => Err(format!("{name} could not be created: {error}")),
        }
    };

    let program_data = open_trusted_chain(&["ProgramData"]).map_err(|error| format!("ProgramData is not trusted: {error}"))?;
    println!("Verified ProgramData.");
    let linchpin = open_or_create(&program_data, "Linchpin")?;
    let store = open_or_create(&linchpin, "CredentialStore")?;

    let leaf = match store.create_dir_protected(&user.to_string(), &Policy::Leaf { user: user.clone() }) {
        Ok(leaf) => leaf,
        Err(DirError::AlreadyExists { .. }) => {
            return Err(format!(
                "a store for {user} already exists; nothing was changed. If an earlier run was interrupted before it \
                 wrote the anchor, or the store is to be replaced, follow the IT recovery procedure in \
                 linchpin/contracts/firm-apps/windows-credential-store.md; this command never repairs or overwrites it"
            ));
        }
        Err(error) => return Err(format!("the store directory could not be created: {error}")),
    };
    println!("Created the store directory for {user}.");

    let identity = leaf.identity().map_err(|error| format!("the store identity could not be read: {error}"))?;
    let mut anchor =
        store.create_file_admin_readable(&anchor_name(&user), &user).map_err(|error| format!("the anchor could not be created: {error}"))?;
    anchor
        .write_all(anchor_text(identity.volume_serial, identity.file_id).as_bytes())
        .and_then(|()| anchor.sync_all())
        .map_err(|error| format!("the anchor could not be written: {error}"))?;
    // Make the new entries durable before reporting success: the anchor and leaf entries, then their parents.
    drop(anchor);
    for (name, dir) in [("the store directory", &leaf), ("CredentialStore", &store), ("Linchpin", &linchpin), ("ProgramData", &program_data)] {
        dir.sync().map_err(|error| format!("{name} could not be flushed, so the result is uncertain: {error}"))?;
    }
    println!("Wrote the anchor.");
    println!("Provisioned the credential store for {user}.");
    Ok(())
}
