#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use deepthought::app::{BackendError, Clock, ModelEntry, ModelState, RouterBackend, Snapshot};

pub fn entry(id: &str, state: ModelState) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        aliases: Vec::new(),
        state,
        failed: false,
        exit_code: None,
    }
}

pub fn failed_entry(id: &str, exit_code: i64) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        aliases: Vec::new(),
        state: ModelState::Unloaded,
        failed: true,
        exit_code: Some(exit_code),
    }
}

pub fn with_alias(mut model: ModelEntry, alias: &str) -> ModelEntry {
    model.aliases.push(alias.to_owned());
    model
}

pub fn snap(entries: Vec<ModelEntry>) -> Snapshot {
    Snapshot::new(entries)
}

pub fn simple_snap(entries: &[(&str, ModelState)]) -> Snapshot {
    Snapshot::new(
        entries
            .iter()
            .map(|(id, state)| entry(id, state.clone()))
            .collect(),
    )
}

#[derive(Debug)]
pub struct FakeClock {
    now: Cell<Duration>,
}

impl FakeClock {
    pub fn new() -> Self {
        Self {
            now: Cell::new(Duration::ZERO),
        }
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        self.now.get()
    }

    fn sleep(&self, duration: Duration) {
        self.now.set(self.now.get() + duration);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Fetch,
    Load(String),
    Unload(String),
    Reload,
}

type FetchResult = Result<Snapshot, BackendError>;
type ActionResult = Result<(), BackendError>;

/// Skriptbarer FakeRouter ohne HTTP, GPU oder Produktivdienst.
pub struct FakeRouter {
    fetches: RefCell<VecDeque<FetchResult>>,
    fallback_fetch: RefCell<Option<FetchResult>>,
    loads: RefCell<VecDeque<ActionResult>>,
    unloads: RefCell<VecDeque<ActionResult>>,
    reloads: RefCell<VecDeque<FetchResult>>,
    calls: RefCell<Vec<Call>>,
}

impl FakeRouter {
    pub fn new() -> Self {
        Self {
            fetches: RefCell::new(VecDeque::new()),
            fallback_fetch: RefCell::new(None),
            loads: RefCell::new(VecDeque::new()),
            unloads: RefCell::new(VecDeque::new()),
            reloads: RefCell::new(VecDeque::new()),
            calls: RefCell::new(Vec::new()),
        }
    }

    pub fn fetch(self, snapshot: Snapshot) -> Self {
        self.fetches.borrow_mut().push_back(Ok(snapshot));
        self
    }

    pub fn fetch_error(self, error: BackendError) -> Self {
        self.fetches.borrow_mut().push_back(Err(error));
        self
    }

    pub fn fallback_fetch(self, snapshot: Snapshot) -> Self {
        *self.fallback_fetch.borrow_mut() = Some(Ok(snapshot));
        self
    }

    pub fn fallback_fetch_error(self, error: BackendError) -> Self {
        *self.fallback_fetch.borrow_mut() = Some(Err(error));
        self
    }

    pub fn load_ok(self) -> Self {
        self.loads.borrow_mut().push_back(Ok(()));
        self
    }

    pub fn load_error(self, error: BackendError) -> Self {
        self.loads.borrow_mut().push_back(Err(error));
        self
    }

    pub fn unload_ok(self) -> Self {
        self.unloads.borrow_mut().push_back(Ok(()));
        self
    }

    pub fn unload_error(self, error: BackendError) -> Self {
        self.unloads.borrow_mut().push_back(Err(error));
        self
    }

    pub fn reload(self, result: FetchResult) -> Self {
        self.reloads.borrow_mut().push_back(result);
        self
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    pub fn state_calls(&self) -> Vec<Call> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| !matches!(call, Call::Fetch))
            .cloned()
            .collect()
    }

    pub fn fetch_count(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, Call::Fetch))
            .count()
    }
}

