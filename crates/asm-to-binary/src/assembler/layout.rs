//! Pass 1: walk typed tokens and compute every label's byte address (section-relative).
//! No bytes are emitted; the symbol table is used by the encode pass.

use super::AssemblerError;
use super::section::SectionKind;
use super::symbol_table::SymbolTable;
use super::token::AsmToken;

/// Result of the layout pass.
pub struct Layout {
    pub symbols: SymbolTable,
    pub section_order: Vec<SectionKind>,
    pub section_sizes: std::collections::HashMap<SectionKind, u64>,
    pub section_alignments: std::collections::HashMap<SectionKind, usize>,
}

/// Walk tokens, assign addresses to labels, return the symbol table.
pub fn compute_layout(tokens: &[AsmToken]) -> Result<Layout, AssemblerError> {
    let mut symbols = SymbolTable::new();
    let mut section_order: Vec<SectionKind> = Vec::new();
    let mut section_sizes: std::collections::HashMap<SectionKind, u64> =
        std::collections::HashMap::new();

    let mut current = SectionKind::Text;
    let mut section_alignments = std::collections::HashMap::new();
    let mut offset: u64 = 0;

    for token in tokens {
        match token {
            AsmToken::Section(kind) => {
                *section_sizes.entry(current.clone()).or_insert(0) = offset;
                if !section_order.contains(kind) {
                    section_order.push(kind.clone());
                }
                offset = *section_sizes.entry(kind.clone()).or_insert(0);
                current = kind.clone();
            }
            AsmToken::Label(name) => {
                if !section_order.contains(&current) {
                    section_order.push(current.clone());
                }
                if !symbols.define(format!("{}@{}", name, current.name()), offset) {
                    // Section-qualified duplicates are tolerated; the unqualified form errors.
                }
                if !symbols.define(name.clone(), offset) {
                    return Err(AssemblerError::new(format!(
                        "duplicate label `{name}` in section `{}`",
                        current.name()
                    )));
                }
            }
            AsmToken::Globl(name) => {
                symbols.mark_global(name.clone());
            }
            AsmToken::Align(n) => {
                let alignment = 1usize
                    .checked_shl(u32::try_from(*n).unwrap_or(u32::MAX))
                    .ok_or_else(|| AssemblerError::new("alignment exponent exceeds host width"))?;
                record_alignment(&mut section_alignments, &current, alignment)?;
                offset = checked_align_up(offset, alignment as u64)?;
            }
            AsmToken::Balign(n) => {
                if *n != 0 && !n.is_power_of_two() {
                    return Err(AssemblerError::new(
                        "byte alignment must be zero or a power of two",
                    ));
                }
                record_alignment(&mut section_alignments, &current, (*n).max(1))?;
                offset = checked_align_up(offset, (*n).max(1) as u64)?;
            }
            other => {
                if let Some(size) = other.fixed_size() {
                    if !section_order.contains(&current) {
                        section_order.push(current.clone());
                    }
                    offset = offset
                        .checked_add(size as u64)
                        .ok_or_else(|| AssemblerError::new("section size overflow"))?;
                }
            }
        }
    }

    *section_sizes.entry(current).or_insert(0) = offset;
    section_order = canonical_section_order(&section_order);
    let mut base = 0u64;
    for (index, kind) in section_order.iter().enumerate() {
        let size = section_sizes.get_mut(kind).expect("section has a size");
        let end = base
            .checked_add(*size)
            .ok_or_else(|| AssemblerError::new("image size overflow"))?;
        let next_alignment = section_order
            .get(index + 1)
            .and_then(|next| section_alignments.get(next))
            .copied()
            .unwrap_or(1);
        let padded = checked_align_up(end, next_alignment as u64)?;
        *size += padded - end;
        base = padded;
    }

    Ok(Layout {
        symbols,
        section_order,
        section_sizes,
        section_alignments,
    })
}

fn canonical_section_order(encountered: &[SectionKind]) -> Vec<SectionKind> {
    let mut ordered = Vec::with_capacity(encountered.len());
    for preferred in [SectionKind::Text, SectionKind::RoData, SectionKind::Data] {
        if encountered.contains(&preferred) {
            ordered.push(preferred);
        }
    }
    ordered.extend(
        encountered
            .iter()
            .filter(|kind| matches!(kind, SectionKind::Custom(_)))
            .cloned(),
    );
    if encountered.contains(&SectionKind::Bss) {
        ordered.push(SectionKind::Bss);
    }
    ordered
}

pub fn checked_align_up(offset: u64, alignment: u64) -> Result<u64, AssemblerError> {
    let alignment = alignment.max(1);
    offset
        .checked_add((alignment - offset % alignment) % alignment)
        .ok_or_else(|| AssemblerError::new("aligned offset overflow"))
}

pub fn combine_alignment(a: usize, b: usize) -> Result<usize, AssemblerError> {
    let (mut x, mut y) = (a.max(1), b.max(1));
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a.max(1) / x)
        .checked_mul(b.max(1))
        .ok_or_else(|| AssemblerError::new("section alignment overflow"))
}

fn record_alignment(
    alignments: &mut std::collections::HashMap<SectionKind, usize>,
    kind: &SectionKind,
    alignment: usize,
) -> Result<(), AssemblerError> {
    let previous = alignments.entry(kind.clone()).or_insert(1);
    *previous = combine_alignment(*previous, alignment)?;
    Ok(())
}
