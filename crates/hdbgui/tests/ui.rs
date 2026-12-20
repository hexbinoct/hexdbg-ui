//! The panes and toolbar driven headless through AccessKit (egui_kittest), over a fake,
//! populated model. No adapter: the app is `HdbgApp::headless`, so every command the UI
//! emits is recorded in `app.emitted` instead of sent.

mod common;

use common::{check_names, harness, harness_for, source_path, stopped_model, BAG_ADDRESS};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;
use hdbgui::command::Command;
use hdbgui::model::SessionState;
use hdbgui::HdbgApp;

fn emitted<'h>(h: &'h Harness<'_, HdbgApp>) -> &'h [Command] {
    &h.state().emitted
}

fn is_disabled(h: &Harness<'_, HdbgApp>, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

#[test]
fn a_gutter_click_toggles_that_line() {
    let mut h = harness(stopped_model());
    h.get_by_label("Line 74 gutter").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::ToggleBreakpoint { path: source_path(), line: 74 }]);
}

#[test]
fn verified_and_unverified_breakpoints_are_marked_apart() {
    let h = harness(stopped_model());
    h.get_by_label("Line 77 gutter: verified breakpoint, current line");
    h.get_by_label("Line 71 gutter: unverified breakpoint");
    h.get_by_label("Line 72 gutter");
}

#[test]
fn clicking_an_existing_breakpoint_asks_to_remove_it() {
    let mut h = harness(stopped_model());
    h.get_by_label("Line 77 gutter: verified breakpoint, current line").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::ToggleBreakpoint { path: source_path(), line: 77 }]);
}

#[test]
fn the_current_line_is_scrolled_into_view() {
    let h = harness(stopped_model());
    // Line 77 is near the end of a 79-line file: it is only on screen if the pane scrolled.
    let gutter = h.get_by_label("Line 77 gutter: verified breakpoint, current line");
    let pane = h.get_by_label("Line 74 gutter");
    assert!(gutter.rect().top() > pane.rect().top());
    assert!(h.query_by_label("Line 1 gutter").is_none(), "the top of the file is scrolled away");
}

#[test]
fn clicking_a_frame_selects_it() {
    let mut h = harness(stopped_model());
    h.get_by_label_contains("Shapes.Person.get_Full()").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::SelectFrame(1048590)]);
}

#[test]
fn clicking_the_selected_frame_sends_nothing() {
    let mut h = harness(stopped_model());
    h.get_by_label_contains("Shapes.Program.Main()").click();
    h.run_ok();
    assert!(emitted(&h).is_empty());
}

#[test]
fn expanding_a_local_asks_for_its_children() {
    let mut h = harness(stopped_model());
    h.get_by_label("Expand money").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::ExpandVariable { reference: 1048578, path: "scope:Locals/money".into() }]);
}

#[test]
fn a_nested_object_shows_its_children_and_collapses() {
    let mut h = harness(stopped_model());
    // person and person.Address are open: their children are rows, indented under them.
    let person = h.get_by_label("person").rect();
    let first = h.get_by_label("First").rect();
    assert!(first.left() > person.left() && first.top() > person.top());
    h.get_by_label("Collapse Address");
    h.get_by_label("Collapse person").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::CollapseVariable { path: "scope:Locals/person".into() }]);
}

#[test]
fn view_memory_on_a_local_opens_its_memory_reference() {
    let mut h = harness(stopped_model());
    h.get_by_label("bag").click_secondary();
    h.run_ok();
    h.get_by_role_and_label(Role::Button, "View memory").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::OpenMemory { reference: BAG_ADDRESS.into() }]);
}

#[test]
fn unreadable_memory_shows_question_marks_never_zero() {
    let h = harness(stopped_model());
    // The first row was read: exact bytes.
    h.get_by_label("80 DC DC 0A 01 00 00 00  B8 15 E1 3C 01 00 00 00");
    // Rows 4 and 5 (0x40..0x60) are wholly unreadable; row 6 is half unreadable, half read.
    assert_eq!(h.get_all_by_label("?? ?? ?? ?? ?? ?? ?? ??  ?? ?? ?? ?? ?? ?? ?? ??").count(), 2);
    h.get_by_label("?? ?? ?? ?? ?? ?? ?? ??  48 65 6C 6C 6F 2C 20 68");
    h.get_by_label("????????Hello, h");
    // Rows are addressed from the view's base.
    h.get_by_label("000000013CE115A0");
    h.get_by_label("000000013CE115F0");
}

#[test]
fn the_memory_box_sends_what_was_typed() {
    let mut h = harness(stopped_model());
    let field = h.get_by_label("Memory address");
    field.focus();
    field.type_text("person");
    h.run_ok();
    h.get_by_role_and_label(Role::Button, "Go").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::OpenMemoryAt("person".into())]);
}

#[test]
fn memory_paging_buttons_page() {
    let mut h = harness(stopped_model());
    h.get_by_label("Next page").click();
    h.run_ok();
    h.get_by_label("Previous page").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::MemoryPage(1), Command::MemoryPage(-1)]);
}

#[test]
fn a_refused_watch_shows_the_adapters_words() {
    let h = harness(stopped_model());
    let mut h = h;
    h.get_by_label("Watch").click();
    h.run_ok();
    check_names(&h);
    h.get_by_label("The name 'nosuch' does not exist in the current context");
}

