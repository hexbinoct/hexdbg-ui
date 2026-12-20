//! Live: hdbgui's `Session` (everything but the window) driving the real hexdbg against
//! `corpus/Sample`, polled the way the frame polls it. `#[ignore]`: run with
//! `cargo test -p hdbgui -- --ignored`, after `cd ../hexdbg/hexdbg && cargo build --release`
//! and `dotnet build corpus/Sample`. On the Mac,
//! `export DOTNET_ROOT=$HOME/.dotnet PATH=$HOME/.dotnet:$PATH` first.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use hdbgui::command::Command;
use hdbgui::model::{Children, Model, SessionState, Variable, WatchResult};
use hdbgui::session::Session;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/Sample").canonicalize().unwrap()
}

fn source() -> String {
    corpus().join("Program.cs").display().to_string()
}

fn dll() -> String {
    let dll = corpus().join("bin/Debug/net10.0/Sample.dll");
    assert!(dll.is_file(), "{} is not built: dotnet build corpus/Sample", dll.display());
    dll.display().to_string()
}

fn line_of(marker: &str) -> u32 {
    let text = std::fs::read_to_string(source()).unwrap();
    let i = text.lines().position(|l| l.trim_end().ends_with(&format!("// {marker}"))).unwrap();
    i as u32 + 1
}

/// Poll as the frame does until `done`, or fail with the model's state.
fn poll_until(s: &mut Session, m: &mut Model, what: &str, done: impl Fn(&Model) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(m) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}; state {:?}, output {:#?}", m.state, m.output);
        s.poll(m);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn locals(m: &Model) -> Option<&Vec<Variable>> {
    let scope = m.scopes.first()?;
    match m.variables.get(&scope.variables_reference)? {
        Children::Loaded(v) => Some(v),
        _ => None,
    }
}

fn local<'a>(m: &'a Model, name: &str) -> &'a Variable {
    locals(m).unwrap().iter().find(|v| v.name == name).unwrap_or_else(|| panic!("no local {name}"))
}

fn settled(m: &Model) -> bool {
    m.state.is_stopped() && locals(m).is_some() && m.watches.iter().all(|w| w.result != WatchResult::Pending)
}

#[test]
#[ignore]
fn launch_stop_inspect_step_and_finish() {
    let (src, line) = (source(), line_of("bp:call"));
    let mut m = Model::default();
    let mut s = Session::new(None);
    s.handle(&mut m, Command::OpenProgram(dll()));
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line });
    s.handle(&mut m, Command::AddWatch("total".into()));
    s.handle(&mut m, Command::AddWatch("nosuch".into()));
    s.handle(&mut m, Command::Launch);
    assert_eq!(m.state, SessionState::Launching);

    poll_until(&mut s, &mut m, "the breakpoint", settled);
    let bp = &m.breakpoints[&src][0];
    assert!(bp.verified, "{bp:?}");
    assert!(matches!(&m.state, SessionState::Stopped { reason, .. } if reason == "breakpoint"), "{:?}", m.state);
    assert_eq!(m.current_location(), Some((src.as_str(), line)));
    assert_eq!(m.stack[0].name.split('(').next(), Some("Sample.Program.Main"));
    assert!(matches!(&m.sources[&src], hdbgui::model::SourceText::Loaded(_)));
    assert_eq!(local(&m, "total").value, "60");
    match &m.watches[0].result {
        WatchResult::Value(v) => assert_eq!(v.value, "60"),
        other => panic!("total: {other:?}"),
    }
    assert!(matches!(&m.watches[1].result, WatchResult::Refused(msg) if msg.contains("nosuch")), "{:?}", m.watches[1]);

    // Expand an object: its fields arrive.
    let point = local(&m, "point").clone();
    assert!(point.variables_reference > 0);
    s.handle(&mut m, Command::ExpandVariable { reference: point.variables_reference, path: "scope:Locals/point".into() });
    poll_until(&mut s, &mut m, "point's fields", |m| matches!(m.variables.get(&point.variables_reference), Some(Children::Loaded(_))));
    let Some(Children::Loaded(fields)) = m.variables.get(&point.variables_reference) else { unreachable!() };
    assert!(fields.iter().any(|f| f.name == "X" && f.value == "7"), "{fields:?}");

    // Its memory reference opens in the hex view, with bytes in it.
    let reference = point.memory_reference.clone().expect("point has a memoryReference");
    s.handle(&mut m, Command::OpenMemory { reference: reference.clone() });
    poll_until(&mut s, &mut m, "memory", |m| m.memory.as_ref().is_some_and(|v| !v.loading));
    let view = m.memory.as_ref().unwrap();
    assert_eq!(view.error, None);
    assert!(view.bytes.iter().any(Option::is_some), "nothing read at {reference}");
    // An unmapped address reads as unreadable, never as zeros.
    s.handle(&mut m, Command::OpenMemoryAt("0x10".into()));
    poll_until(&mut s, &mut m, "memory at 0x10", |m| m.memory.as_ref().is_some_and(|v| !v.loading));
    let view = m.memory.as_ref().unwrap();
    assert!(view.bytes.iter().all(Option::is_none), "{:?}", &view.bytes[..16]);

    // Step over: the next line, the open node still open, the watch re-evaluated.
    s.handle(&mut m, Command::StepOver);
    poll_until(&mut s, &mut m, "the step", |m| settled(m) && m.current_location().is_some_and(|(_, l)| l != line));
    assert_eq!(m.current_location().map(|(_, l)| l), Some(line + 1));
    poll_until(&mut s, &mut m, "point re-expanded", |m| {
        let r = local(m, "point").variables_reference;
        matches!(m.variables.get(&r), Some(Children::Loaded(_)))
    });

    // The repl.
    s.handle(&mut m, Command::EvaluateRepl("total + 1".into()));
    poll_until(&mut s, &mut m, "the repl", |m| m.output.iter().any(|l| l.category == "result"));
    assert!(m.output.iter().any(|l| l.category == "result" && l.text == "61"), "{:#?}", m.output);

    s.handle(&mut m, Command::Continue);
    poll_until(&mut s, &mut m, "the exit", |m| matches!(m.state, SessionState::Exited { .. }));
    assert_eq!(m.state, SessionState::Exited { code: Some(0) });
    assert!(m.output.iter().any(|l| l.text.starts_with("hexdbg 1234567890123")), "{:#?}", m.output);
}

#[test]
#[ignore]
fn stop_ends_the_session() {
    let mut m = Model::default();
    let mut s = Session::new(None);
    s.handle(&mut m, Command::OpenProgram(dll()));
    s.handle(&mut m, Command::ToggleBreakpoint { path: source(), line: line_of("bp:loop") });
    s.handle(&mut m, Command::Launch);
    poll_until(&mut s, &mut m, "the breakpoint", settled);
    s.handle(&mut m, Command::Stop);
    poll_until(&mut s, &mut m, "the end", |m| !m.state.is_live());
    assert!(matches!(m.state, SessionState::Exited { .. }), "{:?}", m.state);
    assert_eq!(m.last_error, None);
    // A second launch in the same session works.
    s.handle(&mut m, Command::Launch);
    poll_until(&mut s, &mut m, "the second stop", settled);
    s.handle(&mut m, Command::Stop);
    poll_until(&mut s, &mut m, "the second end", |m| !m.state.is_live());
}
