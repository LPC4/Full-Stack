//! Decides blank lines between items and aligns neighbouring lines into columns.

use super::render::{AlignGroup, Line};
use crate::layout::{join_lines, pad_to, width};

pub(super) fn arrange(mut lines: Vec<Line>) -> String {
    let blanks: Vec<bool> = (0..lines.len()).map(|i| wants_blank(&lines, i)).collect();
    for (line, blank) in lines.iter_mut().zip(blanks) {
        line.blank_before = blank;
    }
    align_assignments(&mut lines);
    join_lines(render_with_comments(&lines))
}

// --- Blank lines ---

fn wants_blank(lines: &[Line], index: usize) -> bool {
    let line = &lines[index];
    let Some(previous) = index.checked_sub(1).map(|i| &lines[i]) else {
        return false;
    };
    if previous.opens || line.closes {
        return false;
    }
    if !(line.item_level && previous.item_level) {
        return line.blank_before;
    }
    if previous.closes || line.is_section_header() {
        return true;
    }
    if previous.is_comment() {
        let separates_header = index == leading_comments(lines) && line.is_import();
        let separates_section = previous.is_section_header() && !line.is_comment();
        return line.blank_before || separates_header || separates_section;
    }
    let item = documented_item(lines, index);
    let starts_block = item.is_some_and(|item| item.opens);
    let ends_imports = previous.is_import() && !item.is_some_and(Line::is_import);
    line.blank_before || starts_block || ends_imports
}

fn leading_comments(lines: &[Line]) -> usize {
    lines.iter().take_while(|line| line.is_comment()).count()
}

/// The code line at `index`, or the one its comment block is attached to.
fn documented_item(lines: &[Line], index: usize) -> Option<&Line> {
    let comments = lines[index..]
        .iter()
        .take_while(|line| line.is_comment())
        .count();
    let detached = lines[index + 1..]
        .iter()
        .take(comments)
        .any(|line| line.blank_before);
    lines.get(index + comments).filter(|_| !detached)
}

impl Line {
    fn is_comment(&self) -> bool {
        self.code.is_empty()
    }

    fn is_section_header(&self) -> bool {
        self.is_comment()
            && self
                .comment
                .as_deref()
                .is_some_and(|comment| comment.starts_with("; ---"))
    }

    fn is_import(&self) -> bool {
        matches!(self.align, Some((AlignGroup::Import, _)))
    }
}

// --- Columns ---

fn align_assignments(lines: &mut [Line]) {
    let group = |line: &Line| line.align.map(|(group, _)| (group, line.indent));
    for run in lines.chunk_by_mut(|a, b| !b.blank_before && group(a) == group(b)) {
        let Some(widest) = run.iter().filter_map(|l| l.align).map(|(_, col)| col).max() else {
            continue;
        };
        for line in run {
            if let Some((_, column)) = line.align {
                let (at, _) = line
                    .code
                    .char_indices()
                    .nth(column)
                    .unwrap_or((line.code.len(), ' '));
                line.code.insert_str(at, &" ".repeat(widest - column));
            }
        }
    }
}

fn render_with_comments(lines: &[Line]) -> Vec<String> {
    let trailing = |line: &Line| !line.is_comment() && line.comment.is_some();
    let mut rendered = Vec::with_capacity(lines.len());
    for run in
        lines.chunk_by(|a, b| !b.blank_before && trailing(a) && trailing(b) && a.indent == b.indent)
    {
        let widest = run.iter().map(|line| width(&line.code)).max().unwrap_or(0);
        for line in run {
            if line.blank_before {
                rendered.push(String::new());
            }
            let mut text = " ".repeat(line.indent);
            text.push_str(&line.code);
            if let Some(comment) = &line.comment {
                if trailing(line) {
                    pad_to(&mut text, line.indent + widest + 2);
                }
                text.push_str(comment);
            }
            rendered.push(text);
        }
    }
    rendered
}
