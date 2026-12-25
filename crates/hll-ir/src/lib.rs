//! Shared typed IR, checked type layouts, and validation for compiler consumers.
#![expect(
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    reason = "IR layout and validation use exhaustive recursive dispatch"
)]

pub mod block;
pub mod cfg;
pub mod instruction;
pub mod ops;
pub mod program;
pub mod types;
mod value_checks;
pub mod values;
pub mod verify;

pub use block::IrBlock;
pub use instruction::{IrAsmOp, IrAsmPlace, IrInstruction, IrTerminator};
pub use ops::{IrCastMode, IrCmpOp, IrMathOp, IrUnaryOp};
pub use program::{
    IrExternFn, IrFunction, IrGlobalString, IrGlobalVar, IrParam, IrProgram, IrTypeAlias,
};
pub use types::{
    FloatWidth, IntWidth, IrType, TypeLayout, TypeLayoutError, type_layout, type_resolves_to_void,
};
pub use values::{IrLabel, IrRegister, IrValue};
pub use verify::{
    VerifierError, VerifierErrors, VerifierInvariant, VerifierLocation, VerifierSource,
    verify_function, verify_program,
};
