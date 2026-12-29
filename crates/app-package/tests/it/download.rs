//! The download, against a pretend licensing service on loopback.

use linchpin_app_package::{
    PackageId,
    download::{Licence, Offer, Refused, fetch, offer_with},
};
use std::{
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
};

use crate::{KEYS, vectors};

const CREDENTIAL: &str = "synthetic-credential";

/// Answers one request for each entry, and keeps the requests.
struct Service {
    origin: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Service {
    fn new(answers: Vec<(u16, Vec<u8>, usize)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(vec![]));
        let log = requests.clone();
        thread::spawn(move || {
            for (status, body, sent) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut request, mut length) = (String::new(), 0);
                loop {
                    let start = request.len();
                    reader.read_line(&mut request).unwrap();
                    let line = request[start..].to_lowercase();
                    if let Some(value) = line.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut content = vec![0; length];
                reader.read_exact(&mut content).unwrap();
                log.lock().unwrap().push(request + &String::from_utf8(content).unwrap());
                write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body[..sent.min(body.len())]).unwrap();
            }
        });
        Self { origin, requests }
    }

    fn offer(&self) -> Result<Offer, Refused> {
        let licence = Licence { origin: &self.origin, deployment: "deployment", credential: CREDENTIAL };
        offer_with(&agent(), &licence, PackageId::Finance, KEYS)
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().proxy(None).build().into()
}

fn envelope(name: &str) -> String {
    vectors().into_iter().find(|vector| vector.name == name).unwrap().envelope
}

fn answer(packages: &[&str]) -> (u16, Vec<u8>, usize) {
    let packages: Vec<_> = packages.iter().map(|name| envelope(name)).collect();
    let body = serde_json::json!({"packages": packages, "pass": "the-pass", "expires_at": 1}).to_string().into_bytes();
    let length = body.len();
    (200, body, length)
}

#[test]
fn the_offer_has_only_good_packages_in_order() {
    let service = Service::new(vec![answer(&["the register", "finance"])]);
    let offer = service.offer().unwrap();
    assert_eq!(offer.app().unwrap().title(), "linchpin.finance 1.2.0");
    assert_eq!((offer.packages.len(), offer.bytes()), (2, 8192));
    let request = service.requests.lock().unwrap()[0].clone();
    assert!(request.starts_with("POST /v1/apps/finance/download ") && request.contains(CREDENTIAL));

    for wrong in [&["finance"][..], &["finance", "the register"], &["the register"], &["the register", "a changed value"], &[]] {
        assert_eq!(Service::new(vec![answer(wrong)]).offer().err(), Some(Refused::Package), "{wrong:?}");
    }
    for (status, reason) in [(403, Refused::Licence), (404, Refused::Absent), (429, Refused::RateLimited), (503, Refused::Unavailable)] {
        assert_eq!(Service::new(vec![(status, vec![], 0)]).offer().err(), Some(reason));
    }
}

#[test]
fn a_download_continues_and_is_checked() {
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join(format!("{}.tar", "b".repeat(64)));
    fs::write(&old, "old").unwrap();
    // The archive has another digest, so the download is refused after its last byte.
    let service = Service::new(vec![answer(&["the register", "finance"]), (206, vec![1; 4096], 1000), (206, vec![1; 3096], 3096)]);
    let offer = service.offer().unwrap();
    let mut steps = vec![];
    assert_eq!(fetch(&agent(), &service.origin, &offer, folder.path(), |bytes| steps.push(bytes)), Err(Refused::Package));
    assert_eq!(steps.last(), Some(&4096));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    let requests = service.requests.lock().unwrap();
    assert!(requests[1].to_lowercase().contains("range: bytes=0-") && requests[1].contains("Bearer the-pass"));
    assert!(requests[2].to_lowercase().contains("range: bytes=1000-"));
    // Only the licensing question has the credential of the firm.
    assert!(!requests[1].contains(CREDENTIAL) && !requests[2].contains(CREDENTIAL));
}

#[test]
fn an_ended_pass_stops_the_download() {
    let folder = tempfile::tempdir().unwrap();
    let service = Service::new(vec![answer(&["the register", "finance"]), (403, vec![], 0)]);
    let offer = service.offer().unwrap();
    assert_eq!(fetch(&agent(), &service.origin, &offer, folder.path(), |_| ()), Err(Refused::Licence));
}
