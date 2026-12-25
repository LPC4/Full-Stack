use super::{FullStackApp, chrome, metrics};
use crate::ui::theme;
use chrome::ActionTone;
use eframe::egui;
use full_stack::session::MachineState;

#[derive(Clone)]
enum Transport {
    StepN(u64),
    ShowDisasm,
    FocusDebugger,
    // A `symbol` or `symbol+0x10` spec typed into the dock input.
    AddBreakpoint(String),
    InspectInstruction(u64),
    RemoveBreakpoint(u64),
    ClearBreakpoints,
    // Clears the history when turned off.
    ToggleTimeTravel,
    ScrubTo(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StepUnit {
    Line,
    Instruction,
    Cycle,
}

impl FullStackApp {
    pub(super) fn step_options(&mut self, ui: &mut egui::Ui) {
        ui.set_width(210.0);
        if let Some(action) = step_section(ui, &mut self.step_unit, &mut self.step_count) {
            self.apply_transport(action);
            ui.close();
        }
    }

    pub(super) fn machine_dock(&mut self, ui: &mut egui::Ui) {
        if !self.debugger_focused() {
            chrome::panel_header(ui, "Debugger");
        }
        let mut action = None;
        let mut bp_entry = std::mem::take(&mut self.breakpoint_entry);
        let mut time_scrub = self.time_scrub;
        let mut time_follow = self.time_follow_now;
        let debugger_focused = self.debugger_focused();
        if let Some(live) = &self.live {
            chrome::indented(ui, |ui| {
                // The debugger toolbar already names the state; a fault needs its detail here.
                if (!debugger_focused || matches!(live.state, MachineState::Faulted(_)))
                    && let Some(act) = state_section(ui, live)
                {
                    action = Some(act);
                }
                if !debugger_focused {
                    ui.add_space(metrics::SECTION_GAP);
                    if chrome::action_row(ui, &[("Open debugger", ActionTone::Primary)]) == Some(0)
                    {
                        action = Some(Transport::FocusDebugger);
                    }
                }
                if let Some(bp_action) = breakpoints_section(ui, live, &mut bp_entry) {
                    action = Some(bp_action);
                }
                // The debugger gives the timeline its own pane while one is open.
                if !(debugger_focused && self.debug_workspace.has_timeline())
                    && let Some(tt_action) =
                        time_travel_section(ui, live, &mut time_scrub, &mut time_follow)
                {
                    action = Some(tt_action);
                }
            });
        }
        self.breakpoint_entry = bp_entry;
        self.time_scrub = time_scrub;
        self.time_follow_now = time_follow;
        if let Some(action) = action {
            self.apply_transport(action);
        }
    }

    pub(super) fn timeline_pane(&mut self, ui: &mut egui::Ui) {
        let Some(live) = &self.live else {
            chrome::centered_hint(ui, "No machine session. Press Run to start one.");
            return;
        };
        let (mut scrub, mut follow) = (self.time_scrub, self.time_follow_now);
        let mut action = None;
        chrome::indented(ui, |ui| {
            action = time_travel_section(ui, live, &mut scrub, &mut follow);
            if !live.timeline.enabled() {
                ui.label(theme::ui(
                    "Turn this on to record the machine while it runs, then drag back to an \
                     earlier moment.",
                    theme::TEXT_DIM,
                ));
            }
        });
        self.time_scrub = scrub;
        self.time_follow_now = follow;
        if let Some(action) = action {
            self.apply_transport(action);
        }
    }

    // Applied after the render borrow ends.
    fn apply_transport(&mut self, action: Transport) {
        let mut persist_breakpoints = false;
        match action {
            Transport::ShowDisasm => {
                self.debug_workspace.show_disassembly();
                self.focus_debugger();
            }
            Transport::FocusDebugger => {
                self.focus_debugger();
            }
            Transport::InspectInstruction(addr) => {
                self.inspect_instruction(addr);
            }
            Transport::AddBreakpoint(spec) => {
                if let Some(live) = &mut self.live {
                    match live.resolve_breakpoint(&spec) {
                        Ok(addr) => {
                            live.breakpoints.insert(addr);
                            self.breakpoint_entry.clear();
                            persist_breakpoints = true;
                        }
                        Err(err) => {
                            self.status_message = Some(format!("breakpoint `{spec}`: {err}"));
                        }
                    }
                }
            }
            Transport::ToggleTimeTravel => {
                if let Some(live) = &mut self.live {
                    let on = !live.timeline.enabled();
                    live.timeline.set_enabled(on);
                    if !on {
                        self.time_scrub = 0;
                        self.time_follow_now = true;
                    }
                }
            }
            Transport::ScrubTo(index) => {
                if let Some(live) = &mut self.live
                    && live.restore_timepoint(index)
                {
                    self.time_scrub = index;
                    self.code_follow = None;
                    self.clear_instruction_selection();
                    self.inspector.clear_session();
                    self.memory_view = Default::default();
                    self.debug_workspace.clear_trail();
                }
            }
            Transport::StepN(count) => {
                let step_unit = self.step_unit;
                if let Some(live) = &mut self.live {
                    match step_unit {
                        StepUnit::Line => {
                            for _ in 0..count {
                                live.step_line();
                            }
                        }
                        StepUnit::Instruction => live.step_instructions(count),
                        StepUnit::Cycle => live.step_cycles(count),
                    }
                }
            }
            Transport::RemoveBreakpoint(addr) => {
                if let Some(live) = &mut self.live {
                    live.breakpoints.remove(&addr);
                    persist_breakpoints = true;
                }
            }
            Transport::ClearBreakpoints => {
                if let Some(live) = &mut self.live {
                    live.breakpoints.clear();
                    persist_breakpoints = true;
                }
            }
        }
        if persist_breakpoints {
            self.persist_live_breakpoints();
        }
    }
}

fn state_section(ui: &mut egui::Ui, live: &full_stack::session::LiveMachine) -> Option<Transport> {
    let mut action = None;
    let (label, color) = state_style(&live.state);
    ui.add_space(metrics::SECTION_GAP);
    state_line(ui, &label, color);
    if let MachineState::Faulted(msg) = &live.state {
        ui.add_space(metrics::SECTION_GAP);
        ui.label(theme::mono(
            msg.clone(),
            metrics::STATUS_TEXT_SIZE,
            theme::DANGER,
        ));
        if let Some((name, offset)) = live.symbol_near(live.registers().pc) {
            ui.label(theme::mono(
                format!("near {name}+{offset:#x}"),
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT_DIM,
            ));
        }
        ui.add_space(metrics::SECTION_GAP);
        if chrome::action_row(ui, &[("Show disassembly", ActionTone::Normal)]) == Some(0) {
            action = Some(Transport::ShowDisasm);
        }
    }
    action
}

fn step_section(
    ui: &mut egui::Ui,
    step_unit: &mut StepUnit,
    step_count: &mut u64,
) -> Option<Transport> {
    let mut action = None;
    chrome::section_eyebrow(ui, "step");
    const UNITS: [StepUnit; 3] = [StepUnit::Line, StepUnit::Instruction, StepUnit::Cycle];
    let selected = UNITS.iter().position(|u| u == step_unit).unwrap_or(0);
    if let Some(next) = chrome::segmented(ui, &["Line", "Instr", "Cycle"], selected) {
        *step_unit = UNITS[next];
    }
    let unit = match step_unit {
        StepUnit::Line => "lines",
        StepUnit::Instruction => "instructions",
        StepUnit::Cycle => "cycles",
    };
    ui.add_space(metrics::SECTION_GAP);
    ui.horizontal(|ui| {
        if chrome::text_button(ui, "Step", theme::TEXT).clicked() {
            action = Some(Transport::StepN(*step_count));
        }
        ui.add(
            egui::DragValue::new(step_count)
                .range(1..=1_000_000)
                .speed(10),
        );
        ui.label(theme::ui(unit, theme::TEXT_FAINT));
    });
    action
}

fn breakpoints_section(
    ui: &mut egui::Ui,
    live: &full_stack::session::LiveMachine,
    entry: &mut String,
) -> Option<Transport> {
    let mut action = None;
    let count = live.breakpoints.len();
    let title = if count > 0 {
        super::diagnostics::tally(count as u64, "breakpoint")
    } else {
        "No breakpoints set".to_owned()
    };
    section_with_control(ui, &title, |ui| {
        if count > 0 && chrome::text_button(ui, "Clear", theme::TEXT_DIM).clicked() {
            action = Some(Transport::ClearBreakpoints);
        }
    });
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Laid out right to left: the add verb hugs the edge, the field fills.
        let add = chrome::text_button(ui, "Add", theme::TEXT_DIM);
        let field = ui.add_sized(
            egui::vec2(ui.available_width(), metrics::SEGMENT_HEIGHT),
            egui::TextEdit::singleline(entry)
                .margin(metrics::FIELD_MARGIN)
                .id_salt("dock_breakpoint_entry")
                .vertical_align(egui::Align::Center)
                .font(egui::TextStyle::Monospace)
                .text_color(theme::TEXT)
                .hint_text(theme::mono(
                    "symbol+0x0",
                    metrics::STATUS_TEXT_SIZE,
                    theme::TEXT_FAINT,
                )),
        );
        let submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (submitted || add.clicked()) && !entry.trim().is_empty() {
            action = Some(Transport::AddBreakpoint(entry.trim().to_owned()));
        }
    });
    ui.add_space(metrics::SECTION_GAP);
    for &addr in &live.breakpoints {
        let label = match live.symbol_near(addr) {
            Some((name, 0)) => name.to_owned(),
            Some((name, offset)) => format!("{name}+{offset:#x}"),
            None => String::new(),
        };
        if let Some(row_action) =
            breakpoint_row(ui, addr, &label, live.state == MachineState::Paused)
        {
            action = Some(row_action);
        }
    }
    action
}

