//! Assembly formatting, for `.s` files and for the bodies of HLL `asm` blocks.

use crate::INDENT;
use crate::layout::{join_lines, normalize_comment, pad_to, width};

/// Mnemonics longer than this do not widen the operand column for everyone else.
const MAX_ALIGNED_MNEMONIC: usize = 6;
/// Statements wider than this do not push the file's comment column outward.
const MAX_ALIGNED_CODE: usize = 36;
const TAB_WIDTH: usize = 4;

/// Directives that describe the file or a symbol, written at column 0.
const FILE_DIRECTIVES: &[&str] = &[
    ".attribute",
    ".bss",
    ".data",
    ".equ",
    ".extern",
    ".file",
    ".global",
    ".globl",
    ".option",
    ".rodata",
    ".section",
    ".set",
    ".text",
];

/// One line of assembly, split into its columns.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AsmLine {
    label: Option<String>,
    mnemonic: Option<String>,
    operands: Vec<String>,
    pub(crate) comment: Option<String>,
    source_indent: usize,
}

impl AsmLine {
    pub(crate) fn parse(raw: &str) -> Self {
        let source_indent = raw
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { TAB_WIDTH } else { 1 })
            .sum();
        let (code, comment) = split_comment(raw.trim());
        let (label, statement) = split_label(code.trim());
        let (mnemonic, operands) = statement
            .split_once(char::is_whitespace)
            .unwrap_or((statement, ""));
        Self {
            label: label.map(str::to_owned),
            mnemonic: (!mnemonic.is_empty()).then(|| mnemonic.to_owned()),
            operands: split_operands(operands),
            comment: comment.map(normalize_comment),
            source_indent,
        }
    }

    fn has_code(&self) -> bool {
        self.label.is_some() || self.mnemonic.is_some()
    }

    fn is_comment_only(&self) -> bool {
        !self.has_code() && self.comment.is_some()
    }

    fn instruction(&self) -> Option<&str> {
        self.mnemonic.as_deref().filter(|m| !m.starts_with('.'))
    }

    fn is_file_directive(&self) -> bool {
        self.mnemonic
            .as_deref()
            .is_some_and(|m| FILE_DIRECTIVES.contains(&m))
    }
}

/// Format a whole `.s` file.
pub(crate) fn format(source: &str) -> String {
    let lines: Vec<AsmLine> = source.lines().map(AsmLine::parse).collect();
    let mut rendered: Vec<String> = render_statements(&lines)
        .into_iter()
        .zip(&lines)
        .map(|(code, line)| {
            let at_margin = line.label.is_some() || line.is_file_directive() || !line.has_code();
            if at_margin {
                code
            } else {
                format!("{}{code}", " ".repeat(INDENT))
            }
        })
        .collect();

    let comment_column = lines
        .iter()
        .zip(&rendered)
        .filter(|(line, _)| line.has_code() && line.comment.is_some())
        .map(|(_, code)| width(code))
        .filter(|&code_width| code_width <= MAX_ALIGNED_CODE)
        .max()
        .map_or(0, |widest| widest + 2);

    let mut follows_trailing_comment = false;
    for (line, out) in lines.iter().zip(&mut rendered) {
        let Some(comment) = &line.comment else {
            follows_trailing_comment = false;
            continue;
        };
        if line.has_code() {
            follows_trailing_comment = true;
            let column = comment_column.max(width(out) + 2);
            pad_to(out, column);
        } else if follows_trailing_comment && line.source_indent >= 3 * INDENT {
            // The previous line's trailing comment wraps onto this one.
            pad_to(out, comment_column);
        } else {
            follows_trailing_comment = false;
            pad_to(out, if line.source_indent > 0 { INDENT } else { 0 });
        }
        out.push_str(comment);
    }
    join_lines(rendered)
}

/// Render each line's label and statement, without indentation or comment, with operands
/// aligned across the whole slice.
pub(crate) fn render_statements(lines: &[AsmLine]) -> Vec<String> {
    let mnemonic_width = lines
        .iter()
        .filter(|line| !line.operands.is_empty())
        .filter_map(AsmLine::instruction)
        .map(width)
        .filter(|&mnemonic| mnemonic <= MAX_ALIGNED_MNEMONIC)
        .max()
        .unwrap_or(0);
    let first_operand_widths = first_operand_columns(lines);
    lines
        .iter()
        .zip(first_operand_widths)
        .map(|(line, first_operand_width)| {
            render_statement(line, mnemonic_width, first_operand_width)
        })
        .collect()
}

