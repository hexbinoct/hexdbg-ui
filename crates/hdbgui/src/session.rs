//! The only place that touches `dap-client`.
//!
//! Two halves:
//!
//! - [`Core`] is the protocol state machine. It turns [`Command`]s, responses and events into
//!   model updates and [`Effect`]s (requests to send, the adapter to start or end). It does no
//!   I/O beyond reading a source file from disk, so it is unit-tested with recorded DAP
//!   bodies and no adapter.
//! - [`Session`] owns the [`Client`]: it sends what the core asks for with
//!   [`Client::request`], keeps each [`Pending`] with the [`Purpose`] it was sent for, and
//!   polls them with [`Pending::try_take`] every frame. The reader thread's waker calls
//!   `request_repaint`, so the frame never blocks and still wakes when an answer arrives.
//!
//! The DAP sequence it follows:
//! `initialize` → `launch` → (`initialized`) → `setBreakpoints` per file →
//! `setExceptionBreakpoints` → `configurationDone`; and on every `stopped`:
//! `threads` → `stackTrace` → `scopes` → `variables` of each cheap scope, with the watches
//! re-evaluated in the selected frame.
//!
//! The launch asks for hexdbg's `showRegisters`, so a frame's scopes are `Locals` and then
//! `Registers` (or `Registers (partial)` on a caller). Scopes are handled one by one, by what
//! each is ([`Scope::is_registers`]), never by position. The registers are fetched **at every
//! stop**, whether or not their pane is showing: hexdbg marks the scope cheap (one
//! `variables`, ~37 rows), and marking what changed since the thread's previous stop needs
//! that stop's values, which a pane opened later could no longer get.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use dap_client::{requests, Client, Error, Event, Incoming, Pending, Response};
use serde_json::{json, Value};

use crate::command::Command;
use crate::model::{
    child_path, parse_address, scope_path, watch_path, Breakpoint, Children, MemoryView, Model, Scope,
    SessionState, SourceText, StackFrame, ThreadInfo, Variable, Watch, WatchResult,
};

/// Bytes the hex view reads at a time; paging moves by this much.
pub const MEMORY_PAGE: u64 = 512;
/// Frames asked for per `stackTrace`.
pub const STACK_LEVELS: i64 = 200;

/// What a request was sent for: how its response lands in the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Initialize,
    Launch,
    /// `during_config`: one of the configuration phase's, which `configurationDone` waits for.
    SetBreakpoints { path: String, lines: Vec<u32>, during_config: bool },
    SetExceptionBreakpoints,
    ConfigurationDone,
    Threads { epoch: u64 },
    StackTrace { epoch: u64, thread_id: i64 },
    Scopes { epoch: u64, frame_id: i64 },
    Variables { epoch: u64, reference: i64, path: String },
    Watch { epoch: u64, frame_id: Option<i64>, index: usize, expression: String },
    Repl { expression: String },
    /// The hex view's address box held an expression; open memory at its value.
    MemoryAt { epoch: u64, expression: String },
    ReadMemory { generation: u64, offset: i64, count: u64 },
    /// `continue`, `next`, `stepIn`, `stepOut`.
    Resume { command: &'static str },
    Pause,
    Disconnect,
}

/// A request the core wants sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    pub command: &'static str,
    pub arguments: Value,
    pub purpose: Purpose,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Start the adapter, then call [`Core::started`].
    Spawn,
    Send(Outgoing),
    /// Drop the adapter (it is killed if still running).
    Kill,
}

fn send(command: &'static str, arguments: Value, purpose: Purpose) -> Effect {
    Effect::Send(Outgoing { command, arguments, purpose })
}

/// The protocol state machine. No I/O: see the module docs.
#[derive(Debug, Default)]
pub struct Core {
    /// Bumped on every stop and resume: answers about an older stop are dropped.
    epoch: u64,
    /// Bumped on every memory read: only the newest read lands.
    memory_generation: u64,
    launch_sent: bool,
    initialized_seen: bool,
    configuring: bool,
    /// `setBreakpoints` of the configuration phase still unanswered.
    config_pending: usize,
    configured: bool,
    /// `initialize`'s response body.
    capabilities: Value,
    exit_code: Option<i64>,
    ending: bool,
}

impl Core {
    pub fn new() -> Self {
        Self::default()
    }

    /// Breakpoints set now reach the adapter (rather than waiting for the configuration).
    fn accepts_breakpoints(&self) -> bool {
        self.configuring || self.configured
    }

    // ---- commands ---------------------------------------------------------------------

