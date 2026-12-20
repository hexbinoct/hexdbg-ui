//! Call Stack: the selected thread's frames, top first. A click selects a frame (its source,
//! scopes and watches follow).

use egui::{Button, RichText, ScrollArea, Ui};

use super::empty_hint;
use crate::command::Command;
use crate::model::{Model, StackFrame};

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    if !model.state.is_stopped() {
        empty_hint(ui, "The call stack shows at a stop.");
        return;
    }
    if model.stack.is_empty() {
        empty_hint(ui, "loading the stack...");
        return;
    }
    ScrollArea::vertical().id_salt("call-stack").auto_shrink([false, false]).show(ui, |ui| {
        for f in &model.stack {
            let selected = model.selected_frame == Some(f.id);
            let (name, place) = frame_text(f);
            let b = ui.add(
                Button::selectable(selected, name).right_text(place).min_size(egui::vec2(ui.available_width(), 0.0)),
            );
            if b.clicked() && !selected {
                out.push(Command::SelectFrame(f.id));
            }
        }
    });
}

/// The frame's name, and where it is (`file:line`, or nothing for a frame without source).
fn frame_text(f: &StackFrame) -> (RichText, RichText) {
    let place = match (&f.source_name, &f.source_path) {
        (Some(n), _) => format!("{n}:{}", f.line),
        (None, Some(p)) => format!("{p}:{}", f.line),
        (None, None) => String::new(),
    };
    let name = RichText::new(&f.name).monospace();
    let name = if f.source_path.is_none() || f.presentation_hint.as_deref() == Some("subtle") { name.weak() } else { name };
    (name, RichText::new(place).weak())
}
