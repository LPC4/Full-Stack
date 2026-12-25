//! Checks that need a well-formed CFG and one definition per value.

use crate::cfg::Cfg;
use crate::verify::{ErrorCollector, VerifierInvariant, block_error, instruction_definition};
use crate::{
    FloatWidth, IrBlock, IrCastMode, IrFunction, IrInstruction, IrMathOp, IrProgram, IrRegister,
    IrTerminator, IrType, IrUnaryOp, IrValue,
};
use std::collections::{BTreeSet, HashMap};

/// How the backend holds a value. Integers and pointers share registers, so mixing them is legal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Word,
    Float(FloatWidth),
    Composite,
    // A stack slot: its address as a word, or its bytes where a composite is expected.
    Slot,
    Void,
}

struct Signature<'a> {
    params: Vec<&'a IrType>,
    result: &'a IrType,
}

/// Types and signatures of the module a function belongs to.
#[derive(Default)]
pub(crate) struct ModuleTypes<'a> {
    aliases: HashMap<&'a str, &'a IrType>,
    signatures: HashMap<&'a str, Signature<'a>>,
}

impl<'a> ModuleTypes<'a> {
    pub(crate) fn new(program: &'a IrProgram) -> Self {
        let externs = program.extern_fns.iter().map(|external| {
            let signature = Signature {
                params: external.params.iter().collect(),
                result: &external.return_type,
            };
            (external.name.as_str(), signature)
        });
        let functions = program.functions.iter().map(|function| {
            let signature = Signature {
                // The caller passes the hidden result pointer without listing it.
                params: function
                    .params
                    .iter()
                    .filter(|param| !is_hidden_result(&param.register))
                    .map(|param| &param.ty)
                    .collect(),
                result: &function.return_type,
            };
            (function.name.as_str(), signature)
        });
        Self {
            aliases: program
                .type_aliases
                .iter()
                .map(|alias| (alias.name.as_str(), &alias.ty))
                .collect(),
            signatures: externs.chain(functions).collect(),
        }
    }

    // `None` when the type cannot be resolved here; the layout check reports real errors.
    fn class(&self, ty: &IrType) -> Option<Class> {
        let mut ty = ty;
        for _ in 0..=self.aliases.len() {
            return Some(match ty {
                IrType::Named(name) => {
                    ty = self.aliases.get(name.as_str())?;
                    continue;
                }
                IrType::Void => Class::Void,
                IrType::Float(width) => Class::Float(*width),
                IrType::Aggregate(_) | IrType::Array { .. } | IrType::Slice(_) => Class::Composite,
                IrType::Integer(_) | IrType::Pointer(_) | IrType::FunctionPointer { .. } => {
                    Class::Word
                }
            });
        }
        None
    }
}

fn is_hidden_result(register: &IrRegister) -> bool {
    matches!(register, IrRegister::Named(name) if name == "__sret")
}

// Where a value becomes available: a block and the instruction that defines it.
#[derive(Clone, Copy)]
struct Position {
    block: usize,
    instruction: usize,
}

pub(crate) fn check(function: &IrFunction, module: &ModuleTypes<'_>, errors: &mut ErrorCollector) {
    let cfg = Cfg::new(function);
    let mut checker = Checker {
        function,
        module,
        positions: HashMap::new(),
        classes: HashMap::new(),
        errors,
    };
    checker.record_definitions();
    for (index, block) in function.blocks.iter().enumerate() {
        checker.check_phis(&cfg, index, block);
        checker.check_dominance(&cfg, index, block);
        for instruction in &block.instructions {
            checker.check_types(block, instruction);
        }
        checker.check_terminator_types(block);
    }
}

struct Checker<'a, 'b> {
    function: &'a IrFunction,
    module: &'a ModuleTypes<'a>,
    // Computed values only: parameters and stack slots exist for the whole call.
    positions: HashMap<&'a IrRegister, Position>,
    classes: HashMap<&'a IrRegister, Class>,
    errors: &'b mut ErrorCollector,
}

