//! VM-backed panes: the call stack, the register file, the pipeline feed, and
//! the cache grid. Memory and disassembly live on the debugger surface.

use super::FullStackApp;
use super::widgets::{
    cache_bytes, capture_due, code_row, percent, rate_str, section_label, stat_row,
};
use crate::app::{LaunchMode, chrome, debug_view::disasm_text, metrics};
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, FontId, Sense, pos2, vec2};
use full_stack::session::{MachineState, RegisterSnapshot};
use virtual_machine::cpu::decoder;
use virtual_machine::cpu::pipeline::StageEntry;
use virtual_machine::memory::cache::CacheSnapshot;

const STAGE_NAMES: [&str; 5] = ["IF", "ID", "EX", "MEM", "WB"];

// L1 keeps its full per-line grid (small); L2/L3 keep aggregate counts only.
pub(crate) struct CacheGrid {
    steps: u64,
    time: f64,
    levels: [CacheLevelGrid; 3],
}

struct CacheLevelGrid {
    name: &'static str,
    size: usize,
    block: usize,
    assoc: usize,
    sets: usize,
    valid: usize,
    dirty: usize,
    total: usize,
    read_hits: u64,
    read_misses: u64,
    write_hits: u64,
    write_misses: u64,
    grid: Option<Vec<LineCell>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineCell {
    Empty,
    Clean,
    Dirty,
}

impl CacheLevelGrid {
    fn from_snapshot(name: &'static str, snap: &CacheSnapshot, with_grid: bool) -> Self {
        let mut valid = 0;
        let mut dirty = 0;
        let mut total = 0;
        let mut grid = with_grid.then(Vec::new);
        for set in &snap.sets {
            for line in set {
                total += 1;
                let cell = if !line.valid {
                    LineCell::Empty
                } else if line.dirty {
                    valid += 1;
                    dirty += 1;
                    LineCell::Dirty
                } else {
                    valid += 1;
                    LineCell::Clean
                };
                if let Some(cells) = grid.as_mut() {
                    cells.push(cell);
                }
            }
        }
        Self {
            name,
            size: snap.params.size,
            block: snap.params.block_size,
            assoc: snap.params.associativity,
            sets: snap.sets.len(),
            valid,
            dirty,
            total,
            read_hits: snap.stats.read_hits,
            read_misses: snap.stats.read_misses,
            write_hits: snap.stats.write_hits,
            write_misses: snap.stats.write_misses,
            grid,
        }
    }

    fn accesses(&self) -> u64 {
        self.read_hits + self.read_misses + self.write_hits + self.write_misses
    }

