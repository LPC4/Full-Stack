use super::{FullStackApp, WorkspacePreset, metrics};
use crate::ui::theme;
use crate::ui::theme::icons;
use eframe::egui;
use full_stack::session::MachineState;

const TOP_BAR_CONTROL_HEIGHT: f32 = 24.0;
const GAP: f32 = 4.0;
const ICON_WIDTH: f32 = 30.0;
const GROUP_GAP: f32 = 12.0;
const TARGET_WIDTH: f32 = 240.0;
const TARGET_MIN_WIDTH: f32 = 160.0;
const ACTION_WIDTH: f32 = 3.0 * ICON_WIDTH + 2.0 * GAP;
const ACTIONS_WIDTH: f32 = 3.0 * ACTION_WIDTH + 2.0 * GAP;

impl FullStackApp {
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, now: f64, narrow: bool) {
        let separate_target = ui.available_width() < 480.0;
        ui.spacing_mut().item_spacing = egui::vec2(GAP, 0.0);
        ui.horizontal(|ui| {
            ui.set_height(metrics::TOP_BAR_HEIGHT);
            surface_switch(ui);
            ui.add_space(GROUP_GAP);
            ui.spacing_mut().interact_size.y = TOP_BAR_CONTROL_HEIGHT;
            self.open_folder_menu(ui);
            let row = ui.max_rect();
            let mut free = egui::Rangef::new(ui.cursor().left(), row.right());
            if separate_target {
                self.target_controls(ui, false);
                return;
            }
            if !narrow {
                free.max = self.session_bar(ui, now, false);
            }
            product_title(ui, row.y_range(), free);
        });
        if narrow {
            ui.horizontal(|ui| {
                ui.set_height(metrics::TOP_BAR_HEIGHT);
                self.session_bar(ui, now, separate_target);
            });
        }
    }

    fn session_bar(&mut self, ui: &mut egui::Ui, now: f64, separate_target: bool) -> f32 {
        let mut left = ui.max_rect().right();
        let compact = ui.available_width() < 550.0;
        ui.spacing_mut().interact_size.y = TOP_BAR_CONTROL_HEIGHT;
        if separate_target {
            ui.add_space((ui.available_width() - ACTIONS_WIDTH).max(0.0));
        } else {
            let width = ui.available_width() - ACTIONS_WIDTH - GROUP_GAP;
            let target = ui.allocate_ui_with_layout(
                egui::vec2(width, TOP_BAR_CONTROL_HEIGHT),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| self.target_controls(ui, !compact),
            );
            left = target.response.rect.left();
            ui.add_space(GROUP_GAP - GAP);
        }
        if self.machine_alive() {
            self.session_transport(ui, now, compact);
        } else {
            self.launch_controls(ui, now);
        }
        left
    }

    fn target_controls(&mut self, ui: &mut egui::Ui, show_unit: bool) {
        let alive = self.machine_alive();
        if alive && show_unit {
            let unit = match self.step_unit {
                super::machine_dock::StepUnit::Line => "Line",
                super::machine_dock::StepUnit::Instruction => "Instruction",
                super::machine_dock::StepUnit::Cycle => "Cycle",
            };
            ui.add_enabled_ui(
                self.live
                    .as_ref()
                    .is_some_and(|live| live.state == MachineState::Paused),
                |ui| {
                    ui.menu_button(
                        theme::ui(format!("{unit} {}", icons::CARET_DOWN), theme::TEXT),
                        |ui| {
                            self.step_options(ui);
                        },
                    )
                    .response
                    .on_hover_text("Step unit and count")
                },
            )
            .response
            .on_disabled_hover_text("Pause to step");
        }
        if alive
            && self.config_has_screen()
            && ui
                .button(theme::ui("Screen", theme::TEXT))
                .on_hover_text("Show screen")
                .clicked()
        {
            self.screen_visible = Some(true);
        }
        // Shrink before covering the centered title, but only to a readable width.
        let free = ui.available_rect_before_wrap();
        let beside_title = free.right() - title_span(ui).1;
        let room = if beside_title >= TARGET_MIN_WIDTH {
            beside_title
        } else {
            free.width()
        };
        self.config_selector(ui, room.min(TARGET_WIDTH));
    }

    fn open_folder_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(
            theme::ui(format!("Files {}", icons::CARET_DOWN), theme::TEXT),
            |ui| {
                if menu_item(ui, "Demo workspace")
                    .on_hover_text("Kernel, stdlib, user tools, and examples")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Demo);
                }
                if menu_item(ui, "Lessons")
                    .on_hover_text("The lessons from the written guide, one folder each")
                    .clicked()
                {
                    self.open_workspace_preset(WorkspacePreset::Lessons);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if menu_item(ui, "Browse...").clicked()
                    && !self.block_open_folder_for_dirty_documents()
                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                {
                    self.open_native_workspace_folder(&folder);
                }
            },
        )
        .response
        .on_hover_text("Open a workspace folder");
    }

    fn launch_controls(&mut self, ui: &mut egui::Ui, now: f64) {
        if primary_button(ui, &format!("{} Run", icons::RUN))
            .on_hover_text("Run (Ctrl+R / F5)")
            .clicked()
        {
            self.run_selected_config(now);
        }
        if action_button(ui, &format!("{} Debug", icons::DEBUG))
            .on_hover_text("Run paused at entry (Shift+F5)")
            .clicked()
        {
            self.debug_selected_config(now);
        }
        if action_button(ui, &format!("{} Build", icons::BUILD))
            .on_hover_text("Build (Ctrl+B)")
            .clicked()
        {
            self.build_selected_config(now);
        }
    }

    fn session_transport(&mut self, ui: &mut egui::Ui, now: f64, compact: bool) {
        let paused = self
            .live
            .as_ref()
            .is_some_and(|live| live.state == MachineState::Paused);
        let (icon, verb, hint) = if paused {
            (icons::RUN, "Resume", "Resume (F5)")
        } else {
            (icons::PAUSE, "Pause", "Pause (F6)")
        };
        if primary_button(ui, &format!("{icon} {verb}"))
            .on_hover_text(hint)
            .clicked()
            && let Some(live) = &mut self.live
        {
            if paused {
                live.resume();
            } else {
                live.pause();
            }
        }
        ui.add_enabled_ui(paused, |ui| {
            if compact {
                let step = egui::Button::new(theme::ui(
                    format!("Step {}", icons::CARET_DOWN),
                    theme::TEXT,
                ))
                .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT));
                egui::containers::menu::MenuButton::from_button(step).ui(ui, |ui| {
                    self.step_options(ui);
                    ui.separator();
                    if ui.button("Step over (F10)").clicked() {
                        self.step_selected_live_machine();
                        ui.close();
                    }
                    if ui.button("Step into (F11)").clicked() {
                        self.step_into_selected_live_machine();
                        ui.close();
                    }
                    if ui.button("Step out (Shift+F11)").clicked()
                        && let Some(live) = &mut self.live
                    {
                        live.step_out();
                        ui.close();
                    }
                });
            } else {
                self.step_buttons(ui, paused);
            }
        })
        .response
        .on_disabled_hover_text("Pause to step");
        if icon_button(ui, icons::RESTART, "Restart (Ctrl+F5)", false).clicked() {
            self.restart_selected_config(now);
        }
        let mut stop = egui::text::LayoutJob::default();
        for (text, color) in [(icons::STOP, theme::DANGER), (" Stop", theme::TEXT)] {
            let font = theme::ui_font();
            stop.append(text, 0.0, egui::TextFormat::simple(font, color));
        }
        if ui
            .add(egui::Button::new(stop).min_size(egui::vec2(
                ACTION_WIDTH - ICON_WIDTH - GAP,
                TOP_BAR_CONTROL_HEIGHT,
            )))
            .on_hover_text("Stop the session (Shift+F5)")
            .clicked()
        {
            self.stop_live_machine();
        }
    }

    fn step_buttons(&mut self, ui: &mut egui::Ui, paused: bool) {
        let step_tip = match self.step_unit {
            super::machine_dock::StepUnit::Line => "Step over source line (F10)",
            super::machine_dock::StepUnit::Instruction => "Step one instruction (F10)",
            super::machine_dock::StepUnit::Cycle => "Step one cycle (F10)",
        };
        if icon_button(ui, icons::STEP_OVER, step_tip, !paused).clicked() {
            self.step_selected_live_machine();
        }
        if icon_button(ui, icons::STEP_IN, "Step into (F11)", !paused).clicked() {
            self.step_into_selected_live_machine();
        }
        if icon_button(ui, icons::STEP_OUT, "Step out (Shift+F11)", !paused).clicked()
            && let Some(live) = &mut self.live
        {
            live.step_out();
        }
    }

    pub(super) fn config_selector(&mut self, ui: &mut egui::Ui, width: f32) {
        if self.configs().is_empty() {
            ui.label(theme::label("no run configs"));
            return;
        }
        let selected = self
            .selected_config()
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "select".to_owned());
        let mut chosen = None;
        ui.allocate_ui_with_layout(
            egui::vec2(width, TOP_BAR_CONTROL_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ComboBox::from_id_salt("run_config")
                    .icon(super::chrome::combo_caret)
                    .width(width)
                    .truncate()
                    .selected_text(theme::ui(&selected, theme::TEXT))
                    .show_ui(ui, |ui| {
                        for (idx, config) in self.configs().iter().enumerate() {
                            let active = idx == self.selected_config;
                            if ui
                                .selectable_label(active, theme::ui(&config.name, theme::TEXT))
                                .clicked()
                            {
                                chosen = Some(idx);
                            }
                        }
                    })
                    .response
                    .on_hover_text(selected);
            },
        );
        if let Some(idx) = chosen {
            self.request_config(idx);
        }
    }
}

