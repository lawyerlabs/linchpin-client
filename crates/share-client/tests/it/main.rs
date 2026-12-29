//! The bridge against a real `ee/services/share` on loopback (spec §13, step 4 gate). Synthetic data
//! only. The service and the client each get a manual clock, moved together.

use linchpin_share_client::{Client, ClientError, CredentialFile, DeviceStatus};
use linchpin_share_server::clock::ManualClock;
use linchpin_share_server::config::Limits;
use linchpin_share_server::http::{Network, serve};
use linchpin_share_server::store::Store;
use linchpin_share_workflow::wire::ErrorCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

mod device;
mod share;

/// A fixed start time: 2026-12-01T00:00:00Z.
const T0: i64 = 1_796_083_200;

struct Server {
    url: String,
    store: Store,
    clock: Arc<ManualClock>,
    client_now: Arc<AtomicI64>,
    dir: tempfile::TempDir,
    /// Keeps the service running until the test ends.
    _runtime: tokio::runtime::Runtime,
}

impl Server {
    fn start() -> Self {
        Self::start_with(Limits::default())
    }

    fn start_with(limits: Limits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(T0));
        let store = Store::open_in_memory(&dir.path().join("blobs"), clock.clone(), limits)
            .unwrap()
            .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
            .unwrap();
        store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        runtime.spawn(serve(store.clone(), Network::default(), listener));
        Self { url, store, clock, client_now: Arc::new(AtomicI64::new(T0)), dir, _runtime: runtime }
    }

    /// A client whose credential file is `name` in the test folder.
    fn client(&self, name: &str) -> Client {
        let now = self.client_now.clone();
        Client::with_clock(CredentialFile::new(self.dir.path().join(name)), Arc::new(move || now.load(Ordering::SeqCst)))
    }

    /// A fresh single-use enrolment code for a new sender.
    fn code(&self) -> String {
        let sender = self.store.add_sender("Test Sender", "sender@example.test").unwrap();
        self.store.create_enrol_code(&sender).unwrap().code
    }

    /// Moves both clocks.
    fn advance(&self, secs: i64) {
        self.clock.advance(secs);
        self.client_now.fetch_add(secs, Ordering::SeqCst);
    }
}

fn service_code(result: Result<impl std::fmt::Debug, ClientError>) -> Option<ErrorCode> {
    result.err().and_then(|e| e.code())
}

fn enrolled(status: &DeviceStatus) -> bool {
    matches!(status, DeviceStatus::Enrolled { .. })
}
