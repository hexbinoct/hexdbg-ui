//! A DAP client for the `hexdbg` adapter, run as a subprocess over stdio.
//!
//! hexdbg-ui's whole contract with hexdbg is this protocol and a pinned binary
//! (`hexdbg.pin` at the repo root). Nothing here knows hexdbg's internals; anything the UI
//! needs that DAP does not carry is added to hexdbg as a capability, never worked around here.
//!
//! **Threading.** [`Client::spawn`] starts the adapter and one reader thread. The reader
//! routes each response to the [`Pending`] its request returned and each event to the
//! event [`Receiver`]; it calls the waker (if set) after every message, so a UI can
//! `request_repaint` and never block its frame. Nothing in this crate blocks the caller
//! except [`Pending::wait`], which is for tests and tools.
//!
//! **Reverse requests** (`runInTerminal`, `startDebugging`) are answered by the reader
//! with `success: false`; `initialize` must not claim either capability.
//!
//! THIS FILE'S PUBLIC API IS THE CONTRACT the `hdbgui` crate is written against. Change a
//! signature only together with its callers.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;

pub mod requests;

/// A response, as the adapter sent it.
#[derive(Debug, Clone)]
pub struct Response {
    pub request_seq: i64,
    pub command: String,
    pub success: bool,
    /// The adapter's `message` (on failure, the short reason).
    pub message: Option<String>,
    /// `body`, or `Value::Null` when absent. On failure DAP may carry `body.error`.
    pub body: Value,
}

/// An event, as the adapter sent it.
#[derive(Debug, Clone)]
pub struct Event {
    pub event: String,
    pub body: Value,
}

/// What arrives on the event channel.
#[derive(Debug, Clone)]
pub enum Incoming {
    Event(Event),
    /// The adapter's stdout closed (it exited or crashed). `stderr_tail` is the last few
    /// KiB it wrote to stderr, for showing the user why. Every outstanding [`Pending`]
    /// resolves to [`Error::Closed`] at the same moment.
    Closed { exit_code: Option<i32>, stderr_tail: String },
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The adapter exited before answering.
    Closed,
    /// [`Pending::wait`] gave up.
    Timeout,
    /// The adapter answered `success: false`.
    Failed(Response),
    /// A frame that is not valid DAP (bad header, bad JSON). Fatal: the reader stops.
    Protocol(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Closed => f.write_str("the adapter exited"),
            Error::Timeout => f.write_str("no response in time"),
            Error::Failed(r) => write!(f, "{} failed: {}", r.command, r.message.as_deref().unwrap_or("")),
            Error::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// How much of the adapter's stderr [`Incoming::Closed`] keeps.
const STDERR_TAIL: usize = 8 * 1024;
/// A frame larger than this is not DAP from hexdbg; refusing it bounds what a corrupt
/// header can make the reader allocate.
const MAX_FRAME: usize = 256 * 1024 * 1024;
/// After stdout closes: how long to wait for the process to be reapable, and for its stderr
/// to drain, before reporting what is known. A grandchild holding stderr open must not stall
/// the report.
const EXIT_GRACE: Duration = Duration::from_secs(2);
const STDERR_GRACE: Duration = Duration::from_millis(500);

type Waker = Arc<dyn Fn() + Send + Sync>;
type Answer = Sender<Result<Response>>;

/// The write half: the adapter's stdin and the seq counter, under one lock so seq order is
/// wire order.
struct Wire {
    out: Option<Box<dyn Write + Send>>,
    next_seq: i64,
}

/// Why the reader stopped; every request outstanding then, or sent afterwards, gets this.
#[derive(Clone)]
enum Ended {
    Closed,
    Protocol(String),
}

impl Ended {
    fn error(&self) -> Error {
        match self {
            Ended::Closed => Error::Closed,
            Ended::Protocol(m) => Error::Protocol(m.clone()),
        }
    }
}

#[derive(Default)]
struct Table {
    waiting: HashMap<i64, Answer>,
    ended: Option<Ended>,
}

struct Shared {
    wire: Mutex<Wire>,
    table: Mutex<Table>,
    waker: Mutex<Option<Waker>>,
    child: Mutex<Option<Child>>,
}

/// A poisoned lock here only means another thread panicked mid-update of plain data;
/// carrying on is better than cascading the panic into the UI.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn wake(&self) {
        let waker = lock(&self.waker).clone();
        if let Some(w) = waker {
            w();
        }
    }

