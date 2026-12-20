//! Source: the shown file, C# highlighted by syntect, with line numbers, a breakpoint gutter
//! (a click toggles; a filled mark is verified, a ring is not), and the selected frame's line
//! highlighted and scrolled into view. View-only.
//!
//! Rows are virtualized (`ScrollArea::show_rows`); highlighting runs once per file and is
//! cached in egui memory.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use egui::accesskit::Role;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Id, Label, RichText, ScrollArea, Sense, Shape, Stroke, TextStyle, Ui, WidgetInfo, vec2};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

use super::{empty_hint, BREAKPOINT, CURRENT_ARROW, CURRENT_LINE, ERROR, FRAME_ARROW, FRAME_LINE};
use crate::command::Command;
use crate::model::{Breakpoint, Model, SourceText};

/// Per line, colored byte ranges of that line's text (newline excluded).
type Highlighted = Arc<Vec<Vec<(Color32, Range<usize>)>>>;

const GUTTER: f32 = 16.0;

pub fn ui(ui: &mut Ui, model: &Model, out: &mut Vec<Command>) {
    let Some(path) = model.shown_source.as_deref() else {
        empty_hint(ui, "Open a program and launch it, or open a source file to set breakpoints.");
        return;
    };
    let text = match model.sources.get(path) {
        Some(SourceText::Loaded(t)) => Arc::clone(t),
        Some(SourceText::Failed(e)) => {
            ui.colored_label(ERROR, e);
            return;
        }
        None => {
            ui.weak(format!("loading {path}..."));
            return;
        }
    };

    ui.horizontal(|ui| {
        ui.add(Label::new(RichText::new(path).small().weak()).truncate());
    });

    let mut lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if lines.len() > 1 && lines.last() == Some(&"") {
        lines.pop(); // the file's final newline ends the last line; it is not a line of its own
    }
    let dark = ui.visuals().dark_mode;
    let colors = highlighted(ui, path, &text, dark);
    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.text_style_height(&TextStyle::Monospace).max(GUTTER);
    let digits = lines.len().to_string().len().max(3);
    let number_w = ui.ctx().fonts_mut(|f| f.glyph_width(&font, '0')) * digits as f32 + 8.0;
    let breakpoints: &[Breakpoint] = model.breakpoints.get(path).map(Vec::as_slice).unwrap_or(&[]);
    let current = model.current_location().filter(|(p, _)| *p == path).map(|(_, l)| l as usize);
    let (current_color, arrow_color) =
        if model.selected_frame_is_top() { (CURRENT_LINE, CURRENT_ARROW) } else { (FRAME_LINE, FRAME_ARROW) };

    // Scroll the current line into view when it changes and is outside what was visible.
    let visible_id = Id::unique(("source-visible", path));
    let target_id = Id::unique(("source-target", path));
    let mut scroll = ScrollArea::both().id_salt(("source", path)).auto_shrink([false, false]);
    if let Some(line) = current {
        let target = (model.selected_frame, line);
        let seen = ui.ctx().data_mut(|d| d.get_temp::<(Option<i64>, usize)>(target_id));
        if seen != Some(target) {
            ui.ctx().data_mut(|d| d.insert_temp(target_id, target));
            let visible = ui.ctx().data_mut(|d| d.get_temp::<Range<usize>>(visible_id));
            let inside = visible.is_some_and(|v| v.start + 2 <= line && line + 2 < v.end);
            if !inside {
                let stride = row_h + ui.spacing().item_spacing.y;
                let offset = (line.saturating_sub(1)) as f32 * stride - ui.available_height() / 2.0;
                scroll = scroll.vertical_scroll_offset(offset.max(0.0));
            }
        }
    }

    scroll.show_rows(ui, row_h, lines.len(), |ui, range| {
        ui.ctx().data_mut(|d| d.insert_temp(visible_id, range.start + 1..range.end + 1));
        for i in range {
            let n = i + 1;
            let bg = ui.painter().add(Shape::Noop);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let arrow = (current == Some(n)).then_some(arrow_color);
                gutter(ui, path, n as u32, breakpoints, arrow, row_h, out);
                let (num_rect, _) = ui.allocate_exact_size(vec2(number_w, row_h), Sense::hover());
                ui.painter().text(
                    num_rect.right_center() - vec2(4.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    n.to_string(),
                    font.clone(),
                    ui.visuals().weak_text_color(),
                );
                let job = line_job(lines[i], colors.get(i).map(Vec::as_slice).unwrap_or(&[]), &font, ui);
                ui.add(Label::new(job).extend().selectable(false));
            });
            if current == Some(n) {
                let mut r = row.response.rect;
                r.set_right(r.right().max(ui.clip_rect().right()));
                ui.painter().set(bg, Shape::rect_filled(r, 0.0, current_color));
            }
        }
    });
}

