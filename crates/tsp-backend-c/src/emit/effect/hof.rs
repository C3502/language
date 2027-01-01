//! Effect-aware eager Array/ReadonlyArray combinators.

use tsp_ir::CoreExpr;

use super::CEmitter;

impl CEmitter<'_> {
    /// Lowers an eager Array/ReadonlyArray combinator into the current
    /// effect state machine. The callback call is delegated through
    /// `emit_effect_call_delegate`, so an operation performed by the callback
    /// suspends this frame and later resumes inside the same loop iteration.
    pub(crate) fn emit_effect_hof(
        &mut self,
        object: &CoreExpr,
        method: &str,
        args: &[CoreExpr],
        dest: usize,
    ) -> bool {
        if !self.current_is_effect_frame
            || args.is_empty()
            || !matches!(
                method,
                "map"
                    | "filter"
                    | "forEach"
                    | "reduce"
                    | "reduceRight"
                    | "some"
                    | "every"
                    | "find"
                    | "findIndex"
                    | "flatMap"
            )
        {
            return false;
        }
        // Only intercept calls whose callback is itself an effect stepper;
        // ordinary user-defined `map` methods with pure callbacks keep their
        // normal method dispatch.
        let callback_is_effectful = args.iter().any(|arg| {
            let target = match &arg.kind {
                tsp_ir::CoreExprKind::MakeClosure { func, .. }
                | tsp_ir::CoreExprKind::FuncRef(func) => Some(*func),
                _ => None,
            };
            target.is_some_and(|target| self.program.function(target).is_some_and(|f| f.effectful))
        });
        if !callback_is_effectful {
            return false;
        }
        let receiver = self.alloc_temp();
        self.emit_expr(object, receiver);
        let argument_base = self.alloc_temps(args.len());
        for (index, argument) in args.iter().enumerate() {
            self.emit_expr(argument, argument_base + index);
        }
        let callback = argument_base;
        let length = self.alloc_temp();
        self.line(&format!(
            "slots[{length}] = tsp_member_get(slots[{receiver}], \"length\");"
        ));
        let index = self.alloc_temp();
        let accumulator = self.alloc_temp();
        let callback_result = self.alloc_temp();
        let result = self.alloc_temp();
        let item = self.alloc_temp();
        let inner_index = self.alloc_temp();
        let inner_length = self.alloc_temp();
        let callback_args = self.alloc_temps(if matches!(method, "reduce" | "reduceRight") {
            4
        } else {
            3
        });
        let loop_label = self.fresh_label("effect_hof_loop");
        let inner_label = self.fresh_label("effect_hof_inner");
        let done_label = self.fresh_label("effect_hof_done");

        let reduce = matches!(method, "reduce" | "reduceRight");
        let right = method == "reduceRight";
        if reduce {
            let has_initial = args.len() > 1;
            if !has_initial {
                self.line(&format!(
                    "if (tsp_eq(slots[{length}], tsp_int(0))) tsp_trap(\"reduce of empty array without an initial value\");"
                ));
            }
            if has_initial {
                self.line(&format!("slots[{index}] = tsp_int(0);"));
                self.line(&format!(
                    "slots[{accumulator}] = slots[{}];",
                    argument_base + 1
                ));
                self.line(&format!("slots[{result}] = slots[{}];", argument_base + 1));
            } else {
                self.line(&format!(
                    "slots[{index}] = tsp_int({});",
                    if right { -2 } else { 1 }
                ));
                self.line(&format!(
                    "slots[{accumulator}] = tsp_index_get(slots[{receiver}], tsp_int({}));",
                    if right { -1 } else { 0 }
                ));
                self.line(&format!("slots[{result}] = slots[{accumulator}];"));
            }
        } else {
            self.line(&format!("slots[{index}] = tsp_int(0);"));
            let initialization = match method {
                "map" | "filter" | "flatMap" => {
                    format!("slots[{result}] = tsp_array_new(0u, NULL);")
                }
                "some" => format!("slots[{result}] = tsp_bool(false);"),
                "every" => format!("slots[{result}] = tsp_bool(true);"),
                "findIndex" => format!("slots[{result}] = tsp_int(-1);"),
                _ => format!("slots[{result}] = tsp_undefined();"),
            };
            self.line(&initialization);
        }
        if right {
            self.line(&format!(
                "slots[{index}] = {};",
                if reduce && args.len() > 1 {
                    format!("tsp_isub(slots[{length}], tsp_int(1))")
                } else {
                    format!(
                        "tsp_isub(slots[{length}], tsp_int({}))",
                        if reduce { 2 } else { 1 }
                    )
                }
            ));
        }

        self.line(&format!("{loop_label}: ;"));
        if right {
            self.line(&format!(
                "if (tsp_truthy_inline(tsp_lt(slots[{index}], tsp_int(0)))) goto {done_label};"
            ));
        } else {
            self.line(&format!(
                "if (!tsp_truthy_inline(tsp_lt(slots[{index}], slots[{length}]))) goto {done_label};"
            ));
        }
        self.line(&format!(
            "slots[{item}] = tsp_index_get(slots[{receiver}], slots[{index}]);"
        ));
        if reduce {
            self.line(&format!("slots[{callback_args}] = slots[{accumulator}];"));
            self.line(&format!("slots[{}] = slots[{item}];", callback_args + 1));
            self.line(&format!("slots[{}] = slots[{index}];", callback_args + 2));
            self.line(&format!(
                "slots[{}] = slots[{receiver}];",
                callback_args + 3
            ));
        } else {
            self.line(&format!("slots[{callback_args}] = slots[{item}];"));
            self.line(&format!("slots[{}] = slots[{index}];", callback_args + 1));
            self.line(&format!(
                "slots[{}] = slots[{receiver}];",
                callback_args + 2
            ));
        }
        self.line(&format!(
            "slots[{callback_result}] = tsp_call_value(slots[{callback}], {}u, &slots[{callback_args}]);",
            if reduce { 4 } else { 3 }
        ));
        self.emit_pending_jump();
        self.emit_effect_call_delegate(callback_result);

        match method {
            "map" => {
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{callback_result}]);"
                ));
            }
            "filter" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) (void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{item}]);"
                ));
            }
            "forEach" | "reduce" | "reduceRight" => {
                if reduce {
                    self.line(&format!("slots[{accumulator}] = slots[{callback_result}];"));
                    self.line(&format!("slots[{result}] = slots[{callback_result}];"));
                }
            }
            "some" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = tsp_bool(true); goto {done_label}; }}"
                ));
            }
            "every" => {
                self.line(&format!(
                    "if (!tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = tsp_bool(false); goto {done_label}; }}"
                ));
            }
            "find" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = slots[{item}]; goto {done_label}; }}"
                ));
            }
            "findIndex" => {
                self.line(&format!(
                    "if (tsp_truthy_inline(slots[{callback_result}])) {{ slots[{result}] = slots[{index}]; goto {done_label}; }}"
                ));
            }
            "flatMap" => {
                self.line(&format!(
                    "if (tsp_is_obj_kind(slots[{callback_result}], TSP_OBJ_ARRAY)) {{"
                ));
                self.indent += 1;
                self.line(&format!(
                    "slots[{inner_length}] = tsp_member_get(slots[{callback_result}], \"length\");"
                ));
                self.line(&format!("slots[{inner_index}] = tsp_int(0);"));
                self.line(&format!("{inner_label}: ;"));
                self.line(&format!(
                    "if (!tsp_truthy_inline(tsp_lt(slots[{inner_index}], slots[{inner_length}]))) goto {}_inner_done;",
                    inner_label
                ));
                self.line(&format!(
                    "slots[{item}] = tsp_index_get(slots[{callback_result}], slots[{inner_index}]);"
                ));
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{item}]);"
                ));
                self.line(&format!(
                    "slots[{inner_index}] = tsp_iadd(slots[{inner_index}], tsp_int(1));"
                ));
                self.line(&format!("goto {inner_label};"));
                self.line(&format!("{inner_label}_inner_done: ;"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.line(&format!(
                    "(void)tsp_call_collection_method(slots[{result}], \"push\", 1u, &slots[{callback_result}]);"
                ));
                self.indent -= 1;
                self.line("}");
            }
            _ => {}
        }
        self.line(&format!(
            "slots[{index}] = tsp_iadd(slots[{index}], tsp_int({}));",
            if right { -1 } else { 1 }
        ));
        self.line(&format!("goto {loop_label};"));
        self.line(&format!("{done_label}: ;"));
        self.line(&format!("slots[{dest}] = slots[{result}];"));
        true
    }
}
