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
    use linchpin_app_package::{Package, PackageId};
    use linchpin_firm_setup::{
        prepare::docker::DockerEngine,
        release::VerifiedRelease,
        stack::{self, Error, Recovered, Stack, Updated, apps, installer},
    };
    use std::{path::Path, process::ExitCode};

    const USAGE: &str = "Usage:
  linchpin-stack show    RELEASE.json
  linchpin-stack prepare STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack install STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack update  STACK_FOLDER RELEASE.json --approve RELEASE_NAME
  linchpin-stack check|start|stop|recover STACK_FOLDER
Apps (draft, finance, time, assistant or register):
  linchpin-stack app-download STACK_FOLDER DOWNLOAD_FOLDER APP
  linchpin-stack app-show     DOWNLOAD_FOLDER APP
  linchpin-stack app-install  STACK_FOLDER DOWNLOAD_FOLDER --approve \"PACKAGE VERSION\"
  linchpin-stack app-remove   STACK_FOLDER APP
  linchpin-stack app-list     STACK_FOLDER
Installer, for the Install button in Linchpin:
  linchpin-stack serve          STACK_FOLDER
  linchpin-stack installer-unit STACK_FOLDER";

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
            ["app-download", folder, downloads, app] => app_named(app)
                .and_then(|app| apps::download(Path::new(folder), Path::new(downloads), app))
                .map(|package| (describe_app(&package), true)),
            ["app-show", downloads, app] => {
                app_named(app).and_then(|app| apps::preview(Path::new(downloads), app)).map(|package| (describe_app(&package), true))
            }
            ["app-install", folder, downloads, "--approve", name] => open(folder)
                .and_then(|stack| stack.install_app(Path::new(downloads), app_approved(name)?, apps::Approved::Title(name)))
                .map(|()| ("The app is installed and healthy. An administrator can now approve it in Linchpin.".into(), true)),
            ["app-remove", folder, app] => {
                app_named(app).and_then(|app| open(folder)?.remove_app(app).map(|()| app)).map(|app| (removed(folder, app), true))
            }
            ["app-list", folder] => open(folder).and_then(|stack| stack.apps()).map(|apps| (list(&apps), true)),
            ["serve", folder] => installer::serve(Path::new(folder)).map(|never| match never {}),
            ["installer-unit", folder] => installer::unit(Path::new(folder)).map(|unit| (unit, true)),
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

    fn app_named(name: &str) -> Result<PackageId, Error> {
        PackageId::ALL.into_iter().find(|app| app.name() == name).ok_or(Error::Package("there is no app with this name"))
    }

    /// The app in an approved title.
    fn app_approved(title: &str) -> Result<PackageId, Error> {
        title.split(' ').next().and_then(PackageId::parse).ok_or(Error::NotApproved)
    }

    fn describe_app(package: &Package) -> String {
        format!("{} (revision {})\nTo approve it, use exactly: --approve \"{}\"", package.title(), package.revision, package.title())
    }

    fn removed(folder: &str, app: PackageId) -> String {
        if app == PackageId::Draft {
            return format!("Draft is removed. Its data stays in {folder}/data/draft-state.");
        }
        format!("The app is removed. Its data stays in {folder}/data/apps/{}.", app.name())
    }

    fn list(apps: &[Package]) -> String {
        if apps.is_empty() {
            return "No apps are installed.".into();
        }
        apps.iter().map(|package| format!("{} (revision {})", package.title(), package.revision)).collect::<Vec<_>>().join("\n")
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
