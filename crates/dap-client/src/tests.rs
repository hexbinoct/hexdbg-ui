//! Framing and routing, against in-memory streams and an in-process fake adapter on pipes.
//! The same client over a real child process is `tests/spawn.rs`; against hexdbg,
//! `tests/live.rs`.

use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A reader that hands out at most `step` bytes per read: every boundary a pipe can split at.
struct Trickle {
    data: Vec<u8>,
    at: usize,
    step: usize,
}

impl Read for Trickle {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.step.min(buf.len()).min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn frames(bytes: &[u8], step: usize) -> Vec<Result<Option<Value>>> {
    let mut r = BufReader::with_capacity(step.max(1), Trickle { data: bytes.to_vec(), at: 0, step });
    let mut out = Vec::new();
    loop {
        let f = read_frame(&mut r);
        let stop = !matches!(f, Ok(Some(_)));
        out.push(f);
        if stop {
            return out;
        }
    }
}

fn values(bytes: &[u8], step: usize) -> Vec<Value> {
    let got = frames(bytes, step);
    let mut vals = Vec::new();
    for f in got {
        match f {
            Ok(Some(v)) => vals.push(v),
            Ok(None) => return vals,
            Err(e) => panic!("unexpected {e}"),
        }
    }
    unreachable!()
}

fn protocol_error(bytes: &[u8]) -> String {
    match frames(bytes, 4096).pop().unwrap() {
        Err(Error::Protocol(m)) => m,
        other => panic!("expected a protocol error, got {other:?}"),
    }
}

#[test]
fn frame_read_one_byte_at_a_time() {
    let msg = json!({ "type": "event", "seq": 1, "event": "initialized" });
    for step in [1, 2, 3, 7, 4096] {
        assert_eq!(values(&encode(&msg), step), vec![msg.clone()], "step {step}");
    }
}

#[test]
fn two_messages_in_one_buffer() {
    let a = json!({ "type": "response", "seq": 1, "request_seq": 1, "command": "initialize", "success": true });
    let b = json!({ "type": "event", "seq": 2, "event": "initialized" });
    let mut bytes = encode(&a);
    bytes.extend(encode(&b));
    assert_eq!(values(&bytes, 4096), vec![a.clone(), b.clone()]);
    assert_eq!(values(&bytes, 5), vec![a, b]);
}

#[test]
fn content_length_counts_bytes_not_characters() {
    let text = "naïve ✓ 😀 Ωmega\n";
    let msg = json!({ "type": "event", "seq": 1, "event": "output", "body": { "output": text } });
    let bytes = encode(&msg);
    let body_len = msg.to_string().len();
    assert!(body_len > msg.to_string().chars().count(), "the fixture must be multibyte");
    assert!(bytes.starts_with(format!("Content-Length: {body_len}\r\n\r\n").as_bytes()));
    // Split inside the multibyte characters too.
    for step in [1, 3, 4096] {
        let got = values(&bytes, step);
        assert_eq!(got[0]["body"]["output"], text);
    }
    // Hand-framed, followed by another message: a length counted in characters would eat
    // into the second frame.
    let body = r#"{"type":"event","event":"output","body":{"output":"😀"}}"#;
    let mut wire = format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    wire.extend(encode(&json!({ "type": "event", "event": "next" })));
    let got = values(&wire, 1);
    assert_eq!(got.len(), 2);
    assert_eq!(got[1]["event"], "next");
}

#[test]
fn other_headers_are_tolerated() {
    let body = r#"{"type":"event","event":"x"}"#;
    let wire = format!("Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: {}\r\n\r\n{body}", body.len());
    assert_eq!(values(wire.as_bytes(), 1)[0]["event"], "x");
}

#[test]
fn bad_headers_are_protocol_errors() {
    assert!(protocol_error(b"hello world\r\n\r\n{}").contains("without a colon"));
    assert!(protocol_error(b"Content-Length: lots\r\n\r\n{}").contains("not a number"));
    assert!(protocol_error(b"Content-Type: x\r\n\r\n{}").contains("without Content-Length"));
    assert!(protocol_error(b"\r\n").contains("without Content-Length"));
    assert!(protocol_error(b"Content-Length: 99999999999\r\n\r\n").contains("limit"));
    assert!(protocol_error(b"Content-Length: 3\r\n\r\nabc").contains("not JSON"));
    assert!(protocol_error(b"Content-Length: 2\r\n\r\n[]").contains("not a JSON object"));
}

#[test]
fn end_of_stream_is_none_even_mid_message() {
    assert!(matches!(frames(b"", 1).pop().unwrap(), Ok(None)));
    assert!(matches!(frames(b"Content-Len", 1).pop().unwrap(), Ok(None)));
    assert!(matches!(frames(b"Content-Length: 10\r\n\r\n{\"a\"", 1).pop().unwrap(), Ok(None)));
}

#[test]
fn stderr_tail_starts_on_a_character() {
    let s = "ab😀cd".as_bytes();
    // Cut inside the emoji (4 bytes, starting at 2): the leftover continuation bytes go.
    assert_eq!(tail_text(&s[3..]), "cd");
    assert_eq!(tail_text(s), "ab😀cd");
    assert_eq!(tail_text(b""), "");
}

// ---- routing, through a fake adapter on in-process pipes ----

struct Fake {
    /// What the client wrote, framed.
    from_client: BufReader<io::PipeReader>,
    /// The client's stdout.
    to_client: Option<io::PipeWriter>,
}

impl Fake {
    fn recv(&mut self) -> Value {
        read_frame(&mut self.from_client).unwrap().expect("a message from the client")
    }
    fn send(&mut self, v: Value) {
        let w = self.to_client.as_mut().expect("still open");
        w.write_all(&encode(&v)).unwrap();
        w.flush().unwrap();
    }
    fn send_raw(&mut self, bytes: &[u8]) {
        let w = self.to_client.as_mut().unwrap();
        w.write_all(bytes).unwrap();
    }
    fn close(&mut self) {
        self.to_client = None;
    }
}

fn respond(req: &Value, success: bool, body: Value) -> Value {
    let mut r = json!({ "type": "response", "seq": 0, "request_seq": req["seq"], "command": req["command"], "success": success, "body": body });
    if !success {
        r["message"] = json!("no such thing");
    }
    r
}

fn rig() -> (Client, Receiver<Incoming>, Fake, Arc<AtomicUsize>) {
    let (client_reads, fake_writes) = io::pipe().unwrap();
    let (fake_reads, client_writes) = io::pipe().unwrap();
    let (client, events) = start(Box::new(client_writes), Box::new(client_reads), None, None).unwrap();
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    client.set_waker(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    (client, events, Fake { from_client: BufReader::new(fake_reads), to_client: Some(fake_writes) }, woken)
}

const T: Duration = Duration::from_secs(5);

fn next_event(events: &Receiver<Incoming>) -> Incoming {
    events.recv_timeout(T).expect("an incoming message")
}

#[test]
fn requests_are_framed_with_rising_seq() {
    let (client, _events, mut fake, _) = rig();
    let a = client.request("initialize", requests::initialize()).unwrap();
    let b = client.request("threads", Value::Null).unwrap();
    let c = client.request("evaluate", requests::evaluate("1 + 1", Some(3), "watch")).unwrap();
    assert!(a.seq() < b.seq() && b.seq() < c.seq());
    let (ra, rb, rc) = (fake.recv(), fake.recv(), fake.recv());
    assert_eq!((ra["type"].as_str(), ra["command"].as_str(), ra["seq"].as_i64()), (Some("request"), Some("initialize"), Some(a.seq())));
    assert_eq!(ra["arguments"]["clientID"], "hdbgui");
    assert_eq!((rb["command"].as_str(), rb["seq"].as_i64()), (Some("threads"), Some(b.seq())));
    assert_eq!(rc["arguments"], json!({ "expression": "1 + 1", "context": "watch", "frameId": 3 }));
}

#[test]
fn responses_route_by_request_seq_out_of_order() {
    let (client, _events, mut fake, woken) = rig();
    let mut first = client.request("one", json!({})).unwrap();
    let second = client.request("two", json!({})).unwrap();
    let (r1, r2) = (fake.recv(), fake.recv());
    assert!(first.try_take().is_none(), "nothing has arrived yet");
    fake.send(respond(&r2, true, json!({ "which": 2 })));
    fake.send(respond(&r1, true, json!({ "which": 1 })));
    let two = second.wait(T).unwrap();
    assert_eq!((two.command.as_str(), two.body["which"].as_i64()), ("two", Some(2)));
    let deadline = Instant::now() + T;
    let one = loop {
        if let Some(r) = first.try_take() {
            break r.unwrap();
        }
        assert!(Instant::now() < deadline, "first never answered");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!((one.request_seq, one.success, one.body["which"].as_i64()), (r1["seq"].as_i64().unwrap(), true, Some(1)));
    assert!(first.try_take().is_none(), "an answer is yielded once");
    assert!(woken.load(Ordering::SeqCst) >= 2, "woken after each routed message");
}

#[test]
fn a_failed_response_is_failed_with_its_message() {
    let (client, _events, mut fake, _) = rig();
    let p = client.request("evaluate", json!({ "expression": "nope" })).unwrap();
    let req = fake.recv();
    fake.send(respond(&req, false, json!({ "error": { "id": 1, "format": "no such thing" } })));
    match p.wait(T) {
        Err(Error::Failed(r)) => {
            assert!(!r.success);
            assert_eq!(r.message.as_deref(), Some("no such thing"));
            assert_eq!(r.body["error"]["format"], "no such thing");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_body_is_null() {
    let (client, _events, mut fake, _) = rig();
    let p = client.request("configurationDone", json!({})).unwrap();
    let req = fake.recv();
    fake.send(json!({ "type": "response", "seq": 9, "request_seq": req["seq"], "command": "configurationDone", "success": true }));
    assert_eq!(p.wait(T).unwrap().body, Value::Null);
}

#[test]
fn events_go_to_the_channel_and_wake() {
    let (_client, events, mut fake, woken) = rig();
    fake.send(json!({ "type": "event", "seq": 1, "event": "stopped", "body": { "reason": "breakpoint", "threadId": 7 } }));
    fake.send(json!({ "type": "event", "seq": 2, "event": "initialized" }));
    match next_event(&events) {
        Incoming::Event(e) => assert_eq!((e.event.as_str(), e.body["threadId"].as_i64()), ("stopped", Some(7))),
        other => panic!("{other:?}"),
    }
    match next_event(&events) {
        Incoming::Event(e) => assert_eq!((e.event.as_str(), &e.body), ("initialized", &Value::Null)),
        other => panic!("{other:?}"),
    }
    assert!(woken.load(Ordering::SeqCst) >= 2);
}

#[test]
fn reverse_requests_are_refused() {
    let (client, _events, mut fake, _) = rig();
    let before = client.request("first", json!({})).unwrap();
    let _ = fake.recv();
    for (seq, command) in [(40, "runInTerminal"), (41, "startDebugging"), (42, "somethingNew")] {
        fake.send(json!({ "type": "request", "seq": seq, "command": command, "arguments": {} }));
        let answer = fake.recv();
        assert_eq!(answer["type"], "response");
        assert_eq!(answer["request_seq"], seq);
        assert_eq!(answer["command"], command);
        assert_eq!(answer["success"], false);
        assert!(answer["message"].as_str().unwrap().contains(command));
        assert!(answer["seq"].as_i64().unwrap() > before.seq(), "the reply takes a seq from the same counter");
    }
    let after = client.request("after", json!({})).unwrap();
    assert_eq!(after.seq(), before.seq() + 4);
}

#[test]
fn end_of_stream_resolves_outstanding_and_closes() {
    let (client, events, mut fake, _) = rig();
    let mut a = client.request("one", json!({})).unwrap();
    let b = client.request("two", json!({})).unwrap();
    let _ = (fake.recv(), fake.recv());
    fake.close();
    assert!(matches!(b.wait(T), Err(Error::Closed)));
    assert!(matches!(a.try_take(), Some(Err(Error::Closed))));
    match next_event(&events) {
        Incoming::Closed { exit_code, stderr_tail } => assert_eq!((exit_code, stderr_tail.as_str()), (None, "")),
        other => panic!("{other:?}"),
    }
    assert!(matches!(client.request("late", json!({})), Err(Error::Closed)));
}

#[test]
fn a_bad_frame_stops_the_reader_with_a_protocol_error() {
    let (client, events, mut fake, _) = rig();
    let p = client.request("one", json!({})).unwrap();
    let _ = fake.recv();
    fake.send_raw(b"garbage that is not a header\r\n\r\n");
    match p.wait(T) {
        Err(Error::Protocol(m)) => assert!(m.contains("colon"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(next_event(&events), Incoming::Closed { .. }));
    assert!(matches!(client.request("late", json!({})), Err(Error::Protocol(_))));
}

#[test]
fn a_dropped_pending_is_harmless() {
    let (client, events, mut fake, _) = rig();
    drop(client.request("ignored", json!({})).unwrap());
    let req = fake.recv();
    fake.send(respond(&req, true, json!({})));
    fake.send(json!({ "type": "event", "event": "after" }));
    assert!(matches!(next_event(&events), Incoming::Event(e) if e.event == "after"));
}

#[test]
fn kill_is_idempotent_without_a_process() {
    let (client, _events, _fake, _) = rig();
    client.kill();
    client.kill();
    assert!(matches!(client.request("late", json!({})), Err(Error::Closed)));
}

#[test]
fn locate_returns_only_existing_files() {
    // Whatever this box has, an answer must exist.
    if let Some(p) = locate_hexdbg() {
        assert!(p.is_file(), "{}", p.display());
    }
}
