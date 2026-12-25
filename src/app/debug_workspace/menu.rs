use crate::ui::theme;
use eframe::egui::{
    self, EventFilter, Key, Modifiers, Popup,
    containers::menu::{MenuState, SubMenu},
};

/// A toolbar menu that hands the keyboard back to its button when it closes.
pub(super) fn dropdown(ui: &mut egui::Ui, name: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    let title = theme::ui(format!("{name} {}", theme::icons::CARET_DOWN), theme::TEXT);
    let menu = ui.menu_button(title, |ui| {
        add_contents(ui);
        // Otherwise egui moves the focus sideways to whatever is behind the menu.
        let filter = EventFilter {
            horizontal_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.set_focus_lock_filter(id, filter);
            }
        });
    });
    let popup = Popup::default_response_id(&menu.response);
    let closed = menu.inner.is_some() && !Popup::is_id_open(ui.ctx(), popup);
    if closed && !ui.input(|i| i.pointer.any_click()) {
        menu.response.request_focus();
    }
}

/// A nested menu that Right Arrow enters and Left Arrow leaves.
pub(super) fn submenu(ui: &mut egui::Ui, name: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pressed = |ui: &egui::Ui, key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let button = ui.next_auto_id();
    let enter = ui.memory(|memory| memory.has_focus(button)) && pressed(ui, Key::ArrowRight);
    if enter {
        let id = SubMenu::id_from_widget_id(button);
        MenuState::mark_shown(ui.ctx(), id);
        MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    }
    let menu = ui.menu_button(name, |ui| {
        let first = ui.next_auto_id();
        add_contents(ui);
        // Asked for last: a menu is disabled while egui measures it, which drops the focus.
        if enter {
            ui.memory_mut(|memory| memory.request_focus(first));
        }
    });
    if menu.inner.is_some() && pressed(ui, Key::ArrowLeft) {
        MenuState::from_ui(ui, |state, _| state.open_item = None);
        menu.response.request_focus();
    }
}