impl Checker<'_, '_> {
    fn record_definitions(&mut self) {
        for param in &self.function.params {
            if let Some(class) = self.module.class(&param.ty) {
                self.classes.insert(&param.register, class);
            }
        }
        for (block, contents) in self.function.blocks.iter().enumerate() {
            for (instruction, item) in contents.instructions.iter().enumerate() {
                let Some((dest, _)) = instruction_definition(item) else {
                    continue;
                };
                if !matches!(item, IrInstruction::Alloc { .. }) {
                    let position = Position { block, instruction };
                    self.positions.insert(dest, position);
                }
                if let Some(class) = self.result_class(item) {
                    self.classes.insert(dest, class);
                }
            }
        }
    }

    fn result_class(&self, instruction: &IrInstruction) -> Option<Class> {
        match instruction {
            IrInstruction::Alloc { .. } => Some(Class::Slot),
            IrInstruction::Load { ty, .. }
            | IrInstruction::Math { ty, .. }
            | IrInstruction::Unary { ty, .. }
            | IrInstruction::Cast { ty, .. }
            | IrInstruction::Phi { ty, .. } => self.module.class(ty),
            IrInstruction::Call { function, .. } => self
                .module
                .signatures
                .get(function.as_str())
                .and_then(|signature| self.module.class(signature.result)),
            IrInstruction::IndirectCall {
                callee_ty: IrType::FunctionPointer { return_type, .. },
                ..
            } => self.module.class(return_type),
            IrInstruction::IndirectCall { .. } => None,
            _ => Some(Class::Word),
        }
    }

    fn report(&mut self, block: &IrBlock, invariant: VerifierInvariant, message: String) {
        self.errors
            .push(block_error(self.function, block, invariant, message));
    }

    fn check_phis(&mut self, cfg: &Cfg, index: usize, block: &IrBlock) {
        let expected = cfg
            .predecessors(index)
            .iter()
            .map(|&block| self.function.blocks[block].label.0.as_str())
            .collect::<BTreeSet<_>>();
        let mut past_phis = false;
        for instruction in &block.instructions {
            let IrInstruction::Phi { dest, incoming, .. } = instruction else {
                past_phis |= !matches!(
                    instruction,
                    IrInstruction::Comment(_) | IrInstruction::SourceLine { .. }
                );
                continue;
            };
            if past_phis {
                self.report(
                    block,
                    VerifierInvariant::MisplacedPhi,
                    format!("phi `{dest}` must come before the block's other instructions"),
                );
            }
            let labels = incoming
                .iter()
                .map(|(_, label)| label.0.as_str())
                .collect::<BTreeSet<_>>();
            if labels != expected || labels.len() != incoming.len() {
                self.report(
                    block,
                    VerifierInvariant::PhiEdgeMismatch,
                    format!(
                        "phi `{dest}` must have one value for each predecessor; expected {expected:?}, found {:?}",
                        incoming.iter().map(|(_, label)| &label.0).collect::<Vec<_>>()
                    ),
                );
                continue;
            }
            for (value, label) in incoming {
                let IrValue::Register(register) = value else {
                    continue;
                };
                let Some(&predecessor) = cfg
                    .predecessors(index)
                    .iter()
                    .find(|&&block| self.function.blocks[block].label == *label)
                else {
                    continue;
                };
                // The value is read at the end of the predecessor, not in this block.
                self.check_available(cfg, block, register, predecessor, usize::MAX);
            }
        }
    }

    fn check_dominance(&mut self, cfg: &Cfg, index: usize, block: &IrBlock) {
        for (position, instruction) in block.instructions.iter().enumerate() {
            if matches!(instruction, IrInstruction::Phi { .. }) {
                continue;
            }
            instruction.for_each_use(|register| {
                self.check_available(cfg, block, register, index, position);
            });
        }
        if let Some(
            IrTerminator::Return(Some(IrValue::Register(register)))
            | IrTerminator::Branch {
                cond: IrValue::Register(register),
                ..
            },
        ) = &block.terminator
        {
            self.check_available(cfg, block, register, index, usize::MAX);
        }
    }