fn breakpoint_row(ui: &mut egui::Ui, addr: u64, label: &str, inspect: bool) -> Option<Transport> {
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), metrics::ROW_HEIGHT),
        egui::Sense::hover(),
    );
    let remove_rect = egui::Rect::from_min_max(
        egui::pos2(
            (rect.right() - metrics::ROW_HEIGHT).max(rect.left()),
            rect.top(),
        ),
        rect.right_bottom(),
    );
    let location_rect = egui::Rect::from_min_max(rect.min, remove_rect.left_bottom());
    let resp = ui.interact(
        location_rect,
        row.id.with("location"),
        if inspect {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let remove = ui.interact(remove_rect, row.id.with("remove"), egui::Sense::click());
    let name = format!("{addr:#010x} {label}");
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            inspect,
            format!("breakpoint {name}"),
        )
    });
    remove.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("remove breakpoint {name}"),
        )
    });
    let painter = ui.painter_at(rect);
    if resp.hovered() && inspect {
        painter.rect_filled(location_rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let font = egui::FontId::monospace(metrics::STATUS_TEXT_SIZE);
    let location_painter = painter.with_clip_rect(location_rect);
    location_painter.text(
        egui::pos2(rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        format!("{addr:#010x}"),
        font.clone(),
        theme::TEXT_DIM,
    );
    location_painter.text(
        egui::pos2(rect.left() + 84.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font.clone(),
        theme::TEXT,
    );
    let glyph_color = if remove.hovered() {
        painter.rect_filled(remove_rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        theme::DANGER
    } else {
        theme::TEXT_FAINT
    };
    painter.text(
        remove_rect.center(),
        egui::Align2::CENTER_CENTER,
        "\u{00D7}",
        font,
        glyph_color,
    );
    let clicked = resp.on_hover_text(format!("Inspect {name}")).clicked() && inspect;
    if remove
        .on_hover_text(format!("Remove breakpoint {name}"))
        .clicked()
    {
        Some(Transport::RemoveBreakpoint(addr))
    } else if clicked {
        Some(Transport::InspectInstruction(addr))
    } else {
        None
    }
}

fn time_travel_section(
    ui: &mut egui::Ui,
    live: &full_stack::session::LiveMachine,
    scrub: &mut usize,
    follow: &mut bool,
) -> Option<Transport> {
    let mut action = None;
    let enabled = live.timeline.enabled();
    section_with_control(ui, "time travel", |ui| {
        if chrome::segmented(ui, &["Off", "On"], usize::from(enabled)).is_some() {
            action = Some(Transport::ToggleTimeTravel);
        }
    });
    if !enabled {
        return action;
    }
    let count = live.timeline.len();
    if count == 0 {
        ui.label(theme::ui(
            "Recording. Run or step to add history.",
            theme::TEXT_FAINT,
        ));
        return action;
    }
    let last = count - 1;
    // While following, the scrubber tracks the newest frame as history grows;
    // this is display-only (the machine is already at "now", no restore).
    if *follow {
        *scrub = last;
    }
    *scrub = (*scrub).min(last);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Right to left: the now verb hugs the edge, the scrubber fills.
        let now_button = chrome::text_button(ui, "Now", theme::TEXT_DIM);
        ui.spacing_mut().slider_width = ui.available_width();
        if ui
            .add(egui::Slider::new(scrub, 0..=last).show_value(false))
            .changed()
        {
            // Dragging back detaches; dragging to the end re-arms the follow.
            *follow = *scrub == last;
            action = Some(Transport::ScrubTo(*scrub));
        }
        if now_button.clicked() {
            *scrub = last;
            *follow = true;
            action = Some(Transport::ScrubTo(last));
        }
    });
    let retired = live.timeline.retired_at(*scrub).unwrap_or(0);
    stat_row(
        ui,
        format!("frame {}/{count}", *scrub + 1),
        format!("{retired} retired"),
        theme::TEXT_FAINT,
    );
    action
}

fn section_with_control(ui: &mut egui::Ui, title: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(metrics::DOCK_SECTION_GAP);
    ui.horizontal(|ui| {
        ui.set_height(metrics::SEGMENT_HEIGHT);
        ui.label(theme::label(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(metrics::SECTION_GAP - 2.0);
}

fn state_line(ui: &mut egui::Ui, label: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(metrics::STATUS_DOT_SIZE, metrics::STATUS_DOT_SIZE),
            egui::Sense::hover(),
        );
        ui.painter()
            .circle_filled(rect.center(), metrics::STATUS_DOT_SIZE / 2.0, color);
        ui.label(theme::ui(label.to_owned(), color));
    });
}

fn stat_row(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    value: impl Into<String>,
    value_color: egui::Color32,
) {
    ui.horizontal(|ui| {
        ui.label(theme::mono(
            label.into(),
            metrics::STATUS_TEXT_SIZE,
            theme::TEXT_FAINT,
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(theme::mono(
                value.into(),
                metrics::STATUS_TEXT_SIZE,
                value_color,
            ));
        });
    });
}

// Shared with the terminal header so the machine state reads the same everywhere.
pub(super) fn state_style(state: &MachineState) -> (String, egui::Color32) {
    match state {
        MachineState::Running => ("Running".to_owned(), theme::ELECTRIC),
        MachineState::Paused => ("Paused".to_owned(), theme::WARNING),
        MachineState::Exited(0) => ("Exit 0".to_owned(), theme::ELECTRIC),
        MachineState::Exited(code) => (format!("Exit {code}"), theme::TEXT),
        MachineState::Stopped => ("Stopped".to_owned(), theme::TEXT_DIM),
        MachineState::Faulted(_) => ("Faulted".to_owned(), theme::DANGER),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use full_stack::workspace::{IdeWorkspace, VPath};

    #[test]
    fn only_a_successful_rewind_clears_the_selected_address_space() {
        let mut app = FullStackApp::with_workspace(
            IdeWorkspace::lessons().expect("lessons"),
            Default::default(),
        );
        let path = VPath::parse("02_array_sum/array_sum.s").expect("path");
        app.select_config(app.config_index_for_path(&path).expect("array target"));
        app.debug_selected_config(1.0);
        let live = app.live.as_mut().expect("session");
        live.timeline.set_enabled(true);
        live.step_in();
        live.step_in();
        app.inspector.pid = Some(7);
        app.memory_view.reveal_process(7, 0x1000, 0x2000);
        app.apply_transport(Transport::ScrubTo(99));
        assert_eq!(app.memory_view.process, Some((7, 0x1000)));
        app.apply_transport(Transport::ScrubTo(0));
        assert!(app.inspector.pid.is_none());
        assert!(app.memory_view.process.is_none());
        assert!(!app.memory_view.reveal_memory);
        assert!(
            app.live
                .as_ref()
                .expect("session")
                .prev_step_registers()
                .is_none()
        );
    }
}
