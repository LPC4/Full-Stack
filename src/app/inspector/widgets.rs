//! Row and formatting helpers every inspector pane shares.

use crate::app::{chrome, metrics};
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, FontId, Sense, pos2, vec2};

pub(super) const RUNNING_CAPTURE_INTERVAL: f64 = 0.25;

// Recapture when there is no prior snapshot, or the step count advanced and
// we are paused or past the interval.
pub(super) fn capture_due(last: Option<(u64, f64)>, steps: u64, running: bool, now: f64) -> bool {
    match last {
        None => true,
        Some((last_steps, last_time)) => {
            last_steps != steps && (!running || now - last_time > RUNNING_CAPTURE_INTERVAL)
        }
    }
}

pub(super) fn section_label(ui: &mut egui::Ui, text: &str) {
    chrome::indented(ui, |ui| {
        ui.label(theme::label(text));
    });
}

// Overwide values are left-elided; keeping the tail ends paths well.
pub(super) fn stat_row(ui: &mut egui::Ui, key: &str, value: &str) {
    let font = FontId::proportional(theme::UI_TEXT_SIZE);
    key_value_row(ui, &theme::sentence(key), font, value);
}

// For keys that are code themselves, such as symbol names.
pub(super) fn code_row(ui: &mut egui::Ui, key: &str, value: &str) {
    key_value_row(ui, key, FontId::monospace(metrics::LABEL_TEXT_SIZE), value);
}

fn key_value_row(ui: &mut egui::Ui, key: &str, key_font: FontId, value: &str) {
    let width = ui.available_width();
    let font = FontId::monospace(metrics::LABEL_TEXT_SIZE);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
    }
    let key_rect = painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        key,
        key_font,
        theme::TEXT_DIM,
    );
    let avail = width - 2.0 * metrics::PANEL_INSET_X - key_rect.width() - 12.0;
    painter.text(
        pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
        Align2::RIGHT_CENTER,
        elide_left(value, (avail / char_w).max(0.0) as usize),
        font,
        theme::TEXT,
    );
    let elided = value.chars().count() as f32 * char_w > avail;
    if elided {
        resp.on_hover_text(format!("{key}: {value}"));
    }
}

fn elide_left(text: &str, fit: usize) -> String {
    let len = text.chars().count();
    if len <= fit {
        return text.to_owned();
    }
    let keep = fit.saturating_sub(2);
    let tail: String = text.chars().skip(len - keep).collect();
    format!("..{tail}")
}

pub(super) fn kv_line(ui: &mut egui::Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(theme::label(key));
        ui.label(theme::mono(
            value.to_owned(),
            metrics::STATUS_TEXT_SIZE,
            theme::TEXT_DIM,
        ));
    });
}

pub(super) fn mono_row(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    row(ui, text, color, Sense::hover());
}

pub(super) fn link_row(ui: &mut egui::Ui, text: &str, color: egui::Color32) -> egui::Response {
    let resp = row(ui, text, color, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn row(ui: &mut egui::Ui, text: &str, color: egui::Color32, sense: Sense) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), sense);
    if resp.hovered() && sense.senses_click() {
        ui.painter_at(rect)
            .rect_filled(rect, 0.0, theme::SURFACE_ALT);
    }
    ui.painter_at(rect).text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        color,
    );
    resp
}

pub(super) fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1}M", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1}k", bytes as f64 / 1024.0)
    } else {
        format!("{bytes}B")
    }
}

pub(super) fn rate_str(num: u64, den: u64) -> String {
    if den == 0 {
        "--".to_owned()
    } else {
        format!("{:.1}%", num as f64 / den as f64 * 100.0)
    }
}

pub(super) fn percent(num: u64, den: u64, label: &str) -> String {
    if den == 0 {
        label.to_owned()
    } else {
        format!("{label} ({:.1}%)", num as f64 / den as f64 * 100.0)
    }
}

pub(super) fn cache_bytes(n: usize) -> String {
    if n >= 1 << 20 {
        format!("{} MiB", n >> 20)
    } else if n >= 1 << 10 {
        format!("{} KiB", n >> 10)
    } else {
        format!("{n} B")
    }
}
