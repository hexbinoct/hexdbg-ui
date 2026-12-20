//! Plain data for everything the panes show.
//!
//! The model is written by `session.rs` (from DAP responses and events) and by nothing else;
//! panes only read it. Every field holds what the adapter said, not a guess: a refused
//! evaluation is a [`WatchResult::Refused`] carrying the adapter's message, an unreadable byte
//! is `None` in [`MemoryView::bytes`], never zero.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Where the debug session is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    NoSession,
    /// The adapter is starting, or the program has not run its first instruction yet.
    Launching,
    Running,
    Stopped {
        /// DAP's `reason`: `breakpoint`, `step`, `pause`, `exception`, `entry`, ...
        reason: String,
        thread_id: Option<i64>,
        /// `description` or `text`, when the adapter sent one (an exception's message).
        description: Option<String>,
    },
    Exited {
        code: Option<i64>,
    },
}

impl SessionState {
    /// A session whose adapter is alive: commands can be sent to it.
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Launching | Self::Running | Self::Stopped { .. })
    }

    pub fn is_stopped(&self) -> bool {
        matches!(self, Self::Stopped { .. })
    }

    /// The status bar's words.
    pub fn label(&self) -> String {
        match self {
            Self::NoSession => "No session".into(),
            Self::Launching => "Launching".into(),
            Self::Running => "Running".into(),
            Self::Stopped { reason, description, .. } => match description {
                Some(d) if !d.is_empty() => format!("Stopped ({reason}): {d}"),
                _ => format!("Stopped ({reason})"),
            },
            Self::Exited { code: Some(c) } => format!("Exited with code {c}"),
            Self::Exited { code: None } => "Exited".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadInfo {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    pub id: i64,
    pub name: String,
    /// `source.path`, when the frame has source.
    pub source_path: Option<String>,
    /// `source.name` (shown when there is no path).
    pub source_name: Option<String>,
    pub line: u32,
    pub column: u32,
    pub instruction_pointer: Option<String>,
    /// `presentationHint`: `normal`, `label` or `subtle`.
    pub presentation_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub name: String,
    pub variables_reference: i64,
    pub expensive: bool,
    /// `presentationHint` (`locals`, `arguments`, `registers`, ...).
    pub presentation_hint: Option<String>,
    /// hexdbg's `hexdbgPartial`: a caller frame's `Registers (partial)`, which lists only the
    /// registers an unwind restores (the rest are not this frame's to show).
    pub partial: bool,
}

impl Scope {
    /// A frame's machine registers (hexdbg's `showRegisters`): DAP's `registers` hint, or,
    /// from an adapter that sends no hint, the name.
    pub fn is_registers(&self) -> bool {
        match self.presentation_hint.as_deref() {
            Some(hint) => hint == "registers",
            None => self.name == "Registers" || self.name.starts_with("Registers ("),
        }
    }
}

/// Register values by tree path (`scope:Registers/pc`, `scope:Registers/cpsr/Z`), as the
/// adapter wrote them.
pub type RegisterValues = BTreeMap<String, String>;

/// One thread's register values, for marking what changed between its stops.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadRegisters {
    /// The [`Model::stop_count`] `current` was read at.
    pub stop: u64,
    /// The leaf frame's registers at that stop (only what was read: an unexpanded group is
    /// not in it).
    pub current: RegisterValues,
    /// The same at the thread's stop before that one.
    pub previous: Option<RegisterValues>,
}

/// One row of a variables tree, or a watch's value.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    /// > 0 when the value has children, fetched with `variables` on expand.
    pub variables_reference: i64,
    pub memory_reference: Option<String>,
    pub evaluate_name: Option<String>,
    /// `presentationHint.lazy`: the value is a placeholder until expanded (a getter that
    /// needs to run in the program).
    pub lazy: bool,
}

/// The children of one `variablesReference`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Children {
    Loading,
    Loaded(Vec<Variable>),
    /// The adapter refused the `variables` request; its message.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    pub expression: String,
    pub result: WatchResult,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchResult {
    /// No stop to evaluate it in.
    NotEvaluated,
    Pending,
    Value(Variable),
    /// `success: false`: the adapter's message, shown as is.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputLine {
    /// DAP's `category` (`console`, `stdout`, `stderr`, ...), or hdbgui's own: `input` (an
    /// expression the user typed), `result`, `error`, `adapter` (the adapter's stderr).
    pub category: String,
    /// One line, without its newline.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    /// The line the user asked for.
    pub line: u32,
    pub verified: bool,
    /// The line the adapter bound it to (may differ from `line`).
    pub bound_line: Option<u32>,
    /// The adapter's message (why it is unverified, usually).
    pub message: Option<String>,
    /// The adapter's id, for `breakpoint` events.
    pub id: Option<i64>,
}