    fn hits(&self) -> u64 {
        self.read_hits + self.write_hits
    }
}

impl FullStackApp {
    pub(super) fn cpu_pane(&mut self, ui: &mut egui::Ui) {
        let (regs, prev) = match &self.live {
            Some(live) => (Some(live.registers()), live.prev_step_registers().cloned()),
            None => (
                self.vm_result.as_ref().and_then(|vm| vm.registers.clone()),
                None,
            ),
        };
        let Some(regs) = regs else {
            chrome::indented(ui, |ui| {
                ui.label(theme::ui(
                    "No run yet.\nPress Run to capture CPU state.",
                    theme::TEXT_FAINT,
                ));
            });
            return;
        };

        let at = self.live.as_ref().and_then(|live| {
            live.symbol_near(regs.pc).map(|(name, offset)| {
                if offset == 0 {
                    name.to_owned()
                } else {
                    format!("{name}+{offset:#x}")
                }
            })
        });
        let linked = self.debugger_focused();
        let inspect_pc = linked
            && self
                .live
                .as_ref()
                .is_some_and(|live| live.state == MachineState::Paused);
        if linked {
            for row in [Self::step_changes, Self::next_instruction] {
                ui.horizontal(|ui| {
                    ui.set_height(metrics::SEGMENT_HEIGHT);
                    ui.add_space(metrics::PANEL_INSET_X);
                    row(self, ui, &regs, prev.as_ref());
                });
            }
        }
        let fixed = 2.0 * metrics::SECTION_GAP + metrics::HAIRLINE_SIZE;
        let rows = ((ui.available_height() - fixed) / metrics::ROW_HEIGHT).floor();
        egui::ScrollArea::vertical()
            .id_salt("inspect_scroll")
            .max_height(fixed + rows.max(1.0) * metrics::ROW_HEIGHT)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let pc_changed = prev.as_ref().is_some_and(|p| p.pc != regs.pc);
                if register_row(
                    ui,
                    "pc",
                    regs.pc,
                    true,
                    pc_changed,
                    inspect_pc.then_some(false),
                ) {
                    self.inspect_instruction(regs.pc);
                }
                if let Some(at) = &at {
                    code_row(ui, "at", at);
                }
                ui.add_space(metrics::SECTION_GAP);
                chrome::hairline(ui);
                ui.add_space(metrics::SECTION_GAP);
                let columns = if linked && ui.available_width() >= 370.0 {
                    2
                } else {
                    1
                };
                ui.columns(columns, |cols| {
                    for (i, &value) in regs.x.iter().enumerate() {
                        let name = RegisterSnapshot::ABI_NAMES[i];
                        let changed = prev.as_ref().is_some_and(|p| p.x[i] != value);
                        let selected = linked.then_some(self.memory_view.follow == Some(i));
                        let col = i / (32 / columns);
                        if register_row(&mut cols[col], name, value, value != 0, changed, selected)
                        {
                            self.memory_view.follow_register(i, value);
                        }
                    }
                });
            });
    }

    fn step_changes(
        &mut self,
        ui: &mut egui::Ui,
        regs: &RegisterSnapshot,
        prev: Option<&RegisterSnapshot>,
    ) {
        let Some(prev) = prev else {
            let hint = "Click a register to follow it in Memory";
            ui.add(egui::Label::new(theme::ui(hint, theme::TEXT_DIM)).truncate());
            return;
        };
        let effect = self.live.as_ref().and_then(|live| live.step_effect());
        let interval = match effect.map(|effect| effect.retired) {
            Some(0) => "No instruction retired".to_owned(),
            Some(count) if count > 1 => format!("Last {count} instructions"),
            _ => "Last step".to_owned(),
        };
        ui.label(theme::label(&interval));
        let mut changes: Vec<_> = (0..regs.x.len())
            .filter(|&i| prev.x[i] != regs.x[i])
            .map(|i| {
                let name = RegisterSnapshot::ABI_NAMES[i];
                (
                    StepChange::Register(i),
                    format!("{name}  {:#x} \u{2192} {:#x}", prev.x[i], regs.x[i]),
                )
            })
            .collect();
        if let Some(store) = effect.and_then(|effect| effect.store) {
            let previous = store
                .previous
                .map_or_else(|| "device".to_owned(), |value| format!("{value:#x}"));
            changes.push((
                StepChange::Memory(store.virtual_address),
                format!(
                    "[{:#x}]  {previous} \u{2192} {:#x}",
                    store.virtual_address, store.write.value
                ),
            ));
        }
        if changes.is_empty() {
            let unchanged = theme::ui("No registers or memory changed", theme::TEXT_DIM);
            ui.add(egui::Label::new(unchanged).truncate());
        }
        let right = ui.max_rect().right() - metrics::PANEL_INSET_X;
        let char_w = ui.fonts_mut(|f| f.glyph_width(&theme::ui_font(), '0'));
        let padding = 2.0 * ui.spacing().button_padding.x;
        let more = 4.0 * char_w + ui.spacing().item_spacing.x;
        for (shown, (change, text)) in changes.iter().enumerate() {
            let rest = changes.len() - shown;
            let width = text.chars().count() as f32 * char_w + padding;
            let reserve = if rest > 1 { more } else { 0.0 };
            if shown > 0 && ui.cursor().left() + width + reserve > right {
                let hidden: Vec<_> = changes[shown..].iter().map(|(_, t)| t.as_str()).collect();
                ui.label(theme::ui(format!("+{rest}"), theme::TEXT_DIM))
                    .on_hover_text(hidden.join("\n"));
                break;
            }
            let button = egui::Button::new(theme::ui(text, theme::ELECTRIC)).truncate();
            let room = (right - reserve - ui.cursor().left()).max(0.0);
            let response = ui.scope(|ui| {
                ui.set_max_width(room);
                ui.add(button)
            });
            if response.inner.clicked() {
                match *change {
                    StepChange::Register(i) => self.memory_view.follow_register(i, regs.x[i]),
                    StepChange::Memory(address) => self.memory_view.reveal_virtual(address),
                }
            }
        }
    }

    // A preview from the current registers: the instruction has not run yet.
    fn next_instruction(
        &mut self,
        ui: &mut egui::Ui,
        regs: &RegisterSnapshot,
        _prev: Option<&RegisterSnapshot>,
    ) {
        let Some(live) = self
            .live
            .as_ref()
            .filter(|live| live.state == MachineState::Paused)
        else {
            ui.label(theme::label("Pause to see the next instruction"));
            return;
        };
        ui.label(theme::label("Next"));
        let word = live.read_virtual(regs.pc, 4);
        let word = u32::from_le_bytes(word.try_into().unwrap_or_default());
        let text = decoder::decode(word).map_or_else(
            |_| format!(".word {word:#010x}"),
            |insn| {
                let text = disasm_text(&insn, regs.pc, None);
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            },
        );
        let text = theme::mono(text, metrics::LABEL_TEXT_SIZE, theme::TEXT);
        ui.add(egui::Label::new(text).truncate());
        let Some(access) = live.next_access() else {
            return;
        };
        let verb = if access.is_store { "writes" } else { "reads" };
        let unit = if access.size == 1 { "byte" } else { "bytes" };
        let label = format!("{verb} {} {unit} at {:#x}", access.size, access.address);
        let button = egui::Button::new(theme::ui(label, theme::TEXT)).truncate();
        if ui.add(button).on_hover_text("Show in Memory").clicked() {
            self.memory_view.reveal_virtual(access.address);
        }
    }

    // Reads the resident VM directly each frame; both accessors are cheap and alloc-free.
    pub(super) fn pipeline_pane(&self, ui: &mut egui::Ui) {
        let Some(live) = &self.live else {
            chrome::centered_hint(ui, "No machine session.");
            return;
        };
        let vm = live.vm();
        let feed = vm.pipeline_snapshot().clone();
        let stats = vm.pipeline_stats().clone();
        egui::ScrollArea::vertical()
            .id_salt("pipe_scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                section_label(ui, "stages");
                for (i, name) in STAGE_NAMES.iter().enumerate() {
                    stage_row(ui, name, feed.stages[i]);
                }
                let hazard = if feed.stalled {
                    ("Stalled: load-use", theme::WARNING)
                } else if feed.flushed {
                    ("Flushed: mispredict", theme::WARNING)
                } else {
                    ("Flowing", theme::TEXT_DIM)
                };
                chrome::indented(ui, |ui| {
                    ui.add_space(metrics::SECTION_GAP);
                    ui.label(theme::ui(hazard.0, hazard.1));
                });

                ui.add_space(metrics::SECTION_GAP);
                chrome::hairline(ui);
                ui.add_space(metrics::SECTION_GAP);
                section_label(ui, "counters");
                let cycles = stats.cycles.max(1) as f64;
                stat_row(ui, "cycles", &stats.cycles.to_string());
                stat_row(ui, "retired", &stats.insns_retired.to_string());
                stat_row(
                    ui,
                    "IPC",
                    &format!("{:.3}", stats.insns_retired as f64 / cycles),
                );
                stat_row(
                    ui,
                    "stall",
                    &percent(
                        stats.stall_cycles,
                        stats.cycles,
                        &stats.stall_cycles.to_string(),
                    ),
                );
                stat_row(
                    ui,
                    "flush",
                    &percent(
                        stats.flush_cycles,
                        stats.cycles,
                        &stats.flush_cycles.to_string(),
                    ),
                );

                ui.add_space(metrics::SECTION_GAP);
                chrome::hairline(ui);
                ui.add_space(metrics::SECTION_GAP);
                section_label(ui, "branches");
                stat_row(ui, "seen", &stats.branches_seen.to_string());
                let correct = stats
                    .branches_seen
                    .saturating_sub(stats.branches_mispredicted);
                stat_row(
                    ui,
                    "predicted",
                    &percent(correct, stats.branches_seen, &correct.to_string()),
                );
                stat_row(ui, "mispredicted", &stats.branches_mispredicted.to_string());
            });
    }

    pub(super) fn caches_pane(&self, ui: &mut egui::Ui) {
        if self.live.is_none() {
            chrome::centered_hint(ui, "No machine session.");
            return;
        }
        let Some(grid) = &self.inspector.cache_grid else {
            chrome::centered_hint(ui, "Reading cache state...");
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("cache_scroll")
            .show(ui, |ui| {
                for (i, level) in grid.levels.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(metrics::SECTION_GAP);
                        chrome::hairline(ui);
                        ui.add_space(metrics::SECTION_GAP);
                    }
                    cache_level_view(ui, level);
                }
            });
    }

    // Recomputed only while the Caches pane shows (`get_cache_snapshots` clones
    // every line); throttled while running, exact while paused.
    pub(super) fn refresh_cache_grid(&mut self, now: f64) {
        let Some(live) = &self.live else {
            self.inspector.cache_grid = None;
            return;
        };
        let due = capture_due(
            self.inspector
                .cache_grid
                .as_ref()
                .map(|g| (g.steps, g.time)),
            live.steps,
            live.state == MachineState::Running,
            now,
        );
        if !due {
            return;
        }
        let (l1, l2, l3) = live.vm().get_cache_snapshots();
        self.inspector.cache_grid = Some(CacheGrid {
            steps: live.steps,
            time: now,
            levels: [
                CacheLevelGrid::from_snapshot("L1", &l1, true),
                CacheLevelGrid::from_snapshot("L2", &l2, false),
                CacheLevelGrid::from_snapshot("L3", &l3, false),
            ],
        });
    }

    pub(super) fn call_stack_pane(&mut self, ui: &mut egui::Ui) {
        let Some(live) = &self.live else {
            chrome::centered_hint(ui, "No machine session.");
            return;
        };
        if live.state != MachineState::Paused {
            chrome::centered_hint(ui, "Pause (F6) to capture the call stack.");
            return;
        }
        let frames = live.call_stack(STACK_FRAMES_MAX);
        let linked = self.launch_mode == LaunchMode::Debug;
        let mut jump = None;
        egui::ScrollArea::vertical()
            .id_salt("call_stack_scroll")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, &pc) in frames.iter().enumerate() {
                    // Return addresses point after the call; probe the call site.
                    let probe = if i == 0 { pc } else { pc.saturating_sub(4) };
                    let symbol = live
                        .function_near(probe)
                        .map(|name| frame_symbol(name).to_owned())
                        .unwrap_or_else(|| format!("{pc:#x}"));
                    let loc = live
                        .source_for_pc(probe)
                        .map(|(file, line)| (file.to_owned(), line));
                    if frame_row(ui, i, &symbol, loc.as_ref(), linked) {
                        jump = Some((probe, loc));
                    }
                }
            });
        if let Some((probe, loc)) = jump {
            if linked {
                self.inspect_instruction(probe);
            } else if let Some((file, line)) = loc {
                self.jump_to_source(&file, line as usize);
            }
        }
    }
}

