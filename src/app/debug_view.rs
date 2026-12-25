//! Instruction-level debugger views: a disassembly window
//! around the live pc and a hex memory view with a VA/PA toggle.

use super::{FullStackApp, chrome, debug_workspace::MemoryPlace, inspector::frame_symbol, metrics};
use crate::ui::theme;
use eframe::egui;
use egui::{Align2, FontId, Sense, pos2, vec2};
use full_stack::session::{LiveMachine, MachineState};
use full_stack::workspace::VPath;
use virtual_machine::cpu::decoder::{self, DecodedInsn};

const DISASM_BACK: u64 = 24;
const DISASM_AHEAD: u64 = 40;
const MEM_ROW_BYTES: usize = 16;
const MEM_ROWS: usize = 32;
const MEM_WINDOW: u64 = (MEM_ROW_BYTES * MEM_ROWS) as u64;
const DISASM_GUTTER: f32 = 24.0;

pub(crate) struct MemoryViewState {
    pub(super) addr_text: String,
    addr: u64,
    physical: bool,
    pub(super) process: Option<(u64, u64)>,
    anchor: u64,
    pub(super) reveal_memory: bool,
    pub(super) follow: Option<usize>,
    reveal: bool,
    // The stack pointer the Stack pane last scrolled to.
    stack_sp: Option<u64>,
    // The last jump, for the debugger's back and forward trail.
    pub(super) jumped: Option<(MemoryPlace, MemoryPlace)>,
}

impl Default for MemoryViewState {
    fn default() -> Self {
        let addr = virtual_machine::bus::RAM_BASE;
        Self {
            addr_text: format!("{addr:x}"),
            addr,
            physical: false,
            process: None,
            anchor: addr,
            reveal_memory: false,
            follow: None,
            reveal: true,
            stack_sp: None,
            jumped: None,
        }
    }
}

