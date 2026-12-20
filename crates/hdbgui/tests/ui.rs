//! The panes and toolbar driven headless through AccessKit (egui_kittest), over a fake,
//! populated model. No adapter: the app is `HdbgApp::headless`, so every command the UI
//! emits is recorded in `app.emitted` instead of sent.

mod common;

use common::{
    caller_frame_model, check_names, harness, harness_built, harness_for, harness_sized, source_path, stopped_model, BAG_ADDRESS, SP_VALUE, VECTORS_REF,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;
use hdbgui::command::Command;
use hdbgui::app::{default_layout, restore_layout, Tab};
use hdbgui::model::SessionState;
use hdbgui::panes::registers::PARTIAL_NOTE;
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

/// The harness with the Registers tab brought to the front, in a window tall enough that
/// the grid (virtualized: rows off screen do not exist) shows every register.
fn registers_tab(model: hdbgui::model::Model) -> Harness<'static, HdbgApp> {
    let mut h = harness_sized(HdbgApp::headless(model), egui::vec2(1400.0, 4800.0));
    h.get_by_label("Registers").click();
    h.run_ok();
    check_names(&h);
    h
}

#[test]
fn the_registers_grid_shows_the_leafs_registers() {
    let h = harness(stopped_model());
    // Locals does not show the Registers scope: it is the Registers pane's.
    assert!(h.query_by_label("pc").is_none());
    assert!(h.query_by_label("Collapse cpsr").is_none());

    let h = registers_tab(stopped_model());
    for name in ["pc", "sp", "fp", "lr", "x0", "x28", "cpsr", "Vector registers"] {
        h.get_by_label(name);
    }
    h.get_by_label(SP_VALUE);
    h.get_by_label("{32 registers}");
    // cpsr is open: its bits are rows under it, indented.
    let cpsr = h.get_by_label("cpsr").rect();
    let n = h.get_by_label("N").rect();
    assert!(n.left() > cpsr.left() && n.top() > cpsr.top());
    // Name left of value, on one row.
    let sp = h.get_by_label("sp").rect();
    let value = h.get_by_label(SP_VALUE).rect();
    assert!(value.left() > sp.right() && (value.center().y - sp.center().y).abs() < 2.0);
    // A complete set has no partial line.
    assert!(h.query_by_label(PARTIAL_NOTE).is_none());
}

#[test]
fn registers_changed_since_the_previous_stop_are_marked() {
    let h = registers_tab(stopped_model());
    // pc, x0, x1, cpsr and its Z bit differ from the thread's previous stop.
    for marked in [
        "0x000000010c331e34 (changed)",
        "0x000000013ce115a0 (changed)",
        "0x0000000000000003 (changed)",
        "0x60000000 (changed)",
        "1 (changed)",
    ] {
        h.get_by_label(marked);
    }
    // Unchanged ones are plain.
    h.get_by_label(SP_VALUE);
    assert!(h.query_by_label(&format!("{SP_VALUE} (changed)")).is_none());
    assert!(h.query_by_label("0x00000000000000a0 (changed)").is_none(), "x10 did not change");
    assert_eq!(h.get_all_by_label_contains("(changed)").count(), 5, "pc x0 x1 cpsr cpsr.Z");
}

#[test]
fn a_caller_frames_partial_set_says_so_and_lists_only_what_it_has() {
    let h = registers_tab(caller_frame_model());
    h.get_by_label("Registers (partial)");
    h.get_by_label(PARTIAL_NOTE);
    for name in ["pc", "sp", "fp", "x19", "x28"] {
        h.get_by_label(name);
    }
    // Not padded: no volatile register, no lr, no flags, no vectors.
    for name in ["x0", "x18", "lr", "cpsr", "Vector registers"] {
        assert!(h.query_by_label(name).is_none(), "{name} is not a caller's to show");
    }
    // Nothing is compared with the leaf's values.
    assert!(h.query_by_label_contains("(changed)").is_none());
}

#[test]
fn view_memory_on_a_register_opens_the_hex_view_at_it() {
    let mut h = registers_tab(stopped_model());
    h.get_by_label("x0").click_secondary();
    h.run_ok();
    h.get_by_role_and_label(Role::Button, "View memory").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::OpenMemory { reference: BAG_ADDRESS.into() }]);
}

#[test]
fn double_clicking_a_register_value_opens_memory_at_it() {
    // kittest's default frame is 0.25 s and it takes queued clicks a frame or more apart;
    // egui's double-click window is 0.3 s. A 60 Hz frame is what a real window runs at.
    let builder = Harness::builder().with_size(egui::vec2(1400.0, 4800.0)).with_step_dt(1.0 / 60.0);
    let mut h = harness_built(HdbgApp::headless(stopped_model()), builder);
    h.get_by_label("Registers").click();
    h.run_ok();
    h.get_by_label(SP_VALUE).click();
    h.run_ok();
    assert!(emitted(&h).is_empty(), "one click opens nothing");
    h.get_by_label(SP_VALUE).click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::OpenMemory { reference: "0x16d5c1960".into() }]);
}

#[test]
fn the_vector_registers_expand_on_demand() {
    let mut h = registers_tab(stopped_model());
    h.get_by_label("Expand Vector registers").click();
    h.run_ok();
    assert_eq!(emitted(&h), [Command::ExpandVariable { reference: VECTORS_REF, path: "scope:Registers/Vector registers".into() }]);
}

#[test]
fn a_frame_without_a_registers_scope_says_why() {
    let mut model = stopped_model();
    model.scopes.retain(|s| !s.is_registers());
    let h = registers_tab(model.clone());
    h.get_by_label("No registers: the adapter sent no Registers scope for this frame (hexdbg needs showRegisters).");
    assert!(h.query_by_label("pc").is_none());

    model.stack[0].name = "[Async] Shapes.Program.Work()".into();
    let h = registers_tab(model);
    h.get_by_label("No registers: an [Async] frame is rebuilt from the heap, not a frame on the thread's stack.");
}

#[test]
fn a_layout_saved_before_the_registers_pane_gets_it_beside_locals() {
    let mut old = default_layout();
    let (node, tab) = old.find_main_surface_tab(&Tab::Registers).unwrap();
    old.main_surface_mut().remove_tab((node, tab));
    assert!(old.find_tab(&Tab::Registers).is_none());
    let restored = restore_layout(old);
    let registers = restored.find_tab(&Tab::Registers).expect("restored");
    let locals = restored.find_tab(&Tab::Locals).unwrap();
    assert_eq!(registers.node_path(), locals.node_path(), "in the Locals leaf");
    // The leaf's active tab is still the one the user had.
    let leaf = restored.leaf(locals.node_path()).unwrap();
    assert_eq!(leaf.tabs[leaf.active.0], Tab::Locals);
    // Every tab is there once.
    for t in Tab::ALL {
        assert_eq!(restored.iter_all_tabs().filter(|(_, x)| **x == t).count(), 1, "{t:?}");
    }
}

/// `HDBGUI_SCREENSHOT=/path/to.png cargo test -p hdbgui --test ui render_the_layout`: the
/// populated fake layout at 1400x900, rendered with wgpu. Without the variable it does
/// nothing (no GPU needed for the rest of the suite).
#[test]
fn render_the_layout() {
    let Some(out) = std::env::var_os("HDBGUI_SCREENSHOT") else { return };
    // The Registers tab in front: the grid and its change marks.
    let mut h = harness(stopped_model());
    h.get_by_label("Registers").click();
    h.run_ok();
    h.set_render_cursor(false);
    h.run_ok();
    let image = h.render().expect("wgpu render");
    image.save(&out).expect("write the png");
}