// Consecutive uses of one instruction (register save/restore tables) line up their second
// operand; every other line gets its natural width.
fn first_operand_columns(lines: &[AsmLine]) -> Vec<usize> {
    let run_key = |line: &AsmLine| {
        line.instruction()
            .filter(|_| line.operands.len() == 2)
            .map(str::to_owned)
    };
    let mut columns = Vec::with_capacity(lines.len());
    for run in lines.chunk_by(|a, b| run_key(a).is_some() && run_key(a) == run_key(b)) {
        let widest = run
            .iter()
            .filter_map(|line| line.operands.first())
            .map(|operand| width(operand))
            .max()
            .unwrap_or(0);
        columns.extend(std::iter::repeat_n(widest, run.len()));
    }
    columns
}

fn render_statement(line: &AsmLine, mnemonic_width: usize, first_operand_width: usize) -> String {
    let mut out = line.label.clone().unwrap_or_default();
    let Some(mnemonic) = &line.mnemonic else {
        return out;
    };
    if !out.is_empty() {
        out.push(' ');
    }
    let statement_start = width(&out);
    out.push_str(mnemonic);
    let Some((first, rest)) = line.operands.split_first() else {
        return out;
    };
    if line.instruction().is_some() {
        pad_to(&mut out, statement_start + mnemonic_width);
    }
    out.push(' ');
    let operands_start = width(&out);
    out.push_str(first);
    if let Some((second, rest)) = rest.split_first() {
        out.push(',');
        if line.instruction().is_some() {
            pad_to(&mut out, operands_start + first_operand_width + 1);
        }
        out.push(' ');
        out.push_str(second);
        for operand in rest {
            out.push_str(", ");
            out.push_str(operand);
        }
    }
    out
}

/// Calls `visit` with every byte offset and character outside quoted text, until it
/// returns `Some`.
fn scan_unquoted<T>(text: &str, mut visit: impl FnMut(usize, char) -> Option<T>) -> Option<T> {
    let mut quote = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
        } else if matches!(c, '"' | '\'') {
            quote = Some(c);
        } else if let Some(found) = visit(index, c) {
            return Some(found);
        }
    }
    None
}

fn split_comment(text: &str) -> (&str, Option<&str>) {
    match scan_unquoted(text, |index, c| matches!(c, '#' | ';').then_some(index)) {
        Some(index) => (&text[..index], Some(&text[index..])),
        None => (text, None),
    }
}

fn split_label(code: &str) -> (Option<&str>, &str) {
    let Some(colon) = code.find(':') else {
        return (None, code);
    };
    let is_label = colon > 0
        && code[..colon]
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$'));
    if is_label {
        (Some(&code[..=colon]), code[colon + 1..].trim())
    } else {
        (None, code)
    }
}

fn split_operands(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let mut operands = Vec::new();
    let mut start = 0;
    scan_unquoted(text, |index, c| {
        if c == ',' {
            operands.push(text[start..index].trim().to_owned());
            start = index + 1;
        }
        None::<()>
    });
    operands.push(text[start..].trim().to_owned());
    operands
}

/// True for a blank line, which separates groups of statements.
pub(crate) fn is_blank(line: &AsmLine) -> bool {
    !line.has_code() && !line.is_comment_only()
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn aligns_operands_and_trailing_comments() {
        let source =
            "_start:\n\tli a0,5 # n\n\taddi  sp, sp,-32   #reserve\nfact:  # entry\n\tret\n";
        let expected = "\
_start:
    li   a0, 5        # n
    addi sp, sp, -32  # reserve
fact:                 # entry
    ret
";
        assert_eq!(format(source), expected);
        assert_eq!(format(expected), expected);
    }

    #[test]
    fn keeps_quoted_text_and_wrapped_comments() {
        let source =
            "msg:\n  .asciz \"a, #b;  c\"  # text\n                 # wraps\n\n\n  li t0, '#'\n\n";
        let expected = "\
msg:
    .asciz \"a, #b;  c\"  # text
                        # wraps

    li t0, '#'
";
        assert_eq!(format(source), expected);
    }

    #[test]
    fn lines_up_register_save_tables() {
        let source = "\tsd x9, 72(sp)\n\tsd x10, 80(sp)\n\tcall f\n\tecall\n";
        let expected = "    sd   x9,  72(sp)\n    sd   x10, 80(sp)\n    call f\n    ecall\n";
        assert_eq!(format(source), expected);
    }

    #[test]
    fn file_directives_sit_at_the_margin_and_data_is_indented() {
        let source = "  .section .text\n\t.globl main\nbuf:\n.space 8\n";
        let expected = ".section .text\n.globl main\nbuf:\n    .space 8\n";
        assert_eq!(format(source), expected);
    }
}