const HEADER_TEXT_SIZE: f32 = 13.0;
const TITLE_WIDTH: f32 = 78.0;
// The Guide centers its header text above the bar's 1px border.
const HEADER_TEXT_LIFT: f32 = 1.0;

// Sizes come from theme/header.css, so switching to the Guide moves only the highlight.
fn surface_switch(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.x = 0.0;
    if surface_tab(ui, "Guide", 64.0, false)
        .on_hover_text("Switch to the Guide tab")
        .clicked()
    {
        open_guide(ui.ctx());
    }
    surface_tab(ui, "IDE", 48.0, true);
    ui.spacing_mut().item_spacing.x = GAP;
}

// The stretch of the bar the title needs clear, side gaps included.
fn title_span(ui: &egui::Ui) -> (f32, f32) {
    let center = ui.ctx().content_rect().center().x;
    let half = TITLE_WIDTH / 2.0 + GROUP_GAP;
    (center - half, center + half)
}

// Centered on the window like the Guide's; it gives way when the controls need the room.
fn product_title(ui: &egui::Ui, row: egui::Rangef, free: egui::Rangef) {
    let (left, right) = title_span(ui);
    if free.min > left || free.max < right {
        return;
    }
    let galley = header_text(ui, "Full stack", theme::strong_font(HEADER_TEXT_SIZE));
    let top = row.center() - galley.size().y / 2.0 - HEADER_TEXT_LIFT;
    ui.painter().galley(
        egui::pos2(left + GROUP_GAP, top),
        galley,
        theme::TEXT_STRONG,
    );
}