impl Breakpoint {
    pub fn requested(line: u32) -> Self {
        Self { line, verified: false, bound_line: None, message: None, id: None }
    }

    /// The line it shows on: where the adapter bound it, else where it was asked for.
    pub fn shown_line(&self) -> u32 {
        self.bound_line.unwrap_or(self.line)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceText {
    Loaded(Arc<str>),
    /// Could not be read; the reason.
    Failed(String),
}

/// The hex view: `bytes[i]` is the byte at `base + i`, `None` where the adapter said it is
/// unreadable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryView {
    /// The `memoryReference` (or `0x` address) the view was opened at.
    pub reference: String,
    /// Bytes from `reference` to the first byte shown (paging moves it).
    pub offset: i64,
    /// The address of `bytes[0]`, once known.
    pub base: Option<u64>,
    pub bytes: Vec<Option<u8>>,
    pub loading: bool,
    pub error: Option<String>,
}

impl MemoryView {
    pub fn new(reference: impl Into<String>) -> Self {
        Self { reference: reference.into(), offset: 0, base: None, bytes: Vec::new(), loading: false, error: None }
    }
}

/// Everything the panes show.
#[derive(Clone, Debug)]
pub struct Model {
    pub state: SessionState,
    /// The hexdbg binary this session runs (or will run), for the status bar.
    pub adapter_path: Option<String>,
    /// The last thing that went wrong outside a pane (a launch the adapter refused, the
    /// adapter dying), for the status bar.
    pub last_error: Option<String>,

    /// The program to launch (a built `.dll`).
    pub program: Option<String>,
    pub args: Vec<String>,
    pub stop_at_entry: bool,
    pub recent_programs: Vec<String>,

    pub threads: Vec<ThreadInfo>,
    pub selected_thread: Option<i64>,
    /// The selected thread's stack, top first.
    pub stack: Vec<StackFrame>,
    pub selected_frame: Option<i64>,
    /// The selected frame's scopes.
    pub scopes: Vec<Scope>,
    /// Children by `variablesReference`, filled lazily.
    pub variables: HashMap<i64, Children>,
    /// Tree paths the user has expanded (`scope:Locals/person/First`). Kept across stops, so
    /// a step keeps the same nodes open.
    pub expanded: HashSet<String>,

    pub watches: Vec<Watch>,
    pub output: Vec<OutputLine>,
    /// The last output line has no newline yet (the next `output` event continues it).
    pub output_partial: bool,

    /// Per source path, the breakpoints in the order sent in `setBreakpoints`.
    pub breakpoints: BTreeMap<String, Vec<Breakpoint>>,
    pub sources: HashMap<String, SourceText>,
    /// The file the source pane shows.
    pub shown_source: Option<String>,

    pub memory: Option<MemoryView>,

    /// Bumped on every `stopped` event (not on an `invalidated` refetch, which is the same
    /// stop).
    pub stop_count: u64,
    /// Per thread, the leaf frame's register values at its last two stops.
    pub register_history: HashMap<i64, ThreadRegisters>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            state: SessionState::NoSession,
            adapter_path: None,
            last_error: None,
            program: None,
            args: Vec::new(),
            stop_at_entry: false,
            recent_programs: Vec::new(),
            threads: Vec::new(),
            selected_thread: None,
            stack: Vec::new(),
            selected_frame: None,
            scopes: Vec::new(),
            variables: HashMap::new(),
            expanded: HashSet::new(),
            watches: Vec::new(),
            output: Vec::new(),
            output_partial: false,
            breakpoints: BTreeMap::new(),
            sources: HashMap::new(),
            shown_source: None,
            memory: None,
            stop_count: 0,
            register_history: HashMap::new(),
        }
    }
}

/// The longest the recent-programs list gets.
pub const RECENT_MAX: usize = 10;

impl Model {
    pub fn selected_frame(&self) -> Option<&StackFrame> {
        let id = self.selected_frame?;
        self.stack.iter().find(|f| f.id == id)
    }

