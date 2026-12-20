//! The README's screenshots, from a real session: hdbgui's `Session` drives the real hexdbg
//! against `corpus/Sample` to a stop, and the window is rendered over that model with wgpu.
//! Nothing in the pictures is made up.
//!
//! `HDBGUI_SCREENSHOTS=docs/screenshots cargo test -p hdbgui --test screenshots -- --ignored`
//! (from the repo root, after the live tests' setup: see `tests/live.rs`). Without the
//! variable it does nothing.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use hdbgui::HdbgApp;
use hdbgui::command::Command;
use hdbgui::model::{Children, Model, Variable, WatchResult};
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
    text.lines().position(|l| l.trim_end().ends_with(&format!("// {marker}"))).unwrap() as u32 + 1
}

fn poll_until(s: &mut Session, m: &mut Model, what: &str, done: impl Fn(&Model) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(m) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}; state {:?}", m.state);
        s.poll(m);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn scope_rows<'a>(m: &'a Model, name: &str) -> Option<&'a Vec<Variable>> {
    let scope = m.scopes.iter().find(|s| s.name == name)?;
    match m.variables.get(&scope.variables_reference)? {
        Children::Loaded(v) => Some(v),
        _ => None,
    }
}

fn local<'a>(m: &'a Model, name: &str) -> &'a Variable {
    scope_rows(m, "Locals").unwrap().iter().find(|v| v.name == name).unwrap()
}

/// Every open node, watch and the hex view have their answers.
fn quiet(m: &Model) -> bool {
    m.state.is_stopped()
        && scope_rows(m, "Locals").is_some()
        && m.watches.iter().all(|w| w.result != WatchResult::Pending)
        && m.memory.as_ref().is_none_or(|v| !v.loading)
        && m.variables.values().all(|c| !matches!(c, Children::Loading))
}

fn expand(s: &mut Session, m: &mut Model, name: &str) {
    let reference = local(m, name).variables_reference;
    s.handle(m, Command::ExpandVariable { reference, path: format!("scope:Locals/{name}") });
    poll_until(s, m, name, |m| matches!(m.variables.get(&reference), Some(Children::Loaded(_))));
}

/// The home directory spelled `~` in every path the window shows.
fn tidy(mut m: Model) -> Model {
    let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned()) else { return m };
    let t = |p: &str| p.replacen(&home, "~", 1);
    for f in &mut m.stack {
        f.source_path = f.source_path.as_deref().map(t);
    }
    m.sources = m.sources.into_iter().map(|(k, v)| (t(&k), v)).collect();
    m.breakpoints = m.breakpoints.into_iter().map(|(k, v)| (t(&k), v)).collect();
    m.shown_source = m.shown_source.as_deref().map(t);
    m.program = m.program.as_deref().map(t);
    m.adapter_path = m.adapter_path.as_deref().map(t);
    for line in &mut m.output {
        line.text = t(&line.text);
    }
    m
}

/// `front`: tabs to bring forward; `scroll`: a visible row to put the pointer on, and how
/// many points to wheel its pane down by.
fn shoot(dir: &Path, file: &str, m: &Model, front: &[&str], scroll: Option<(&str, f32)>) {
    let mut h: Harness<'static, HdbgApp> = common::harness_sized(HdbgApp::headless(tidy(m.clone())), egui::vec2(1440.0, 1000.0));
    for tab in front {
        h.get_by_label(tab).click();
        h.run_ok();
    }
    if let Some((row, by)) = scroll {
        h.get_by_label(row).hover();
        h.run_ok();
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -by),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        for _ in 0..10 {
            h.step();
        }
        h.run_ok();
    }
    h.set_render_cursor(false);
    h.run_ok();
    let out = dir.join(file);
    h.render().expect("wgpu render").save(&out).expect("write the png");
    eprintln!("wrote {}", out.display());
}

#[test]
#[ignore]
fn readme_screenshots() {
    let Some(dir) = std::env::var_os("HDBGUI_SCREENSHOTS").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let src = source();

    // 1. Stopped at a breakpoint: locals with two nodes open, the stack, an object's bytes.
    let mut m = Model::default();
    let mut s = Session::new(None);
    s.handle(&mut m, Command::OpenProgram(dll()));
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line: line_of("bp:loop") });
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line: line_of("bp:call") });
    for w in ["total * 2", "point.Label.Length", "list.Count + numbers.Length", "size.Width * size.Height", "nosuch"] {
        s.handle(&mut m, Command::AddWatch(w.into()));
    }
    s.handle(&mut m, Command::Launch);
    poll_until(&mut s, &mut m, "bp:loop", quiet);
    // Off the loop's breakpoint, on to the call.
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line: line_of("bp:loop") });
    s.handle(&mut m, Command::Continue);
    poll_until(&mut s, &mut m, "bp:call", |m| quiet(m) && m.current_location().is_some_and(|(_, l)| l == line_of("bp:call")));
    expand(&mut s, &mut m, "point");
    expand(&mut s, &mut m, "numbers");
    let reference = local(&m, "point").memory_reference.clone().expect("point's memoryReference");
    s.handle(&mut m, Command::OpenMemory { reference });
    s.handle(&mut m, Command::EvaluateRepl("total + point.X".into()));
    s.handle(&mut m, Command::EvaluateRepl("string.Join(\",\", list)".into()));
    poll_until(&mut s, &mut m, "the hex view and the console", |m| {
        quiet(m) && m.memory.is_some() && m.output.iter().filter(|l| l.category == "result").count() == 2
    });
    shoot(&dir, "stopped.png", &m, &[], Some(("count", 250.0)));
    shoot(&dir, "watch.png", &m, &["Watch", "Output"], None);

    // 2. Two calls deep, one step in: the leaf's registers with what the step changed, the
    // stack pointer's memory.
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line: line_of("bp:call") });
    s.handle(&mut m, Command::ToggleBreakpoint { path: src.clone(), line: line_of("bp:inner") });
    s.handle(&mut m, Command::Continue);
    poll_until(&mut s, &mut m, "bp:inner", |m| quiet(m) && m.current_location().is_some_and(|(_, l)| l == line_of("bp:inner")));
    let stops = m.stop_count;
    s.handle(&mut m, Command::StepOver);
    let registers = |m: &Model| {
        let scope = m.registers_scope()?;
        match m.variables.get(&scope.variables_reference)? {
            Children::Loaded(v) => Some(v.clone()),
            _ => None,
        }
    };
    poll_until(&mut s, &mut m, "the step's registers", |m| quiet(m) && m.stop_count > stops && registers(m).is_some());
    let sp = if cfg!(target_arch = "aarch64") { "sp" } else { "rsp" };
    let rows = registers(&m).unwrap();
    let reference = rows.iter().find(|r| r.name == sp).and_then(|r| r.memory_reference.clone()).expect("sp's memoryReference");
    s.handle(&mut m, Command::OpenMemory { reference });
    poll_until(&mut s, &mut m, "the stack's bytes", |m| quiet(m) && m.memory.as_ref().is_some_and(|v| v.bytes.iter().any(Option::is_some)));
    shoot(&dir, "registers.png", &m, &["Registers"], None);

    s.handle(&mut m, Command::Stop);
    poll_until(&mut s, &mut m, "the end", |m| !m.state.is_live());
}
