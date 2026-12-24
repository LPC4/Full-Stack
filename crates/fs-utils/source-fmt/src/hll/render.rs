//! Renders rows into indented lines and records what the layout pass needs to know.

use super::scan::{Role, Row, Tok};
use crate::asm::{self, AsmLine};
use crate::layout::width;
use crate::{FormatError, INDENT};
use hll_to_ir::token::Token;

/// Neighbouring lines in the same group line up their assignment operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AlignGroup {
    Import,
    Const,
    Field,
}

/// One non-blank output line.
#[derive(Debug, Default)]
pub(super) struct Line {
    pub(super) indent: usize,
    pub(super) code: String,
    pub(super) comment: Option<String>,
    pub(super) blank_before: bool,
    /// Sits directly in the file or in an `impl`/`interface` body.
    pub(super) item_level: bool,
    /// Leaves a bracket open for the following lines.
    pub(super) opens: bool,
    /// Starts by closing a bracket from an earlier line.
    pub(super) closes: bool,
    /// Alignment group, and the column of the assignment operator within `code`.
    pub(super) align: Option<(AlignGroup, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Parentheses, square brackets and statement blocks.
    Plain,
    Struct,
    Enum,
    /// `impl` and `interface` bodies.
    Items,
    StructLiteral,
}

struct Frame {
    scope: Scope,
    outer_indent: usize,
    line: u32,
}

pub(super) fn render(rows: &[Row<'_>]) -> Result<Vec<Line>, FormatError> {
    let mut renderer = Renderer::default();
    for (index, row) in rows.iter().enumerate() {
        match row {
            Row::Blank => renderer.blank_before = true,
            Row::Comment(comment) => renderer.push_comment(comment),
            Row::Asm(lines) => renderer.push_asm(lines),
            Row::Code { tokens, comment } => {
                let next = rows[index + 1..].iter().find_map(|row| match row {
                    Row::Code { tokens, .. } => tokens.first(),
                    _ => None,
                });
                renderer.push_code(tokens, comment.clone(), next)?;
            }
        }
    }
    match renderer.stack.last() {
        Some(frame) => Err(FormatError {
            line: frame.line,
            message: "bracket is never closed".to_owned(),
        }),
        None => Ok(renderer.lines),
    }
}

#[derive(Default)]
struct Renderer {
    lines: Vec<Line>,
    stack: Vec<Frame>,
    blank_before: bool,
    /// Extra indentation while a statement continues past its first line.
    continuation: Option<usize>,
}

impl Renderer {
    fn block_indent(&self) -> usize {
        self.stack
            .last()
            .map_or(0, |frame| frame.outer_indent + INDENT)
    }

    fn scope(&self) -> Scope {
        self.stack.last().map_or(Scope::Items, |frame| frame.scope)
    }

    fn push(&mut self, line: Line) {
        self.lines.push(Line {
            blank_before: std::mem::take(&mut self.blank_before),
            ..line
        });
    }

    fn push_comment(&mut self, comment: &str) {
        self.push(Line {
            indent: self.block_indent() + self.continuation.unwrap_or(0),
            comment: Some(comment.to_owned()),
            item_level: self.scope() == Scope::Items,
            ..Line::default()
        });
    }

    fn push_asm(&mut self, lines: &[AsmLine]) {
        for (code, line) in asm::render_statements(lines).into_iter().zip(lines) {
            if asm::is_blank(line) {
                self.blank_before = true;
                continue;
            }
            self.push(Line {
                indent: self.block_indent(),
                code,
                comment: line.comment.clone(),
                ..Line::default()
            });
        }
    }

    fn push_code(
        &mut self,
        tokens: &[Tok<'_>],
        comment: Option<String>,
        next: Option<&Tok<'_>>,
    ) -> Result<(), FormatError> {
        let leading_closers = tokens
            .iter()
            .take_while(|tok| tok.role == Role::Close)
            .count();
        let mut closed_indent = None;
        for closer in &tokens[..leading_closers] {
            closed_indent = Some(self.close(closer)?);
        }

        let continued = self.continuation.is_some() || tokens[0].role == Role::Binary;
        let extra = match closed_indent {
            None if continued => *self.continuation.get_or_insert(INDENT),
            _ => 0,
        };
        let indent = closed_indent.unwrap_or_else(|| self.block_indent() + extra);
        let scope = self.scope();
        let depth = self.stack.len();

        for (index, tok) in tokens.iter().enumerate().skip(leading_closers) {
            match tok.role {
                Role::Open => {
                    let braces = tok.token == Token::LBrace;
                    self.stack.push(Frame {
                        scope: if braces {
                            brace_scope(tokens, index, next)
                        } else {
                            Scope::Plain
                        },
                        // A block belongs to its statement, not to the wrapped condition.
                        outer_indent: if braces { indent - extra } else { indent },
                        line: tok.line,
                    });
                }
                Role::Close => {
                    self.close(tok)?;
                }
                _ => {}
            }
        }

        let opens = self.stack.len() > depth;
        let continues = expects_more(tokens) || next.is_some_and(|tok| tok.role == Role::Binary);
        let (mut code, assign_column) = join_tokens(tokens);
        let ends_in_comma = tokens.last().is_some_and(|tok| tok.role == Role::Comma);
        if ends_in_comma && self.drops_trailing_comma() {
            code.pop();
        }
        self.continuation = (continues && !opens).then(|| {
            self.continuation
                .unwrap_or_else(|| continuation_indent(tokens))
        });

        self.push(Line {
            indent,
            code,
            comment,
            item_level: scope == Scope::Items,
            opens,
            closes: leading_closers > 0,
            align: align_group(tokens, scope).zip(assign_column),
            ..Line::default()
        });
        Ok(())
    }

    fn close(&mut self, closer: &Tok<'_>) -> Result<usize, FormatError> {
        self.stack
            .pop()
            .map(|frame| frame.outer_indent)
            .ok_or_else(|| FormatError {
                line: closer.line,
                message: format!("unmatched `{}`", closer.text),
            })
    }

    // A line break already separates these entries, so commas only belong inside a line.
    fn drops_trailing_comma(&self) -> bool {
        matches!(
            self.scope(),
            Scope::Struct | Scope::Enum | Scope::StructLiteral
        )
    }
}

fn brace_scope(tokens: &[Tok<'_>], brace: usize, next_row: Option<&Tok<'_>>) -> Scope {
    let first_inside = tokens.get(brace + 1).or(next_row);
    if first_inside.is_some_and(|tok| matches!(tok.role, Role::FieldDot | Role::Range)) {
        return Scope::StructLiteral;
    }
    match declaration_keyword(tokens) {
        Some(Token::Struct) => Scope::Struct,
        Some(Token::Enum) => Scope::Enum,
        Some(Token::Impl | Token::Interface) => Scope::Items,
        _ => Scope::Plain,
    }
}

fn declaration_keyword<'t, 'a>(tokens: &'t [Tok<'a>]) -> Option<&'t Token<'a>> {
    tokens
        .iter()
        .map(|tok| &tok.token)
        .find(|token| **token != Token::Export)
}

fn expects_more(tokens: &[Tok<'_>]) -> bool {
    tokens
        .last()
        .is_some_and(|tok| matches!(tok.role, Role::Binary | Role::Assign | Role::Arrow))
}

// A wrapped condition goes one level deeper than the body that follows it.
fn continuation_indent(tokens: &[Tok<'_>]) -> usize {
    let heads_block = tokens
        .iter()
        .find(|tok| tok.role != Role::Close)
        .is_some_and(|tok| matches!(tok.token, Token::If | Token::Else | Token::While));
    if heads_block { 2 * INDENT } else { INDENT }
}

fn align_group(tokens: &[Tok<'_>], scope: Scope) -> Option<AlignGroup> {
    let is_import = tokens.iter().any(|tok| tok.token == Token::Import);
    if is_import && scope == Scope::Items {
        return Some(AlignGroup::Import);
    }
    if scope == Scope::StructLiteral && tokens[0].role == Role::FieldDot {
        return Some(AlignGroup::Field);
    }
    (declaration_keyword(tokens) == Some(&Token::Const)).then_some(AlignGroup::Const)
}

/// Join a row's tokens, also returning the column of its first assignment operator.
fn join_tokens(tokens: &[Tok<'_>]) -> (String, Option<usize>) {
    let mut code = String::new();
    let mut assign_column = None;
    let mut previous: Option<&Tok<'_>> = None;
    for tok in tokens {
        if previous.is_some_and(|previous| needs_space(previous, tok)) {
            code.push(' ');
        }
        if tok.role == Role::Assign && assign_column.is_none() {
            assign_column = Some(width(&code));
        }
        code.push_str(&tok.text);
        previous = Some(tok);
    }
    (code, assign_column)
}

fn needs_space(previous: &Tok<'_>, next: &Tok<'_>) -> bool {
    let opens_brace = previous.token == Token::LBrace;
    let closes_brace = next.token == Token::RBrace;
    if opens_brace || closes_brace {
        return !(opens_brace && closes_brace);
    }
    match (previous.role, next.role) {
        (
            Role::Open
            | Role::Prefix
            | Role::GenericOpen
            | Role::MemberDot
            | Role::FieldDot
            | Role::Range,
            _,
        )
        | (
            _,
            Role::Close
            | Role::Comma
            | Role::Colon
            | Role::Question
            | Role::PointerStar
            | Role::GenericClose
            | Role::MemberDot,
        ) => false,
        (previous, Role::Range) => {
            !matches!(previous, Role::Operand | Role::Close | Role::GenericClose)
        }
        (previous, Role::GenericOpen) => previous == Role::Colon,
        (previous, Role::Open) if next.token != Token::LBrace => !matches!(
            previous,
            Role::Operand | Role::Close | Role::GenericClose | Role::PointerStar
        ),
        _ => true,
    }
}
