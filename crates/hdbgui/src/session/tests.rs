//! `Core` fed recorded DAP traffic, no adapter.
//!
//! `tests/fixtures/shapes-transcript.json` is a real hexdbg session (hexdbg ca294ea, macOS
//! arm64, .NET 10.0.11) on hexdbg's `difftest/corpus/Shapes`, recorded by a small DAP script:
//! a breakpoint on line 77 and one on line 3 (hexdbg binds it to 14), the stop, threads,
//! stack, scopes, locals, two expands, two watches (one refused), a repl evaluation, two
//! `readMemory` (one a heap object, one unmapped), a step, a continue to the end. Home paths
//! were rewritten to `/corpus/Shapes` and `/dotnet`.

use std::path::PathBuf;

use dap_client::{Error, Event, Response};
use serde_json::{json, Value};

use super::*;
use crate::model::{Children, Model, SessionState, WatchResult};

const RECORDED_SOURCE: &str = "/corpus/Shapes/Program.cs";

fn fixture_source() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Program.cs").display().to_string()
}

/// The transcript, with the recorded source path pointed at the fixture copy of the file.
fn transcript() -> Vec<(String, Value)> {
    let text = include_str!("../../tests/fixtures/shapes-transcript.json").replace(RECORDED_SOURCE, &fixture_source());
    let v: Value = serde_json::from_str(&text).unwrap();
    v.as_array().unwrap().iter().map(|e| (e["dir"].as_str().unwrap().to_string(), e["msg"].clone())).collect()
}

fn response(m: &Value) -> Result<Response, Error> {
    let r = Response {
        request_seq: m["request_seq"].as_i64().unwrap_or(0),
        command: m["command"].as_str().unwrap_or("").to_string(),
        success: m["success"].as_bool().unwrap_or(false),
        message: m["message"].as_str().map(str::to_string),
        body: m.get("body").cloned().unwrap_or(Value::Null),
    };
    if r.success { Ok(r) } else { Err(Error::Failed(r)) }
}

fn event(name: &str, body: Value) -> Event {
    Event { event: name.to_string(), body }
}

fn ok(command: &str, body: Value) -> Result<Response, Error> {
    Ok(Response { request_seq: 0, command: command.to_string(), success: true, message: None, body })
}

fn sent(fx: &[Effect]) -> Vec<&'static str> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Send(o) => Some(o.command),
            _ => None,
        })
        .collect()
}

fn outgoing(fx: Vec<Effect>) -> Vec<Outgoing> {
    fx.into_iter()
        .filter_map(|e| match e {
            Effect::Send(o) => Some(o),
            _ => None,
        })
        .collect()
}

/// Whether one of our requests is the one the recording answered.
fn same_request(ours: &Outgoing, recorded: &Value) -> bool {
    let (a, b) = (&ours.arguments, &recorded["arguments"]);
    ours.command == recorded["command"].as_str().unwrap_or("")
        && match ours.command {
            "variables" => a["variablesReference"] == b["variablesReference"],
            "evaluate" => a["expression"] == b["expression"],
            "readMemory" => a["memoryReference"] == b["memoryReference"],
            "stackTrace" => a["threadId"] == b["threadId"],
            "setBreakpoints" => a["source"]["path"] == b["source"]["path"],
            _ => true,
        }
}

/// What the replay produced.
struct Replay {
    model: Model,
    /// Every request the core sent, in order.
    sent: Vec<Outgoing>,
    /// A model snapshot after each recorded response, by its request's command (in order).
    after: Vec<(String, Model)>,
    killed: bool,
    /// Recorded responses to requests the core never made.
    unmatched: Vec<String>,
}

fn take(fx: Vec<Effect>, outstanding: &mut Vec<Outgoing>, r: &mut Replay) {
    for e in fx {
        match e {
            Effect::Send(o) => {
                r.sent.push(o.clone());
                outstanding.push(o);
            }
            Effect::Kill => r.killed = true,
            Effect::Spawn => {}
        }
    }
}

