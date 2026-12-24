//! Install, update, check, start and stop a firm stack from a signed release. See deploy/compose/RELEASE.md.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("linchpin-stack runs on Linux or inside WSL.");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use linchpin_firm_setup::{
        prepare::docker::DockerEngine,
        release::VerifiedRelease,
        stack::{self, Error, Recovered, Stack, Updated},
    };
    use std::{path::Path, process::ExitCode};

    const USAGE: &str = "Usage:
  linchpin-stack show    RELEASE.json
  linchpin-stack prepare STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack install STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack update  STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack check|start|stop|recover STACK_FOLDER";

    pub fn main() -> ExitCode {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let result = match arguments.as_slice() {
            ["show", release] => stack::preview(Path::new(release)).map(|release| (describe(&release), true)),
            ["prepare", folder, release, "--approve", name] => open(folder)
                .and_then(|stack| stack.prepare_setup(Path::new(release), name, &mut DockerEngine::new()))
                .map(|()| ("The images are ready. Run setup, then install.".into(), true)),
            ["install", folder, release, "--approve", name] => open(folder)
                .and_then(|stack| stack.install(Path::new(release), name, &mut DockerEngine::new()))
                .map(|()| ("The release is installed and healthy.".into(), true)),
            ["update", folder, release, "--approve", name] => {
                open(folder).and_then(|stack| stack.update(Path::new(release), name, &mut DockerEngine::new())).map(updated)
            }
            ["check", folder] => {
                open(folder).and_then(|stack| stack.check()).map(|release| (format!("{}The release is healthy.", describe(&release)), true))
            }
            ["start", folder] => {
                open(folder).and_then(|stack| stack.start_installed()).map(|()| ("The services are started and healthy.".into(), true))
            }
            ["stop", folder] => {
                open(folder).and_then(|stack| stack.stop()).map(|()| ("The services are stopped. The data stays in place.".into(), true))
            }
            ["recover", folder] => open(folder).and_then(|stack| stack.recover()).map(|result| match result {
                Recovered::Installed => ("The installed release and its data are in service.".into(), true),
                Recovered::NotInstalled => {
                    ("No release is installed. The data from before the installation is in place. Run install again.".into(), true)
                }
            }),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        match result {
            Ok((message, true)) => {
                println!("{message}");
                ExitCode::SUCCESS
            }
            Ok((message, false)) => {
                eprintln!("{message}");
                ExitCode::FAILURE
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        }
    }

    fn open(folder: &str) -> Result<Stack, Error> {
        Stack::open(Path::new(folder))
    }

    fn updated(result: Updated) -> (String, bool) {
        match result {
            Updated::Succeeded => ("The update is installed and healthy.".into(), true),
            Updated::RolledBack => ("The update failed. The previous release and its data are in service again.".into(), false),
            Updated::NotStarted => ("The update stopped before the new release started. The previous release is in service.".into(), false),
            Updated::ManualRecovery => {
                ("The update failed and the previous release did not start. Correct the cause, then run recover.".into(), false)
            }
        }
    }

    fn describe(release: &VerifiedRelease) -> String {
        let manifest = release.manifest();
        let mut text = format!("Release {} (revision {})\n", manifest.release_id, manifest.revision);
        for image in &manifest.images {
            text.push_str(&format!("  {}: {}\n", image.role, image.reference));
        }
        text
    }
}