/// One gutter cell: the click target that toggles a breakpoint on this line, its mark, and
/// (on the selected frame's line) the current-line arrow.
fn gutter(
    ui: &mut Ui,
    path: &str,
    line: u32,
    breakpoints: &[Breakpoint],
    arrow: Option<Color32>,
    row_h: f32,
    out: &mut Vec<Command>,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(GUTTER, row_h), Sense::click());
    let here = breakpoints.iter().find(|b| b.shown_line() == line);
    // A breakpoint the adapter moved also leaves a faint mark where it was asked for.
    let moved_from = breakpoints.iter().find(|b| b.line == line && b.shown_line() != line);
    let state = match here {
        Some(b) if b.verified => ": verified breakpoint",
        Some(_) => ": unverified breakpoint",
        None => "",
    };
    let current = if arrow.is_some() { ", current line" } else { "" };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Line {line} gutter{state}{current}")));
    let c = rect.center();
    let r = (row_h * 0.33).min(6.0);
    match here {
        Some(b) if b.verified => {
            ui.painter().circle_filled(c, r, BREAKPOINT);
        }
        Some(_) => {
            ui.painter().circle_stroke(c, r - 0.5, Stroke::new(1.5, Color32::from_gray(150)));
        }
        None if moved_from.is_some() => {
            ui.painter().circle_stroke(c, r - 1.5, Stroke::new(1.0, BREAKPOINT.gamma_multiply(0.5)));
        }
        None if resp.hovered() => {
            ui.painter().circle_filled(c, r, BREAKPOINT.gamma_multiply(0.35));
        }
        None => {}
    }
    if let Some(color) = arrow {
        let (h, w) = (r * 0.7, r * 0.9);
        let points = [
            egui::pos2(c.x - w, c.y - h * 0.5),
            egui::pos2(c.x, c.y - h * 0.5),
            egui::pos2(c.x, c.y - h),
            egui::pos2(c.x + w, c.y),
            egui::pos2(c.x, c.y + h),
            egui::pos2(c.x, c.y + h * 0.5),
            egui::pos2(c.x - w, c.y + h * 0.5),
        ];
        // Not convex: draw as two convex pieces (shaft and head).
        ui.painter().add(Shape::convex_polygon(vec![points[0], points[1], points[5], points[6]], color, Stroke::NONE));
        ui.painter().add(Shape::convex_polygon(vec![points[2], points[3], points[4]], color, Stroke::NONE));
    }
    let resp = match here.and_then(|b| b.message.as_deref()) {
        Some(m) => resp.on_hover_text(m),
        None => resp,
    };
    if resp.clicked() {
        out.push(Command::ToggleBreakpoint { path: path.to_string(), line });
    }
}

fn line_job(line: &str, colors: &[(Color32, Range<usize>)], font: &FontId, ui: &Ui) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = ui.visuals().text_color();
    let mut at = 0;
    for (color, range) in colors {
        if range.start > at && at < line.len() {
            job.append(&line[at..range.start.min(line.len())], 0.0, TextFormat::simple(font.clone(), plain));
        }
        if let Some(s) = line.get(range.clone()) {
            job.append(s, 0.0, TextFormat::simple(font.clone(), *color));
        }
        at = range.end;
    }
    if at < line.len() {
        job.append(&line[at..], 0.0, TextFormat::simple(font.clone(), plain));
    }
    if job.sections.is_empty() {
        job.append(" ", 0.0, TextFormat::simple(font.clone(), plain));
    }
    job
}

struct Syntect {
    syntaxes: SyntaxSet,
    dark: Theme,
    light: Theme,
}

fn syntect() -> &'static Syntect {
    static S: OnceLock<Syntect> = OnceLock::new();
    S.get_or_init(|| {
        let mut themes = ThemeSet::load_defaults().themes;
        Syntect {
            syntaxes: SyntaxSet::load_defaults_newlines(),
            dark: themes.remove("base16-ocean.dark").unwrap_or_default(),
            light: themes.remove("InspiredGitHub").unwrap_or_default(),
        }
    })
}

/// The file's highlighting, computed once per (path, text, theme) and kept in egui memory.
fn highlighted(ui: &Ui, path: &str, text: &Arc<str>, dark: bool) -> Highlighted {
    let id = Id::unique(("source-highlight", path, text.len(), dark));
    if let Some(h) = ui.ctx().data_mut(|d| d.get_temp::<Highlighted>(id)) {
        return h;
    }
    let s = syntect();
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("cs");
    let syntax = s
        .syntaxes
        .find_syntax_by_extension(ext)
        .or_else(|| s.syntaxes.find_syntax_by_extension("cs"))
        .unwrap_or_else(|| s.syntaxes.find_syntax_plain_text());
    let mut h = HighlightLines::new(syntax, if dark { &s.dark } else { &s.light });
    let mut all = Vec::new();
    for line in LinesWithEndings::from(text) {
        let mut spans = Vec::new();
        let mut at = 0;
        if let Ok(regions) = h.highlight_line(line, &s.syntaxes) {
            let body = line.trim_end_matches(['\n', '\r']).len();
            for (style, piece) in regions {
                let end = (at + piece.len()).min(body);
                if at < end {
                    let c = style.foreground;
                    spans.push((Color32::from_rgb(c.r, c.g, c.b), at..end));
                }
                at += piece.len();
            }
        }
        all.push(spans);
    }
    let h: Highlighted = Arc::new(all);
    ui.ctx().data_mut(|d| d.insert_temp(id, Arc::clone(&h)));
    h
}
