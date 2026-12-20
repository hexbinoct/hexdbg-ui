//! Live: drive the real hexdbg release binary against `corpus/Sample`.
//!
//! `cargo test -p dap-client -- --ignored` (add `--nocapture` to see every message). Needs
//! hexdbg built (`cd ../hexdbg/hexdbg && cargo build --release`, or `$HEXDBG_PATH`) and the
//! corpus built (`dotnet build corpus/Sample`). On the Mac the PATH `dotnet` is 8.0-only:
//! `export DOTNET_ROOT=$HOME/.dotnet PATH=$HOME/.dotnet:$PATH` first, since hexdbg finds
//! the `dotnet` that runs the program through them.
//!
//! These assert what hdbgui's panes read. Where hexdbg answers differently from what a
//! pane expects, the fix belongs in hexdbg, not here.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use dap_client::{Client, Error, Event, Incoming, Response, locate_hexdbg, requests};
use serde_json::{Value, json};

const T: Duration = Duration::from_secs(60);

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/Sample").canonicalize().unwrap()
}

fn program_cs() -> PathBuf {
    corpus().join("Program.cs")
}

fn dll() -> PathBuf {
    let dll = corpus().join("bin/Debug/net10.0/Sample.dll");
    assert!(dll.is_file(), "{} is not built: dotnet build corpus/Sample", dll.display());
    dll
}

/// The 1-based line carrying `// bp:NAME`.
fn line_of(marker: &str) -> i64 {
    let text = std::fs::read_to_string(program_cs()).unwrap();
    let tag = format!("// bp:{marker}");
    let index = text.lines().position(|l| l.trim_end().ends_with(&tag)).unwrap_or_else(|| panic!("no {tag} in Program.cs"));
    index as i64 + 1
}

struct Session {
    client: Client,
    events: Receiver<Incoming>,
    /// Every event seen, in order.
    seen: Vec<Event>,
    verbose: bool,
}

impl Session {
    fn start() -> Session {
        let hexdbg = locate_hexdbg().expect("no hexdbg: build ../hexdbg/hexdbg --release or set HEXDBG_PATH");
        let (client, events) = Client::spawn(&hexdbg, &[]).expect("spawn hexdbg");
        Session { client, events, seen: Vec::new(), verbose: std::env::var_os("DAP_CLIENT_VERBOSE").is_some() }
    }

    fn send(&self, command: &str, arguments: Value) -> dap_client::Pending {
        if self.verbose {
            eprintln!("<- {command} {arguments}");
        }
        self.client.request(command, arguments).unwrap()
    }

    fn answer(&self, pending: dap_client::Pending) -> Response {
        match pending.wait(T) {
            Ok(r) => {
                if self.verbose {
                    eprintln!("-> {} {}", r.command, r.body);
                }
                r
            }
            Err(Error::Failed(r)) => panic!("{} failed: {:?} {}", r.command, r.message, r.body),
            Err(e) => panic!("{e}"),
        }
    }

    fn req(&self, command: &str, arguments: Value) -> Response {
        let p = self.send(command, arguments);
        self.answer(p)
    }