    /// Frame `msg` (seq added) onto the wire. `register` runs under the wire lock with the
    /// seq taken, before the bytes go out, so a response can never beat its registration.
    fn send(&self, mut msg: Value, register: impl FnOnce(i64) -> Result<()>) -> Result<i64> {
        let mut wire = lock(&self.wire);
        let seq = wire.next_seq;
        let Some(out) = wire.out.as_mut() else {
            return Err(lock(&self.table).ended.as_ref().map_or(Error::Closed, Ended::error));
        };
        msg["seq"] = Value::from(seq);
        register(seq)?;
        let bytes = encode(&msg);
        let written = out.write_all(&bytes).and_then(|()| out.flush());
        wire.next_seq += 1;
        written.map(|()| seq).map_err(Error::Io)
    }
}

/// One running adapter.
pub struct Client {
    shared: Arc<Shared>,
}

impl Client {
    /// Start `program` (the hexdbg binary) with `args`, speaking DAP on its stdio.
    pub fn spawn(program: &Path, args: &[&str]) -> Result<(Client, Receiver<Incoming>)> {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // A GUI process starting a console program gets it a console window of its own
            // unless told not to. The adapter's stdio is ours; it needs no console.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        start(Box::new(stdin), Box::new(stdout), Some(Box::new(stderr)), Some(child))
    }

    /// Called from the reader thread after every message it routes.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        *lock(&self.shared.waker) = Some(Arc::new(waker));
    }

    /// Send a request; never blocks on the answer.
    ///
    /// After the adapter has gone this is `Err(Closed)` (or the protocol error that stopped
    /// the reader); a request that was outstanding when it went resolves to the same.
    pub fn request(&self, command: &str, arguments: Value) -> Result<Pending> {
        let (tx, rx) = mpsc::channel();
        let msg = serde_json::json!({ "type": "request", "command": command, "arguments": arguments });
        let shared = &self.shared;
        let registered = std::cell::Cell::new(None);
        let sent = shared.send(msg, |seq| {
            let mut table = lock(&shared.table);
            if let Some(ended) = &table.ended {
                return Err(ended.error());
            }
            table.waiting.insert(seq, tx);
            registered.set(Some(seq));
            Ok(())
        });
        match sent {
            Ok(seq) => Ok(Pending { seq, rx: Some(rx) }),
            Err(e) => {
                // Registered but not sent: forget it. (A write that failed because the
                // adapter died is also seen by the reader, which resolves the rest.)
                if let Some(seq) = registered.get() {
                    lock(&shared.table).waiting.remove(&seq);
                }
                Err(e)
            }
        }
    }

    /// Kill the adapter if it is still running (the debuggee goes with it). Idempotent;
    /// also done on drop. A clean end is a `disconnect` request first.
    pub fn kill(&self) {
        // The process first: a write blocked on a full pipe holds the wire lock, and only
        // the adapter's death releases it.
        if let Some(child) = lock(&self.shared.child).as_mut() {
            let _ = child.kill();
        }
        lock(&self.shared.wire).out = None;
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Wire the halves up and start the reader (and, with a stderr, its drain). Shared by
/// [`Client::spawn`] and the in-process tests.
fn start(
    stdin: Box<dyn Write + Send>,
    stdout: Box<dyn Read + Send>,
    stderr: Option<Box<dyn Read + Send>>,
    child: Option<Child>,
) -> Result<(Client, Receiver<Incoming>)> {
    let shared = Arc::new(Shared {
        wire: Mutex::new(Wire { out: Some(stdin), next_seq: 1 }),
        table: Mutex::new(Table::default()),
        waker: Mutex::new(None),
        child: Mutex::new(child),
    });
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (drained_tx, drained_rx) = mpsc::channel::<()>();
    if let Some(mut stderr) = stderr {
        let tail = tail.clone();
        std::thread::Builder::new().name("dap-client-stderr".into()).spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut t = lock(&tail);
                        t.extend_from_slice(&buf[..n]);
                        if t.len() > STDERR_TAIL {
                            let cut = t.len() - STDERR_TAIL;
                            t.drain(..cut);
                        }
                    }
                }
            }
            let _ = drained_tx.send(());
        })?;
    } else {
        drop(drained_tx);
    }
    let (events_tx, events_rx) = mpsc::channel();
    {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("dap-client-reader".into())
            .spawn(move || reader(shared, BufReader::new(stdout), events_tx, tail, drained_rx))?;
    }
    Ok((Client { shared }, events_rx))
}

