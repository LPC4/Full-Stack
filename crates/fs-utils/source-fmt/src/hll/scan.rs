//! Splits HLL source into rows of classified tokens, keeping comments and asm bodies.

use crate::FormatError;
use crate::asm::AsmLine;
use crate::layout::normalize_comment;
use hll_to_ir::lexer::Lexer;
use hll_to_ir::token::Token;
use std::borrow::Cow;
use std::ops::Range;

/// How a token binds to its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// A name, literal or type.
    Operand,
    Keyword,
    /// A prefix operator, tight to what follows.
    Prefix,
    Binary,
    Assign,
    Arrow,
    PointerStar,
    GenericOpen,
    GenericClose,
    MemberDot,
    /// The dot that starts `.field = value`.
    FieldDot,
    Range,
    Question,
    Comma,
    Colon,
    Open,
    Close,
    /// A complete one-line `{ ... }` asm body.
    AsmBody,
}

impl Role {
    fn ends_operand(self, token: &Token<'_>) -> bool {
        match self {
            Self::Operand | Self::PointerStar | Self::GenericClose | Self::Question => true,
            Self::Close => !matches!(token, Token::RBrace),
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Tok<'a> {
    pub(super) token: Token<'a>,
    pub(super) text: Cow<'a, str>,
    pub(super) role: Role,
    pub(super) line: u32,
    bytes: Range<usize>,
    spaced_before: bool,
    starts_row: bool,
}

#[derive(Debug)]
pub(super) enum Row<'a> {
    Blank,
    Comment(String),
    Code {
        tokens: Vec<Tok<'a>>,
        comment: Option<String>,
    },
    /// The lines between the braces of a multi-line `asm` block.
    Asm(Vec<AsmLine>),
}

pub(super) fn scan(source: &str) -> Result<Vec<Row<'_>>, FormatError> {
    let lexed = lex(source);
    let mut rows = Vec::new();
    let mut row = RowBuilder::default();
    let mut previous_end = 0;
    let mut index = 0;
    while let Some(tok) = lexed.get(index) {
        let gap = &source[previous_end..tok.bytes.start];
        if let Some(marker) = gap.find(';') {
            row.comment = Some(normalize_comment(&gap[marker..]));
        }
        previous_end = tok.bytes.end;
        index += 1;
        match &tok.token {
            Token::Eof => break,
            Token::StatementTerminator => rows.push(row.finish()),
            Token::Error(message) => {
                return Err(FormatError {
                    line: tok.line,
                    message: message.clone(),
                });
            }
            Token::LBrace if row.ends_with_asm() => {
                let Some(length) = lexed[index..].iter().position(|t| t.token == Token::RBrace)
                else {
                    return Err(FormatError {
                        line: tok.line,
                        message: "unclosed `asm` block".to_owned(),
                    });
                };
                let close = &lexed[index + length];
                let body = &source[tok.bytes.end..close.bytes.start];
                if body.contains('\n') {
                    row.tokens.push(tok.clone());
                    rows.push(row.finish());
                    rows.push(Row::Asm(asm_lines(body)));
                    index += length;
                    previous_end = close.bytes.start;
                } else {
                    row.tokens.push(Tok {
                        text: Cow::Owned(format!("{{ {} }}", body.trim())),
                        role: Role::AsmBody,
                        ..tok.clone()
                    });
                    index += length + 1;
                    previous_end = close.bytes.end;
                }
            }
            _ => row.tokens.push(tok.clone()),
        }
    }
    if !row.is_empty() {
        rows.push(row.finish());
    }
    classify(&mut rows);
    Ok(rows)
}

fn asm_lines(body: &str) -> Vec<AsmLine> {
    let mut lines: Vec<&str> = body.split('\n').collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let blanks = lines.iter().take_while(|l| l.trim().is_empty()).count();
    lines[blanks..].iter().map(|l| AsmLine::parse(l)).collect()
}

#[derive(Default)]
struct RowBuilder<'a> {
    tokens: Vec<Tok<'a>>,
    comment: Option<String>,
}

