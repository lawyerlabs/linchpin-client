use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn configuration(dir: &Path, bind: &str) -> PathBuf {
    let path = dir.join("config.json");
    let data = dir.join("data");
    std::fs::write(
        &path,
        serde_json::json!({
            "server_address": "https://auth.example.invalid",
            "rp_id": "example.invalid",
            "allowed_origins": ["https://auth.example.invalid"],
            "tls": "reverse_proxy",
            "bind_address": bind,
            "data_directory": data,
            "email_delivery": { "executable": "/usr/sbin/sendmail" }
        })
        .to_string(),
    )
    .unwrap();
    path
}

fn invoke(config: &Path, override_bind: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_auth-server"));
    command.args(["serve", "--config"]).arg(config);
    if override_bind {
        command.arg("--public-bind-override");
    }
    command.output().unwrap()
}

fn bootstrap(data: &Path) {
    let mut store = Store::open(data, Arc::new(ManualClock::new(T0))).unwrap();
    store.bootstrap("admin@example.invalid", "Synthetic Admin").unwrap();
}

struct Serving(Child);
impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn serve_refuses_invalid_config_and_unbootstrapped_state() {
    let root = temp_root();
    let config = configuration(root.path(), "127.0.0.1:0");
    let output = invoke(&config, false);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not bootstrapped"));
    let data = root.path().join("data");
    bootstrap(&data);
    let before = Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap().counts().unwrap();
    for (host, rp, bind) in [("https://auth.co.za", "co.za", "127.0.0.1:0"), ("https://auth.example.invalid", "example.invalid", "0.0.0.0:0")] {
        let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
        value["server_address"] = host.into();
        value["allowed_origins"] = serde_json::json!([host]);
        value["rp_id"] = rp.into();
        value["bind_address"] = bind.into();
        std::fs::write(&config, value.to_string()).unwrap();
        assert!(!invoke(&config, false).status.success());
    }
    assert_eq!(Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap().counts().unwrap(), before);
}

#[test]
fn a_missing_or_unsafe_shared_mail_setting_refuses_the_start() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp_root();
    bootstrap(&root.path().join("data"));
    let config = configuration(root.path(), "127.0.0.1:0");
    let mail = root.path().join("mail.json");
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("email_delivery");
    value["mail_file"] = mail.to_str().unwrap().into();
    std::fs::write(&config, value.to_string()).unwrap();
    let refused = || {
        let output = invoke(&config, false);
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("mail_file is missing, unreadable, not private"), "{error}");
        assert!(!error.contains(mail.to_str().unwrap()), "the path stays out of the error");
    };
    refused();
    std::fs::write(&mail, "\"disabled\"").unwrap();
    std::fs::set_permissions(&mail, std::fs::Permissions::from_mode(0o644)).unwrap();
    refused();

    std::fs::set_permissions(&mail, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_auth-server"))
        .args(["serve", "--config"])
        .arg(&config)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut warning = String::new();
    BufReader::new(child.stderr.take().unwrap()).read_line(&mut warning).unwrap();
    let _server = Serving(child);
    assert!(warning.contains("email is off"), "{warning}");
}

