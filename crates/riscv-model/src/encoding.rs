use super::{
    ATOMIC_SPECS, BASE_INTEGER_SPECS, DecodeError, DecodedInstruction, DecodedOperands,
    EncodingError, FLOATING_SPECS, InstructionFormat, InstructionId, InstructionSpec, IntReg,
    REGISTER_REGISTER_SPECS, UPPER_IMMEDIATE_SPECS,
};

pub fn instruction_spec(id: InstructionId) -> Option<&'static InstructionSpec> {
    instruction_specs().find(|spec| spec.id == id)
}

pub fn instruction_specs() -> impl Iterator<Item = &'static InstructionSpec> {
    UPPER_IMMEDIATE_SPECS
        .iter()
        .chain(REGISTER_REGISTER_SPECS)
        .chain(BASE_INTEGER_SPECS)
        .chain(ATOMIC_SPECS)
        .chain(FLOATING_SPECS)
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_instruction(word: u32) -> Result<DecodedInstruction, DecodeError> {
    match word & 0x7f {
        0x17 | 0x37 => decode_upper_immediate(word),
        0x33 | 0x3b => decode_register_register(word),
        0x2f => decode_atomic(word),
        0x07 | 0x27 | 0x43 | 0x47 | 0x4b | 0x4f | 0x53 => decode_floating(word),
        _ => decode_base_integer(word),
    }
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant identifies an instruction outside this family"
)]
pub fn encode_register_register(
    id: InstructionId,
    rd: IntReg,
    rs1: IntReg,
    rs2: IntReg,
) -> Result<u32, EncodingError> {
    let Some(spec) = REGISTER_REGISTER_SPECS.iter().find(|spec| spec.id == id) else {
        return Err(EncodingError::UnsupportedInstruction(id));
    };
    Ok(spec.match_bits
        | (u32::from(rs2.number()) << 20)
        | (u32::from(rs1.number()) << 15)
        | (u32::from(rd.number()) << 7))
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_register_register(word: u32) -> Result<DecodedInstruction, DecodeError> {
    let Some(spec) = REGISTER_REGISTER_SPECS
        .iter()
        .find(|spec| word & spec.mask == spec.match_bits)
    else {
        return Err(DecodeError::UnsupportedEncoding(word));
    };
    Ok(DecodedInstruction {
        id: spec.id,
        operands: DecodedOperands::RegisterRegister {
            rd: IntReg(((word >> 7) & 0x1f) as u8),
            rs1: IntReg(((word >> 15) & 0x1f) as u8),
            rs2: IntReg(((word >> 20) & 0x1f) as u8),
        },
    })
}

pub fn register_register_instruction(
    format: InstructionFormat,
    funct3: u8,
    funct7: u8,
) -> Option<InstructionId> {
    REGISTER_REGISTER_SPECS
        .iter()
        .find(|spec| {
            spec.format == format
                && ((spec.match_bits >> 12) & 0x7) == u32::from(funct3)
                && ((spec.match_bits >> 25) & 0x7f) == u32::from(funct7)
        })
        .map(|spec| spec.id)
}

fn validate_immediate(
    id: InstructionId,
    value: i32,
    minimum: i32,
    maximum: i32,
) -> Result<(), EncodingError> {
    if (minimum..=maximum).contains(&value) {
        Ok(())
    } else {
        Err(EncodingError::ImmediateOutOfRange {
            id,
            value,
            minimum,
            maximum,
        })
    }
}

#[expect(
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    reason = "error variants identify invalid operands or an instruction outside this family"
)]
pub fn encode_base_integer(
    id: InstructionId,
    operands: DecodedOperands,
) -> Result<u32, EncodingError> {
    let Some(spec) = BASE_INTEGER_SPECS.iter().find(|spec| spec.id == id) else {
        return Err(EncodingError::UnsupportedInstruction(id));
    };
    match (spec.format, operands) {
        (
            InstructionFormat::Immediate
            | InstructionFormat::ImmediateWord
            | InstructionFormat::Load
            | InstructionFormat::JumpRegister,
            DecodedOperands::Immediate { rd, rs1, immediate },
        ) => {
            validate_immediate(id, immediate, -2048, 2047)?;
            Ok(spec.match_bits
                | ((immediate.cast_unsigned() & 0xfff) << 20)
                | (u32::from(rs1.number()) << 15)
                | (u32::from(rd.number()) << 7))
        }
        (
            InstructionFormat::ShiftImmediate | InstructionFormat::ShiftImmediateWord,
            DecodedOperands::Immediate { rd, rs1, immediate },
        ) => {
            let maximum = if spec.format == InstructionFormat::ShiftImmediate {
                63
            } else {
                31
            };
            validate_immediate(id, immediate, 0, maximum)?;
            Ok(spec.match_bits
                | (immediate.cast_unsigned() << 20)
                | (u32::from(rs1.number()) << 15)
                | (u32::from(rd.number()) << 7))
        }
        (
            InstructionFormat::Store,
            DecodedOperands::Store {
                rs1,
                rs2,
                immediate,
            },
        ) => {
            validate_immediate(id, immediate, -2048, 2047)?;
            let immediate = immediate.cast_unsigned() & 0xfff;
            Ok(spec.match_bits
                | ((immediate >> 5) << 25)
                | (u32::from(rs2.number()) << 20)
                | (u32::from(rs1.number()) << 15)
                | ((immediate & 0x1f) << 7))
        }
        (InstructionFormat::Branch, DecodedOperands::Branch { rs1, rs2, offset }) => {
            validate_immediate(id, offset, -4096, 4094)?;
            if offset & 1 != 0 {
                return Err(EncodingError::MisalignedImmediate {
                    id,
                    value: offset,
                    alignment: 2,
                });
            }
            let immediate = offset.cast_unsigned();
            Ok(spec.match_bits
                | ((immediate & 0x1000) << 19)
                | ((immediate & 0x07e0) << 20)
                | (u32::from(rs2.number()) << 20)
                | (u32::from(rs1.number()) << 15)
                | ((immediate & 0x001e) << 7)
                | ((immediate & 0x0800) >> 4))
        }
        (InstructionFormat::Jump, DecodedOperands::Jump { rd, offset }) => {
            validate_immediate(id, offset, -1_048_576, 1_048_574)?;
            if offset & 1 != 0 {
                return Err(EncodingError::MisalignedImmediate {
                    id,
                    value: offset,
                    alignment: 2,
                });
            }
            let immediate = offset.cast_unsigned();
            Ok(spec.match_bits
                | ((immediate & 0x10_0000) << 11)
                | ((immediate & 0x0000_07fe) << 20)
                | ((immediate & 0x0000_0800) << 9)
                | (immediate & 0x0f_f000)
                | (u32::from(rd.number()) << 7))
        }
        (
            InstructionFormat::Fence,
            DecodedOperands::Fence {
                fm,
                predecessor,
                successor,
            },
        ) => {
            for (field, value) in [
                ("fm", fm),
                ("predecessor", predecessor),
                ("successor", successor),
            ] {
                if value > 0xf {
                    return Err(EncodingError::FieldOutOfRange {
                        id,
                        field,
                        value: u32::from(value),
                        maximum: 0xf,
                    });
                }
            }
            Ok(spec.match_bits
                | (u32::from(fm) << 28)
                | (u32::from(predecessor) << 24)
                | (u32::from(successor) << 20))
        }
        (
            InstructionFormat::CsrRegister | InstructionFormat::CsrImmediate,
            DecodedOperands::Csr { rd, source, csr },
        ) => {
            if csr > 0xfff {
                return Err(EncodingError::FieldOutOfRange {
                    id,
                    field: "csr",
                    value: u32::from(csr),
                    maximum: 0xfff,
                });
            }
            if source > 31 {
                return Err(EncodingError::FieldOutOfRange {
                    id,
                    field: "source",
                    value: u32::from(source),
                    maximum: 31,
                });
            }
            Ok(spec.match_bits
                | (u32::from(csr) << 20)
                | (u32::from(source) << 15)
                | (u32::from(rd.number()) << 7))
        }
        (InstructionFormat::FenceI | InstructionFormat::System, DecodedOperands::None) => {
            Ok(spec.match_bits)
        }
        _ => Err(EncodingError::UnsupportedInstruction(id)),
    }
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_base_integer(word: u32) -> Result<DecodedInstruction, DecodeError> {
    let Some(spec) = BASE_INTEGER_SPECS
        .iter()
        .find(|spec| word & spec.mask == spec.match_bits)
    else {
        return Err(DecodeError::UnsupportedEncoding(word));
    };
    let rd = IntReg(((word >> 7) & 0x1f) as u8);
    let rs1 = IntReg(((word >> 15) & 0x1f) as u8);
    let rs2 = IntReg(((word >> 20) & 0x1f) as u8);
    let operands = match spec.format {
        InstructionFormat::Immediate
        | InstructionFormat::ImmediateWord
        | InstructionFormat::Load
        | InstructionFormat::JumpRegister => DecodedOperands::Immediate {
            rd,
            rs1,
            immediate: sign_extend(word >> 20, 12),
        },
        InstructionFormat::ShiftImmediate => DecodedOperands::Immediate {
            rd,
            rs1,
            immediate: ((word >> 20) & 0x3f).cast_signed(),
        },
        InstructionFormat::ShiftImmediateWord => DecodedOperands::Immediate {
            rd,
            rs1,
            immediate: ((word >> 20) & 0x1f).cast_signed(),
        },
        InstructionFormat::Store => {
            let immediate = ((word >> 25) << 5) | ((word >> 7) & 0x1f);
            DecodedOperands::Store {
                rs1,
                rs2,
                immediate: sign_extend(immediate, 12),
            }
        }
        InstructionFormat::Branch => {
            let immediate = ((word >> 31) << 12)
                | (((word >> 7) & 1) << 11)
                | (((word >> 25) & 0x3f) << 5)
                | (((word >> 8) & 0xf) << 1);
            DecodedOperands::Branch {
                rs1,
                rs2,
                offset: sign_extend(immediate, 13),
            }
        }
        InstructionFormat::Jump => {
            let immediate = ((word >> 31) << 20)
                | (((word >> 12) & 0xff) << 12)
                | (((word >> 20) & 1) << 11)
                | (((word >> 21) & 0x3ff) << 1);
            DecodedOperands::Jump {
                rd,
                offset: sign_extend(immediate, 21),
            }
        }
        InstructionFormat::Fence => DecodedOperands::Fence {
            fm: ((word >> 28) & 0xf) as u8,
            predecessor: ((word >> 24) & 0xf) as u8,
            successor: ((word >> 20) & 0xf) as u8,
        },
        InstructionFormat::CsrRegister | InstructionFormat::CsrImmediate => DecodedOperands::Csr {
            rd,
            source: rs1.number(),
            csr: ((word >> 20) & 0xfff) as u16,
        },
        InstructionFormat::FenceI | InstructionFormat::System => DecodedOperands::None,
        InstructionFormat::UpperImmediate
        | InstructionFormat::RegisterRegister
        | InstructionFormat::RegisterRegisterWord
        | InstructionFormat::Atomic
        | InstructionFormat::FloatingLoad
        | InstructionFormat::FloatingStore
        | InstructionFormat::FloatingOp
        | InstructionFormat::FloatingFused => {
            return Err(DecodeError::UnsupportedEncoding(word));
        }
    };
    Ok(DecodedInstruction {
        id: spec.id,
        operands,
    })
}

#[expect(
    clippy::missing_errors_doc,
    reason = "error variants identify invalid operands or an instruction outside this family"
)]
pub fn encode_atomic(
    id: InstructionId,
    rd: IntReg,
    rs1: IntReg,
    rs2: IntReg,
    acquire: bool,
    release: bool,
) -> Result<u32, EncodingError> {
    let Some(spec) = ATOMIC_SPECS.iter().find(|spec| spec.id == id) else {
        return Err(EncodingError::UnsupportedInstruction(id));
    };
    if matches!(id, InstructionId::LrW | InstructionId::LrD) && rs2.number() != 0 {
        return Err(EncodingError::FieldOutOfRange {
            id,
            field: "rs2",
            value: u32::from(rs2.number()),
            maximum: 0,
        });
    }
    Ok(spec.match_bits
        | (u32::from(acquire) << 26)
        | (u32::from(release) << 25)
        | (u32::from(rs2.number()) << 20)
        | (u32::from(rs1.number()) << 15)
        | (u32::from(rd.number()) << 7))
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_atomic(word: u32) -> Result<DecodedInstruction, DecodeError> {
    let Some(spec) = ATOMIC_SPECS
        .iter()
        .find(|spec| word & spec.mask == spec.match_bits)
    else {
        return Err(DecodeError::UnsupportedEncoding(word));
    };
    Ok(DecodedInstruction {
        id: spec.id,
        operands: DecodedOperands::Atomic {
            rd: IntReg(((word >> 7) & 0x1f) as u8),
            rs1: IntReg(((word >> 15) & 0x1f) as u8),
            rs2: IntReg(((word >> 20) & 0x1f) as u8),
            acquire: word & (1 << 26) != 0,
            release: word & (1 << 25) != 0,
        },
    })
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the raw fields mirror the largest supported floating-point encoding"
)]
pub fn encode_floating(
    id: InstructionId,
    rd: u8,
    rs1: u8,
    rs2: u8,
    rs3: u8,
    rounding_mode: u8,
    immediate: i32,
) -> Result<u32, EncodingError> {
    let Some(spec) = FLOATING_SPECS.iter().find(|spec| spec.id == id) else {
        return Err(EncodingError::UnsupportedInstruction(id));
    };
    for (field, value) in [("rd", rd), ("rs1", rs1), ("rs2", rs2), ("rs3", rs3)] {
        if value > 31 {
            return Err(EncodingError::FieldOutOfRange {
                id,
                field,
                value: u32::from(value),
                maximum: 31,
            });
        }
    }
    match spec.format {
        InstructionFormat::FloatingLoad => {
            validate_immediate(id, immediate, -2048, 2047)?;
            Ok(spec.match_bits
                | ((immediate.cast_unsigned() & 0xfff) << 20)
                | (u32::from(rs1) << 15)
                | (u32::from(rd) << 7))
        }
        InstructionFormat::FloatingStore => {
            validate_immediate(id, immediate, -2048, 2047)?;
            let immediate = immediate.cast_unsigned() & 0xfff;
            Ok(spec.match_bits
                | ((immediate >> 5) << 25)
                | (u32::from(rs2) << 20)
                | (u32::from(rs1) << 15)
                | ((immediate & 0x1f) << 7))
        }
        InstructionFormat::FloatingOp | InstructionFormat::FloatingFused => {
            let fixed_rounding_mode = spec.mask & 0x7000 != 0;
            if fixed_rounding_mode {
                let expected = ((spec.match_bits >> 12) & 0x7) as u8;
                if rounding_mode != expected {
                    return Err(EncodingError::FieldOutOfRange {
                        id,
                        field: "rounding_mode",
                        value: u32::from(rounding_mode),
                        maximum: u32::from(expected),
                    });
                }
            } else if !(rounding_mode <= 4 || rounding_mode == 7) {
                return Err(EncodingError::FieldOutOfRange {
                    id,
                    field: "rounding_mode",
                    value: u32::from(rounding_mode),
                    maximum: 7,
                });
            }
            let mut word = spec.match_bits | (u32::from(rs1) << 15) | (u32::from(rd) << 7);
            if !fixed_rounding_mode {
                word |= u32::from(rounding_mode) << 12;
            }
            if spec.mask & 0x01f0_0000 == 0 {
                word |= u32::from(rs2) << 20;
            }
            if spec.format == InstructionFormat::FloatingFused {
                word |= u32::from(rs3) << 27;
            }
            Ok(word)
        }
        _ => Err(EncodingError::UnsupportedInstruction(id)),
    }
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_floating(word: u32) -> Result<DecodedInstruction, DecodeError> {
    let Some(spec) = FLOATING_SPECS
        .iter()
        .find(|spec| word & spec.mask == spec.match_bits)
    else {
        return Err(DecodeError::UnsupportedEncoding(word));
    };
    let rounding_mode = ((word >> 12) & 0x7) as u8;
    if spec.mask & 0x7000 == 0 && !(rounding_mode <= 4 || rounding_mode == 7) {
        return Err(DecodeError::UnsupportedEncoding(word));
    }
    let immediate = match spec.format {
        InstructionFormat::FloatingLoad => sign_extend(word >> 20, 12),
        InstructionFormat::FloatingStore => {
            sign_extend(((word >> 25) << 5) | ((word >> 7) & 0x1f), 12)
        }
        _ => 0,
    };
    Ok(DecodedInstruction {
        id: spec.id,
        operands: DecodedOperands::Floating {
            rd: ((word >> 7) & 0x1f) as u8,
            rs1: ((word >> 15) & 0x1f) as u8,
            rs2: ((word >> 20) & 0x1f) as u8,
            rs3: ((word >> 27) & 0x1f) as u8,
            rounding_mode,
            immediate,
        },
    })
}

pub fn floating_default_rounding_mode(id: InstructionId) -> Option<u8> {
    let spec = FLOATING_SPECS.iter().find(|spec| spec.id == id)?;
    Some(if spec.mask & 0x7000 == 0 {
        0
    } else {
        ((spec.match_bits >> 12) & 0x7) as u8
    })
}

fn sign_extend(value: u32, bits: u8) -> i32 {
    let shift = 32 - u32::from(bits);
    (value << shift).cast_signed() >> shift
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant identifies an instruction outside this family"
)]
pub fn encode_upper_immediate(
    id: InstructionId,
    rd: IntReg,
    immediate: i32,
) -> Result<u32, EncodingError> {
    let Some(spec) = UPPER_IMMEDIATE_SPECS.iter().find(|spec| spec.id == id) else {
        return Err(EncodingError::UnsupportedInstruction(id));
    };
    Ok((immediate.cast_unsigned() & 0xffff_f000) | (u32::from(rd.number()) << 7) | spec.match_bits)
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the sole error variant preserves the unsupported instruction word"
)]
pub fn decode_upper_immediate(word: u32) -> Result<DecodedInstruction, DecodeError> {
    let Some(spec) = UPPER_IMMEDIATE_SPECS
        .iter()
        .find(|spec| word & spec.mask == spec.match_bits)
    else {
        return Err(DecodeError::UnsupportedEncoding(word));
    };
    let rd = IntReg(((word >> 7) & 0x1f) as u8);
    Ok(DecodedInstruction {
        id: spec.id,
        operands: DecodedOperands::UpperImmediate {
            rd,
            immediate: (word & 0xffff_f000).cast_signed(),
        },
    })
}
