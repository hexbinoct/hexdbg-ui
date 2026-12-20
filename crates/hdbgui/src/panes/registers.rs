//! Registers: the selected frame's `Registers` scope (hexdbg's `showRegisters`) as a dense
//! name | value grid. The flags and the vector registers are rows that expand lazily, like a
//! local. A value that changed since the thread's previous stop is drawn in the change color
//! (and named "changed" for accessibility); a value with a `memoryReference` opens the hex
//! view on a double-click or from its context menu.
//!
//! A caller's set is `Registers (partial)`: shown as the adapter listed it, under a line that
//! says why the rest are missing, never padded. No scope at all gets one line saying why.

use egui::accesskit::Role;
use egui::{Button, Color32, Label, RichText, Sense, TextStyle, Ui, WidgetInfo};
use egui_extras::{Column, TableBuilder};

use super::vars::{self, Row, RowKind, INDENT};
use super::{empty_hint, toggle, toggle_space};
use crate::command::Command;
use crate::model::{scope_path, Model, Variable};

/// A value that changed since the previous stop (the red standalone debuggers use).
pub const CHANGED: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x5B);

/// The line over a partial set.
pub const PARTIAL_NOTE: &str = "caller frame: only registers the unwinder restores";

/// Why a stopped, selected frame has no registers to show.
pub fn no_scope_reason(model: &Model) -> &'static str {
    match model.selected_frame() {
        Some(f) if f.name.starts_with("[Async]") => {
            "No registers: an [Async] frame is rebuilt from the heap, not a frame on the thread's stack."
        }
        _ => "No registers: the adapter sent no Registers scope for this frame (hexdbg needs showRegisters).",
    }
}

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    if !model.state.is_stopped() {
        empty_hint(ui, "Registers show at a stop.");
        return;
    }
    if model.selected_frame.is_none() {
        empty_hint(ui, "No frame selected.");
        return;
    }
    if model.scopes.is_empty() {
        empty_hint(ui, "loading scopes...");
        return;
    }
    let Some(scope) = model.registers_scope() else {
        empty_hint(ui, no_scope_reason(model));
        return;
    };

    if scope.partial {
        ui.horizontal(|ui| {
            ui.strong(&scope.name);
            ui.weak(PARTIAL_NOTE);
        });
    }

    let path = scope_path(&scope.name);
    let mut rows = Vec::new();
    if scope.variables_reference > 0 {
        vars::push_children(model, scope.variables_reference, &path, 0, &mut rows);
    }
    let changed = model.changed_registers();

    // Dense: a monospace line and a pixel between rows, as a registers window is.
    let mono = ui.text_style_height(&TextStyle::Monospace);
    let row_h = (mono + 2.0).max(ui.spacing().icon_width);
    ui.spacing_mut().item_spacing.y = 1.0;
    TableBuilder::new(ui)
        .id_salt("registers")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .auto_shrink([false, false])
        .column(Column::initial(150.0).at_least(70.0).clip(true))
        .column(Column::remainder().at_least(120.0).clip(true))
        .body(|body| {
            body.rows(row_h, rows.len(), |mut row| {
                let r: &Row<'_> = &rows[row.index()];
                match &r.kind {
                    RowKind::Var(v) => {
                        row.col(|ui| name_cell(ui, model, r.depth, &r.path, v, out));
                        row.col(|ui| value_cell(ui, v, changed.contains(&r.path), out));
                    }
                    other => {
                        row.col(|ui| vars::placeholder_cell(ui, r.depth, other));
                        row.col(|_| {});
                    }
                }
            });
        });
}

fn name_cell(ui: &mut Ui, model: &Model, depth: usize, path: &str, v: &Variable, out: &mut Vec<Command>) {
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
    let resp = ui.add(Label::new(RichText::new(&v.name).monospace()).truncate().sense(Sense::click()));
    resp.context_menu(|ui| context_menu(ui, v, out));
}

fn value_cell(ui: &mut Ui, v: &Variable, changed: bool, out: &mut Vec<Command>) {
    let mut text = RichText::new(&v.value).monospace();
    if changed {
        text = text.color(CHANGED);
    }
    let mut resp = ui.add(Label::new(text).truncate().sense(Sense::click()));
    if changed {
        let label = format!("{} (changed)", v.value);
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
        resp = resp.on_hover_text("changed since this thread's previous stop");
    }
    // egui counts a click soon after a double-click's partner elsewhere (a tab, say) as a
    // triple: take either.
    if let Some(reference) = &v.memory_reference
        && (resp.double_clicked() || resp.triple_clicked())
    {
        out.push(Command::OpenMemory { reference: reference.clone() });
    }
    resp.context_menu(|ui| context_menu(ui, v, out));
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
                .on_disabled_hover_text("no readable memory at this value");
        }
    }
    if ui.button("Copy value").clicked() {
        ui.ctx().copy_text(v.value.clone());
        ui.close();
    }
}
