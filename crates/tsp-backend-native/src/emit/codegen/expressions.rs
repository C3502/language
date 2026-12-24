//! Native codegen: expression, operator and control-flow expression lowering.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_expression(&mut self, id: mir::MirExprId) -> String {
        let expression = self.module.expression(id).clone();
        match expression {
            MirExpression::Missing => "0".to_owned(),
            MirExpression::Literal(literal) => self.emit_literal(&literal),
            MirExpression::Local { name } => self.load_var_or_fn(&name),
            MirExpression::Binary { op, left, right } => {
                let left_val = self.emit_expression(left);
                let right_val = self.emit_expression(right);
                let left_kind = self.expression_value_kind(left);
                let right_kind = self.expression_value_kind(right);
                if matches!(op.as_str(), "==" | "===" | "!=" | "!==")
                    && ((self.is_optional_string_code_point(left)
                        && right_kind == MirValueKind::Undefined)
                        || (self.is_optional_string_code_point(right)
                            && left_kind == MirValueKind::Undefined))
                {
                    let value = if self.is_optional_string_code_point(left) {
                        left_val
                    } else {
                        right_val
                    };
                    return self.emit_optional_undefined_compare(&value, &op);
                }
                if op == "+" && self.binary_add_is_string(left, right) {
                    let left_str = self.emit_value_to_string(&left_val, left_kind);
                    let right_str = self.emit_value_to_string(&right_val, right_kind);
                    self.emit_string_concat(&left_str, &right_str)
                } else if matches!(
                    op.as_str(),
                    "==" | "===" | "!=" | "!==" | "<" | "<=" | ">" | ">="
                ) && self.expression_value_kind(left) == MirValueKind::String
                    && self.expression_value_kind(right) == MirValueKind::String
                {
                    self.emit_string_compare(&op, &left_val, &right_val)
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    let left_is_float = left_kind == MirValueKind::Float;
                    let right_is_float = right_kind == MirValueKind::Float;
                    self.emit_float_binary(
                        &op,
                        &left_val,
                        left_is_float,
                        &right_val,
                        right_is_float,
                    )
                } else {
                    self.emit_int_binary(&op, &left_val, &right_val)
                }
            }
            MirExpression::ShortCircuit { op, left, right } => {
                self.emit_short_circuit(&op, left, right)
            }
            MirExpression::Unary { op, operand } => {
                let val = self.emit_expression(operand);
                if self.expression_value_kind(operand) == MirValueKind::Float {
                    match op.as_str() {
                        "-" => {
                            let f = self.bitcast_i64_to_double(&val);
                            let neg = self.fn_ctx.fresh_reg();
                            self.fn_ctx.push_inst(&format!("{neg} = fneg double {f}"));
                            self.bitcast_double_to_i64(&neg)
                        }
                        "+" => val,
                        "!" => {
                            let f = self.bitcast_i64_to_double(&val);
                            let cmp = self.fn_ctx.fresh_reg();
                            self.fn_ctx
                                .push_inst(&format!("{cmp} = fcmp oeq double {f}, 0.0"));
                            self.zext_i1_to_i64(&cmp)
                        }
                        _ => self.emit_int_unary(&op, &val),
                    }
                } else {
                    self.emit_int_unary(&op, &val)
                }
            }
            MirExpression::Update {
                op,
                prefix,
                operand,
            } => {
                let name = match self.module.expression(operand) {
                    MirExpression::Local { name } => name.clone(),
                    _ => {
                        self.unsupported("自增/自减的非局部变量操作数");
                        return "0".to_owned();
                    }
                };
                let old = self.load_var(&name);
                let updated = self.fn_ctx.fresh_reg();
                let helper = if op == "++" {
                    "@tsp_int_add_checked"
                } else {
                    "@tsp_int_sub_checked"
                };
                self.fn_ctx
                    .push_inst(&format!("{updated} = call i64 {helper}(i64 {old}, i64 1)"));
                self.store_var(&name, &updated);
                if prefix {
                    updated
                } else {
                    old
                }
            }
            MirExpression::UpdateIndex {
                object,
                index,
                op,
                prefix,
                kind,
            } => {
                let obj_word = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_word);
                let old = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{old} = call i64 @tsp_array_index(ptr {obj_ptr}, i64 {idx_val})"
                ));
                let one = "1".to_owned();
                let delta = if kind == MirValueKind::Float {
                    let one_f = (1.0f64).to_bits() as i64;
                    let _ = one_f;
                    let old_f = self.bitcast_i64_to_double(&old);
                    let one_d = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{one_d} = fadd double 1.0, 0.0"));
                    let updated_f = self.fn_ctx.fresh_reg();
                    let inst = if op == "++" { "fadd" } else { "fsub" };
                    self.fn_ctx
                        .push_inst(&format!("{updated_f} = {inst} double {old_f}, 1.0"));
                    self.bitcast_double_to_i64(&updated_f)
                } else {
                    let updated = self.fn_ctx.fresh_reg();
                    let helper = if op == "++" {
                        "@tsp_int_add_checked"
                    } else {
                        "@tsp_int_sub_checked"
                    };
                    self.fn_ctx.push_inst(&format!(
                        "{updated} = call i64 {helper}(i64 {old}, i64 {one})"
                    ));
                    updated
                };
                self.emit_array_set(&obj_word, &idx_val, &delta);
                if prefix {
                    delta
                } else {
                    old
                }
            }
            MirExpression::UpdateField {
                object,
                offset,
                op,
                prefix,
            } => {
                let obj_word = self.emit_expression(object);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                let old = self.load_i64(&slot_ptr);
                let updated = self.fn_ctx.fresh_reg();
                let helper = if op == "++" {
                    "@tsp_int_add_checked"
                } else {
                    "@tsp_int_sub_checked"
                };
                self.fn_ctx
                    .push_inst(&format!("{updated} = call i64 {helper}(i64 {old}, i64 1)"));
                self.fn_ctx
                    .push_inst(&format!("store i64 {updated}, ptr {slot_ptr}"));
                if prefix {
                    updated
                } else {
                    old
                }
            }
            MirExpression::TaggedEnumSpread { tag, segments } => {
                let arr_word = self.emit_array_concat(&segments);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_tagged_from_array(i64 {tag}, i64 {arr_word})"
                ));
                res
            }
            MirExpression::AsCast {
                value,
                target_class_id,
                target_kind,
                known_kind,
            } => {
                let val = self.emit_expression(value);
                if let Some(cid) = target_class_id {
                    let ok = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{ok} = call i64 @tsp_instanceof(i64 {val}, i64 {cid})"
                    ));
                    let ok_i1 = self.is_nonzero(&ok);
                    let pass = self.fn_ctx.fresh_label("cast_ok");
                    let fail = self.fn_ctx.fresh_label("cast_fail");
                    self.fn_ctx.emit_cond_br(&ok_i1, &pass, &fail);
                    self.fn_ctx.emit_label(&fail);
                    self.fn_ctx
                        .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                    self.fn_ctx.push_inst("unreachable");
                    self.fn_ctx.terminated = true;
                    self.fn_ctx.emit_label(&pass);
                    let pass = self.fn_ctx.fresh_label("cast_done");
                    self.fn_ctx.emit_label(&pass);
                    val
                } else if let Some(target) = target_kind {
                    let compatible = match target {
                        MirValueKind::Int => matches!(
                            known_kind,
                            MirValueKind::Int | MirValueKind::Float | MirValueKind::Unknown
                        ),
                        MirValueKind::String => {
                            matches!(known_kind, MirValueKind::String | MirValueKind::Unknown)
                        }
                        MirValueKind::Boolean => {
                            matches!(known_kind, MirValueKind::Boolean | MirValueKind::Unknown)
                        }
                        MirValueKind::Null | MirValueKind::Undefined => {
                            matches!(known_kind, MirValueKind::Unknown)
                                || known_kind == target
                                || known_kind == MirValueKind::Null
                                || known_kind == MirValueKind::Undefined
                        }
                        _ => true,
                    };
                    if !compatible {
                        self.fn_ctx
                            .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                        self.fn_ctx.push_inst("unreachable");
                        self.fn_ctx.terminated = true;
                    }
                    val
                } else {
                    val
                }
            }
            MirExpression::AsCastDesc { value, target } => {
                let val = self.emit_expression(value);
                let desc_word = self.emit_expression(target);
                let desc_ptr = self.inttoptr(&desc_word);
                let val_kind = mir_kind_code(self.expression_value_kind(value));
                let ok = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ok} = call i64 @tsp_instanceof_desc(i64 {val}, i64 {val_kind}, ptr {desc_ptr})"
                ));
                let ok_i1 = self.is_nonzero(&ok);
                let pass = self.fn_ctx.fresh_label("cast_desc_ok");
                let fail = self.fn_ctx.fresh_label("cast_desc_fail");
                self.fn_ctx.emit_cond_br(&ok_i1, &pass, &fail);
                self.fn_ctx.emit_label(&fail);
                self.fn_ctx
                    .push_inst("call void @tsp_trap(ptr @.tsp_trap_cast_str)");
                self.fn_ctx.push_inst("unreachable");
                self.fn_ctx.terminated = true;
                self.fn_ctx.emit_label(&pass);
                val
            }
            MirExpression::TypeDesc(index) => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = ptrtoint ptr @.tsp_td_{index} to i64"));
                res
            }
            MirExpression::TypeDescBuild { kind, id, args } => {
                let (count, argv) = self.emit_desc_args_ptr(&args);
                let ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{ptr} = call ptr @tsp_make_type_desc(i64 {kind}, i64 {id}, i64 {count}, ptr {argv})"
                ));
                self.ptrtoint(&ptr)
            }
            MirExpression::ClassTypeArg { object, index } => {
                let obj_word = self.emit_expression(object);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_get_type_arg(i64 {obj_word}, i64 {index})"
                ));
                res
            }
            MirExpression::GenericCall {
                callee,
                args,
                type_args,
            } => {
                let name = match self.module.expression(callee) {
                    MirExpression::Local { name } => name.clone(),
                    _ => {
                        self.unsupported("泛型调用的非直接目标");
                        return "0".to_owned();
                    }
                };
                let mut extra = Vec::with_capacity(type_args.len());
                for ta in &type_args {
                    let word = self.emit_expression(*ta);
                    let desc_ptr = self.inttoptr(&word);
                    let direct = self.ptrtoint_of_desc(&desc_ptr);
                    extra.push(direct);
                }
                self.emit_direct_call_with_extra(&name, &args, extra)
            }
            MirExpression::InstanceOfDesc { value, target } => {
                let val = self.emit_expression(value);
                let desc_word = self.emit_expression(target);
                let desc_ptr = self.inttoptr(&desc_word);
                let val_kind = mir_kind_code(self.expression_value_kind(value));
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_instanceof_desc(i64 {val}, i64 {val_kind}, ptr {desc_ptr})"
                ));
                res
            }
            MirExpression::PromiseCombinator {
                kind,
                values,
                iterable_plan,
                mode,
            } => {
                let values_kind = self.expression_value_kind(values);
                let arr_word = if values_kind == MirValueKind::String {
                    let string_word = self.emit_expression(values);
                    let string_ptr = self.inttoptr(&string_word);
                    let array_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{array_ptr} = call ptr @tsp_string_to_array(ptr {string_ptr})"
                    ));
                    self.ptrtoint(&array_ptr)
                } else if let Some(plan) = iterable_plan {
                    self.emit_iterable_to_array(values, plan)
                } else {
                    self.emit_expression(values)
                };
                let res = self.fn_ctx.fresh_reg();
                match kind {
                    mir::MirPromiseCombinator::All => {
                        let mode_word = match mode {
                            Some(m) => self.emit_expression(m),
                            None => "0".to_owned(),
                        };
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_all(i64 {arr_word}, i64 {mode_word})"
                        ));
                    }
                    mir::MirPromiseCombinator::Race => {
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_race(i64 {arr_word})"
                        ));
                    }
                    mir::MirPromiseCombinator::Any => {
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_any(i64 {arr_word})"
                        ));
                    }
                }
                res
            }
            MirExpression::PromiseWithResolvers => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_with_resolvers()"));
                res
            }
            MirExpression::AbortControllerNew => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_abort_controller_new()"));
                res
            }
            MirExpression::AbortSignalAbort { reason } => {
                let reason_word = match reason {
                    Some(r) => self.emit_expression(r),
                    None => "0".to_owned(),
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_abort_signal_abort(i64 {reason_word})"
                ));
                res
            }
            MirExpression::AbortSignalTimeout { milliseconds } => {
                let ms = self.emit_expression(milliseconds);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_abort_signal_timeout(i64 {ms})"
                ));
                res
            }
            MirExpression::AbortSignalAny {
                values,
                iterable_plan,
            } => {
                let values_kind = self.expression_value_kind(values);
                let arr_word = if values_kind == MirValueKind::String {
                    let string_word = self.emit_expression(values);
                    let string_ptr = self.inttoptr(&string_word);
                    let array_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{array_ptr} = call ptr @tsp_string_to_array(ptr {string_ptr})"
                    ));
                    self.ptrtoint(&array_ptr)
                } else if let Some(plan) = iterable_plan {
                    self.emit_iterable_to_array(values, plan)
                } else {
                    self.emit_expression(values)
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_abort_signal_any(i64 {arr_word})"
                ));
                res
            }
            MirExpression::Dispose { value } => {
                let word = self.emit_expression(value);
                self.fn_ctx
                    .push_inst(&format!("call void @tsp_dispose(i64 {word})"));
                "0".to_owned()
            }
            MirExpression::Assign { target, op, value } => {
                self.emit_assign_expression(&target, op.as_deref(), value)
            }
            MirExpression::Call { callee, args } => self.emit_call(callee, &args),
            MirExpression::SpreadCall { callee, args } => self.emit_spread_call(callee, &args),
            MirExpression::Member { object, property } => {
                let obj_val = self.emit_expression(object);
                self.emit_member(&property, object, &obj_val)
            }
            MirExpression::Index { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                self.emit_index(object, &obj_val, &idx_val)
            }
            MirExpression::StringCodePointAt { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_val);
                let result = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{result} = call ptr @tsp_string_code_point_string_at(ptr {obj_ptr}, i64 {idx_val})"
                ));
                self.ptrtoint(&result)
            }
            MirExpression::StringCodePointStep { object, index } => {
                let obj_val = self.emit_expression(object);
                let idx_val = self.emit_expression(index);
                let obj_ptr = self.inttoptr(&obj_val);
                self.emit_std_i64(
                    "@tsp_string_code_point_step",
                    &[format!("ptr {obj_ptr}"), format!("i64 {idx_val}")],
                )
            }
            MirExpression::OptionalMember { object, property } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let obj_val = self.emit_expression(object);
                let is_nz = self.is_nonzero(&obj_val);
                let some_lbl = self.fn_ctx.fresh_label("opt_member_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_member_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let res = self.emit_member(&property, object, &obj_val);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::OptionalIndex { object, index } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let obj_val = self.emit_expression(object);
                let is_nz = self.is_nonzero(&obj_val);
                let some_lbl = self.fn_ctx.fresh_label("opt_index_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_index_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let idx_val = self.emit_expression(index);
                let res = self.emit_index(object, &obj_val, &idx_val);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::OptionalCall { callee, args } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let clos_word = self.emit_expression(callee);
                let is_nz = self.is_nonzero(&clos_word);
                let some_lbl = self.fn_ctx.fresh_label("opt_call_some");
                let end_lbl = self.fn_ctx.fresh_label("opt_call_end");
                self.fn_ctx
                    .push_inst(&format!("store i64 0, ptr {result_slot}"));
                self.fn_ctx.emit_cond_br(&is_nz, &some_lbl, &end_lbl);
                self.fn_ctx.emit_label(&some_lbl);
                let res = self.emit_closure_call_with_args(&clos_word, &args, None);
                self.fn_ctx
                    .push_inst(&format!("store i64 {res}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let result_slot = self.fn_ctx.alloc_slot();
                let cond_word = self.emit_expression(condition);
                let cond_i1 = self.is_nonzero(&cond_word);
                let then_lbl = self.fn_ctx.fresh_label("cond_then");
                let else_lbl = self.fn_ctx.fresh_label("cond_else");
                let end_lbl = self.fn_ctx.fresh_label("cond_end");
                self.fn_ctx.emit_cond_br(&cond_i1, &then_lbl, &else_lbl);
                self.fn_ctx.emit_label(&then_lbl);
                let true_val = self.emit_expression(when_true);
                self.fn_ctx
                    .push_inst(&format!("store i64 {true_val}, ptr {result_slot}"));
                self.fn_ctx.emit_br(&end_lbl);
                self.fn_ctx.emit_label(&else_lbl);
                let false_val = self.emit_expression(when_false);
                self.fn_ctx
                    .push_inst(&format!("store i64 {false_val}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end_lbl);
                self.load_i64(&result_slot)
            }
            MirExpression::ArrayLiteral { elements, .. } => self.emit_array_literal(&elements),
            MirExpression::ArrayConcat { elements } => self.emit_array_concat(&elements),
            MirExpression::TaggedEnum { tag, fields } => self.emit_tagged_enum(tag, &fields),
            MirExpression::HeapLoad { object, offset } => {
                let obj_word = self.emit_expression(object);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                self.load_i64(&slot_ptr)
            }
            MirExpression::MakeClosure { function, captures } => {
                self.emit_make_closure(&function, &captures)
            }
            MirExpression::SpecialTest { kind, operand } => {
                let val = self.emit_expression(operand);
                let helper = match kind {
                    MirSpecialTest::IsNaN => "@tsp_is_nan",
                    MirSpecialTest::IsInfinity | MirSpecialTest::IsPositiveInfinity => {
                        "@tsp_is_pos_inf"
                    }
                    MirSpecialTest::IsNegativeInfinity => "@tsp_is_neg_inf",
                };
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 {helper}(i64 {val})"));
                res
            }
            MirExpression::HeapStore {
                object,
                offset,
                value,
            } => {
                let obj_word = self.emit_expression(object);
                let val = self.emit_expression(value);
                let obj_ptr = self.inttoptr(&obj_word);
                let slot_ptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{slot_ptr} = getelementptr inbounds i64, ptr {obj_ptr}, i64 {offset}"
                ));
                self.fn_ctx
                    .push_inst(&format!("store i64 {val}, ptr {slot_ptr}"));
                val
            }
            MirExpression::NewObject {
                class_id,
                class_name,
                field_count,
                ctor_fn,
                args,
                type_descs,
            } => self.emit_new_object(
                class_id,
                &class_name,
                field_count,
                &ctor_fn,
                &args,
                &type_descs,
            ),
            MirExpression::VirtualCall {
                object,
                vtable_slot,
                args,
            } => self.emit_virtual_call(object, vtable_slot, &args),
            MirExpression::InstanceOf {
                value,
                target_class_id,
            } => {
                if mir_kind_code(self.expression_value_kind(value)) != 0 {
                    "0".to_owned()
                } else {
                    let val = self.emit_expression(value);
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_instanceof(i64 {val}, i64 {target_class_id})"
                    ));
                    res
                }
            }
            MirExpression::TemplateConcat { quasis, parts } => {
                self.emit_template_concat(&quasis, &parts)
            }
            MirExpression::Match {
                subject,
                subject_name,
                arms,
            } => self.emit_match(subject, &subject_name, &arms),
            MirExpression::Await { operand } => {
                let raw = self.emit_expression(operand);
                let unwrapped = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{unwrapped} = call i64 @tsp_await_unwrap(i64 {raw})"
                ));
                let flag = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{flag} = load i64, ptr @.tsp_rejected_flag"));
                let is_rej = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{is_rej} = icmp ne i64 {flag}, 0"));
                if let Some(target) = self.reject_targets.last().cloned() {
                    let cont = self.fn_ctx.fresh_label("await_ok");
                    self.fn_ctx.emit_cond_br(&is_rej, &target, &cont);
                    self.fn_ctx.emit_label(&cont);
                }
                unwrapped
            }
            MirExpression::PromiseResolve { value } => {
                let v = self.emit_expression(value);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_resolve(i64 {v})"));
                res
            }
            MirExpression::PromiseReject { reason } => {
                let r = self.emit_expression(reason);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_reject(i64 {r})"));
                res
            }
            MirExpression::PromiseNew { executor } => {
                let ex = self.emit_expression(executor);
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_promise_new(i64 {ex})"));
                res
            }
        }
    }

    /// Evaluates descriptor argument expressions into a contiguous argument
    /// buffer, returning `(count, ptr)`.
    pub(in crate::emit) fn emit_desc_args_ptr(
        &mut self,
        args: &[mir::MirExprId],
    ) -> (usize, String) {
        if args.is_empty() {
            return (0, "null".to_owned());
        }
        let arr_word = self.emit_array_literal(args);
        let arr_ptr = self.inttoptr(&arr_word);
        let argv = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
        ));
        (args.len(), argv)
    }

    pub(in crate::emit) fn ptrtoint_of_desc(&mut self, desc_ptr: &str) -> String {
        self.ptrtoint(desc_ptr)
    }

    pub(in crate::emit) fn emit_literal(&mut self, literal: &MirLiteral) -> String {
        match literal {
            MirLiteral::Int(value) => value.to_string(),
            MirLiteral::Float(value) => (value.to_bits() as i64).to_string(),
            MirLiteral::Boolean(value) => if *value { "1" } else { "0" }.to_owned(),
            MirLiteral::String(value) => {
                let sym = self.strings.intern(value);
                self.ptrtoint(&sym)
            }
            MirLiteral::Null | MirLiteral::Undefined => "0".to_owned(),
        }
    }

    pub(in crate::emit) fn emit_assign_expression(
        &mut self,
        target: &str,
        op: Option<&str>,
        value: mir::MirExprId,
    ) -> String {
        if target.is_empty() {
            if let MirExpression::ArrayLiteral {
                elements,
                element_kinds,
            } = self.module.expression(value).clone()
            {
                if elements.len() == 3 && elements.len() == element_kinds.len() {
                    let arr_word = self.emit_expression(elements[0]);
                    let idx_val = self.emit_expression(elements[1]);
                    let val = self.emit_expression(elements[2]);
                    self.emit_array_set(&arr_word, &idx_val, &val);
                    return val;
                }
            }
            self.unsupported("下标赋值表达式");
            return "0".to_owned();
        }

        match op {
            Some("&&") | Some("||") | Some("??") => {
                let result_slot = self.fn_ctx.alloc_slot();
                let current = self.load_var(target);
                let is_nz = self.is_nonzero(&current);
                let eval_rhs = self.fn_ctx.fresh_label("compound_logic_rhs");
                let skip_rhs = self.fn_ctx.fresh_label("compound_logic_skip");
                let end = self.fn_ctx.fresh_label("compound_logic_end");
                if matches!(op, Some("||") | Some("??")) {
                    self.fn_ctx.emit_cond_br(&is_nz, &skip_rhs, &eval_rhs);
                } else {
                    self.fn_ctx.emit_cond_br(&is_nz, &eval_rhs, &skip_rhs);
                }

                self.fn_ctx.emit_label(&eval_rhs);
                let rhs = self.emit_expression(value);
                self.store_var(target, &rhs);
                self.fn_ctx
                    .push_inst(&format!("store i64 {rhs}, ptr {result_slot}"));
                self.fn_ctx.emit_br(&end);

                self.fn_ctx.emit_label(&skip_rhs);
                let kept = self.load_var(target);
                self.fn_ctx
                    .push_inst(&format!("store i64 {kept}, ptr {result_slot}"));
                self.fn_ctx.emit_label(&end);
                self.load_i64(&result_slot)
            }
            Some(op) => {
                let current = self.load_var(target);
                let rhs = self.emit_expression(value);
                let target_kind = self
                    .module
                    .value_kinds
                    .get(target)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown);
                let value_kind = self.expression_value_kind(value);
                if op == "+"
                    && (target_kind == MirValueKind::String || value_kind == MirValueKind::String)
                {
                    let left_str = self.emit_value_to_string(&current, target_kind);
                    let right_str = self.emit_value_to_string(&rhs, value_kind);
                    let updated = self.emit_string_concat(&left_str, &right_str);
                    self.store_var(target, &updated);
                    return updated;
                }
                let target_is_float = target_kind == MirValueKind::Float;
                let value_is_float = value_kind == MirValueKind::Float;
                let updated = if target_is_float || value_is_float {
                    self.emit_float_binary(op, &current, target_is_float, &rhs, value_is_float)
                } else {
                    self.emit_int_binary(op, &current, &rhs)
                };
                self.store_var(target, &updated);
                updated
            }
            None => {
                let rhs = self.emit_expression(value);
                self.store_var(target, &rhs);
                rhs
            }
        }
    }

    pub(in crate::emit) fn emit_float_binary(
        &mut self,
        op: &str,
        left: &str,
        left_is_float: bool,
        right: &str,
        right_is_float: bool,
    ) -> String {
        let lhs = if left_is_float {
            self.bitcast_i64_to_double(left)
        } else {
            self.sitofp_i64_to_double(left)
        };
        let rhs = if right_is_float {
            self.bitcast_i64_to_double(right)
        } else {
            self.sitofp_i64_to_double(right)
        };
        match op {
            "+" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fadd double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "-" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fsub double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "*" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fmul double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "/" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = fdiv double {lhs}, {rhs}"));
                self.bitcast_double_to_i64(&res)
            }
            "%" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call double @fmod(double {lhs}, double {rhs})"
                ));
                self.bitcast_double_to_i64(&res)
            }
            "**" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call double @pow(double {lhs}, double {rhs})"
                ));
                self.bitcast_double_to_i64(&res)
            }
            "==" | "===" => self.emit_fcmp("oeq", &lhs, &rhs),
            "!=" | "!==" => self.emit_fcmp("une", &lhs, &rhs),
            "<" => self.emit_fcmp("olt", &lhs, &rhs),
            "<=" => self.emit_fcmp("ole", &lhs, &rhs),
            ">" => self.emit_fcmp("ogt", &lhs, &rhs),
            ">=" => self.emit_fcmp("oge", &lhs, &rhs),
            other => {
                self.unsupported(format!("浮点二元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    pub(in crate::emit) fn emit_fcmp(&mut self, pred: &str, lhs: &str, rhs: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = fcmp {pred} double {lhs}, {rhs}"));
        self.zext_i1_to_i64(&cmp)
    }

    pub(in crate::emit) fn emit_int_binary(&mut self, op: &str, left: &str, right: &str) -> String {
        match op {
            "+" => self.emit_checked_int_call("@tsp_int_add_checked", left, right),
            "-" => self.emit_checked_int_call("@tsp_int_sub_checked", left, right),
            "*" => self.emit_checked_int_call("@tsp_int_mul_checked", left, right),
            "/" | "%" => {
                let helper = if op == "/" {
                    "@tsp_int_div_checked"
                } else {
                    "@tsp_int_rem_checked"
                };
                self.emit_checked_int_call(helper, left, right)
            }
            "&" => self.emit_simple_binop("and", left, right),
            "|" => self.emit_simple_binop("or", left, right),
            "^" => self.emit_simple_binop("xor", left, right),
            "<<" | ">>" | ">>>" => {
                let masked = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{masked} = and i64 {right}, 63"));
                let mnemonic = match op {
                    "<<" => "shl",
                    ">>" => "ashr",
                    ">>>" => "lshr",
                    _ => unreachable!(),
                };
                self.emit_simple_binop(mnemonic, left, &masked)
            }
            "**" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{res} = call i64 @tsp_int_pow_checked(i64 {left}, i64 {right})"
                ));
                res
            }
            "==" | "===" => self.emit_icmp("eq", left, right),
            "!=" | "!==" => self.emit_icmp("ne", left, right),
            "<" => self.emit_icmp("slt", left, right),
            "<=" => self.emit_icmp("sle", left, right),
            ">" => self.emit_icmp("sgt", left, right),
            ">=" => self.emit_icmp("sge", left, right),
            other => {
                self.unsupported(format!("二元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    pub(in crate::emit) fn emit_checked_int_call(
        &mut self,
        helper: &str,
        left: &str,
        right: &str,
    ) -> String {
        let result = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{result} = call i64 {helper}(i64 {left}, i64 {right})"
        ));
        result
    }

    pub(in crate::emit) fn emit_simple_binop(
        &mut self,
        inst: &str,
        left: &str,
        right: &str,
    ) -> String {
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{res} = {inst} i64 {left}, {right}"));
        res
    }

    pub(in crate::emit) fn emit_icmp(&mut self, pred: &str, left: &str, right: &str) -> String {
        let cmp = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp} = icmp {pred} i64 {left}, {right}"));
        self.zext_i1_to_i64(&cmp)
    }

    pub(in crate::emit) fn emit_string_compare(
        &mut self,
        op: &str,
        left: &str,
        right: &str,
    ) -> String {
        let left_ptr = self.inttoptr(left);
        let right_ptr = self.inttoptr(right);
        let cmp_i32 = self.fn_ctx.fresh_reg();
        let helper = if matches!(op, "==" | "===" | "!=" | "!==") {
            "@strcmp"
        } else {
            "@tsp_string_compare_utf16"
        };
        self.fn_ctx.push_inst(&format!(
            "{cmp_i32} = call i32 {helper}(ptr {left_ptr}, ptr {right_ptr})"
        ));
        let pred = match op {
            "==" | "===" => "eq",
            "!=" | "!==" => "ne",
            "<" => "slt",
            "<=" => "sle",
            ">" => "sgt",
            ">=" => "sge",
            _ => unreachable!(),
        };
        let cmp_i1 = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{cmp_i1} = icmp {pred} i32 {cmp_i32}, 0"));
        self.zext_i1_to_i64(&cmp_i1)
    }

    pub(in crate::emit) fn emit_int_unary(&mut self, op: &str, val: &str) -> String {
        match op {
            "-" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{res} = call i64 @tsp_int_neg_checked(i64 {val})"));
                res
            }
            "+" => val.to_owned(),
            "!" => {
                let cmp = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{cmp} = icmp eq i64 {val}, 0"));
                self.zext_i1_to_i64(&cmp)
            }
            "~" => {
                let res = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!("{res} = xor i64 {val}, -1"));
                res
            }
            other => {
                self.unsupported(format!("一元运算符 `{other}`"));
                "0".to_owned()
            }
        }
    }

    pub(in crate::emit) fn emit_short_circuit(
        &mut self,
        op: &str,
        left: mir::MirExprId,
        right: mir::MirExprId,
    ) -> String {
        let result_slot = self.fn_ctx.alloc_slot();
        let left_val = self.emit_expression(left);
        self.fn_ctx
            .push_inst(&format!("store i64 {left_val}, ptr {result_slot}"));
        let is_nz = self.is_nonzero(&left_val);
        let eval_rhs = self.fn_ctx.fresh_label("sc_rhs");
        let end = self.fn_ctx.fresh_label("sc_end");
        if matches!(op, "||" | "??") {
            self.fn_ctx.emit_cond_br(&is_nz, &end, &eval_rhs);
        } else {
            self.fn_ctx.emit_cond_br(&is_nz, &eval_rhs, &end);
        }
        self.fn_ctx.emit_label(&eval_rhs);
        let right_val = self.emit_expression(right);
        self.fn_ctx
            .push_inst(&format!("store i64 {right_val}, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }
}
