//! The Inspect tool window: a capability-driven runtime and artifact inspector.
//! Universal panes always render; machine/kernel panes appear only when backed.

mod build_info;
mod kernel;
mod machine;
mod overview;
mod widgets;

pub(crate) use kernel::InspectCache;
pub(crate) use machine::CacheGrid;
#[cfg(test)]
pub(crate) use machine::frame_symbol;

use super::{FullStackApp, chrome, metrics};
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, FontId, Sense, pos2, vec2};
use full_stack::compilation_pipeline::TargetMode;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Hash)]
pub(crate) enum InspectorPane {
    Overview,
    Artifacts,
    Symbols,
    CallStack,
    Cpu,
    Pipeline,
    Caches,
    Processes,
    GuestFs,
    Trace,
}

impl InspectorPane {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Artifacts => "Artifacts",
            Self::Symbols => "Symbols",
            Self::CallStack => "Call Stack",
            Self::Cpu => "CPU",
            Self::Pipeline => "Pipeline",
            Self::Caches => "Caches",
            Self::Processes => "Processes",
            Self::GuestFs => "Guest FS",
            Self::Trace => "Trace",
        }
    }
}

// Memory/disasm live on the debug surface; Problems owns diagnostics.
const PANE_GROUPS: &[(&str, &[InspectorPane])] = &[
    ("", &[InspectorPane::Overview]),
    (
        "session",
        &[
            InspectorPane::CallStack,
            InspectorPane::Cpu,
            InspectorPane::Pipeline,
            InspectorPane::Caches,
        ],
    ),
    (
        "kernel",
        &[
            InspectorPane::Processes,
            InspectorPane::GuestFs,
            InspectorPane::Trace,
        ],
    ),
    ("build", &[InspectorPane::Artifacts, InspectorPane::Symbols]),
];

pub(crate) struct InspectorState {
    pub(super) pane: InspectorPane,
    pub(super) symbol_filter: String,
    // Height cap for the pane selector; None shows the full list.
    pub(super) selector_height: Option<f32>,
    pub(super) selector_natural: f32,
    pub(super) selector_drag_start: Option<f32>,
    pub(super) cache: Option<InspectCache>,
    pub(super) fs: Option<kernel::FsCapture>,
    pub(super) pid: Option<u64>,
    pub(super) inode: Option<u64>,
    // Recomputed only while the Caches pane is visible; `get_cache_snapshots` clones every line.
    pub(super) cache_grid: Option<CacheGrid>,
}

impl Default for InspectorState {
    fn default() -> Self {
        Self {
            pane: InspectorPane::Overview,
            symbol_filter: String::new(),
            selector_height: None,
            selector_natural: f32::INFINITY,
            selector_drag_start: None,
            cache: None,
            fs: None,
            pid: None,
            inode: None,
            cache_grid: None,
        }
    }
}

