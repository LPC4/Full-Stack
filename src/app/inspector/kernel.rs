//! Kernel-only panes, driven by symbol probes into the guest: the scheduler's
//! process table, the guest filesystem tree, and the syscall trace ring.

use super::FullStackApp;
use super::widgets::{capture_due, human_size, kv_line, link_row, mono_row};
use crate::app::{LaunchMode, chrome, metrics};
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, FontId, Sense, pos2, vec2};
use full_stack::inspect::{fs_view, os_view};
use full_stack::session::MachineState;

const FS_PREVIEW_CAP: usize = 4096;

pub(crate) struct InspectCache {
    steps: u64,
    time: f64,
    processes: Vec<os_view::ProcessInfo>,
    trace: Vec<os_view::TraceEntry>,
}

pub(in crate::app) struct FsCapture {
    steps: u64,
    time: f64,
    fs_root: Option<fs_view::FsNode>,
}

impl FullStackApp {
    // Recaptures immediately while paused, throttled while running.
    pub(in crate::app) fn refresh_inspect_cache(&mut self, now: f64) {
        let Some(live) = &self.live else {
            self.inspector.cache = None;
            return;
        };
        let due = capture_due(
            self.inspector.cache.as_ref().map(|c| (c.steps, c.time)),
            live.steps,
            live.state == MachineState::Running,
            now,
        );
        if !due {
            return;
        }
        let vm = live.vm();
        self.inspector.cache = Some(InspectCache {
            steps: live.steps,
            time: now,
            processes: live
                .os_symbols()
                .map(|sym| os_view::capture(vm, sym))
                .unwrap_or_default(),
            trace: live
                .os_symbols()
                .map(|sym| os_view::capture_trace(vm, sym))
                .unwrap_or_default(),
        });
    }

    pub(in crate::app) fn process_root_valid(&self, pid: u64, root_pa: u64) -> bool {
        let (Some(cache), Some(live)) = (&self.inspector.cache, &self.live) else {
            return false;
        };
        cache.steps == live.steps
            && root_pa != 0
            && cache
                .processes
                .iter()
                .any(|p| p.pid == pid && p.page_root == root_pa && p.role != os_view::Role::Zombie)
    }