enum StepChange {
    Register(usize),
    Memory(u64),
}

const STACK_FRAMES_MAX: usize = 12;

// Block labels (`__label_N`, `__entry`) collapse to the owning function.
pub(crate) fn frame_symbol(name: &str) -> &str {
    let name = name.split("__label_").next().unwrap_or(name);
    name.strip_suffix("__entry").unwrap_or(name)
}

fn frame_row(
    ui: &mut egui::Ui,
    index: usize,
    symbol: &str,
    loc: Option<&(String, u32)>,
    linked: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), metrics::ROW_HEIGHT),
        egui::Sense::click(),
    );
    let painter = ui.painter_at(rect);
    let clickable = linked || loc.is_some();
    if resp.hovered() && clickable {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let font = egui::FontId::monospace(metrics::STATUS_TEXT_SIZE);
    let color = if index == 0 {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        symbol,
        font.clone(),
        color,
    );
    if let Some((file, line)) = loc {
        let name = file.rsplit('/').next().unwrap_or(file);
        painter.text(
            pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
            Align2::RIGHT_CENTER,
            format!("{name}:{line}"),
            font,
            theme::TEXT_FAINT,
        );
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            clickable,
            format!("frame {index} {symbol}"),
        )
    });
    resp.clicked() && clickable
}