enum DisasmAction {
    Toggle(u64),
    RunTo(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum InstructionMark {
    Pc,
    Inspected,
    None,
}

// Shared character-grid metrics so all debug rows column-align exactly.
struct Grid {
    font: FontId,
    char_w: f32,
}

impl Grid {
    fn new(ui: &egui::Ui) -> Self {
        let font = FontId::monospace(metrics::LABEL_TEXT_SIZE);
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        Self { font, char_w }
    }

    fn x(&self, left: f32, col: usize) -> f32 {
        left + col as f32 * self.char_w
    }
}

fn format_addr(addr: u64) -> String {
    if u32::try_from(addr).is_ok() {
        format!("{addr:08x}")
    } else {
        format!("{addr:012x}")
    }
}

impl FullStackApp {
    pub(super) fn show_disasm(&mut self, ui: &mut egui::Ui) {
        let Some(live) = self.live.as_ref() else {
            chrome::centered_hint(ui, "No machine session. Press Run to start one.");
            return;
        };
        let regs = live.registers();
        let pc = regs.pc;
        let target_pc = self.inspected_instruction().unwrap_or(pc);
        let count = (DISASM_BACK + DISASM_AHEAD) as usize;
        let start = target_pc
            .saturating_sub(DISASM_BACK * 4)
            .min(u64::MAX - (count as u64 * 4 - 1))
            & !3;
        let bytes = live.read_virtual(start, count * 4);
        // Resolve source markers up front: the render loop can then show real
        // source text without overlapping the live borrow with a workspace read.
        let markers = self.disasm_source_markers(start, count);
        let reveal = (target_pc, self.debug_workspace.reveals());
        let Some(live) = &mut self.live else { return };
        if let Some((name, offset)) = live.symbol_near(target_pc) {
            let tag = if offset == 0 {
                name.to_owned()
            } else {
                format!("{name}+{offset:#x}")
            };
            self.debug_workspace.strip_caption(ui, &tag);
        }

        let grid = Grid::new(ui);
        let mut action = None;
        // Keep the pc row in view whenever the machine moved since last frame.
        let follow_id = ui.make_persistent_id("disasm_follow_pc");
        let follow = ui.data(|d| d.get_temp::<(u64, u64)>(follow_id)) != Some(reveal);
        egui::ScrollArea::vertical()
            .id_salt("disasm_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in 0..count {
                    let addr = start + i as u64 * 4;
                    let word =
                        u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0u8; 4]));
                    if let Some(name) = live.symbol_at(addr) {
                        symbol_label_row(ui, name, i > 0);
                    }
                    if let Some((file, line, text)) = &markers[i] {
                        source_loc_row(ui, file, *line, text.as_deref());
                    }
                    let has_bp = live.breakpoints.contains(&addr);
                    let target = jump_target(addr, word, &regs.x);
                    let target_label = target
                        .map(|target| format_target_operand(target, live.symbol_near(target)));
                    let (rect, row_action) = disasm_row(
                        ui,
                        &grid,
                        addr,
                        word,
                        target_label.as_deref(),
                        if addr == pc {
                            InstructionMark::Pc
                        } else if addr == target_pc {
                            InstructionMark::Inspected
                        } else {
                            InstructionMark::None
                        },
                        has_bp,
                    );
                    if row_action.is_some() {
                        action = row_action;
                    }
                    if addr == target_pc && follow {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                    }
                }
            });
        ui.data_mut(|d| d.insert_temp(follow_id, reveal));

        let mut persist_breakpoints = false;
        match action {
            Some(DisasmAction::Toggle(addr)) => {
                if !live.breakpoints.remove(&addr) {
                    live.breakpoints.insert(addr);
                }
                persist_breakpoints = true;
            }
            Some(DisasmAction::RunTo(addr)) => live.run_to(addr),
            None => {}
        }
        if persist_breakpoints {
            self.persist_live_breakpoints();
        }
    }

    fn disasm_source_markers(
        &self,
        start: u64,
        count: usize,
    ) -> Vec<Option<(String, u32, Option<String>)>> {
        let mut locs: Vec<Option<(String, u32)>> = Vec::with_capacity(count);
        if let Some(live) = self.live.as_ref() {
            let mut last: Option<(String, u32)> = None;
            for i in 0..count {
                let addr = start + i as u64 * 4;
                let loc = live
                    .source_for_pc(addr)
                    .map(|(file, line)| (file.to_owned(), line));
                if loc.is_some() && loc != last {
                    locs.push(loc.clone());
                    last = loc;
                } else {
                    locs.push(None);
                }
            }
        } else {
            locs.resize(count, None);
        }
        // Resolve text after the live borrow ends so the workspace read is free.
        locs.into_iter()
            .map(|loc| {
                loc.map(|(file, line)| {
                    let text = self.source_line_text(&file, line);
                    (file, line, text)
                })
            })
            .collect()
    }

    // Prefers the open (possibly unsaved) buffer over the on-disk copy.
    fn source_line_text(&self, file: &str, line: u32) -> Option<String> {
        let path = VPath::parse(file).ok()?;
        let text = match self.workspace.document(&path) {
            Some(doc) if doc.is_binary() => return None,
            Some(doc) => doc.text().to_owned(),
            None => String::from_utf8(self.workspace.fs().read_file(&path).ok()?).ok()?,
        };
        let idx = (line as usize).checked_sub(1)?;
        Some(text.lines().nth(idx)?.trim().to_owned())
    }

    pub(super) fn show_memory(&mut self, ui: &mut egui::Ui) {
        let Some(live) = &mut self.live else {
            chrome::centered_hint(ui, "No machine session. Press Run to start one.");
            return;
        };
        let regs = live.registers();
        if let Some(index) = self.memory_view.follow
            && self.memory_view.addr != regs.x[index]
        {
            self.memory_view.anchor = regs.x[index];
            self.memory_view.addr = regs.x[index];
            self.memory_view.addr_text = format!("{:x}", regs.x[index]);
            self.memory_view.reveal = true;
        }
        ui.add_space(metrics::PANEL_HEADER_PAD_Y);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = metrics::SEGMENT_HEIGHT;
            ui.set_row_height(metrics::SEGMENT_HEIGHT);
            ui.add_space(metrics::PANEL_INSET_X);
            ui.label(theme::ui("Address", theme::TEXT_DIM));
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.memory_view.addr_text)
                    .margin(metrics::FIELD_MARGIN)
                    .id_salt("memory_addr")
                    .font(egui::TextStyle::Monospace)
                    .text_color(theme::TEXT)
                    .desired_width(110.0),
            );
            if edit.changed() {
                self.memory_view.follow = None;
                if let Some(addr) = parse_address(&self.memory_view.addr_text) {
                    self.memory_view.anchor = addr;
                    self.memory_view.addr = addr;
                    self.memory_view.reveal = true;
                }
            }
            let space = ui.scope(|ui| {
                chrome::segmented(ui, &["VA", "PA"], usize::from(self.memory_view.physical))
            });
            space
                .response
                .on_hover_text("VA reads through the MMU, PA reads raw RAM");
            if let Some(physical) = space.inner.map(|index| index == 1) {
                self.memory_view.follow = None;
                self.memory_view.process = None;
                self.memory_view.physical = physical;
            }
            if small_toggle(ui, "pc")
                .on_hover_text("Jump to the program counter")
                .clicked()
            {
                self.memory_view.reveal_cpu(regs.pc);
            }
            if small_toggle(ui, "sp")
                .on_hover_text("Jump to the stack pointer")
                .clicked()
            {
                self.memory_view.reveal_cpu(regs.x[2]);
            }
            if small_toggle(ui, theme::icons::CARET_UP)
                .on_hover_text("Scroll up one screen")
                .clicked()
            {
                self.memory_view.page(false);
            }
            if small_toggle(ui, theme::icons::CARET_DOWN)
                .on_hover_text("Scroll down one screen")
                .clicked()
            {
                self.memory_view.page(true);
            }
            if let Some((pid, _)) = self.memory_view.process {
                ui.label(theme::ui(format!("PID {pid}"), theme::WARNING));
            }
            if parse_address(&self.memory_view.addr_text).is_none() {
                ui.label(theme::ui("Enter a hex address", theme::WARNING));
            } else if !self.memory_view.physical {
                // An identity mapping would only repeat the address beside it.
                let mapping = match self.memory_view.translate(live, self.memory_view.addr) {
                    Some(pa) if pa == self.memory_view.addr => None,
                    Some(pa) => Some(theme::ui(format!("Physical {pa:#x}"), theme::TEXT_DIM)),
                    None => Some(theme::ui("Unmapped", theme::WARNING)),
                };
                if let Some(mapping) = mapping {
                    ui.add(egui::Label::new(mapping).extend());
                }
            }
        });
        ui.add_space(metrics::PANEL_HEADER_PAD_BOTTOM);
        chrome::hairline(ui);

        if parse_address(&self.memory_view.addr_text).is_none() {
            return;
        }
        let grid = Grid::new(ui);
        let width = ui.available_width() - 2.0 * metrics::PANEL_INSET_X;
        let columns = if grid.x(0.0, ascii_col(MEM_ROW_BYTES) + MEM_ROW_BYTES) <= width {
            16
        } else {
            8
        };
        let grid_focus = ui.interact(
            ui.available_rect_before_wrap(),
            ui.make_persistent_id("memory_grid"),
            Sense::focusable_noninteractive(),
        );
        let moved = if grid_focus.has_focus() {
            ui.memory_mut(|mem| {
                mem.set_focus_lock_filter(
                    grid_focus.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let moved = self.memory_view.navigate(ui, columns);
            if moved {
                ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
                ui.ctx().request_repaint();
            }
            moved
        } else {
            false
        };
        let base = self.memory_view.anchor.min(self.memory_view.addr) & !(columns as u64 - 1);
        let offset = (self.memory_view.addr - base) as usize;
        let len = MEM_WINDOW as usize + columns;
        let bytes = memory_window(
            base,
            len,
            |va| self.memory_view.translate(live, va),
            |pa| live.peek_physical_byte(pa),
        );
        let (detail, color) = match decode_word(&bytes[offset..]) {
            Some(value) => (format!("u64 LE   {value:#018x}   {value}"), theme::TEXT),
            None => ("u64 LE   unavailable".to_owned(), theme::WARNING),
        };
        ui.horizontal_wrapped(|ui| {
            ui.add_space(metrics::PANEL_INSET_X);
            ui.label(theme::mono(detail, metrics::STATUS_TEXT_SIZE, color));
        });
        let extra = format_addr(base.saturating_add(MEM_WINDOW - 1)).len() - 8;
        let min_width =
            grid.x(0.0, extra + ascii_col(columns) + columns) + 2.0 * metrics::PANEL_INSET_X;
        let mut scroll = egui::ScrollArea::both();
        if std::mem::take(&mut self.memory_view.reveal) {
            let column = byte_col((self.memory_view.addr - base) as usize);
            let end = grid.x(metrics::PANEL_INSET_X, extra + column + 4);
            scroll = scroll.scroll_offset(vec2((end - ui.available_width()).max(0.0), 0.0));
        }
        scroll
            .id_salt("memory_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_min_width(min_width);
                hex_header_row(ui, &grid, extra, columns);
                for (row, chunk) in bytes
                    .chunks(columns)
                    .take(MEM_WINDOW as usize / columns)
                    .enumerate()
                {
                    let Some(addr) = base.checked_add((row * columns) as u64) else {
                        break;
                    };
                    let selected_column = self
                        .memory_view
                        .addr
                        .checked_sub(addr)
                        .filter(|offset| *offset < columns as u64);
                    if chunk.iter().all(Option::is_none) && selected_column.is_none() {
                        let reason = if self.memory_view.translate(live, addr).is_none() {
                            "unmapped"
                        } else {
                            "unavailable"
                        };
                        caption_row(ui, &format!("{}   {reason}", format_addr(addr)));
                        continue;
                    }
                    let row_start = ui.cursor().min;
                    if let Some(selected) =
                        hex_row(ui, &grid, addr, extra, self.memory_view.addr, chunk)
                    {
                        self.memory_view.select(selected);
                        grid_focus.request_focus();
                        ui.ctx().request_repaint();
                    }
                    if moved && let Some(column) = selected_column {
                        let x = grid.x(
                            row_start.x + metrics::PANEL_INSET_X,
                            extra + byte_col(column as usize),
                        );
                        ui.scroll_to_rect(
                            egui::Rect::from_min_size(
                                pos2(x - 2.0, row_start.y),
                                vec2(2.0 * grid.char_w + 4.0, metrics::ROW_HEIGHT),
                            ),
                            None,
                        );
                    }
                }
            });
    }

    pub(super) fn show_stack(&mut self, ui: &mut egui::Ui) {
        let Some(live) = self.live.as_ref() else {
            chrome::centered_hint(ui, "No machine session. Press Run to start one.");
            return;
        };
        let Some(model) = stack_model(live) else {
            let hint = if live.registers().x[2] == STACK_TOP {
                "The stack is empty. Values appear here once the program pushes them."
            } else {
                "Stack pointer is not in the RAM stack region."
            };
            chrome::centered_hint(ui, hint);
            return;
        };

        ui.add_space(metrics::PANEL_HEADER_PAD_Y);
        ui.horizontal(|ui| {
            ui.add_space(metrics::PANEL_INSET_X);
            ui.label(theme::mono(
                format!("sp {:#x}", model.sp),
                metrics::STATUS_TEXT_SIZE,
                theme::WARNING,
            ));
            ui.label(theme::mono(
                format!("fp {:#x}", model.fp),
                metrics::STATUS_TEXT_SIZE,
                theme::ELECTRIC,
            ));
            if let Some(used) = model.used {
                ui.label(theme::ui(format!("{used} bytes used"), theme::TEXT_FAINT));
            }
        });
        ui.add_space(metrics::PANEL_HEADER_PAD_BOTTOM);
        chrome::hairline(ui);

        // While running, sp moves every frame and would never let the reader scroll.
        let reveal_sp =
            live.state != MachineState::Running && self.memory_view.stack_sp != Some(model.sp);
        if reveal_sp {
            self.memory_view.stack_sp = Some(model.sp);
        }

        let mut action = None;
        let grid = Grid::new(ui);
        let min_width = grid.x(0.0, STACK_COLS) + 2.0 * metrics::PANEL_INSET_X;
        egui::ScrollArea::both()
            .id_salt("stack_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_min_width(min_width);
                for row in &model.rows {
                    match row {
                        StackRow::Caption(text) => caption_row(ui, text),
                        StackRow::Frame { name, bytes } => frame_row(ui, &grid, name, *bytes),
                        StackRow::Slot(slot) => {
                            if reveal_sp && slot.is_sp {
                                let row = pos2(ui.clip_rect().center().x, ui.cursor().top());
                                ui.scroll_to_rect(
                                    egui::Rect::from_min_size(row, vec2(0.0, metrics::ROW_HEIGHT)),
                                    None,
                                );
                            }
                            let mapped = slot.value != 0 && live.translate(slot.value).is_some();
                            action = stack_row(ui, &grid, slot, mapped).or_else(|| action.take());
                        }
                    }
                }
            });
        match action {
            Some(StackAction::ShowInMemory(address)) => self.memory_view.reveal_virtual(address),
            Some(StackAction::InspectCaller(address)) => self.inspect_instruction(address),
            None => {}
        }
    }
}