impl InspectorState {
    // The selected pane and filter survive so the panel does not jump around.
    pub(super) fn clear_session(&mut self) {
        self.cache = None;
        self.fs = None;
        self.pid = None;
        self.inode = None;
        self.cache_grid = None;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Capabilities {
    // A resident VM session exists (live, or finished but retained).
    pub(super) live: bool,
    // A session or a post-mortem snapshot.
    pub(super) registers: bool,
    pub(super) build: bool,
    pub(super) kernel: bool,
    pub(super) guest_fs: bool,
}

impl Capabilities {
    fn allows(self, pane: InspectorPane) -> bool {
        match pane {
            InspectorPane::Overview => true,
            InspectorPane::Artifacts => self.build,
            InspectorPane::Symbols => self.build || self.live,
            InspectorPane::Cpu => self.registers,
            InspectorPane::CallStack | InspectorPane::Pipeline | InspectorPane::Caches => self.live,
            InspectorPane::Processes | InspectorPane::Trace => self.kernel,
            InspectorPane::GuestFs => self.guest_fs,
        }
    }
}

impl FullStackApp {
    fn inspector_capabilities(&self) -> Capabilities {
        Capabilities {
            live: self.live.is_some(),
            registers: self.live.is_some()
                || self
                    .vm_result
                    .as_ref()
                    .is_some_and(|vm| vm.registers.is_some()),
            build: self.last_build.is_some(),
            kernel: self
                .live
                .as_ref()
                .is_some_and(|live| live.os_symbols().is_some()),
            guest_fs: self
                .live
                .as_ref()
                .is_some_and(|live| live.fs_symbols().is_some()),
        }
    }

    // Fall back when the pane lost its backing state; Overview is always renderable.
    pub(super) fn ensure_inspector_pane_available(&mut self) {
        if !self.inspector_capabilities().allows(self.inspector.pane) {
            self.inspector.pane = InspectorPane::Overview;
        }
    }

    pub(super) fn inspect_panel(&mut self, ui: &mut egui::Ui) {
        chrome::panel_header(ui, "Inspect");
        self.ensure_inspector_pane_available();
        let caps = self.inspector_capabilities();
        // Height-capped so the divider below can reclaim space for content;
        // when capped, the selector scrolls instead of pushing panes down.
        let cap = self
            .inspector
            .selector_height
            .unwrap_or(f32::INFINITY)
            .max(metrics::ROW_HEIGHT);
        let output = egui::ScrollArea::vertical()
            .id_salt("inspect_selector")
            .max_height(cap)
            .auto_shrink([false, true])
            .show(ui, |ui| self.pane_selector(ui, caps));
        self.inspector.selector_natural = output.content_size.y;
        self.selector_splitter(ui);

        self.inspector_content(ui, self.inspector.pane);
        if self.memory_view.reveal_memory {
            self.focus_debugger();
            self.route_memory_request(ui.ctx());
        }
    }

    pub(super) fn inspector_content(&mut self, ui: &mut egui::Ui, pane: InspectorPane) {
        let caps = self.inspector_capabilities();
        if !caps.allows(pane) {
            self.unavailable_pane(ui, pane);
            return;
        }
        match pane {
            InspectorPane::Processes | InspectorPane::Trace => {
                self.refresh_inspect_cache(ui.input(|i| i.time));
            }
            InspectorPane::Caches => self.refresh_cache_grid(ui.input(|i| i.time)),
            _ => {}
        }
        match pane {
            InspectorPane::Overview => self.overview_pane(ui, caps),
            InspectorPane::Artifacts => self.artifacts_pane(ui),
            InspectorPane::Symbols => self.symbols_pane(ui),
            InspectorPane::CallStack => self.call_stack_pane(ui),
            InspectorPane::Cpu => self.cpu_pane(ui),
            InspectorPane::Pipeline => self.pipeline_pane(ui),
            InspectorPane::Caches => self.caches_pane(ui),
            InspectorPane::Processes => self.processes_pane(ui),
            InspectorPane::GuestFs => self.guest_fs_pane(ui),
            InspectorPane::Trace => self.trace_pane(ui),
        }
    }

    fn unavailable_pane(&mut self, ui: &mut egui::Ui, pane: InspectorPane) {
        let hint = unavailable_hint(pane);
        if !self.debugger_focused() || !self.debug_workspace.offers_lesson_layout() {
            chrome::centered_hint(ui, hint);
            return;
        }
        ui.add_space((ui.available_height() / 2.0 - metrics::ACTION_BUTTON_HEIGHT).max(0.0));
        ui.vertical_centered(|ui| {
            ui.label(theme::ui(hint, theme::TEXT_DIM));
            if chrome::text_button(ui, "Use the Lesson layout", theme::TEXT).clicked() {
                self.debug_workspace.show_lesson_layout();
            }
        });
    }

    fn pane_selector(&mut self, ui: &mut egui::Ui, caps: Capabilities) {
        for (group, panes) in PANE_GROUPS {
            let visible = panes.iter().copied().filter(|pane| caps.allows(*pane));
            let mut labeled = false;
            for pane in visible {
                if !labeled && !group.is_empty() {
                    ui.add_space(metrics::SECTION_GAP);
                    chrome::indented(ui, |ui| {
                        ui.label(theme::label(group));
                    });
                }
                labeled = true;
                if pane_row(ui, pane.label(), self.inspector.pane == pane).clicked() {
                    self.inspector.pane = pane;
                }
            }
        }
    }

    fn selector_splitter(&mut self, ui: &mut egui::Ui) {
        ui.add_space(metrics::SECTION_GAP);
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), metrics::HAIRLINE_SIZE),
            Sense::hover(),
        );
        let hit = rect.expand2(vec2(0.0, metrics::RESIZE_HIT_RADIUS));
        let resp = ui.interact(hit, ui.id().with("inspect_selector_resize"), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if resp.drag_started() {
            self.inspector.selector_drag_start = Some(
                self.inspector
                    .selector_height
                    .unwrap_or(self.inspector.selector_natural),
            );
        }
        if resp.dragged() {
            let start = self
                .inspector
                .selector_drag_start
                .unwrap_or(self.inspector.selector_natural);
            let delta = resp.total_drag_delta().unwrap_or_default().y;
            let max = self.inspector.selector_natural;
            let height = (start + delta).clamp(metrics::ROW_HEIGHT, max);
            // Dragging back to the bottom releases the cap entirely.
            self.inspector.selector_height = (height < max - 1.0).then_some(height);
            ui.ctx().request_repaint();
        }
        if resp.drag_stopped() {
            self.inspector.selector_drag_start = None;
        }
        let color = if resp.hovered() || resp.dragged() {
            theme::ELECTRIC
        } else {
            theme::HAIRLINE
        };
        ui.painter().rect_filled(rect, 0.0, color);
        ui.add_space(metrics::SECTION_GAP);
    }
}

