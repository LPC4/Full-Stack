//! HLL formatting: scan into rows, render each row, then settle blank lines and columns.

mod layout;
mod render;
mod scan;

use crate::FormatError;
use hll_to_ir::lexer::Lexer;
use hll_to_ir::token::Token;

pub(crate) fn format(source: &str) -> Result<String, FormatError> {
    let rows = scan::scan(source)?;
    let lines = render::render(&rows)?;
    let formatted = layout::arrange(lines);
    ensure_same_tokens(source, &formatted)?;
    Ok(formatted)
}

// Formatting may only touch whitespace, separators and operator spelling. Anything else is
// a formatter bug, and must not reach the user's file.
fn ensure_same_tokens(before: &str, after: &str) -> Result<(), FormatError> {
    let before = significant_tokens(before);
    let after = significant_tokens(after);
    let mismatch = before
        .iter()
        .zip(&after)
        .find(|((old, _), (new, _))| old != new)
        .map(|((_, line), _)| *line);
    let line = match mismatch {
        Some(line) => line,
        None if before.len() == after.len() => return Ok(()),
        None => before.last().map_or(1, |(_, line)| *line),
    };
    Err(FormatError {
        line,
        message: "formatting would change the program; this is a formatter bug".to_owned(),
    })
}

fn significant_tokens(source: &str) -> Vec<(Token<'_>, u32)> {
    Lexer::tokenize(source)
        .into_iter()
        .filter(|(token, _)| !matches!(token, Token::StatementTerminator | Token::Comma))
        .map(|(token, span)| match token {
            // Only asm bodies may hold unlexable text, and the message embeds an offset.
            Token::Error(_) => (Token::Error(String::new()), span.line),
            token => (token, span.line),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::format;

    #[track_caller]
    fn check(source: &str, expected: &str) {
        let formatted = format(source).expect("source formats");
        assert_eq!(formatted, expected);
        assert_eq!(format(expected).expect("output formats"), expected);
    }

    #[test]
    fn aligns_imports_and_separates_them_from_code() {
        check(
            "; Header.\npages        := import(\"pages\")\naddress_space := import(\"space\")\nconst A = 1\nconst LONG   = 2\n",
            "\
; Header.

pages         := import(\"pages\")
address_space := import(\"space\")

const A    = 1
const LONG = 2
",
        );
    }

    #[test]
    fn separates_functions_and_trims_block_edges() {
        check(
            "; --- State ---\nx: i32 = 0\n; Doc.\na: () {\n\n\tb()\n\n\n\tb()\n\n}\nb: () {}\nc: () {\n}\n; --- End ---\n",
            "\
; --- State ---

x: i32 = 0

; Doc.
a: () {
    b()

    b()
}

b: () {}

c: () {
}

; --- End ---
",
        );
    }

    #[test]
    fn drops_redundant_trailing_commas() {
        check(
            "struct P {\n a: i32,\n b: Vec<u8>*, ; note\n}\n\nenum E {\n A(i32),\n B,\n}\n\nf: () -> P {\n return {\n .a = 1,\n .bee = 2,\n }\n}\n",
            "\
struct P {
    a: i32
    b: Vec<u8>*  ; note
}

enum E {
    A(i32)
    B
}

f: () -> P {
    return {
        .a   = 1
        .bee = 2
    }
}
",
        );
    }

    #[test]
    fn spaces_operators_by_role() {
        check(
            "f: <T:A+B>(p:u8*,n:i64)->i64{\n    x:=max<i32>( a*b , -1 )+@p\n    y: u64* = (p+n) as u64*\n    z := v[ 0 .. n ]and not w or(q&1)==0\n    s := { .a=1,.. }\n    if a<b { return -x }\n    return a -b\n}\n",
            "\
f: <T: A + B>(p: u8*, n: i64) -> i64 {
    x := max<i32>(a * b, -1) + @p
    y: u64* = (p + n) as u64*
    z := v[0..n] && !w || (q & 1) == 0
    s := { .a = 1, .. }
    if a < b { return -x }
    return a - b
}
",
        );
    }

    #[test]
    fn keeps_nested_generics_and_placeholders_tight() {
        check(
            "a: Box<Box<i32>>* = new(Box<Box<i32>>)\nn: i64 = 18+{{N}}\n",
            "a: Box<Box<i32>>* = new(Box<Box<i32>>)\nn: i64 = 18 + {{N}}\n",
        );
    }

    #[test]
    fn indents_continuation_lines() {
        check(
            "f: () {\n if a or\n    b {\n  g(\n  1,\n  2,\n  )\n }\n return a and\n b\n}\n",
            "\
f: () {
    if a ||
            b {
        g(
            1,
            2,
        )
    }
    return a &&
        b
}
",
        );
    }

    #[test]
    fn match_arms_may_start_with_a_negative_literal() {
        check(
            "f: () {\n x := match y {\n 1 -> a\n -1 -> b\n _ -> -1\n }\n}\n",
            "\
f: () {
    x := match y {
        1 -> a
        -1 -> b
        _ -> -1
    }
}
",
        );
    }

    #[test]
    fn formats_inline_assembly() {
        check(
            "f: () {\n asm {wfi}\n asm {\n  li t0, 3 ; three\n  andi t0,t0,1\n }\n}\n",
            "\
f: () {
    asm { wfi }
    asm {
        li   t0, 3  ; three
        andi t0, t0, 1
    }
}
",
        );
    }

    #[test]
    fn aligns_neighbouring_trailing_comments() {
        check(
            "a := 1 ;one\nlong := 22   ; two\n",
            "a := 1      ; one\nlong := 22  ; two\n",
        );
    }

    #[test]
    fn rejects_unlexable_and_unbalanced_source() {
        assert_eq!(format("a := 1\nb := #\n").expect_err("rejected").line, 2);
        assert_eq!(format("f: () {\n}\n}\n").expect_err("rejected").line, 3);
        assert!(format("f: () {\n").is_err());
    }
}
