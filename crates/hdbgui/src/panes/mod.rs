//! The panes. Each is `fn ui(ui, &Model, &mut Vec<Command>)`: it reads the model, draws, and
//! pushes what the user asked for. A pane never holds a `Client`; what it keeps between
//! frames (an edit buffer, a scroll target) lives in egui's memory, not in the model.

pub mod call_stack;
pub mod locals;
pub mod memory;
pub mod output;
pub mod registers;
pub mod source;
pub mod threads;
pub mod vars;
pub mod watch;

use egui::accesskit::Role;
use egui::{Color32, Response, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, pos2};

/// Red for refusals and errors (the adapter's words, shown as such).
pub const ERROR: Color32 = Color32::from_rgb(0xE0, 0x6C, 0x6C);
/// Breakpoint marks.
pub const BREAKPOINT: Color32 = Color32::from_rgb(0xE5, 0x39, 0x35);
/// The current line's background (a faint amber; the syntax colors stay readable).
pub const CURRENT_LINE: Color32 = Color32::from_rgba_premultiplied(40, 34, 0, 40);
/// A selected, non-top frame's line (faint green).
pub const FRAME_LINE: Color32 = Color32::from_rgba_premultiplied(0, 31, 16, 40);
/// The current line's arrow in the gutter.
pub const CURRENT_ARROW: Color32 = Color32::from_rgb(0xFF, 0xD7, 0x00);
/// A selected, non-top frame's arrow.
pub const FRAME_ARROW: Color32 = Color32::from_rgb(0x4C, 0xC0, 0x7A);

/// A tree node's expand/collapse triangle, painted (no glyph needed) and named for
/// accessibility as "Expand NAME" / "Collapse NAME".
pub fn toggle(ui: &mut Ui, open: bool, name: &str) -> Response {
    let side = ui.spacing().icon_width.max(12.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    let label = format!("{} {name}", if open { "Collapse" } else { "Expand" });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let color = ui.style().interact(&resp).fg_stroke.color;
    let c = rect.center();
    let s = side * 0.3;
    let points = if open {
        vec![pos2(c.x - s, c.y - s * 0.5), pos2(c.x + s, c.y - s * 0.5), pos2(c.x, c.y + s * 0.6)]
    } else {
        vec![pos2(c.x - s * 0.5, c.y - s), pos2(c.x + s * 0.6, c.y), pos2(c.x - s * 0.5, c.y + s)]
    };
    ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
    resp
}

/// The space a [`toggle`] takes, for rows without one.
pub fn toggle_space(ui: &mut Ui) {
    let side = ui.spacing().icon_width.max(12.0);
    ui.add_space(side);
}

/// A centered hint for an empty pane.
pub fn empty_hint(ui: &mut Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.weak(text);
    });
}