    /// The selected frame's source position, when it has one: the source pane's current line.
    pub fn current_location(&self) -> Option<(&str, u32)> {
        let frame = self.selected_frame()?;
        Some((frame.source_path.as_deref()?, frame.line))
    }

    /// The selected frame's `Registers` scope, when the adapter sent one.
    pub fn registers_scope(&self) -> Option<&Scope> {
        self.scopes.iter().find(|s| s.is_registers())
    }

    /// The register values of the selected frame read so far at this stop, by tree path: only
    /// a complete (leaf) set, since a caller's partial set is not comparable with a leaf's.
    pub fn register_values(&self) -> Option<RegisterValues> {
        let scope = self.registers_scope().filter(|s| !s.partial && s.variables_reference > 0)?;
        let mut out = RegisterValues::new();
        self.collect_values(scope.variables_reference, &scope_path(&scope.name), &mut out);
        (!out.is_empty()).then_some(out)
    }

    fn collect_values(&self, reference: i64, path: &str, out: &mut RegisterValues) {
        if let Some(Children::Loaded(vars)) = self.variables.get(&reference) {
            for v in vars {
                let p = child_path(path, &v.name);
                if v.variables_reference > 0 {
                    self.collect_values(v.variables_reference, &p, out);
                }
                out.insert(p, v.value.clone());
            }
        }
    }

    /// Record the selected thread's register values read at this stop. The first values of
    /// a new stop push the thread's last ones back to `previous`.
    pub fn note_registers(&mut self) {
        let (Some(thread), Some(values)) = (self.selected_thread, self.register_values()) else { return };
        let stop = self.stop_count;
        let h = self.register_history.entry(thread).or_default();
        if h.stop != stop {
            if !h.current.is_empty() {
                h.previous = Some(std::mem::take(&mut h.current));
            }
            h.stop = stop;
        }
        h.current.extend(values);
    }

    /// Tree paths of the shown registers whose value differs from the selected thread's
    /// previous stop. A register not read at that stop (a group that was closed) is not
    /// marked: there is nothing to compare it with.
    pub fn changed_registers(&self) -> HashSet<String> {
        let Some(previous) = self
            .selected_thread
            .and_then(|t| self.register_history.get(&t))
            .filter(|h| h.stop == self.stop_count)
            .and_then(|h| h.previous.as_ref())
        else {
            return HashSet::new();
        };
        self.register_values()
            .unwrap_or_default()
            .into_iter()
            .filter(|(p, v)| previous.get(p).is_some_and(|old| old != v))
            .map(|(p, _)| p)
            .collect()
    }

    /// Whether the selected frame is the top of the stack (the line that runs next).
    pub fn selected_frame_is_top(&self) -> bool {
        self.stack.first().map(|f| f.id) == self.selected_frame
    }

    /// The thread resume and step commands act on.
    pub fn command_thread(&self) -> Option<i64> {
        if let SessionState::Stopped { thread_id: Some(t), .. } = &self.state
            && self.selected_thread.is_none()
        {
            return Some(*t);
        }
        self.selected_thread.or_else(|| self.threads.first().map(|t| t.id))
    }

    pub fn breakpoint_on(&self, path: &str, line: u32) -> Option<&Breakpoint> {
        self.breakpoints.get(path)?.iter().find(|b| b.shown_line() == line || b.line == line)
    }

    /// Remember a program at the front of the recent list.
    pub fn remember_program(&mut self, path: &str) {
        self.recent_programs.retain(|p| p != path);
        self.recent_programs.insert(0, path.to_string());
        self.recent_programs.truncate(RECENT_MAX);
    }

    /// Append adapter output, splitting it into lines; a chunk without a trailing newline
    /// is continued by the next one of the same category.
    pub fn push_output(&mut self, category: &str, text: &str) {
        let mut rest = text;
        if self.output_partial
            && let Some(last) = self.output.last_mut()
            && last.category == category
        {
            let (head, tail, more) = split_first_line(rest);
            last.text.push_str(head);
            self.output_partial = !more;
            if !more {
                return;
            }
            rest = tail;
        }
        self.output_partial = false;
        while !rest.is_empty() {
            let (head, tail, more) = split_first_line(rest);
            self.output.push(OutputLine { category: category.to_string(), text: head.to_string() });
            if !more {
                self.output_partial = true;
            }
            rest = tail;
        }
    }

    /// Clear what belongs to one stop: the stack, scopes and variables. Expanded paths stay.
    pub fn clear_stop_data(&mut self) {
        self.stack.clear();
        self.selected_frame = None;
        self.scopes.clear();
        self.variables.clear();
    }
}

