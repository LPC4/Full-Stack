use super::metrics;
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, Sense, pos2, vec2};

pub(super) fn centered_hint(ui: &mut egui::Ui, text: &str) {
    ui.centered_and_justified(|ui| {
        ui.label(theme::ui(text, theme::TEXT_DIM));
    });
}

// Shares the tab strip's height so headers line up across the window.
pub(super) fn panel_header(ui: &mut egui::Ui, title: &str) {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), metrics::TAB_STRIP_HEIGHT),
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, title));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::CHROME);
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::strong_font(theme::UI_TEXT_SIZE),
        theme::TEXT_STRONG,
    );
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, theme::HAIRLINE),
    );
}

/// Outlines the focused control while the keyboard moves focus, and hides on a click.
pub(super) fn keyboard_focus_ring(
    ctx: &egui::Context,
    shown: &mut bool,
    focused_before: Option<egui::Id>,
) {
    let focused = ctx.memory(|memory| memory.focused());
    let (tabbed, clicked) = ctx.input(|i| (i.key_pressed(egui::Key::Tab), i.pointer.any_pressed()));
    if clicked {
        *shown = false;
    } else if tabbed && focused != focused_before {
        *shown = true;
    }
    if let Some(control) = focused
        .filter(|_| *shown)
        .and_then(|id| ctx.read_response(id))
    {
        ctx.layer_painter(control.layer_id).rect_stroke(
            control.interact_rect,
            0.0,
            ctx.global_style().visuals.selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
}

pub(super) fn combo_caret(
    ui: &egui::Ui,
    rect: egui::Rect,
    visuals: &egui::style::WidgetVisuals,
    _open: bool,
) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        theme::icons::CARET_DOWN,
        theme::ui_font(),
        visuals.fg_stroke.color,
    );
}

pub(super) fn text_button(ui: &mut egui::Ui, label: &str, color: egui::Color32) -> egui::Response {
    ui.add(egui::Button::new(theme::ui(label, color)))
}

// Left inset keeps body text aligned with the header while row fills span the column.
pub(super) fn indented(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(metrics::PANEL_INSET_X);
        ui.vertical(|ui| {
            // Mirror the left inset so right-aligned values keep off the edge.
            ui.set_max_width((ui.available_width() - metrics::PANEL_INSET_X).max(0.0));
            add_contents(ui);
        });
    });
}

pub(super) fn hairline(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, metrics::HAIRLINE_SIZE),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, theme::HAIRLINE);
}

// One tier softer than `hairline`: separates sections inside a panel, not panels.
pub(super) fn hairline_soft(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, metrics::HAIRLINE_SIZE),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, theme::HAIRLINE_SOFT);
}

pub(super) fn section_eyebrow(ui: &mut egui::Ui, title: &str) {
    ui.add_space(metrics::DOCK_SECTION_GAP);
    ui.label(theme::label(title));
    ui.add_space(metrics::SECTION_GAP - 2.0);
    hairline_soft(ui);
    ui.add_space(metrics::SECTION_GAP);
}

pub(super) fn segmented(ui: &mut egui::Ui, options: &[&str], selected: usize) -> Option<usize> {
    let font = theme::ui_font();
    let seg_w = options
        .iter()
        .map(|label| {
            ui.fonts_mut(|f| f.layout_no_wrap((*label).to_owned(), font.clone(), theme::TEXT))
                .size()
                .x
        })
        .fold(0.0f32, f32::max)
        + 2.0 * metrics::SEGMENT_PAD_X;
    let size = vec2(seg_w * options.len() as f32, metrics::SEGMENT_HEIGHT);
    let (rect, strip) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, theme::HAIRLINE),
        egui::StrokeKind::Inside,
    );
    let mut clicked = None;
    for (i, label) in options.iter().enumerate() {
        let seg = egui::Rect::from_min_size(
            pos2(rect.left() + i as f32 * seg_w, rect.top()),
            vec2(seg_w, rect.height()),
        );
        let resp = ui
            .interact(seg, strip.id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                i == selected,
                *label,
            )
        });
        if i == selected {
            painter.rect_filled(seg, 0.0, theme::SURFACE_ALT);
        }
        if resp.clicked() && i != selected {
            clicked = Some(i);
        }
        painter.text(
            seg.center(),
            Align2::CENTER_CENTER,
            *label,
            font.clone(),
            if i == selected || resp.hovered() {
                theme::TEXT_STRONG
            } else {
                theme::TEXT_DIM
            },
        );
    }
    clicked
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionTone {
    Primary,
    Normal,
}

pub(super) fn action_row(ui: &mut egui::Ui, actions: &[(&str, ActionTone)]) -> Option<usize> {
    let mut clicked = None;
    let avail = ui.available_width();
    let n = actions.len() as f32;
    let width = (avail - (n - 1.0) * metrics::ACTION_GAP) / n;
    let (row, _) =
        ui.allocate_exact_size(vec2(avail, metrics::ACTION_BUTTON_HEIGHT), Sense::hover());
    for (i, (label, tone)) in actions.iter().enumerate() {
        let rect = egui::Rect::from_min_size(
            pos2(
                row.left() + i as f32 * (width + metrics::ACTION_GAP),
                row.top(),
            ),
            vec2(width, row.height()),
        );
        let id = ui.id().with(("action_row", i, *label));
        let resp = ui.interact(rect, id, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, *label));
        let painter = ui.painter_at(rect);
        if resp.hovered() {
            painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        }
        let (border, text) = match tone {
            ActionTone::Primary => (theme::ELECTRIC, theme::ELECTRIC),
            ActionTone::Normal => (theme::HAIRLINE, theme::TEXT),
        };
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            *label,
            theme::ui_font(),
            text,
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

// Every tab strip marks its front tab the same way: open canvas under a top line.
pub(super) fn front_tab(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let line = egui::Rect::from_min_max(
        rect.left_top(),
        pos2(rect.right(), rect.top() + metrics::TAB_ACCENT_HEIGHT),
    );
    painter.rect_filled(line, 0.0, color);
}

pub(super) fn view_tab(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = theme::ui_font();
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT));
    let size = vec2(
        galley.size().x + 2.0 * metrics::TAB_PAD_X,
        metrics::TAB_STRIP_HEIGHT,
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(rect, 0.0, theme::CANVAS);
        front_tab(&painter, rect, theme::ELECTRIC);
    } else if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let color = if active {
        theme::TEXT_STRONG
    } else if resp.hovered() {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, color);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, label)
    });
    resp
}