    pub fn on_command(&mut self, model: &mut Model, command: Command) -> Vec<Effect> {
        let mut fx = Vec::new();
        match command {
            Command::OpenProgram(path) => {
                model.remember_program(&path);
                model.program = Some(path);
            }
            Command::SetArgs(args) => model.args = args,
            Command::SetStopAtEntry(b) => model.stop_at_entry = b,
            Command::OpenSourceFile(path) => show_source(model, &path),

            Command::Launch => {
                if model.state.is_live() {
                    return fx;
                }
                if model.program.is_none() {
                    model.last_error = Some("open a program first".into());
                    return fx;
                }
                *self = Core { memory_generation: self.memory_generation, ..Core::default() };
                model.last_error = None;
                model.register_history.clear();
                model.state = SessionState::Launching;
                model.threads.clear();
                model.selected_thread = None;
                model.clear_stop_data();
                for w in &mut model.watches {
                    w.result = WatchResult::NotEvaluated;
                }
                for bps in model.breakpoints.values_mut() {
                    for b in bps {
                        *b = Breakpoint::requested(b.line);
                    }
                }
                if let Some(p) = &model.program {
                    model.push_output("adapter", &format!("--- launching {p}\n"));
                }
                fx.push(Effect::Spawn);
            }

            Command::Continue => self.resume(model, "continue", &mut fx),
            Command::StepOver => self.resume(model, "next", &mut fx),
            Command::StepIn => self.resume(model, "stepIn", &mut fx),
            Command::StepOut => self.resume(model, "stepOut", &mut fx),
            Command::Pause => {
                if model.state == SessionState::Running {
                    let thread = model.command_thread().unwrap_or(0);
                    fx.push(send("pause", requests::thread(thread), Purpose::Pause));
                }
            }
            Command::Stop => {
                if model.state.is_live() {
                    if self.ending {
                        // A second Stop while the first is unanswered: stop waiting.
                        fx.push(Effect::Kill);
                        model.state = SessionState::Exited { code: self.exit_code };
                    } else {
                        self.ending = true;
                        fx.push(send("disconnect", requests::disconnect(true), Purpose::Disconnect));
                    }
                }
            }

            Command::ToggleBreakpoint { path, line } => {
                let bps = model.breakpoints.entry(path.clone()).or_default();
                if let Some(i) = bps.iter().position(|b| b.shown_line() == line || b.line == line) {
                    bps.remove(i);
                } else {
                    bps.push(Breakpoint::requested(line));
                }
                let lines: Vec<u32> = bps.iter().map(|b| b.line).collect();
                if bps.is_empty() {
                    model.breakpoints.remove(&path);
                }
                if model.state.is_live() && self.accepts_breakpoints() {
                    fx.push(send(
                        "setBreakpoints",
                        requests::set_breakpoints(&path, &lines),
                        Purpose::SetBreakpoints { path, lines, during_config: false },
                    ));
                }
            }

            Command::SelectThread(id) => {
                model.selected_thread = Some(id);
                if model.state.is_stopped() {
                    model.clear_stop_data();
                    fx.push(self.stack_trace(id));
                }
            }
            Command::SelectFrame(id) => {
                if model.stack.iter().any(|f| f.id == id) {
                    self.select_frame(model, id, &mut fx);
                }
            }

            Command::ExpandVariable { reference, path } => {
                model.expanded.insert(path.clone());
                if reference > 0 && !model.variables.contains_key(&reference) && model.state.is_stopped() {
                    model.variables.insert(reference, Children::Loading);
                    fx.push(self.variables(reference, path));
                }
            }
            Command::CollapseVariable { path } => {
                model.expanded.remove(&path);
            }

            Command::AddWatch(expression) => {
                let expression = expression.trim().to_string();
                if !expression.is_empty() {
                    model.watches.push(Watch { expression, result: WatchResult::NotEvaluated });
                    let i = model.watches.len() - 1;
                    self.evaluate_watch(model, i, &mut fx);
                }
            }
            Command::RemoveWatch(index) => {
                if index < model.watches.len() {
                    model.watches.remove(index);
                    // Watch tree paths are by index: the ones after it moved.
                    model.expanded.retain(|p| !p.starts_with("watch:"));
                }
            }
            Command::EditWatch { index, expression } => {
                let expression = expression.trim().to_string();
                if expression.is_empty() {
                    return self.on_command(model, Command::RemoveWatch(index));
                }
                if let Some(w) = model.watches.get_mut(index) {
                    w.expression = expression;
                    w.result = WatchResult::NotEvaluated;
                    let prefix = watch_path(index);
                    model.expanded.retain(|p| !p.starts_with(&prefix));
                    self.evaluate_watch(model, index, &mut fx);
                }
            }

            Command::EvaluateRepl(expression) => {
                let expression = expression.trim().to_string();
                if expression.is_empty() {
                    return fx;
                }
                model.push_output("input", &format!("> {expression}\n"));
                if model.state.is_live() {
                    fx.push(send(
                        "evaluate",
                        requests::evaluate(&expression, model.selected_frame, "repl"),
                        Purpose::Repl { expression },
                    ));
                } else {
                    model.push_output("error", "no session to evaluate in\n");
                }
            }

            Command::OpenMemory { reference } => {
                model.memory = Some(MemoryView::new(reference));
                self.read_memory(model, &mut fx);
            }
            Command::OpenMemoryAt(text) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return fx;
                }
                if let Some(address) = parse_address(&text) {
                    return self.on_command(model, Command::OpenMemory { reference: format!("0x{address:x}") });
                }
                if model.state.is_stopped() {
                    fx.push(send(
                        "evaluate",
                        requests::evaluate(&text, model.selected_frame, "watch"),
                        Purpose::MemoryAt { epoch: self.epoch, expression: text },
                    ));
                } else {
                    let mut view = model.memory.take().unwrap_or_else(|| MemoryView::new(""));
                    view.error = Some(format!("'{text}' is an expression; it is evaluated at a stop"));
                    model.memory = Some(view);
                }
            }
            Command::MemoryPage(pages) => {
                if let Some(view) = &mut model.memory {
                    view.offset = view.offset.saturating_add(pages.saturating_mul(MEMORY_PAGE as i64));
                    self.read_memory(model, &mut fx);
                }
            }
        }
        fx
    }

    fn resume(&mut self, model: &Model, command: &'static str, fx: &mut Vec<Effect>) {
        if model.state.is_stopped()
            && let Some(thread) = model.command_thread()
        {
            fx.push(send(command, requests::thread(thread), Purpose::Resume { command }));
        }
    }

    fn stack_trace(&self, thread_id: i64) -> Effect {
        send(
            "stackTrace",
            requests::stack_trace(thread_id, 0, STACK_LEVELS),
            Purpose::StackTrace { epoch: self.epoch, thread_id },
        )
    }

    fn variables(&self, reference: i64, path: String) -> Effect {
        send("variables", requests::variables(reference), Purpose::Variables { epoch: self.epoch, reference, path })
    }

    fn select_frame(&mut self, model: &mut Model, frame_id: i64, fx: &mut Vec<Effect>) {
        model.selected_frame = Some(frame_id);
        model.scopes.clear();
        model.variables.clear();
        if let Some(path) = model.selected_frame().and_then(|f| f.source_path.clone()) {
            show_source(model, &path);
        }
        fx.push(send("scopes", requests::scopes(frame_id), Purpose::Scopes { epoch: self.epoch, frame_id }));
        for i in 0..model.watches.len() {
            self.evaluate_watch(model, i, fx);
        }
    }

    fn evaluate_watch(&self, model: &mut Model, index: usize, fx: &mut Vec<Effect>) {
        let frame_id = model.selected_frame;
        let Some(w) = model.watches.get_mut(index) else { return };
        if !model.state.is_stopped() {
            w.result = WatchResult::NotEvaluated;
            return;
        }
        w.result = WatchResult::Pending;
        fx.push(send(
            "evaluate",
            requests::evaluate(&w.expression, frame_id, "watch"),
            Purpose::Watch { epoch: self.epoch, frame_id, index, expression: w.expression.clone() },
        ));
    }

    fn read_memory(&mut self, model: &mut Model, fx: &mut Vec<Effect>) {
        let stopped = model.state.is_stopped();
        let Some(view) = &mut model.memory else { return };
        if view.reference.is_empty() {
            return;
        }
        if !stopped {
            view.loading = false;
            view.error = Some("memory is read at a stop".into());
            return;
        }
        self.memory_generation += 1;
        view.loading = true;
        view.error = None;
        fx.push(send(
            "readMemory",
            requests::read_memory(&view.reference, view.offset, MEMORY_PAGE),
            Purpose::ReadMemory { generation: self.memory_generation, offset: view.offset, count: MEMORY_PAGE },
        ));
    }

    /// The configuration phase: every file's breakpoints, the default exception filters, then
    /// `configurationDone` once the breakpoints are answered.
    fn configure(&mut self, model: &Model, fx: &mut Vec<Effect>) {
        if self.configuring || self.configured {
            return;
        }
        self.configuring = true;
        for (path, bps) in &model.breakpoints {
            let lines: Vec<u32> = bps.iter().map(|b| b.line).collect();
            self.config_pending += 1;
            fx.push(send(
                "setBreakpoints",
                requests::set_breakpoints(path, &lines),
                Purpose::SetBreakpoints { path: path.clone(), lines, during_config: true },
            ));
        }
        if let Some(filters) = self.capabilities["exceptionBreakpointFilters"].as_array() {
            let defaults: Vec<&str> = filters
                .iter()
                .filter(|f| f["default"].as_bool() == Some(true))
                .filter_map(|f| f["filter"].as_str())
                .collect();
            fx.push(send(
                "setExceptionBreakpoints",
                json!({ "filters": defaults }),
                Purpose::SetExceptionBreakpoints,
            ));
        }
        self.finish_configuration(fx);
    }

    fn finish_configuration(&mut self, fx: &mut Vec<Effect>) {
        if self.configuring && self.config_pending == 0 {
            self.configuring = false;
            self.configured = true;
            let done = self.capabilities["supportsConfigurationDoneRequest"].as_bool() != Some(false);
            if done {
                fx.push(send("configurationDone", requests::configuration_done(), Purpose::ConfigurationDone));
            }
        }
    }

    // ---- the adapter ------------------------------------------------------------------

    /// The adapter is running: start the handshake.
    pub fn started(&mut self) -> Vec<Effect> {
        vec![send("initialize", requests::initialize(), Purpose::Initialize)]
    }

    /// The adapter could not be started.
    pub fn spawn_failed(&mut self, model: &mut Model, error: &str) {
        model.state = SessionState::NoSession;
        model.last_error = Some(format!("could not start the adapter: {error}"));
        model.push_output("error", &format!("could not start the adapter: {error}\n"));
    }

    /// The adapter's stdout closed.
    pub fn closed(&mut self, model: &mut Model, exit_code: Option<i32>, stderr_tail: &str) -> Vec<Effect> {
        let code = exit_code.map_or_else(|| "no exit code".to_string(), |c| format!("exit code {c}"));
        if model.state.is_live() {
            model.state = SessionState::Exited { code: self.exit_code };
            if !self.ending {
                model.last_error = Some(format!("the adapter exited ({code})"));
            }
        }
        if !self.ending || !stderr_tail.trim().is_empty() {
            model.push_output("adapter", &format!("adapter exited ({code})\n"));
        }
        if !stderr_tail.trim().is_empty() {
            let mut tail = stderr_tail.to_string();
            if !tail.ends_with('\n') {
                tail.push('\n');
            }
            model.push_output("adapter", &tail);
        }
        self.ending = true;
        vec![Effect::Kill]
    }

    // ---- events -----------------------------------------------------------------------

    pub fn on_event(&mut self, model: &mut Model, event: &Event) -> Vec<Effect> {
        let mut fx = Vec::new();
        let body = &event.body;
        match event.event.as_str() {
            "initialized" => {
                self.initialized_seen = true;
                // `initialized` may come before `launch` is even sent (hexdbg sends it right
                // after `initialize`); the configuration follows the launch.
                if self.launch_sent {
                    self.configure(model, &mut fx);
                }
            }
            "stopped" => {
                self.epoch += 1;
                model.stop_count += 1;
                let thread_id = body["threadId"].as_i64();
                let description = body["description"].as_str().or(body["text"].as_str()).map(str::to_string);
                model.state = SessionState::Stopped {
                    reason: body["reason"].as_str().unwrap_or("unknown").to_string(),
                    thread_id,
                    description,
                };
                if thread_id.is_some() {
                    model.selected_thread = thread_id;
                }
                model.clear_stop_data();
                for w in &mut model.watches {
                    w.result = WatchResult::Pending;
                }
                fx.push(send("threads", json!({}), Purpose::Threads { epoch: self.epoch }));
                // The hex view shows this stop's bytes.
                self.read_memory(model, &mut fx);
            }
            "continued" => self.running(model),
            "output" => {
                let category = body["category"].as_str().unwrap_or("console");
                if category != "telemetry"
                    && let Some(text) = body["output"].as_str()
                {
                    model.push_output(category, text);
                }
            }
            "breakpoint" => {
                let b = &body["breakpoint"];
                if let Some(id) = b["id"].as_i64() {
                    for bp in model.breakpoints.values_mut().flatten() {
                        if bp.id == Some(id) {
                            apply_breakpoint(bp, b);
                        }
                    }
                }
            }
            "thread" => {
                if let Some(id) = body["threadId"].as_i64() {
                    match body["reason"].as_str() {
                        Some("started") if !model.threads.iter().any(|t| t.id == id) => {
                            model.threads.push(ThreadInfo { id, name: format!("Thread {id}") });
                        }
                        Some("exited") => model.threads.retain(|t| t.id != id),
                        _ => {}
                    }
                }
            }
            "exited" => {
                self.exit_code = body["exitCode"].as_i64();
                model.state = SessionState::Exited { code: self.exit_code };
                model.clear_stop_data();
            }
            "terminated" => {
                if model.state.is_live() {
                    model.state = SessionState::Exited { code: self.exit_code };
                    model.clear_stop_data();
                }
                if !self.ending {
                    self.ending = true;
                    fx.push(send("disconnect", requests::disconnect(false), Purpose::Disconnect));
                }
            }
            "invalidated" if model.state.is_stopped() => {
                // Values changed under us (a setVariable, say): refetch this stop.
                self.epoch += 1;
                model.clear_stop_data();
                fx.push(send("threads", json!({}), Purpose::Threads { epoch: self.epoch }));
            }
            _ => {}
        }
        fx
    }

    fn running(&mut self, model: &mut Model) {
        if model.state.is_stopped() || model.state == SessionState::Launching {
            self.epoch += 1;
            model.state = SessionState::Running;
            model.clear_stop_data();
            for w in &mut model.watches {
                w.result = WatchResult::NotEvaluated;
            }
        }
    }

    // ---- responses --------------------------------------------------------------------

    pub fn on_response(
        &mut self,
        model: &mut Model,
        purpose: Purpose,
        result: Result<Response, Error>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        let result = match result {
            // The adapter exited first: `Incoming::Closed` says so, once.
            Err(Error::Closed) => return fx,
            Err(Error::Failed(r)) => Err(r.message.clone().unwrap_or_else(|| format!("{} failed", r.command))),
            Err(e) => Err(e.to_string()),
            Ok(r) => Ok(r),
        };
        match purpose {
            Purpose::Initialize => match result {
                Ok(r) => {
                    self.capabilities = r.body;
                    let program = model.program.clone().unwrap_or_default();
                    let cwd = Path::new(&program).parent().map(|p| p.to_string_lossy().into_owned());
                    fx.push(send(
                        "launch",
                        requests::show_registers(requests::launch(
                            &program,
                            &model.args,
                            cwd.as_deref().filter(|c| !c.is_empty()),
                            model.stop_at_entry,
                        )),
                        Purpose::Launch,
                    ));
                    self.launch_sent = true;
                    if self.initialized_seen {
                        self.configure(model, &mut fx);
                    }
                }
                Err(m) => self.fail_session(model, &format!("initialize failed: {m}"), &mut fx),
            },
            Purpose::Launch => match result {
                Ok(_) => {
                    if model.state == SessionState::Launching {
                        model.state = SessionState::Running;
                    }
                }
                Err(m) => self.fail_session(model, &format!("launch failed: {m}"), &mut fx),
            },
            Purpose::SetBreakpoints { path, lines, during_config } => {
                if let Some(bps) = model.breakpoints.get_mut(&path)
                    && bps.iter().map(|b| b.line).eq(lines.iter().copied())
                {
                    match &result {
                        Ok(r) => {
                            let answered = r.body["breakpoints"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                            for (bp, b) in bps.iter_mut().zip(answered) {
                                apply_breakpoint(bp, b);
                            }
                        }
                        Err(m) => {
                            for bp in bps.iter_mut() {
                                bp.verified = false;
                                bp.message = Some(m.clone());
                            }
                        }
                    }
                }
                if during_config {
                    self.config_pending = self.config_pending.saturating_sub(1);
                    self.finish_configuration(&mut fx);
                }
            }
            Purpose::SetExceptionBreakpoints | Purpose::ConfigurationDone | Purpose::Pause => {
                if let Err(m) = result {
                    model.push_output("error", &format!("{m}\n"));
                }
            }
            Purpose::Threads { epoch } => {
                if epoch != self.epoch {
                    return fx;
                }
                match result {
                    Ok(r) => {
                        model.threads = r.body["threads"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|t| {
                                Some(ThreadInfo {
                                    id: t["id"].as_i64()?,
                                    name: t["name"].as_str().unwrap_or("").to_string(),
                                })
                            })
                            .collect();
                        if !model.selected_thread.is_some_and(|s| model.threads.iter().any(|t| t.id == s)) {
                            model.selected_thread = model.threads.first().map(|t| t.id);
                        }
                        if let Some(t) = model.selected_thread {
                            fx.push(self.stack_trace(t));
                        }
                    }
                    Err(m) => model.push_output("error", &format!("threads: {m}\n")),
                }
            }
            Purpose::StackTrace { epoch, thread_id } => {
                if epoch != self.epoch || model.selected_thread != Some(thread_id) {
                    return fx;
                }
                match result {
                    Ok(r) => {
                        model.stack = r.body["stackFrames"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(parse_frame)
                            .collect();
                        // The top frame, unless it has no source and a frame below does.
                        let pick = model
                            .stack
                            .iter()
                            .find(|f| f.source_path.is_some())
                            .or(model.stack.first())
                            .map(|f| f.id);
                        if let Some(id) = pick {
                            self.select_frame(model, id, &mut fx);
                        }
                    }
                    Err(m) => model.push_output("error", &format!("stackTrace: {m}\n")),
                }
            }
            Purpose::Scopes { epoch, frame_id } => {
                if epoch != self.epoch || model.selected_frame != Some(frame_id) {
                    return fx;
                }
                match result {
                    Ok(r) => {
                        model.scopes = r.body["scopes"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                            .iter()
                            .map(|s| Scope {
                                name: s["name"].as_str().unwrap_or("").to_string(),
                                variables_reference: s["variablesReference"].as_i64().unwrap_or(0),
                                expensive: s["expensive"].as_bool().unwrap_or(false),
                                presentation_hint: s["presentationHint"].as_str().map(str::to_string),
                                partial: s["hexdbgPartial"].as_bool().unwrap_or(false),
                            })
                            .collect();
                        // Every cheap scope, Registers included (see the module docs).
                        let fetch: Vec<(i64, String)> = model
                            .scopes
                            .iter()
                            .filter(|s| s.variables_reference > 0)
                            .filter(|s| !s.expensive || model.expanded.contains(&scope_path(&s.name)))
                            .map(|s| (s.variables_reference, scope_path(&s.name)))
                            .collect();
                        for (reference, path) in fetch {
                            model.variables.insert(reference, Children::Loading);
                            fx.push(self.variables(reference, path));
                        }
                    }
                    Err(m) => model.push_output("error", &format!("scopes: {m}\n")),
                }
            }
            Purpose::Variables { epoch, reference, path } => {
                if epoch != self.epoch {
                    return fx;
                }
                match result {
                    Ok(r) => {
                        let vars: Vec<Variable> = r.body["variables"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                            .iter()
                            .map(|v| parse_variable(v, "value"))
                            .collect();
                        // Nodes the user had open stay open: fetch their children too.
                        for v in &vars {
                            let p = child_path(&path, &v.name);
                            if v.variables_reference > 0
                                && model.expanded.contains(&p)
                                && !model.variables.contains_key(&v.variables_reference)
                            {
                                model.variables.insert(v.variables_reference, Children::Loading);
                                fx.push(self.variables(v.variables_reference, p));
                            }
                        }
                        model.variables.insert(reference, Children::Loaded(vars));
                        model.note_registers();
                    }
                    Err(m) => {
                        model.variables.insert(reference, Children::Failed(m));
                    }
                }
            }
            Purpose::Watch { epoch, frame_id, index, expression } => {
                if epoch != self.epoch || frame_id != model.selected_frame {
                    return fx;
                }
                let Some(w) = model.watches.get_mut(index).filter(|w| w.expression == expression) else {
                    return fx;
                };
                match result {
                    Ok(r) => {
                        let mut v = parse_variable(&r.body, "result");
                        v.name = expression;
                        let reference = v.variables_reference;
                        w.result = WatchResult::Value(v);
                        let p = watch_path(index);
                        if reference > 0 && model.expanded.contains(&p) && !model.variables.contains_key(&reference) {
                            model.variables.insert(reference, Children::Loading);
                            fx.push(self.variables(reference, p));
                        }
                    }
                    Err(m) => w.result = WatchResult::Refused(m),
                }
            }
            Purpose::Repl { .. } => match result {
                Ok(r) => {
                    let mut text = r.body["result"].as_str().unwrap_or("").to_string();
                    text.push('\n');
                    model.push_output("result", &text);
                }
                Err(m) => model.push_output("error", &format!("{m}\n")),
            },
            Purpose::MemoryAt { epoch, expression } => {
                if epoch != self.epoch {
                    return fx;
                }
                let reference = result.as_ref().ok().and_then(|r| r.body["memoryReference"].as_str().map(str::to_string));
                match (result, reference) {
                    (Ok(_), Some(reference)) => {
                        fx.extend(self.on_command(model, Command::OpenMemory { reference }));
                    }
                    (Ok(_), None) => {
                        let mut view = MemoryView::new("");
                        view.error = Some(format!("'{expression}' has no memory reference"));
                        model.memory = Some(view);
                    }
                    (Err(m), _) => {
                        let mut view = MemoryView::new("");
                        view.error = Some(m);
                        model.memory = Some(view);
                    }
                }
            }
            Purpose::ReadMemory { generation, offset, count } => {
                if generation != self.memory_generation {
                    return fx;
                }
                let Some(view) = &mut model.memory else { return fx };
                view.loading = false;
                match result {
                    Ok(r) => apply_memory(view, offset, count, &r.body),
                    Err(m) => {
                        view.bytes.clear();
                        view.error = Some(m);
                    }
                }
            }
            Purpose::Resume { command } => match result {
                Ok(_) => self.running(model),
                Err(m) => model.push_output("error", &format!("{command}: {m}\n")),
            },
            Purpose::Disconnect => {
                if model.state.is_live() {
                    model.state = SessionState::Exited { code: self.exit_code };
                    model.clear_stop_data();
                }
                fx.push(Effect::Kill);
            }
        }
        fx
    }

    fn fail_session(&mut self, model: &mut Model, message: &str, fx: &mut Vec<Effect>) {
        model.last_error = Some(message.to_string());
        model.push_output("error", &format!("{message}\n"));
        model.state = SessionState::NoSession;
        self.ending = true;
        fx.push(Effect::Kill);
    }
}

fn apply_breakpoint(bp: &mut Breakpoint, b: &Value) {
    bp.verified = b["verified"].as_bool().unwrap_or(false);
    bp.bound_line = b["line"].as_u64().map(|l| l as u32);
    bp.message = b["message"].as_str().map(str::to_string);
    if let Some(id) = b["id"].as_i64() {
        bp.id = Some(id);
    }
}

fn parse_frame(f: &Value) -> Option<StackFrame> {
    Some(StackFrame {
        id: f["id"].as_i64()?,
        name: f["name"].as_str().unwrap_or("").to_string(),
        source_path: f["source"]["path"].as_str().map(str::to_string),
        source_name: f["source"]["name"].as_str().map(str::to_string),
        line: f["line"].as_u64().unwrap_or(0) as u32,
        column: f["column"].as_u64().unwrap_or(0) as u32,
        instruction_pointer: f["instructionPointerReference"].as_str().map(str::to_string),
        presentation_hint: f["presentationHint"].as_str().map(str::to_string),
    })
}

/// A `Variable` (field `value`) or an `evaluate` body (field `result`).
fn parse_variable(v: &Value, value_field: &str) -> Variable {
    Variable {
        name: v["name"].as_str().unwrap_or("").to_string(),
        value: v[value_field].as_str().unwrap_or("").to_string(),
        type_name: v["type"].as_str().map(str::to_string),
        variables_reference: v["variablesReference"].as_i64().unwrap_or(0),
        memory_reference: v["memoryReference"].as_str().map(str::to_string),
        evaluate_name: v["evaluateName"].as_str().map(str::to_string),
        lazy: v["presentationHint"]["lazy"].as_bool().unwrap_or(false),
    }
}

/// Lay a `readMemory` body over the requested range. The request asked for `count` bytes at
/// `reference + offset`; the adapter answers with the address of its first byte, the bytes
/// it read, and how many after them it could not. Everything not in `data` stays `None`.
fn apply_memory(view: &mut MemoryView, offset: i64, count: u64, body: &Value) {
    let Some(read) = requests::memory(body) else {
        view.bytes.clear();
        view.error = Some("the adapter's readMemory answer has no address, or its data is not base64".into());
        return;
    };
    let base = parse_address(&view.reference).map_or(read.address, |a| a.wrapping_add_signed(offset));
    let mut bytes = vec![None; count as usize];
    if let Some(start) = read.address.checked_sub(base) {
        for (i, b) in read.data.into_iter().enumerate() {
            if let Some(slot) = (start as usize).checked_add(i).and_then(|p| bytes.get_mut(p)) {
                *slot = Some(b);
            }
        }
    }
    view.base = Some(base);
    view.offset = offset;
    view.bytes = bytes;
    view.error = None;
}

/// Read a source file into the cache (once) and show it.
fn show_source(model: &mut Model, path: &str) {
    if !model.sources.contains_key(path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => SourceText::Loaded(Arc::from(t)),
            Err(e) => SourceText::Failed(format!("{path}: {e}")),
        };
        model.sources.insert(path.to_string(), text);
    }
    model.shown_source = Some(path.to_string());
}

// ---- the I/O shell ---------------------------------------------------------------------

/// The live session: a [`Core`] plus the adapter it drives.
pub struct Session {
    core: Core,
    client: Option<Client>,
    events: Option<Receiver<Incoming>>,
    pending: Vec<(Pending, Purpose)>,
    /// Where the adapter is; `None` means find it with [`dap_client::locate_hexdbg`].
    adapter: Option<PathBuf>,
    repaint: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Session {
    pub fn new(adapter: Option<PathBuf>) -> Self {
        Self { core: Core::new(), client: None, events: None, pending: Vec::new(), adapter, repaint: None }
    }

    /// What the reader thread calls after every message (the UI's `request_repaint`).
    pub fn set_repaint(&mut self, repaint: impl Fn() + Send + Sync + 'static) {
        self.repaint = Some(Arc::new(repaint));
    }

    pub fn handle(&mut self, model: &mut Model, command: Command) {
        let fx = self.core.on_command(model, command);
        self.apply(model, fx);
    }

    /// Take every answer and event that has arrived. Never blocks.
    pub fn poll(&mut self, model: &mut Model) {
        // Responses first: a response is always sent before the events it causes.
        let mut i = 0;
        while i < self.pending.len() {
            if let Some(result) = self.pending[i].0.try_take() {
                let (_, purpose) = self.pending.swap_remove(i);
                let fx = self.core.on_response(model, purpose, result);
                self.apply(model, fx);
            } else {
                i += 1;
            }
        }
        while let Some(rx) = &self.events {
            let incoming = match rx.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Incoming::Closed { exit_code: None, stderr_tail: String::new() },
            };
            let fx = match incoming {
                Incoming::Event(e) => self.core.on_event(model, &e),
                Incoming::Closed { exit_code, stderr_tail } => {
                    self.events = None;
                    self.core.closed(model, exit_code, &stderr_tail)
                }
            };
            self.apply(model, fx);
        }
    }

    fn apply(&mut self, model: &mut Model, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Spawn => {
                    let fx = self.spawn(model);
                    self.apply(model, fx);
                }
                Effect::Send(o) => match &self.client {
                    Some(c) => match c.request(o.command, o.arguments) {
                        Ok(p) => self.pending.push((p, o.purpose)),
                        Err(err) => {
                            let fx = self.core.on_response(model, o.purpose, Err(err));
                            self.apply(model, fx);
                        }
                    },
                    None => model.push_output("error", &format!("{}: no adapter\n", o.command)),
                },
                Effect::Kill => {
                    if let Some(c) = self.client.take() {
                        c.kill();
                    }
                    self.pending.clear();
                }
            }
        }
    }

    fn spawn(&mut self, model: &mut Model) -> Vec<Effect> {
        if let Some(c) = self.client.take() {
            c.kill();
        }
        self.pending.clear();
        if let Some(p) = std::env::var_os("HEXDBG_PATH")
            && !Path::new(&p).is_file()
        {
            // locate_hexdbg falls through to the next place silently; say so.
            let warning = format!("HEXDBG_PATH is set to {}, which is not a file; looking elsewhere", p.to_string_lossy());
            model.push_output("error", &format!("{warning}\n"));
        }
        let Some(path) = self.adapter.clone().or_else(dap_client::locate_hexdbg) else {
            self.core.spawn_failed(model, "hexdbg not found (set HEXDBG_PATH)");
            return Vec::new();
        };
        model.adapter_path = Some(path.display().to_string());
        match Client::spawn(&path, &[]) {
            Ok((client, events)) => {
                if let Some(r) = &self.repaint {
                    let r = Arc::clone(r);
                    client.set_waker(move || r());
                }
                self.client = Some(client);
                self.events = Some(events);
                self.core.started()
            }
            Err(e) => {
                self.core.spawn_failed(model, &e.to_string());
                Vec::new()
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(c) = self.client.take() {
            c.kill();
        }
    }
}

#[cfg(test)]
mod tests;