enum StackAction {
    ShowInMemory(u64),
    InspectCaller(u64),
}

fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok()
}

fn decode_word(bytes: &[Option<u8>]) -> Option<u64> {
    let mut word = [0; 8];
    for (i, b) in word.iter_mut().enumerate() {
        *b = (*bytes.get(i)?)?;
    }
    Some(u64::from_le_bytes(word))
}

fn memory_window(
    base: u64,
    len: usize,
    translate: impl Fn(u64) -> Option<u64>,
    read: impl Fn(u64) -> Option<u8>,
) -> Vec<Option<u8>> {
    let len = (u64::MAX - base).saturating_add(1).min(len as u64) as usize;
    let mut bytes = vec![None; len];
    let mut offset = 0;
    while offset < len {
        let addr = base + offset as u64;
        let size = (4096 - (addr & 4095) as usize).min(len - offset);
        if let Some(pa) = translate(addr) {
            for i in 0..size {
                bytes[offset + i] = read(pa + i as u64);
            }
        }
        offset += size;
    }
    bytes
}

impl MemoryViewState {
    fn translate(&self, live: &full_stack::session::LiveMachine, addr: u64) -> Option<u64> {
        if let Some((_, root)) = self.process {
            live.translate_sv39(root, addr)
        } else if self.physical {
            Some(addr)
        } else {
            live.translate(addr)
        }
    }

    fn place(&self) -> MemoryPlace {
        MemoryPlace {
            address: self.addr,
            physical: self.physical,
            process: self.process,
        }
    }

    fn jump(&mut self, to: MemoryPlace) {
        // Several jumps in one frame still start from where the reader was.
        let from = self.jumped.map_or_else(|| self.place(), |(from, _)| from);
        self.show(to);
        self.jumped = Some((from, to));
    }