/// Play the transcript against a fresh core: the recorder's user-driven requests become
/// commands, every recorded response goes to the core's own matching request.
fn replay(model: Model) -> Replay {
    let mut model = model;
    let mut core = Core::new();
    let mut outstanding: Vec<Outgoing> = Vec::new();
    let mut requested: Vec<(i64, Value)> = Vec::new();
    let mut r = Replay { model: Model::default(), sent: Vec::new(), after: Vec::new(), killed: false, unmatched: Vec::new() };

    let fx = core.on_command(&mut model, Command::Launch);
    assert_eq!(fx, vec![Effect::Spawn]);
    take(core.started(), &mut outstanding, &mut r);

    for (dir, m) in transcript() {
        if dir == "out" {
            requested.push((m["seq"].as_i64().unwrap(), m.clone()));
            let args = &m["arguments"];
            let command = match m["command"].as_str().unwrap() {
                "next" => Some(Command::StepOver),
                "continue" => Some(Command::Continue),
                "disconnect" => Some(Command::Stop),
                "readMemory" => Some(Command::OpenMemoryAt(args["memoryReference"].as_str().unwrap().to_string())),
                "evaluate" if args["context"] == "repl" => {
                    Some(Command::EvaluateRepl(args["expression"].as_str().unwrap().to_string()))
                }
                "variables" => {
                    // The recorder's expands of a local; any other `variables` is one the
                    // core sends itself.
                    let reference = args["variablesReference"].as_i64().unwrap();
                    model
                        .variables
                        .values()
                        .find_map(|c| match c {
                            Children::Loaded(vs) => vs.iter().find(|v| v.variables_reference == reference),
                            _ => None,
                        })
                        .map(|v| Command::ExpandVariable { reference, path: format!("scope:Locals/{}", v.name) })
                }
                _ => None,
            };
            if let Some(c) = command {
                let fx = core.on_command(&mut model, c);
                take(fx, &mut outstanding, &mut r);
            }
            continue;
        }
        match m["type"].as_str().unwrap() {
            "event" => {
                let fx = core.on_event(&mut model, &event(m["event"].as_str().unwrap(), m["body"].clone()));
                take(fx, &mut outstanding, &mut r);
            }
            "response" => {
                let seq = m["request_seq"].as_i64().unwrap();
                let recorded = &requested.iter().find(|(s, _)| *s == seq).unwrap().1;
                let command = recorded["command"].as_str().unwrap().to_string();
                match outstanding.iter().position(|o| same_request(o, recorded)) {
                    Some(i) => {
                        let o = outstanding.remove(i);
                        let fx = core.on_response(&mut model, o.purpose, response(&m));
                        take(fx, &mut outstanding, &mut r);
                        r.after.push((command, model.clone()));
                    }
                    None => r.unmatched.push(command),
                }
            }
            _ => unreachable!(),
        }
    }
    r.model = model;
    r
}

fn shapes_model() -> Model {
    let mut m = Model { program: Some("/corpus/Shapes/bin/Debug/net10.0/Shapes.dll".into()), ..Model::default() };
    m.breakpoints.insert(fixture_source(), vec![Breakpoint::requested(77), Breakpoint::requested(3)]);
    m.watches.push(Watch { expression: "person.Age".into(), result: WatchResult::NotEvaluated });
    m.watches.push(Watch { expression: "nosuch".into(), result: WatchResult::NotEvaluated });
    m
}

/// The model right after the core handled the `nth` recorded response to `command`.
fn after<'a>(r: &'a Replay, command: &str, nth: usize) -> &'a Model {
    &r.after.iter().filter(|(c, _)| c == command).nth(nth).unwrap_or_else(|| panic!("no {command} #{nth}")).1
}