    fn check_available(
        &mut self,
        cfg: &Cfg,
        block: &IrBlock,
        register: &IrRegister,
        used_in: usize,
        before: usize,
    ) {
        let Some(&defined) = self.positions.get(register) else {
            return;
        };
        let available = if defined.block == used_in {
            defined.instruction < before
        } else {
            // Unreachable code never runs, so it has no order to respect.
            !cfg.is_reachable(used_in) || cfg.dominates(defined.block, used_in)
        };
        if !available {
            self.report(
                block,
                VerifierInvariant::UseBeforeDefinition,
                format!("value `{register}` is not defined on every path to this use"),
            );
        }
    }

    fn value_class(&self, value: &IrValue) -> Option<Class> {
        match value {
            IrValue::Register(register) => self.classes.get(register).copied(),
            // A float constant takes the width of its context.
            IrValue::Float(_) => None,
            IrValue::Integer(_) | IrValue::Bool(_) | IrValue::Null | IrValue::GlobalString(_) => {
                Some(Class::Word)
            }
        }
    }

    // `None` for `expected` or an unknown value means there is nothing to compare.
    fn expect(&mut self, block: &IrBlock, value: &IrValue, expected: Option<Class>, role: &str) {
        let Some(expected) = expected else {
            return;
        };
        let matches = match (value, self.value_class(value)) {
            (IrValue::Float(_), _) => matches!(expected, Class::Float(_)),
            (_, None) => true,
            (_, Some(Class::Slot)) => matches!(expected, Class::Word | Class::Composite),
            (_, Some(actual)) => actual == expected,
        };
        if !matches {
            self.report(
                block,
                VerifierInvariant::OperandTypeMismatch,
                format!("{role} `{value}` does not have the expected {expected:?} type"),
            );
        }
    }

    // Calls and returns also accept a pointer to a composite, which is how the ABI passes one.
    fn expect_by_abi(
        &mut self,
        block: &IrBlock,
        value: &IrValue,
        expected: Option<Class>,
        role: &str,
    ) {
        let through_pointer = expected == Some(Class::Composite)
            && matches!(value, IrValue::Register(_))
            && self.value_class(value) == Some(Class::Word);
        if !through_pointer {
            self.expect(block, value, expected, role);
        }
    }

    fn expect_pointer(&mut self, block: &IrBlock, register: &IrRegister) {
        let value = IrValue::Register(register.clone());
        self.expect(block, &value, Some(Class::Word), "pointer");
    }

    // Scalar operations only: returns their class, or reports a composite or void type.
    fn scalar(&mut self, block: &IrBlock, ty: &IrType, operation: &str) -> Option<Class> {
        let class = self.module.class(ty)?;
        if matches!(class, Class::Word | Class::Float(_)) {
            return Some(class);
        }
        self.report(
            block,
            VerifierInvariant::UnsupportedOperation,
            format!("{operation} is not defined for type `{ty}`"),
        );
        None
    }