// A click copies bare hex, pasteable into the memory view's address field.
fn register_row(
    ui: &mut egui::Ui,
    name: &str,
    value: u64,
    live: bool,
    changed: bool,
    selected: Option<bool>,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if changed {
        let bar = egui::Rect::from_min_max(rect.left_top(), pos2(rect.left() + 2.0, rect.bottom()));
        painter.rect_filled(bar, 0.0, theme::ELECTRIC);
    }
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        FontId::monospace(metrics::LABEL_TEXT_SIZE),
        theme::TEXT_DIM,
    );
    let linked = selected.is_some();
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Register {name}"))
    });
    let copied_id = ui.id().with(("reg_copied", name));
    let now = ui.input(|i| i.time);
    if resp.secondary_clicked() || (!linked && resp.clicked()) {
        ui.ctx().copy_text(format!("{value:x}"));
        ui.data_mut(|d| d.insert_temp(copied_id, now));
    }
    let copied = ui
        .data(|d| d.get_temp::<f64>(copied_id))
        .is_some_and(|at| now - at < 1.0);
    if copied {
        // The value slot reads "copied" for a beat, then the hex returns.
        ui.ctx().request_repaint();
        painter.text(
            pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
            Align2::RIGHT_CENTER,
            "copied",
            FontId::monospace(metrics::LABEL_TEXT_SIZE),
            theme::ELECTRIC,
        );
    } else {
        let value_color = if selected == Some(true) {
            theme::ELECTRIC
        } else if changed {
            theme::TEXT_STRONG
        } else if live {
            theme::TEXT
        } else {
            theme::TEXT_FAINT
        };
        let galley = painter.layout_job(theme::padded_hex(
            value,
            metrics::LABEL_TEXT_SIZE,
            value_color,
        ));
        painter.galley(
            pos2(
                rect.right() - metrics::PANEL_INSET_X - galley.size().x,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            value_color,
        );
    }
    let clicked = linked && resp.clicked();
    resp.on_hover_text(if linked && name == "pc" {
        "Inspect instruction · Right-click to copy hex"
    } else if linked {
        "Follow in memory · Right-click to copy hex"
    } else {
        "Click to copy hex"
    });
    clicked
}