    fn show(&mut self, place: MemoryPlace) {
        self.process = place.process;
        self.physical = place.physical;
        self.set_addr(place.address);
    }

    pub(super) fn return_to(&mut self, place: MemoryPlace) {
        self.show(place);
        self.reveal_memory = true;
    }

    pub(super) fn reveal_physical(&mut self, addr: u64) {
        self.reveal_memory = true;
        self.jump(MemoryPlace {
            address: addr,
            physical: true,
            process: None,
        });
    }

    /// Bring Memory forward at an address the CPU can see.
    pub(super) fn reveal_virtual(&mut self, addr: u64) {
        self.reveal_memory = true;
        self.reveal_cpu(addr);
    }

    pub(super) fn reveal_process(&mut self, pid: u64, root_pa: u64, addr: u64) {
        self.reveal_memory = true;
        self.jump(MemoryPlace {
            address: addr,
            physical: false,
            process: Some((pid, root_pa)),
        });
    }

    pub(super) fn reveal_cpu(&mut self, addr: u64) {
        self.jump(MemoryPlace {
            address: addr,
            physical: false,
            process: None,
        });
    }

    pub(super) fn follow_register(&mut self, index: usize, value: u64) {
        self.reveal_virtual(value);
        self.follow = Some(index);
    }

    pub(super) fn follow_control(&mut self, ui: &mut egui::Ui) {
        if let Some(index) = self.follow {
            ui.label(theme::ui(
                format!("Following {}", xreg_name(index)),
                theme::ELECTRIC,
            ));
            if ui.button("Pin address").clicked() {
                self.follow = None;
            }
        }
    }

    fn set_addr(&mut self, addr: u64) {
        self.anchor = addr;
        self.reveal = true;
        self.select(addr);
    }

    fn select(&mut self, addr: u64) {
        self.follow = None;
        self.addr = addr;
        self.addr_text = format!("{addr:x}");
    }

    fn navigate(&mut self, ui: &egui::Ui, columns: usize) -> bool {
        let row = i64::try_from(columns).expect("a memory row has 8 or 16 bytes");
        let mut handled = false;
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                    ..
                } = event
                else {
                    return true;
                };
                let step = match key {
                    egui::Key::ArrowLeft => -1,
                    egui::Key::ArrowRight => 1,
                    egui::Key::ArrowUp => -row,
                    egui::Key::ArrowDown => row,
                    _ => return true,
                };
                self.move_selection(step, columns);
                handled = true;
                false
            });
        });
        handled
    }

    fn move_selection(&mut self, step: i64, columns: usize) {
        let addr = self.addr.saturating_add_signed(step);
        let base = self.anchor.min(self.addr) & !(columns as u64 - 1);
        if addr < base || addr - base >= MEM_WINDOW {
            self.anchor = addr;
        }
        self.select(addr);
    }

    fn page(&mut self, forward: bool) {
        let cur = self.anchor & !0xF;
        let next = if forward {
            cur.saturating_add(MEM_WINDOW)
        } else {
            cur.saturating_sub(MEM_WINDOW)
        };
        self.set_addr(next);
    }
}

// Initial sp the VM hands a fresh program: the high end of the RAM stack.
const STACK_TOP: u64 =
    virtual_machine::bus::RAM_BASE + virtual_machine::bus::RAM_SIZE_DEFAULT as u64 - 16;
const STACK_MAX_BYTES: u64 = 1024;
const STACK_COLS: usize = 84;

// Shared column layout for stack rows, in grid characters.
const ST_FPOFF_END: usize = 9;
const ST_ADDR_COL: usize = 11;
const ST_VALUE_COL: usize = 21;
const ST_SPOFF_COL: usize = 39;
const ST_MARK_COL: usize = 50;

struct StackSlot {
    addr: u64,
    value: u64,
    fp_off: Option<i64>,
    sp_off: u64,
    is_fp: bool,
    is_sp: bool,
    is_return_address: bool,
    note: Option<(String, egui::Color32)>,
}

enum StackRow {
    Caption(String),
    Frame { name: String, bytes: u64 },
    Slot(StackSlot),
}

struct StackModel {
    sp: u64,
    fp: u64,
    // Bytes below the initial sp; `None` on a stack that did not start there.
    used: Option<u64>,
    rows: Vec<StackRow>,
}

fn stack_model(live: &LiveMachine) -> Option<StackModel> {
    let regs = live.registers();
    let sp = regs.x[2];
    let fp = regs.x[8];
    let pc = regs.pc;
    let top = STACK_TOP;
    if sp == 0 || sp >= top || top - sp > 1 << 30 {
        return None;
    }
    // Any other stack lives in the image (kernel trap stack) or below RAM (user pages).
    let image_end = LiveMachine::runtime_address(live.symbols().total_bytes() as u64);
    let on_boot_stack = sp >= image_end;
    let low = sp & !7;
    let high = top.min(low + STACK_MAX_BYTES);
    let bytes = live.read_virtual(low, (high - low) as usize);
    let load = |addr: u64| -> u64 {
        let off = addr.wrapping_sub(low) as usize;
        bytes
            .get(off..off + 8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("8-byte slot")))
            .unwrap_or(0)
    };
    let function_name = |addr: u64| -> String {
        live.function_near(addr)
            .map_or("?", frame_symbol)
            .to_owned()
    };

    // Walk fp chain: saved ra at fp-8, saved fp at fp-16, next fp = load(fp-16).
    let in_range = |v: u64| v >= low && v <= high;
    let mut fps = Vec::new();
    let mut f = fp;
    for _ in 0..64 {
        if !in_range(f) {
            break;
        }
        fps.push(f);
        let next = load(f.wrapping_sub(16));
        if next <= f {
            break;
        }
        f = next;
    }
    let saved_ra: std::collections::BTreeSet<u64> = fps.iter().map(|f| f.wrapping_sub(8)).collect();
    let saved_fp: std::collections::BTreeSet<u64> =
        fps.iter().map(|f| f.wrapping_sub(16)).collect();
    let frame_span = fps.last().copied().map(|outer| sp..outer);

    // Frame k owns [prev, fps[k]); its header sits above its top slot fps[k]-8.
    // The owner is the pc for the innermost frame, else the saved ra below it.
    let mut frame_header: std::collections::BTreeMap<u64, (String, u64)> =
        std::collections::BTreeMap::new();
    for (k, &fpk) in fps.iter().enumerate() {
        let prev = if k == 0 { sp } else { fps[k - 1] };
        let name = if k == 0 {
            function_name(pc)
        } else {
            // A return address points after the call, which may start the next label.
            function_name(load(fps[k - 1].wrapping_sub(8)).wrapping_sub(4))
        };
        frame_header.insert(fpk.wrapping_sub(8), (format!("{name}()"), fpk - prev));
    }

    let mut rows = vec![StackRow::Caption("high addresses".to_owned())];
    if on_boot_stack && top > high {
        rows.push(StackRow::Caption(format!(
            "... {} bytes to top",
            top - high
        )));
    }
    let mut addr = (high - 8) & !7;
    loop {
        if let Some((name, bytes)) = frame_header.get(&addr) {
            rows.push(StackRow::Frame {
                name: name.clone(),
                bytes: *bytes,
            });
        }
        let value = load(addr);
        // addr <= fp inside a frame, so the offset is non-positive and small.
        let fp_off = (in_range(fp) && addr >= sp && addr <= fp).then(|| -(fp - addr).cast_signed());
        let note = if saved_ra.contains(&addr) {
            Some((
                format!("saved ra -> {}", sym_off(live, value)),
                theme::ELECTRIC,
            ))
        } else if saved_fp.contains(&addr) {
            Some(("saved fp".to_owned(), theme::TEXT_DIM))
        } else if frame_span.as_ref().is_some_and(|s| s.contains(&addr)) {
            if value == 0 {
                Some(("(unused)".to_owned(), theme::TEXT_FAINT))
            } else {
                Some(("local".to_owned(), theme::TEXT_DIM))
            }
        } else {
            None
        };
        rows.push(StackRow::Slot(StackSlot {
            addr,
            value,
            fp_off,
            sp_off: addr - sp,
            is_fp: addr == fp,
            is_sp: addr == sp,
            is_return_address: saved_ra.contains(&addr),
            note,
        }));
        if addr < low + 8 {
            break;
        }
        addr -= 8;
    }
    rows.push(StackRow::Caption("low addresses".to_owned()));

    Some(StackModel {
        sp,
        fp,
        used: on_boot_stack.then_some(top - sp),
        rows,
    })
}