#[test]
fn the_launch_follows_the_dap_sequence() {
    let r = replay(shapes_model());
    let first: Vec<&str> = r.sent.iter().map(|o| o.command).take(6).collect();
    // initialize; launch; then (hexdbg sent `initialized` before `launch` was answered) the
    // breakpoints and the default exception filters; configurationDone once the breakpoints
    // were answered; and the stop's first request.
    assert_eq!(first, ["initialize", "launch", "setBreakpoints", "setExceptionBreakpoints", "configurationDone", "threads"]);
    let launch = &r.sent[1].arguments;
    assert_eq!(launch["program"], "/corpus/Shapes/bin/Debug/net10.0/Shapes.dll");
    assert_eq!(launch["cwd"], "/corpus/Shapes/bin/Debug/net10.0");
    // Only the filters initialize marked `default: true`.
    let filters = &r.sent[3].arguments["filters"];
    assert!(filters.as_array().unwrap().iter().all(|f| f != "all"), "{filters}");
}

#[test]
fn breakpoints_take_the_adapters_verdict_and_bound_line() {
    let r = replay(shapes_model());
    let m = after(&r, "setBreakpoints", 0);
    let bps = &m.breakpoints[&fixture_source()];
    assert_eq!((bps[0].line, bps[0].verified, bps[0].bound_line, bps[0].id), (77, true, Some(77), Some(1)));
    // Line 3 is a `namespace`; hexdbg binds it to the record struct on 14.
    assert_eq!((bps[1].line, bps[1].verified, bps[1].bound_line), (3, true, Some(14)));
    assert_eq!(bps[1].shown_line(), 14);
}

#[test]
fn a_stop_fills_threads_stack_locals_and_watches() {
    let r = replay(shapes_model());
    // After the second watch answered, the first stop's chain is complete.
    let m = after(&r, "evaluate", 1);
    assert_eq!(m.state, SessionState::Stopped { reason: "breakpoint".into(), thread_id: Some(181776), description: None });
    assert_eq!(m.threads.len(), 1);
    assert_eq!(m.threads[0].name, "Main Thread");
    assert_eq!(m.stack.len(), 1);
    assert_eq!(m.stack[0].name, "Shapes.Program.Main()");
    assert_eq!(m.selected_frame, Some(1048577));
    assert_eq!(m.current_location(), Some((fixture_source().as_str(), 77)));
    // The frame's source was read and shown.
    assert_eq!(m.shown_source.as_deref(), Some(fixture_source().as_str()));
    assert!(matches!(&m.sources[&fixture_source()], SourceText::Loaded(t) if t.contains("// BREAK: shapes")));

    assert_eq!(m.scopes.len(), 1);
    assert_eq!(m.scopes[0].name, "Locals");
    let Children::Loaded(locals) = &m.variables[&1048577] else { panic!("locals not loaded") };
    let names: Vec<&str> = locals.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["money", "person", "bag", "mutable", "boxed", "wideNint", "wideNuint", "highBit", "wideLong"]);
    let person = &locals[1];
    assert!(person.lazy, "hexdbg marks person lazy (a getter must run)");
    assert!(person.value.starts_with("<not evaluated"));
    assert_eq!(locals[2].memory_reference.as_deref(), Some("0x13ce115a0"));
    assert_eq!(locals[7].value, "6442450945");

    match &m.watches[0].result {
        WatchResult::Value(v) => assert_eq!((v.value.as_str(), v.type_name.as_deref()), ("36", Some("int"))),
        other => panic!("person.Age: {other:?}"),
    }
    assert_eq!(m.watches[1].result, WatchResult::Refused("The name 'nosuch' does not exist in the current context".into()));
}

#[test]
fn an_expand_fetches_children_once() {
    let r = replay(shapes_model());
    let m = after(&r, "variables", 1);
    assert!(m.expanded.contains("scope:Locals/person"));
    let Children::Loaded(kids) = &m.variables[&1048579] else { panic!("person not loaded") };
    assert_eq!(kids.len(), 1);
    assert!(kids[0].value.contains("Ada"));
    // Expanding again sends nothing: the children are there.
    let mut model = m.clone();
    let mut core = Core::new();
    let fx = core.on_command(&mut model, Command::ExpandVariable { reference: 1048579, path: "scope:Locals/person".into() });
    assert!(sent(&fx).is_empty());
}

