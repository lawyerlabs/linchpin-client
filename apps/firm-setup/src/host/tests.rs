use super::{Observations, Status, classify, parse_observations};

#[cfg(windows)]
#[test]
fn powershell_resolution_ignores_redirected_system_root() {
    use std::{env, path::Path, process::Command};
    const CHILD: &str = "LINCHPIN_SETUP_TEST_REDIRECTED_ROOT";
    const REDIRECTED: &str = r"C:\__linchpin_synthetic_untrusted_root__";
    if env::var_os(CHILD).is_some() {
        assert_eq!(env::var_os("SystemRoot").as_deref(), Some(std::ffi::OsStr::new(REDIRECTED)));
        let executable = super::powershell_executable().unwrap();
        assert!(executable.is_absolute());
        assert!(!executable.starts_with(Path::new(REDIRECTED)));
        return;
    }
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "host::tests::powershell_resolution_ignores_redirected_system_root"])
        .env(CHILD, "1")
        .env("SystemRoot", REDIRECTED)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
}

fn supported_observations() -> Observations {
    Observations {
        build: Some(26300),
        edition: Some("Professional".into()),
        wsl_feature: Some(true),
        vm_feature: Some(true),
        wslc_version: Some((3, 0, 5)),
        local_drive_type: Some(3),
        free_bytes: Some(100_000_000_000),
    }
}

#[test]
fn win11_pro_is_supported_but_unverified_runtime_is_not() {
    let result = classify(supported_observations());
    assert_eq!(result.windows.status, Status::Confirmed);
    assert_eq!(result.wsl2.status, Status::Unknown);
    assert_eq!(result.wslc.status, Status::Confirmed);
    assert_eq!(result.tailscale.status, Status::Unknown);
    assert_eq!(result.storage.status, Status::Unknown);
    assert_eq!(result.permissions.status, Status::Unknown);
    assert_eq!(result.overall(), Status::Unknown);
}

#[test]
fn unsupported_windows_is_not_confused_with_missing_features() {
    let mut obs = supported_observations();
    obs.edition = Some("Core".into());
    obs.vm_feature = Some(false);
    let result = classify(obs);
    assert_eq!(result.windows.status, Status::Unsupported);
    assert_eq!(result.wsl2.status, Status::Missing);
    assert_eq!(result.overall(), Status::Unsupported);
    let mut obs = supported_observations();
    obs.build = Some(19045);
    assert_eq!(classify(obs).windows.status, Status::Unsupported);
}

#[test]
fn inaccessible_and_incomplete_observations_are_unknown() {
    let result = classify(Observations::default());
    assert_eq!(result.windows.status, Status::Unknown);
    assert_eq!(result.wsl2.status, Status::Unknown);
    assert_eq!(result.wslc.status, Status::Unknown);
    assert_eq!(result.tailscale.status, Status::Unknown);
    assert_eq!(result.overall(), Status::Unknown);
}

#[test]
fn old_or_ambiguous_wsl_container_version_does_not_pass() {
    let mut obs = supported_observations();
    obs.wslc_version = Some((2, 9, 2));
    assert_eq!(classify(obs).wslc.status, Status::Missing);
    let obs = parse_observations("wslc=3.0.5.0\nwslc=2.9.3\n");
    assert_eq!(obs.wslc_version, None);
}

#[test]
fn redirected_localappdata_does_not_disqualify_an_unselected_data_location() {
    let mut obs = supported_observations();
    obs.local_drive_type = Some(4);
    let result = classify(obs);
    assert_eq!(result.storage.status, Status::Unknown);
    assert_eq!(result.local_data_drive_type, Some(4));
}

#[test]
fn parsing_tolerates_missing_bad_and_duplicate_records() {
    let obs = parse_observations("build=22631\nbuild=19045\nedition=Professional\nwsl=garbage\nvm=enabled\nwslc=3.0.5.0\ndrive=3\nfree=bad\n");
    assert_eq!(obs.build, None);
    assert_eq!(obs.wsl_feature, None);
    assert_eq!(obs.vm_feature, Some(true));
    assert_eq!(obs.wslc_version, Some((3, 0, 5)));
    assert_eq!(obs.free_bytes, None);
}