#[test]
fn audited_override_precedes_listener_and_unauthorized_posts_refuse_without_mutation() {
    let root = temp_root();
    let data = root.path().join("data");
    bootstrap(&data);
    let config = configuration(root.path(), "0.0.0.0:0");
    let mut child = Command::new(env!("CARGO_BIN_EXE_auth-server"))
        .args(["serve", "--config"])
        .arg(&config)
        .arg("--public-bind-override")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let server = Serving(child);
    let address = line.split_whitespace().nth(2).unwrap();
    let port: u16 = address.rsplit_once(':').unwrap().1.trim_end_matches(';').parse().unwrap();
    let audit = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    let (event, severity): (String, String) =
        audit.query_row("SELECT event, severity FROM audit_events ORDER BY id DESC LIMIT 1", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!((event.as_str(), severity.as_str()), ("public_bind_override", "high"));
    let configured: i64 = audit.query_row("SELECT COUNT(*) FROM audit_events WHERE event = 'configuration_loaded' AND outcome = 'succeeded' AND actor_id IS NULL AND subject_id IS NULL", [], |row| row.get(0)).unwrap();
    assert_eq!(configured, 1);

    for path in ["/health", "/bootstrap", "/login"] {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream.write_all(format!("POST {path} HTTP/1.1\r\nHost: auth.example.invalid\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
        let mut response = [0u8; 128];
        let count = stream.read(&mut response).unwrap();
        assert!(response[..count].starts_with(b"HTTP/1.1 403"));
    }
    assert_eq!(Store::open(&data, Arc::new(ManualClock::new(T0))).unwrap().counts().unwrap(), counts(1, 1, 1, 3));
    drop(server);
}

#[test]
fn staff_and_full_listeners_serve_different_surfaces() {
    let root = temp_root();
    bootstrap(&root.path().join("data"));
    let config = configuration(root.path(), "127.0.0.1:0");
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    value["staff_bind_address"] = "127.0.0.1:0".into();
    std::fs::write(&config, value.to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_auth-server")).args(["serve", "--config"]).arg(config).stdout(Stdio::piped()).spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let server = Serving(child);
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        let mut full = String::new();
        let mut staff = String::new();
        reader.read_line(&mut full).unwrap();
        reader.read_line(&mut staff).unwrap();
        let _ = sender.send((full, staff));
    });
    let (full, staff) = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    let full: std::net::SocketAddr = full.split_whitespace().nth(2).unwrap().trim_end_matches(';').parse().unwrap();
    let staff: std::net::SocketAddr = staff.split_whitespace().nth(3).unwrap().parse().unwrap();
    assert_ne!(full, staff);
    let request = |address, method, path| {
        let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        stream
            .write_all(format!("{method} {path} HTTP/1.1\r\nHost: auth.example.invalid\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    assert!(request(full, "GET", "/login").starts_with("HTTP/1.1 200"));
    assert!(request(staff, "GET", "/login").starts_with("HTTP/1.1 200"));
    assert!(request(full, "POST", "/internal/v1/admission/check").starts_with("HTTP/1.1 503"));
    assert!(request(staff, "POST", "/internal/v1/admission/check").starts_with("HTTP/1.1 404"));
    drop(server);
}

#[test]
fn staff_listener_bind_failure_stops_before_serving() {
    let root = temp_root();
    bootstrap(&root.path().join("data"));
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = configuration(root.path(), "127.0.0.1:0");
    let mut value: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    value["staff_bind_address"] = occupied.local_addr().unwrap().to_string().into();
    std::fs::write(&config, value.to_string()).unwrap();
    let output = invoke(&config, false);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot bind"));
}

#[test]
fn failed_override_audit_refuses_to_bind() {
    let root = temp_root();
    let data = root.path().join("data");
    bootstrap(&data);
    let db = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_override BEFORE INSERT ON audit_events WHEN NEW.event = 'public_bind_override' BEGIN SELECT RAISE(ABORT, 'blocked'); END;").unwrap();
    // An occupied port makes reversed bind/audit ordering fail with a bind error.
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = configuration(root.path(), &format!("0.0.0.0:{}", occupied.local_addr().unwrap().port()));
    let output = invoke(&config, true);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot record"));
    assert!(output.stdout.is_empty());
}

#[test]
fn notice_storage_failure_has_a_safe_runtime_diagnostic() {
    let root = temp_root();
    let data = root.path().join("data");
    bootstrap(&data);
    rusqlite::Connection::open(data.join("auth.db")).unwrap().execute_batch("DROP TABLE notices").unwrap();
    let config = configuration(root.path(), "127.0.0.1:0");
    let mut server = Serving(
        Command::new(env!("CARGO_BIN_EXE_auth-server"))
            .args(["serve", "--config"])
            .arg(config)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = server.0.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut line = String::new();
        std::io::BufReader::new(stderr).read_line(&mut line).unwrap();
        let _ = sender.send(line);
    });
    let diagnostic = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(diagnostic.trim(), "notice worker storage operation failed; retrying");
    assert!(server.0.try_wait().unwrap().is_none(), "storage failures retain retry behavior");
    drop(server);
    reader.join().unwrap();
}

#[test]
fn configuration_audit_failure_refuses_before_binding() {
    let root = temp_root();
    let data = root.path().join("data");
    bootstrap(&data);
    let db = rusqlite::Connection::open(data.join("auth.db")).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_configuration BEFORE INSERT ON audit_events WHEN NEW.event = 'configuration_loaded' BEGIN SELECT RAISE(ABORT, 'blocked'); END;").unwrap();
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = configuration(root.path(), &occupied.local_addr().unwrap().to_string());
    let output = invoke(&config, false);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot record configuration loading"));
    assert!(output.stdout.is_empty());
    let events: i64 = db.query_row("SELECT COUNT(*) FROM audit_events", [], |row| row.get(0)).unwrap();
    assert_eq!(events, 1, "failed startup leaves only the bootstrap event");
}
