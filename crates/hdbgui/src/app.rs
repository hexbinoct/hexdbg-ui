//! The eframe app: a toolbar, a status bar, and the panes in an egui_dock layout.
//!
//! Each frame: the session takes what the adapter sent (never blocking), the panes draw the
//! model and push commands, and the commands go to the session. Built with
//! [`HdbgApp::headless`], there is no session: commands are only recorded in
//! [`HdbgApp::emitted`], which is what the UI tests read.

use egui::{Button, Key, KeyboardShortcut, Modifiers, RichText, TextEdit, Ui};
use egui_dock::{DockArea, DockState, NodeIndex, Style, TabViewer};
use serde::{Deserialize, Serialize};

use crate::command::Command;
use crate::model::{Model, SessionState};
use crate::panes;
use crate::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tab {
    Source,
    Locals,
    Watch,
    Registers,
    CallStack,
    Threads,
    Memory,
    Output,
}

impl Tab {
    pub const ALL: [Tab; 8] =
        [Tab::Source, Tab::Locals, Tab::Watch, Tab::Registers, Tab::CallStack, Tab::Threads, Tab::Memory, Tab::Output];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Source => "Source",
            Tab::Locals => "Locals",
            Tab::Watch => "Watch",
            Tab::Registers => "Registers",
            Tab::CallStack => "Call Stack",
            Tab::Threads => "Threads",
            Tab::Memory => "Memory",
            Tab::Output => "Output",
        }
    }
}

/// Source on top; Locals/Watch/Registers beside Call Stack/Threads under it; Memory/Output
/// at the bottom.
pub fn default_layout() -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::Source]);
    let tree = dock.main_surface_mut();
    let [_source, below] = tree.split_below(NodeIndex::root(), 0.55, vec![Tab::Locals, Tab::Watch, Tab::Registers]);
    let [middle, _bottom] = tree.split_below(below, 0.55, vec![Tab::Memory, Tab::Output]);
    tree.split_right(middle, 0.55, vec![Tab::CallStack, Tab::Threads]);
    dock
}

/// A saved layout, with every tab a newer build added (a layout saved before the Registers
/// pane existed, say) put back: each missing tab joins the leaf its default neighbour is in,
/// behind that leaf's active tab, or the first leaf when the neighbour is gone too. The
/// user's arrangement is kept.
pub fn restore_layout(mut dock: DockState<Tab>) -> DockState<Tab> {
    for tab in Tab::ALL {
        if dock.find_tab(&tab).is_some() {
            continue;
        }
        let neighbour = match tab {
            Tab::Registers | Tab::Watch => Tab::Locals,
            Tab::Locals => Tab::Watch,
            Tab::CallStack => Tab::Threads,
            Tab::Threads => Tab::CallStack,
            Tab::Memory => Tab::Output,
            Tab::Output => Tab::Memory,
            Tab::Source => Tab::Source,
        };
        match dock.find_tab(&neighbour).and_then(|p| dock.leaf_mut(p.node_path()).ok()) {
            Some(leaf) => leaf.tabs.push(tab),
            None => dock.push_to_first_leaf(tab),
        }
    }
    dock
}

const KEY_DOCK: &str = "hdbgui.dock";
const KEY_RECENT: &str = "hdbgui.recent";

pub const SHORTCUT_CONTINUE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
pub const SHORTCUT_STOP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F5);
pub const SHORTCUT_PAUSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F6);
pub const SHORTCUT_STEP_OVER: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F10);
pub const SHORTCUT_STEP_INTO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F11);
pub const SHORTCUT_STEP_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F11);

/// A file dialog, injectable so tests never open a real one.
pub type Picker = Box<dyn FnMut() -> Option<String>>;

pub struct HdbgApp {
    pub model: Model,
    session: Option<Session>,
    pub dock: DockState<Tab>,
    /// Commands, recorded when there is no session (tests).
    pub emitted: Vec<Command>,
    pick_program: Picker,
    pick_source: Picker,
    waker_set: bool,
}

