use super::{super::tests::Fixture, *};

fn id(number: u8) -> String {
    format!("{number:064x}")
}

impl Fixture {
    /// The staff app leaves both packages of a revision and a request.
    fn ask(&self, number: u8, revision: u64) {
        self.download(revision);
        for name in ["data/app-downloads", "data/app-status"] {
            fs::create_dir_all(self.path(name)).unwrap();
        }
        for file in fs::read_dir(self.path("downloads")).unwrap() {
            let file = file.unwrap();
            fs::copy(file.path(), self.path("data/app-downloads").join(file.file_name())).unwrap();
        }
        let [register, package] = ["register", "finance"].map(|app| sha256_hex(self.read(&format!("data/app-downloads/{app}.json")).as_bytes()));
        self.request(&Request { id: id(number), app: "finance".into(), package, needs: vec![register] });
    }

    fn request(&self, request: &Request) {
        self.write("data/app-downloads/request.json", &serde_json::to_string(request).unwrap());
    }

    fn status(&self) -> Status {
        Status::read(self.read("data/app-status/status.json").as_bytes()).unwrap()
    }
}

#[test]
fn a_request_installs_the_app_once() {
    let fixture = Fixture::installed();
    fixture.ask(1, 1);
    let mut installer = Installer::new(&fixture.stack).unwrap();
    installer.look().unwrap();
    let status = fixture.status();
    assert_eq!((status.state, status.request, status.reason.as_str()), (State::Installed, Some(id(1)), ""));
    assert_eq!(status.installed.iter().map(|app| app.app.as_str()).collect::<Vec<_>>(), ["register", "finance"]);
    fixture.assert_apps(1);
    // The same request, also after a restart of the installer, does nothing.
    fixture.write("fake.log", "");
    installer.look().unwrap();
    Installer::new(&fixture.stack).unwrap().look().unwrap();
    assert_eq!(fixture.read("fake.log"), "");
    // A new request for the installed package is already complete.
    fixture.ask(2, 1);
    installer.look().unwrap();
    assert_eq!(fixture.status().state, State::Installed);
    assert!(!fixture.read("fake.log").contains("up"), "{}", fixture.read("fake.log"));
}

#[test]
fn a_request_cannot_install_another_package_than_the_approved_one() {
    let fixture = Fixture::with_finance();
    fixture.ask(1, 2);
    let mut installer = Installer::new(&fixture.stack).unwrap();
    let good = installer.request().unwrap().1;
    fixture.request(&Request { package: id(9), ..good.clone() });
    installer.look().unwrap();
    let status = fixture.status();
    assert_eq!((status.state, status.installed[1].revision), (State::Failed, 1));
    assert!(status.reason.contains("Nothing changed"), "{}", status.reason);
    fixture.assert_apps(1);
    // The Register beside it is not the one that the administrator saw.
    fixture.request(&Request { id: id(4), needs: vec![id(9)], ..good.clone() });
    installer.look().unwrap();
    assert_eq!((fixture.status().state, fixture.status().installed[0].revision), (State::Failed, 1));
    fixture.assert_apps(1);
    // The installer did not run when the administrator asked.
    fixture.request(&Request { id: id(5), ..good.clone() });
    let request = fs::File::options().write(true).open(fixture.path("data/app-downloads/request.json")).unwrap();
    request.set_modified(SystemTime::now() - OLDEST).unwrap();
    installer.look().unwrap();
    assert_eq!(fixture.status().request, Some(id(4)));
    // These are not requests.
    for bad in [
        Request { id: "../x".into(), ..good.clone() },
        Request { id: id(2), app: "unknown".into(), ..good.clone() },
        Request { id: id(2), package: "linchpin.finance 2.0.0".into(), ..good.clone() },
    ] {
        fixture.request(&bad);
        installer.look().unwrap();
        assert_eq!(fixture.status().request, Some(id(4)));
    }
    fs::remove_file(fixture.path("data/app-downloads/request.json")).unwrap();
    std::os::unix::fs::symlink(fixture.path("downloads/finance.json"), fixture.path("data/app-downloads/request.json")).unwrap();
    installer.look().unwrap();
    assert_eq!(fixture.status().request, Some(id(4)));
    // The correct request still works after the bad ones.
    fs::remove_file(fixture.path("data/app-downloads/request.json")).unwrap();
    fixture.request(&Request { id: id(3), ..good });
    installer.look().unwrap();
    fixture.assert_apps(2);
}

#[test]
fn an_interrupted_installation_ends_after_a_restart() {
    let fixture = Fixture::with_finance();
    fixture.ask(1, 2);
    let mut installer = Installer::new(&fixture.stack).unwrap();
    installer.look().unwrap();
    fixture.assert_apps(2);
    // The computer stopped before the answer, but the change was complete.
    let interrupted = Status { state: State::Installing, ..fixture.status() };
    fixture.write("data/app-status/status.json", &serde_json::to_string(&interrupted).unwrap());
    Installer::new(&fixture.stack).unwrap().finish_earlier(Duration::ZERO).unwrap();
    assert_eq!(fixture.status().state, State::Installed);
    // It stopped during a change: `recover` brings the earlier version back.
    fixture.ask(2, 3);
    let package = installer.request().unwrap().1.package;
    fixture.write(".release/apps/pending.json", &format!(r#"{{"app":"linchpin.finance","package":"{package}","copied":null}}"#));
    let interrupted = Status { request: Some(id(2)), ..interrupted };
    fixture.write("data/app-status/status.json", &serde_json::to_string(&interrupted).unwrap());
    let mut installer = Installer::new(&fixture.stack).unwrap();
    installer.finish_earlier(Duration::ZERO).unwrap();
    assert_eq!((fixture.status().state, fixture.status().reason.as_str()), (State::Failed, STOPPED));
    fixture.assert_apps(2);
    // The request is done. The administrator can ask again.
    installer.look().unwrap();
    fixture.assert_apps(2);
    // A change without an own request, for example after a Docker command that did not end.
    fixture.write(".release/apps/pending.json", &format!(r#"{{"app":"linchpin.finance","package":"{package}","copied":null}}"#));
    installer.finish_earlier(Duration::ZERO).unwrap();
    fixture.assert_apps(2);
    assert_eq!(fixture.status().reason, STOPPED);
}

#[test]
fn the_unit_gives_the_installer_no_network_and_only_the_stack_folder() {
    let fixture = Fixture::installed();
    let unit = unit(&fixture.stack.directory).unwrap();
    for line in ["PrivateNetwork=yes", "RestrictAddressFamilies=AF_UNIX", "NoNewPrivileges=yes", "ProtectSystem=strict"] {
        assert!(unit.lines().any(|found| found == line), "{unit}");
    }
    assert!(unit.contains(&format!("\nReadWritePaths={}\n", fixture.stack.directory.display())));
}