fn sym_off(live: &full_stack::session::LiveMachine, addr: u64) -> String {
    match live.symbol_near(addr) {
        Some((name, 0)) => name.to_owned(),
        Some((name, off)) => format!("{name}+{off:#x}"),
        None => format!("{addr:#x}"),
    }
}

fn caption_row(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    ui.painter_at(rect).text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        theme::TEXT_FAINT,
    );
}

fn frame_row(ui: &mut egui::Ui, grid: &Grid, name: &str, bytes: u64) {
    ui.add_space(metrics::SECTION_GAP);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.line_segment(
        [
            pos2(rect.left() + metrics::PANEL_INSET_X, rect.top()),
            pos2(rect.right() - metrics::PANEL_INSET_X, rect.top()),
        ],
        egui::Stroke::new(1.0, theme::HAIRLINE),
    );
    painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{name}  {bytes} B frame"),
        grid.font.clone(),
        theme::ELECTRIC,
    );
}

fn stack_row(
    ui: &mut egui::Ui,
    grid: &Grid,
    slot: &StackSlot,
    value_is_mapped: bool,
) -> Option<StackAction> {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    resp.widget_info(|| {
        let name = format!("stack slot {:#x}", slot.addr);
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name)
    });
    let painter = ui.painter_at(rect);
    if slot.is_sp || slot.is_fp {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
    } else if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
    }

    let left = rect.left() + metrics::PANEL_INSET_X;
    let mid = rect.center().y;
    if let Some(off) = slot.fp_off {
        painter.text(
            pos2(grid.x(left, ST_FPOFF_END), mid),
            Align2::RIGHT_CENTER,
            format!("{off}(fp)"),
            grid.font.clone(),
            theme::ELECTRIC,
        );
    }
    painter.text(
        pos2(grid.x(left, ST_ADDR_COL), mid),
        Align2::LEFT_CENTER,
        format_addr(slot.addr),
        grid.font.clone(),
        theme::TEXT_DIM,
    );
    let value = painter.layout_job(theme::padded_hex(
        slot.value,
        metrics::LABEL_TEXT_SIZE,
        theme::TEXT,
    ));
    painter.galley(
        pos2(grid.x(left, ST_VALUE_COL), mid - value.size().y / 2.0),
        value,
        theme::TEXT,
    );
    painter.text(
        pos2(grid.x(left, ST_SPOFF_COL), mid),
        Align2::LEFT_CENTER,
        format!("{}(sp)", slot.sp_off),
        grid.font.clone(),
        theme::TEXT_DIM,
    );
    if slot.is_sp {
        painter.text(
            pos2(grid.x(left, ST_MARK_COL), mid),
            Align2::LEFT_CENTER,
            "<- sp",
            grid.font.clone(),
            theme::WARNING,
        );
    } else if slot.is_fp {
        painter.text(
            pos2(grid.x(left, ST_MARK_COL), mid),
            Align2::LEFT_CENTER,
            "<- fp",
            grid.font.clone(),
            theme::ELECTRIC,
        );
    } else if let Some((text, color)) = &slot.note {
        painter.text(
            pos2(grid.x(left, ST_MARK_COL), mid),
            Align2::LEFT_CENTER,
            text,
            grid.font.clone(),
            *color,
        );
    }

    let mut action = resp
        .clicked()
        .then_some(StackAction::ShowInMemory(slot.addr));
    resp.context_menu(|ui| {
        if ui.button("Show in Memory").clicked() {
            action = Some(StackAction::ShowInMemory(slot.addr));
            ui.close();
        }
        if slot.is_return_address && ui.button("Inspect caller").clicked() {
            // Return addresses point after the call.
            action = Some(StackAction::InspectCaller(slot.value.wrapping_sub(4)));
            ui.close();
        }
        let follow = egui::Button::new("Open value as address");
        if ui
            .add_enabled(value_is_mapped, follow)
            .on_disabled_hover_text("The value is not a mapped address")
            .clicked()
        {
            action = Some(StackAction::ShowInMemory(slot.value));
            ui.close();
        }
        if ui.button("Copy value").clicked() {
            ui.ctx().copy_text(format!("{:x}", slot.value));
            ui.close();
        }
    });
    resp.on_hover_text("Show in Memory \u{00B7} Right-click for more")
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    action
}