fn stage_row(ui: &mut egui::Ui, name: &str, entry: StageEntry) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    let (text, color) = match entry {
        Some((pc, mnemonic)) => (format!("{pc:#010x}  {mnemonic}"), theme::TEXT),
        None => ("bubble".to_owned(), theme::TEXT_FAINT),
    };
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        FontId::monospace(metrics::LABEL_TEXT_SIZE),
        theme::TEXT_DIM,
    );
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        color,
    );
}

fn cache_level_view(ui: &mut egui::Ui, level: &CacheLevelGrid) {
    chrome::indented(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(theme::mono(
                level.name,
                metrics::LABEL_TEXT_SIZE,
                theme::TEXT_STRONG,
            ));
            ui.label(theme::mono(
                format!(
                    "{} - {}B x {}-way - {} sets",
                    cache_bytes(level.size),
                    level.block,
                    level.assoc,
                    level.sets
                ),
                metrics::STATUS_TEXT_SIZE,
                theme::TEXT_FAINT,
            ));
        });
    });
    ui.add_space(metrics::SECTION_GAP);
    let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
    let accesses = level.accesses();
    stat_row(ui, "hit rate", &rate_str(level.hits(), accesses));
    stat_row(ui, "accesses", &accesses.to_string());
    stat_row(
        ui,
        "reads hit / miss",
        &format!("{} / {}", level.read_hits, level.read_misses),
    );
    stat_row(
        ui,
        "writes hit / miss",
        &format!("{} / {}", level.write_hits, level.write_misses),
    );
    stat_row(
        ui,
        "valid",
        &format!("{}/{}  ({} dirty)", level.valid, level.total, level.dirty),
    );
    ui.spacing_mut().item_spacing.y = spacing;
    occupancy_bar(ui, level);
    if let Some(cells) = &level.grid {
        line_grid(ui, cells);
    }
}

