//! Memory: a hex view (address | 16 bytes | ASCII) of what `readMemory` returned. A byte
//! the adapter could not read is `??` (and `?` in the ASCII column), never zero.

use egui::text::{LayoutJob, TextFormat};
use egui::{Button, Color32, Id, Label, RichText, TextEdit, TextStyle, Ui};
use egui_extras::{Column, TableBuilder};

use super::ERROR;
use crate::command::Command;
use crate::model::{MemoryView, Model};

pub const ROW_BYTES: usize = 16;

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    let view = model.memory.as_ref();
    address_bar(ui, model, view, out);
    let Some(view) = view else {
        ui.weak("Type an address or expression, or use \"View memory\" on a value in Locals or Watch.");
        return;
    };
    if let Some(e) = &view.error {
        ui.colored_label(ERROR, e);
    }
    if view.loading {
        ui.weak("reading...");
    }
    let Some(base) = view.base else { return };
    if view.bytes.is_empty() {
        return;
    }

    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.text_style_height(&TextStyle::Monospace);
    let rows = view.bytes.len().div_ceil(ROW_BYTES);
    let text_color = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    TableBuilder::new(ui)
        .id_salt("memory")
        .striped(true)
        .auto_shrink([false, false])
        .column(Column::auto().at_least(130.0))
        .column(Column::auto().at_least(380.0))
        .column(Column::remainder())
        .header(row_h + 4.0, |mut h| {
            h.col(|ui| {
                ui.strong("Address");
            });
            h.col(|ui| {
                ui.strong("Bytes");
            });
            h.col(|ui| {
                ui.strong("ASCII");
            });
        })
        .body(|body| {
            body.rows(row_h, rows, |mut row| {
                let r = row.index();
                let chunk = &view.bytes[r * ROW_BYTES..((r + 1) * ROW_BYTES).min(view.bytes.len())];
                let address = base.wrapping_add((r * ROW_BYTES) as u64);
                row.col(|ui| {
                    ui.add(Label::new(RichText::new(format!("{address:016X}")).monospace().color(weak)).extend());
                });
                row.col(|ui| {
                    ui.add(Label::new(hex_job(chunk, &font, text_color, weak)).extend());
                });
                row.col(|ui| {
                    ui.add(Label::new(ascii_job(chunk, &font, text_color, weak)).extend());
                });
            });
        });
}

fn address_bar(ui: &mut Ui, model: &Model, view: Option<&MemoryView>, out: &mut Vec<Command>) {
    ui.horizontal(|ui| {
        let buf_id = Id::unique("memory-address");
        let mut text = ui.ctx().data_mut(|d| d.get_temp::<String>(buf_id)).unwrap_or_default();
        let resp = ui.add(
            TextEdit::singleline(&mut text)
                .id(Id::unique("memory-address-field"))
                .hint_text("Address or expression")
                .desired_width(260.0)
                .font(TextStyle::Monospace),
        )
    .accessible_name("Memory address");
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let go = ui.add_enabled(!text.trim().is_empty(), Button::new("Go")).clicked();
        if (enter || go) && !text.trim().is_empty() {
            out.push(Command::OpenMemoryAt(text.clone()));
        }
        ui.ctx().data_mut(|d| d.insert_temp(buf_id, text));

        let can_page = view.is_some_and(|v| !v.reference.is_empty()) && model.state.is_stopped();
        if ui.add_enabled(can_page, Button::new("Previous page")).clicked() {
            out.push(Command::MemoryPage(-1));
        }
        if ui.add_enabled(can_page, Button::new("Next page")).clicked() {
            out.push(Command::MemoryPage(1));
        }
        if let Some(v) = view.filter(|v| !v.reference.is_empty()) {
            let at = match v.offset {
                0 => v.reference.clone(),
                o if o > 0 => format!("{} + 0x{o:x}", v.reference),
                o => format!("{} - 0x{:x}", v.reference, o.unsigned_abs()),
            };
            ui.weak(at);
        }
    });
}

/// `48 65 ?? ...` with a wider gap after the eighth byte; `??` for unreadable bytes.
pub fn hex_text(chunk: &[Option<u8>]) -> String {
    let mut s = String::with_capacity(ROW_BYTES * 3 + 1);
    for (i, b) in chunk.iter().enumerate() {
        if i > 0 {
            s.push_str(if i == 8 { "  " } else { " " });
        }
        match b {
            Some(b) => s.push_str(&format!("{b:02X}")),
            None => s.push_str("??"),
        }
    }
    s
}

fn hex_job(chunk: &[Option<u8>], font: &egui::FontId, text: Color32, weak: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (i, b) in chunk.iter().enumerate() {
        if i > 0 {
            job.append(if i == 8 { "  " } else { " " }, 0.0, TextFormat::simple(font.clone(), text));
        }
        match b {
            Some(0) => job.append("00", 0.0, TextFormat::simple(font.clone(), weak)),
            Some(b) => job.append(&format!("{b:02X}"), 0.0, TextFormat::simple(font.clone(), text)),
            None => job.append("??", 0.0, TextFormat::simple(font.clone(), ERROR)),
        }
    }
    job
}

fn ascii_job(chunk: &[Option<u8>], font: &egui::FontId, text: Color32, weak: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for b in chunk {
        let (s, c) = match b {
            Some(b @ 0x20..=0x7e) => ((*b as char).to_string(), text),
            Some(_) => (".".to_string(), weak),
            None => ("?".to_string(), ERROR),
        };
        job.append(&s, 0.0, TextFormat::simple(font.clone(), c));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::hex_text;

    #[test]
    fn unreadable_bytes_are_question_marks_not_zero() {
        let mut chunk = vec![Some(0x48), Some(0x00)];
        chunk.extend(std::iter::repeat_n(None, 14));
        let t = hex_text(&chunk);
        assert!(t.starts_with("48 00 ?? ??"));
        assert_eq!(t.matches("??").count(), 14);
        assert_eq!(t.matches("00").count(), 1);
    }
}
