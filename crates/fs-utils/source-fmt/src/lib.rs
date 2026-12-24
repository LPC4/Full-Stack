//! Canonical formatting for HLL (`.hll`) and RISC-V assembly (`.s`) sources.
//!
//! Line breaks stay where the author put them. Indentation, token spacing, blank lines,
//! separators and column alignment are normalized. See the crate README for the rules.

mod asm;
mod hll;
mod layout;

use std::fmt;

/// Spaces per indentation level in both languages.
const INDENT: usize = 4;

/// The languages the formatter understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Hll,
    Assembly,
}

impl Language {
    /// The language of a file extension (without the dot), if it is formattable.
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "hll" => Some(Self::Hll),
            "s" => Some(Self::Assembly),
            _ => None,
        }
    }
}

/// Why a source could not be formatted. The input is left untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    /// 1-based source line.
    pub line: u32,
    pub message: String,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for FormatError {}

/// Format `source`, returning text with `\n` line endings and one final newline.
///
/// # Errors
/// Returns an error when HLL source does not tokenize or its brackets do not balance.
pub fn format_source(language: Language, source: &str) -> Result<String, FormatError> {
    let source = source.replace("\r\n", "\n");
    match language {
        Language::Hll => hll::format(&source),
        Language::Assembly => Ok(asm::format(&source)),
    }
}