#[test]
fn memory_shows_what_was_read_and_nothing_else() {
    let r = replay(shapes_model());
    let m = after(&r, "readMemory", 0);
    let view = m.memory.as_ref().unwrap();
    assert_eq!(view.base, Some(0x13ce115a0));
    assert_eq!(view.bytes.len(), MEMORY_PAGE as usize);
    // The recorder asked for 64 bytes; those are the bytes. Past them nothing was returned,
    // so nothing is shown as read.
    assert!(view.bytes[..64].iter().all(Option::is_some));
    assert!(view.bytes[64..].iter().all(Option::is_none));
    assert_eq!(view.bytes[0], Some(0x80));

    let m = after(&r, "readMemory", 1);
    let view = m.memory.as_ref().unwrap();
    assert_eq!(view.reference, "0x10");
    assert_eq!(view.base, Some(0x10));
    assert!(view.bytes.iter().all(Option::is_none), "an unmapped page is unreadable, not zeros");
}

#[test]
fn the_repl_logs_the_input_and_the_answer() {
    let r = replay(shapes_model());
    let m = after(&r, "evaluate", 2);
    let tail: Vec<(&str, &str)> =
        m.output.iter().rev().take(2).rev().map(|l| (l.category.as_str(), l.text.as_str())).collect();
    assert_eq!(tail, [("input", "> person.Full"), ("result", "\"Ada Lovelace\"")]);
}

#[test]
fn step_continue_and_exit() {
    let r = replay(shapes_model());
    assert_eq!(after(&r, "next", 0).state, SessionState::Running);
    let m = &r.model;
    assert_eq!(m.state, SessionState::Exited { code: Some(0) });
    assert!(m.stack.is_empty());
    assert!(m.output.iter().any(|l| l.category == "stdout" && l.text.starts_with("[shapes] Money")));
    // `terminated` → disconnect → its answer ends the adapter.
    assert!(r.sent.iter().any(|o| o.command == "disconnect" && o.arguments["terminateDebuggee"] == false));
    assert!(r.killed);
    // Every recorded answer was to a request the core made itself.
    assert!(r.unmatched.is_empty(), "{:?}", r.unmatched);
}

// ---- targeted cases ---------------------------------------------------------------------

fn launched() -> (Core, Model) {
    let mut model = shapes_model();
    let mut core = Core::new();
    core.on_command(&mut model, Command::Launch);
    core.started();
    (core, model)
}

#[test]
fn an_early_initialized_waits_for_the_launch() {
    let (mut core, mut model) = launched();
    let fx = core.on_event(&mut model, &event("initialized", json!({})));
    assert!(sent(&fx).is_empty(), "nothing before launch is sent");
    let fx = core.on_response(&mut model, Purpose::Initialize, ok("initialize", json!({})));
    assert_eq!(sent(&fx), ["launch", "setBreakpoints"]);
}

#[test]
fn no_breakpoints_means_configuration_done_at_once() {
    let mut model = Model { program: Some("/p.dll".into()), ..Model::default() };
    let mut core = Core::new();
    core.on_command(&mut model, Command::Launch);
    core.on_response(&mut model, Purpose::Initialize, ok("initialize", json!({})));
    let fx = core.on_event(&mut model, &event("initialized", json!({})));
    assert_eq!(sent(&fx), ["configurationDone"]);
}

#[test]
fn a_launch_the_adapter_refuses_ends_the_session() {
    let (mut core, mut model) = launched();
    let refused = Response {
        request_seq: 2,
        command: "launch".into(),
        success: false,
        message: Some("program does not exist".into()),
        body: Value::Null,
    };
    let fx = core.on_response(&mut model, Purpose::Launch, Err(Error::Failed(refused)));
    assert_eq!(fx, vec![Effect::Kill]);
    assert_eq!(model.state, SessionState::NoSession);
    assert_eq!(model.last_error.as_deref(), Some("launch failed: program does not exist"));
}

