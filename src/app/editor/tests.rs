use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};

#[test]
fn enclosing_function_finds_the_header_above_the_caret() {
    let src = "PI: i32 = 3\n\
                   main: () -> i32 {\n    return helper(1)\n}\n\
                   helper<T>: (x: T) -> T {\n    return x\n}\n";
    assert_eq!(enclosing_function(src, 3).as_deref(), Some("main"));
    assert_eq!(enclosing_function(src, 6).as_deref(), Some("helper"));
    assert_eq!(enclosing_function(src, 1), None, "consts are not functions");
    assert_eq!(enclosing_function("", 5), None);
}

#[test]
fn locate_in_stage_finds_ir_defines_and_asm_labels() {
    let ir = "export define main() -> i32 {\nentry:\n}\n\ndefine helper($x: i64) -> i64 {\n";
    assert_eq!(locate_in_stage(ir, Layer::Ir, "main"), Some(0));
    let helper = locate_in_stage(ir, Layer::Ir, "helper").expect("helper found");
    assert!(ir[helper..].starts_with("define helper"));
    assert_eq!(locate_in_stage(ir, Layer::Ir, "absent"), None);

    let asm = ".globl main\nmain:\n    addi sp, sp, -16\nhelper:\n    ret\n";
    let main = locate_in_stage(asm, Layer::Asm, "main").expect("label found");
    assert!(asm[main..].starts_with("main:"));
    assert_eq!(locate_in_stage(asm, Layer::Asm, "elper"), None);
}

#[test]
fn framebuffer_key_mapping_matches_vm_contract() {
    assert_eq!(printable_scancode('A'), Some(0x41));
    assert_eq!(special_scancode(egui::Key::ArrowUp), Some(0x80));
    assert_eq!(special_scancode(egui::Key::ArrowDown), Some(0x81));
    assert_eq!(special_scancode(egui::Key::ArrowLeft), Some(0x82));
    assert_eq!(special_scancode(egui::Key::ArrowRight), Some(0x83));
    assert_eq!(key_scancode(egui::Key::W), Some(b'W' as u16));
    assert_eq!(key_scancode(egui::Key::A), Some(b'A' as u16));
    assert_eq!(key_scancode(egui::Key::S), Some(b'S' as u16));
    assert_eq!(key_scancode(egui::Key::D), Some(b'D' as u16));
    assert_eq!(key_scancode(egui::Key::Space), Some(b' ' as u16));
}

#[test]
fn framebuffer_fit_preserves_aspect_inside_any_window() {
    for available in [vec2(1000.0, 600.0), vec2(800.0, 1000.0), vec2(240.0, 180.0)] {
        let fitted = fit_framebuffer_size(available);
        assert!(fitted.x <= available.x);
        assert!(fitted.y <= available.y);
        assert!((fitted.x / fitted.y - 4.0 / 3.0).abs() < f32::EPSILON);
    }
    assert_eq!(fit_framebuffer_size(vec2(0.0, 180.0)), egui::Vec2::ZERO);
}

#[test]
fn ctrl_key_mapping_mirrors_uart_control_bytes() {
    assert_eq!(ctrl_scancode(egui::Key::A), Some(0x01));
    assert_eq!(ctrl_scancode(egui::Key::C), Some(0x03));
    assert_eq!(ctrl_scancode(egui::Key::Z), Some(0x1A));
    assert_eq!(ctrl_scancode(egui::Key::ArrowUp), None);
}

// Key alone, no Text event: that is what the web backend sends for Tab, and
// what a TextEdit without lock_focus filters away before it can indent.
#[test]
fn tab_indents_the_code_editor_rather_than_moving_focus() {
    let mut harness = code_tab_harness("ret\n");
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    for _ in 0..4 {
        harness.key_press(egui::Key::ArrowLeft); // cursor starts at the end
    }
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();

    assert_eq!(
        harness.state(),
        "    ret\n",
        "Tab should indent with spaces, not move focus: {:?}",
        harness.state()
    );
    assert!(
        !harness.state().contains('\t'),
        "Tab must insert spaces, not tab characters: {:?}",
        harness.state()
    );
}

#[test]
fn tab_aligns_the_cursor_to_the_next_multiple_of_four() {
    let mut harness = code_tab_harness(" ret\n");
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    for _ in 0..4 {
        harness.key_press(egui::Key::ArrowLeft); // cursor after the space
    }
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();

    assert_eq!(
        harness.state(),
        "    ret\n",
        "Tab should pad only up to the next multiple of four: {:?}",
        harness.state()
    );
}

#[test]
fn shift_tab_dedents_to_the_previous_multiple_of_four() {
    let mut harness = code_tab_harness("     ret\n"); // five leading spaces
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    for _ in 0..9 {
        harness.key_press(egui::Key::ArrowLeft); // cursor at the line start
    }
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run();

    assert_eq!(
        harness.state(),
        "    ret\n",
        "Shift+Tab should drop five spaces back to four: {:?}",
        harness.state()
    );
}

#[test]
fn tab_and_shift_tab_apply_to_every_line_in_a_selection() {
    let mut harness = code_tab_harness("a\nb\nc\n");
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    // Select the last two lines, then indent and dedent them as a block.
    for _ in 0..4 {
        harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowLeft);
    }
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state(),
        "a\n    b\n    c\n",
        "Tab should indent every selected line: {:?}",
        harness.state()
    );
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.state(),
        "a\nb\nc\n",
        "Shift+Tab should dedent every selected line: {:?}",
        harness.state()
    );
}

