//! Watch: editable expression rows, each evaluated (context `watch`) in the selected frame at
//! every stop. A refusal is shown in the adapter's words. Values with children expand like
//! Locals.

use egui::{Button, Id, Label, RichText, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};

use super::vars::{self, Row, RowKind};
use super::{toggle, toggle_space, ERROR};
use crate::command::Command;
use crate::model::{watch_path, Model, Watch, WatchResult};

enum Line<'a> {
    Watch(usize, &'a Watch),
    Child(Row<'a>),
    Add,
}

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    let mut lines = Vec::new();
    for (i, w) in model.watches.iter().enumerate() {
        lines.push(Line::Watch(i, w));
        if let WatchResult::Value(v) = &w.result {
            let path = watch_path(i);
            if v.variables_reference > 0 && model.expanded.contains(&path) {
                let mut rows = Vec::new();
                vars::push_children(model, v.variables_reference, &path, 1, &mut rows);
                lines.extend(rows.into_iter().map(Line::Child));
            }
        }
    }
    lines.push(Line::Add);

    let row_h = ui.spacing().interact_size.y + 2.0;
    TableBuilder::new(ui)
        .id_salt("watch")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .auto_shrink([false, false])
        .column(Column::initial(220.0).at_least(80.0).clip(true))
        .column(Column::initial(300.0).at_least(80.0).clip(true))
        .column(Column::initial(140.0).at_least(40.0).clip(true))
        .column(Column::exact(22.0))
        .header(row_h, |mut h| {
            h.col(|ui| {
                ui.strong("Expression");
            });
            h.col(|ui| {
                ui.strong("Value");
            });
            h.col(|ui| {
                ui.strong("Type");
            });
            h.col(|_| {});
        })
        .body(|body| {
            body.rows(row_h, lines.len(), |mut row| match &lines[row.index()] {
                Line::Watch(i, w) => {
                    let i = *i;
                    row.col(|ui| expression_cell(ui, model, i, w, out));
                    row.col(|ui| match &w.result {
                        WatchResult::Value(v) => vars::value_cell(ui, v, out),
                        WatchResult::Refused(m) => {
                            ui.add(Label::new(RichText::new(m).color(ERROR)).truncate());
                        }
                        WatchResult::Pending => {
                            ui.weak("...");
                        }
                        WatchResult::NotEvaluated => {
                            ui.weak("not evaluated (no stop)");
                        }
                    });
                    row.col(|ui| {
                        if let WatchResult::Value(v) = &w.result {
                            vars::type_cell(ui, v);
                        }
                    });
                    row.col(|ui| {
                        let b = ui.add(Button::new("x").small().frame(false)).on_hover_text("Remove this watch");
                        let b = b.accessible_name(format!("Remove watch {}", w.expression));
                        if b.clicked() {
                            out.push(Command::RemoveWatch(i));
                        }
                    });
                }
                Line::Child(r) => match &r.kind {
                    RowKind::Var(v) => {
                        row.col(|ui| vars::name_cell(ui, model, r.depth, &r.path, v, out));
                        row.col(|ui| vars::value_cell(ui, v, out));
                        row.col(|ui| vars::type_cell(ui, v));
                        row.col(|_| {});
                    }
                    other => {
                        row.col(|ui| vars::placeholder_cell(ui, r.depth, other));
                        row.col(|_| {});
                        row.col(|_| {});
                        row.col(|_| {});
                    }
                },
                Line::Add => {
                    row.col(|ui| add_cell(ui, out));
                    row.col(|_| {});
                    row.col(|_| {});
                    row.col(|_| {});
                }
            });
        });
}

/// The expression, editable in place: the edit buffer lives in egui memory while the field
/// has focus, and is committed when it loses it (Enter or a click elsewhere).
fn expression_cell(ui: &mut Ui, model: &Model, index: usize, w: &Watch, out: &mut Vec<Command>) {
    if let WatchResult::Value(v) = &w.result
        && v.variables_reference > 0
    {
        let path = watch_path(index);
        let open = model.expanded.contains(&path);
        if toggle(ui, open, &w.expression).clicked() {
            out.push(if open {
                Command::CollapseVariable { path }
            } else {
                Command::ExpandVariable { reference: v.variables_reference, path }
            });
        }
    } else {
        toggle_space(ui);
    }
    let buf_id = Id::unique(("watch-edit", index));
    let mut text = ui.ctx().data_mut(|d| d.get_temp::<String>(buf_id)).unwrap_or_else(|| w.expression.clone());
    let resp = ui.add(
        TextEdit::singleline(&mut text)
            .id(Id::unique(("watch-field", index)))
            .hint_text("expression")
            .frame(egui::Frame::NONE)
            .desired_width(f32::INFINITY),
    );
    let resp = resp.accessible_name(format!("Watch expression {}", index + 1));
    if resp.has_focus() {
        ui.ctx().data_mut(|d| d.insert_temp(buf_id, text));
    } else {
        if resp.lost_focus() && text.trim() != w.expression {
            out.push(Command::EditWatch { index, expression: text });
        }
        ui.ctx().data_mut(|d| d.remove::<String>(buf_id));
    }
}

fn add_cell(ui: &mut Ui, out: &mut Vec<Command>) {
    toggle_space(ui);
    let buf_id = Id::unique("watch-add");
    let mut text = ui.ctx().data_mut(|d| d.get_temp::<String>(buf_id)).unwrap_or_default();
    let resp = ui.add(
        TextEdit::singleline(&mut text)
            .id(Id::unique("watch-add-field"))
            .hint_text("Add watch expression")
            .frame(egui::Frame::NONE)
            .desired_width(f32::INFINITY),
    );
    let resp = resp.accessible_name("Add watch");
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty() {
        out.push(Command::AddWatch(text.trim().to_string()));
        text.clear();
        resp.request_focus();
    }
    ui.ctx().data_mut(|d| d.insert_temp(buf_id, text));
}
