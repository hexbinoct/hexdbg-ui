//! Output / Console: the program's and adapter's output, plus an input line that evaluates
//! in the selected frame (`evaluate`, context `repl`).

use egui::{Color32, Id, Label, RichText, ScrollArea, TextEdit, TextStyle, Ui};

use super::ERROR;
use crate::command::Command;
use crate::model::Model;

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    let row_h = ui.text_style_height(&TextStyle::Monospace);
    let input_h = ui.spacing().interact_size.y + ui.spacing().item_spacing.y * 2.0 + 4.0;
    let log_h = (ui.available_height() - input_h).max(row_h);
    ScrollArea::vertical()
        .id_salt("output-log")
        .auto_shrink([false, false])
        .max_height(log_h)
        .stick_to_bottom(true)
        .show_rows(ui, row_h, model.output.len(), |ui, range| {
            for line in &model.output[range] {
                let text = RichText::new(&line.text).monospace();
                let text = match line.category.as_str() {
                    "stderr" | "error" | "important" => text.color(ERROR),
                    "input" => text.color(Color32::from_rgb(0x6C, 0xA8, 0xE0)),
                    "console" | "adapter" => text.weak(),
                    _ => text,
                };
                ui.add(Label::new(text).extend());
            }
        });
    ui.separator();

    let buf_id = Id::unique("console-input");
    let field_id = Id::unique("console-input-field");
    let mut text = ui.ctx().data_mut(|d| d.get_temp::<String>(buf_id)).unwrap_or_default();
    let hint = if model.state.is_stopped() { "Evaluate in the selected frame" } else { "Evaluate (at a stop)" };
    let resp = ui.add(
        TextEdit::singleline(&mut text)
            .id(field_id)
            .hint_text(hint)
            .font(TextStyle::Monospace)
            .desired_width(f32::INFINITY),
    )
    .accessible_name("Console input");
    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty() {
        out.push(Command::EvaluateRepl(text.trim().to_string()));
        text.clear();
        resp.request_focus();
    }
    ui.ctx().data_mut(|d| d.insert_temp(buf_id, text));
}
