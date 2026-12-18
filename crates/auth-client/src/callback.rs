//! Literal-loopback callback listener. Stray or malformed requests are answered and ignored;
//! only a request carrying this flow's state and a well-formed code ends the wait.

use crate::secret::{is_hex64, random_hex, same};
use crate::{Error, Result, Secret, Server};
use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HEAD_LIMIT: usize = 8 * 1024;
/// A stray connection may hold the listener at most this long.
const STRAY_BUDGET: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(50);

/// One browser sign-in attempt. State and verifier exist only here, in memory.
pub struct Pending {
    listener: Mutex<Option<TcpListener>>,
    state: Secret,
    verifier: Secret,
    redirect_uri: String,
    authorize: String,
    failures: Arc<AtomicUsize>,
}

/// The accepted callback. The browser connection stays open until the exchange result is known.
pub struct Callback {
    code: Secret,
    stream: TcpStream,
}

impl Pending {
    /// Binds an ephemeral port on literal `127.0.0.1` and builds the authorize URL.
    pub fn bind(server: &Server) -> Result<Self> {
        Self::bind_with_counter(server, Arc::new(AtomicUsize::new(0)))
    }

    pub(crate) fn bind_with_counter(server: &Server, failures: Arc<AtomicUsize>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Platform)?;
        listener.set_nonblocking(true).map_err(|_| Error::Platform)?;
        let port = listener.local_addr().map_err(|_| Error::Platform)?.port();
        let state = random_hex()?;
        let verifier = random_hex()?;
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.expose().as_bytes()));
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");
        let mut url = server.endpoint("native/authorize");
        url.query_pairs_mut()
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("state", state.expose())
            .append_pair("code_challenge", &challenge);
        Ok(Self { listener: Mutex::new(Some(listener)), state, verifier, redirect_uri, authorize: url.into(), failures })
    }

    pub(crate) fn note_invalid_callback(&self) {
        self.failures.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn close(&self) {
        if let Ok(mut listener) = self.listener.lock() {
            listener.take();
        }
    }

    /// URL for the system browser. Carries state and challenge only, never the verifier.
    pub fn authorize_url(&self) -> &str {
        &self.authorize
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    pub(crate) fn state(&self) -> &Secret {
        &self.state
    }

    pub(crate) fn verifier(&self) -> &Secret {
        &self.verifier
    }

    /// Waits for this flow's callback until `timeout` or `cancel`. Dropping `Pending` closes the port.
    pub fn wait(&self, timeout: Duration, cancel: &AtomicBool) -> Result<Callback> {
        let result = self.wait_with_launcher(timeout, cancel, None);
        if result.is_err() {
            self.close();
        }
        result
    }

    /// Close the listener promptly even while an exchange or protected-store call is blocked.
    pub(crate) fn run_until<T>(&self, deadline: Instant, cancel: &AtomicBool, work: impl FnOnce() -> Result<T>) -> Result<T> {
        let finished = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let watcher = std::thread::Builder::new()
                .name("auth-flow-deadline".into())
                .spawn_scoped(scope, || {
                    while !finished.load(Ordering::SeqCst) {
                        if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                            self.close();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                })
                .map_err(|_| Error::Platform)?;
            let result = work();
            let completed = Instant::now();
            let cancelled = cancel.load(Ordering::SeqCst);
            finished.store(true, Ordering::SeqCst);
            self.close();
            watcher.join().map_err(|_| Error::Platform)?;
            result.and_then(|value| {
                if cancelled {
                    Err(Error::Cancelled)
                } else if completed >= deadline {
                    Err(Error::TimedOut)
                } else {
                    Ok(value)
                }
            })
        })
    }

    pub(crate) fn wait_with_launcher(&self, timeout: Duration, cancel: &AtomicBool, launcher: Option<&Receiver<bool>>) -> Result<Callback> {
        let deadline = Instant::now().checked_add(timeout).ok_or(Error::TimedOut)?;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::TimedOut);
            }
            if launcher.is_some_and(|result| result.try_recv() == Ok(false)) {
                return Err(Error::Browser);
            }
            let incoming = {
                let listener = self.listener.lock().map_err(|_| Error::Platform)?;
                let Some(listener) = listener.as_ref() else {
                    return Err(if cancel.load(Ordering::SeqCst) { Error::Cancelled } else { Error::TimedOut });
                };
                listener.accept()
            };
            match incoming {
                Ok((stream, _)) => {
                    if let Some(callback) = self.serve(stream, deadline, cancel) {
                        return Ok(callback);
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => std::thread::sleep(POLL),
                Err(_) => return Err(Error::Platform),
            }
        }
    }

    fn serve(&self, mut stream: TcpStream, deadline: Instant, cancel: &AtomicBool) -> Option<Callback> {
        let parsed =
            read_head(&mut stream, deadline, cancel).ok_or(Error::InvalidCallback).and_then(|head| parse_callback(&head, self.state.expose()));
        match parsed {
            Ok(code) => Some(Callback { code, stream }),
            Err(_) => {
                self.note_invalid_callback();
                respond(&mut stream, "400 Bad Request", "This is not a valid Linchpin sign-in response.");
                None
            }
        }
    }
}