    pub(super) fn processes_pane(&mut self, ui: &mut egui::Ui) {
        let Some(cache) = &self.inspector.cache else {
            chrome::centered_hint(ui, "No capture yet.");
            return;
        };
        if let Some(pid) = self.inspector.pid
            && !cache.processes.iter().any(|p| p.pid == pid)
        {
            chrome::indented(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("PID {pid} is no longer listed."));
                    if ui.small_button("Clear").clicked() {
                        self.inspector.pid = None;
                    }
                });
            });
        }
        if cache.processes.is_empty() {
            chrome::centered_hint(ui, "No processes yet. Resume until the kernel creates one.");
            return;
        }
        let mut clicked = None;
        let mut reveal = None;
        egui::ScrollArea::vertical()
            .id_salt("proc_scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for process in &cache.processes {
                    let selected = self.inspector.pid == Some(process.pid);
                    if process_row(ui, process, selected).clicked() {
                        clicked = Some(process.pid);
                    }
                    if selected {
                        reveal = self.process_detail(ui, process);
                    }
                }
            });
        match reveal {
            Some(ProcessTarget::Pcb(pa)) => self.memory_view.reveal_physical(pa),
            Some(ProcessTarget::Stack { pid, root, sp }) => {
                self.memory_view.reveal_process(pid, root, sp);
            }
            None => {}
        }
        if let Some(pid) = clicked {
            self.inspector.pid = (self.inspector.pid != Some(pid)).then_some(pid);
        }
    }

    fn process_detail(
        &self,
        ui: &mut egui::Ui,
        process: &os_view::ProcessInfo,
    ) -> Option<ProcessTarget> {
        let mut reveal = None;
        let stack_available = process.sp != 0
            && self
                .live
                .as_ref()
                .is_some_and(|live| live.state != MachineState::Running)
            && self.process_root_valid(process.pid, process.page_root);
        chrome::indented(ui, |ui| {
            ui.add_space(metrics::SECTION_GAP);
            kv_line(ui, "parent", &process.parent.to_string());
            kv_line(ui, "PCB", &format!("{:#x}", process.pcb_pa));
            kv_line(ui, "page root", &format!("{:#x}", process.page_root));
            let sp_label = if process.sp_is_live {
                "live SP"
            } else {
                "saved SP"
            };
            kv_line(ui, sp_label, &format!("{:#x}", process.sp));
            ui.add_space(metrics::SECTION_GAP);
            let debug = self.launch_mode == LaunchMode::Debug;
            ui.add_enabled_ui(debug, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .small_button("PCB in Memory")
                        .on_hover_text("Open physical address")
                        .clicked()
                    {
                        reveal = Some(ProcessTarget::Pcb(process.pcb_pa));
                    }
                    if ui
                        .add_enabled(stack_available, egui::Button::new("SP in Memory").small())
                        .on_disabled_hover_text("Pause with a valid process stack and page root")
                        .on_hover_text("Open virtual address in this process")
                        .clicked()
                    {
                        reveal = Some(ProcessTarget::Stack {
                            pid: process.pid,
                            root: process.page_root,
                            sp: process.sp,
                        });
                    }
                });
            })
            .response
            .on_disabled_hover_text("Start with Debug to open Memory");
            if process.role == os_view::Role::Zombie {
                kv_line(ui, "exit", &process.exit_code.to_string());
            }
            if process.fb_mapped {
                kv_line(ui, "framebuffer", "mapped");
            }
            ui.add_space(metrics::SECTION_GAP);
        });
        let Some(live) = &self.live else {
            return reveal;
        };
        if !stack_available {
            return reveal;
        }
        let stack = os_view::capture_stack(live.vm(), process);
        if stack.is_empty() {
            return reveal;
        }
        chrome::indented(ui, |ui| {
            ui.label(theme::label("stack"));
        });
        for word in stack.iter().take(16) {
            let text = if word.mapped {
                format!("{:#012x}  {:016x}", word.va, word.value)
            } else {
                format!("{:#012x}  (unmapped)", word.va)
            };
            let color = if word.mapped {
                theme::TEXT_DIM
            } else {
                theme::TEXT_FAINT
            };
            if word.mapped && self.launch_mode == LaunchMode::Debug {
                if link_row(ui, &text, color)
                    .on_hover_text("Show in Memory")
                    .clicked()
                {
                    reveal = Some(ProcessTarget::Stack {
                        pid: process.pid,
                        root: process.page_root,
                        sp: word.va,
                    });
                }
            } else {
                mono_row(ui, &text, color);
            }
        }
        ui.add_space(metrics::SECTION_GAP);
        reveal
    }

    pub(super) fn guest_fs_pane(&mut self, ui: &mut egui::Ui) {
        let Some(live) = &self.live else { return };
        let now = ui.input(|i| i.time);
        if capture_due(
            self.inspector.fs.as_ref().map(|c| (c.steps, c.time)),
            live.steps,
            live.state == MachineState::Running,
            now,
        ) {
            self.inspector.fs = Some(FsCapture {
                steps: live.steps,
                time: now,
                fs_root: live
                    .fs_symbols()
                    .and_then(|sym| fs_view::capture(live.vm(), sym)),
            });
        }
        let Some(root) = self.inspector.fs.as_ref().and_then(|c| c.fs_root.as_ref()) else {
            chrome::centered_hint(ui, "Guest FS is not readable yet.");
            return;
        };
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .id_salt("guest_fs_scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                fs_node_rows(ui, root, 0, self.inspector.inode, &mut clicked);
                if let Some(inode) = self.inspector.inode {
                    self.fs_preview(ui, inode);
                }
            });
        if let Some(inode) = clicked {
            self.inspector.inode = (self.inspector.inode != Some(inode)).then_some(inode);
        }
    }

    fn fs_preview(&self, ui: &mut egui::Ui, inode: u64) {
        let Some(live) = &self.live else {
            return;
        };
        let (Some(sym), Some(root)) = (
            live.fs_symbols(),
            self.inspector.fs.as_ref().and_then(|c| c.fs_root.as_ref()),
        ) else {
            return;
        };
        let Some(node) = find_fs_node(root, inode) else {
            return;
        };
        let bytes = fs_view::file_preview(live.vm(), sym, node);
        ui.add_space(metrics::SECTION_GAP);
        chrome::hairline(ui);
        chrome::indented(ui, |ui| {
            ui.add_space(metrics::SECTION_GAP);
            ui.label(theme::mono(
                &node.name,
                metrics::LABEL_TEXT_SIZE,
                theme::TEXT_STRONG,
            ));
            let shown = &bytes[..bytes.len().min(FS_PREVIEW_CAP)];
            let text = match std::str::from_utf8(shown) {
                Ok(text) => text.to_owned(),
                Err(_) => format!("(binary, {} bytes)", node.size),
            };
            ui.label(theme::mono(
                text,
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT_DIM,
            ));
            if bytes.len() > FS_PREVIEW_CAP {
                ui.label(theme::mono(
                    format!(
                        "... {} more",
                        crate::app::diagnostics::tally(
                            (bytes.len() - FS_PREVIEW_CAP) as u64,
                            "byte"
                        )
                    ),
                    metrics::STATUS_TEXT_SIZE,
                    theme::TEXT_FAINT,
                ));
            }
        });
    }

    pub(super) fn trace_pane(&mut self, ui: &mut egui::Ui) {
        let Some(cache) = &self.inspector.cache else {
            chrome::centered_hint(ui, "No capture yet.");
            return;
        };
        if let Some(pid) = self.inspector.pid {
            let count = cache.trace.iter().filter(|entry| entry.pid == pid).count();
            chrome::indented(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("PID {pid} | {count} calls"));
                    if ui.small_button("All processes").clicked() {
                        self.inspector.pid = None;
                    }
                });
            });
        }
        if cache.trace.is_empty() {
            chrome::centered_hint(ui, "No system calls yet. Resume to record them.");
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("trace_scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let selected = self.inspector.pid;
                for entry in &cache.trace {
                    if selected.is_none_or(|pid| pid == entry.pid) && trace_row(ui, entry).clicked()
                    {
                        self.inspector.pid = Some(entry.pid);
                    }
                }
            });
    }
}