fn disasm_row(
    ui: &mut egui::Ui,
    grid: &Grid,
    addr: u64,
    word: u32,
    target_label: Option<&str>,
    mark: InstructionMark,
    has_bp: bool,
) -> (egui::Rect, Option<DisasmAction>) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::click());
    let painter = ui.painter_at(rect);
    let is_pc = mark == InstructionMark::Pc;
    let addr_color = match mark {
        InstructionMark::Pc => theme::ELECTRIC,
        InstructionMark::Inspected => theme::WARNING,
        InstructionMark::None => theme::TEXT_DIM,
    };
    if mark != InstructionMark::None {
        painter.rect_filled(rect, 0.0, theme::SURFACE);
        let bar = egui::Rect::from_min_max(rect.left_top(), pos2(rect.left() + 2.0, rect.bottom()));
        painter.rect_filled(bar, 0.0, addr_color);
    } else if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let mid_y = rect.center().y;
    let dot = pos2(rect.left() + metrics::PANEL_INSET_X + 4.0, mid_y);
    if has_bp {
        painter.circle_filled(dot, 3.0, theme::DANGER);
    } else if resp.hovered() {
        // Hollow dot hints that a click sets a breakpoint here.
        painter.circle_stroke(dot, 3.0, egui::Stroke::new(1.0, theme::TEXT_FAINT));
    }
    let left = rect.left() + metrics::PANEL_INSET_X + DISASM_GUTTER;
    if is_pc {
        painter.text(
            pos2(left - 12.0, mid_y),
            Align2::LEFT_CENTER,
            ">",
            grid.font.clone(),
            theme::ELECTRIC,
        );
    }

    painter.text(
        pos2(grid.x(left, 0), mid_y),
        Align2::LEFT_CENTER,
        format_addr(addr),
        grid.font.clone(),
        addr_color,
    );
    painter.text(
        pos2(grid.x(left, 11), mid_y),
        Align2::LEFT_CENTER,
        format!("{word:08x}"),
        grid.font.clone(),
        theme::TEXT_FAINT,
    );
    let decoded = match decoder::decode(word) {
        Ok(insn) => disasm_text(&insn, addr, target_label),
        Err(_) if word == 0 => String::new(),
        Err(_) => format!(".word {word:#010x}"),
    };
    let mut parts = decoded.split_whitespace();
    let mnemonic = parts.next().unwrap_or_default();
    let operands = parts.collect::<Vec<_>>().join(" ");
    painter.text(
        pos2(grid.x(left, 22), mid_y),
        Align2::LEFT_CENTER,
        mnemonic,
        grid.font.clone(),
        if is_pc { theme::TEXT } else { theme::TEXT_DIM },
    );
    painter.text(
        pos2(grid.x(left, 30), mid_y),
        Align2::LEFT_CENTER,
        operands,
        grid.font.clone(),
        theme::TEXT_DIM,
    );

    let action = if resp.clicked() {
        if ui.input(|i| i.modifiers.command) {
            Some(DisasmAction::RunTo(addr))
        } else {
            Some(DisasmAction::Toggle(addr))
        }
    } else {
        None
    };
    (rect, action)
}

fn jump_target(addr: u64, word: u32, regs: &[u64; 32]) -> Option<u64> {
    match decoder::decode(word).ok()? {
        DecodedInsn::Jal { imm, .. } | DecodedInsn::Branch { imm, .. } => {
            Some(addr.wrapping_add(imm as u64))
        }
        DecodedInsn::Jalr { rs1, imm, .. } => Some(regs.get(rs1)?.wrapping_add(imm as u64) & !1u64),
        _ => None,
    }
}

pub(super) fn disasm_text(insn: &DecodedInsn, addr: u64, target_label: Option<&str>) -> String {
    match insn {
        DecodedInsn::Jal { rd, imm } => {
            let target = target_label
                .map(str::to_owned)
                .unwrap_or_else(|| format_target_operand(addr.wrapping_add(*imm as u64), None));
            format!("{:<10} {}, {}", "jal", xreg_name(*rd), target)
        }
        DecodedInsn::Jalr { rd, rs1, imm } => {
            if let Some(target) = target_label {
                format!(
                    "{:<10} {}, {} ; {}({})",
                    "jalr",
                    xreg_name(*rd),
                    target,
                    imm,
                    xreg_name(*rs1)
                )
            } else {
                insn.to_string()
            }
        }
        DecodedInsn::Branch { rs1, rs2, imm, .. } => {
            let target = target_label
                .map(str::to_owned)
                .unwrap_or_else(|| format_target_operand(addr.wrapping_add(*imm as u64), None));
            format!(
                "{:<10} {}, {}, {}",
                insn.mnemonic(),
                xreg_name(*rs1),
                xreg_name(*rs2),
                target
            )
        }
        _ => insn.to_string(),
    }
}

fn format_target_operand(target: u64, symbol: Option<(&str, u64)>) -> String {
    let mut text = format!("{target:#x}");
    if let Some((name, offset)) = symbol {
        let label = if offset == 0 {
            name.to_owned()
        } else {
            format!("{name}+{offset:#x}")
        };
        text.push_str(&format!(" <{label}>"));
    }
    text
}

fn xreg_name(reg: usize) -> &'static str {
    riscv_model::integer_register_name(reg).unwrap_or("??")
}

fn source_loc_row(ui: &mut egui::Ui, file: &str, line: u32, text: Option<&str>) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let label = match text {
        Some(src) if !src.is_empty() => format!("{line:>4}  {src}"),
        _ => format!("; {file}:{line}"),
    };
    ui.painter_at(rect).text(
        pos2(
            rect.left() + metrics::PANEL_INSET_X + DISASM_GUTTER,
            rect.center().y,
        ),
        Align2::LEFT_CENTER,
        label,
        FontId::monospace(metrics::STATUS_TEXT_SIZE),
        theme::TEXT_FAINT,
    );
}

