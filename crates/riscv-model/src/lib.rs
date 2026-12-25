//! Shared, dependency-light definitions for the supported RISC-V instruction set.

mod catalog;
mod encoding;
mod registers;
pub use catalog::{
    ATOMIC_SPECS, BASE_INTEGER_SPECS, FLOATING_SPECS, REGISTER_REGISTER_SPECS,
    UPPER_IMMEDIATE_SPECS,
};
pub use encoding::{
    decode_atomic, decode_base_integer, decode_floating, decode_instruction,
    decode_register_register, decode_upper_immediate, encode_atomic, encode_base_integer,
    encode_floating, encode_register_register, encode_upper_immediate,
    floating_default_rounding_mode, instruction_spec, instruction_specs,
    register_register_instruction,
};
pub use registers::{
    FLOAT_REGISTER_NAMES, FpReg, INTEGER_REGISTER_NAMES, IntReg, csr_address, float_register_name,
    integer_register_name, is_register_name,
};

pub fn pcrel_split(offset: i64) -> (i32, i32) {
    let low = ((offset & 0xfff) as i32).wrapping_sub(if offset & 0x800 == 0 { 0 } else { 0x1000 });
    let high = ((offset - i64::from(low)) >> 12) as i32;
    (high, low)
}

/// The architectural register file used by an instruction operand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegisterFile {
    Integer,
    FloatingPoint,
}

/// Explicit register operands used by an instruction.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RegisterUse {
    pub source1: Option<RegisterFile>,
    pub source2: Option<RegisterFile>,
    pub source3: Option<RegisterFile>,
    pub destination: Option<RegisterFile>,
}

impl RegisterUse {
    const NONE: Self = Self {
        source1: None,
        source2: None,
        source3: None,
        destination: None,
    };
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Extension {
    Rv64I,
    M,
    A,
    F,
    D,
    Zicsr,
    Zifencei,
    Privileged,
}

impl Extension {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Rv64I => "RV64I",
            Self::M => "M",
            Self::A => "A",
            Self::F => "F",
            Self::D => "D",
            Self::Zicsr => "Zicsr",
            Self::Zifencei => "Zifencei",
            Self::Privileged => "privileged",
        }
    }
}

impl std::fmt::Display for Extension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Extensions enabled for an instruction-selection target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IsaProfile(u16);

impl IsaProfile {
    /// The base RV64I instruction set without optional extensions.
    pub const RV64I: Self = Self(extension_bit(Extension::Rv64I));

    /// Every extension implemented by this workspace.
    pub const FULL_STACK: Self = Self(
        extension_bit(Extension::Rv64I)
            | extension_bit(Extension::M)
            | extension_bit(Extension::A)
            | extension_bit(Extension::F)
            | extension_bit(Extension::D)
            | extension_bit(Extension::Zicsr)
            | extension_bit(Extension::Zifencei)
            | extension_bit(Extension::Privileged),
    );

    pub const fn with_extension(self, extension: Extension) -> Self {
        Self(self.0 | extension_bit(extension))
    }

    pub const fn supports_extension(self, extension: Extension) -> bool {
        self.0 & extension_bit(extension) != 0
    }

    pub const fn supports_instruction(self, instruction: InstructionId) -> bool {
        self.supports_extension(instruction.extension())
    }
}