fn reader(
    shared: Arc<Shared>,
    mut input: impl BufRead,
    events: Sender<Incoming>,
    tail: Arc<Mutex<Vec<u8>>>,
    drained: Receiver<()>,
) {
    let ended = loop {
        match read_frame(&mut input) {
            Ok(Some(msg)) => {
                route(&shared, msg, &events);
                shared.wake();
            }
            Ok(None) => break Ended::Closed,
            Err(Error::Protocol(m)) => break Ended::Protocol(m),
            Err(_) => break Ended::Closed,
        }
    };
    // Every outstanding request gets its answer now.
    let waiting = {
        let mut table = lock(&shared.table);
        table.ended = Some(ended.clone());
        std::mem::take(&mut table.waiting)
    };
    for (_, answer) in waiting {
        let _ = answer.send(Err(ended.error()));
    }
    lock(&shared.wire).out = None;
    if matches!(ended, Ended::Protocol(_)) {
        // The stream cannot be resynchronised; the adapter would only run on unheard.
        if let Some(child) = lock(&shared.child).as_mut() {
            let _ = child.kill();
        }
    }
    shared.wake();
    let exit_code = wait_exit(&shared);
    let _ = drained.recv_timeout(STDERR_GRACE);
    let stderr_tail = tail_text(&lock(&tail));
    let _ = events.send(Incoming::Closed { exit_code, stderr_tail });
    shared.wake();
}