    fn check_types(&mut self, block: &IrBlock, instruction: &IrInstruction) {
        match instruction {
            IrInstruction::Load { ptr, .. } | IrInstruction::HeapFree { ptr } => {
                self.expect_pointer(block, ptr);
            }
            IrInstruction::Store { ty, value, ptr, .. } => {
                self.expect_pointer(block, ptr);
                let class = self.module.class(ty);
                self.expect(block, value, class, "stored value");
            }
            IrInstruction::Offset { ptr, bytes, .. } => {
                self.expect_pointer(block, ptr);
                self.expect(block, bytes, Some(Class::Word), "offset");
            }
            IrInstruction::Index { base_ptr, idx, .. } => {
                self.expect_pointer(block, base_ptr);
                self.expect(block, idx, Some(Class::Word), "index");
            }
            IrInstruction::HeapAlloc {
                count: Some(count), ..
            } => self.expect(block, count, Some(Class::Word), "count"),
            IrInstruction::Math {
                op, ty, lhs, rhs, ..
            } => {
                let class = self.scalar(block, ty, &op.to_string());
                if matches!(class, Some(Class::Float(_)))
                    && !matches!(
                        op,
                        IrMathOp::Add
                            | IrMathOp::Sub
                            | IrMathOp::Mul
                            | IrMathOp::Div
                            | IrMathOp::SDiv
                    )
                {
                    self.unsupported(block, &op.to_string(), ty);
                }
                self.expect(block, lhs, class, "operand");
                self.expect(block, rhs, class, "operand");
            }
            IrInstruction::Cmp {
                op, ty, lhs, rhs, ..
            } => {
                let class = self.scalar(block, ty, &op.to_string());
                self.expect(block, lhs, class, "operand");
                self.expect(block, rhs, class, "operand");
            }
            IrInstruction::Unary { op, ty, value, .. } => {
                let class = self.scalar(block, ty, &op.to_string());
                if matches!(class, Some(Class::Float(_))) && *op != IrUnaryOp::Neg {
                    self.unsupported(block, &op.to_string(), ty);
                }
                self.expect(block, value, class, "operand");
            }
            IrInstruction::Cast {
                mode, value, ty, ..
            } => self.check_cast(block, *mode, value, ty),
            IrInstruction::Phi { ty, incoming, .. } => {
                let class = self.scalar(block, ty, "phi");
                for (value, _) in incoming {
                    self.expect(block, value, class, "phi value");
                }
            }
            IrInstruction::Call { function, args, .. } => {
                let module = self.module;
                if let Some(signature) = module.signatures.get(function.as_str()) {
                    self.check_arguments(block, function, &signature.params, args);
                }
            }
            IrInstruction::IndirectCall {
                callee,
                callee_ty,
                args,
                ..
            } => {
                self.expect(block, callee, Some(Class::Word), "callee");
                if let IrType::FunctionPointer { params, .. } = callee_ty {
                    let params = params.iter().collect::<Vec<_>>();
                    self.check_arguments(block, &callee.to_string(), &params, args);
                }
            }
            IrInstruction::HeapAlloc { count: None, .. }
            | IrInstruction::Alloc { .. }
            | IrInstruction::Comment(_)
            | IrInstruction::SourceLine { .. }
            | IrInstruction::InlineAsm { .. }
            | IrInstruction::GlobalRef { .. }
            | IrInstruction::FunctionAddr { .. } => {}
        }
    }

    fn unsupported(&mut self, block: &IrBlock, operation: &str, ty: &IrType) {
        self.report(
            block,
            VerifierInvariant::UnsupportedOperation,
            format!("{operation} is not defined for type `{ty}`"),
        );
    }

    fn check_cast(&mut self, block: &IrBlock, mode: IrCastMode, value: &IrValue, ty: &IrType) {
        let Some(target) = self.scalar(block, ty, "cast") else {
            return;
        };
        let source = self.value_class(value);
        let from_float =
            matches!(value, IrValue::Float(_)) || matches!(source, Some(Class::Float(_)));
        let to_float = matches!(target, Class::Float(_));
        let known = source.is_some() || matches!(value, IrValue::Float(_));
        let valid = match mode {
            IrCastMode::F2i => from_float && !to_float,
            IrCastMode::I2f => !from_float && to_float,
            _ => from_float == to_float,
        };
        if source == Some(Class::Composite) || known && !valid {
            self.report(
                block,
                VerifierInvariant::OperandTypeMismatch,
                format!("cast cannot convert `{value}` to `{ty}`"),
            );
        }
    }

