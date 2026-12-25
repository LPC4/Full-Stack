use super::{A0, A1, CompilerRv64, FunctionContext, IrType, IrValue, RA, SP, reg_for_arg};
use asm_to_binary::real::RealInstruction;
use asm_to_binary::riscv::rv64i::{Sb, Sh, Sw};

impl CompilerRv64 {
    pub(super) fn lower_call(
        &mut self,
        dest: &Option<hll_ir::IrRegister>,
        function: &str,
        args: &[IrValue],
        ctx: &mut FunctionContext,
    ) {
        self.emitter.reset_temp_counter();
        // For externals (absent from the IR) fall back to the dest register's
        // type so aggregate/slice returns stay on the aggregate path.
        let mut func_return_type = self.function_return_types.get(function).cloned();
        if func_return_type.is_none()
            && let Some(d) = dest.as_ref()
        {
            func_return_type = ctx.type_for_reg(d);
        }
        let func_return_type = func_return_type.unwrap_or(IrType::Integer(hll_ir::IntWidth::I64));
        let resolved_ret_ty = self.resolve_ir_type(&func_return_type);
        let is_agg_return = matches!(
            resolved_ret_ty,
            IrType::Aggregate(_) | IrType::Array { .. } | IrType::Slice(_)
        );
        // A same-module callee rewritten by the front end returns void but
        // still expects the hidden result pointer as its first argument.
        let callee_takes_sret_param = self.functions_with_sret_param.contains(function);
        let needs_sret = (is_agg_return && !self.can_return_in_registers(&resolved_ret_ty))
            || callee_takes_sret_param;

        self.emitter
            .emit_comment(&format!("--- Function Call: {function} ---"));
        if needs_sret {
            self.emitter
                .emit_comment("Using sret convention for large aggregate return");
        }

        let params = self.function_param_types.get(function).cloned();
        let params = params.unwrap_or_default();
        let aligned_bytes = self.lower_call_args(dest, &params, args, needs_sret, ctx);
        if aligned_bytes > 0 {
            self.emitter.emit_add_imm(SP, SP, -aligned_bytes);
        }

        self.emitter.emit_jal(RA, function);

        // Reclaim the stack space used for the excess arguments.
        if aligned_bytes > 0 {
            self.emitter.emit_add_imm(SP, SP, aligned_bytes);
        }

        self.lower_call_result(dest, &resolved_ret_ty, needs_sret, ctx);
        self.emitter
            .emit_comment(&format!("--- End Function Call: {function} ---"));
    }

    pub(super) fn lower_indirect_call(
        &mut self,
        dest: &Option<hll_ir::IrRegister>,
        callee: &IrValue,
        callee_ty: &IrType,
        args: &[IrValue],
        ctx: &mut FunctionContext,
    ) {
        self.emitter.reset_temp_counter();
        let func_return_type = match callee_ty {
            IrType::FunctionPointer { return_type, .. } => *return_type.clone(),
            _ => IrType::Integer(hll_ir::IntWidth::I64),
        };
        let resolved_ret_ty = self.resolve_ir_type(&func_return_type);
        let is_agg_return = matches!(
            resolved_ret_ty,
            IrType::Aggregate(_) | IrType::Array { .. } | IrType::Slice(_)
        );
        let needs_sret = is_agg_return && !self.can_return_in_registers(&resolved_ret_ty);

        self.emitter.emit_comment("--- Indirect Function Call ---");
        if needs_sret {
            self.emitter
                .emit_comment("Using sret convention for large aggregate return");
        }

        let params: &[IrType] = match callee_ty {
            IrType::FunctionPointer { params, .. } => params,
            _ => &[],
        };
        let aligned_bytes = self.lower_call_args(dest, params, args, needs_sret, ctx);

        let callee_reg = self.load_value_to_temp(callee, ctx);
        if aligned_bytes > 0 {
            self.emitter.emit_add_imm(SP, SP, -aligned_bytes);
        }
        self.emitter.emit_jalr(RA, callee_reg, 0);
        if aligned_bytes > 0 {
            self.emitter.emit_add_imm(SP, SP, aligned_bytes);
        }

        self.lower_call_result(dest, &resolved_ret_ty, needs_sret, ctx);
        self.emitter
            .emit_comment("--- End Indirect Function Call ---");
    }