const fn extension_bit(extension: Extension) -> u16 {
    match extension {
        Extension::Rv64I => 1 << 0,
        Extension::M => 1 << 1,
        Extension::A => 1 << 2,
        Extension::F => 1 << 3,
        Extension::D => 1 << 4,
        Extension::Zicsr => 1 << 5,
        Extension::Zifencei => 1 << 6,
        Extension::Privileged => 1 << 7,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrivilegeRequirement {
    Any,
    Supervisor,
    Machine,
    EncodedByOperand,
    RuntimeControlled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupportStatus {
    Implemented,
    Partial,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstructionParity {
    pub id: InstructionId,
    pub extension: Extension,
    pub privilege: PrivilegeRequirement,
    pub assembler: SupportStatus,
    pub decoder: SupportStatus,
    pub pipeline: SupportStatus,
    pub metadata: SupportStatus,
    pub operand_validation: SupportStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EncodingVector {
    pub id: InstructionId,
    pub word: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstructionFormat {
    UpperImmediate,
    RegisterRegister,
    RegisterRegisterWord,
    Immediate,
    ImmediateWord,
    ShiftImmediate,
    ShiftImmediateWord,
    Load,
    Store,
    Branch,
    Jump,
    JumpRegister,
    Fence,
    FenceI,
    System,
    CsrRegister,
    CsrImmediate,
    Atomic,
    FloatingLoad,
    FloatingStore,
    FloatingOp,
    FloatingFused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperandKind {
    IntegerRegister,
    Immediate,
    Csr,
    FenceSet,
    FloatingRegister,
    RoundingMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImmediateKind {
    Upper20,
    Signed12,
    Shift5,
    Shift6,
    Branch13,
    Jump21,
    Csr12,
    Fence12,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LatencyClass {
    Integer,
    Multiply,
    Divide,
    Atomic,
    FloatingPoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryAccessClass {
    None,
    Load,
    Store,
    Atomic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlFlowClass {
    Sequential,
    Branch,
    DirectJump,
    IndirectJump,
    Environment,
    TrapReturn,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstructionSpec {
    pub id: InstructionId,
    pub mask: u32,
    pub match_bits: u32,
    pub format: InstructionFormat,
    pub operands: &'static [OperandKind],
    pub immediate: Option<ImmediateKind>,
    pub extension: Extension,
    pub privilege: PrivilegeRequirement,
    pub register_use: RegisterUse,
    pub latency: LatencyClass,
    pub memory_access: MemoryAccessClass,
    pub control_flow: ControlFlowClass,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodedOperands {
    UpperImmediate {
        rd: IntReg,
        immediate: i32,
    },
    RegisterRegister {
        rd: IntReg,
        rs1: IntReg,
        rs2: IntReg,
    },
    Immediate {
        rd: IntReg,
        rs1: IntReg,
        immediate: i32,
    },
    Store {
        rs1: IntReg,
        rs2: IntReg,
        immediate: i32,
    },
    Branch {
        rs1: IntReg,
        rs2: IntReg,
        offset: i32,
    },
    Jump {
        rd: IntReg,
        offset: i32,
    },
    Fence {
        fm: u8,
        predecessor: u8,
        successor: u8,
    },
    Csr {
        rd: IntReg,
        source: u8,
        csr: u16,
    },
    Atomic {
        rd: IntReg,
        rs1: IntReg,
        rs2: IntReg,
        acquire: bool,
        release: bool,
    },
    Floating {
        rd: u8,
        rs1: u8,
        rs2: u8,
        rs3: u8,
        rounding_mode: u8,
        immediate: i32,
    },
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodedInstruction {
    pub id: InstructionId,
    pub operands: DecodedOperands,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodingError {
    UnsupportedInstruction(InstructionId),
    ImmediateOutOfRange {
        id: InstructionId,
        value: i32,
        minimum: i32,
        maximum: i32,
    },
    MisalignedImmediate {
        id: InstructionId,
        value: i32,
        alignment: u8,
    },
    FieldOutOfRange {
        id: InstructionId,
        field: &'static str,
        value: u32,
        maximum: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    UnsupportedEncoding(u32),
}

macro_rules! define_instruction_ids {
    ($($id:ident),+ $(,)?) => {
        /// Canonical identity of a real instruction supported by the current VM.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum InstructionId {
            $($id),+
        }

        impl InstructionId {
            pub const ALL: &'static [Self] = &[$(Self::$id),+];
        }
    };
}

define_instruction_ids! {
    Lui,
    Auipc,
    Jal,
    Jalr,
    Beq,
    Bne,
    Blt,
    Bge,
    Bltu,
    Bgeu,
    Lb,
    Lh,
    Lw,
    Ld,
    Lbu,
    Lhu,
    Lwu,
    Sb,
    Sh,
    Sw,
    Sd,
    Addi,
    Slli,
    Slti,
    Sltiu,
    Xori,
    Srli,
    Srai,
    Ori,
    Andi,
    Addiw,
    Slliw,
    Srliw,
    Sraiw,
    Add,
    Sub,
    Sll,
    Slt,
    Sltu,
    Xor,
    Srl,
    Sra,
    Or,
    And,
    Mul,
    Mulh,
    Mulhsu,
    Mulhu,
    Div,
    Divu,
    Rem,
    Remu,
    Addw,
    Subw,
    Sllw,
    Srlw,
    Sraw,
    Mulw,
    Divw,
    Divuw,
    Remw,
    Remuw,
    Fence,
    FenceI,
    Ecall,
    Ebreak,
    Mret,
    Sret,
    SfenceVma,
    Wfi,
    Csrrw,
    Csrrs,
    Csrrc,
    Csrrwi,
    Csrrsi,
    Csrrci,
    Flw,
    Fld,
    Fsw,
    Fsd,
    FaddS,
    FaddD,
    FsubS,
    FsubD,
    FmulS,
    FmulD,
    FdivS,
    FdivD,
    FsqrtS,
    FsqrtD,
    FsgnjS,
    FsgnjD,
    FsgnjnS,
    FsgnjnD,
    FsgnjxS,
    FsgnjxD,
    FminS,
    FminD,
    FmaxS,
    FmaxD,
    FleS,
    FleD,
    FltS,
    FltD,
    FeqS,
    FeqD,
    FcvtWS,
    FcvtWuS,
    FcvtLS,
    FcvtLuS,
    FcvtWD,
    FcvtWuD,
    FcvtLD,
    FcvtLuD,
    FcvtSW,
    FcvtSWu,
    FcvtSL,
    FcvtSLu,
    FcvtDW,
    FcvtDWu,
    FcvtDL,
    FcvtDLu,
    FcvtSD,
    FcvtDS,
    FmvXW,
    FmvXD,
    FclassS,
    FclassD,
    FmvWX,
    FmvDX,
    FmaddS,
    FmaddD,
    FmsubS,
    FmsubD,
    FnmsubS,
    FnmsubD,
    FnmaddS,
    FnmaddD,
    LrW,
    LrD,
    ScW,
    ScD,
    AmoswapW,
    AmoswapD,
    AmoaddW,
    AmoaddD,
    AmoxorW,
    AmoxorD,
    AmoorW,
    AmoorD,
    AmoandW,
    AmoandD,
    AmominW,
    AmominD,
    AmomaxW,
    AmomaxD,
    AmominuW,
    AmominuD,
    AmomaxuW,
    AmomaxuD,
}

pub const ENCODING_VECTOR_SOURCE: &str =
    "riscv/riscv-opcodes@7afd3dc8772909d8c94ceeb208467cff93896396";

pub const RETAINED_ENCODING_VECTORS: &[EncodingVector] = &[
    EncodingVector {
        id: InstructionId::Lui,
        word: 0x1234_50b7,
    },
    EncodingVector {
        id: InstructionId::Addi,
        word: 0xfff1_0093,
    },
    EncodingVector {
        id: InstructionId::Add,
        word: 0x0031_00b3,
    },
    EncodingVector {
        id: InstructionId::Sub,
        word: 0x4031_00b3,
    },
    EncodingVector {
        id: InstructionId::Mul,
        word: 0x0231_00b3,
    },
    EncodingVector {
        id: InstructionId::Ecall,
        word: 0x0000_0073,
    },
];

impl InstructionId {
    pub const fn extension(self) -> Extension {
        use Extension::{A, D, F, M, Privileged, Rv64I, Zicsr, Zifencei};
        use InstructionId::{
            Add, Addi, Addiw, Addw, AmoaddD, AmoaddW, AmoandD, AmoandW, AmomaxD, AmomaxW, AmomaxuD,
            AmomaxuW, AmominD, AmominW, AmominuD, AmominuW, AmoorD, AmoorW, AmoswapD, AmoswapW,
            AmoxorD, AmoxorW, And, Andi, Auipc, Beq, Bge, Bgeu, Blt, Bltu, Bne, Csrrc, Csrrci,
            Csrrs, Csrrsi, Csrrw, Csrrwi, Div, Divu, Divuw, Divw, Ebreak, Ecall, FaddD, FaddS,
            FclassD, FclassS, FcvtDL, FcvtDLu, FcvtDS, FcvtDW, FcvtDWu, FcvtLD, FcvtLS, FcvtLuD,
            FcvtLuS, FcvtSD, FcvtSL, FcvtSLu, FcvtSW, FcvtSWu, FcvtWD, FcvtWS, FcvtWuD, FcvtWuS,
            FdivD, FdivS, Fence, FenceI, FeqD, FeqS, Fld, FleD, FleS, FltD, FltS, Flw, FmaddD,
            FmaddS, FmaxD, FmaxS, FminD, FminS, FmsubD, FmsubS, FmulD, FmulS, FmvDX, FmvWX, FmvXD,
            FmvXW, FnmaddD, FnmaddS, FnmsubD, FnmsubS, Fsd, FsgnjD, FsgnjS, FsgnjnD, FsgnjnS,
            FsgnjxD, FsgnjxS, FsqrtD, FsqrtS, FsubD, FsubS, Fsw, Jal, Jalr, Lb, Lbu, Ld, Lh, Lhu,
            LrD, LrW, Lui, Lw, Lwu, Mret, Mul, Mulh, Mulhsu, Mulhu, Mulw, Or, Ori, Rem, Remu,
            Remuw, Remw, Sb, ScD, ScW, Sd, SfenceVma, Sh, Sll, Slli, Slliw, Sllw, Slt, Slti, Sltiu,
            Sltu, Sra, Srai, Sraiw, Sraw, Sret, Srl, Srli, Srliw, Srlw, Sub, Subw, Sw, Wfi, Xor,
            Xori,
        };

        match self {
            Lui | Auipc | Jal | Jalr | Beq | Bne | Blt | Bge | Bltu | Bgeu | Lb | Lh | Lw | Ld
            | Lbu | Lhu | Lwu | Sb | Sh | Sw | Sd | Addi | Slli | Slti | Sltiu | Xori | Srli
            | Srai | Ori | Andi | Addiw | Slliw | Srliw | Sraiw | Add | Sub | Sll | Slt | Sltu
            | Xor | Srl | Sra | Or | And | Addw | Subw | Sllw | Srlw | Sraw | Fence | Ecall
            | Ebreak => Rv64I,
            Mul | Mulh | Mulhsu | Mulhu | Div | Divu | Rem | Remu | Mulw | Divw | Divuw | Remw
            | Remuw => M,
            LrW | LrD | ScW | ScD | AmoswapW | AmoswapD | AmoaddW | AmoaddD | AmoxorW | AmoxorD
            | AmoorW | AmoorD | AmoandW | AmoandD | AmominW | AmominD | AmomaxW | AmomaxD
            | AmominuW | AmominuD | AmomaxuW | AmomaxuD => A,
            Flw | Fsw | FaddS | FsubS | FmulS | FdivS | FsqrtS | FsgnjS | FsgnjnS | FsgnjxS
            | FminS | FmaxS | FleS | FltS | FeqS | FcvtWS | FcvtWuS | FcvtLS | FcvtLuS | FcvtSW
            | FcvtSWu | FcvtSL | FcvtSLu | FmvXW | FclassS | FmvWX | FmaddS | FmsubS | FnmsubS
            | FnmaddS => F,
            Fld | Fsd | FaddD | FsubD | FmulD | FdivD | FsqrtD | FsgnjD | FsgnjnD | FsgnjxD
            | FminD | FmaxD | FleD | FltD | FeqD | FcvtWD | FcvtWuD | FcvtLD | FcvtLuD | FcvtDW
            | FcvtDWu | FcvtDL | FcvtDLu | FcvtSD | FcvtDS | FmvXD | FclassD | FmvDX | FmaddD
            | FmsubD | FnmsubD | FnmaddD => D,
            Csrrw | Csrrs | Csrrc | Csrrwi | Csrrsi | Csrrci => Zicsr,
            FenceI => Zifencei,
            Mret | Sret | SfenceVma | Wfi => Privileged,
        }
    }

    pub const fn privilege_requirement(self) -> PrivilegeRequirement {
        match self {
            Self::Mret => PrivilegeRequirement::Machine,
            Self::Sret | Self::SfenceVma => PrivilegeRequirement::Supervisor,
            Self::Csrrw
            | Self::Csrrs
            | Self::Csrrc
            | Self::Csrrwi
            | Self::Csrrsi
            | Self::Csrrci => PrivilegeRequirement::EncodedByOperand,
            Self::Wfi => PrivilegeRequirement::RuntimeControlled,
            _ => PrivilegeRequirement::Any,
        }
    }

    pub const fn is_trap_return(self) -> bool {
        matches!(self, Self::Mret | Self::Sret)
    }

    /// Implementation availability, not an independent instruction-conformance certification.
    pub const fn parity(self) -> InstructionParity {
        let assembler = match self {
            Self::SfenceVma => SupportStatus::Partial,
            _ => SupportStatus::Implemented,
        };
        let decoder = assembler;
        let pipeline = match self {
            Self::Mret | Self::SfenceVma | Self::Wfi => SupportStatus::Partial,
            _ => SupportStatus::Implemented,
        };
        let operand_validation = if matches!(self, Self::SfenceVma) {
            SupportStatus::Partial
        } else {
            SupportStatus::Implemented
        };
        InstructionParity {
            id: self,
            extension: self.extension(),
            privilege: self.privilege_requirement(),
            assembler,
            decoder,
            pipeline,
            metadata: SupportStatus::Implemented,
            operand_validation,
        }
    }

    /// Returns the canonical assembly mnemonic.
    #[expect(
        clippy::too_many_lines,
        reason = "the exhaustive identity table is easier to audit in one place"
    )]
    pub const fn mnemonic(self) -> &'static str {
        use InstructionId::{
            Add as AddId, Addi, Addiw, Addw, AmoaddD, AmoaddW, AmoandD, AmoandW, AmomaxD, AmomaxW,
            AmomaxuD, AmomaxuW, AmominD, AmominW, AmominuD, AmominuW, AmoorD, AmoorW, AmoswapD,
            AmoswapW, AmoxorD, AmoxorW, And as AndId, Andi, Auipc, Beq, Bge, Bgeu, Blt, Bltu, Bne,
            Csrrc, Csrrci, Csrrs, Csrrsi, Csrrw, Csrrwi, Div, Divu, Divuw, Divw, Ebreak, Ecall,
            FaddD, FaddS, FclassD, FclassS, FcvtDL, FcvtDLu, FcvtDS, FcvtDW, FcvtDWu, FcvtLD,
            FcvtLS, FcvtLuD, FcvtLuS, FcvtSD, FcvtSL, FcvtSLu, FcvtSW, FcvtSWu, FcvtWD, FcvtWS,
            FcvtWuD, FcvtWuS, FdivD, FdivS, Fence, FenceI, FeqD, FeqS, Fld, FleD, FleS, FltD, FltS,
            Flw, FmaddD, FmaddS, FmaxD, FmaxS, FminD, FminS, FmsubD, FmsubS, FmulD, FmulS, FmvDX,
            FmvWX, FmvXD, FmvXW, FnmaddD, FnmaddS, FnmsubD, FnmsubS, Fsd, FsgnjD, FsgnjS, FsgnjnD,
            FsgnjnS, FsgnjxD, FsgnjxS, FsqrtD, FsqrtS, FsubD, FsubS, Fsw, Jal, Jalr, Lb, Lbu, Ld,
            Lh, Lhu, LrD, LrW, Lui, Lw, Lwu, Mret, Mul, Mulh, Mulhsu, Mulhu, Mulw, Or as OrId, Ori,
            Rem, Remu, Remuw, Remw, Sb, ScD, ScW, Sd, SfenceVma, Sh, Sll, Slli, Slliw, Sllw, Slt,
            Slti, Sltiu, Sltu, Sra, Srai, Sraiw, Sraw, Sret, Srl, Srli, Srliw, Srlw, Sub, Subw, Sw,
            Wfi, Xor as XorId, Xori,
        };

        match self {
            Lui => "lui",
            Auipc => "auipc",
            Jal => "jal",
            Jalr => "jalr",
            Beq => "beq",
            Bne => "bne",
            Blt => "blt",
            Bge => "bge",
            Bltu => "bltu",
            Bgeu => "bgeu",
            Lb => "lb",
            Lh => "lh",
            Lw => "lw",
            Ld => "ld",
            Lbu => "lbu",
            Lhu => "lhu",
            Lwu => "lwu",
            Sb => "sb",
            Sh => "sh",
            Sw => "sw",
            Sd => "sd",
            Addi => "addi",
            Slli => "slli",
            Slti => "slti",
            Sltiu => "sltiu",
            Xori => "xori",
            Srli => "srli",
            Srai => "srai",
            Ori => "ori",
            Andi => "andi",
            Addiw => "addiw",
            Slliw => "slliw",
            Srliw => "srliw",
            Sraiw => "sraiw",
            AddId => "add",
            Sub => "sub",
            Sll => "sll",
            Slt => "slt",
            Sltu => "sltu",
            XorId => "xor",
            Srl => "srl",
            Sra => "sra",
            OrId => "or",
            AndId => "and",
            Mul => "mul",
            Mulh => "mulh",
            Mulhsu => "mulhsu",
            Mulhu => "mulhu",
            Div => "div",
            Divu => "divu",
            Rem => "rem",
            Remu => "remu",
            Addw => "addw",
            Subw => "subw",
            Sllw => "sllw",
            Srlw => "srlw",
            Sraw => "sraw",
            Mulw => "mulw",
            Divw => "divw",
            Divuw => "divuw",
            Remw => "remw",
            Remuw => "remuw",
            Fence => "fence",
            FenceI => "fence.i",
            Ecall => "ecall",
            Ebreak => "ebreak",
            Mret => "mret",
            Sret => "sret",
            SfenceVma => "sfence.vma",
            Wfi => "wfi",
            Csrrw => "csrrw",
            Csrrs => "csrrs",
            Csrrc => "csrrc",
            Csrrwi => "csrrwi",
            Csrrsi => "csrrsi",
            Csrrci => "csrrci",
            Flw => "flw",
            Fld => "fld",
            Fsw => "fsw",
            Fsd => "fsd",
            FaddS => "fadd.s",
            FaddD => "fadd.d",
            FsubS => "fsub.s",
            FsubD => "fsub.d",
            FmulS => "fmul.s",
            FmulD => "fmul.d",
            FdivS => "fdiv.s",
            FdivD => "fdiv.d",
            FsqrtS => "fsqrt.s",
            FsqrtD => "fsqrt.d",
            FsgnjS => "fsgnj.s",
            FsgnjD => "fsgnj.d",
            FsgnjnS => "fsgnjn.s",
            FsgnjnD => "fsgnjn.d",
            FsgnjxS => "fsgnjx.s",
            FsgnjxD => "fsgnjx.d",
            FminS => "fmin.s",
            FminD => "fmin.d",
            FmaxS => "fmax.s",
            FmaxD => "fmax.d",
            FleS => "fle.s",
            FleD => "fle.d",
            FltS => "flt.s",
            FltD => "flt.d",
            FeqS => "feq.s",
            FeqD => "feq.d",
            FcvtWS => "fcvt.w.s",
            FcvtWuS => "fcvt.wu.s",
            FcvtLS => "fcvt.l.s",
            FcvtLuS => "fcvt.lu.s",
            FcvtWD => "fcvt.w.d",
            FcvtWuD => "fcvt.wu.d",
            FcvtLD => "fcvt.l.d",
            FcvtLuD => "fcvt.lu.d",
            FcvtSW => "fcvt.s.w",
            FcvtSWu => "fcvt.s.wu",
            FcvtSL => "fcvt.s.l",
            FcvtSLu => "fcvt.s.lu",
            FcvtDW => "fcvt.d.w",
            FcvtDWu => "fcvt.d.wu",
            FcvtDL => "fcvt.d.l",
            FcvtDLu => "fcvt.d.lu",
            FcvtSD => "fcvt.s.d",
            FcvtDS => "fcvt.d.s",
            FmvXW => "fmv.x.w",
            FmvXD => "fmv.x.d",
            FclassS => "fclass.s",
            FclassD => "fclass.d",
            FmvWX => "fmv.w.x",
            FmvDX => "fmv.d.x",
            FmaddS => "fmadd.s",
            FmaddD => "fmadd.d",
            FmsubS => "fmsub.s",
            FmsubD => "fmsub.d",
            FnmsubS => "fnmsub.s",
            FnmsubD => "fnmsub.d",
            FnmaddS => "fnmadd.s",
            FnmaddD => "fnmadd.d",
            LrW => "lr.w",
            LrD => "lr.d",
            ScW => "sc.w",
            ScD => "sc.d",
            AmoswapW => "amoswap.w",
            AmoswapD => "amoswap.d",
            AmoaddW => "amoadd.w",
            AmoaddD => "amoadd.d",
            AmoxorW => "amoxor.w",
            AmoxorD => "amoxor.d",
            AmoorW => "amoor.w",
            AmoorD => "amoor.d",
            AmoandW => "amoand.w",
            AmoandD => "amoand.d",
            AmominW => "amomin.w",
            AmominD => "amomin.d",
            AmomaxW => "amomax.w",
            AmomaxD => "amomax.d",
            AmominuW => "amominu.w",
            AmominuD => "amominu.d",
            AmomaxuW => "amomaxu.w",
            AmomaxuD => "amomaxu.d",
        }
    }

    /// Returns explicit register-file use for hazard and forwarding logic.
    #[cfg_attr(
        not(test),
        expect(
            clippy::enum_glob_use,
            reason = "the exhaustive identity table reads as an instruction vocabulary"
        )
    )]
    pub const fn register_use(self) -> RegisterUse {
        use InstructionId::*;
        use RegisterFile::{FloatingPoint as Fp, Integer as Int};

        let int_rd = RegisterUse {
            destination: Some(Int),
            ..RegisterUse::NONE
        };
        let int_rs1_rd = RegisterUse {
            source1: Some(Int),
            destination: Some(Int),
            ..RegisterUse::NONE
        };
        let int_rs1_rs2_rd = RegisterUse {
            source1: Some(Int),
            source2: Some(Int),
            destination: Some(Int),
            ..RegisterUse::NONE
        };
        let fp_rs1_rs2_rd = RegisterUse {
            source1: Some(Fp),
            source2: Some(Fp),
            destination: Some(Fp),
            ..RegisterUse::NONE
        };

        match self {
            Lui | Auipc | Jal | Csrrwi | Csrrsi | Csrrci => int_rd,
            Jalr | Lb | Lh | Lw | Ld | Lbu | Lhu | Lwu | Addi | Slli | Slti | Sltiu | Xori
            | Srli | Srai | Ori | Andi | Addiw | Slliw | Srliw | Sraiw | Csrrw | Csrrs | Csrrc
            | LrW | LrD => int_rs1_rd,
            Beq | Bne | Blt | Bge | Bltu | Bgeu | Sb | Sh | Sw | Sd => RegisterUse {
                source1: Some(Int),
                source2: Some(Int),
                ..RegisterUse::NONE
            },
            Add | Sub | Sll | Slt | Sltu | Xor | Srl | Sra | Or | And | Mul | Mulh | Mulhsu
            | Mulhu | Div | Divu | Rem | Remu | Addw | Subw | Sllw | Srlw | Sraw | Mulw | Divw
            | Divuw | Remw | Remuw | ScW | ScD | AmoswapW | AmoswapD | AmoaddW | AmoaddD
            | AmoxorW | AmoxorD | AmoorW | AmoorD | AmoandW | AmoandD | AmominW | AmominD
            | AmomaxW | AmomaxD | AmominuW | AmominuD | AmomaxuW | AmomaxuD => int_rs1_rs2_rd,
            Fence | FenceI | Ecall | Ebreak | Mret | Sret | SfenceVma | Wfi => RegisterUse::NONE,
            Flw | Fld | FcvtSW | FcvtSWu | FcvtSL | FcvtSLu | FcvtDW | FcvtDWu | FcvtDL
            | FcvtDLu | FmvWX | FmvDX => RegisterUse {
                source1: Some(Int),
                destination: Some(Fp),
                ..RegisterUse::NONE
            },
            Fsw | Fsd => RegisterUse {
                source1: Some(Int),
                source2: Some(Fp),
                ..RegisterUse::NONE
            },
            FaddS | FaddD | FsubS | FsubD | FmulS | FmulD | FdivS | FdivD | FsgnjS | FsgnjD
            | FsgnjnS | FsgnjnD | FsgnjxS | FsgnjxD | FminS | FminD | FmaxS | FmaxD => {
                fp_rs1_rs2_rd
            }
            FsqrtS | FsqrtD | FcvtSD | FcvtDS => RegisterUse {
                source1: Some(Fp),
                destination: Some(Fp),
                ..RegisterUse::NONE
            },
            FleS | FleD | FltS | FltD | FeqS | FeqD => RegisterUse {
                source1: Some(Fp),
                source2: Some(Fp),
                destination: Some(Int),
                ..RegisterUse::NONE
            },
            FcvtWS | FcvtWuS | FcvtLS | FcvtLuS | FcvtWD | FcvtWuD | FcvtLD | FcvtLuD | FmvXW
            | FmvXD | FclassS | FclassD => RegisterUse {
                source1: Some(Fp),
                destination: Some(Int),
                ..RegisterUse::NONE
            },
            FmaddS | FmaddD | FmsubS | FmsubD | FnmsubS | FnmsubD | FnmaddS | FnmaddD => {
                RegisterUse {
                    source1: Some(Fp),
                    source2: Some(Fp),
                    source3: Some(Fp),
                    destination: Some(Fp),
                }
            }
        }
    }

    /// Returns whether memory produces the destination value after execute.
    pub const fn is_load(self) -> bool {
        matches!(
            self,
            Self::Lb
                | Self::Lh
                | Self::Lw
                | Self::Ld
                | Self::Lbu
                | Self::Lhu
                | Self::Lwu
                | Self::Flw
                | Self::Fld
        )
    }

    /// Returns whether this is an atomic memory instruction.
    pub const fn is_atomic(self) -> bool {
        matches!(
            self,
            Self::LrW
                | Self::LrD
                | Self::ScW
                | Self::ScD
                | Self::AmoswapW
                | Self::AmoswapD
                | Self::AmoaddW
                | Self::AmoaddD
                | Self::AmoxorW
                | Self::AmoxorD
                | Self::AmoorW
                | Self::AmoorD
                | Self::AmoandW
                | Self::AmoandD
                | Self::AmominW
                | Self::AmominD
                | Self::AmomaxW
                | Self::AmomaxD
                | Self::AmominuW
                | Self::AmominuD
                | Self::AmomaxuW
                | Self::AmomaxuD
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DecodeError, DecodedOperands, EncodingError, Extension, FpReg, ImmediateKind,
        InstructionFormat, InstructionId, IntReg, IsaProfile, LatencyClass, PrivilegeRequirement,
        REGISTER_REGISTER_SPECS, RegisterFile, SupportStatus, UPPER_IMMEDIATE_SPECS,
        decode_instruction, decode_register_register, decode_upper_immediate,
        encode_register_register, encode_upper_immediate, instruction_spec, instruction_specs,
        pcrel_split, register_register_instruction,
    };

    #[test]
    fn register_names_and_aliases_round_trip() {
        for number in 0..32 {
            let integer = IntReg::new(number).expect("valid integer register");
            let float = FpReg::new(number).expect("valid floating-point register");
            assert_eq!(IntReg::parse(integer.abi_name()), Some(integer));
            assert_eq!(FpReg::parse(float.abi_name()), Some(float));
            assert_eq!(IntReg::parse(&format!("x{number}")), Some(integer));
            assert_eq!(FpReg::parse(&format!("f{number}")), Some(float));
        }
        assert_eq!(IntReg::parse("fp"), IntReg::new(8));
    }

    #[test]
    fn register_parsing_rejects_invalid_names_and_numbers() {
        assert_eq!(IntReg::new(32), None);
        assert_eq!(FpReg::new(32), None);
        assert_eq!(IntReg::parse("x32"), None);
        assert_eq!(FpReg::parse("f32"), None);
        assert_eq!(IntReg::parse("notareg"), None);
        assert_eq!(FpReg::parse(""), None);
    }

    #[test]
    fn pc_relative_split_handles_rounding_boundaries() {
        for offset in [-4097, -4096, -2049, -2048, -1, 0, 2047, 2048, 4095, 4096] {
            let (high, low) = pcrel_split(offset);
            assert!((-2048..=2047).contains(&low));
            assert_eq!((i64::from(high) << 12) + i64::from(low), offset);
        }
    }

    #[test]
    fn support_inventory_covers_every_canonical_instruction() {
        assert_eq!(InstructionId::ALL.len(), 160);
        for (index, instruction) in InstructionId::ALL.iter().enumerate() {
            assert!(!InstructionId::ALL[..index].contains(instruction));
            assert!(
                !InstructionId::ALL[..index]
                    .iter()
                    .any(|prior| prior.mnemonic() == instruction.mnemonic())
            );
            let parity = instruction.parity();
            assert_eq!(parity.id, *instruction);
            let expected_implementation = if *instruction == InstructionId::SfenceVma {
                SupportStatus::Partial
            } else {
                SupportStatus::Implemented
            };
            assert_eq!(parity.assembler, expected_implementation);
            assert_eq!(parity.decoder, expected_implementation);
            assert_eq!(parity.metadata, SupportStatus::Implemented);
            let expected_validation = if instruction_spec(*instruction).is_some()
                && *instruction != InstructionId::SfenceVma
            {
                SupportStatus::Implemented
            } else {
                SupportStatus::Partial
            };
            assert_eq!(parity.operand_validation, expected_validation);
        }
    }

    #[test]
    fn support_inventory_records_extensions_and_privilege_gaps() {
        assert_eq!(InstructionId::Add.extension(), Extension::Rv64I);
        assert_eq!(InstructionId::Mul.extension(), Extension::M);
        assert_eq!(InstructionId::LrD.extension(), Extension::A);
        assert_eq!(InstructionId::FaddS.extension(), Extension::F);
        assert_eq!(InstructionId::FaddD.extension(), Extension::D);
        assert_eq!(InstructionId::Csrrw.extension(), Extension::Zicsr);
        assert_eq!(InstructionId::FenceI.extension(), Extension::Zifencei);
        assert_eq!(InstructionId::Mret.extension(), Extension::Privileged);
        assert_eq!(
            InstructionId::Csrrw.privilege_requirement(),
            PrivilegeRequirement::EncodedByOperand
        );
        assert_eq!(
            InstructionId::SfenceVma.privilege_requirement(),
            PrivilegeRequirement::Supervisor
        );
        let partial: Vec<_> = InstructionId::ALL
            .iter()
            .filter(|instruction| instruction.parity().pipeline == SupportStatus::Partial)
            .copied()
            .collect();
        assert_eq!(
            partial,
            [
                InstructionId::Mret,
                InstructionId::SfenceVma,
                InstructionId::Wfi
            ]
        );
    }

    #[test]
    fn isa_profiles_check_shared_extension_metadata() {
        assert!(
            InstructionId::ALL
                .iter()
                .all(|id| IsaProfile::FULL_STACK.supports_instruction(*id))
        );
        assert!(IsaProfile::RV64I.supports_instruction(InstructionId::Add));
        assert!(!IsaProfile::RV64I.supports_instruction(InstructionId::Mul));
        assert!(!IsaProfile::RV64I.supports_instruction(InstructionId::FaddD));
        assert!(!IsaProfile::RV64I.supports_instruction(InstructionId::Mret));
        assert!(
            IsaProfile::RV64I
                .with_extension(Extension::M)
                .supports_instruction(InstructionId::Mul)
        );
    }

    #[test]
    fn upper_immediate_descriptors_are_unambiguous_and_match_metadata() {
        assert_eq!(UPPER_IMMEDIATE_SPECS.len(), 2);
        for (index, spec) in UPPER_IMMEDIATE_SPECS.iter().enumerate() {
            assert_eq!(spec.format, InstructionFormat::UpperImmediate);
            assert_eq!(spec.immediate, Some(ImmediateKind::Upper20));
            assert_eq!(spec.register_use, spec.id.register_use());
            assert_eq!(instruction_spec(spec.id), Some(spec));
            assert!(
                !UPPER_IMMEDIATE_SPECS[..index]
                    .iter()
                    .any(|prior| prior.match_bits == spec.match_bits)
            );
        }
    }

    #[test]
    fn descriptors_cover_every_canonical_instruction_once() {
        let specs: Vec<_> = instruction_specs().collect();
        assert_eq!(specs.len(), InstructionId::ALL.len());
        for id in InstructionId::ALL {
            assert!(
                instruction_spec(*id).is_some(),
                "missing descriptor for {id:?}"
            );
        }
        for (index, spec) in specs.iter().enumerate() {
            assert!(!specs[..index].iter().any(|prior| prior.id == spec.id));
            for other in &specs[..index] {
                assert_ne!(
                    (spec.match_bits ^ other.match_bits) & (spec.mask & other.mask),
                    0,
                    "overlapping descriptors for {:?} and {:?}",
                    spec.id,
                    other.id
                );
            }
            assert_eq!(
                decode_instruction(spec.match_bits).map(|decoded| decoded.id),
                Ok(spec.id)
            );
        }
    }

    #[test]
    fn shared_decoder_rejects_reserved_and_fixed_field_violations() {
        let invalid_rounding_mode = 0x0000_5053;
        let load_reserved_with_rs2 = 0x1010_202f;
        let fence_i_with_destination = 0x0000_108f;
        for word in [
            invalid_rounding_mode,
            load_reserved_with_rs2,
            fence_i_with_destination,
        ] {
            assert_eq!(
                decode_instruction(word),
                Err(DecodeError::UnsupportedEncoding(word))
            );
        }
    }

    #[test]
    fn upper_immediate_family_round_trips_all_registers_and_boundaries() {
        let immediates = [i32::MIN, -4097, -4096, -1, 0, 1, 4095, 4096, i32::MAX];
        for spec in UPPER_IMMEDIATE_SPECS {
            for number in 0..32 {
                let rd = IntReg::new(number).expect("valid register number");
                for immediate in immediates {
                    let word = encode_upper_immediate(spec.id, rd, immediate)
                        .expect("family instruction should encode");
                    let decoded = decode_upper_immediate(word).expect("encoded word should decode");
                    assert_eq!(decoded.id, spec.id);
                    assert_eq!(
                        decoded.operands,
                        DecodedOperands::UpperImmediate {
                            rd,
                            immediate: (immediate.cast_unsigned() & 0xffff_f000).cast_signed(),
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn upper_immediate_family_rejects_other_instructions_and_opcodes() {
        let zero = IntReg::new(0).expect("valid register number");
        assert_eq!(
            encode_upper_immediate(InstructionId::Addi, zero, 0),
            Err(EncodingError::UnsupportedInstruction(InstructionId::Addi))
        );
        assert_eq!(
            decode_upper_immediate(0x0000_0013),
            Err(DecodeError::UnsupportedEncoding(0x0000_0013))
        );
    }

    #[test]
    fn register_register_descriptors_are_unambiguous_and_match_metadata() {
        assert_eq!(REGISTER_REGISTER_SPECS.len(), 28);
        for (index, spec) in REGISTER_REGISTER_SPECS.iter().enumerate() {
            assert!(matches!(
                spec.format,
                InstructionFormat::RegisterRegister | InstructionFormat::RegisterRegisterWord
            ));
            assert_eq!(spec.immediate, None);
            assert_eq!(spec.register_use, spec.id.register_use());
            assert_eq!(instruction_spec(spec.id), Some(spec));
            assert_eq!(
                register_register_instruction(
                    spec.format,
                    ((spec.match_bits >> 12) & 0x7) as u8,
                    ((spec.match_bits >> 25) & 0x7f) as u8,
                ),
                Some(spec.id)
            );
            assert!(
                !REGISTER_REGISTER_SPECS[..index]
                    .iter()
                    .any(|prior| prior.match_bits == spec.match_bits)
            );
            match spec.id.extension() {
                Extension::Rv64I => assert_eq!(spec.latency, LatencyClass::Integer),
                Extension::M => assert!(matches!(
                    spec.latency,
                    LatencyClass::Multiply | LatencyClass::Divide
                )),
                extension => panic!("unexpected extension {extension:?}"),
            }
        }
    }

    #[test]
    fn register_register_family_round_trips_every_register_combination() {
        for spec in REGISTER_REGISTER_SPECS {
            for rd_number in 0..32 {
                let rd = IntReg::new(rd_number).expect("valid destination register");
                for rs1_number in 0..32 {
                    let rs1 = IntReg::new(rs1_number).expect("valid first source register");
                    for rs2_number in 0..32 {
                        let rs2 = IntReg::new(rs2_number).expect("valid second source register");
                        let word = encode_register_register(spec.id, rd, rs1, rs2)
                            .expect("family instruction should encode");
                        assert_eq!(
                            decode_register_register(word),
                            Ok(super::DecodedInstruction {
                                id: spec.id,
                                operands: DecodedOperands::RegisterRegister { rd, rs1, rs2 },
                            })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn register_register_family_rejects_other_instructions_and_selectors() {
        let zero = IntReg::new(0).expect("valid register number");
        assert_eq!(
            encode_register_register(InstructionId::Addi, zero, zero, zero),
            Err(EncodingError::UnsupportedInstruction(InstructionId::Addi))
        );
        assert_eq!(
            decode_register_register(0xfe00_0033),
            Err(DecodeError::UnsupportedEncoding(0xfe00_0033))
        );
        assert_eq!(
            register_register_instruction(InstructionFormat::RegisterRegisterWord, 2, 0),
            None
        );
    }

    #[test]
    fn instruction_metadata_distinguishes_mixed_register_files() {
        let load = InstructionId::Fld.register_use();
        assert_eq!(load.source1, Some(RegisterFile::Integer));
        assert_eq!(load.destination, Some(RegisterFile::FloatingPoint));

        let conversion = InstructionId::FcvtDW.register_use();
        assert_eq!(conversion.source1, Some(RegisterFile::Integer));
        assert_eq!(conversion.destination, Some(RegisterFile::FloatingPoint));

        let compare = InstructionId::FltD.register_use();
        assert_eq!(compare.source1, Some(RegisterFile::FloatingPoint));
        assert_eq!(compare.source2, Some(RegisterFile::FloatingPoint));
        assert_eq!(compare.destination, Some(RegisterFile::Integer));
    }

    #[test]
    fn memory_classes_cover_integer_fp_and_atomic_loads() {
        assert!(InstructionId::Ld.is_load());
        assert!(InstructionId::Flw.is_load());
        assert!(!InstructionId::LrD.is_load());
        assert!(InstructionId::LrD.is_atomic());
        assert!(!InstructionId::Ld.is_atomic());
    }
}
