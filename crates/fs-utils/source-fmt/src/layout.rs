//! Column helpers shared by both languages.

/// Display width of ASCII-mostly source text.
pub(crate) fn width(text: &str) -> usize {
    text.chars().count()
}

/// Append spaces until `line` is `column` characters wide.
pub(crate) fn pad_to(line: &mut String, column: usize) {
    let missing = column.saturating_sub(width(line));
    line.extend(std::iter::repeat_n(' ', missing));
}

/// Put one space between a comment marker and the text that follows it.
pub(crate) fn normalize_comment(comment: &str) -> String {
    let comment = comment.trim_end();
    let marker_len = comment.chars().next().map_or(0, char::len_utf8);
    let (marker, text) = comment.split_at(marker_len);
    if text.starts_with(char::is_alphanumeric) {
        format!("{marker} {text}")
    } else {
        comment.to_owned()
    }
}

/// Join lines, collapsing blank runs and dropping leading and trailing blanks.
pub(crate) fn join_lines(lines: impl IntoIterator<Item = String>) -> String {
    let mut out = String::new();
    let mut pending_blank = false;
    for line in lines {
        let line = line.trim_end();
        if line.is_empty() {
            pending_blank = !out.is_empty();
            continue;
        }
        if pending_blank {
            out.push('\n');
            pending_blank = false;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}
