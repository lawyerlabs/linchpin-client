//! Windows credential-store qualification harness (#341). Synthetic data only; no network.
//!
//! Usage (deployment example: `01234567-89ab-cdef-0123-456789abcdef`):
//!   diagnose | enrol <deployment> <accept|deny|unavailable|server-error> | stage-then-exit <deployment>
//!   | accept-then-exit <deployment> | digest <deployment> | read-usable
//!
//! Credential bytes are never printed; only SHA-256 hex digests of the decoded 32-byte credential.
//! See `deploy/firm/windows/qualify/README.md` for exit codes.

#[cfg(not(all(windows, feature = "windows-pilot")))]
fn main() -> std::process::ExitCode {
    eprintln!("requires Windows and --features windows-pilot");
    std::process::ExitCode::FAILURE
}

#[cfg(all(windows, feature = "windows-pilot"))]
fn main() -> std::process::ExitCode {
    harness::run()
}

#[cfg(all(windows, feature = "windows-pilot"))]
mod harness {
    use std::process::ExitCode;

    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use linchpin_firm_setup::enrolment::local_store::{LocalCredentialStore, ProtectedBackend as _, ProtectedTransaction as _};
    use linchpin_firm_setup::enrolment::windows_store::WindowsBackend;
    use linchpin_firm_setup::enrolment::{self, CredentialStore as _, Response, Transport, TransportError};
    use sha2::{Digest, Sha256};

    const USAGE: u8 = 2;
    const DIAGNOSE_PROBLEM: u8 = 3;
    const ENROL_ERROR: u8 = 4;
    const AFTER_STAGE: i32 = 5;
    const AFTER_ACCEPT: i32 = 6;
    const READ_ERROR: u8 = 7;
    const BAD_REQUEST: i32 = 8;

    #[derive(Clone, Copy)]
    enum Outcome {
        Accept,
        Deny,
        Unavailable,
        ServerError,
        /// Authority accepted; the process dies before the response is returned.
        AcceptThenExit,
    }

    /// Checks the request shape only and never prints the body.
    struct StubTransport {
        deployment: String,
        outcome: Outcome,
    }

    impl Transport for StubTransport {
        fn post_enrol(&self, body: &[u8], _max_response_bytes: usize) -> Result<Response, TransportError> {
            let needle = format!("\"deployment\":\"{}\"", self.deployment);
            if !String::from_utf8_lossy(body).contains(&needle) {
                eprintln!("stub: unexpected request shape");
                std::process::exit(BAD_REQUEST);
            }
            let status = match self.outcome {
                Outcome::Accept => 204,
                Outcome::Deny => 403,
                Outcome::Unavailable => return Err(TransportError),
                Outcome::ServerError => 503,
                Outcome::AcceptThenExit => std::process::exit(AFTER_ACCEPT),
            };
            Ok(Response { status, body: Vec::new() })
        }
    }

    /// SHA-256 hex of the decoded credential; `malformed` when the stored text is not a 32-byte credential.
    fn digest(encoded: &[u8]) -> String {
        match URL_SAFE_NO_PAD.decode(encoded) {
            Ok(bytes) if bytes.len() == 32 => hex(&Sha256::digest(&bytes)),
            _ => "malformed".to_owned(),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn show(label: &str, value: Option<String>) {
        println!("{label}: {}", value.as_deref().unwrap_or("none"));
    }

    pub fn run() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match args.as_slice() {
            // Prints the unclassified layout error (names and OS statuses only), to see what `diagnose` folds into a problem.
            ["chain"] => {
                use linchpin_windows_store::{Policy, Sid, open_trusted_chain};
                let outcome = Sid::current_user().map_err(|error| format!("{error}")).and_then(|user| {
                    let store = open_trusted_chain(&["ProgramData", "Linchpin", "CredentialStore"]).map_err(|error| format!("{error:?}"))?;
                    store.open_dir(&user.to_string(), &Policy::Leaf { user: user.clone() }).map(|_| ()).map_err(|error| format!("{error:?}"))
                });
                match outcome {
                    Ok(()) => println!("chain ok"),
                    Err(error) => println!("chain error: {error}"),
                }
                ExitCode::SUCCESS
            }
            ["diagnose"] => match WindowsBackend::diagnose() {
                Ok(()) => {
                    println!("ok");
                    ExitCode::SUCCESS
                }
                Err(problem) => {
                    println!("problem: {problem:?} remedy: {}", problem.remedy());
                    ExitCode::from(DIAGNOSE_PROBLEM)
                }
            },
            ["enrol", deployment, outcome] => {
                let outcome = match *outcome {
                    "accept" => Outcome::Accept,
                    "deny" => Outcome::Deny,
                    "unavailable" => Outcome::Unavailable,
                    "server-error" => Outcome::ServerError,
                    _ => return usage(),
                };
                let transport = StubTransport { deployment: (*deployment).to_owned(), outcome };
                match enrolment::enrol(deployment, &LocalCredentialStore, &transport) {
                    Ok(_) => {
                        println!("enrolled");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        println!("error: {error:?}");
                        ExitCode::from(ENROL_ERROR)
                    }
                }
            }
            ["stage-then-exit", deployment] => match LocalCredentialStore.load_or_stage(deployment) {
                Ok(credential) => {
                    println!("staged: {}", hex(&Sha256::digest(credential)));
                    std::process::exit(AFTER_STAGE)
                }
                Err(_) => {
                    println!("error");
                    ExitCode::from(ENROL_ERROR)
                }
            },
            ["accept-then-exit", deployment] => {
                let transport = StubTransport { deployment: (*deployment).to_owned(), outcome: Outcome::AcceptThenExit };
                // Exits inside the transport on success; only a pre-transport failure returns here.
                match enrolment::enrol(deployment, &LocalCredentialStore, &transport) {
                    Ok(_) => println!("enrolled"),
                    Err(error) => println!("error: {error:?}"),
                }
                ExitCode::from(ENROL_ERROR)
            }
            ["digest", deployment] => {
                let result = WindowsBackend::for_current_user().and_then(|backend| {
                    backend.transaction(|tx| {
                        let pending = tx.read_pending()?;
                        let usable = tx.read_usable()?;
                        Ok((pending, usable))
                    })
                });
                match result {
                    Ok((pending, usable)) => {
                        let prefix = format!("{deployment}\n");
                        show(
                            "pending",
                            pending.map(|record| match record.strip_prefix(prefix.as_bytes()) {
                                Some(encoded) => digest(encoded),
                                None => "malformed".to_owned(),
                            }),
                        );
                        show("usable", usable.map(|encoded| digest(&encoded)));
                        ExitCode::SUCCESS
                    }
                    Err(_) => {
                        println!("error");
                        ExitCode::from(READ_ERROR)
                    }
                }
            }
            ["read-usable"] => match WindowsBackend::for_current_user().and_then(|backend| backend.read_usable_verified()) {
                Ok(usable) => {
                    show("usable", usable.map(|encoded| digest(&encoded)));
                    ExitCode::SUCCESS
                }
                Err(_) => {
                    println!("error");
                    ExitCode::from(READ_ERROR)
                }
            },
            _ => usage(),
        }
    }

    fn usage() -> ExitCode {
        eprintln!(
            "usage: credential_store_qualify diagnose | enrol <deployment> <accept|deny|unavailable|server-error> \
             | stage-then-exit <deployment> | accept-then-exit <deployment> | digest <deployment> | read-usable"
        );
        ExitCode::from(USAGE)
    }
}