impl HdbgApp {
    /// The real app: storage restores the layout and recent programs; `preload` is a
    /// program (and its arguments) from the command line.
    pub fn new(cc: &eframe::CreationContext<'_>, preload: Option<(String, Vec<String>)>) -> Self {
        let mut model = Model::default();
        let mut dock = default_layout();
        if let Some(storage) = cc.storage {
            if let Some(d) = eframe::get_value::<DockState<Tab>>(storage, KEY_DOCK) {
                dock = restore_layout(d);
            }
            if let Some(r) = eframe::get_value::<Vec<String>>(storage, KEY_RECENT) {
                model.recent_programs = r;
            }
        }
        let mut session = Session::new(None);
        if let Some((program, args)) = preload {
            let program = std::fs::canonicalize(&program).map(|p| p.display().to_string()).unwrap_or(program);
            session.handle(&mut model, Command::OpenProgram(program));
            session.handle(&mut model, Command::SetArgs(args));
        }
        Self {
            model,
            session: Some(session),
            dock,
            emitted: Vec::new(),
            pick_program: Box::new(|| pick_file("Open program", &["dll"])),
            pick_source: Box::new(|| pick_file("Open source file", &["cs"])),
            waker_set: false,
        }
    }

    /// No session and no dialogs: for tests, over a model built by hand.
    pub fn headless(model: Model) -> Self {
        Self {
            model,
            session: None,
            dock: default_layout(),
            emitted: Vec::new(),
            pick_program: Box::new(|| None),
            pick_source: Box::new(|| None),
            waker_set: false,
        }
    }

    pub fn with_pickers(mut self, program: Picker, source: Picker) -> Self {
        self.pick_program = program;
        self.pick_source = source;
        self
    }

    /// One frame of the whole window.
    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(s) = &mut self.session {
            if !self.waker_set {
                let ctx = ui.ctx().clone();
                s.set_repaint(move || ctx.request_repaint());
                self.waker_set = true;
            }
            s.poll(&mut self.model);
        }

        let mut out = Vec::new();
        egui::Panel::top("toolbar").show(ui, |ui| {
            toolbar(ui, &self.model, &mut out, &mut self.pick_program, &mut self.pick_source);
        });
        egui::Panel::bottom("status").show(ui, |ui| status_bar(ui, &self.model));
        shortcuts(ui, &self.model, &mut out);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let mut viewer = Viewer { model: &self.model, out: &mut out };
            DockArea::new(&mut self.dock)
                .style(Style::from_egui(ui.style()))
                .show_close_buttons(false)
                .show_add_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut viewer);
        });

        for c in out {
            let focus = match &c {
                Command::OpenMemory { .. } | Command::OpenMemoryAt(_) => Some(Tab::Memory),
                Command::EvaluateRepl(_) => Some(Tab::Output),
                Command::OpenSourceFile(_) | Command::SelectFrame(_) => Some(Tab::Source),
                _ => None,
            };
            if let Some(t) = focus
                && let Some(path) = self.dock.find_tab(&t)
            {
                let _ = self.dock.set_active_tab(path);
            }
            match &mut self.session {
                Some(s) => s.handle(&mut self.model, c),
                None => self.emitted.push(c),
            }
        }
    }
}

impl eframe::App for HdbgApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, KEY_DOCK, &self.dock);
        eframe::set_value(storage, KEY_RECENT, &self.model.recent_programs);
    }
}

struct Viewer<'a> {
    model: &'a Model,
    out: &'a mut Vec<Command>,
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::unique(("tab", *tab))
    }

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        tab.title().into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let (m, out) = (self.model, &mut *self.out);
        match tab {
            Tab::Source => panes::source::ui(ui, m, out),
            Tab::Locals => panes::locals::ui(ui, m, out),
            Tab::Watch => panes::watch::ui(ui, m, out),
            Tab::Registers => panes::registers::ui(ui, m, out),
            Tab::CallStack => panes::call_stack::ui(ui, m, out),
            Tab::Threads => panes::threads::ui(ui, m, out),
            Tab::Memory => panes::memory::ui(ui, m, out),
            Tab::Output => panes::output::ui(ui, m, out),
        }
    }

    fn is_closeable(&self, _tab: &Tab) -> bool {
        false
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        // The panes scroll themselves (virtualized); the dock's own scroll area would
        // defeat that.
        let _ = tab;
        [false, false]
    }
}

/// What each toolbar action is allowed in.
pub struct Enabled {
    pub launch: bool,
    pub continue_: bool,
    pub pause: bool,
    pub step: bool,
    pub stop: bool,
}

pub fn enabled(model: &Model) -> Enabled {
    let stopped = model.state.is_stopped();
    Enabled {
        launch: model.program.is_some() && !model.state.is_live(),
        continue_: stopped,
        pause: model.state == SessionState::Running,
        step: stopped,
        stop: model.state.is_live(),
    }
}