/// `(line, rest, had_newline)`; `\r\n` counts as one newline.
fn split_first_line(s: &str) -> (&str, &str, bool) {
    match s.find('\n') {
        Some(i) => (s[..i].strip_suffix('\r').unwrap_or(&s[..i]), &s[i + 1..], true),
        None => (s, "", false),
    }
}

/// Tree path of a scope's root.
pub fn scope_path(scope: &str) -> String {
    format!("scope:{scope}")
}

/// Tree path of a watch's root.
pub fn watch_path(index: usize) -> String {
    format!("watch:{index}")
}

/// Tree path of a child.
pub fn child_path(parent: &str, name: &str) -> String {
    format!("{parent}/{name}")
}

/// `0x...` hex or decimal, as DAP writes addresses.
pub fn parse_address(text: &str) -> Option<u64> {
    let t = text.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => t.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_splits_lines_and_continues_a_partial_one() {
        let mut m = Model::default();
        m.push_output("stdout", "a\nb");
        m.push_output("stdout", "c\nd\n");
        m.push_output("stderr", "e\n");
        let lines: Vec<_> = m.output.iter().map(|l| (l.category.as_str(), l.text.as_str())).collect();
        assert_eq!(lines, [("stdout", "a"), ("stdout", "bc"), ("stdout", "d"), ("stderr", "e")]);
        assert!(!m.output_partial);
    }

    #[test]
    fn a_partial_line_is_not_continued_by_another_category() {
        let mut m = Model::default();
        m.push_output("stdout", "half");
        m.push_output("stderr", "other\n");
        assert_eq!(m.output.len(), 2);
        assert_eq!(m.output[1].text, "other");
    }

    #[test]
    fn addresses_parse_as_dap_writes_them() {
        assert_eq!(parse_address("0x10"), Some(16));
        assert_eq!(parse_address(" 4096 "), Some(4096));
        assert_eq!(parse_address("person"), None);
    }

    /// The selected thread's leaf Registers scope at reference 1, holding `pc`.
    fn at_stop(m: &mut Model, thread: i64, pc: &str) {
        m.selected_thread = Some(thread);
        m.scopes = vec![Scope {
            name: "Registers".into(),
            variables_reference: 1,
            expensive: false,
            presentation_hint: Some("registers".into()),
            partial: false,
        }];
        let v = Variable { name: "pc".into(), value: pc.into(), ..Variable::default() };
        m.variables.insert(1, Children::Loaded(vec![v]));
        m.note_registers();
    }

    #[test]
    fn each_thread_is_compared_with_its_own_previous_stop() {
        let mut m = Model { stop_count: 1, ..Model::default() };
        at_stop(&mut m, 1, "0x10");
        at_stop(&mut m, 2, "0x80");
        m.stop_count = 2;
        at_stop(&mut m, 1, "0x14");
        assert_eq!(m.changed_registers(), HashSet::from(["scope:Registers/pc".to_string()]));
        // Thread 2 looked at in the same stop: compared with its own last values, not 1's.
        at_stop(&mut m, 2, "0x80");
        assert!(m.changed_registers().is_empty());
        // Back to thread 1 in the same stop: still marked (a re-read is not a new stop).
        at_stop(&mut m, 1, "0x14");
        assert_eq!(m.changed_registers().len(), 1);
    }

    #[test]
    fn a_scope_is_registers_by_its_hint_or_else_its_name() {
        let s = |name: &str, hint: Option<&str>| Scope {
            name: name.into(),
            variables_reference: 1,
            expensive: false,
            presentation_hint: hint.map(str::to_string),
            partial: false,
        };
        assert!(s("Registers", Some("registers")).is_registers());
        assert!(s("CPU", Some("registers")).is_registers());
        assert!(s("Registers (partial)", None).is_registers());
        assert!(!s("Locals", None).is_registers());
        assert!(!s("Registers", Some("locals")).is_registers());
    }

    #[test]
    fn recent_programs_dedupe_and_cap() {
        let mut m = Model::default();
        for i in 0..12 {
            m.remember_program(&format!("p{i}"));
        }
        m.remember_program("p5");
        assert_eq!(m.recent_programs.len(), RECENT_MAX);
        assert_eq!(m.recent_programs[0], "p5");
        assert_eq!(m.recent_programs.iter().filter(|p| *p == "p5").count(), 1);
    }
}
