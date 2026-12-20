//! A populated fake model: a session stopped at a breakpoint in the Shapes fixture, as the
//! panes would see it after a real stop (values from the recorded hexdbg transcript).

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;

use egui_kittest::Harness;
use hdbgui::model::*;
use hdbgui::HdbgApp;

pub fn source_path() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/Program.cs").display().to_string()
}

fn var(name: &str, value: &str, ty: &str, reference: i64, memory: Option<&str>) -> Variable {
    Variable {
        name: name.into(),
        value: value.into(),
        type_name: Some(ty.into()),
        variables_reference: reference,
        memory_reference: memory.map(str::to_string),
        evaluate_name: Some(name.into()),
        lazy: false,
    }
}

pub const BAG_ADDRESS: &str = "0x13ce115a0";

pub fn stopped_model() -> Model {
    let path = source_path();
    let text = std::fs::read_to_string(&path).unwrap();
    let mut m = Model {
        state: SessionState::Stopped { reason: "breakpoint".into(), thread_id: Some(181776), description: None },
        adapter_path: Some("/hexdbg/target/release/hexdbg".into()),
        program: Some("/corpus/Shapes/bin/Debug/net10.0/Shapes.dll".into()),
        ..Model::default()
    };
    m.threads = vec![
        ThreadInfo { id: 181776, name: "Main Thread".into() },
        ThreadInfo { id: 181790, name: ".NET TP Worker".into() },
    ];
    m.selected_thread = Some(181776);
    m.stack = vec![
        StackFrame {
            id: 1048577,
            name: "Shapes.Program.Main()".into(),
            source_path: Some(path.clone()),
            source_name: Some("Program.cs".into()),
            line: 77,
            column: 9,
            instruction_pointer: Some("0x10c331e34".into()),
            presentation_hint: None,
        },
        StackFrame {
            id: 1048590,
            name: "Shapes.Person.get_Full()".into(),
            source_path: Some(path.clone()),
            source_name: Some("Program.cs".into()),
            line: 19,
            column: 25,
            instruction_pointer: None,
            presentation_hint: None,
        },
        StackFrame {
            id: 1048591,
            name: "[External Code]".into(),
            source_path: None,
            source_name: None,
            line: 0,
            column: 0,
            instruction_pointer: None,
            presentation_hint: Some("label".into()),
        },
    ];
    m.selected_frame = Some(1048577);
    m.scopes = vec![
        Scope { name: "Locals".into(), variables_reference: 1048577, expensive: false, presentation_hint: None, partial: false },
        Scope {
            name: "Registers".into(),
            variables_reference: REGISTERS_REF,
            expensive: false,
            presentation_hint: Some("registers".into()),
            partial: false,
        },
    ];
    m.variables.insert(
        1048577,
        Children::Loaded(vec![
            var("money", "12.5 USD", "Shapes.Money", 1048578, Some("0x16d5c19c8")),
            var("bag", "{Shapes.Bag}", "Shapes.Bag", 1048580, Some(BAG_ADDRESS)),
            var("person", "{Person { First = Ada, Last = Lovelace, Age = 36 }}", "Shapes.Person", 1048585, Some("0x13ce11578")),
            var("wideNint", "20015998343868", "nint", 0, Some("0x16d5c1998")),
            var("highBit", "6442450945", "nint", 0, Some("0x16d5c1988")),
        ]),
    );
    m.variables.insert(
        1048585,
        Children::Loaded(vec![
            var("First", "\"Ada\"", "string", 0, Some("0x109188600")),
            var("Last", "\"Lovelace\"", "string", 0, Some("0x109188620")),
            var("Age", "36", "int", 0, Some("0x13ce11590")),
            var("Address", "{Shapes.Address}", "Shapes.Address", 1048600, None),
        ]),
    );
    m.variables.insert(1048600, Children::Loaded(vec![var("City", "\"London\"", "string", 0, None)]));
    m.expanded.insert("scope:Locals/person".into());
    m.expanded.insert("scope:Locals/person/Address".into());

    m.watches = vec![
        Watch {
            expression: "person.Age".into(),
            result: WatchResult::Value(var("person.Age", "36", "int", 0, Some("0x13ce11590"))),
        },
        Watch {
            expression: "nosuch".into(),
            result: WatchResult::Refused("The name 'nosuch' does not exist in the current context".into()),
        },
    ];

    for (cat, text) in [
        ("adapter", "--- launching /corpus/Shapes/bin/Debug/net10.0/Shapes.dll\n"),
        ("console", "hexdbg: stopped at a breakpoint\n"),
        ("input", "> person.Full\n"),
        ("result", "\"Ada Lovelace\"\n"),
    ] {
        m.push_output(cat, text);
    }

    m.breakpoints.insert(
        path.clone(),
        vec![
            Breakpoint { line: 77, verified: true, bound_line: Some(77), message: None, id: Some(1) },
            Breakpoint { line: 71, verified: false, bound_line: None, message: Some("no code on this line yet".into()), id: Some(2) },
        ],
    );
    m.sources.insert(path.clone(), SourceText::Loaded(Arc::from(text)));
    m.shown_source = Some(path);

    // The bag object's 64 bytes (recorded), then an unreadable stretch.
    let read: [u8; 64] = [
        0x80, 0xDC, 0xDC, 0x0A, 0x01, 0x00, 0x00, 0x00, 0xB8, 0x15, 0xE1, 0x3C, 0x01, 0x00, 0x00, 0x00, //
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x5D, 0xD1, 0x0A, 0x01, 0x00, 0x00, 0x00, //
        0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, //
        0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, //
    ];
    let mut bytes: Vec<Option<u8>> = read.iter().copied().map(Some).collect();
    bytes.extend(std::iter::repeat_n(None, 40));
    bytes.extend(b"Hello, hexdbg-ui".iter().copied().map(Some));
    bytes.extend(std::iter::repeat_n(None, 8));
    m.memory = Some(MemoryView { reference: BAG_ADDRESS.into(), offset: 0, base: Some(0x13ce115a0), bytes, loading: false, error: None });

    add_leaf_registers(&mut m);
    m
}

