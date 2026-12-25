//! Instrument-panel theme: a quiet GitHub Dark base so the depth spectrum
//! (see [`crate::ui::Layer`]) is the only loud thing on screen.

use egui::{Color32, FontId, RichText, Stroke};

#[expect(
    dead_code,
    reason = "the shared palette also contains Guide syntax tokens"
)]
mod palette {
    use egui::Color32;

    include!(concat!(env!("OUT_DIR"), "/theme_palette.rs"));
}

pub use palette::{
    ACCENT, BEZEL, BORDER, BORDER_MUTED, CANVAS, CHROME, DANGER, SCROLL_HOVER, SELECTION, SURFACE,
    SURFACE_HOVER, TEXT, TEXT_FAINT, TEXT_MUTED, TEXT_STRONG, WARNING,
};

pub const SUCCESS: Color32 = palette::SYNTAX_STRING;
pub const WELL: Color32 = CHROME;
pub const TERMINAL: Color32 = CANVAS;
pub const SURFACE_ALT: Color32 = SURFACE_HOVER;
pub const HAIRLINE: Color32 = BORDER;
pub const HAIRLINE_SOFT: Color32 = BORDER_MUTED;
pub const TEXT_DIM: Color32 = TEXT_MUTED;
pub const ELECTRIC: Color32 = ACCENT;
pub const CURRENT_LINE: Color32 = Color32::from_rgba_premultiplied(0x0B, 0x0D, 0x10, 0x7A);
pub const FIND_MATCH: Color32 = Color32::from_rgba_premultiplied(0x13, 0x24, 0x38, 0x38);
pub const FIND_MATCH_CURRENT: Color32 = Color32::from_rgba_premultiplied(0x4C, 0x37, 0x0C, 0x5C);
pub const DANGER_WASH: Color32 = Color32::from_rgba_premultiplied(0x2F, 0x0F, 0x0E, 0x30);
pub const WARNING_WASH: Color32 = Color32::from_rgba_premultiplied(0x28, 0x1D, 0x06, 0x30);

pub const UI_TEXT_SIZE: f32 = 12.0;
const STRONG_FAMILY: &str = "mono-strong";

/// Apply the instrument theme: fonts, dark base, quiet controls, tight spacing. Call once after the egui context exists.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.global_style()).clone();
    let v = &mut style.visuals;
    v.dark_mode = true;
    // An override would also beat the per-state colors of tabs, menus and buttons.
    v.override_text_color = None;
    v.weak_text_color = Some(TEXT_DIM);
    v.window_fill = CHROME;
    v.panel_fill = CANVAS;
    v.extreme_bg_color = BEZEL;
    v.text_edit_bg_color = Some(BEZEL);
    v.faint_bg_color = SURFACE;
    v.code_bg_color = CANVAS;
    v.warn_fg_color = WARNING;
    v.error_fg_color = DANGER;
    v.window_stroke = Stroke::new(1.0, HAIRLINE);
    v.window_corner_radius = egui::CornerRadius::ZERO;
    v.menu_corner_radius = egui::CornerRadius::ZERO;
    v.selection.bg_fill = SELECTION;
    v.selection.stroke = Stroke::new(1.0, ELECTRIC);
    v.hyperlink_color = ELECTRIC;
    v.text_cursor.stroke = Stroke::new(1.5, ELECTRIC);
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.disabled_alpha = 0.55;

    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::ZERO;
        w.bg_stroke = Stroke::new(1.0, HAIRLINE);
        w.fg_stroke = Stroke::new(1.0, TEXT);
    }
    v.widgets.noninteractive.bg_fill = CHROME;
    v.widgets.noninteractive.weak_bg_fill = CHROME;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = SURFACE;
    // Controls are outlines at rest; a fill means hovered or selected.
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = SURFACE_ALT;
    v.widgets.hovered.weak_bg_fill = SURFACE_ALT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, SCROLL_HOVER);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
    v.widgets.active.bg_fill = SURFACE_ALT;
    v.widgets.active.weak_bg_fill = SURFACE_ALT;
    v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
    v.widgets.open.bg_fill = SURFACE_ALT;
    v.widgets.open.weak_bg_fill = SURFACE_ALT;
    v.widgets.open.fg_stroke = Stroke::new(1.0, TEXT_STRONG);

    for role in [egui::TextStyle::Body, egui::TextStyle::Button] {
        style.text_styles.insert(role, ui_font());
    }
    let s = &mut style.spacing;
    s.item_spacing = egui::vec2(6.0, 6.0);
    s.button_padding = egui::vec2(8.0, 4.0);
    style.interaction.resize_grab_radius_side = 8.0;

    // Tab/workspace/pc-follow swaps reuse rects with new ids by design; silence
    // egui's red-rect warning. `Style::debug` exists only under debug_assertions.
    #[cfg(debug_assertions)]
    {
        style.debug.warn_if_rect_changes_id = false;
    }

    ctx.set_global_style(style);
}