fn toolbar(ui: &mut Ui, model: &Model, out: &mut Vec<Command>, pick_program: &mut Picker, pick_source: &mut Picker) {
    let e = enabled(model);
    let ctx = ui.ctx().clone();
    let tip = |s: &KeyboardShortcut| ctx.format_shortcut(s);
    ui.horizontal_wrapped(|ui| {
        if ui.button("Open...").on_hover_text("Open a built .NET program (.dll)").clicked()
            && let Some(p) = pick_program()
        {
            out.push(Command::OpenProgram(p));
        }
        ui.add_enabled_ui(!model.recent_programs.is_empty(), |ui| {
            ui.menu_button("Recent", |ui| {
                for p in &model.recent_programs {
                    if ui.button(p).clicked() {
                        out.push(Command::OpenProgram(p.clone()));
                        ui.close();
                    }
                }
            });
        });
        if ui.button("Open Source...").on_hover_text("Show a source file, to set breakpoints before launching").clicked()
            && let Some(p) = pick_source()
        {
            out.push(Command::OpenSourceFile(p));
        }
        ui.separator();

        let mut args = model.args.join(" ");
        let resp = ui.add_enabled(
            !model.state.is_live(),
            TextEdit::singleline(&mut args).hint_text("program arguments").desired_width(160.0),
        );
        if resp.changed() {
            out.push(Command::SetArgs(args.split_whitespace().map(str::to_string).collect()));
        }
        let mut stop_at_entry = model.stop_at_entry;
        if ui.add_enabled(!model.state.is_live(), egui::Checkbox::new(&mut stop_at_entry, "Stop at entry")).changed() {
            out.push(Command::SetStopAtEntry(stop_at_entry));
        }
        ui.separator();

        if ui.add_enabled(e.launch, Button::new("Launch")).on_hover_text("Start the program under the debugger").clicked() {
            out.push(Command::Launch);
        }
        let actions: [(&str, bool, &KeyboardShortcut, Command); 6] = [
            ("Continue", e.continue_, &SHORTCUT_CONTINUE, Command::Continue),
            ("Pause", e.pause, &SHORTCUT_PAUSE, Command::Pause),
            ("Step Over", e.step, &SHORTCUT_STEP_OVER, Command::StepOver),
            ("Step Into", e.step, &SHORTCUT_STEP_INTO, Command::StepIn),
            ("Step Out", e.step, &SHORTCUT_STEP_OUT, Command::StepOut),
            ("Stop", e.stop, &SHORTCUT_STOP, Command::Stop),
        ];
        for (label, on, shortcut, command) in actions {
            if ui.add_enabled(on, Button::new(label)).on_hover_text(tip(shortcut)).clicked() {
                out.push(command);
            }
        }
    });
}

fn shortcuts(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    let e = enabled(model);
    ui.input_mut(|i| {
        // Shifted ones first: `consume_shortcut` matches modifiers logically.
        if i.consume_shortcut(&SHORTCUT_STOP) && e.stop {
            out.push(Command::Stop);
        }
        if i.consume_shortcut(&SHORTCUT_STEP_OUT) && e.step {
            out.push(Command::StepOut);
        }
        if i.consume_shortcut(&SHORTCUT_CONTINUE) {
            if e.continue_ {
                out.push(Command::Continue);
            } else if e.launch {
                out.push(Command::Launch);
            }
        }
        if i.consume_shortcut(&SHORTCUT_PAUSE) && e.pause {
            out.push(Command::Pause);
        }
        if i.consume_shortcut(&SHORTCUT_STEP_OVER) && e.step {
            out.push(Command::StepOver);
        }
        if i.consume_shortcut(&SHORTCUT_STEP_INTO) && e.step {
            out.push(Command::StepIn);
        }
    });
}

fn status_bar(ui: &mut Ui, model: &Model) {
    ui.horizontal(|ui| {
        let state = RichText::new(model.state.label()).strong();
        let state = match &model.state {
            SessionState::Stopped { .. } => state.color(egui::Color32::from_rgb(0xE0, 0xB0, 0x40)),
            SessionState::Running => state.color(egui::Color32::from_rgb(0x60, 0xC0, 0x70)),
            _ => state,
        };
        ui.label(state);
        ui.separator();
        ui.weak(model.program.as_deref().unwrap_or("no program"));
        ui.separator();
        match &model.adapter_path {
            Some(p) => ui.weak(format!("adapter: {p}")),
            None => ui.weak("adapter: found at launch"),
        };
        if let Some(e) = &model.last_error {
            ui.separator();
            ui.colored_label(panes::ERROR, e);
        }
    });
}

fn pick_file(title: &str, extensions: &[&str]) -> Option<String> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter(extensions.join(", "), extensions)
        .pick_file()
        .map(|p| p.display().to_string())
}