pub const REGISTERS_REF: i64 = 1048700;
pub const FLAGS_REF: i64 = 1048701;
pub const VECTORS_REF: i64 = 1048702;
pub const SP_VALUE: &str = "0x000000016d5c1960";

fn reg(name: &str, value: &str, memory: Option<&str>) -> Variable {
    Variable {
        name: name.into(),
        value: value.into(),
        type_name: Some("64-bit".into()),
        memory_reference: memory.map(str::to_string),
        ..Variable::default()
    }
}

/// The leaf's Registers as hexdbg writes them on osx-arm64 (`registers.rs`): pc sp fp lr,
/// x0-x28 in hex, then cpsr (open: its N Z C V bits) and the vector row. The previous stop
/// on the thread had other values in pc, x0, x1 and cpsr, so those are marked changed.
pub fn add_leaf_registers(m: &mut Model) {
    let mut rows = vec![
        reg("pc", "0x000000010c331e34", Some("0x10c331e34")),
        reg("sp", SP_VALUE, Some("0x16d5c1960")),
        reg("fp", "0x000000016d5c19d0", Some("0x16d5c19d0")),
        reg("lr", "0x000000010c331d10", Some("0x10c331d10")),
    ];
    for i in 0..29u64 {
        let value = match i {
            0 => 0x13ce115a0,
            1 => 3,
            19 => 0x13ce11578,
            _ => i * 0x10,
        };
        let memory = (value > 0x1000).then(|| format!("0x{value:x}"));
        rows.push(reg(&format!("x{i}"), &format!("0x{value:016x}"), memory.as_deref()));
    }
    rows.push(Variable {
        name: "cpsr".into(),
        value: "0x60000000".into(),
        type_name: Some("32-bit".into()),
        variables_reference: FLAGS_REF,
        ..Variable::default()
    });
    rows.push(Variable {
        name: "Vector registers".into(),
        value: "{32 registers}".into(),
        type_name: Some(String::new()),
        variables_reference: VECTORS_REF,
        ..Variable::default()
    });
    m.variables.insert(REGISTERS_REF, Children::Loaded(rows));
    let bit = |name: &str, v: &str| Variable { name: name.into(), value: v.into(), type_name: Some("1-bit".into()), ..Variable::default() };
    m.variables.insert(FLAGS_REF, Children::Loaded(vec![bit("N", "0"), bit("Z", "1"), bit("C", "1"), bit("V", "0")]));
    m.expanded.insert("scope:Registers/cpsr".into());

    let current = m.register_values().unwrap();
    let mut previous = current.clone();
    previous.insert("scope:Registers/pc".into(), "0x000000010c331e20".into());
    previous.insert("scope:Registers/x0".into(), "0x0000000000000000".into());
    previous.insert("scope:Registers/x1".into(), "0x0000000000000002".into());
    previous.insert("scope:Registers/cpsr".into(), "0x20000000".into());
    previous.insert("scope:Registers/cpsr/Z".into(), "0".into());
    m.stop_count = 2;
    m.register_history.insert(181776, ThreadRegisters { stop: 2, current, previous: Some(previous) });
}

