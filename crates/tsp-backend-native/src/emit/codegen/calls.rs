//! Native codegen: direct, spread and closure call lowering.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_call(
        &mut self,
        callee: mir::MirExprId,
        args: &[mir::MirExprId],
    ) -> String {
        match self.module.expression(callee).clone() {
            MirExpression::Member { object, property } => {
                if property == "push" && args.len() == 1 {
                    if self.expression_value_kind(object) != MirValueKind::Array {
                        self.unsupported("`push` 的目标不是数组");
                        return "0".to_owned();
                    }
                    let arr_word = self.emit_expression(object);
                    let val = self.emit_expression(args[0]);
                    let arr_ptr = self.inttoptr(&arr_word);
                    let grown_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown_ptr} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {val})"
                    ));
                    let grown_word = self.ptrtoint(&grown_ptr);
                    if let MirExpression::Local { name } = self.module.expression(object).clone() {
                        self.store_var(&name, &grown_word);
                    }
                    return grown_word;
                }
                if property == "charAt" && args.len() == 1 {
                    if self.expression_value_kind(object) != MirValueKind::String {
                        self.unsupported("`charAt` 的目标不是字符串");
                        return "0".to_owned();
                    }
                    let recv_word = self.emit_expression(object);
                    let idx = self.emit_expression(args[0]);
                    let recv_ptr = self.inttoptr(&recv_word);
                    let ch_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{ch_ptr} = call ptr @tsp_string_char_at(ptr {recv_ptr}, i64 {idx})"
                    ));
                    return self.ptrtoint(&ch_ptr);
                }
                if property == "toString" && args.len() <= 1 {
                    let val = self.emit_expression(object);
                    let kind = self.expression_value_kind(object);
                    return self.emit_to_string(&val, kind);
                }
                if property == "__slice__" && args.len() == 2 {
                    let obj_kind = self.expression_value_kind(object);
                    if !matches!(obj_kind, MirValueKind::Array | MirValueKind::Unknown) {
                        self.unsupported("`__slice__` 的目标不是数组");
                        return "0".to_owned();
                    }
                    let arr_word = self.emit_expression(object);
                    let start = self.emit_expression(args[0]);
                    let count = self.emit_expression(args[1]);
                    let arr_ptr = self.inttoptr(&arr_word);
                    let sliced_ptr = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{sliced_ptr} = call ptr @tsp_array_slice(ptr {arr_ptr}, i64 {start}, i64 {count})"
                    ));
                    return self.ptrtoint(&sliced_ptr);
                }
                if matches!(property.as_str(), "then" | "catch" | "finally") {
                    let recv = self.emit_expression(object);
                    if property == "then" {
                        let onf = match args.first() {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let onr = match args.get(1) {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let res = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_then(i64 {recv}, i64 {onf}, i64 {onr})"
                        ));
                        return res;
                    }
                    if property == "catch" {
                        let onr = match args.first() {
                            Some(a) => self.emit_expression(*a),
                            None => "0".to_owned(),
                        };
                        let res = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{res} = call i64 @tsp_promise_then(i64 {recv}, i64 0, i64 {onr})"
                        ));
                        return res;
                    }
                    let onfin = match args.first() {
                        Some(a) => self.emit_expression(*a),
                        None => "0".to_owned(),
                    };
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_promise_finally(i64 {recv}, i64 {onfin})"
                    ));
                    return res;
                }
                if property == "abort" {
                    let recv = self.emit_expression(object);
                    let reason = match args.first() {
                        Some(a) => self.emit_expression(*a),
                        None => "0".to_owned(),
                    };
                    self.fn_ctx.push_inst(&format!(
                        "call void @tsp_abort_controller_abort(i64 {recv}, i64 {reason})"
                    ));
                    return "0".to_owned();
                }
                if property == "dispose" {
                    let recv = self.emit_expression(object);
                    self.fn_ctx
                        .push_inst(&format!("call void @tsp_dispose(i64 {recv})"));
                    return "0".to_owned();
                }
                if property == "reset" {
                    let recv = self.emit_expression(object);
                    let has_ms = args.first().is_some_and(|a| {
                        !matches!(
                            self.module.expression(*a),
                            MirExpression::Literal(MirLiteral::Undefined)
                        )
                    });
                    let ms = match args.first() {
                        Some(a) => self.emit_expression(*a),
                        None => "0".to_owned(),
                    };
                    let has = if has_ms { "1" } else { "0" };
                    self.fn_ctx.push_inst(&format!(
                        "call void @tsp_timer_reset(i64 {recv}, i64 {has}, i64 {ms})"
                    ));
                    return "0".to_owned();
                }
                if property == "onAbort" {
                    let recv = self.emit_expression(object);
                    let listener = match args.first() {
                        Some(a) => self.emit_expression(*a),
                        None => "0".to_owned(),
                    };
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_abort_signal_on_abort(i64 {recv}, i64 {listener})"
                    ));
                    return res;
                }
                if property == "waitAborted" {
                    let recv = self.emit_expression(object);
                    let res = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{res} = call i64 @tsp_abort_signal_wait_aborted(i64 {recv})"
                    ));
                    return res;
                }
                if property == "resolve" || property == "reject" {
                    let recv = self.emit_expression(object);
                    let recv_ptr = self.inttoptr(&recv);
                    let offset = if property == "resolve" { 1 } else { 2 };
                    let slot = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{slot} = getelementptr inbounds i64, ptr {recv_ptr}, i64 {offset}"
                    ));
                    let clos_word = self.load_i64(&slot);
                    let call_args: Vec<MirCallArg> =
                        args.iter().copied().map(MirCallArg::Value).collect();
                    return self.emit_closure_call_with_args(&clos_word, &call_args, None);
                }
                self.unsupported("只支持标准库调用和 primitive `toString` 调用");
                "0".to_owned()
            }
            MirExpression::Local { name } => {
                if let Some(op) = name.strip_prefix("$std:") {
                    return self.emit_stdlib_call(op, args);
                }
                // Direct call path for top-level declared functions (not shadowed
                // by a local variable/parameter).
                if self.declared_functions.contains(&name)
                    && !self.fn_ctx.has_local(&name)
                    && !self.module.globals.contains(&name)
                {
                    return self.emit_direct_call(&name, args);
                }
                // Indirect closure call (locals, parameters, arrow functions,
                // captured closures, function expressions).
                let alias_hint = self.module.function_aliases.get(&name).cloned();
                let clos_word = self.load_var_or_fn(&name);
                let call_args: Vec<MirCallArg> =
                    args.iter().copied().map(MirCallArg::Value).collect();
                self.emit_closure_call_with_args(&clos_word, &call_args, alias_hint.as_deref())
            }
            MirExpression::Missing => "0".to_owned(),
            _ => {
                // Arbitrary expression returning a closure (e.g. `makeAdder(10)(5)`).
                let clos_word = self.emit_expression(callee);
                let call_args: Vec<MirCallArg> =
                    args.iter().copied().map(MirCallArg::Value).collect();
                self.emit_closure_call_with_args(&clos_word, &call_args, None)
            }
        }
    }

    pub(in crate::emit) fn emit_direct_call(
        &mut self,
        name: &str,
        args: &[mir::MirExprId],
    ) -> String {
        let hidden = self
            .module
            .function_type_params
            .get(name)
            .map(|params| vec!["0".to_owned(); params.len()])
            .unwrap_or_default();
        self.emit_direct_call_with_extra(name, args, hidden)
    }

    pub(in crate::emit) fn emit_direct_call_with_extra(
        &mut self,
        name: &str,
        args: &[mir::MirExprId],
        extra: Vec<String>,
    ) -> String {
        let expected_params = self.module.function_param_kinds.get(name).cloned();
        let param_count = self.module.function_param_counts.get(name).copied();
        let has_rest = self
            .module
            .function_has_rest
            .get(name)
            .copied()
            .unwrap_or(false);

        let fixed_count = if has_rest {
            param_count.unwrap_or(args.len()).saturating_sub(1)
        } else {
            param_count.unwrap_or(args.len())
        };

        let mut evaluated_args = Vec::with_capacity(fixed_count);
        for index in 0..fixed_count {
            if let Some(&argument) = args.get(index) {
                let raw = self.emit_expression(argument);
                let expect_float = expected_params
                    .as_ref()
                    .and_then(|kinds| kinds.get(index))
                    .copied()
                    == Some(MirValueKind::Float);
                let arg_is_float = self.expression_value_kind(argument) == MirValueKind::Float;
                let final_arg = if expect_float && !arg_is_float {
                    let f = self.sitofp_i64_to_double(&raw);
                    self.bitcast_double_to_i64(&f)
                } else {
                    raw
                };
                evaluated_args.push(final_arg);
            } else {
                evaluated_args.push("0".to_owned());
            }
        }
        // Extra arguments beyond the declared parameters are still evaluated
        // left-to-right for their side effects, then discarded.
        for &argument in args.iter().skip(fixed_count) {
            let _ = self.emit_expression(argument);
        }
        if has_rest {
            let rest_slice = if args.len() > fixed_count {
                &args[fixed_count..]
            } else {
                &[]
            };
            let rest_arr = self.emit_array_literal(rest_slice);
            evaluated_args.push(rest_arr);
        }

        let mut call_parts = vec!["ptr null".to_owned()];
        for val in &evaluated_args {
            call_parts.push(format!("i64 {val}"));
        }
        for val in &extra {
            call_parts.push(format!("i64 {val}"));
        }
        let sym = user_fn_symbol(name);
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {sym}({})",
            call_parts.join(", ")
        ));
        res
    }

    pub(in crate::emit) fn emit_spread_call(
        &mut self,
        callee: mir::MirExprId,
        args: &[MirCallArg],
    ) -> String {
        let clos_word = match self.module.expression(callee).clone() {
            MirExpression::Local { name } => self.load_var_or_fn(&name),
            _ => self.emit_expression(callee),
        };
        self.emit_closure_call_with_args(&clos_word, args, None)
    }

    pub(in crate::emit) fn emit_closure_call_with_args(
        &mut self,
        clos_word: &str,
        args: &[MirCallArg],
        param_hint_fn: Option<&str>,
    ) -> String {
        let expected_params =
            param_hint_fn.and_then(|name| self.module.function_param_kinds.get(name).cloned());
        let clos_ptr = self.inttoptr(clos_word);
        let thunk_ptr = self.fn_ctx.fresh_reg();
        self.fn_ctx
            .push_inst(&format!("{thunk_ptr} = load ptr, ptr {clos_ptr}"));

        let has_spread = args.iter().any(|a| matches!(a, MirCallArg::Spread(_)));
        if has_spread {
            let segments: Vec<MirArraySegment> = args
                .iter()
                .map(|a| match a {
                    MirCallArg::Value(e) => MirArraySegment::Value(*e),
                    MirCallArg::Spread(e) => MirArraySegment::Spread(*e),
                })
                .collect();
            let arr_word = self.emit_array_concat(&segments);
            let arr_ptr = self.inttoptr(&arr_word);
            let argc = self.load_i64(&arr_ptr);
            let argv = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{argv} = getelementptr inbounds i64, ptr {arr_ptr}, i64 1"
            ));
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 {argc}, ptr {argv})"
            ));
            return res;
        }

        if args.is_empty() {
            let res = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 0, ptr null)"
            ));
            return res;
        }

        // Evaluate all arguments before writing to `%call_argv` so nested
        // indirect calls cannot clobber the argument buffer.
        let mut vals = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let MirCallArg::Value(expr) = arg else {
                unreachable!()
            };
            let raw = self.emit_expression(*expr);
            let expect_float = expected_params
                .as_ref()
                .and_then(|kinds| kinds.get(index))
                .copied()
                == Some(MirValueKind::Float);
            let arg_is_float = self.expression_value_kind(*expr) == MirValueKind::Float;
            let final_arg = if expect_float && !arg_is_float {
                let f = self.sitofp_i64_to_double(&raw);
                self.bitcast_double_to_i64(&f)
            } else {
                raw
            };
            vals.push(final_arg);
        }

        self.fn_ctx.max_indirect_argc = self.fn_ctx.max_indirect_argc.max(vals.len());
        for (index, val) in vals.iter().enumerate() {
            let slot = self.fn_ctx.fresh_reg();
            self.fn_ctx.push_inst(&format!(
                "{slot} = getelementptr inbounds i64, ptr %call_argv, i64 {index}"
            ));
            self.fn_ctx
                .push_inst(&format!("store i64 {val}, ptr {slot}"));
        }
        let res = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{res} = call i64 {thunk_ptr}(ptr {clos_ptr}, i64 {}, ptr %call_argv)",
            vals.len()
        ));
        res
    }
}