fn symbol_label_row(ui: &mut egui::Ui, name: &str, gap_above: bool) {
    if gap_above {
        ui.add_space(metrics::SECTION_GAP);
    }
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    let text_rect = painter.text(
        pos2(rect.left() + metrics::PANEL_INSET_X, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{name}:"),
        FontId::monospace(metrics::LABEL_TEXT_SIZE),
        theme::ELECTRIC,
    );
    painter.line_segment(
        [
            pos2(text_rect.right() + 10.0, rect.center().y),
            pos2(rect.right() - metrics::PANEL_INSET_X, rect.center().y),
        ],
        egui::Stroke::new(1.0, theme::HAIRLINE_SOFT),
    );
}

fn ascii_col(columns: usize) -> usize {
    byte_col(columns - 1) + 5
}

fn hex_header_row(ui: &mut egui::Ui, grid: &Grid, extra: usize, columns: usize) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    let left = rect.left() + metrics::PANEL_INSET_X;
    let left = grid.x(left, extra);
    for i in 0..columns {
        painter.text(
            pos2(grid.x(left, byte_col(i)), rect.center().y),
            Align2::LEFT_CENTER,
            format!("{i:02x}"),
            grid.font.clone(),
            theme::TEXT_FAINT,
        );
    }
    painter.text(
        pos2(grid.x(left, ascii_col(columns)), rect.center().y),
        Align2::LEFT_CENTER,
        "ascii",
        grid.font.clone(),
        theme::TEXT_FAINT,
    );
}

fn byte_col(i: usize) -> usize {
    8 + 3 + i * 3 + usize::from(i >= 8)
}

fn hex_row(
    ui: &mut egui::Ui,
    grid: &Grid,
    addr: u64,
    extra: usize,
    selected: u64,
    bytes: &[Option<u8>],
) -> Option<u64> {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, metrics::ROW_HEIGHT), Sense::CLICK);
    let painter = ui.painter_at(rect);
    if resp.hovered() {
        painter.rect_filled(rect, 0.0, theme::SURFACE_ALT);
    }
    let left = rect.left() + metrics::PANEL_INSET_X;
    let mid_y = rect.center().y;
    painter.text(
        pos2(grid.x(left, 0), mid_y),
        Align2::LEFT_CENTER,
        format_addr(addr),
        grid.font.clone(),
        theme::TEXT_DIM,
    );
    let left = grid.x(left, extra);
    let mut ascii = String::with_capacity(bytes.len());
    for (i, byte) in bytes.iter().enumerate() {
        let address = addr + i as u64;
        let color = if (selected..=selected.saturating_add(7)).contains(&address) {
            let first = address == selected;
            let x = grid.x(left, byte_col(i));
            painter.rect_filled(
                egui::Rect::from_min_max(
                    pos2(x - 2.0, rect.top()),
                    pos2(grid.x(left, byte_col(i) + 2) + 2.0, rect.bottom()),
                ),
                0.0,
                if first {
                    theme::ELECTRIC
                } else {
                    theme::ELECTRIC.gamma_multiply(0.2)
                },
            );
            if first { theme::WELL } else { theme::TEXT }
        } else if *byte == Some(0) {
            theme::TEXT_FAINT
        } else {
            theme::TEXT
        };
        painter.text(
            pos2(grid.x(left, byte_col(i)), mid_y),
            Align2::LEFT_CENTER,
            byte.map_or_else(|| "--".into(), |b| format!("{b:02x}")),
            grid.font.clone(),
            color,
        );
        ascii.push(match byte {
            Some(b) if b.is_ascii_graphic() || *b == b' ' => *b as char,
            Some(_) => '.',
            None => '-',
        });
    }
    painter.text(
        pos2(grid.x(left, ascii_col(bytes.len())), mid_y),
        Align2::LEFT_CENTER,
        ascii,
        grid.font.clone(),
        theme::TEXT_DIM,
    );
    let x = resp.hover_pos()?.x;
    let index = (0..bytes.len()).find(|&i| {
        let start = grid.x(left, byte_col(i)) - 2.0;
        (start..grid.x(left, byte_col(i) + 2) + 2.0).contains(&x)
    })?;
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    resp.clicked().then_some(addr + index as u64)
}