impl<'a> RowBuilder<'a> {
    fn is_empty(&self) -> bool {
        self.tokens.is_empty() && self.comment.is_none()
    }

    fn ends_with_asm(&self) -> bool {
        self.tokens.last().is_some_and(|t| t.token == Token::Asm)
    }

    fn finish(&mut self) -> Row<'a> {
        let mut tokens = std::mem::take(&mut self.tokens);
        match (tokens.first_mut(), self.comment.take()) {
            (None, None) => Row::Blank,
            (None, Some(comment)) => Row::Comment(comment),
            (Some(first), comment) => {
                first.starts_row = true;
                Row::Code { tokens, comment }
            }
        }
    }
}

// --- Lexing ---

fn lex(source: &str) -> Vec<Tok<'_>> {
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let mut toks: Vec<Tok<'_>> = Vec::new();
    for (token, span) in Lexer::tokenize(source) {
        let start = line_starts[span.line as usize - 1] + span.col as usize - 1;
        let end = start + span.len as usize;
        if token == Token::Gt
            && let Some(minus) = toks.last_mut()
            && minus.token == Token::Minus
            && minus.bytes.end == start
        {
            minus.bytes.end = end;
            minus.text = Cow::Borrowed("->");
            minus.role = Role::Arrow;
            continue;
        }
        let text = match token {
            Token::And => "&&",
            Token::Or => "||",
            Token::Not => "!",
            _ => &source[start..end],
        };
        toks.push(Tok {
            role: context_free_role(&token),
            text: Cow::Borrowed(text),
            token,
            line: span.line,
            spaced_before: source[..start].ends_with(char::is_whitespace),
            bytes: start..end,
            starts_row: false,
        });
    }
    merge_placeholders(source, toks)
}

// `{{NAME}}` is substituted by the benchmark runner before the source is compiled, so it
// must survive as one word.
fn merge_placeholders<'a>(source: &'a str, toks: Vec<Tok<'a>>) -> Vec<Tok<'a>> {
    let mut merged: Vec<Tok<'a>> = Vec::with_capacity(toks.len());
    for tok in toks {
        merged.push(tok);
        let Some(start) = merged.len().checked_sub(5) else {
            continue;
        };
        let bytes = merged[start].bytes.start..merged[merged.len() - 1].bytes.end;
        let is_placeholder = matches!(
            &merged[start..],
            [a, b, name, c, d]
                if a.token == Token::LBrace
                    && b.token == Token::LBrace
                    && matches!(name.token, Token::Ident(_))
                    && c.token == Token::RBrace
                    && d.token == Token::RBrace
                    && bytes.len() == name.bytes.len() + 4
        );
        if is_placeholder {
            merged.truncate(start + 3);
            merged.drain(start..start + 2);
            if let Some(name) = merged.last_mut() {
                name.text = Cow::Borrowed(&source[bytes.clone()]);
                name.bytes = bytes;
            }
        }
    }
    merged
}

fn context_free_role(token: &Token<'_>) -> Role {
    match token {
        Token::Ident(_)
        | Token::Integer(_)
        | Token::HexInteger(_)
        | Token::BinInteger(_)
        | Token::Float(_)
        | Token::String(_)
        | Token::Char(_)
        | Token::True
        | Token::False
        | Token::Null
        | Token::New
        | Token::Fn
        | Token::Import
        | Token::I8
        | Token::I16
        | Token::I32
        | Token::I64
        | Token::U8
        | Token::U16
        | Token::U32
        | Token::U64
        | Token::F32
        | Token::F64
        | Token::Bool => Role::Operand,
        Token::At | Token::Tilde | Token::Dollar | Token::Not => Role::Prefix,
        Token::LParen | Token::LBracket | Token::LBrace => Role::Open,
        Token::RParen | Token::RBracket | Token::RBrace => Role::Close,
        Token::Comma => Role::Comma,
        Token::Colon => Role::Colon,
        Token::Question => Role::Question,
        Token::Dot => Role::MemberDot,
        Token::DotDot | Token::DotDotEq => Role::Range,
        Token::Assign | Token::ColonEqual | Token::CompoundAssign(_) => Role::Assign,
        Token::Plus
        | Token::Minus
        | Token::Star
        | Token::Slash
        | Token::Percent
        | Token::Eq
        | Token::Neq
        | Token::Lt
        | Token::Lte
        | Token::Shl
        | Token::Shr
        | Token::Gt
        | Token::Gte
        | Token::Ampersand
        | Token::Caret
        | Token::Pipe
        | Token::And
        | Token::Or => Role::Binary,
        _ => Role::Keyword,
    }
}

