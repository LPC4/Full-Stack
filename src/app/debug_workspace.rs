mod menu;
mod saved;
mod trail;

use super::{FullStackApp, chrome, inspector::InspectorPane as Inspect, metrics};
use crate::ui::theme;
use eframe::egui;
use egui_dock::{DockArea, DockState, NodeIndex, NodePath, Split, Style, TabInsert, TabViewer};
use full_stack::session::{MachineState, PauseReason};
use serde::{Deserialize, Serialize};
pub(super) use trail::{MemoryPlace, Place};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
enum Pane {
    Source,
    Disassembly,
    Memory,
    Stack,
    Breakpoints,
    Terminal,
    Inspector(Inspect),
    Timeline,
}

impl Pane {
    const ALL: [Self; 17] = [
        Self::Source,
        Self::Disassembly,
        Self::Memory,
        Self::Stack,
        Self::Inspector(Inspect::Cpu),
        Self::Breakpoints,
        Self::Timeline,
        Self::Terminal,
        Self::Inspector(Inspect::CallStack),
        Self::Inspector(Inspect::Pipeline),
        Self::Inspector(Inspect::Caches),
        Self::Inspector(Inspect::Processes),
        Self::Inspector(Inspect::Trace),
        Self::Inspector(Inspect::GuestFs),
        Self::Inspector(Inspect::Overview),
        Self::Inspector(Inspect::Symbols),
        Self::Inspector(Inspect::Artifacts),
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Disassembly => "Disassembly",
            Self::Memory => "Memory",
            Self::Stack => "Stack",
            Self::Breakpoints => "Breakpoints",
            Self::Terminal => "Terminal",
            Self::Timeline => "Timeline",
            Self::Inspector(Inspect::Cpu) => "Registers",
            Self::Inspector(pane) => pane.label(),
        }
    }
}

type Dock = DockState<Pane>;

const SOLO_TITLE_WIDTH: f32 = 100.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Default, Serialize, Deserialize)]
enum Preset {
    #[default]
    #[serde(alias = "Lesson")]
    Default,
    Cpu,
    Kernel,
}

impl Preset {
    const ALL: [Self; 3] = [Self::Default, Self::Cpu, Self::Kernel];

    fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Cpu => "CPU",
            Self::Kernel => "Kernel",
        }
    }

    // Upper left, lower left, upper right, lower right.
    fn groups(self) -> [Vec<Pane>; 4] {
        use Inspect::{Caches, CallStack, Cpu, Pipeline, Processes, Trace};
        use Pane::{
            Breakpoints, Disassembly, Inspector, Memory, Source, Stack, Terminal, Timeline,
        };
        match self {
            Self::Default => [
                vec![Source, Disassembly],
                vec![Terminal, Breakpoints, Timeline],
                vec![Inspector(Cpu), Inspector(CallStack)],
                vec![Memory, Stack],
            ],
            Self::Cpu => [
                vec![Disassembly, Source],
                vec![Inspector(Pipeline), Memory, Terminal],
                vec![Inspector(Cpu)],
                vec![Inspector(Caches), Breakpoints, Timeline],
            ],
            Self::Kernel => [
                vec![Inspector(Processes), Source, Disassembly],
                vec![Terminal, Breakpoints, Timeline],
                vec![Inspector(Cpu), Inspector(CallStack)],
                vec![Inspector(Trace), Memory, Stack],
            ],
        }
    }

    // The panes a reopened one sits with; anything unplaced joins the registers.
    fn neighbors(self, pane: Pane) -> Vec<Pane> {
        self.groups()
            .into_iter()
            .find(|group| group.contains(&pane))
            .unwrap_or_else(|| vec![Pane::Inspector(Inspect::Cpu)])
    }

    fn layout(self) -> Dock {
        // Tall enough at 1366x768 for most registers, with some memory left below them.
        Self::arrange(self.groups(), 0.7)
    }

    fn arrange([top, bottom, right, lower]: [Vec<Pane>; 4], side_fraction: f32) -> Dock {
        let mut dock = Dock::new(top);
        let tree = dock.main_surface_mut();
        let [left, side] = tree.split_right(NodeIndex::root(), 0.63, right);
        tree.split_below(left, 0.57, bottom);
        tree.split_below(side, side_fraction, lower);
        dock
    }
}

#[derive(Clone, Copy)]
struct InstructionSelection {
    address: u64,
    steps: u64,
}

