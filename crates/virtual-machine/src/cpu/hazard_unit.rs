//! Hazard handling for the 5-stage pipeline: a load-use hazard stalls one
//! bubble; RAW hazards resolve by forwarding from EX/MEM and MEM/WB.

use crate::cpu::decoder::DecodedInsn;
use crate::cpu::pipeline::registers::{EXMEMReg, IDEXReg, IFIDReg, MEMWBReg};
use riscv_model::RegisterFile;

// --- Register-number extraction helpers ---

/// Destination register (integer or FP) of a decoded instruction; 0 = none.
pub fn insn_rd(insn: &DecodedInsn) -> usize {
    if insn
        .instruction_id()
        .is_none_or(|id| id.register_use().destination.is_none())
    {
        return 0;
    }

    match insn {
        DecodedInsn::Lui { rd, .. }
        | DecodedInsn::Auipc { rd, .. }
        | DecodedInsn::Jal { rd, .. }
        | DecodedInsn::Jalr { rd, .. }
        | DecodedInsn::Load { rd, .. }
        | DecodedInsn::AluImm { rd, .. }
        | DecodedInsn::AluImm32 { rd, .. }
        | DecodedInsn::Alu { rd, .. }
        | DecodedInsn::Alu32 { rd, .. }
        | DecodedInsn::Csr { rd, .. }
        | DecodedInsn::FLoad { rd, .. }
        | DecodedInsn::FOp { rd, .. }
        | DecodedInsn::FMac { rd, .. }
        | DecodedInsn::Atomic { rd, .. } => *rd,
        _ => 0,
    }
}

/// First integer source register of a decoded instruction; 0 = none.
pub fn insn_rs1(insn: &DecodedInsn) -> usize {
    if insn
        .instruction_id()
        .is_none_or(|id| id.register_use().source1 != Some(RegisterFile::Integer))
    {
        return 0;
    }

    match insn {
        DecodedInsn::Jalr { rs1, .. }
        | DecodedInsn::Branch { rs1, .. }
        | DecodedInsn::Load { rs1, .. }
        | DecodedInsn::Store { rs1, .. }
        | DecodedInsn::AluImm { rs1, .. }
        | DecodedInsn::AluImm32 { rs1, .. }
        | DecodedInsn::Alu { rs1, .. }
        | DecodedInsn::Alu32 { rs1, .. }
        | DecodedInsn::FLoad { rs1, .. }
        | DecodedInsn::FStore { rs1, .. }
        | DecodedInsn::FOp { rs1, .. }
        | DecodedInsn::Atomic { rs1, .. } => *rs1,
        // CSR immediate variants carry a literal here; execute ignores the forwarded slot.
        DecodedInsn::Csr { rs1_uimm, .. } => *rs1_uimm,
        _ => 0,
    }
}

/// Second integer source register of a decoded instruction; 0 = none.
pub fn insn_rs2(insn: &DecodedInsn) -> usize {
    if insn
        .instruction_id()
        .is_none_or(|id| id.register_use().source2 != Some(RegisterFile::Integer))
    {
        return 0;
    }

    match insn {
        DecodedInsn::Branch { rs2, .. }
        | DecodedInsn::Store { rs2, .. }
        | DecodedInsn::Alu { rs2, .. }
        | DecodedInsn::Alu32 { rs2, .. }
        | DecodedInsn::Atomic { rs2, .. } => *rs2,
        _ => 0,
    }
}

/// First floating-point source register of a decoded instruction; 0 = none.
pub fn insn_frs1(insn: &DecodedInsn) -> usize {
    if insn
        .instruction_id()
        .is_none_or(|id| id.register_use().source1 != Some(RegisterFile::FloatingPoint))
    {
        return 0;
    }

    match insn {
        DecodedInsn::FOp { rs1, .. } | DecodedInsn::FMac { rs1, .. } => *rs1,
        _ => 0,
    }
}

/// Second floating-point source register of a decoded instruction; 0 = none.
pub fn insn_frs2(insn: &DecodedInsn) -> usize {
    if insn
        .instruction_id()
        .is_none_or(|id| id.register_use().source2 != Some(RegisterFile::FloatingPoint))
    {
        return 0;
    }

    match insn {
        DecodedInsn::FStore { rs2, .. }
        | DecodedInsn::FOp { rs2, .. }
        | DecodedInsn::FMac { rs2, .. } => *rs2,
        _ => 0,
    }
}

/// Third floating-point source register of a decoded instruction; 0 = none.
pub fn insn_frs3(insn: &DecodedInsn) -> usize {
    match insn {
        DecodedInsn::FMac { rs3, .. } => *rs3,
        _ => 0,
    }
}

/// True when the instruction is a (potentially FP) memory load.
pub fn insn_is_load(insn: &DecodedInsn) -> bool {
    insn.instruction_id().is_some_and(|id| id.is_load())
}

/// True when the instruction is an atomic (acts as load for hazard purposes).
pub fn insn_is_atomic(insn: &DecodedInsn) -> bool {
    insn.instruction_id().is_some_and(|id| id.is_atomic())
}

/// True when the destination is an FP register. FP-to-int converts, compares, and
/// `fmv.x`/`fclass` (funct5 below) write integer rd; FP-forwarding those starves the consumer.
pub fn insn_is_fp_dest(insn: &DecodedInsn) -> bool {
    insn.instruction_id()
        .is_some_and(|id| id.register_use().destination == Some(RegisterFile::FloatingPoint))
}