fn unavailable_hint(pane: InspectorPane) -> &'static str {
    match pane {
        InspectorPane::Processes => "Boot the kernel to see its processes.",
        InspectorPane::Trace => "Boot the kernel to record system calls.",
        InspectorPane::GuestFs => "Boot the kernel to browse its files.",
        InspectorPane::Artifacts | InspectorPane::Symbols => "Build a configuration first.",
        _ => "Start a session with Run or Debug.",
    }
}

fn target_tag(target: TargetMode) -> &'static str {
    match target {
        TargetMode::Hosted => "hosted",
        TargetMode::Kernel => "kernel",
        TargetMode::Freestanding => "freestanding",
    }
}

fn pane_row(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
        let bar = egui::Rect::from_min_max(rect.left_top(), pos2(rect.left() + 2.0, rect.bottom()));
        painter.rect_filled(bar, 0.0, theme::ELECTRIC);
    } else if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(theme::UI_TEXT_SIZE),
        if active { theme::ELECTRIC } else { theme::TEXT },
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Capabilities = Capabilities {
        live: false,
        registers: false,
        build: false,
        kernel: false,
        guest_fs: false,
    };

    fn visible(caps: Capabilities) -> Vec<InspectorPane> {
        PANE_GROUPS
            .iter()
            .flat_map(|(_, panes)| panes.iter().copied())
            .filter(|pane| caps.allows(*pane))
            .collect()
    }

    #[test]
    fn universal_panes_survive_an_empty_workspace() {
        assert_eq!(visible(NOTHING), vec![InspectorPane::Overview]);
    }

    #[test]
    fn a_build_without_a_run_unlocks_artifacts_and_symbols() {
        let caps = Capabilities {
            build: true,
            ..NOTHING
        };
        let panes = visible(caps);
        assert!(panes.contains(&InspectorPane::Artifacts));
        assert!(panes.contains(&InspectorPane::Symbols));
        assert!(!panes.contains(&InspectorPane::Cpu));
        assert!(!panes.contains(&InspectorPane::Processes));
    }

    #[test]
    fn a_hosted_run_shows_machine_panes_but_no_kernel_probes() {
        let caps = Capabilities {
            live: true,
            registers: true,
            build: true,
            ..NOTHING
        };
        let panes = visible(caps);
        for pane in [
            InspectorPane::CallStack,
            InspectorPane::Cpu,
            InspectorPane::Pipeline,
            InspectorPane::Caches,
        ] {
            assert!(panes.contains(&pane), "{pane:?} should be visible");
        }
        for pane in [
            InspectorPane::Processes,
            InspectorPane::GuestFs,
            InspectorPane::Trace,
        ] {
            assert!(!panes.contains(&pane), "{pane:?} should be hidden");
        }
    }

    #[test]
    fn a_kernel_boot_shows_every_pane() {
        let caps = Capabilities {
            live: true,
            registers: true,
            build: true,
            kernel: true,
            guest_fs: true,
        };
        let all: Vec<InspectorPane> = PANE_GROUPS
            .iter()
            .flat_map(|(_, panes)| panes.iter().copied())
            .collect();
        assert_eq!(visible(caps), all);
    }

    #[test]
    fn a_post_mortem_snapshot_keeps_cpu_without_live_panes() {
        let caps = Capabilities {
            registers: true,
            ..NOTHING
        };
        let panes = visible(caps);
        assert!(panes.contains(&InspectorPane::Cpu));
        assert!(!panes.contains(&InspectorPane::Pipeline));
        assert!(!panes.contains(&InspectorPane::CallStack));
    }
}