fn occupancy_bar(ui: &mut egui::Ui, level: &CacheLevelGrid) {
    const BAR_H: f32 = 8.0;
    let width = ui.available_width();
    let (rect, _) =
        ui.allocate_exact_size(vec2(width, BAR_H + metrics::SECTION_GAP), Sense::hover());
    let painter = ui.painter_at(rect);
    let track = egui::Rect::from_min_size(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.top()),
        vec2(width - 2.0 * metrics::PANEL_INSET_X, BAR_H),
    );
    painter.rect_filled(track, 0.0, theme::HAIRLINE_SOFT);
    if level.total == 0 {
        return;
    }
    let clean = level.valid.saturating_sub(level.dirty) as f32 / level.total as f32;
    let dirty = level.dirty as f32 / level.total as f32;
    let clean_w = track.width() * clean;
    let dirty_w = track.width() * dirty;
    painter.rect_filled(
        egui::Rect::from_min_size(track.min, vec2(clean_w, BAR_H)),
        0.0,
        theme::ELECTRIC,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(
            pos2(track.left() + clean_w, track.top()),
            vec2(dirty_w, BAR_H),
        ),
        0.0,
        theme::WARNING,
    );
}

fn line_grid(ui: &mut egui::Ui, cells: &[LineCell]) {
    const CELL: f32 = 9.0;
    const GAP: f32 = 2.0;
    let width = ui.available_width();
    let usable = (width - 2.0 * metrics::PANEL_INSET_X).max(CELL);
    let per_row = ((usable + GAP) / (CELL + GAP)).floor().max(1.0) as usize;
    let rows = cells.len().div_ceil(per_row);
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, rows as f32 * (CELL + GAP) + metrics::SECTION_GAP),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    for (i, cell) in cells.iter().enumerate() {
        let col = i % per_row;
        let row = i / per_row;
        let x = rect.left() + metrics::PANEL_INSET_X + col as f32 * (CELL + GAP);
        let y = rect.top() + row as f32 * (CELL + GAP);
        let color = match cell {
            LineCell::Empty => theme::HAIRLINE_SOFT,
            LineCell::Clean => theme::ELECTRIC,
            LineCell::Dirty => theme::WARNING,
        };
        painter.rect_filled(
            egui::Rect::from_min_size(pos2(x, y), vec2(CELL, CELL)),
            0.0,
            color,
        );
    }
}
