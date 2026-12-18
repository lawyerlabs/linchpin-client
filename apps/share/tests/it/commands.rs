use linchpin_share::commands::{Command, Controller};
use linchpin_share_client::{Client, CredentialFile};
use linchpin_share_server::{
    clock::SystemClock,
    config::Limits,
    http::{Network, serve},
    store::Store,
};
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

pub(super) struct Service {
    pub dir: tempfile::TempDir,
    pub store: Store,
    pub url: String,
    _runtime: tokio::runtime::Runtime,
}

impl Service {
    pub fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory(&dir.path().join("blobs"), Arc::new(SystemClock), Limits::default())
            .unwrap()
            .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
            .unwrap();
        store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        runtime.spawn(serve(store.clone(), Network::default(), listener));
        Self { dir, store, url, _runtime: runtime }
    }

    pub fn credentials(&self) -> PathBuf {
        self.dir.path().join("device.json")
    }
    pub fn code(&self) -> String {
        let sender = self.store.add_sender("Synthetic Sender", "sender@example.test").unwrap();
        self.store.create_enrol_code(&sender).unwrap().code
    }
    pub fn enrol(&self) {
        Client::new(CredentialFile::new(self.credentials())).enrol(&self.url, &self.code(), "Synthetic desktop").unwrap();
    }
}

#[test]
fn edits_and_unfinished_passwords_invalidate_review_and_block_upload() {
    let dir = tempfile::tempdir().unwrap();
    let mut controller = Controller::new(dir.path().join("device.json")).unwrap();
    controller.dispatch(Command::SetNote("first draft".into())).unwrap();
    controller.dispatch(Command::Review).unwrap();
    controller.finish().unwrap();
    assert!(controller.view.review.is_some());
    controller.dispatch(Command::SetNote("changed after review".into())).unwrap();
    assert!(controller.view.review.is_none());
    assert!(controller.dispatch(Command::Upload).is_err());
    controller.dispatch(Command::Review).unwrap();
    controller.finish().unwrap();
    assert!(
        controller.dispatch(Command::CustomPassword { first: Zeroizing::new("unfinished".into()), second: Zeroizing::new(String::new()) }).is_err()
    );
    assert!(controller.view.review.is_none());
    assert!(controller.dispatch(Command::Review).is_err(), "cannot review the old password behind unfinished input");
    assert!(controller.dispatch(Command::NewDraft { discard: false }).is_err(), "an unsent draft requires explicit discard");
    controller.dispatch(Command::NewDraft { discard: true }).unwrap();
    assert!(!controller.has_unsent());
}

#[test]
fn worker_holds_reviewed_snapshot_and_failed_upload_recovers_after_enrolment() {
    let service = Service::start();
    let mut controller = Controller::new(service.credentials()).unwrap();
    let source = service.dir.path().join("synthetic.txt");
    std::fs::write(&source, b"reviewed original").unwrap();
    controller.dispatch(Command::SetNote("synthetic note".into())).unwrap();
    controller.dispatch(Command::AddFile(source.clone())).unwrap();
    controller.finish().unwrap();
    controller.dispatch(Command::Review).unwrap();
    assert!(controller.dispatch(Command::SetNote("racing edit".into())).is_err(), "one in-flight worker must own the snapshot");
    controller.finish().unwrap();
    std::fs::write(&source, b"changed on disk").unwrap();
    controller.dispatch(Command::Upload).unwrap();
    assert!(controller.finish().is_err(), "not enrolled yet");
    assert!(controller.view.failed, "keep the original encrypted retry plan");
    controller
        .dispatch(Command::Enrol { server: service.url.clone(), code: Zeroizing::new(service.code()), name: "Synthetic desktop".into() })
        .unwrap();
    controller.finish().unwrap();
    controller.dispatch(Command::Retry).unwrap();
    controller.finish().unwrap();
    assert!(controller.requires_confirmation(), "protect the only copy of a ready share's link");
    assert!(controller.dispatch(Command::NewDraft { discard: false }).is_err());
    let link = controller.dispatch(Command::CopyLink).unwrap().unwrap();
    assert!(!controller.requires_confirmation(), "explicit copy releases the link-loss guard");
    let password = controller.dispatch(Command::CopyPassword).unwrap().unwrap();
    let output = tempfile::tempdir().unwrap();
    let password = linchpin_share_workflow::keys::Password::new(password.as_str()).unwrap();
    let opened = linchpin_share_client::share::open(&link, Some(&password), output.path()).unwrap();
    assert_eq!(std::fs::read(&opened.files[0]).unwrap(), b"reviewed original", "never reread a reviewed path during upload");
    assert_eq!(opened.note, "synthetic note");
    controller.dispatch(Command::List).unwrap();
    controller.finish().unwrap();
    assert_eq!(controller.shares.len(), 1);
    assert!(controller.shares[0].opens[0].completed);
}