enum ProcessTarget {
    Pcb(u64),
    Stack { pid: u64, root: u64, sp: u64 },
}

fn process_row(
    ui: &mut egui::Ui,
    process: &os_view::ProcessInfo,
    selected: bool,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    if selected {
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
        format!("pid {}", process.pid),
        FontId::monospace(metrics::LABEL_TEXT_SIZE),
        if selected {
            theme::ELECTRIC
        } else {
            theme::TEXT
        },
    );
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            selected,
            format!("PID {}", process.pid),
        )
    });
    let (role, color) = role_style(process.role);
    painter.text(
        pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
        Align2::RIGHT_CENTER,
        role,
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        color,
    );
    resp
}

fn role_style(role: os_view::Role) -> (&'static str, egui::Color32) {
    match role {
        os_view::Role::Running => ("running", theme::ELECTRIC),
        os_view::Role::Ready => ("ready", theme::TEXT_DIM),
        os_view::Role::Waiting => ("waiting", theme::WARNING),
        os_view::Role::Zombie => ("zombie", theme::TEXT_FAINT),
    }
}

fn fs_node_rows(
    ui: &mut egui::Ui,
    node: &fs_view::FsNode,
    depth: usize,
    selected: Option<u64>,
    clicked: &mut Option<u64>,
) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    let is_selected = !node.is_dir && selected == Some(node.inode);
    if is_selected {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
    } else if resp.hovered() && !node.is_dir {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let indent = metrics::PANEL_INSET_X + depth as f32 * metrics::TREE_INDENT;
    let (label, color) = if node.is_dir {
        (
            format!("{}/", node.name.trim_end_matches('/')),
            theme::TEXT_DIM,
        )
    } else {
        (
            node.name.clone(),
            if is_selected {
                theme::ELECTRIC
            } else {
                theme::TEXT
            },
        )
    };
    painter.text(
        pos2(rect.left() + indent, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::monospace(metrics::LABEL_TEXT_SIZE),
        color,
    );
    if !node.is_dir {
        let mut trailer = human_size(node.size);
        if node.open_fds > 0 {
            trailer = format!("{} fd:{}", trailer, node.open_fds);
        }
        painter.text(
            pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
            Align2::RIGHT_CENTER,
            trailer,
            FontId::monospace(metrics::STATUS_TEXT_SIZE),
            theme::TEXT_FAINT,
        );
        if resp.clicked() {
            *clicked = Some(node.inode);
        }
    }
    for child in &node.children {
        fs_node_rows(ui, child, depth + 1, selected, clicked);
    }
}

fn find_fs_node(node: &fs_view::FsNode, inode: u64) -> Option<&fs_view::FsNode> {
    if node.inode == inode && !node.is_dir {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_fs_node(child, inode))
}

fn trace_row(ui: &mut egui::Ui, entry: &os_view::TraceEntry) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("Trace {} PID {}", entry.seq, entry.pid),
        )
    });
    if resp.hovered() || resp.has_focus() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
    }
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{} p{} {}", entry.seq, entry.pid, syscall_name(entry.num)),
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        theme::TEXT,
    );
    painter.text(
        pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{:x} -> {:x}", entry.a0, entry.ret),
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        theme::TEXT_FAINT,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "seq {}  pid {}  {} ({})\n\
         a0  {:#x}\na1  {:#x}\na2  {:#x}\na3  {:#x}\na4  {:#x}\na5  {:#x}\n\
         ret {:#x}",
            entry.seq,
            entry.pid,
            syscall_name(entry.num),
            entry.num,
            entry.a0,
            entry.a1,
            entry.a2,
            entry.a3,
            entry.a4,
            entry.a5,
            entry.ret
        ))
}

