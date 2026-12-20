//! Locals: the selected frame's scopes as a tree (name | value | type), children fetched on
//! expand. A cheap scope is always open; an expensive one waits for the user. The
//! `Registers` scope is the Registers pane's, not shown here.

use egui::{Label, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use super::vars::{self, Row, RowKind};
use super::{empty_hint, toggle, toggle_space};
use crate::command::Command;
use crate::model::{scope_path, Model, Scope};

enum Line<'a> {
    Scope(&'a Scope, bool),
    Child(Row<'a>),
}

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    if !model.state.is_stopped() {
        empty_hint(ui, "Locals show at a stop.");
        return;
    }
    if model.scopes.is_empty() {
        empty_hint(ui, if model.selected_frame.is_some() { "loading scopes..." } else { "No frame selected." });
        return;
    }
    let mut lines = Vec::new();
    for s in model.scopes.iter().filter(|s| !s.is_registers()) {
        let path = scope_path(&s.name);
        let open = s.variables_reference > 0 && (!s.expensive || model.expanded.contains(&path));
        lines.push(Line::Scope(s, open));
        if open {
            let mut rows = Vec::new();
            vars::push_children(model, s.variables_reference, &path, 1, &mut rows);
            lines.extend(rows.into_iter().map(Line::Child));
        }
    }

    let row_h = ui.spacing().interact_size.y;
    TableBuilder::new(ui)
        .id_salt("locals")
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .auto_shrink([false, false])
        .column(Column::initial(220.0).at_least(80.0).clip(true))
        .column(Column::initial(320.0).at_least(80.0).clip(true))
        .column(Column::remainder().at_least(60.0).clip(true))
        .header(row_h, |mut h| {
            h.col(|ui| {
                ui.strong("Name");
            });
            h.col(|ui| {
                ui.strong("Value");
            });
            h.col(|ui| {
                ui.strong("Type");
            });
        })
        .body(|body| {
            body.rows(row_h, lines.len(), |mut row| match &lines[row.index()] {
                Line::Scope(s, open) => {
                    row.col(|ui| {
                        if s.expensive && s.variables_reference > 0 {
                            let path = scope_path(&s.name);
                            if toggle(ui, *open, &s.name).clicked() {
                                out.push(if *open {
                                    Command::CollapseVariable { path }
                                } else {
                                    Command::ExpandVariable { reference: s.variables_reference, path }
                                });
                            }
                        } else {
                            toggle_space(ui);
                        }
                        ui.add(Label::new(RichText::new(&s.name).strong()).truncate());
                    });
                    row.col(|_| {});
                    row.col(|_| {});
                }
                Line::Child(r) => match &r.kind {
                    RowKind::Var(v) => {
                        row.col(|ui| vars::name_cell(ui, model, r.depth, &r.path, v, out));
                        row.col(|ui| vars::value_cell(ui, v, out));
                        row.col(|ui| vars::type_cell(ui, v));
                    }
                    other => {
                        row.col(|ui| vars::placeholder_cell(ui, r.depth, other));
                        row.col(|_| {});
                        row.col(|_| {});
                    }
                },
            });
        });
}