#[test]
fn backspace_removes_one_space_not_a_tab_stop() {
    let mut harness = code_tab_harness("    ret\n");
    harness
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    harness.run();
    for _ in 0..4 {
        harness.key_press(egui::Key::ArrowLeft); // cursor after the spaces
    }
    harness.run();
    harness.key_press(egui::Key::Backspace);
    harness.run();

    assert_eq!(
        harness.state(),
        "   ret\n",
        "Backspace should delete a single space: {:?}",
        harness.state()
    );
}

fn code_tab_harness(text: &str) -> Harness<'static, String> {
    Harness::new_ui_state(
        |ui, state: &mut String| {
            let text = state.clone();
            let out = code_view(
                ui,
                CodeViewConfig {
                    id_salt: "tab_indent",
                    text: &text,
                    highlighter: None,
                    interactive: true,
                    show_current_line: false,
                    find: None,
                    marks: &[],
                    jump_to: None,
                    debug: &SourceDebug::default(),
                },
            );
            if let Some(edited) = out.edited {
                *state = edited;
            }
        },
        text.to_owned(),
    )
}

const IO_SYSCALLS: &str = "crates/os-runtime/kernel/syscall/io_syscalls.hll";

fn kernel_at_reset() -> Harness<'static, FullStackApp> {
    let mut harness = Harness::builder()
        .with_size(vec2(1366.0, 768.0))
        .build_eframe(|cc| {
            theme::apply(&cc.egui_ctx);
            let workspace = full_stack::workspace::IdeWorkspace::sample().expect("sample");
            let mut app = FullStackApp::with_workspace(workspace, Default::default());
            app.select_config(0);
            app.debug_selected_config(1.0);
            app
        });
    harness.run_steps(3);
    harness
}

fn line_number<S>(harness: &Harness<'_, S>, line: usize) -> egui::Rect {
    harness
        .get_by_label(&format!("toggle breakpoint line {line}"))
        .rect()
}

// The rows of the accent bars drawn beside the current line.
fn current_line_marks<S>(harness: &Harness<'_, S>) -> Vec<egui::Rangef> {
    fn collect(shape: &egui::Shape, marks: &mut Vec<egui::Rangef>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, marks)),
            egui::Shape::Rect(bar)
                if bar.fill == theme::ELECTRIC && (bar.rect.width() - 2.0).abs() < 0.01 =>
            {
                marks.push(bar.rect.y_range());
            }
            _ => {}
        }
    }
    let mut marks = Vec::new();
    for clipped in &harness.output().shapes {
        collect(&clipped.shape, &mut marks);
    }
    marks
}

fn marks_line<S>(harness: &Harness<'_, S>, line: usize) -> bool {
    let row = line_number(harness, line).y_range();
    current_line_marks(harness)
        .iter()
        .any(|mark| row.contains(mark.center()))
}

#[test]
fn source_returns_to_a_line_left_for_a_moment() {
    let mut harness = kernel_at_reset();
    let follow = |harness: &mut Harness<'_, FullStackApp>, line| {
        harness.state_mut().code_follow = Some((IO_SYSCALLS.to_owned(), line));
    };
    follow(&mut harness, 42);
    harness.run_steps(10);
    let settled = line_number(&harness, 42);

    follow(&mut harness, 75);
    harness.step();
    follow(&mut harness, 42);
    harness.run_steps(10);
    let returned = line_number(&harness, 42);
    let pane = harness.get_by_label("Disassembly").rect().bottom()
        ..harness.get_by_label("Stack").rect().top();
    assert!(
        pane.contains(&settled.top()) && pane.contains(&returned.top()),
        "line 42 went from {settled:?} to {returned:?}, pane is {pane:?}"
    );
}

#[test]
fn a_jump_lands_on_the_line_and_marks_it() {
    let text = "nop\n".repeat(100);
    let mut harness = Harness::builder()
        .with_size(vec2(400.0, 300.0))
        .build_ui_state(
            move |ui, line: &mut usize| {
                let debug = SourceDebug {
                    current_line: Some(*line),
                    ..Default::default()
                };
                code_view(
                    ui,
                    CodeViewConfig {
                        id_salt: "current_line",
                        text: &text,
                        highlighter: None,
                        interactive: false,
                        show_current_line: false,
                        find: None,
                        marks: &[],
                        jump_to: Some((*line - 1) * 4),
                        debug: &debug,
                    },
                );
            },
            3,
        );
    for line in [3, 5, 60, 58] {
        *harness.state_mut() = line;
        harness.run();
        let row = line_number(&harness, line);
        assert!(
            0.0 <= row.top() && row.bottom() <= 300.0,
            "line {line} is at {row:?}"
        );
        assert!(marks_line(&harness, line), "line {line} is not marked");
        assert_eq!(current_line_marks(&harness).len(), 1);
    }
}

#[test]
fn code_without_source_marks_no_line_and_offers_disassembly() {
    let mut harness = kernel_at_reset();
    harness.get_by_label_contains("Step by line to reach code that does");
    harness
        .state_mut()
        .live
        .as_mut()
        .expect("session")
        .step_line();
    harness.run_steps(5);
    let (file, line) = harness.state().code_follow.clone().expect("source reached");
    assert!(marks_line(&harness, line as usize));

    let mut harness = kernel_at_reset();
    harness.state_mut().code_follow = Some((file, line));
    harness.run_steps(5);
    harness.get_by_label("The pc has no source here. Showing the last known line.");
    assert!(!marks_line(&harness, line as usize));
    harness.get_by_label("Open Disassembly").click();
    harness.run_steps(5);
    assert!(
        harness
            .query_by_label_contains("The pc has no source here")
            .is_none()
    );
    assert_eq!(harness.state().inspected_instruction(), None);
}