fn header_text(ui: &egui::Ui, text: &str, font: egui::FontId) -> std::sync::Arc<egui::Galley> {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER))
}

fn surface_tab(ui: &mut egui::Ui, label: &str, width: f32, current: bool) -> egui::Response {
    let sense = if current {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, metrics::TOP_BAR_HEIGHT), sense);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, current, label)
    });
    if current {
        super::chrome::front_tab(ui.painter(), rect, theme::ELECTRIC);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    let color = if current || resp.hovered() {
        theme::TEXT_STRONG
    } else {
        theme::TEXT_DIM
    };
    let galley = header_text(ui, label, egui::FontId::monospace(HEADER_TEXT_SIZE));
    let corner = rect.center() - galley.size() / 2.0 - egui::vec2(0.0, HEADER_TEXT_LIFT);
    ui.painter().galley(corner, galley, color);
    if current {
        resp
    } else {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }
}

fn open_guide(ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    {
        if !crate::web_reference::switch_to_guide() {
            ctx.open_url(egui::OpenUrl::new_tab("../guide/"));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    ctx.open_url(egui::OpenUrl::new_tab(
        "https://lpc4.github.io/Full-Stack/guide/",
    ));
}

fn menu_item(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.button(theme::ui(label, theme::TEXT))
}

fn action_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(theme::ui(text, theme::TEXT))
            .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT)),
    )
}

// The accent outline marks the one control that starts or continues the machine.
fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.bg_stroke = egui::Stroke::new(1.0, theme::ELECTRIC);
        }
        widgets.hovered.weak_bg_fill = theme::SELECTION;
        widgets.active.weak_bg_fill = theme::SELECTION;
        ui.add(
            egui::Button::new(theme::ui(text, theme::ELECTRIC))
                .min_size(egui::vec2(ACTION_WIDTH, TOP_BAR_CONTROL_HEIGHT)),
        )
    })
    .inner
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str, dim: bool) -> egui::Response {
    let size = egui::vec2(ICON_WIDTH, TOP_BAR_CONTROL_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered() && !dim;
    let color = if dim {
        theme::TEXT_FAINT
    } else if hovered {
        theme::TEXT_STRONG
    } else {
        theme::TEXT
    };
    let painter = ui.painter_at(rect);
    if hovered {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(16.0),
        color,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !dim, tip));
    if dim {
        resp.on_hover_text(format!("{tip} \u{00B7} pause to use"))
    } else {
        resp.on_hover_text(tip)
    }
}
