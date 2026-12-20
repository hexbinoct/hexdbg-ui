//! What the user asked for. Panes and the toolbar push these; `session.rs` turns them into
//! DAP requests and model changes. A command never carries a `Client`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Set the program to launch (a built `.dll`).
    OpenProgram(String),
    /// The program's command-line arguments.
    SetArgs(Vec<String>),
    SetStopAtEntry(bool),
    /// Show a source file (to set breakpoints before launching, say).
    OpenSourceFile(String),

    Launch,
    Continue,
    Pause,
    StepOver,
    StepIn,
    StepOut,
    /// End the session (the debuggee is terminated).
    Stop,

    /// Add a breakpoint on the line, or remove the one shown there.
    ToggleBreakpoint { path: String, line: u32 },

    SelectThread(i64),
    SelectFrame(i64),

    /// Open a tree node: fetch the reference's children if they are not loaded. `path` names
    /// the node (see `model::child_path`), so it stays open across stops.
    ExpandVariable { reference: i64, path: String },
    CollapseVariable { path: String },

    AddWatch(String),
    RemoveWatch(usize),
    EditWatch { index: usize, expression: String },

    /// `evaluate` with context `repl`; the result goes to the output log.
    EvaluateRepl(String),

    /// Open the hex view at a `memoryReference` (or a `0x` address).
    OpenMemory { reference: String },
    /// The hex view's address box: an address, or an expression whose value has a
    /// `memoryReference`.
    OpenMemoryAt(String),
    /// Move the hex view by whole pages (negative is up).
    MemoryPage(i64),
}
