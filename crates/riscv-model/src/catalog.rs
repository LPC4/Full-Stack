use super::{
    ControlFlowClass, Extension, ImmediateKind, InstructionFormat, InstructionId, InstructionSpec,
    LatencyClass, MemoryAccessClass, OperandKind, PrivilegeRequirement, RegisterFile, RegisterUse,
};

const UPPER_IMMEDIATE_OPERANDS: &[OperandKind] =
    &[OperandKind::IntegerRegister, OperandKind::Immediate];

macro_rules! define_upper_immediate_family {
    ($($id:ident => $opcode:literal),+ $(,)?) => {
        pub const UPPER_IMMEDIATE_SPECS: &[InstructionSpec] = &[
            $(InstructionSpec {
                id: InstructionId::$id,
                mask: 0x7f,
                match_bits: $opcode,
                format: InstructionFormat::UpperImmediate,
                operands: UPPER_IMMEDIATE_OPERANDS,
                immediate: Some(ImmediateKind::Upper20),
                extension: Extension::Rv64I,
                privilege: PrivilegeRequirement::Any,
                register_use: RegisterUse {
                    source1: None,
                    source2: None,
                    source3: None,
                    destination: Some(RegisterFile::Integer),
                },
                latency: LatencyClass::Integer,
                memory_access: MemoryAccessClass::None,
                control_flow: ControlFlowClass::Sequential,
            }),+
        ];
    };
}

define_upper_immediate_family! {
    Lui => 0x37,
    Auipc => 0x17,
}

const REGISTER_REGISTER_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::IntegerRegister,
    OperandKind::IntegerRegister,
];

macro_rules! define_register_register_family {
    ($($id:ident => ($format:ident, $extension:ident, $opcode:literal, $funct3:literal, $funct7:literal, $latency:ident)),+ $(,)?) => {
        pub const REGISTER_REGISTER_SPECS: &[InstructionSpec] = &[
            $(InstructionSpec {
                id: InstructionId::$id,
                mask: 0xfe00_707f,
                match_bits: ($funct7 << 25) | ($funct3 << 12) | $opcode,
                format: InstructionFormat::$format,
                operands: REGISTER_REGISTER_OPERANDS,
                immediate: None,
                extension: Extension::$extension,
                privilege: PrivilegeRequirement::Any,
                register_use: RegisterUse {
                    source1: Some(RegisterFile::Integer),
                    source2: Some(RegisterFile::Integer),
                    source3: None,
                    destination: Some(RegisterFile::Integer),
                },
                latency: LatencyClass::$latency,
                memory_access: MemoryAccessClass::None,
                control_flow: ControlFlowClass::Sequential,
            }),+
        ];
    };
}

define_register_register_family! {
    Add => (RegisterRegister, Rv64I, 0x33, 0, 0x00, Integer),
    Sub => (RegisterRegister, Rv64I, 0x33, 0, 0x20, Integer),
    Sll => (RegisterRegister, Rv64I, 0x33, 1, 0x00, Integer),
    Slt => (RegisterRegister, Rv64I, 0x33, 2, 0x00, Integer),
    Sltu => (RegisterRegister, Rv64I, 0x33, 3, 0x00, Integer),
    Xor => (RegisterRegister, Rv64I, 0x33, 4, 0x00, Integer),
    Srl => (RegisterRegister, Rv64I, 0x33, 5, 0x00, Integer),
    Sra => (RegisterRegister, Rv64I, 0x33, 5, 0x20, Integer),
    Or => (RegisterRegister, Rv64I, 0x33, 6, 0x00, Integer),
    And => (RegisterRegister, Rv64I, 0x33, 7, 0x00, Integer),
    Addw => (RegisterRegisterWord, Rv64I, 0x3b, 0, 0x00, Integer),
    Subw => (RegisterRegisterWord, Rv64I, 0x3b, 0, 0x20, Integer),
    Sllw => (RegisterRegisterWord, Rv64I, 0x3b, 1, 0x00, Integer),
    Srlw => (RegisterRegisterWord, Rv64I, 0x3b, 5, 0x00, Integer),
    Sraw => (RegisterRegisterWord, Rv64I, 0x3b, 5, 0x20, Integer),
    Mul => (RegisterRegister, M, 0x33, 0, 0x01, Multiply),
    Mulh => (RegisterRegister, M, 0x33, 1, 0x01, Multiply),
    Mulhsu => (RegisterRegister, M, 0x33, 2, 0x01, Multiply),
    Mulhu => (RegisterRegister, M, 0x33, 3, 0x01, Multiply),
    Div => (RegisterRegister, M, 0x33, 4, 0x01, Divide),
    Divu => (RegisterRegister, M, 0x33, 5, 0x01, Divide),
    Rem => (RegisterRegister, M, 0x33, 6, 0x01, Divide),
    Remu => (RegisterRegister, M, 0x33, 7, 0x01, Divide),
    Mulw => (RegisterRegisterWord, M, 0x3b, 0, 0x01, Multiply),
    Divw => (RegisterRegisterWord, M, 0x3b, 4, 0x01, Divide),
    Divuw => (RegisterRegisterWord, M, 0x3b, 5, 0x01, Divide),
    Remw => (RegisterRegisterWord, M, 0x3b, 6, 0x01, Divide),
    Remuw => (RegisterRegisterWord, M, 0x3b, 7, 0x01, Divide),
}