/// The exit code once the process can be reaped, within [`EXIT_GRACE`]. `None` when it was
/// killed by a signal, did not exit in time, or there is no process (tests).
fn wait_exit(shared: &Shared) -> Option<i32> {
    let deadline = Instant::now() + EXIT_GRACE;
    loop {
        match lock(&shared.child).as_mut().map(|c| c.try_wait()) {
            None | Some(Err(_)) => return None,
            Some(Ok(Some(status))) => return status.code(),
            Some(Ok(None)) => {}
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The kept bytes as text, starting at a character boundary.
fn tail_text(bytes: &[u8]) -> String {
    let start = bytes.iter().take(4).position(|b| b & 0xC0 != 0x80).unwrap_or(0);
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

fn route(shared: &Shared, msg: Value, events: &Sender<Incoming>) {
    match msg["type"].as_str() {
        Some("response") => {
            let response = Response {
                request_seq: msg["request_seq"].as_i64().unwrap_or(-1),
                command: msg["command"].as_str().unwrap_or("").to_string(),
                success: msg["success"].as_bool().unwrap_or(false),
                message: msg["message"].as_str().map(str::to_string),
                body: msg.get("body").cloned().unwrap_or(Value::Null),
            };
            let answer = lock(&shared.table).waiting.remove(&response.request_seq);
            if let Some(answer) = answer {
                let result = if response.success { Ok(response) } else { Err(Error::Failed(response)) };
                // The caller may have dropped its Pending; that is not an error.
                let _ = answer.send(result);
            }
        }
        Some("event") => {
            let event = Event {
                event: msg["event"].as_str().unwrap_or("").to_string(),
                body: msg.get("body").cloned().unwrap_or(Value::Null),
            };
            let _ = events.send(Incoming::Event(event));
        }
        Some("request") => {
            // A reverse request (`runInTerminal`, `startDebugging`, anything else): hdbgui
            // claims none, so each is refused.
            let command = msg["command"].as_str().unwrap_or("").to_string();
            let reply = serde_json::json!({
                "type": "response",
                "request_seq": msg["seq"],
                "command": command,
                "success": false,
                "message": format!("hdbgui does not support the reverse request '{command}'"),
            });
            let _ = shared.send(reply, |_| Ok(()));
        }
        _ => {}
    }
}

/// One message framed for the wire.
fn encode(msg: &Value) -> Vec<u8> {
    let body = msg.to_string();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

/// Read one framed message. `Ok(None)` is the end of the stream, including one cut off
/// inside a message (the adapter died writing it; the stderr tail says why). A header that
/// is not DAP, or a body that is not a JSON object, is `Err(Protocol)`.
fn read_frame(input: &mut impl BufRead) -> Result<Option<Value>> {
    let mut length: Option<usize> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 || line.last() != Some(&b'\n') {
            return Ok(None);
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| Error::Protocol("a header line that is not UTF-8".into()))?
            .trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            match length {
                Some(_) => break,
                None => return Err(Error::Protocol("a header block without Content-Length".into())),
            }
        }
        let Some((name, value)) = text.split_once(':') else {
            return Err(Error::Protocol(format!("a header line without a colon: {:?}", clip(text))));
        };
        if name.trim().eq_ignore_ascii_case("Content-Length") {
            let n: usize = value
                .trim()
                .parse()
                .map_err(|_| Error::Protocol(format!("Content-Length is not a number: {:?}", clip(value))))?;
            if n > MAX_FRAME {
                return Err(Error::Protocol(format!("Content-Length {n} is past the {MAX_FRAME}-byte limit")));
            }
            length = Some(n);
        }
    }
    let mut body = vec![0u8; length.unwrap_or(0)];
    if let Err(e) = input.read_exact(&mut body) {
        return if e.kind() == io::ErrorKind::UnexpectedEof { Ok(None) } else { Err(e.into()) };
    }
    let value: Value =
        serde_json::from_slice(&body).map_err(|e| Error::Protocol(format!("a body that is not JSON ({e})")))?;
    if !value.is_object() {
        return Err(Error::Protocol("a body that is not a JSON object".into()));
    }
    Ok(Some(value))
}

fn clip(s: &str) -> String {
    s.chars().take(80).collect()
}

/// A request's answer, not yet arrived.
pub struct Pending {
    seq: i64,
    rx: Option<Receiver<Result<Response>>>,
}

impl Pending {
    pub fn seq(&self) -> i64 {
        self.seq
    }

    /// The answer, if it has arrived: `Some(Ok)` for `success: true`, `Some(Err(Failed))`
    /// for `success: false`, `Some(Err(Closed))` if the adapter exited first. Each
    /// `Pending` yields its answer once; afterwards `None`.
    pub fn try_take(&mut self) -> Option<Result<Response>> {
        let rx = self.rx.as_ref()?;
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Error::Closed),
        };
        self.rx = None;
        Some(answer)
    }

    /// Block until the answer arrives or `timeout` passes. For tests and tools, not the UI.
    pub fn wait(self, timeout: Duration) -> Result<Response> {
        let Some(rx) = self.rx else {
            return Err(Error::Closed);
        };
        match rx.recv_timeout(timeout) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Closed),
        }
    }
}

/// Where the hexdbg binary is, in order: `$HEXDBG_PATH`; `hexdbg[.exe]` beside the current
/// executable (the shipped layout, dbgshim beside it); the sibling checkout's
/// `../hexdbg/hexdbg/target/release/hexdbg[.exe]` relative to this workspace (development).
pub fn locate_hexdbg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "hexdbg.exe" } else { "hexdbg" };
    let from_env = std::env::var_os("HEXDBG_PATH").map(PathBuf::from);
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join(name)));
    // CARGO_MANIFEST_DIR is crates/dap-client; three up is the directory holding both repos.
    let sibling = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../hexdbg/hexdbg/target/release").join(name);
    [from_env, beside, Some(sibling)]
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
        .map(|p| p.canonicalize().unwrap_or(p))
}

#[cfg(test)]
mod tests;