impl Callback {
    pub fn code(&self) -> &Secret {
        &self.code
    }

    /// Tells the browser the outcome and closes the connection.
    pub(crate) fn finish(mut self, signed_in: bool) {
        let text = if signed_in { "Signed in. Return to Linchpin." } else { "Sign-in did not complete. Return to Linchpin for details." };
        respond(&mut self.stream, if signed_in { "200 OK" } else { "400 Bad Request" }, text);
    }
}

fn read_head(stream: &mut TcpStream, flow_deadline: Instant, cancel: &AtomicBool) -> Option<Vec<u8>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(250))).ok()?;
    stream.set_write_timeout(Some(STRAY_BUDGET)).ok()?;
    let deadline = (Instant::now() + STRAY_BUDGET).min(flow_deadline);
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline && !cancel.load(Ordering::SeqCst) {
        match stream.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => {
                head.extend_from_slice(&buf[..n]);
                if head.len() > HEAD_LIMIT {
                    return None;
                }
                if head.windows(4).any(|w| w == b"\r\n\r\n") {
                    return Some(head);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => return None,
        }
    }
    None
}

fn respond(stream: &mut TcpStream, status: &str, text: &str) {
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// Parses an HTTP request head. Accepts only `GET /callback?code=<hex64>&state=<hex64>` whose state
/// equals `expected_state`; any other parameter, repeat or shape is `InvalidCallback`.
pub fn parse_callback(request: &[u8], expected_state: &str) -> Result<Secret> {
    let bad = Error::InvalidCallback;
    let head = std::str::from_utf8(request).map_err(|_| bad)?;
    let line = head.split("\r\n").next().ok_or(bad)?;
    let mut parts = line.split(' ');
    let (Some("GET"), Some(target), Some("HTTP/1.1" | "HTTP/1.0"), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(bad);
    };
    let query = target.strip_prefix("/callback?").ok_or(bad)?;
    if query.contains('#') {
        return Err(bad);
    }
    let (mut code, mut state) = (None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match key.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            _ => return Err(bad),
        };
        if slot.replace(Secret::new(value.into_owned())).is_some() {
            return Err(bad);
        }
    }
    let (code, state) = (code.ok_or(bad)?, state.ok_or(bad)?);
    if !is_hex64(code.expose()) || !is_hex64(state.expose()) || !same(state.expose(), expected_state) {
        return Err(bad);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn listener_closes_on_deadline_or_cancel_while_exchange_work_is_still_blocked() {
        for cancelling in [false, true] {
            let server = Server::parse("https://auth.localhost").unwrap();
            let pending = Pending::bind(&server).unwrap();
            let port = url::Url::parse(pending.redirect_uri()).unwrap().port().unwrap();
            let cancel = AtomicBool::new(false);
            let (entered, work_started) = channel();
            let (release, blocked_work) = channel();
            std::thread::scope(|scope| {
                let pending_ref = &pending;
                let cancel_ref = &cancel;
                let budget = if cancelling { Duration::from_secs(10) } else { Duration::from_millis(100) };
                let worker = scope.spawn(move || {
                    pending_ref.run_until(Instant::now() + budget, cancel_ref, || {
                        entered.send(()).unwrap();
                        blocked_work.recv().unwrap();
                        Ok(())
                    })
                });
                let started = work_started.recv_timeout(Duration::from_secs(2)).is_ok();
                if cancelling {
                    cancel.store(true, Ordering::SeqCst);
                }
                let observation_deadline = Instant::now() + Duration::from_secs(2);
                while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() && Instant::now() < observation_deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let closed_before_work_completed = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err();
                release.send(()).unwrap();
                assert_eq!(worker.join().unwrap().err(), Some(if cancelling { Error::Cancelled } else { Error::TimedOut }));
                assert!(started && closed_before_work_completed);
            });
        }
    }
}