fn small_toggle(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let text = theme::ui(label, theme::TEXT);
    let resp = ui.add(egui::Button::new(text).min_size(vec2(0.0, metrics::SEGMENT_HEIGHT)));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use asm_to_binary::riscv::rv64i::{Beq, Jal};
    use asm_to_binary::traits::Instruction as _;

    #[test]
    fn every_factorial_frame_is_named_after_the_function() {
        let mut app = FullStackApp::with_workspace(
            full_stack::workspace::IdeWorkspace::lessons().expect("lessons"),
            Default::default(),
        );
        let path = VPath::parse("05_stack_frames/factorial_stack.s").expect("path");
        app.select_config(app.config_index_for_path(&path).expect("target"));
        app.debug_selected_config(1.0);
        let live = app.live.as_mut().expect("session");
        let base = live.resolve_breakpoint("base").expect("base");
        while live.registers().pc != base {
            live.step_in();
            assert!(live.steps < 10_000, "never reached the base case");
        }
        let model = stack_model(live).expect("stack");
        let frames: Vec<_> = model
            .rows
            .iter()
            .filter_map(|row| match row {
                StackRow::Frame { name, bytes } => Some((name.as_str(), *bytes)),
                _ => None,
            })
            .collect();
        assert_eq!(frames, [("fact()", 32); 5]);
    }

    fn asm_session(source: &str) -> LiveMachine {
        use full_stack::runconfig::RunConfig;
        use full_stack::session::SessionEngine;
        use full_stack::workspace::MemoryFs;

        let mut fs = MemoryFs::new();
        let manifest = VPath::parse("demo/demo.build").expect("path");
        let settings =
            "name = \"demo\"\ntarget = \"freestanding\"\nentry = \"_start\"\nroot = \"demo.s\"\n";
        fs.write_text(&manifest, settings).expect("manifest");
        let root = VPath::parse("demo/demo.s").expect("path");
        fs.write_text(&root, source).expect("source");
        let build = SessionEngine::new(&fs)
            .build_config(&RunConfig::hosted("Demo", manifest))
            .expect("build");
        let mut live = LiveMachine::new_freestanding(&build.artifacts).expect("boot");
        live.pause();
        live
    }

    #[test]
    fn stack_usage_is_only_measured_on_the_boot_stack() {
        let mut live = asm_session(
            ".globl _start\n_start:\n    addi sp, sp, -32\n    la sp, other_top\n\
             done:\n    j done\n\
             .bss\nother:\n    .zero 2048\nother_top:\n    .zero 8\n",
        );
        live.step_in();
        assert_eq!(stack_model(&live).expect("boot stack").used, Some(32));
        let done = live.resolve_breakpoint("done").expect("done");
        while live.registers().pc != done {
            live.step_in();
        }
        let model = stack_model(&live).expect("stack in .bss");
        assert_eq!(model.used, None);
        let to_top = |row: &StackRow| matches!(row, StackRow::Caption(t) if t.contains("to top"));
        assert!(!model.rows.iter().any(to_top));
    }

    #[test]
    fn stack_pane_shows_sp_when_it_moves_and_otherwise_stays_put() {
        use egui_kittest::{Harness, kittest::Queryable as _};

        let mut app = FullStackApp::with_workspace(
            full_stack::workspace::IdeWorkspace::lessons().expect("lessons"),
            Default::default(),
        );
        let mut live = asm_session(
            ".globl _start\n_start:\n    addi sp, sp, -1024\n    nop\n    addi sp, sp, -16\n",
        );
        live.step_in();
        app.live = Some(live);
        let size = egui::vec2(600.0, 240.0);
        let mut harness = Harness::builder()
            .with_size(size)
            .build_ui_state(|ui, app: &mut FullStackApp| app.show_stack(ui), app);
        let sp_row = |harness: &Harness<'_, FullStackApp>| {
            let sp = harness
                .state()
                .live
                .as_ref()
                .expect("session")
                .registers()
                .x[2];
            harness.get_by_label(&format!("stack slot {sp:#x}")).rect()
        };
        let visible = |rect: egui::Rect| rect.top() >= 0.0 && rect.bottom() <= size.y;
        harness.run_steps(30);
        assert!(visible(sp_row(&harness)));

        harness.hover_at(egui::pos2(300.0, 150.0));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 600.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        harness.run_steps(30);
        assert!(!visible(sp_row(&harness)), "scrolled away");
        harness
            .state_mut()
            .live
            .as_mut()
            .expect("session")
            .step_in();
        harness.run_steps(30);
        assert!(!visible(sp_row(&harness)), "sp did not move");
        harness
            .state_mut()
            .live
            .as_mut()
            .expect("session")
            .step_in();
        harness.run_steps(30);
        assert!(visible(sp_row(&harness)));
    }

    #[test]
    fn memory_input_accepts_optional_prefix_and_rejects_bad_addresses() {
        assert_eq!(parse_address(" 0XfF "), Some(255));
        assert_eq!(parse_address("ff"), Some(255));
        for text in ["0x", "+1", "xyz", "10000000000000000"] {
            assert_eq!(parse_address(text), None);
        }
    }

    #[test]
    fn memory_word_requires_eight_readable_bytes_across_pages() {
        let bytes = memory_window(0xffc, 12, |va| (va < 0x1000).then_some(va), |_| Some(0));
        assert_eq!(&bytes[..4], &[Some(0); 4]);
        assert_eq!(decode_word(&bytes), None);
        let mapped = memory_window(0xffc, 12, Some, |a| {
            (a != 0x1004).then_some(u8::from(a >= 0x1000))
        });
        assert_eq!(decode_word(&mapped), Some(0x01010101_00000000));
        assert_eq!(decode_word(&mapped[1..]), None);
        let end = memory_window(u64::MAX - 3, 12, Some, |_| Some(0));
        assert_eq!(end.len(), 4);
        assert_eq!(decode_word(&end), None);
    }

    #[test]
    fn memory_jump_releases_previous_context() {
        let mut view = MemoryViewState::default();
        view.reveal_process(3, 0x1000, 0x4010);
        view.select(0x4012);
        assert_eq!(view.process, Some((3, 0x1000)));
        assert_eq!(view.anchor, 0x4010);
        view.reveal_physical(0x80000000);
        assert!(view.physical && view.process.is_none());
        view.follow_register(2, 0x4010);
        assert!(!view.physical && view.process.is_none());
        view.select(0x4011);
        assert_eq!(view.follow, None);
    }

    #[test]
    fn memory_navigation_crosses_rows_and_windows() {
        let mut view = MemoryViewState::default();
        view.follow_register(2, 0x401f);
        view.move_selection(1, 16);
        assert_eq!(view.addr, 0x4020);
        assert_eq!(view.addr_text, "4020");
        assert_eq!(view.anchor, 0x401f);
        assert_eq!(view.follow, None);
        view.move_selection(-8, 8);
        assert_eq!(view.addr, 0x4018);

        view.reveal_process(3, 0x1000, 0x4000);
        view.move_selection(-1, 16);
        assert_eq!(view.anchor, 0x3fff);
        assert_eq!(view.process, Some((3, 0x1000)));
        view.set_addr(0x4000);
        view.move_selection(i64::try_from(MEM_WINDOW).expect("window fits"), 16);
        assert_eq!(view.anchor, 0x4200);
        assert_eq!(view.addr, 0x4200);

        view.set_addr(0);
        view.move_selection(-16, 16);
        assert_eq!(view.addr, 0);
        view.set_addr(u64::MAX);
        view.move_selection(1, 16);
        assert_eq!(view.addr, u64::MAX);
    }

    #[test]
    fn disassembly_formats_jal_with_absolute_target() {
        let pc = 0x8000_1000;
        let word = Jal::new(1, 0x40).encode();
        let insn = decoder::decode(word).expect("decode jal");
        let regs = [0u64; 32];

        assert_eq!(jump_target(pc, word, &regs), Some(0x8000_1040));
        assert_eq!(disasm_text(&insn, pc, None), "jal        ra, 0x80001040");
    }

    #[test]
    fn disassembly_formats_branch_with_symbolic_target() {
        let pc = 0x8000_1000;
        let word = Beq::new(10, 0, -0x10).encode();
        let insn = decoder::decode(word).expect("decode branch");
        let regs = [0u64; 32];

        assert_eq!(jump_target(pc, word, &regs), Some(0x8000_0ff0));
        assert_eq!(
            disasm_text(&insn, pc, Some("0x80000ff0 <loop+0x8>")),
            "beq        a0, zero, 0x80000ff0 <loop+0x8>"
        );
    }

    #[test]
    fn disassembly_formats_jalr_with_computed_target() {
        use asm_to_binary::riscv::rv64i::Jalr;

        let pc = 0x8000_1000;
        let word = Jalr::new(1, 5, 6).encode();
        let insn = decoder::decode(word).expect("decode jalr");
        let mut regs = [0u64; 32];
        regs[5] = 0x8000_2003;

        assert_eq!(jump_target(pc, word, &regs), Some(0x8000_2008));
        assert_eq!(
            disasm_text(&insn, pc, Some("0x80002008 <callee>")),
            "jalr       ra, 0x80002008 <callee> ; 6(t0)"
        );
    }
}
