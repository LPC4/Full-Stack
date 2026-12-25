use super::{FullStackApp, MachineState, MainSurface, TerminalKind, Tool, egui, quick_open};

impl FullStackApp {
    pub(super) fn handle_shortcuts(&mut self, ui: &egui::Ui, now: f64) {
        if self.pending_config.is_some() {
            return;
        }
        if self.guest_input_active() && ui.input(|i| i.modifiers.command || i.modifiers.ctrl) {
            return;
        }
        if self.settings_open && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W)) {
            self.settings_open = false;
            return;
        }
        if ui.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::S)) {
            self.save_all_documents();
        } else if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save_active_document();
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::B)) {
            self.build_selected_config(now);
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::R)) {
            self.run_selected_config(now);
        }
        // Debug transport: F5 resume-or-run (shift: debug when idle, stop when
        // live; ctrl: restart), F6 pause, F10 steps per the dock unit.
        if ui.input(|i| i.key_pressed(egui::Key::F5)) {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            let alive = self.live.as_ref().is_some_and(|live| live.state.is_alive());
            if alive && shift {
                self.stop_live_machine();
            } else if alive && ctrl {
                self.restart_selected_config(now);
            } else if alive {
                if let Some(live) = &mut self.live
                    && live.state == MachineState::Paused
                {
                    live.resume();
                }
            } else if shift {
                self.debug_selected_config(now);
            } else {
                self.run_selected_config(now);
            }
        }
        // F9: toggle a breakpoint on the editor's caret line.
        if !self.settings_open
            && ui.input(|i| i.key_pressed(egui::Key::F9))
            && let (Some((line, _)), Some(path)) = (self.cursor_pos, self.active_path())
        {
            self.toggle_source_breakpoint(path.as_str(), line);
        }
        if ui.input(|i| i.key_pressed(egui::Key::F6))
            && let Some(live) = &mut self.live
        {
            live.pause();
        }
        let paused = self
            .live
            .as_ref()
            .is_some_and(|live| live.state == MachineState::Paused);
        if paused && ui.input(|i| i.key_pressed(egui::Key::F10)) {
            self.step_selected_live_machine();
        }
        if paused && ui.input(|i| i.key_pressed(egui::Key::F11)) {
            if ui.input(|i| i.modifiers.shift) {
                if let Some(live) = &mut self.live {
                    live.step_out();
                }
            } else {
                self.step_into_selected_live_machine();
            }
        }
        // Plain keys: browsers claim Alt+Left and Ctrl+[ for their own history.
        if paused && self.debugger_focused() && !ui.ctx().egui_wants_keyboard_input() {
            for (key, back) in [
                (egui::Key::OpenBracket, true),
                (egui::Key::CloseBracket, false),
            ] {
                if ui.input(|i| i.modifiers.is_none() && i.key_pressed(key)) {
                    self.travel(back);
                }
            }
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::J)) {
            self.set_terminal_visible(!self.terminal_visible());
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::W)) {
            match self.main_surface {
                MainSurface::Debugger => self.close_debugger_surface(),
                MainSurface::Document => self.close_active_path(),
            }
        }
        if ui.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::F)) {
            self.settings_open = false;
            self.layout.compact_tool_open = true;
            self.tool = Tool::Search;
            self.search.request_focus();
        } else if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            self.settings_open = false;
            self.layout.compact_tool_open = false;
            self.find.request_open();
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::P)) {
            self.quick_open = Some(quick_open::QuickOpenState::default());
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma)) {
            self.settings_open = !self.settings_open;
        }
        // Escape belongs to whatever is in front of Settings.
        let covered = self.quick_open.is_some()
            || self.explorer.confirming_delete()
            || egui::Popup::is_any_open(ui.ctx());
        if self.settings_open && !covered && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }
    }

    pub(super) fn guest_input_active(&self) -> bool {
        let alive = self.live.as_ref().is_some_and(|live| live.state.is_alive());
        // The debugger always shows a terminal, so there only the focused one takes keys.
        alive
            && self.terminal_visible()
            && self.terminal.active == TerminalKind::Machine
            && (self.terminal.machine_focused || !self.debugger_focused())
    }
}