    /// The next event called `name`; the ones before it are kept in `seen`.
    fn wait_event(&mut self, name: &str) -> Event {
        let deadline = Instant::now() + T;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Incoming::Event(e)) => {
                    if self.verbose {
                        eprintln!("-> event {} {}", e.event, e.body);
                    }
                    self.seen.push(e.clone());
                    if e.event == name {
                        return e;
                    }
                }
                Ok(Incoming::Closed { exit_code, stderr_tail }) => {
                    panic!("hexdbg exited ({exit_code:?}) waiting for {name}: {stderr_tail}")
                }
                Err(_) => panic!("no {name} event in {T:?}"),
            }
        }
    }

    /// The session's start: initialize, launch, `lines` bound in Program.cs, configurationDone,
    /// and the first stop. Returns the initialize body (capabilities) and the stopped body.
    fn launch_to_stop(&mut self, lines: &[i64]) -> (Value, Value, Value) {
        let caps = self.req("initialize", requests::initialize()).body;
        self.wait_event("initialized");
        let dll = dll();
        let launch = self.send("launch", requests::launch(dll.to_str().unwrap(), &[], Some(corpus().to_str().unwrap()), false));
        let lines: Vec<u32> = lines.iter().map(|&l| l as u32).collect();
        let bps = self.send("setBreakpoints", requests::set_breakpoints(program_cs().to_str().unwrap(), &lines));
        let done = self.send("configurationDone", requests::configuration_done());
        self.answer(launch);
        let bps = self.answer(bps).body;
        self.answer(done);
        let stopped = self.wait_event("stopped").body;
        (caps, bps, stopped)
    }

    fn top_frame(&self, thread: i64) -> Value {
        let st = self.req("stackTrace", requests::stack_trace(thread, 0, 20)).body;
        st["stackFrames"][0].clone()
    }

    fn locals(&self, frame_id: i64) -> Vec<Value> {
        let scopes = self.req("scopes", requests::scopes(frame_id)).body;
        let locals = &scopes["scopes"][0];
        let reference = locals["variablesReference"].as_i64().expect("a Locals scope");
        self.req("variables", requests::variables(reference)).body["variables"].as_array().unwrap().clone()
    }

    /// Continue to the end and disconnect; asserts the exit and the adapter's clean close.
    fn finish(mut self, thread: i64) -> Vec<Event> {
        self.req("continue", requests::thread(thread));
        let exited = self.wait_event("exited");
        assert_eq!(exited.body["exitCode"], 0);
        self.wait_event("terminated");
        self.req("disconnect", requests::disconnect(true));
        let deadline = Instant::now() + T;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Incoming::Closed { exit_code, .. }) => {
                    assert_eq!(exit_code, Some(0), "hexdbg ends cleanly after disconnect");
                    break;
                }
                Ok(Incoming::Event(e)) => self.seen.push(e),
                Err(_) => panic!("hexdbg did not exit after disconnect"),
            }
        }
        std::mem::take(&mut self.seen)
    }
}

fn var<'a>(vars: &'a [Value], name: &str) -> &'a Value {
    vars.iter().find(|v| v["name"] == name).unwrap_or_else(|| panic!("no local {name} in {vars:#?}"))
}

/// (value, type) of a local, as hexdbg spells them.
fn vt<'a>(vars: &'a [Value], name: &str) -> (&'a str, &'a str) {
    let v = var(vars, name);
    (v["value"].as_str().unwrap(), v["type"].as_str().unwrap_or(""))
}