impl RouterBackend for FakeRouter {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        self.calls.borrow_mut().push(Call::Fetch);
        if let Some(result) = self.fetches.borrow_mut().pop_front() {
            return result;
        }
        self.fallback_fetch
            .borrow()
            .clone()
            .expect("FakeRouter: unerwartete zusätzliche Statusabfrage ohne Skript")
    }

    fn reload_models(&self) -> Result<Snapshot, BackendError> {
        self.calls.borrow_mut().push(Call::Reload);
        self.reloads
            .borrow_mut()
            .pop_front()
            .expect("FakeRouter: unerwartetes Neueinlesen ohne Skript")
    }

    fn load_model(&self, model_id: &str) -> Result<(), BackendError> {
        self.calls
            .borrow_mut()
            .push(Call::Load(model_id.to_owned()));
        self.loads
            .borrow_mut()
            .pop_front()
            .expect("FakeRouter: unerwarteter Ladeaufruf ohne Skript")
    }

    fn unload_model(&self, model_id: &str) -> Result<(), BackendError> {
        self.calls
            .borrow_mut()
            .push(Call::Unload(model_id.to_owned()));
        self.unloads
            .borrow_mut()
            .pop_front()
            .expect("FakeRouter: unerwarteter Entladeaufruf ohne Skript")
    }
}

#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn json_body(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("Stub-Anfragekörper ist kein JSON")
    }
}

#[derive(Debug, Clone)]
pub struct StubResponse {
    pub status: u16,
    pub content_type: String,
    pub body: String,
    pub delay: Duration,
    pub headers: BTreeMap<String, String>,
}

impl StubResponse {
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "application/json".to_owned(),
            body: body.into(),
            delay: Duration::ZERO,
            headers: BTreeMap::new(),
        }
    }

    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain; version=0.0.4".to_owned(),
            body: body.into(),
            delay: Duration::ZERO,
            headers: BTreeMap::new(),
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.insert(name.to_owned(), value.into());
        self
    }

    pub fn delayed(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Lokaler synthetischer HTTP-Stub auf 127.0.0.1 mit genau einem Worker.
pub struct StubServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    pub fn start(responses: Vec<StubResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("Stub konnte nicht binden");
        listener
            .set_nonblocking(true)
            .expect("Stub konnte nicht auf nonblocking gestellt werden");
        let addr = listener.local_addr().expect("Stub-Adresse fehlt");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let responses = Arc::new(Mutex::new(VecDeque::from(responses)));

        let thread_requests = Arc::clone(&requests);
        let thread_stop = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let request = read_request(&stream);
                        thread_requests.lock().unwrap().push(request);
                        let response = responses.lock().unwrap().pop_front().unwrap_or_else(|| {
                            StubResponse::json(
                                500,
                                r#"{"error":{"message":"unerwartete Stub-Anfrage"}}"#,
                            )
                        });
                        if !response.delay.is_zero() {
                            thread::sleep(response.delay);
                        }
                        let _ = write_response(stream, &response);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn wait_for_request_count(&self, expected: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while self.requests.lock().unwrap().len() < expected {
            assert!(
                std::time::Instant::now() < deadline,
                "Stub hat {expected} Anfragen nicht innerhalb des Zeitlimits erhalten"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &TcpStream) -> RecordedRequest {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let clone = match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => {
            return RecordedRequest {
                method: String::new(),
                path: String::new(),
                headers: BTreeMap::new(),
                body: String::new(),
            };
        }
    };
    let mut reader = BufReader::new(clone);

    let mut request_line = String::new();
    let _ = reader.read_line(&mut request_line);
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();

    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0_u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }

    RecordedRequest {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

fn write_response(mut stream: TcpStream, response: &StubResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let body = response.body.as_bytes();
    write!(
        stream,
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        reason,
        response.content_type,
        body.len()
    )?;
    for (name, value) in &response.headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    write!(stream, "\r\n")?;
    stream.write_all(body)?;
    stream.flush()
}