    fn lower_call_args(
        &mut self,
        dest: &Option<hll_ir::IrRegister>,
        params: &[IrType],
        args: &[IrValue],
        needs_sret: bool,
        ctx: &mut FunctionContext,
    ) -> i64 {
        let mut arg_index = 0;
        if needs_sret {
            if let Some(dest_reg) = dest {
                let dest_slot = ctx.slot_for_reg(dest_reg).expect("dest slot for sret");
                let sret_ptr = self.emitter.alloc_temp_reg();
                self.emitter.emit_add_imm(sret_ptr, SP, dest_slot as i64);
                self.emitter.emit_mv(reg_for_arg(0), sret_ptr);
                arg_index = 1;
            } else {
                panic!("Call with aggregate return must have a destination");
            }
        }

        self.emitter
            .emit_comment(&format!("Passing {} arguments", args.len()));

        // Aggregates pass as one indirect integer ABI argument, so fields never
        // split across scalar registers. The callee copies from the pointer.
        let total_abi_args = arg_index + args.len();
        let excess_count = total_abi_args.saturating_sub(8);
        let aligned_bytes = if excess_count == 0 {
            0
        } else {
            let stack_bytes = (excess_count * 8) as i64;
            if stack_bytes % 16 == 0 {
                stack_bytes
            } else {
                stack_bytes + (16 - stack_bytes % 16)
            }
        };
        if aligned_bytes > 0 {
            self.emitter
                .emit_comment("Pushing excess arguments to stack");
        }

        // Store overflow values below sp before moving sp, because aggregate
        // source slots are addressed relative to the caller's current frame.
        for (index, arg) in args.iter().enumerate() {
            let ty = self.typed_operand(arg, params.get(index), ctx);
            let is_aggregate = matches!(
                &ty,
                IrType::Aggregate(_) | IrType::Array { .. } | IrType::Slice(_)
            );
            let value_reg = if is_aggregate {
                let IrValue::Register(reg) = arg else {
                    panic!("aggregate call argument must be a register")
                };
                let slot = ctx.slot_for_reg(reg).expect("aggregate argument slot");
                let address = self.emitter.alloc_temp_reg();
                self.emitter.emit_add_imm(address, SP, slot as i64);
                address
            } else if let IrType::Float(width) = &ty {
                let width = *width;
                let value = self.load_float_value_to_temp(arg, &IrType::Float(width), ctx);
                if arg_index < 8 {
                    self.emit_float_move(reg_for_arg(arg_index), value, width);
                    arg_index += 1;
                    continue;
                }
                value
            } else {
                self.load_value_to_temp(arg, ctx)
            };

            if arg_index < 8 {
                self.emitter.emit_mv(reg_for_arg(arg_index), value_reg);
            } else {
                let offset = (((arg_index - 8) * 8) as i64 - aligned_bytes) as i32;
                if matches!(ty, IrType::Float(_)) {
                    match ty {
                        IrType::Float(hll_ir::FloatWidth::F32) => {
                            self.emitter.emit_fsw(SP, value_reg, offset);
                        }
                        IrType::Float(hll_ir::FloatWidth::F64) => {
                            self.emitter.emit_fsd(SP, value_reg, offset);
                        }
                        _ => unreachable!(),
                    }
                } else {
                    self.emitter.emit_sd(SP, value_reg, offset);
                }
            }
            arg_index += 1;
        }
        aligned_bytes
    }

    fn lower_call_result(
        &mut self,
        dest: &Option<hll_ir::IrRegister>,
        resolved_ret_ty: &IrType,
        needs_sret: bool,
        ctx: &mut FunctionContext,
    ) {
        let is_agg_return = matches!(
            resolved_ret_ty,
            IrType::Aggregate(_) | IrType::Array { .. } | IrType::Slice(_)
        );
        if is_agg_return && !needs_sret {
            self.emitter
                .emit_comment("Unpacking small aggregate return from a0/a1");
            if let Some(dest_reg) = dest {
                let dest_slot = ctx.slot_for_reg(dest_reg).expect("dest slot");
                {
                    let total_size = self.type_size(resolved_ret_ty);
                    let chunk0 = total_size.min(8);
                    if chunk0 == 8 {
                        self.emitter.emit_sd(SP, A0, dest_slot as i32);
                    } else if chunk0 >= 4 {
                        self.emitter.emit_inst(RealInstruction::Sw(Sw::new(
                            SP,
                            A0,
                            dest_slot as i32,
                        )));
                    } else if chunk0 >= 2 {
                        self.emitter.emit_inst(RealInstruction::Sh(Sh::new(
                            SP,
                            A0,
                            dest_slot as i32,
                        )));
                    } else {
                        self.emitter.emit_inst(RealInstruction::Sb(Sb::new(
                            SP,
                            A0,
                            dest_slot as i32,
                        )));
                    }
                    if total_size > 8 {
                        let remaining = total_size - 8;
                        if remaining >= 8 {
                            self.emitter.emit_sd(SP, A1, (dest_slot + 8) as i32);
                        } else if remaining >= 4 {
                            self.emitter.emit_inst(RealInstruction::Sw(Sw::new(
                                SP,
                                A1,
                                (dest_slot + 8) as i32,
                            )));
                        } else if remaining >= 2 {
                            self.emitter.emit_inst(RealInstruction::Sh(Sh::new(
                                SP,
                                A1,
                                (dest_slot + 8) as i32,
                            )));
                        } else {
                            self.emitter.emit_inst(RealInstruction::Sb(Sb::new(
                                SP,
                                A1,
                                (dest_slot + 8) as i32,
                            )));
                        }
                    }
                }
            }
        } else if !is_agg_return
            && !needs_sret
            && let Some(dest) = dest
        {
            self.store_int_result_from(dest, A0, resolved_ret_ty, ctx);
        }
    }
}