#[test]
#[ignore = "live: needs hexdbg and corpus/Sample built"]
fn breakpoint_stack_locals_evaluate_memory_disassembly_step_exit() {
    let mut s = Session::start();
    let loop_line = line_of("loop");
    let (caps, bps, stopped) = s.launch_to_stop(&[loop_line]);

    // Capabilities the panes rely on.
    for cap in ["supportsConfigurationDoneRequest", "supportsReadMemoryRequest", "supportsDisassembleRequest"] {
        assert_eq!(caps[cap], true, "{cap} in {caps}");
    }

    let bp = &bps["breakpoints"][0];
    assert_eq!((bp["verified"].as_bool(), bp["line"].as_i64()), (Some(true), Some(loop_line)), "{bps}");

    assert_eq!(stopped["reason"], "breakpoint", "{stopped}");
    let thread = stopped["threadId"].as_i64().expect("threadId in stopped");

    let threads = s.req("threads", json!({})).body;
    assert!(threads["threads"].as_array().unwrap().iter().any(|t| t["id"] == thread), "{threads}");

    let frame = s.top_frame(thread);
    assert_eq!(frame["line"].as_i64(), Some(loop_line), "{frame}");
    assert!(frame["source"]["path"].as_str().unwrap().ends_with("Program.cs"), "{frame}");
    assert!(frame["name"].as_str().unwrap().contains("Main"), "{frame}");
    let frame_id = frame["id"].as_i64().unwrap();
    let ip = frame["instructionPointerReference"].as_str().expect("instructionPointerReference on the top frame").to_string();

    let vars = s.locals(frame_id);
    assert_eq!(vt(&vars, "count"), ("3", "int"));
    assert_eq!(vt(&vars, "big"), ("1234567890123", "long"));
    assert_eq!(vt(&vars, "ratio"), ("2.5", "double"));
    assert_eq!(vt(&vars, "name"), ("\"hexdbg\"", "string"));
    assert_eq!(vt(&vars, "flag"), ("true", "bool"));
    assert_eq!(vt(&vars, "i"), ("0", "int"));
    assert_eq!(vt(&vars, "total"), ("0", "int"));
    assert_eq!(vt(&vars, "maybe").0, "42");
    assert_eq!(vt(&vars, "nothing").0, "null");
    for compound in ["numbers", "list", "point", "size"] {
        assert!(var(&vars, compound)["variablesReference"].as_i64().unwrap() > 0, "{compound} expands");
    }
    let point = s.req("variables", requests::variables(var(&vars, "point")["variablesReference"].as_i64().unwrap())).body;
    let fields = point["variables"].as_array().unwrap();
    assert_eq!(vt(fields, "X").0, "7");
    assert_eq!(vt(fields, "Label").0, "\"origin\"");

    let eval = s.req("evaluate", requests::evaluate("numbers[1] + count", Some(frame_id), "watch")).body;
    assert_eq!(eval["result"], "23", "{eval}");

    // A refused evaluation is a failed response, carried to the caller as Failed.
    match s.client.request("evaluate", requests::evaluate("noSuchName", Some(frame_id), "watch")).unwrap().wait(T) {
        Err(Error::Failed(r)) => assert!(r.message.is_some() || !r.body.is_null(), "{r:?}"),
        other => panic!("{other:?}"),
    }

    // A local's memoryReference is where its value lives: for `count`, a stack slot.
    let count_ref = var(&vars, "count")["memoryReference"].as_str().expect("count has a memoryReference");
    let body = s.req("readMemory", requests::read_memory(count_ref, 0, 16)).body;
    let mem = requests::memory(&body).expect("a readMemory body");
    assert_eq!(Some(mem.address), requests::parse_address(count_ref), "{body}");
    assert_eq!((mem.data.len(), mem.unreadable), (16, 0), "{body}");
    assert_eq!(&mem.data[..4], &3i32.to_le_bytes(), "count's memory holds 3");
    // Unmapped memory is said to be unreadable, not filled in.
    let body = s.req("readMemory", requests::read_memory("0x0", 0, 16)).body;
    let null = requests::memory(&body).expect("a readMemory body");
    assert_eq!((null.data.len(), null.unreadable), (0, 16), "{body}");

    let dis = s.req("disassemble", requests::disassemble(&ip, 0, 8)).body;
    let instructions = dis["instructions"].as_array().expect("instructions");
    assert!(!instructions.is_empty(), "{dis}");
    let first = &instructions[0];
    assert!(first["instruction"].is_string(), "{dis}");
    assert_eq!(requests::parse_address(first["address"].as_str().unwrap()), requests::parse_address(&ip), "offset 0 is the frame's instruction");
    assert_eq!(first["line"].as_i64(), Some(loop_line), "{first}");

    s.req("next", requests::thread(thread));
    let step = s.wait_event("stopped").body;
    assert_eq!(step["reason"], "step", "{step}");
    let after = s.top_frame(thread);
    assert_ne!(after["line"].as_i64(), Some(loop_line), "next moved off the line: {after}");

    s.req("setBreakpoints", requests::set_breakpoints(program_cs().to_str().unwrap(), &[]));
    let seen = s.finish(thread);
    let stdout: String = seen
        .iter()
        .filter(|e| e.event == "output" && e.body["category"] == "stdout")
        .map(|e| e.body["output"].as_str().unwrap_or(""))
        .collect();
    assert!(stdout.contains("hexdbg 1234567890123 2.5 True 4 7 640 42  221"), "program output: {stdout:?}");
}