    fn check_arguments(
        &mut self,
        block: &IrBlock,
        callee: &str,
        params: &[&IrType],
        args: &[IrValue],
    ) {
        if params.len() != args.len() {
            self.report(
                block,
                VerifierInvariant::CallMismatch,
                format!(
                    "call to `{callee}` passes {} arguments, expected {}",
                    args.len(),
                    params.len()
                ),
            );
            return;
        }
        for (param, arg) in params.iter().zip(args) {
            let class = self.module.class(param);
            self.expect_by_abi(block, arg, class, "argument");
        }
    }

    fn check_terminator_types(&mut self, block: &IrBlock) {
        match &block.terminator {
            Some(IrTerminator::Return(Some(value))) => {
                let class = self.module.class(&self.function.return_type);
                self.expect_by_abi(block, value, class, "returned value");
            }
            Some(IrTerminator::Branch { cond, .. }) => {
                self.expect(block, cond, Some(Class::Word), "condition");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IntWidth, IrLabel, IrParam, VerifierInvariant as Invariant, verify_program};

    const I32: IrType = IrType::Integer(IntWidth::I32);
    const F64: IrType = IrType::Float(FloatWidth::F64);

    fn reg(name: &str) -> IrRegister {
        IrRegister::Named(name.to_owned())
    }

    fn value(name: &str) -> IrValue {
        IrValue::Register(reg(name))
    }

    fn pair() -> IrType {
        IrType::Aggregate(vec![("a".to_owned(), I32), ("b".to_owned(), I32)])
    }

    fn add(dest: &str, lhs: IrValue) -> IrInstruction {
        math(dest, IrMathOp::Add, I32, lhs)
    }

    fn math(dest: &str, op: IrMathOp, ty: IrType, lhs: IrValue) -> IrInstruction {
        let rhs = lhs.clone();
        IrInstruction::Math {
            dest: reg(dest),
            op,
            ty,
            lhs,
            rhs,
        }
    }

    fn phi(incoming: &[(&str, &str)]) -> IrInstruction {
        IrInstruction::Phi {
            dest: reg("joined"),
            ty: I32,
            incoming: incoming
                .iter()
                .map(|(name, label)| (value(name), IrLabel::new(*label)))
                .collect(),
        }
    }

    fn block(label: &str, instructions: Vec<IrInstruction>, terminator: IrTerminator) -> IrBlock {
        let mut block = IrBlock::new(label);
        block.instructions = instructions;
        block.set_terminator(terminator);
        block
    }

    fn jump(label: &str) -> IrTerminator {
        IrTerminator::Jump(IrLabel::new(label))
    }

    fn branch(then_label: &str, else_label: &str) -> IrTerminator {
        IrTerminator::Branch {
            cond: value("flag"),
            then_label: IrLabel::new(then_label),
            else_label: IrLabel::new(else_label),
        }
    }

    fn ret(name: &str) -> IrTerminator {
        IrTerminator::Return(Some(value(name)))
    }

    // `f(flag: i32, real: f64, both: pair) -> i32`
    fn verify(blocks: Vec<IrBlock>) -> Vec<Invariant> {
        let mut function = IrFunction::new("f", I32);
        for (name, ty) in [("flag", I32), ("real", F64), ("both", pair())] {
            function.push_param(IrParam {
                ty,
                register: reg(name),
            });
        }
        function.blocks = blocks;
        let mut program = IrProgram::new("test");
        program.push_function(function);
        verify_program(&program)
            .err()
            .map(|errors| errors.errors.iter().map(|error| error.invariant).collect())
            .unwrap_or_default()
    }

    fn verify_one(instruction: IrInstruction) -> Vec<Invariant> {
        verify(vec![block("entry", vec![instruction], ret("flag"))])
    }

    fn diamond(join: Vec<IrInstruction>, result: &str) -> Vec<Invariant> {
        verify(vec![
            block("entry", Vec::new(), branch("left", "right")),
            block("left", vec![add("x", value("flag"))], jump("join")),
            block("right", vec![add("y", value("flag"))], jump("join")),
            block("join", join, ret(result)),
        ])
    }

    #[test]
    fn values_must_be_defined_on_every_path() {
        assert_eq!(diamond(Vec::new(), "x"), [Invariant::UseBeforeDefinition]);
        assert_eq!(
            verify(vec![block(
                "entry",
                vec![add("late", value("early")), add("early", value("flag"))],
                ret("late"),
            )]),
            [Invariant::UseBeforeDefinition; 2]
        );
        // Unreachable code is left alone.
        assert_eq!(
            verify(vec![
                block("entry", vec![add("x", value("flag"))], ret("x")),
                block("dead", vec![add("z", value("x"))], ret("z")),
            ]),
            []
        );
    }

    #[test]
    fn phis_match_their_predecessors() {
        let good = phi(&[("x", "left"), ("y", "right")]);
        assert_eq!(diamond(vec![good.clone()], "joined"), []);
        for incoming in [
            vec![("x", "left")],
            vec![("x", "left"), ("y", "right"), ("flag", "entry")],
            vec![("x", "left"), ("y", "right"), ("flag", "right")],
        ] {
            assert_eq!(
                diamond(vec![phi(&incoming)], "joined"),
                [Invariant::PhiEdgeMismatch]
            );
        }
        assert_eq!(
            diamond(vec![phi(&[("y", "left"), ("y", "right")])], "joined"),
            [Invariant::UseBeforeDefinition]
        );
        assert_eq!(
            diamond(vec![add("first", value("flag")), good], "joined"),
            [Invariant::MisplacedPhi]
        );
    }

    #[test]
    fn a_loop_phi_may_use_a_value_from_its_own_body() {
        let header = phi(&[("flag", "entry"), ("next", "loop")]);
        assert_eq!(
            verify(vec![
                block("entry", Vec::new(), jump("loop")),
                block(
                    "loop",
                    vec![header, add("next", value("joined"))],
                    branch("loop", "done"),
                ),
                block("done", Vec::new(), ret("next")),
            ]),
            []
        );
    }

    #[test]
    fn operations_check_their_types() {
        let float_add = |operand| math("r", IrMathOp::Add, F64, operand);
        assert_eq!(verify_one(float_add(value("real"))), []);
        assert_eq!(verify_one(float_add(IrValue::Float(1.0))), []);
        assert_eq!(
            verify_one(float_add(IrValue::Integer(1))),
            [Invariant::OperandTypeMismatch; 2]
        );
        assert_eq!(
            verify_one(add("r", value("real"))),
            [Invariant::OperandTypeMismatch; 2]
        );
        assert_eq!(
            verify_one(math("r", IrMathOp::Shl, F64, value("real"))),
            [Invariant::UnsupportedOperation]
        );
        assert_eq!(
            verify_one(math("r", IrMathOp::Add, pair(), value("both"))),
            [Invariant::UnsupportedOperation]
        );
        let cast = |mode, name: &str| IrInstruction::Cast {
            dest: reg("r"),
            mode,
            value: value(name),
            ty: I32,
        };
        assert_eq!(verify_one(cast(IrCastMode::F2i, "real")), []);
        for (mode, name) in [
            (IrCastMode::F2i, "flag"),
            (IrCastMode::Trunc, "real"),
            (IrCastMode::Bitcast, "both"),
        ] {
            assert_eq!(
                verify_one(cast(mode, name)),
                [Invariant::OperandTypeMismatch]
            );
        }
    }

    #[test]
    fn calls_match_the_signature() {
        let call = |args: &[&str]| {
            verify_one(IrInstruction::Call {
                dest: None,
                function: "f".to_owned(),
                args: args.iter().map(|name| value(name)).collect(),
            })
        };
        assert_eq!(call(&["flag", "real", "both"]), []);
        // A pointer to the composite; the ABI passes its address either way.
        assert_eq!(call(&["flag", "real", "flag"]), []);
        assert_eq!(call(&["flag", "real"]), [Invariant::CallMismatch]);
        assert_eq!(
            call(&["real", "real", "both"]),
            [Invariant::OperandTypeMismatch]
        );
    }
}