// egui's built-ins stay as glyph fallback for symbols the design faces lack.
fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "plex_mono".to_owned(),
        FontData::from_static(include_bytes!("../../assets/fonts/IBMPlexMono-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "plex_mono_strong".to_owned(),
        FontData::from_static(include_bytes!(
            "../../assets/fonts/IBMPlexMono-SemiBold.ttf"
        ))
        .into(),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "plex_mono".to_owned());
    }
    // add_to_fonts wires only Proportional; add Monospace too, since controls and
    // instrument labels render there.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("phosphor".to_owned());
    let mut strong = fonts.families[&FontFamily::Monospace].clone();
    strong.insert(0, "plex_mono_strong".to_owned());
    fonts
        .families
        .insert(FontFamily::Name(STRONG_FAMILY.into()), strong);
    ctx.set_fonts(fonts);
}

/// The icon vocabulary, one glyph per verb so every surface draws the same one.
pub mod icons {
    pub use egui_phosphor::regular::{
        ARROW_ARC_RIGHT as STEP_OVER, ARROW_CLOCKWISE as RESTART, ARROW_LINE_DOWN as STEP_IN,
        ARROW_LINE_UP as STEP_OUT, BUG as DEBUG, CARET_DOWN, CARET_LEFT, CARET_RIGHT, CARET_UP,
        CPU as INSPECT, FOLDER_SIMPLE as FILES, GEAR_SIX as SETTINGS, HAMMER as BUILD,
        MAGNIFYING_GLASS as SEARCH, PAUSE, PLAY as RUN, STOP, TERMINAL_WINDOW as TERMINAL,
    };
}

/// A quiet section label. The first letter is raised so callers can pass a plain noun.
pub fn label(text: &str) -> RichText {
    ui(sentence(text), TEXT_DIM)
}

pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().into_iter().flat_map(char::to_uppercase);
    first.chain(chars).collect()
}

pub fn ui_font() -> FontId {
    FontId::monospace(UI_TEXT_SIZE)
}

/// The semibold code face, for the few titles that lead a surface.
pub fn strong_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name(STRONG_FAMILY.into()))
}

/// Interface text. The whole IDE is set in the code face, so rows never mix two.
pub fn ui(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text.into()).font(ui_font()).color(color)
}

/// A zero-padded hex value whose leading zeros recede. Zero itself keeps its last digit.
pub fn padded_hex(value: u64, size: f32, color: Color32) -> egui::text::LayoutJob {
    let text = format!("{value:016x}");
    let zeros = (value.leading_zeros() / 4).min(15) as usize;
    let mut job = egui::text::LayoutJob::default();
    for (part, color) in [(&text[..zeros], TEXT_FAINT), (&text[zeros..], color)] {
        let format = egui::TextFormat::simple(FontId::monospace(size), color);
        job.append(part, 0.0, format);
    }
    job
}

/// Monospace code/data text at a given size.
pub fn mono(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text.into())
        .font(FontId::monospace(size))
        .color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_hex_splits_leading_zeros_from_significant_digits() {
        for (value, zeros) in [(0, 15), (0xa, 15), (0x8000_0028, 8), (u64::MAX, 0)] {
            let job = padded_hex(value, 12.0, TEXT);
            assert_eq!(job.text, format!("{value:016x}"));
            let dim: usize = job
                .sections
                .iter()
                .filter(|s| s.format.color == TEXT_FAINT)
                .map(|s| s.byte_range.end.0 - s.byte_range.start.0)
                .sum();
            assert_eq!(dim, zeros);
        }
    }

    #[test]
    fn apply_selects_the_dark_palette() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let style = ctx.global_style();

        assert_eq!(ctx.theme(), egui::Theme::Dark);
        assert_eq!(style.visuals.panel_fill, CANVAS);
        assert_eq!(style.visuals.widgets.inactive.bg_fill, SURFACE);
        assert_eq!(
            style.visuals.widgets.inactive.weak_bg_fill,
            Color32::TRANSPARENT
        );
        assert_eq!(style.visuals.text_color(), TEXT);
    }
}