const IMMEDIATE_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::IntegerRegister,
    OperandKind::Immediate,
];
const STORE_BRANCH_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::IntegerRegister,
    OperandKind::Immediate,
];
const JUMP_OPERANDS: &[OperandKind] = &[OperandKind::IntegerRegister, OperandKind::Immediate];
const FENCE_OPERANDS: &[OperandKind] = &[OperandKind::FenceSet, OperandKind::FenceSet];
const CSR_REGISTER_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::Csr,
    OperandKind::IntegerRegister,
];
const CSR_IMMEDIATE_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::Csr,
    OperandKind::Immediate,
];
const NO_OPERANDS: &[OperandKind] = &[];

macro_rules! define_base_integer_family {
    ($($id:ident => ($format:ident, $mask:literal, $match_bits:literal, $operands:ident, $immediate:expr, $memory:ident, $control:ident)),+ $(,)?) => {
        pub const BASE_INTEGER_SPECS: &[InstructionSpec] = &[
            $(InstructionSpec {
                id: InstructionId::$id,
                mask: $mask,
                match_bits: $match_bits,
                format: InstructionFormat::$format,
                operands: $operands,
                immediate: $immediate,
                extension: InstructionId::$id.extension(),
                privilege: InstructionId::$id.privilege_requirement(),
                register_use: InstructionId::$id.register_use(),
                latency: LatencyClass::Integer,
                memory_access: MemoryAccessClass::$memory,
                control_flow: ControlFlowClass::$control,
            }),+
        ];
    };
}