#[test]
fn a_watch_is_added_with_enter() {
    let mut h = harness(stopped_model());
    h.get_by_label("Watch").click();
    h.run_ok();
    let field = h.get_by_label("Add watch");
    field.focus();
    field.type_text("bag.Count");
    h.run_ok();
    h.key_press(egui::Key::Enter);
    h.run_ok();
    assert_eq!(emitted(&h), [Command::AddWatch("bag.Count".into())]);
}

#[test]
fn a_watch_is_removed() {
    let mut h = harness(stopped_model());
    h.get_by_label("Watch").click();
    h.run_ok();
    h.get_by_label("Remove watch nosuch").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::RemoveWatch(1)]);
}

#[test]
fn the_console_evaluates_with_enter() {
    let mut h = harness(stopped_model());
    h.get_by_label("Output").click();
    h.run_ok();
    check_names(&h);
    h.get_by_label("\"Ada Lovelace\"");
    let field = h.get_by_label("Console input");
    field.focus();
    field.type_text("person.Age + 1");
    h.run_ok();
    h.key_press(egui::Key::Enter);
    h.run_ok();
    assert_eq!(emitted(&h), [Command::EvaluateRepl("person.Age + 1".into())]);
}

#[test]
fn threads_list_and_select() {
    let mut h = harness(stopped_model());
    h.get_by_label("Threads").click();
    h.run_ok();
    check_names(&h);
    h.get_by_label_contains(".NET TP Worker").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::SelectThread(181790)]);
}

#[test]
fn toolbar_buttons_emit_their_commands_when_stopped() {
    let mut h = harness(stopped_model());
    for label in ["Continue", "Step Over", "Step Into", "Step Out", "Stop"] {
        assert!(!is_disabled(&h, label), "{label} should be enabled at a stop");
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_ok();
    }
    assert_eq!(emitted(&h), [Command::Continue, Command::StepOver, Command::StepIn, Command::StepOut, Command::Stop]);
    assert!(is_disabled(&h, "Pause"));
    assert!(is_disabled(&h, "Launch"));
}

#[test]
fn while_running_only_pause_and_stop_are_enabled() {
    let mut model = stopped_model();
    model.state = SessionState::Running;
    model.clear_stop_data();
    let mut h = harness(model);
    for label in ["Continue", "Step Over", "Step Into", "Step Out", "Launch"] {
        assert!(is_disabled(&h, label), "{label} should be disabled while running");
    }
    // A click on a disabled button does nothing.
    h.get_by_role_and_label(Role::Button, "Continue").click();
    h.run_ok();
    assert!(emitted(&h).is_empty());
    h.get_by_role_and_label(Role::Button, "Pause").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::Pause]);
}

#[test]
fn with_no_session_launch_needs_a_program() {
    let mut model = hdbgui::model::Model::default();
    let h = harness(model.clone());
    assert!(is_disabled(&h, "Launch"));
    assert!(is_disabled(&h, "Stop"));
    model.program = Some("/p/App.dll".into());
    let mut h = harness(model);
    h.get_by_role_and_label(Role::Button, "Launch").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::Launch]);
}

#[test]
fn keyboard_shortcuts_step_and_continue() {
    let mut h = harness(stopped_model());
    h.key_press(egui::Key::F10);
    h.run_ok();
    h.key_press(egui::Key::F11);
    h.run_ok();
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F11);
    h.run_ok();
    h.key_press(egui::Key::F5);
    h.run_ok();
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F5);
    h.run_ok();
    assert_eq!(emitted(&h), [Command::StepOver, Command::StepIn, Command::StepOut, Command::Continue, Command::Stop]);
}

#[test]
fn f5_launches_when_there_is_no_session() {
    let model = hdbgui::model::Model { program: Some("/p/App.dll".into()), ..Default::default() };
    let mut h = harness(model);
    h.key_press(egui::Key::F5);
    h.run_ok();
    assert_eq!(emitted(&h), [Command::Launch]);
}

#[test]
fn the_status_bar_shows_state_and_adapter() {
    let h = harness(stopped_model());
    h.get_by_label("Stopped (breakpoint)");
    h.get_by_label("adapter: /hexdbg/target/release/hexdbg");
}

#[test]
fn open_uses_the_picker() {
    let app = HdbgApp::headless(hdbgui::model::Model::default())
        .with_pickers(Box::new(|| Some("/picked/App.dll".into())), Box::new(|| Some("/picked/Program.cs".into())));
    let mut h = harness_for(app);
    h.get_by_role_and_label(Role::Button, "Open...").click();
    h.run_ok();
    h.get_by_role_and_label(Role::Button, "Open Source...").click();
    h.run_ok();
    assert_eq!(
        emitted(&h),
        [Command::OpenProgram("/picked/App.dll".into()), Command::OpenSourceFile("/picked/Program.cs".into())]
    );
}

/// `HDBGUI_SCREENSHOT=/path/to.png cargo test -p hdbgui --test ui render_the_layout`: the
/// populated fake layout at 1400x900, rendered with wgpu. Without the variable it does
/// nothing (no GPU needed for the rest of the suite).
#[test]
fn render_the_layout() {
    let Some(out) = std::env::var_os("HDBGUI_SCREENSHOT") else { return };
    let mut h = harness(stopped_model());
    h.set_render_cursor(false);
    h.run_ok();
    let image = h.render().expect("wgpu render");
    image.save(&out).expect("write the png");
}