// --- Context-dependent roles ---

// `-`, `*`, `&`, `.`, `<` and `>` mean different things depending on what surrounds them.
fn classify(rows: &mut [Row<'_>]) {
    let mut toks: Vec<&mut Tok<'_>> = rows
        .iter_mut()
        .filter_map(|row| match row {
            Row::Code { tokens, .. } => Some(tokens),
            _ => None,
        })
        .flatten()
        .collect();
    let mut brackets: Vec<Token<'_>> = Vec::new();
    for index in 0..toks.len() {
        let in_parens = matches!(brackets.last(), Some(Token::LParen | Token::LBracket));
        let after_operand = index > 0
            && (in_parens || !toks[index].starts_row)
            && toks[index - 1].role.ends_operand(&toks[index - 1].token);
        let role = match toks[index].token {
            _ if toks[index].role == Role::Arrow => Role::Arrow,
            Token::Minus | Token::Ampersand if !after_operand => Role::Prefix,
            Token::Star if after_operand && is_pointer_star(&toks, index) => Role::PointerStar,
            Token::Dot if !after_operand && !toks[index].starts_member(&toks, index) => {
                Role::FieldDot
            }
            Token::Lt if opens_generics(&toks, index) => {
                if let Some(close) = matching_generic_close(&toks, index) {
                    toks[close].role = Role::GenericClose;
                    Role::GenericOpen
                } else {
                    Role::Binary
                }
            }
            _ => toks[index].role,
        };
        toks[index].role = role;
        match role {
            Role::Open => brackets.push(toks[index].token.clone()),
            Role::Close => {
                brackets.pop();
            }
            _ => {}
        }
    }
}

impl Tok<'_> {
    // `{ ... }.field`: a member access on a braced value.
    fn starts_member(&self, toks: &[&mut Tok<'_>], index: usize) -> bool {
        !self.starts_row && index > 0 && toks[index - 1].token == Token::RBrace
    }
}

fn is_pointer_star(toks: &[&mut Tok<'_>], index: usize) -> bool {
    let spaced = toks[index].spaced_before;
    let Some(next) = toks.get(index + 1).filter(|next| !next.starts_row) else {
        return !spaced;
    };
    match next.role {
        Role::Operand => false,
        Role::Prefix => !spaced,
        Role::Binary if matches!(next.token, Token::Minus | Token::Ampersand) => !spaced,
        Role::Open => next.token != Token::LParen,
        _ => true,
    }
}

fn opens_generics(toks: &[&mut Tok<'_>], index: usize) -> bool {
    index > 0
        && (toks[index - 1].token == Token::Colon
            || (toks[index - 1].role == Role::Operand && !toks[index].spaced_before))
}

/// The token closing the generic list opened at `open`, if everything between is type-like.
fn matching_generic_close(toks: &[&mut Tok<'_>], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, tok) in toks.iter().enumerate().skip(open) {
        match tok.token {
            Token::Lt => depth += 1,
            Token::Gt if tok.role != Role::Arrow => depth -= 1,
            // `>>` closes this list and possibly the one around it.
            Token::Shr => depth = depth.saturating_sub(2),
            Token::Comma
            | Token::Colon
            | Token::Star
            | Token::Plus
            | Token::Dot
            | Token::Dyn
            | Token::LParen
            | Token::RParen
            | Token::LBracket
            | Token::RBracket => {}
            _ if matches!(tok.role, Role::Operand | Role::Arrow) => {}
            _ => return None,
        }
        if depth == 0 {
            return Some(index);
        }
    }
    None
}
