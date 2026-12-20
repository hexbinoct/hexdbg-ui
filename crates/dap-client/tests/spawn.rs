//! `Client::spawn` over a real child process: this binary, re-run as a fake adapter.
//!
//! `harness = false` (Cargo.toml) because libtest writes to stdout, and the child's stdout is
//! the DAP stream. Run with `cargo test`; each case prints its name and panics on failure.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use dap_client::{Client, Error, Incoming};
use serde_json::{Value, json};

const T: Duration = Duration::from_secs(10);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--fake-adapter") {
        fake_adapter();
        return;
    }
    if args.iter().any(|a| a == "--list") {
        return;
    }
    let cases: &[(&str, fn())] = &[
        ("round_trip_with_events_and_waker", round_trip_with_events_and_waker),
        ("a_crash_reports_exit_code_and_stderr_tail", a_crash_reports_exit_code_and_stderr_tail),
        ("kill_resolves_outstanding_and_is_idempotent", kill_resolves_outstanding_and_is_idempotent),
        ("drop_kills", drop_kills),
        ("a_missing_program_is_io", a_missing_program_is_io),
    ];
    for (name, case) in cases {
        print!("test {name} ... ");
        std::io::stdout().flush().unwrap();
        case();
        println!("ok");
    }
    println!("\ntest result: ok. {} passed", cases.len());
}

fn me() -> std::path::PathBuf {
    std::env::current_exe().unwrap()
}

fn spawn() -> (Client, Receiver<Incoming>) {
    Client::spawn(&me(), &["--fake-adapter"]).expect("spawn the fake adapter")
}

fn closed(events: &Receiver<Incoming>) -> (Option<i32>, String) {
    loop {
        match events.recv_timeout(T).expect("Closed within the timeout") {
            Incoming::Closed { exit_code, stderr_tail } => return (exit_code, stderr_tail),
            Incoming::Event(_) => {}
        }
    }
}

fn round_trip_with_events_and_waker() {
    let (client, events) = spawn();
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    client.set_waker(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    let r = client.request("echo", json!({ "text": "héllo 😀" })).unwrap().wait(T).unwrap();
    assert!(r.success);
    assert_eq!(r.body["echo"]["text"], "héllo 😀");
    match events.recv_timeout(T).unwrap() {
        Incoming::Event(e) => assert_eq!((e.event.as_str(), e.body["output"].as_str()), ("output", Some("echo\n"))),
        other => panic!("{other:?}"),
    }
    match client.request("fail", json!({})).unwrap().wait(T) {
        Err(Error::Failed(r)) => assert_eq!(r.message.as_deref(), Some("asked to fail")),
        other => panic!("{other:?}"),
    }
    // The fake sends a reverse request and reports what it was answered.
    client.request("reverse", json!({})).unwrap().wait(T).unwrap();
    let answer = loop {
        match events.recv_timeout(T).unwrap() {
            Incoming::Event(e) if e.event == "reverseAnswer" => break e.body,
            Incoming::Event(_) => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!((answer["success"].as_bool(), answer["command"].as_str()), (Some(false), Some("runInTerminal")));
    assert!(woken.load(Ordering::SeqCst) >= 4);
}

fn a_crash_reports_exit_code_and_stderr_tail() {
    let (client, events) = spawn();
    let hung = client.request("hang", json!({})).unwrap();
    let _ = client.request("crash", json!({})).unwrap();
    assert!(matches!(hung.wait(T), Err(Error::Closed)));
    let (code, tail) = closed(&events);
    assert_eq!(code, Some(3));
    assert!(tail.ends_with("THE END\n"), "{:?}", &tail[tail.len().saturating_sub(40)..]);
    assert!(tail.len() <= 8 * 1024 && tail.len() > 7 * 1024, "kept {} bytes", tail.len());
    assert!(matches!(client.request("late", json!({})), Err(Error::Closed)));
}

fn kill_resolves_outstanding_and_is_idempotent() {
    let (client, events) = spawn();
    let hung = client.request("hang", json!({})).unwrap();
    client.kill();
    client.kill();
    assert!(matches!(hung.wait(T), Err(Error::Closed)));
    let (code, _) = closed(&events);
    if cfg!(unix) {
        assert_eq!(code, None, "killed by a signal");
    }
    client.kill();
}

fn drop_kills() {
    let (client, events) = spawn();
    let _ = client.request("hang", json!({})).unwrap();
    drop(client);
    let _ = closed(&events);
}

fn a_missing_program_is_io() {
    match Client::spawn(Path::new("/no/such/hexdbg"), &[]) {
        Err(Error::Io(_)) => {}
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("spawned nothing"),
    }
}

// ---- the fake adapter ----

fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Content-Length:") {
            length = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn write(out: &mut impl Write, v: Value) {
    let body = v.to_string();
    write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    out.flush().unwrap();
}

fn fake_adapter() {
    let mut input = BufReader::new(std::io::stdin());
    let mut out = std::io::stdout();
    let mut seq = 1000;
    let mut next = || {
        seq += 1;
        seq
    };
    let mut reverse_seq = None;
    while let Some(msg) = read(&mut input) {
        if msg["type"] == "response" && Some(msg["request_seq"].as_i64().unwrap_or(-1)) == reverse_seq {
            write(&mut out, json!({ "type": "event", "seq": next(), "event": "reverseAnswer", "body": msg }));
            continue;
        }
        let reply = |success: bool, body: Value, message: Option<&str>| {
            let mut r = json!({ "type": "response", "request_seq": msg["seq"], "command": msg["command"], "success": success, "body": body });
            if let Some(m) = message {
                r["message"] = json!(m);
            }
            r
        };
        match msg["command"].as_str().unwrap_or("") {
            "hang" => {}
            "crash" => {
                let mut err = std::io::stderr();
                for _ in 0..400 {
                    err.write_all(b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijk\n").unwrap();
                }
                err.write_all(b"THE END\n").unwrap();
                std::process::exit(3);
            }
            "fail" => {
                let mut r = reply(false, json!({}), Some("asked to fail"));
                r["seq"] = json!(next());
                write(&mut out, r);
            }
            "reverse" => {
                let mut r = reply(true, json!({}), None);
                r["seq"] = json!(next());
                write(&mut out, r);
                let s = next();
                reverse_seq = Some(s);
                write(&mut out, json!({ "type": "request", "seq": s, "command": "runInTerminal", "arguments": { "args": ["x"] } }));
            }
            _ => {
                write(&mut out, json!({ "type": "event", "seq": next(), "event": "output", "body": { "category": "console", "output": "echo\n" } }));
                let mut r = reply(true, json!({ "echo": msg["arguments"] }), None);
                r["seq"] = json!(next());
                write(&mut out, r);
            }
        }
    }
}