#[test]
fn an_answer_about_an_older_stop_is_dropped() {
    let (mut core, mut model) = launched();
    let fx = core.on_event(&mut model, &event("stopped", json!({ "reason": "step", "threadId": 7 })));
    let threads = outgoing(fx).remove(0);
    core.on_event(&mut model, &event("continued", json!({ "threadId": 7 })));
    let fx = core.on_response(&mut model, threads.purpose, ok("threads", json!({ "threads": [{ "id": 7, "name": "t" }] })));
    assert!(fx.is_empty());
    assert!(model.threads.is_empty());
    assert_eq!(model.state, SessionState::Running);
}

#[test]
fn a_stale_set_breakpoints_answer_is_dropped() {
    let (mut core, mut model) = launched();
    core.on_response(&mut model, Purpose::Initialize, ok("initialize", json!({})));
    core.on_event(&mut model, &event("initialized", json!({})));
    model.state = SessionState::Running;
    let path = fixture_source();
    // Toggle 77 off: the file's list is now just [3].
    let fx = core.on_command(&mut model, Command::ToggleBreakpoint { path: path.clone(), line: 77 });
    assert_eq!(outgoing(fx)[0].arguments["breakpoints"], json!([{ "line": 3 }]));
    // An answer for the old list [77, 3] must not land on [3].
    let old = Purpose::SetBreakpoints { path: path.clone(), lines: vec![77, 3], during_config: false };
    let body = json!({ "breakpoints": [{ "verified": true, "line": 77 }, { "verified": true, "line": 14 }] });
    core.on_response(&mut model, old, ok("setBreakpoints", body));
    assert_eq!(model.breakpoints[&path], vec![Breakpoint::requested(3)]);
}

#[test]
fn a_toggle_before_launch_waits_for_the_configuration() {
    let mut model = Model::default();
    let mut core = Core::new();
    let fx = core.on_command(&mut model, Command::ToggleBreakpoint { path: "/a.cs".into(), line: 5 });
    assert!(fx.is_empty());
    assert_eq!(model.breakpoints["/a.cs"], vec![Breakpoint::requested(5)]);
    // Toggling it again removes it, and the file's entry.
    core.on_command(&mut model, Command::ToggleBreakpoint { path: "/a.cs".into(), line: 5 });
    assert!(model.breakpoints.is_empty());
}

#[test]
fn a_breakpoint_event_updates_by_id() {
    let (mut core, mut model) = launched();
    let path = fixture_source();
    model.breakpoints.get_mut(&path).unwrap()[0].id = Some(1);
    let body = json!({ "reason": "changed", "breakpoint": { "id": 1, "verified": false, "message": "module unloaded" } });
    core.on_event(&mut model, &event("breakpoint", body));
    let b = &model.breakpoints[&path][0];
    assert!(!b.verified);
    assert_eq!(b.message.as_deref(), Some("module unloaded"));
}

#[test]
fn a_partly_readable_page_keeps_its_holes() {
    let mut view = MemoryView::new("0x1000");
    // Asked for 32 at 0x1000; the first 8 are unmapped, 8 read, then 16 unreadable.
    apply_memory(&mut view, 0, 32, &json!({ "address": "0x1008", "data": "AQIDBAUGBwg=", "unreadableBytes": 16 }));
    assert_eq!(view.base, Some(0x1000));
    assert!(view.bytes[..8].iter().all(Option::is_none));
    assert_eq!(view.bytes[8..16], [1, 2, 3, 4, 5, 6, 7, 8].map(Some));
    assert!(view.bytes[16..].iter().all(Option::is_none));
}

#[test]
fn paging_moves_by_a_page_and_rereads() {
    let (mut core, mut model) = launched();
    model.state = SessionState::Stopped { reason: "step".into(), thread_id: Some(1), description: None };
    let fx = core.on_command(&mut model, Command::OpenMemory { reference: "0x2000".into() });
    assert_eq!(outgoing(fx)[0].arguments, json!({ "memoryReference": "0x2000", "offset": 0, "count": MEMORY_PAGE }));
    let fx = core.on_command(&mut model, Command::MemoryPage(-1));
    let o = outgoing(fx).remove(0);
    assert_eq!(o.arguments["offset"], -(MEMORY_PAGE as i64));
    // Only the newest read lands.
    let stale = Purpose::ReadMemory { generation: 1, offset: 0, count: MEMORY_PAGE };
    core.on_response(&mut model, stale, ok("readMemory", json!({ "address": "0x2000", "data": "AA==" })));
    assert!(model.memory.as_ref().unwrap().loading);
    core.on_response(&mut model, o.purpose, ok("readMemory", json!({ "address": "0x1e00", "data": "AA==" })));
    let view = model.memory.as_ref().unwrap();
    assert_eq!((view.base, view.bytes[0], view.bytes[1]), (Some(0x1e00), Some(0), None));
}

