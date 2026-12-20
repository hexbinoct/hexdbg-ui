//! Threads: a click selects one (its stack is fetched).

use egui::{Button, RichText, ScrollArea, Ui};

use super::empty_hint;
use crate::command::Command;
use crate::model::{Model, SessionState};

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    if model.threads.is_empty() {
        empty_hint(ui, if model.state.is_live() { "Threads are listed at a stop." } else { "No session." });
        return;
    }
    let stopped_on = match &model.state {
        SessionState::Stopped { thread_id, .. } => *thread_id,
        _ => None,
    };
    ScrollArea::vertical().id_salt("threads").auto_shrink([false, false]).show(ui, |ui| {
        for t in &model.threads {
            let selected = model.selected_thread == Some(t.id);
            let name = if t.name.is_empty() { "(unnamed)" } else { t.name.as_str() };
            let mark = if stopped_on == Some(t.id) { "stopped here" } else { "" };
            let text = RichText::new(format!("{:>8}  {name}", t.id)).monospace();
            let b = ui.add_enabled(
                model.state.is_stopped(),
                Button::selectable(selected, text)
                    .right_text(RichText::new(mark).weak())
                    .min_size(egui::vec2(ui.available_width(), 0.0)),
            );
            if b.clicked() && !selected {
                out.push(Command::SelectThread(t.id));
            }
        }
    });
}