pub(super) struct Workspace {
    preset: Preset,
    docks: [Dock; 3],
    maximized: Option<Pane>,
    pending: Option<Command>,
    compact: Option<Pane>,
    inspection: Option<InstructionSelection>,
    reveals: u64,
    trail: trail::Trail,
    // Right edge of the tabs in the strip above the pane being drawn.
    strip_right: f32,
    // Kept apart because the dock is swapped out while its panes are drawn.
    has_timeline: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            preset: Preset::Default,
            docks: Preset::ALL.map(Preset::layout),
            maximized: None,
            pending: None,
            compact: None,
            inspection: None,
            reveals: 0,
            trail: trail::Trail::default(),
            strip_right: 0.0,
            has_timeline: false,
        }
    }
}

// What the toolbar asks the app to do once its borrow ends.
enum ToolbarAction {
    BackToPc,
    Travel { back: bool },
}

enum Command {
    Reveal(Pane),
    Inspect { has_source: bool },
    Maximize(Pane),
    Move(Pane, Pane, TabInsert),
    Close(Pane),
}

impl Workspace {
    fn dock(&self) -> &Dock {
        &self.docks[self.preset as usize]
    }

    // Lets a view tell a repeated request for the same address from an idle frame.
    pub(super) fn reveals(&self) -> u64 {
        self.reveals
    }

    // What a pane is showing, at the free end of its own tab strip.
    pub(super) fn strip_caption(&self, ui: &mut egui::Ui, text: &str) {
        let pane = ui.max_rect();
        let strip = egui::Rect::from_min_max(
            egui::pos2(
                self.strip_right + metrics::TAB_PAD_X,
                pane.top() - metrics::TAB_STRIP_HEIGHT,
            ),
            egui::pos2(pane.right() - metrics::PANEL_INSET_X, pane.top()),
        );
        if strip.width() < 40.0 {
            return;
        }
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        let builder = egui::UiBuilder::new().max_rect(strip).layout(layout);
        let mut ui = ui.new_child(builder);
        ui.set_clip_rect(strip);
        let text = theme::mono(text, metrics::STATUS_TEXT_SIZE, theme::TEXT_DIM);
        ui.add(egui::Label::new(text).truncate().selectable(false));
    }

    pub(super) fn has_timeline(&self) -> bool {
        self.has_timeline
    }

    // The way out of a Kernel layout that has no kernel behind it.
    pub(super) fn offers_default_layout(&self) -> bool {
        self.preset == Preset::Kernel
    }

    pub(super) fn show_default_layout(&mut self) {
        self.show_preset(Preset::Default);
    }

    fn show_preset(&mut self, preset: Preset) {
        self.preset = preset;
        self.maximized = None;
        self.compact = None;
    }

    pub(super) fn clear_trail(&mut self) {
        self.trail.clear();
    }

    pub(super) fn show_disassembly(&mut self) {
        if self.preset == Preset::Default {
            self.pending = Some(Command::Reveal(Pane::Disassembly));
        }
    }

    fn visible(&self, pane: Pane) -> bool {
        if let Some(only) = self.maximized.or(self.compact) {
            return only == pane;
        }
        let dock = self.dock();
        dock.find_tab(&pane).is_some_and(|path| {
            dock[path.node_path()]
                .get_leaf()
                .is_some_and(|leaf| leaf.active == path.tab)
        })
    }

    fn apply(&mut self, command: Command) {
        let prefer_disassembly = self.visible(Pane::Disassembly);
        let dock = &mut self.docks[self.preset as usize];
        let pane = match command {
            Command::Inspect { has_source } => {
                let pane = if has_source && !prefer_disassembly {
                    Pane::Source
                } else {
                    Pane::Disassembly
                };
                if !self.visible(pane) {
                    self.apply(Command::Reveal(pane));
                }
                return;
            }
            Command::Reveal(pane) => {
                self.maximized = None;
                if dock.find_tab(&pane).is_none() {
                    let neighbors = self.preset.neighbors(pane);
                    if let Some(home) = neighbors.iter().find_map(|near| dock.find_tab(near)) {
                        dock.set_focused_node_and_surface(home.node_path());
                    }
                    dock.push_to_focused_leaf(pane);
                }
                pane
            }
            Command::Maximize(pane) => {
                self.maximized = Some(pane);
                pane
            }
            Command::Move(pane, target, insert) => {
                self.maximized = None;
                if let (Some(src), Some(dst)) = (dock.find_tab(&pane), dock.find_tab(&target)) {
                    dock.move_tab(src, (dst.node_path(), insert));
                }
                pane
            }
            Command::Close(pane) => {
                self.maximized = None;
                self.compact = None;
                if let Some(path) = dock.find_tab(&pane) {
                    dock.remove_tab(path);
                }
                return;
            }
        };
        if self.compact.is_some() {
            self.compact = Some(pane);
        }
        if let Some(path) = dock.find_tab(&pane) {
            dock.set_active_tab(path)
                .expect("tab found in current dock");
            dock.set_focused_node_and_surface(path.node_path());
        }
    }

    fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        status: Option<(String, egui::Color32)>,
        paused: bool,
    ) -> Option<ToolbarAction> {
        let mut action = None;
        // Painted first, sized last: the row may wrap on a narrow window.
        let band = ui.painter().add(egui::Shape::Noop);
        let band_top = ui.cursor().top();
        let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
        ui.spacing_mut().interact_size.y = metrics::SEGMENT_HEIGHT;
        ui.add_space(metrics::TOOLBAR_PAD_Y);
        let narrow = ui.available_width() < 660.0 || ui.available_height() < 400.0;
        if !narrow {
            self.compact = None;
        }
        let row = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::TOOLBAR_PAD_Y;
            ui.add_space(metrics::PANEL_INSET_X);
            if narrow && self.compact.is_none() {
                let active = self
                    .dock()
                    .iter_all_tabs()
                    .filter(|(_, pane)| self.visible(**pane))
                    .min_by_key(|(path, _)| {
                        (
                            Some(path.node_path()) != self.dock().focused_leaf(),
                            path.node.0,
                        )
                    })
                    .map(|(_, pane)| *pane);
                self.compact = active;
            }
            menu::dropdown(ui, "Views", |ui| {
                for pane in Pane::ALL {
                    if ui
                        .selectable_label(self.visible(pane), pane.label())
                        .clicked()
                    {
                        self.apply(Command::Reveal(pane));
                        ui.close();
                    }
                }
            });
            menu::dropdown(ui, "Layout", |ui| {
                for preset in Preset::ALL {
                    if ui
                        .selectable_label(self.preset == preset, preset.label())
                        .clicked()
                    {
                        self.show_preset(preset);
                        ui.close();
                    }
                }
                ui.separator();
                menu::submenu(ui, "Arrange panes", |ui| {
                    let open: Vec<_> = self.dock().iter_all_tabs().map(|(_, p)| *p).collect();
                    for &pane in &open {
                        menu::submenu(ui, pane.label(), |ui| self.pane_menu(ui, pane, &open));
                    }
                });
                if ui.button("Reset current layout").clicked() {
                    self.docks[self.preset as usize] = self.preset.layout();
                    self.compact = None;
                    self.maximized = None;
                    ui.close();
                }
            });
            for (back, icon, name) in [
                (true, theme::icons::CARET_LEFT, "Previous location ([)"),
                (false, theme::icons::CARET_RIGHT, "Next location (])"),
            ] {
                let button = egui::Button::new(theme::ui(icon, theme::TEXT));
                let enabled = paused && self.trail.can_go(back);
                let response = ui.add_enabled(enabled, button);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name)
                });
                if response
                    .on_hover_text(name)
                    .on_disabled_hover_text(name)
                    .clicked()
                {
                    action = Some(ToolbarAction::Travel { back });
                }
            }
            if self.maximized.is_some() && ui.button("Restore").clicked() {
                self.maximized = None;
            }
            if let Some(selection) = self.inspection {
                ui.add_space(metrics::SECTION_GAP);
                ui.label(theme::ui(
                    format!("Inspecting {:#x}", selection.address),
                    theme::WARNING,
                ));
                if chrome::text_button(ui, "Back to PC", theme::TEXT).clicked() {
                    action = Some(ToolbarAction::BackToPc);
                }
            }
        });
        if let Some((text, color)) = status {
            let used = row.response.rect;
            let font = theme::ui_font();
            let galley = ui.fonts_mut(|f| f.layout_no_wrap(text, font, color));
            let left = ui.max_rect().right() - metrics::PANEL_INSET_X - galley.size().x;
            if used.height() < 2.0 * metrics::SEGMENT_HEIGHT && left > used.right() + 16.0 {
                let top = used.center().y - galley.size().y / 2.0;
                ui.painter().galley(egui::pos2(left, top), galley, color);
            }
        }
        ui.add_space(metrics::TOOLBAR_PAD_Y);
        let strip = egui::Rect::from_min_max(
            egui::pos2(ui.max_rect().left(), band_top),
            egui::pos2(ui.max_rect().right(), ui.cursor().top()),
        );
        ui.painter()
            .set(band, egui::Shape::rect_filled(strip, 0.0, theme::CHROME));
        chrome::hairline(ui);
        ui.spacing_mut().item_spacing.y = spacing;
        action
    }

    fn pane_menu(&mut self, ui: &mut egui::Ui, pane: Pane, open: &[Pane]) {
        if ui.button("Maximize").clicked() {
            self.pending = Some(Command::Maximize(pane));
            ui.close();
        }
        for &target in open.iter().filter(|&&other| other != pane) {
            menu::submenu(ui, &format!("Move to {}", target.label()), |ui| {
                for (label, insert) in [
                    ("Group as tab", TabInsert::Append),
                    ("Left", TabInsert::Split(Split::Left)),
                    ("Right", TabInsert::Split(Split::Right)),
                    ("Above", TabInsert::Split(Split::Above)),
                    ("Below", TabInsert::Split(Split::Below)),
                ] {
                    if ui.button(label).clicked() {
                        self.pending = Some(Command::Move(pane, target, insert));
                        ui.close();
                    }
                }
            });
        }
        if ui.button("Close").clicked() {
            self.pending = Some(Command::Close(pane));
            ui.close();
        }
    }
}

