//! Native codegen stdlib submodule.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_collection_ctor(
        &mut self,
        is_map: bool,
        args: &[mir::MirExprId],
    ) -> String {
        let func = if is_map {
            "@tsp_map_init"
        } else {
            "@tsp_set_init"
        };
        let dest = self.emit_std_ptr(func, &[]);
        let dest_ptr = self.inttoptr(&dest);
        if args.is_empty() || (args.len() == 1 && self.literal_int(args[0]) == Some(0)) {
            return dest;
        }
        let (shape, _) = self.parse_shape(args, 1);
        match shape[0] {
            0 => dest,
            1 => {
                let elemkind = shape.get(1).copied().unwrap_or(1);
                let keykind = shape.get(2).copied().unwrap_or(1);
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            format!("i64 {keykind}"),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            format!("i64 {elemkind}"),
                        ],
                    );
                }
                dest
            }
            2 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.unsupported("Map 构造器的 String 源");
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_string",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            3 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_copy",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_map",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            4 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_set",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_copy",
                        &[format!("ptr {dest_ptr}"), format!("ptr {src_ptr}")],
                    );
                }
                dest
            }
            5 => {
                let islot = shape.get(1).copied().unwrap_or(-1);
                let nslot = shape.get(2).copied().unwrap_or(0);
                let elemkind = shape.get(3).copied().unwrap_or(1);
                let src = self.emit_expression(args[0]);
                let iter_word = if islot >= 0 {
                    self.emit_virtual_call_with_word(&src, islot as usize, &[])
                } else {
                    src
                };
                let arr_ptr = self.emit_iterator_to_array(&iter_word, nslot);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {arr_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {arr_ptr}"),
                            format!("i64 {elemkind}"),
                        ],
                    );
                }
                dest
            }
            _ => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                if is_map {
                    self.emit_std_void(
                        "@tsp_map_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                } else {
                    self.emit_std_void(
                        "@tsp_set_ctor_from_array",
                        &[
                            format!("ptr {dest_ptr}"),
                            format!("ptr {src_ptr}"),
                            "i64 1".to_owned(),
                        ],
                    );
                }
                dest
            }
        }
    }

    pub(in crate::emit) fn emit_map_group_by(&mut self, args: &[mir::MirExprId]) -> String {
        if args.len() < 2 {
            self.unsupported("Map.groupBy 的参数");
            return "0".to_owned();
        }
        let (shape, next) = self.parse_shape(args, 2);
        let keykind = args
            .get(next)
            .and_then(|&arg| self.literal_int(arg))
            .unwrap_or(1);
        let clos = self.std_word(args, 1, "0");
        let arr_ptr = match shape[0] {
            0 => {
                let empty = self.emit_std_ptr("@tsp_map_init", &[]);
                return empty;
            }
            2 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            3 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_map_entries", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            4 => {
                let src = self.emit_expression(args[0]);
                let src_ptr = self.inttoptr(&src);
                let arr = self.emit_std_ptr("@tsp_set_values", &[format!("ptr {src_ptr}")]);
                self.inttoptr(&arr)
            }
            5 => {
                let islot = shape.get(1).copied().unwrap_or(-1);
                let nslot = shape.get(2).copied().unwrap_or(0);
                let src = self.emit_expression(args[0]);
                let iter_word = if islot >= 0 {
                    self.emit_virtual_call_with_word(&src, islot as usize, &[])
                } else {
                    src
                };
                self.emit_iterator_to_array(&iter_word, nslot)
            }
            _ => {
                let src = self.emit_expression(args[0]);
                self.inttoptr(&src)
            }
        };
        self.emit_std_i64(
            "@tsp_map_group_by_array",
            &[
                format!("ptr {arr_ptr}"),
                format!("i64 {clos}"),
                format!("i64 {keykind}"),
            ],
        )
    }

    pub(in crate::emit) fn emit_set_operand(
        &mut self,
        operand: mir::MirExprId,
        code: i64,
        args: &[mir::MirExprId],
    ) -> (String, String, String, String, String, String, String) {
        match code {
            1 | 2 => {
                let word = self.emit_expression(operand);
                let ptr = self.inttoptr(&word);
                let len = self.load_i64(&ptr);
                let kind_off = if code == 1 { 3 } else { 4 };
                let vslot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vslot} = getelementptr inbounds i64, ptr {ptr}, i64 2"
                ));
                let vw = self.load_i64(&vslot);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{vals} = inttoptr i64 {vw} to ptr"));
                let kslot = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{kslot} = getelementptr inbounds i64, ptr {ptr}, i64 {kind_off}"
                ));
                let kw = self.load_i64(&kslot);
                let kinds = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{kinds} = inttoptr i64 {kw} to ptr"));
                (
                    vals,
                    kinds,
                    len.clone(),
                    "1".to_owned(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            31..=33 => {
                let elemkind = code - 30;
                let word = self.emit_expression(operand);
                let arr = self.inttoptr(&word);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                (
                    vals,
                    "null".to_owned(),
                    len.clone(),
                    elemkind.to_string(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            4 => {
                let word = self.emit_expression(operand);
                let text = self.inttoptr(&word);
                let arrw = self.emit_std_ptr("@tsp_string_to_array", &[format!("ptr {text}")]);
                let arr = self.inttoptr(&arrw);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                (
                    vals,
                    "null".to_owned(),
                    len.clone(),
                    "2".to_owned(),
                    len,
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
            5 => {
                let other_word = self.emit_expression(operand);
                let has_slot = args
                    .get(3)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(-1);
                let explicit_size = match args.get(4) {
                    Some(&arg) => match self.literal_int(arg) {
                        Some(-1) => None,
                        _ => Some(self.emit_expression(arg)),
                    },
                    None => None,
                };
                if let Some(size_word) = explicit_size.as_deref() {
                    let negative = self.fn_ctx.fresh_reg();
                    self.fn_ctx
                        .push_inst(&format!("{negative} = icmp slt i64 {size_word}, 0"));
                    let trap_label = self.fn_ctx.fresh_label("setlike_size_trap");
                    let ok_label = self.fn_ctx.fresh_label("setlike_size_ok");
                    self.fn_ctx.emit_cond_br(&negative, &trap_label, &ok_label);
                    self.fn_ctx.emit_label(&trap_label);
                    self.fn_ctx
                        .push_inst("call void @tsp_trap(ptr @.tsp_trap_set_like_size_str)");
                    self.fn_ctx.push_inst("unreachable");
                    self.fn_ctx.emit_label(&ok_label);
                }
                let iter_word = match args.get(5) {
                    Some(&call) => self.emit_expression(call),
                    None => "0".to_owned(),
                };
                let next_slot = args
                    .get(6)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(0);
                let elemkind = args
                    .get(7)
                    .and_then(|&arg| self.literal_int(arg))
                    .unwrap_or(1);
                let arr = self.emit_iterator_to_array(&iter_word, next_slot);
                let len = self.load_i64(&arr);
                let vals = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{vals} = getelementptr inbounds i64, ptr {arr}, i64 1"
                ));
                let osize = explicit_size.unwrap_or_else(|| len.clone());
                (
                    vals,
                    "null".to_owned(),
                    len,
                    elemkind.to_string(),
                    osize,
                    other_word,
                    has_slot.to_string(),
                )
            }
            _ => {
                self.unsupported("Set 集合运算的操作数类型");
                (
                    "null".to_owned(),
                    "null".to_owned(),
                    "0".to_owned(),
                    "1".to_owned(),
                    "0".to_owned(),
                    "0".to_owned(),
                    "-1".to_owned(),
                )
            }
        }
    }

    pub(in crate::emit) fn emit_set_algebra(
        &mut self,
        method: &str,
        recv: &str,
        args: &[mir::MirExprId],
    ) -> String {
        let Some(&operand) = args.get(1) else {
            self.unsupported("Set 集合运算的参数");
            return "0".to_owned();
        };
        let code = args
            .get(2)
            .and_then(|&arg| self.literal_int(arg))
            .unwrap_or(0);
        let sp = self.inttoptr(recv);
        let (ovals, okinds, ocount, okind, osize, other_word, has_slot) =
            self.emit_set_operand(operand, code, args);
        let helper = match method {
            "difference" => "@tsp_set_difference_op",
            "intersection" => "@tsp_set_intersection_op",
            "symmetricDifference" => "@tsp_set_symmetric_difference_op",
            "union" => "@tsp_set_union_op",
            "isSubsetOf" => "@tsp_set_is_subset_op",
            "isSupersetOf" => "@tsp_set_is_superset_op",
            _ => "@tsp_set_is_disjoint_op",
        };
        match method {
            "difference" | "isSubsetOf" => self.emit_std_i64(
                helper,
                &[
                    format!("ptr {sp}"),
                    format!("ptr {ovals}"),
                    format!("i64 {ocount}"),
                    format!("i64 {osize}"),
                    format!("i64 {other_word}"),
                    format!("i64 {has_slot}"),
                ],
            ),
            _ => self.emit_std_i64(
                helper,
                &[
                    format!("ptr {sp}"),
                    format!("ptr {ovals}"),
                    format!("ptr {okinds}"),
                    format!("i64 {ocount}"),
                    format!("i64 {okind}"),
                    format!("i64 {osize}"),
                    format!("i64 {other_word}"),
                    format!("i64 {has_slot}"),
                ],
            ),
        }
    }

    pub(in crate::emit) fn emit_parse_promise(
        &mut self,
        helper: &str,
        value_args: &[String],
        error_message: &str,
    ) -> String {
        let value_slot = self.fn_ctx.alloc_slot();
        let result_slot = self.fn_ctx.alloc_slot();
        let mut call_args = value_args.to_vec();
        call_args.push(format!("ptr {value_slot}"));
        let status = self.fn_ctx.fresh_reg();
        self.fn_ctx.push_inst(&format!(
            "{status} = call i64 {helper}({})",
            call_args.join(", ")
        ));
        let ok = self.is_nonzero(&status);
        let success = self.fn_ctx.fresh_label("parse_success");
        let failure = self.fn_ctx.fresh_label("parse_failure");
        let end = self.fn_ctx.fresh_label("parse_end");
        self.fn_ctx.emit_cond_br(&ok, &success, &failure);
        self.fn_ctx.emit_label(&failure);
        let error = self.emit_std_i64(
            "@tsp_error_new",
            &[format!("ptr {error_message}"), "i64 0".to_owned()],
        );
        let rejected = self.emit_std_i64("@tsp_promise_reject", &[format!("i64 {error}")]);
        self.fn_ctx
            .push_inst(&format!("store i64 {rejected}, ptr {result_slot}"));
        self.fn_ctx.emit_br(&end);
        self.fn_ctx.emit_label(&success);
        let value = self.load_i64(&value_slot);
        let fulfilled = self.emit_std_i64("@tsp_promise_resolve", &[format!("i64 {value}")]);
        self.fn_ctx
            .push_inst(&format!("store i64 {fulfilled}, ptr {result_slot}"));
        self.fn_ctx.emit_label(&end);
        self.load_i64(&result_slot)
    }

    pub(in crate::emit) fn emit_int_parse_promise(
        &mut self,
        args: &[mir::MirExprId],
        min: i64,
        max: i64,
    ) -> String {
        let text = self.std_word(args, 0, "0");
        let kind = args
            .first()
            .map(|id| self.expression_value_kind(*id))
            .unwrap_or(MirValueKind::String);
        let text = if kind == MirValueKind::String || kind == MirValueKind::Unknown {
            text
        } else {
            self.emit_value_to_string(&text, kind)
        };
        let radix = self.std_word(args, 1, "10");
        let text_ptr = self.inttoptr(&text);
        self.emit_parse_promise(
            "@tsp_parse_int_range_checked",
            &[
                format!("ptr {text_ptr}"),
                format!("i64 {radix}"),
                format!("i64 {min}"),
                format!("i64 {max}"),
            ],
            "@.tsp_invalid_int_str",
        )
    }
}
