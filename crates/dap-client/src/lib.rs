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

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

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

/// One running adapter.
pub struct Client {
    _private: (),
}

impl Client {
    /// Start `program` (the hexdbg binary) with `args`, speaking DAP on its stdio.
    pub fn spawn(program: &Path, args: &[&str]) -> Result<(Client, Receiver<Incoming>)> {
        let _ = (program, args);
        todo!()
    }

    /// Called from the reader thread after every message it routes.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        let _ = waker;
        todo!()
    }

    /// Send a request; never blocks on the answer.
    pub fn request(&self, command: &str, arguments: Value) -> Result<Pending> {
        let _ = (command, arguments);
        todo!()
    }

    /// Kill the adapter if it is still running (the debuggee goes with it). Idempotent;
    /// also done on drop. A clean end is a `disconnect` request first.
    pub fn kill(&self) {
        todo!()
    }
}

/// A request's answer, not yet arrived.
pub struct Pending {
    _private: (),
}

impl Pending {
    pub fn seq(&self) -> i64 {
        todo!()
    }

    /// The answer, if it has arrived: `Some(Ok)` for `success: true`, `Some(Err(Failed))`
    /// for `success: false`, `Some(Err(Closed))` if the adapter exited first. Each
    /// `Pending` yields its answer once; afterwards `None`.
    pub fn try_take(&mut self) -> Option<Result<Response>> {
        todo!()
    }

    /// Block until the answer arrives or `timeout` passes. For tests and tools, not the UI.
    pub fn wait(self, timeout: Duration) -> Result<Response> {
        let _ = timeout;
        todo!()
    }
}

/// Where the hexdbg binary is, in order: `$HEXDBG_PATH`; `hexdbg[.exe]` beside the current
/// executable (the shipped layout, dbgshim beside it); the sibling checkout's
/// `../hexdbg/hexdbg/target/release/hexdbg[.exe]` relative to this workspace (development).
pub fn locate_hexdbg() -> Option<PathBuf> {
    todo!()
}