impl FullStackApp {
    pub(super) fn inspect_instruction(&mut self, address: u64) {
        let Some(live) = &self.live else { return };
        let from = self
            .inspected_instruction()
            .unwrap_or_else(|| live.registers().pc);
        if self.show_instruction(address) {
            self.debug_workspace
                .trail
                .visit(Place::Instruction(from), Place::Instruction(address));
        }
    }

    // False unless a debug session is paused.
    fn show_instruction(&mut self, address: u64) -> bool {
        let Some(live) = &self.live else { return false };
        if self.launch_mode != super::LaunchMode::Debug || live.state != MachineState::Paused {
            return false;
        }
        self.debug_workspace.inspection =
            (address != live.registers().pc).then_some(InstructionSelection {
                address,
                steps: live.steps,
            });
        self.debug_workspace.pending = Some(Command::Inspect {
            has_source: live.source_for_pc(address).is_some(),
        });
        self.debug_workspace.reveals += 1;
        self.code_follow_scrolled = None;
        self.focus_debugger();
        true
    }

    fn debugger_paused(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.state == MachineState::Paused)
    }

    pub(super) fn travel(&mut self, back: bool) {
        if !self.debugger_paused() {
            return;
        }
        match self.debug_workspace.trail.go(back) {
            Some(Place::Instruction(address)) => {
                self.show_instruction(address);
            }
            Some(Place::Memory(place)) => self.memory_view.return_to(place),
            None => {}
        }
    }

    pub(super) fn inspected_instruction(&self) -> Option<u64> {
        self.debug_workspace.inspection.map(|s| s.address)
    }

    pub(super) fn clear_instruction_selection(&mut self) {
        self.debug_workspace.inspection = None;
        if matches!(self.debug_workspace.pending, Some(Command::Inspect { .. })) {
            self.debug_workspace.pending = None;
        }
        self.code_follow_scrolled = None;
    }

    pub(super) fn terminal_visible(&self) -> bool {
        if self.settings_open {
            return false;
        }
        if self.debugger_focused() {
            self.debug_workspace.visible(Pane::Terminal)
        } else {
            self.terminal_open
        }
    }

    pub(super) fn set_terminal_visible(&mut self, visible: bool) {
        if visible {
            self.settings_open = false;
        }
        if self.debugger_focused() {
            self.debug_workspace.pending = Some(if visible {
                Command::Reveal(Pane::Terminal)
            } else {
                Command::Close(Pane::Terminal)
            });
        } else {
            self.terminal_open = visible;
        }
    }

    fn debugger_status(&self) -> Option<(String, egui::Color32)> {
        let live = self.live.as_ref()?;
        let (label, color) = super::machine_dock::state_style(&live.state);
        if live.state != MachineState::Paused {
            return Some((label, color));
        }
        let place = match live.source_for_pc(live.registers().pc) {
            Some((file, line)) => format!("{}:{line}", file.rsplit('/').next().unwrap_or(file)),
            None => format!("{:#x}", live.registers().pc),
        };
        let text = match live.pause_reason() {
            PauseReason::Entry => format!("{label} at entry, {place}"),
            PauseReason::Breakpoint => format!("{label} at breakpoint, {place}"),
            PauseReason::Rewind => format!("Rewound to {place}"),
            PauseReason::Requested | PauseReason::Target | PauseReason::Step => {
                format!("{label} at {place}")
            }
        };
        // Pausing is routine here, so amber stays reserved for things to notice.
        Some((text, theme::TEXT_DIM))
    }

    pub(super) fn debugger_surface(&mut self, ui: &mut egui::Ui) {
        if let Some(selection) = self.debug_workspace.inspection
            && !self.live.as_ref().is_some_and(|live| {
                live.state == MachineState::Paused && live.steps == selection.steps
            })
        {
            self.clear_instruction_selection();
        }
        let status = self.debugger_status();
        let paused = self.debugger_paused();
        let workspace = &mut self.debug_workspace;
        if let Some(command) = workspace.pending.take() {
            workspace.apply(command);
        }
        match workspace.toolbar(ui, status, paused) {
            Some(ToolbarAction::BackToPc) => {
                if let Some(live) = &self.live {
                    self.inspect_instruction(live.registers().pc);
                }
            }
            Some(ToolbarAction::Travel { back }) => self.travel(back),
            None => {}
        }
        let workspace = &mut self.debug_workspace;
        workspace.has_timeline = workspace.dock().find_tab(&Pane::Timeline).is_some();
        if let Some(pane) = workspace.maximized.or(workspace.compact) {
            ui.spacing_mut().item_spacing.y = 0.0;
            chrome::panel_header(ui, pane.label());
            workspace.strip_right = ui.max_rect().left() + SOLO_TITLE_WIDTH;
            ui.spacing_mut().item_spacing.y = 6.0;
            self.debug_pane(ui, pane);
        } else if workspace.dock().main_surface().is_empty() {
            if ui.button("Restore layout").clicked() {
                workspace.docks[workspace.preset as usize] = workspace.preset.layout();
            }
        } else {
            let index = workspace.preset as usize;
            let focused = workspace.dock().focused_leaf();
            let fronts = workspace
                .dock()
                .iter_all_tabs()
                .filter(|(_, pane)| workspace.visible(**pane))
                .map(|(path, pane)| (*pane, Some(path.node_path()) == focused))
                .collect();
            let mut dock = std::mem::replace(&mut workspace.docks[index], Dock::new(vec![]));
            let mut style = Style::from_egui(ui.style());
            style.tab_bar.bg_fill = theme::CHROME;
            style.tab_bar.height = metrics::TAB_STRIP_HEIGHT;
            style.tab_bar.hline_color = theme::HAIRLINE;
            style.tab_bar.corner_radius = egui::CornerRadius::ZERO;
            let tab = &mut style.tab;
            tab.tab_body.inner_margin = egui::Margin::ZERO;
            tab.tab_body.bg_fill = theme::CANVAS;
            tab.tab_body.stroke = egui::Stroke::NONE;
            tab.tab_body.corner_radius = egui::CornerRadius::ZERO;
            tab.hline_below_active_tab_name = false;
            // The front tab shares the canvas with its pane; the rest stay on the strip.
            for (state, fill, text) in [
                (&mut tab.active, theme::CANVAS, theme::TEXT_STRONG),
                (&mut tab.focused, theme::CANVAS, theme::TEXT_STRONG),
                (
                    &mut tab.active_with_kb_focus,
                    theme::CANVAS,
                    theme::ELECTRIC,
                ),
                (
                    &mut tab.focused_with_kb_focus,
                    theme::CANVAS,
                    theme::ELECTRIC,
                ),
                (&mut tab.inactive, theme::CHROME, theme::TEXT_DIM),
                (
                    &mut tab.inactive_with_kb_focus,
                    theme::CHROME,
                    theme::ELECTRIC,
                ),
                (&mut tab.hovered, theme::SURFACE, theme::TEXT),
            ] {
                state.bg_fill = fill;
                state.text_color = text;
                state.outline_color = egui::Color32::TRANSPARENT;
                state.corner_radius = egui::CornerRadius::ZERO;
            }
            style.separator.color_idle = theme::HAIRLINE;
            style.separator.color_hovered = theme::ELECTRIC;
            style.separator.color_dragged = theme::ELECTRIC;
            DockArea::new(&mut dock)
                .id(egui::Id::new(("debug_workspace", index)))
                .style(style)
                .show_close_buttons(false)
                .show_leaf_collapse_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_secondary_button_hint(false)
                .show_inside(ui, &mut Viewer { app: self, fronts });
            self.debug_workspace.docks[index] = dock;
        }
        self.route_memory_request(ui.ctx());
        if self.debug_workspace.pending.is_some() {
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn route_memory_request(&mut self, ctx: &egui::Context) {
        if let Some((from, to)) = self.memory_view.jumped.take() {
            self.debug_workspace
                .trail
                .visit(Place::Memory(from), Place::Memory(to));
        }
        if std::mem::take(&mut self.memory_view.reveal_memory) {
            self.debug_workspace.pending = Some(Command::Reveal(Pane::Memory));
            ctx.request_repaint();
        }
    }

    fn debug_pane(&mut self, ui: &mut egui::Ui, pane: Pane) {
        ui.push_id(pane, |ui| match pane {
            Pane::Terminal => self.terminal_panel(ui, ui.input(|i| i.time)),
            Pane::Source => self.show_code_follow(ui),
            Pane::Disassembly => self.show_disasm(ui),
            Pane::Memory => {
                if let Some((pid, root)) = self.memory_view.process {
                    let running = self.live.as_ref().is_some_and(|live| {
                        live.state == full_stack::session::MachineState::Running
                    });
                    if !running {
                        self.refresh_inspect_cache(ui.input(|i| i.time));
                    }
                    if running || !self.process_root_valid(pid, root) {
                        let message = if running {
                            format!("Pause to inspect PID {pid} memory.")
                        } else {
                            format!("PID {pid} address space is no longer available.")
                        };
                        ui.label(message);
                        if ui.button("Return to CPU memory").clicked() {
                            self.memory_view = Default::default();
                        }
                        return;
                    }
                }
                if self.memory_view.follow.is_some() {
                    ui.add_space(metrics::PANEL_HEADER_PAD_Y);
                    ui.horizontal(|ui| {
                        ui.set_height(metrics::SEGMENT_HEIGHT);
                        ui.add_space(metrics::PANEL_INSET_X);
                        self.memory_view.follow_control(ui);
                    });
                }
                self.show_memory(ui);
            }
            Pane::Stack => self.show_stack(ui),
            Pane::Breakpoints => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.machine_dock(ui));
            }
            Pane::Timeline => self.timeline_pane(ui),
            Pane::Inspector(pane) => {
                ui.add_space(metrics::SECTION_GAP);
                self.inspector_content(ui, pane);
            }
        });
    }
}

struct Viewer<'a> {
    app: &'a mut FullStackApp,
    // The pane in front of each strip, and whether that strip has the focus.
    fronts: Vec<(Pane, bool)>,
}

impl TabViewer for Viewer<'_> {
    type Tab = Pane;

    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        egui::RichText::new(tab.label())
            .font(theme::ui_font())
            .into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Pane) {
        self.app.debug_pane(ui, *tab);
    }

    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tab.label()));
        self.app.debug_workspace.strip_right = response.rect.right();
        if let Some((_, focused)) = self.fronts.iter().find(|(pane, _)| pane == tab) {
            let color = if *focused {
                theme::ELECTRIC
            } else {
                theme::TEXT_FAINT
            };
            let painter = response.ctx.layer_painter(response.layer_id);
            chrome::front_tab(&painter, response.rect, color);
        }
        if response.double_clicked() {
            self.app.debug_workspace.pending = Some(Command::Maximize(*tab));
        }
    }

    fn allowed_in_windows(&self, _: &mut Pane) -> bool {
        false
    }

    fn scroll_bars(&self, _: &Pane) -> [bool; 2] {
        [false; 2]
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Pane, _: NodePath) {
        self.app.debug_workspace.pane_menu(ui, *tab, &[]);
    }
}
