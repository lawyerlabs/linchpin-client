//! One background worker thread per document.
//!
//! The worker owns the PDF parser; the UI owns nothing but a channel pair. Every event
//! carries the [`DocId`] of the document it belongs to. The pane drops events whose id
//! does not match the current document, so a late image cannot appear for a different document.
use crate::preview::{
    engine::{PageGeometry, PreviewError, RenderedPage, with_document},
    plan::RenderPlan,
    source::PdfSource,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

/// Opaque document identity. Never reused for another document within a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocId(pub u64);

/// Cache key: identifies one rendered version of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderKey {
    pub page: usize,
    pub width_px: u32,
}

/// Events sent from the worker thread to the pane.
#[derive(Debug)]
pub enum Event {
    Opened {
        doc: DocId,
        pages: Vec<Result<PageGeometry, PreviewError>>,
    },
    OpenFailed {
        doc: DocId,
        error: PreviewError,
    },
    Rendered {
        doc: DocId,
        key: RenderKey,
        image: RenderedPage,
    },
    RenderFailed {
        doc: DocId,
        key: RenderKey,
        error: PreviewError,
    },
    /// The worker thread exited without a final event (a panic outside the backend guard).
    WorkerGone {
        doc: DocId,
    },
}

struct Request {
    key: RenderKey,
    plan: RenderPlan,
    cancel: Arc<AtomicBool>,
}

/// Called on the worker thread after each event is sent; triggers a UI repaint.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A handle to one document's worker thread.
pub struct PreviewWorker {
    doc: DocId,
    requests: Option<mpsc::Sender<Request>>,
    events: mpsc::Receiver<Event>,
    in_flight: Option<Arc<AtomicBool>>,
    gone_reported: bool,
}

impl PreviewWorker {
    /// Spawn a worker for `source`. `wake` is called after each event.
    pub fn spawn(doc: DocId, source: PdfSource, wake: Wake) -> Self {
        let (request_tx, request_rx) = mpsc::channel::<Request>();
        let (event_tx, event_rx) = mpsc::channel::<Event>();
        // A failed spawn leaves channels disconnected; `poll` then reports WorkerGone.
        let spawned = std::thread::Builder::new().name(format!("pdf-preview-{}", doc.0)).spawn(move || {
            run(doc, source, request_rx, event_tx, wake);
        });
        drop(spawned);
        Self { doc, requests: Some(request_tx), events: event_rx, in_flight: None, gone_reported: false }
    }

    pub fn doc(&self) -> DocId {
        self.doc
    }

    /// Request a page render. The previous in-flight request is cancelled; only the newest matters.
    pub fn request(&mut self, key: RenderKey, plan: RenderPlan) {
        if let Some(old) = self.in_flight.take() {
            old.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.in_flight = Some(cancel.clone());
        if let Some(tx) = &self.requests
            && tx.send(Request { key, plan, cancel }).is_err()
        {
            self.requests = None;
        }
    }

    /// Drain finished events without blocking.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => out.push(event),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if !self.gone_reported {
                        self.gone_reported = true;
                        out.push(Event::WorkerGone { doc: self.doc });
                    }
                    break;
                }
            }
        }
        out
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        if let Some(flag) = self.in_flight.take() {
            flag.store(true, Ordering::Relaxed);
        }
        // Disconnecting the sender signals the worker's recv loop to exit.
        self.requests = None;
    }
}

fn send_event(events: &mpsc::Sender<Event>, wake: &Wake, event: Event) -> bool {
    let sent = events.send(event).is_ok();
    wake();
    sent
}

fn run_render_loop(
    doc: DocId,
    document: &mut crate::preview::engine::Document<'_>,
    requests: mpsc::Receiver<Request>,
    events: &mpsc::Sender<Event>,
    wake: &Wake,
) {
    while let Ok(mut request) = requests.recv() {
        // Coalesce: only the newest queued request is worth rendering.
        while let Ok(newer) = requests.try_recv() {
            request = newer;
        }
        if request.cancel.load(Ordering::Relaxed) {
            continue;
        }
        let key = request.key;
        match document.render(key.page, &request.plan, request.cancel) {
            Ok(image) => {
                if !send_event(events, wake, Event::Rendered { doc, key, image }) {
                    return;
                }
            }
            Err(PreviewError::Cancelled) => {}
            Err(error) => {
                let fatal = error == PreviewError::Backend;
                if !send_event(events, wake, Event::RenderFailed { doc, key, error }) || fatal {
                    return;
                }
            }
        }
    }
}

fn run(doc: DocId, source: PdfSource, requests: mpsc::Receiver<Request>, events: mpsc::Sender<Event>, wake: Wake) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        with_document(&source, |document| {
            let pages = (0..document.page_count()).map(|i| document.geometry(i)).collect();
            if !send_event(&events, &wake, Event::Opened { doc, pages }) {
                return;
            }
            run_render_loop(doc, document, requests, &events, &wake);
        })
    }));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(error)) => drop(send_event(&events, &wake, Event::OpenFailed { doc, error })),
        Err(_) => drop(send_event(&events, &wake, Event::OpenFailed { doc, error: PreviewError::Backend })),
    }
}