#[test]
fn an_expression_in_the_address_box_opens_its_memory_reference() {
    let (mut core, mut model) = launched();
    model.state = SessionState::Stopped { reason: "step".into(), thread_id: Some(1), description: None };
    let fx = core.on_command(&mut model, Command::OpenMemoryAt("bag".into()));
    let o = outgoing(fx).remove(0);
    assert_eq!((o.command, o.arguments["context"].as_str()), ("evaluate", Some("watch")));
    let body = json!({ "result": "{Bag}", "memoryReference": "0x13ce115a0" });
    let fx = core.on_response(&mut model, o.purpose, ok("evaluate", body));
    assert_eq!(outgoing(fx)[0].arguments["memoryReference"], "0x13ce115a0");
    // A value without one says so.
    let fx = core.on_command(&mut model, Command::OpenMemoryAt("1 + 1".into()));
    let o = outgoing(fx).remove(0);
    core.on_response(&mut model, o.purpose, ok("evaluate", json!({ "result": "2" })));
    assert_eq!(model.memory.unwrap().error.as_deref(), Some("'1 + 1' has no memory reference"));
}

#[test]
fn an_open_node_is_refetched_at_the_next_stop() {
    let (mut core, mut model) = launched();
    model.expanded.insert("scope:Locals/person".into());
    let fx = core.on_event(&mut model, &event("stopped", json!({ "reason": "step", "threadId": 1 })));
    let threads = outgoing(fx).remove(0);
    let fx = core.on_response(&mut model, threads.purpose, ok("threads", json!({ "threads": [{ "id": 1, "name": "main" }] })));
    let st = outgoing(fx).remove(0);
    let frames = json!({ "stackFrames": [{ "id": 10, "name": "M", "line": 1, "column": 1 }] });
    let fx = core.on_response(&mut model, st.purpose, ok("stackTrace", frames));
    let scopes = outgoing(fx).remove(0);
    let body = json!({ "scopes": [{ "name": "Locals", "variablesReference": 100 }] });
    let fx = core.on_response(&mut model, scopes.purpose, ok("scopes", body));
    let vars = outgoing(fx).remove(0);
    let body = json!({ "variables": [{ "name": "person", "value": "{P}", "variablesReference": 101 }] });
    let fx = core.on_response(&mut model, vars.purpose, ok("variables", body));
    let o = outgoing(fx);
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].arguments, json!({ "variablesReference": 101 }));
}

#[test]
fn the_adapter_dying_is_shown_with_its_stderr() {
    let (mut core, mut model) = launched();
    model.state = SessionState::Running;
    let fx = core.closed(&mut model, Some(134), "mscordbi: fatal\nabort\n");
    assert_eq!(fx, vec![Effect::Kill]);
    assert_eq!(model.state, SessionState::Exited { code: None });
    assert_eq!(model.last_error.as_deref(), Some("the adapter exited (exit code 134)"));
    let adapter: Vec<&str> = model.output.iter().filter(|l| l.category == "adapter").map(|l| l.text.as_str()).collect();
    assert!(adapter.ends_with(&["adapter exited (exit code 134)", "mscordbi: fatal", "abort"]), "{adapter:?}");
}

#[test]
fn base64_decodes() {
    assert_eq!(base64_decode("SGVsbG8=").unwrap(), b"Hello");
    assert_eq!(base64_decode("").unwrap(), b"");
    assert!(base64_decode("A").is_none());
    assert!(base64_decode("!!!!").is_none());
}