define_base_integer_family! {
    Jal => (Jump, 0x0000_007f, 0x0000_006f, JUMP_OPERANDS, Some(ImmediateKind::Jump21), None, DirectJump),
    Jalr => (JumpRegister, 0x0000_707f, 0x0000_0067, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, IndirectJump),
    Beq => (Branch, 0x0000_707f, 0x0000_0063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Bne => (Branch, 0x0000_707f, 0x0000_1063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Blt => (Branch, 0x0000_707f, 0x0000_4063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Bge => (Branch, 0x0000_707f, 0x0000_5063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Bltu => (Branch, 0x0000_707f, 0x0000_6063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Bgeu => (Branch, 0x0000_707f, 0x0000_7063, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Branch13), None, Branch),
    Lb => (Load, 0x0000_707f, 0x0000_0003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Lh => (Load, 0x0000_707f, 0x0000_1003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Lw => (Load, 0x0000_707f, 0x0000_2003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Ld => (Load, 0x0000_707f, 0x0000_3003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Lbu => (Load, 0x0000_707f, 0x0000_4003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Lhu => (Load, 0x0000_707f, 0x0000_5003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Lwu => (Load, 0x0000_707f, 0x0000_6003, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), Load, Sequential),
    Sb => (Store, 0x0000_707f, 0x0000_0023, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Signed12), Store, Sequential),
    Sh => (Store, 0x0000_707f, 0x0000_1023, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Signed12), Store, Sequential),
    Sw => (Store, 0x0000_707f, 0x0000_2023, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Signed12), Store, Sequential),
    Sd => (Store, 0x0000_707f, 0x0000_3023, STORE_BRANCH_OPERANDS, Some(ImmediateKind::Signed12), Store, Sequential),
    Addi => (Immediate, 0x0000_707f, 0x0000_0013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Slti => (Immediate, 0x0000_707f, 0x0000_2013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Sltiu => (Immediate, 0x0000_707f, 0x0000_3013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Xori => (Immediate, 0x0000_707f, 0x0000_4013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Ori => (Immediate, 0x0000_707f, 0x0000_6013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Andi => (Immediate, 0x0000_707f, 0x0000_7013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Slli => (ShiftImmediate, 0xfc00_707f, 0x0000_1013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift6), None, Sequential),
    Srli => (ShiftImmediate, 0xfc00_707f, 0x0000_5013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift6), None, Sequential),
    Srai => (ShiftImmediate, 0xfc00_707f, 0x4000_5013, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift6), None, Sequential),
    Addiw => (ImmediateWord, 0x0000_707f, 0x0000_001b, IMMEDIATE_OPERANDS, Some(ImmediateKind::Signed12), None, Sequential),
    Slliw => (ShiftImmediateWord, 0xfe00_707f, 0x0000_101b, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift5), None, Sequential),
    Srliw => (ShiftImmediateWord, 0xfe00_707f, 0x0000_501b, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift5), None, Sequential),
    Sraiw => (ShiftImmediateWord, 0xfe00_707f, 0x4000_501b, IMMEDIATE_OPERANDS, Some(ImmediateKind::Shift5), None, Sequential),
    Fence => (Fence, 0x000f_ffff, 0x0000_000f, FENCE_OPERANDS, Some(ImmediateKind::Fence12), None, Sequential),
    FenceI => (FenceI, 0xffff_ffff, 0x0000_100f, NO_OPERANDS, None, None, Sequential),
    Ecall => (System, 0xffff_ffff, 0x0000_0073, NO_OPERANDS, None, None, Environment),
    Ebreak => (System, 0xffff_ffff, 0x0010_0073, NO_OPERANDS, None, None, Environment),
    Mret => (System, 0xffff_ffff, 0x3020_0073, NO_OPERANDS, None, None, TrapReturn),
    Sret => (System, 0xffff_ffff, 0x1020_0073, NO_OPERANDS, None, None, TrapReturn),
    SfenceVma => (System, 0xffff_ffff, 0x1200_0073, NO_OPERANDS, None, None, Sequential),
    Wfi => (System, 0xffff_ffff, 0x1050_0073, NO_OPERANDS, None, None, Sequential),
    Csrrw => (CsrRegister, 0x0000_707f, 0x0000_1073, CSR_REGISTER_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
    Csrrs => (CsrRegister, 0x0000_707f, 0x0000_2073, CSR_REGISTER_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
    Csrrc => (CsrRegister, 0x0000_707f, 0x0000_3073, CSR_REGISTER_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
    Csrrwi => (CsrImmediate, 0x0000_707f, 0x0000_5073, CSR_IMMEDIATE_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
    Csrrsi => (CsrImmediate, 0x0000_707f, 0x0000_6073, CSR_IMMEDIATE_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
    Csrrci => (CsrImmediate, 0x0000_707f, 0x0000_7073, CSR_IMMEDIATE_OPERANDS, Some(ImmediateKind::Csr12), None, Sequential),
}

macro_rules! define_atomic_family {
    ($($id:ident => ($mask:literal, $match_bits:literal)),+ $(,)?) => {
        pub const ATOMIC_SPECS: &[InstructionSpec] = &[
            $(InstructionSpec {
                id: InstructionId::$id,
                mask: $mask,
                match_bits: $match_bits,
                format: InstructionFormat::Atomic,
                operands: REGISTER_REGISTER_OPERANDS,
                immediate: None,
                extension: Extension::A,
                privilege: PrivilegeRequirement::Any,
                register_use: InstructionId::$id.register_use(),
                latency: LatencyClass::Atomic,
                memory_access: MemoryAccessClass::Atomic,
                control_flow: ControlFlowClass::Sequential,
            }),+
        ];
    };
}

define_atomic_family! {
    LrW => (0xf9f0_707f, 0x1000_202f),
    LrD => (0xf9f0_707f, 0x1000_302f),
    ScW => (0xf800_707f, 0x1800_202f),
    ScD => (0xf800_707f, 0x1800_302f),
    AmoaddW => (0xf800_707f, 0x0000_202f),
    AmoaddD => (0xf800_707f, 0x0000_302f),
    AmoswapW => (0xf800_707f, 0x0800_202f),
    AmoswapD => (0xf800_707f, 0x0800_302f),
    AmoxorW => (0xf800_707f, 0x2000_202f),
    AmoxorD => (0xf800_707f, 0x2000_302f),
    AmoorW => (0xf800_707f, 0x4000_202f),
    AmoorD => (0xf800_707f, 0x4000_302f),
    AmoandW => (0xf800_707f, 0x6000_202f),
    AmoandD => (0xf800_707f, 0x6000_302f),
    AmominW => (0xf800_707f, 0x8000_202f),
    AmominD => (0xf800_707f, 0x8000_302f),
    AmomaxW => (0xf800_707f, 0xa000_202f),
    AmomaxD => (0xf800_707f, 0xa000_302f),
    AmominuW => (0xf800_707f, 0xc000_202f),
    AmominuD => (0xf800_707f, 0xc000_302f),
    AmomaxuW => (0xf800_707f, 0xe000_202f),
    AmomaxuD => (0xf800_707f, 0xe000_302f),
}

const FLOAT_LOAD_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::IntegerRegister,
    OperandKind::Immediate,
];
const FLOAT_STORE_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::IntegerRegister,
    OperandKind::Immediate,
];
const FLOAT_BINARY_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::RoundingMode,
];
const FLOAT_UNARY_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::RoundingMode,
];
const FLOAT_TO_INT_OPERANDS: &[OperandKind] = &[
    OperandKind::IntegerRegister,
    OperandKind::FloatingRegister,
    OperandKind::RoundingMode,
];
const INT_TO_FLOAT_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::IntegerRegister,
    OperandKind::RoundingMode,
];
const FLOAT_FUSED_OPERANDS: &[OperandKind] = &[
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::FloatingRegister,
    OperandKind::RoundingMode,
];

macro_rules! define_floating_family {
    ($($id:ident => ($format:ident, $mask:literal, $match_bits:literal, $operands:ident, $immediate:expr, $memory:ident)),+ $(,)?) => {
        pub const FLOATING_SPECS: &[InstructionSpec] = &[
            $(InstructionSpec {
                id: InstructionId::$id,
                mask: $mask,
                match_bits: $match_bits,
                format: InstructionFormat::$format,
                operands: $operands,
                immediate: $immediate,
                extension: InstructionId::$id.extension(),
                privilege: PrivilegeRequirement::Any,
                register_use: InstructionId::$id.register_use(),
                latency: LatencyClass::FloatingPoint,
                memory_access: MemoryAccessClass::$memory,
                control_flow: ControlFlowClass::Sequential,
            }),+
        ];
    };
}

define_floating_family! {
    Flw => (FloatingLoad, 0x0000_707f, 0x0000_2007, FLOAT_LOAD_OPERANDS, Some(ImmediateKind::Signed12), Load),
    Fld => (FloatingLoad, 0x0000_707f, 0x0000_3007, FLOAT_LOAD_OPERANDS, Some(ImmediateKind::Signed12), Load),
    Fsw => (FloatingStore, 0x0000_707f, 0x0000_2027, FLOAT_STORE_OPERANDS, Some(ImmediateKind::Signed12), Store),
    Fsd => (FloatingStore, 0x0000_707f, 0x0000_3027, FLOAT_STORE_OPERANDS, Some(ImmediateKind::Signed12), Store),
    FaddS => (FloatingOp, 0xfe00_007f, 0x0000_0053, FLOAT_BINARY_OPERANDS, None, None),
    FaddD => (FloatingOp, 0xfe00_007f, 0x0200_0053, FLOAT_BINARY_OPERANDS, None, None),
    FsubS => (FloatingOp, 0xfe00_007f, 0x0800_0053, FLOAT_BINARY_OPERANDS, None, None),
    FsubD => (FloatingOp, 0xfe00_007f, 0x0a00_0053, FLOAT_BINARY_OPERANDS, None, None),
    FmulS => (FloatingOp, 0xfe00_007f, 0x1000_0053, FLOAT_BINARY_OPERANDS, None, None),
    FmulD => (FloatingOp, 0xfe00_007f, 0x1200_0053, FLOAT_BINARY_OPERANDS, None, None),
    FdivS => (FloatingOp, 0xfe00_007f, 0x1800_0053, FLOAT_BINARY_OPERANDS, None, None),
    FdivD => (FloatingOp, 0xfe00_007f, 0x1a00_0053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjS => (FloatingOp, 0xfe00_707f, 0x2000_0053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjD => (FloatingOp, 0xfe00_707f, 0x2200_0053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjnS => (FloatingOp, 0xfe00_707f, 0x2000_1053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjnD => (FloatingOp, 0xfe00_707f, 0x2200_1053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjxS => (FloatingOp, 0xfe00_707f, 0x2000_2053, FLOAT_BINARY_OPERANDS, None, None),
    FsgnjxD => (FloatingOp, 0xfe00_707f, 0x2200_2053, FLOAT_BINARY_OPERANDS, None, None),
    FminS => (FloatingOp, 0xfe00_707f, 0x2800_0053, FLOAT_BINARY_OPERANDS, None, None),
    FminD => (FloatingOp, 0xfe00_707f, 0x2a00_0053, FLOAT_BINARY_OPERANDS, None, None),
    FmaxS => (FloatingOp, 0xfe00_707f, 0x2800_1053, FLOAT_BINARY_OPERANDS, None, None),
    FmaxD => (FloatingOp, 0xfe00_707f, 0x2a00_1053, FLOAT_BINARY_OPERANDS, None, None),
    FsqrtS => (FloatingOp, 0xfff0_007f, 0x5800_0053, FLOAT_UNARY_OPERANDS, None, None),
    FsqrtD => (FloatingOp, 0xfff0_007f, 0x5a00_0053, FLOAT_UNARY_OPERANDS, None, None),
    FleS => (FloatingOp, 0xfe00_707f, 0xa000_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FleD => (FloatingOp, 0xfe00_707f, 0xa200_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FltS => (FloatingOp, 0xfe00_707f, 0xa000_1053, FLOAT_TO_INT_OPERANDS, None, None),
    FltD => (FloatingOp, 0xfe00_707f, 0xa200_1053, FLOAT_TO_INT_OPERANDS, None, None),
    FeqS => (FloatingOp, 0xfe00_707f, 0xa000_2053, FLOAT_TO_INT_OPERANDS, None, None),
    FeqD => (FloatingOp, 0xfe00_707f, 0xa200_2053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtWS => (FloatingOp, 0xfff0_007f, 0xc000_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtWuS => (FloatingOp, 0xfff0_007f, 0xc010_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtLS => (FloatingOp, 0xfff0_007f, 0xc020_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtLuS => (FloatingOp, 0xfff0_007f, 0xc030_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtWD => (FloatingOp, 0xfff0_007f, 0xc200_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtWuD => (FloatingOp, 0xfff0_007f, 0xc210_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtLD => (FloatingOp, 0xfff0_007f, 0xc220_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtLuD => (FloatingOp, 0xfff0_007f, 0xc230_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FcvtSW => (FloatingOp, 0xfff0_007f, 0xd000_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtSWu => (FloatingOp, 0xfff0_007f, 0xd010_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtSL => (FloatingOp, 0xfff0_007f, 0xd020_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtSLu => (FloatingOp, 0xfff0_007f, 0xd030_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtDW => (FloatingOp, 0xfff0_007f, 0xd200_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtDWu => (FloatingOp, 0xfff0_007f, 0xd210_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtDL => (FloatingOp, 0xfff0_007f, 0xd220_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtDLu => (FloatingOp, 0xfff0_007f, 0xd230_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FcvtSD => (FloatingOp, 0xfff0_007f, 0x4010_0053, FLOAT_UNARY_OPERANDS, None, None),
    FcvtDS => (FloatingOp, 0xfff0_007f, 0x4a00_0053, FLOAT_UNARY_OPERANDS, None, None),
    FmvXW => (FloatingOp, 0xfff0_707f, 0xe000_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FmvXD => (FloatingOp, 0xfff0_707f, 0xe200_0053, FLOAT_TO_INT_OPERANDS, None, None),
    FclassS => (FloatingOp, 0xfff0_707f, 0xe000_1053, FLOAT_TO_INT_OPERANDS, None, None),
    FclassD => (FloatingOp, 0xfff0_707f, 0xe200_1053, FLOAT_TO_INT_OPERANDS, None, None),
    FmvWX => (FloatingOp, 0xfff0_707f, 0xf000_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FmvDX => (FloatingOp, 0xfff0_707f, 0xf200_0053, INT_TO_FLOAT_OPERANDS, None, None),
    FmaddS => (FloatingFused, 0x0600_007f, 0x0000_0043, FLOAT_FUSED_OPERANDS, None, None),
    FmaddD => (FloatingFused, 0x0600_007f, 0x0200_0043, FLOAT_FUSED_OPERANDS, None, None),
    FmsubS => (FloatingFused, 0x0600_007f, 0x0000_0047, FLOAT_FUSED_OPERANDS, None, None),
    FmsubD => (FloatingFused, 0x0600_007f, 0x0200_0047, FLOAT_FUSED_OPERANDS, None, None),
    FnmsubS => (FloatingFused, 0x0600_007f, 0x0000_004b, FLOAT_FUSED_OPERANDS, None, None),
    FnmsubD => (FloatingFused, 0x0600_007f, 0x0200_004b, FLOAT_FUSED_OPERANDS, None, None),
    FnmaddS => (FloatingFused, 0x0600_007f, 0x0000_004f, FLOAT_FUSED_OPERANDS, None, None),
    FnmaddD => (FloatingFused, 0x0600_007f, 0x0200_004f, FLOAT_FUSED_OPERANDS, None, None),
}