/// The model with the caller frame (`get_Full`) selected: its set is `Registers (partial)`,
/// what an unwind restores on arm64 -- pc, sp, fp and x19-x28.
pub fn caller_frame_model() -> Model {
    let mut m = stopped_model();
    m.selected_frame = Some(1048590);
    m.variables.clear();
    m.scopes = vec![
        Scope { name: "Locals".into(), variables_reference: 1048800, expensive: false, presentation_hint: None, partial: false },
        Scope {
            name: "Registers (partial)".into(),
            variables_reference: 1048801,
            expensive: false,
            presentation_hint: Some("registers".into()),
            partial: true,
        },
    ];
    m.variables.insert(1048800, Children::Loaded(vec![var("this", "{Person}", "Shapes.Person", 0, None)]));
    let mut rows = vec![
        reg("pc", "0x000000010c331e60", Some("0x10c331e60")),
        reg("sp", "0x000000016d5c19e0", Some("0x16d5c19e0")),
        reg("fp", "0x000000016d5c1a40", Some("0x16d5c1a40")),
    ];
    for i in 19..=28u64 {
        rows.push(reg(&format!("x{i}"), &format!("0x{:016x}", i * 0x100), None));
    }
    m.variables.insert(1048801, Children::Loaded(rows));
    m
}

pub fn harness(model: Model) -> Harness<'static, HdbgApp> {
    harness_for(HdbgApp::headless(model))
}

/// egui_kittest's own accessibility check is off because egui_dock 0.23's splitters have no
/// accessible name (a dock bug, not ours); [`check_names`] runs the same check without them.
pub fn harness_for(app: HdbgApp) -> Harness<'static, HdbgApp> {
    harness_sized(app, egui::vec2(1400.0, 900.0))
}

/// [`harness_for`] in a window of `size` (a tall one shows every register without scrolling).
pub fn harness_sized(app: HdbgApp, size: egui::Vec2) -> Harness<'static, HdbgApp> {
    harness_built(app, Harness::builder().with_size(size))
}

/// The harness from a builder the caller has set up (a shorter frame, say).
pub fn harness_built(app: HdbgApp, builder: egui_kittest::HarnessBuilder<HdbgApp>) -> Harness<'static, HdbgApp> {
    let mut h = builder
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut HdbgApp| app.show(ui), app);
    h.run_ok();
    check_names(&h);
    h
}

/// Every visible input widget has an accessible name, egui_dock's splitters excepted.
#[track_caller]
pub fn check_names(h: &Harness<'_, HdbgApp>) {
    let unnamed: Vec<String> = h.unnamed_widgets().into_iter().filter(|w| !w.starts_with("Splitter ")).collect();
    assert!(unnamed.is_empty(), "widgets without an accessible name:\n{}", unnamed.join("\n"));
}