/// The debuggee's pids, by its dll path (never `dotnet` wholesale).
#[cfg(unix)]
fn debuggees() -> Vec<String> {
    let out = std::process::Command::new("pgrep").arg("-f").arg(dll()).output().unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().map(str::to_string).collect()
}

/// KNOWN HEXDBG GAP (2026-12-20, at the pinned commit): this fails. A stopped debuggee
/// outlives its adapter however the adapter ends -- SIGKILL (this test), SIGTERM, or its
/// stdin closing (it exits 0 at once and leaves the program). A UI that crashes, or is
/// closed without a `disconnect`, strands the program. The fix belongs in hexdbg; this test
/// is the evidence and stays red until then. `cargo test -- --ignored --skip known_gap`
/// runs the rest.
#[cfg(unix)]
#[test]
#[ignore = "live: needs the hexdbg release binary (fixed in hexdbg ace19c9: a watchdog ends the program)"]
fn kill_takes_the_debuggee_with_it() {
    // Only this test's debuggee: another session (hdbgui's tests) may run the same dll.
    let before = debuggees();
    let ours = || debuggees().into_iter().filter(|p| !before.contains(p)).collect::<Vec<_>>();
    let mut s = Session::start();
    let (_, _, _stopped) = s.launch_to_stop(&[line_of("loop")]);
    assert!(!ours().is_empty(), "the debuggee runs, stopped");
    s.client.kill();
    match s.events.recv_timeout(T) {
        Ok(Incoming::Closed { .. }) => {}
        other => {
            // Drain to Closed: events queued before the kill come first.
            let mut last = other;
            while let Ok(Incoming::Event(_)) = last {
                last = s.events.recv_timeout(T);
            }
            assert!(matches!(last, Ok(Incoming::Closed { .. })), "{last:?}");
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut left = ours();
    while !left.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        left = ours();
    }
    for pid in &left {
        let _ = std::process::Command::new("kill").arg("-9").arg(pid).status();
    }
    assert!(left.is_empty(), "the debuggee outlived its killed adapter: {left:?} (killed now)");
}

#[test]
#[ignore = "live: needs hexdbg and corpus/Sample built"]
fn a_stop_two_calls_deep_shows_the_whole_stack() {
    let mut s = Session::start();
    let inner = line_of("inner");
    let (_, _, stopped) = s.launch_to_stop(&[inner]);
    let thread = stopped["threadId"].as_i64().unwrap();
    let st = s.req("stackTrace", requests::stack_trace(thread, 0, 20)).body;
    let frames = st["stackFrames"].as_array().unwrap();
    let names: Vec<&str> = frames.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert!(names.len() >= 3, "{names:?}");
    assert!(names[0].contains("Inner") && names[1].contains("Outer") && names[2].contains("Main"), "{names:?}");
    assert_eq!(frames[1]["line"].as_i64(), Some(line_of("outer") + 1), "Outer is at its call to Inner");
    assert_eq!(frames[2]["line"].as_i64(), Some(line_of("call")), "Main is at its call to Outer");

    // A caller's locals, through its own frame id.
    let outer = s.locals(frames[1]["id"].as_i64().unwrap());
    assert_eq!(vt(&outer, "doubled").0, "120");
    assert_eq!(vt(&outer, "value").0, "60");

    s.req("stepOut", requests::thread(thread));
    let out = s.wait_event("stopped").body;
    assert_eq!(out["reason"], "step", "{out}");
    let top = s.top_frame(thread);
    assert!(top["name"].as_str().unwrap().contains("Outer"), "{top}");

    s.req("setBreakpoints", requests::set_breakpoints(program_cs().to_str().unwrap(), &[]));
    s.finish(thread);
}
