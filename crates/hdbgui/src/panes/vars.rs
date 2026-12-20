//! The variables tree shared by Locals and Watch: flattening the lazily loaded children
//! into rows, and drawing one row's cells.

use egui::{Button, Label, RichText, Sense, Ui};

use super::{toggle, toggle_space, ERROR};
use crate::command::Command;
use crate::model::{child_path, Children, Model, Variable};

/// Pixels of indent per tree level.
pub const INDENT: f32 = 14.0;

pub enum RowKind<'a> {
    Var(&'a Variable),
    /// Children requested, not yet answered.
    Loading,
    /// The adapter refused the children: its message.
    Failed(&'a str),
}

pub struct Row<'a> {
    pub depth: usize,
    pub path: String,
    pub kind: RowKind<'a>,
}

/// Append the rows under `reference` (already known to be open) at `depth`.
pub fn push_children<'a>(model: &'a Model, reference: i64, path: &str, depth: usize, rows: &mut Vec<Row<'a>>) {
    match model.variables.get(&reference) {
        None | Some(Children::Loading) => rows.push(Row { depth, path: format!("{path}/..."), kind: RowKind::Loading }),
        Some(Children::Failed(m)) => rows.push(Row { depth, path: format!("{path}/!"), kind: RowKind::Failed(m) }),
        Some(Children::Loaded(vars)) => {
            for v in vars {
                let p = child_path(path, &v.name);
                let open = v.variables_reference > 0 && model.expanded.contains(&p);
                rows.push(Row { depth, path: p.clone(), kind: RowKind::Var(v) });
                if open {
                    push_children(model, v.variables_reference, &p, depth + 1, rows);
                }
            }
        }
    }
}

/// The name cell: indent, toggle (when it has children), name. The cell's response carries
/// the row's context menu.
pub fn name_cell(ui: &mut Ui, model: &Model, depth: usize, path: &str, v: &Variable, out: &mut Vec<Command>) {
    ui.add_space(depth as f32 * INDENT);
    if v.variables_reference > 0 {
        let open = model.expanded.contains(path);
        if toggle(ui, open, &v.name).clicked() {
            out.push(if open {
                Command::CollapseVariable { path: path.to_string() }
            } else {
                Command::ExpandVariable { reference: v.variables_reference, path: path.to_string() }
            });
        }
    } else {
        toggle_space(ui);
    }
    let resp = ui.add(Label::new(&v.name).truncate().sense(Sense::click()));
    resp.context_menu(|ui| context_menu(ui, v, out));
}

/// The value cell; a lazy value (a getter not run yet) is shown as the adapter wrote it, in
/// italics, until expanded.
pub fn value_cell(ui: &mut Ui, v: &Variable, out: &mut Vec<Command>) {
    let text = if v.lazy { RichText::new(&v.value).italics().weak() } else { RichText::new(&v.value).monospace() };
    let resp = ui.add(Label::new(text).truncate().sense(Sense::click()));
    resp.context_menu(|ui| context_menu(ui, v, out));
}

pub fn type_cell(ui: &mut Ui, v: &Variable) {
    if let Some(t) = &v.type_name {
        ui.add(Label::new(RichText::new(t).weak()).truncate());
    }
}

/// The non-variable rows' name cell.
pub fn placeholder_cell(ui: &mut Ui, depth: usize, kind: &RowKind<'_>) {
    ui.add_space(depth as f32 * INDENT);
    toggle_space(ui);
    match kind {
        RowKind::Loading => {
            ui.weak("loading...");
        }
        RowKind::Failed(m) => {
            ui.add(Label::new(RichText::new(*m).color(ERROR)).truncate());
        }
        RowKind::Var(_) => {}
    }
}

fn context_menu(ui: &mut Ui, v: &Variable, out: &mut Vec<Command>) {
    match &v.memory_reference {
        Some(reference) => {
            if ui.button("View memory").clicked() {
                out.push(Command::OpenMemory { reference: reference.clone() });
                ui.close();
            }
        }
        None => {
            ui.add_enabled(false, Button::new("View memory"))
                .on_disabled_hover_text("the adapter gave this value no memory reference");
        }
    }
    if let Some(e) = &v.evaluate_name
        && ui.button("Add watch").clicked()
    {
        out.push(Command::AddWatch(e.clone()));
        ui.close();
    }
    if ui.button("Copy value").clicked() {
        ui.ctx().copy_text(v.value.clone());
        ui.close();
    }
}
