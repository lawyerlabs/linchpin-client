use linchpin_admin::{Availability, Command, Fixture, ServiceAvailability, add_signing::AddSigning, ui::AdminApp};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    let fixture = if args.peek().map(String::as_str) == Some("--fixture") {
        args.next();
        let Some(fixture) = args.next().as_deref().and_then(Fixture::parse) else {
            return usage();
        };
        Some(fixture)
    } else {
        None
    };

    match (args.next().as_deref(), args.next()) {
        (None, None) => {
            let mut options = eframe::NativeOptions::default();
            options.viewport = options.viewport.with_icon(egui::IconData {
                rgba: include_bytes!("../../../assets/linchpin-icon.rgba").to_vec(),
                width: 128,
                height: 128,
            });
            let result = eframe::run_native(
                "Linchpin Admin",
                options,
                Box::new(move |cc| {
                    let mut app = AdminApp::install(&cc.egui_ctx, fixture)?;
                    if fixture.is_none() {
                        app.require_workspace_sign_in(&cc.egui_ctx, plan_connection());
                    }
                    app.enable_layout_preferences(&cc.egui_ctx);
                    Ok(Box::new(app))
                }),
            );
            if let Err(error) = result {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        (Some("service-availability"), retry) if retry.as_deref().is_none_or(|value| value == "--retry") && args.next().is_none() => {
            let mut task = ServiceAvailability::new(fixture);
            if fixture.is_some() {
                println!("Synthetic fixture. No firm services contacted.");
            }
            task.dispatch(Command::Refresh);
            task.finish();
            println!("{}", task.state().label());
            if retry.is_some() && task.dispatch(Command::Retry) {
                task.finish();
                println!("Retry: {}", task.state().label());
            }
            match task.state() {
                Availability::Empty | Availability::FixtureReachable => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            }
        }
        (Some("plan-usage"), operation) => {
            if fixture.is_none() {
                match plan_connection() {
                    Ok(Some(connection)) => {
                        return live_plan(connection, operation.as_deref(), args.next().as_deref(), args.next().is_none());
                    }
                    Ok(None) => {}
                    Err(message) => {
                        eprintln!("{message}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            if fixture == Some(Fixture::PartialBundle) && operation.as_deref().is_none_or(|value| value == "--retry") && args.next().is_none() {
                return partial_bundle_usage(operation.is_some());
            }
            if operation.as_deref().is_none_or(|value| value == "--retry") && args.next().is_none() {
                plan_usage(fixture, operation.is_some())
            } else {
                usage()
            }
        }
        (Some("add-signing"), retry) if retry.as_deref().is_none_or(|value| value == "--retry") && args.next().is_none() => {
            if fixture.is_none() {
                eprintln!("Add signing checks are unavailable without an explicit fixture.");
                return ExitCode::FAILURE;
            }
            println!("Synthetic fixture. No firm services contacted.");
            let mut task = AddSigning::default();
            for _ in 0..2 {
                task.advance();
                println!("{}", task.status());
            }
            for detail in AddSigning::REVIEW_DETAILS {
                println!("{detail}");
            }
            task.advance();
            println!("{}", task.status());
            if retry.is_some() {
                task.advance();
                println!("{}", task.status());
            }
            println!("Signing completion: Unverified");
            println!("Recovery: Unverified");
            if task == AddSigning::InvitationCaptured { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        (Some("staff-management"), rest) => match rest.as_deref() {
            None if args.next().is_none() => staff_management(None),
            Some("--server") => match args.next() {
                Some(url) if args.next().is_none() => staff_management(Some(url)),
                _ => usage(),
            },
            _ => usage(),
        },
        (Some("share-management"), operation) if fixture.is_none() => share_management(operation.as_deref(), args.collect()),
        _ => usage(),
    }
}

fn share_management(operation: Option<&str>, args: Vec<String>) -> ExitCode {
    use linchpin_admin::share_management::{Connection, Failure};
    let Some(path) = std::env::var_os("LINCHPIN_ADMIN_SHARE_CONFIG") else {
        eprintln!("Share sender management is unavailable until configured.");
        return ExitCode::FAILURE;
    };
    let connection = match Connection::load(std::path::Path::new(&path)) {
        Ok(connection) => connection,
        Err(_) => {
            eprintln!("Share management configuration is unavailable or invalid.");
            return ExitCode::FAILURE;
        }
    };
    let result = match (operation, args.as_slice()) {
        (Some("people"), []) => connection.staff().map(|people| {
            for person in people {
                println!("{}\t{}\t{}", person.user_id, person.display_name, person.email);
            }
        }),
        (Some("list"), []) => connection.senders().map(|senders| {
            for sender in senders {
                println!(
                    "{}\t{}\t{}",
                    sender.sender_id,
                    sender.display_name,
                    if sender.disabled_at.is_some() {
                        "disabled"
                    } else if sender.linked {
                        "linked"
                    } else {
                        "unlinked"
                    }
                );
            }
        }),
        (Some("devices"), [sender]) => connection.devices(sender).map(|devices| {
            for device in devices {
                println!("{}\t{}\t{}", device.device_id, device.name, if device.revoked_at.is_some() { "revoked" } else { "active" });
            }
        }),
        (Some("add"), [user, name]) => connection.add_sender(user, name),
        (Some("disable"), [sender]) => connection.disable(sender),
        (Some("revoke"), [device]) => connection.revoke(device),
        (Some("verify"), []) => connection.verify().and_then(|result| {
            println!("Recipient origin: {}", result.recipient_origin);
            println!("Observed at: {} UTC seconds", result.observed_at);
            println!("Bundle: {}", result.bundle_id);
            println!(
                "{}",
                match result.storage_status {
                    linchpin_admin::share_management::StorageStatus::Available => "Share storage was available during the check.",
                    linchpin_admin::share_management::StorageStatus::Unverified => "Share storage remains unverified.",
                }
            );
            if !result.cleanup_complete {
                eprintln!("Share could not confirm temporary cleanup.");
                return Err(Failure::ResultWithheld);
            }
            if !result.recipient_verified {
                eprintln!("The test share could not be received and checked.");
                return Err(Failure::Unavailable);
            }
            println!("The test share was received and checked. Backup and restore remain unverified.");
            Ok(())
        }),
        (Some("issue-code"), [sender, flag, fd]) if flag == "--secret-fd" => {
            let Some(mut output) = secret_pipe(fd) else {
                eprintln!("A writable pipe descriptor greater than 2 is required.");
                return ExitCode::FAILURE;
            };
            connection.issue(sender).and_then(|code| {
                use std::io::Write;
                writeln!(output, "{}", code.code.as_str()).map_err(|_| Failure::ResultWithheld)?;
                println!("Enrolment code issued; expires at {} UTC seconds.", code.expires_at);
                Ok(())
            })
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::ResultWithheld) => {
            eprintln!("The action may have completed. Check Share before trying again.");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("Share management failed: {error:?}.");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "linux")]
fn secret_pipe(fd: &str) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let fd: u32 = fd.parse().ok()?;
    if fd <= 2 {
        return None;
    }
    let path = format!("/proc/self/fd/{fd}");
    let target = std::fs::read_link(&path).ok()?;
    if !target.to_str()?.starts_with("pipe:[") {
        return None;
    }
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).ok()?;
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
    if u32::from_str_radix(flags.trim(), 8).ok()? & 0o3 == 0 {
        return None;
    }
    std::fs::OpenOptions::new().write(true).custom_flags(0o4000).open(path).ok()
}

#[cfg(not(target_os = "linux"))]
fn secret_pipe(_: &str) -> Option<std::fs::File> {
    None
}

fn plan_connection() -> Result<Option<linchpin_admin::plan_connection::Connection>, &'static str> {
    std::env::var_os("LINCHPIN_ADMIN_PLAN_CONFIG")
        .map(|path| linchpin_admin::plan_connection::Connection::load(std::path::Path::new(&path)))
        .transpose()
}

fn live_plan(connection: linchpin_admin::plan_connection::Connection, operation: Option<&str>, product: Option<&str>, done: bool) -> ExitCode {
    use linchpin_admin::plan_connection::{self as plan, Action, PRODUCTS};
    use linchpin_auth_client::admission::PlanProduct;
    use std::io::Read as _;
    use zeroize::Zeroizing;

    let selected = match (operation, product, done) {
        (None, None, true) => None,
        (Some("--sign-in"), None, true) => {
            return match connection.sign_in(&std::sync::atomic::AtomicBool::new(false)) {
                Ok(()) => {
                    println!("Signed in.");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        (Some("--activate"), Some("sign"), true) => Some(PlanProduct::Sign),
        (Some("--activate"), Some("share"), true) => Some(PlanProduct::Share),
        (Some("--activate"), Some("annual"), true) => {
            // Annual bundle: activates both products with the same receipt.
            if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                eprintln!("Read the receipt from redirected standard input.");
                return ExitCode::FAILURE;
            }
            let mut input = Zeroizing::new(String::new());
            let received = std::io::stdin().take(4097).read_to_string(&mut input);
            if received.is_err() || input.len() > 4096 || input.trim().is_empty() {
                eprintln!("Receipt input is invalid or exceeds its limit.");
                return ExitCode::FAILURE;
            }
            let observations = connection.run(&Action::ActivateBundle(input));
            let both_active = plan::bundle_both_active(&observations);
            let summary = plan::bundle_summary(observations);
            println!("{summary}");
            return if both_active { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        _ => return usage(),
    };
    let action = if let Some(selected) = selected {
        if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            eprintln!("Read the receipt from redirected standard input.");
            return ExitCode::FAILURE;
        }
        let mut input = Zeroizing::new(String::new());
        let received = std::io::stdin().take(4097).read_to_string(&mut input);
        if received.is_err() || input.len() > 4096 || input.trim().is_empty() {
            eprintln!("Receipt input is invalid or exceeds its limit.");
            return ExitCode::FAILURE;
        }
        Action::Activate(selected, input)
    } else {
        Action::Read
    };
    let mut passed = true;
    for (product, result) in PRODUCTS.into_iter().zip(connection.run(&action)) {
        println!("{}", plan::name(product));
        match result {
            Ok(snapshot) => println!("{}", plan::describe(snapshot)),
            Err(error) => {
                println!("{}", plan::status(error));
                passed &= selected.is_some_and(|selected| selected.audience() != product.audience());
            }
        }
    }
    if passed { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn plan_usage(fixture: Option<Fixture>, retry: bool) -> ExitCode {
    use linchpin_admin::plan_usage::{PRODUCTS, SYNTHETIC_OBSERVATION, status_label, usage_label};

    let mut read = ServiceAvailability::new(fixture);
    if fixture.is_some() {
        println!("Synthetic fixture. No firm services contacted.");
    }
    read.dispatch(Command::Refresh);
    read.finish();
    println!("{}", status_label(read.state()));
    if retry && read.dispatch(Command::Retry) {
        read.finish();
        println!("{}", status_label(read.state()));
    }
    for (product, example) in PRODUCTS {
        println!("{product}: {}", usage_label(read.state(), example));
    }
    if read.state() == Availability::FixtureReachable {
        println!("{SYNTHETIC_OBSERVATION}");
    }
    match read.state() {
        Availability::Empty | Availability::FixtureReachable => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// Prints the staff management URL; never opens a browser or checks any authority.
fn staff_management(server_argument: Option<String>) -> ExitCode {
    let Some(state_dir) = linchpin_admin::default_state_dir() else {
        eprintln!("Admin state folder not found. Set HOME or XDG_STATE_HOME.");
        return ExitCode::FAILURE;
    };
    let Some(input) = server_argument else {
        let Some(server) = linchpin_auth_client::load_server(&state_dir) else {
            eprintln!("Auth server not configured.");
            return ExitCode::FAILURE;
        };
        println!("{}", linchpin_admin::staff_management_url(&server));
        return ExitCode::SUCCESS;
    };
    let Ok(server) = linchpin_auth_client::Server::parse(&input) else {
        eprintln!("Auth server address must be an https origin.");
        return ExitCode::FAILURE;
    };
    if linchpin_auth_client::save_server(&state_dir, &server).is_err() {
        eprintln!("Auth server address could not be saved.");
        return ExitCode::FAILURE;
    }
    println!("{}", linchpin_admin::staff_management_url(&server));
    ExitCode::SUCCESS
}

/// Synthetic fixture for partial bundle activation then retry success.
fn partial_bundle_usage(retry: bool) -> ExitCode {
    println!("Synthetic fixture. No firm services contacted.");
    if !retry {
        println!(
            "Activated for Sign only. Share: Service unavailable. Check the connection and refresh. \
             Retry activation to finish; a retry does not count twice."
        );
        ExitCode::FAILURE
    } else {
        println!("Annual plan active for Sign and Share until 2027-12-14 (UTC).");
        ExitCode::SUCCESS
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "Usage: linchpin-admin [--fixture empty|denied|recover|partial-bundle] [service-availability|plan-usage [--retry|--sign-in|--activate sign|share|annual]|add-signing [--retry]|staff-management [--server URL]|share-management OPERATION]"
    );
    ExitCode::from(2)
}