// Mirrors kernel/syscall/syscalls.hll; unknown numbers print raw.
fn syscall_name(num: u64) -> String {
    let name = match num {
        2 => "yield",
        46 => "ftruncate",
        56 => "open",
        57 => "close",
        62 => "lseek",
        63 => "read",
        64 => "write",
        82 => "rename",
        83 => "mkdir",
        93 => "exit",
        100 => "readchar",
        101 => "readdir",
        102 => "stat",
        103 => "exec",
        104 => "pidalive",
        105 => "unlink",
        106 => "rmdir",
        107 => "mapfb",
        108 => "pollkey",
        110 => "exec_redir",
        129 => "kill",
        214 => "brk",
        220 => "fork",
        260 => "wait",
        261 => "waitpid",
        _ => return format!("sys{num}"),
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable as _};
    use full_stack::workspace::{IdeWorkspace, MemoryFs};

    #[test]
    #[ignore = "boots the kernel and shell"]
    fn kernel_process_opens_physical_pcb_and_user_stack() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1366.0, 768.0))
            .build_eframe(|cc| {
                theme::apply(&cc.egui_ctx);
                let mut app = FullStackApp::with_workspace(
                    IdeWorkspace::sample().expect("sample"),
                    Default::default(),
                );
                app.select_config(0);
                app.debug_selected_config(1.0);
                let live = app.live.as_mut().expect("kernel");
                live.resume();
                for _ in 0..100 {
                    live.drive(1_000_000, std::time::Duration::from_secs(5));
                    if !os_view::capture_trace(live.vm(), live.os_symbols().expect("scheduler"))
                        .is_empty()
                    {
                        break;
                    }
                }
                live.pause();
                app
            });
        harness.get_by_label_contains("Layout").click();
        harness.run_steps(3);
        harness.get_by_label("Kernel").click();
        harness.run_steps(3);
        harness.get_by_label("PID 1").click();
        harness.run_steps(3);
        let app = harness.state();
        let cache = app.inspector.cache.as_ref().expect("process snapshot");
        let p = cache.processes.iter().find(|p| p.pid == 1).expect("shell");
        let (root, sp, pcb) = (p.page_root, p.sp, p.pcb_pa);
        assert!(cache.trace.iter().any(|e| e.pid == 1));
        let live = app.live.as_ref().expect("session");
        let pc = live.registers().pc;
        assert!(live.translate_sv39(root, sp).is_some());
        harness.get_by_label("PCB in Memory").click();
        harness.run_steps(3);
        assert_eq!(harness.state().memory_view.addr_text, format!("{pcb:x}"));
        harness.get_by_label("SP in Memory").click();
        harness.run_steps(3);
        let app = harness.state();
        assert_eq!(app.memory_view.process, Some((1, root)));
        assert_eq!(app.memory_view.addr_text, format!("{sp:x}"));
        assert_eq!(app.live.as_ref().expect("session").registers().pc, pc);
    }

    #[test]
    fn trace_selection_filters_calls_and_can_clear_an_exited_pid() {
        let workspace = IdeWorkspace::new(Box::new(MemoryFs::new())).expect("workspace");
        let mut app = FullStackApp::with_workspace(workspace, Default::default());
        let call = |seq, pid| os_view::TraceEntry {
            seq,
            pid,
            num: 1,
            a0: 0,
            a1: 0,
            a2: 0,
            a3: 0,
            a4: 0,
            a5: 0,
            ret: 0,
        };
        app.inspector.cache = Some(InspectCache {
            steps: 1,
            time: 0.0,
            processes: vec![],
            trace: vec![call(1, 7), call(2, 8)],
        });
        let mut harness = Harness::new_ui_state(
            |ui, app: &mut FullStackApp| {
                ui.columns(2, |panes| {
                    app.trace_pane(&mut panes[0]);
                    app.processes_pane(&mut panes[1]);
                });
            },
            app,
        );
        harness.get_by_label("Trace 1 PID 7").click();
        harness.run();
        assert_eq!(harness.state().inspector.pid, Some(7));
        assert!(harness.query_by_label("Trace 2 PID 8").is_none());
        harness.get_by_label("Clear").click();
        harness.run();
        assert_eq!(harness.state().inspector.pid, None);
        harness.get_by_label("Trace 2 PID 8");
    }
}