// --- Load-use hazard detection ---

/// Returns true if `id_ex` is a load whose result is needed by the instruction
/// currently in the IF/ID register (identified by its raw-word register fields).
pub fn load_use_hazard(id_ex: &IDEXReg, if_id: &IFIDReg) -> bool {
    if !(id_ex.is_load || id_ex.is_fp_load) {
        return false;
    }
    // x0 has no real result to wait on, but f0 is a real FP register.
    if id_ex.rd == 0 && !id_ex.is_fp_load {
        return false;
    }
    // Only a fused multiply-add (opcodes 0x43, 0x47, 0x4b and 0x4f) has a third source.
    let rs3 = (if_id.raw & 0x73 == 0x43).then_some((if_id.raw >> 27) as usize);
    id_ex.rd == if_id.rs1 || id_ex.rd == if_id.rs2 || Some(id_ex.rd) == rs3
}

// --- Data forwarding ---

pub struct ForwardedValues {
    pub rs1: u64,
    pub rs2: u64,
    pub frs1: u64,
    pub frs2: u64,
    pub frs3: u64,
}

/// The rs1/rs2/frs1/frs2/frs3 values for EX with forwarding applied: EX/MEM (newest producer)
/// beats MEM/WB, and load results skip EX/MEM since their data only exists after MEM.
pub fn compute_forwarding(
    ex_mem: Option<&EXMEMReg>,
    mem_wb: Option<&MEMWBReg>,
    id_ex: &IDEXReg,
) -> ForwardedValues {
    let mut rs1 = id_ex.rs1_val;
    let mut rs2 = id_ex.rs2_val;
    let mut frs1 = id_ex.frs1_val;
    let mut frs2 = id_ex.frs2_val;
    let mut frs3 = id_ex.frs3_val;

    // MEM/WB -> EX (lower priority). Only integer dests skip rd == 0: x0 is
    // hardwired zero, but f0 is a real register whose results must forward.
    if let Some(mw) = mem_wb {
        if !mw.is_fp_dest {
            if mw.rd != 0 {
                if mw.rd == id_ex.rs1 {
                    rs1 = mw.fwd_val;
                }
                if mw.rd == id_ex.rs2 {
                    rs2 = mw.fwd_val;
                }
            }
        } else {
            if mw.rd == id_ex.frs1 {
                frs1 = mw.fwd_val;
            }
            if mw.rd == id_ex.frs2 {
                frs2 = mw.fwd_val;
            }
            if mw.rd == id_ex.frs3 {
                frs3 = mw.fwd_val;
            }
        }
    }

    // EX/MEM -> EX (higher priority, load results excluded).
    if let Some(em) = ex_mem
        && !em.is_load
    {
        if !em.is_fp_dest {
            if em.rd != 0 {
                if em.rd == id_ex.rs1 {
                    rs1 = em.fwd_val;
                }
                if em.rd == id_ex.rs2 {
                    rs2 = em.fwd_val;
                }
            }
        } else {
            if em.rd == id_ex.frs1 {
                frs1 = em.fwd_val;
            }
            if em.rd == id_ex.frs2 {
                frs2 = em.fwd_val;
            }
            if em.rd == id_ex.frs3 {
                frs3 = em.fwd_val;
            }
        }
    }

    ForwardedValues {
        rs1,
        rs2,
        frs1,
        frs2,
        frs3,
    }
}

#[cfg(test)]
mod tests {
    use super::{insn_frs1, insn_frs2, insn_is_fp_dest, insn_rd, insn_rs1, insn_rs2};
    use crate::cpu::decoder::DecodedInsn;

    #[test]
    fn shared_metadata_selects_integer_and_fp_operand_files() {
        let store = DecodedInsn::FStore {
            funct3: 3,
            rs1: 4,
            rs2: 5,
            imm: 0,
        };
        assert_eq!(insn_rs1(&store), 4);
        assert_eq!(insn_rs2(&store), 0);
        assert_eq!(insn_frs1(&store), 0);
        assert_eq!(insn_frs2(&store), 5);

        let conversion = DecodedInsn::FOp {
            funct5: 0b11010,
            fmt: 1,
            rm: 0,
            rd: 1,
            rs1: 6,
            rs2: 0,
        };
        assert_eq!(insn_rs1(&conversion), 6);
        assert_eq!(insn_frs1(&conversion), 0);
        assert!(insn_is_fp_dest(&conversion));
    }

    #[test]
    fn upper_immediate_metadata_has_one_integer_destination() {
        let instruction = DecodedInsn::Auipc {
            rd: 12,
            imm: 0x1000,
        };
        assert_eq!(insn_rd(&instruction), 12);
        assert_eq!(insn_rs1(&instruction), 0);
        assert_eq!(insn_rs2(&instruction), 0);
        assert!(!insn_is_fp_dest(&instruction));
    }

    #[test]
    fn register_register_metadata_has_two_integer_sources_and_destination() {
        let instruction = DecodedInsn::Alu {
            funct3: 0,
            funct7: 1,
            rd: 12,
            rs1: 13,
            rs2: 14,
        };
        assert_eq!(insn_rd(&instruction), 12);
        assert_eq!(insn_rs1(&instruction), 13);
        assert_eq!(insn_rs2(&instruction), 14);
        assert!(!insn_is_fp_dest(&instruction));
    }
}
