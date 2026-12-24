//! Native codegen stdlib submodule.

use super::*;

impl<'a> Codegen<'a> {
    pub(in crate::emit) fn emit_stdlib_instance(
        &mut self,
        recv_kind: &str,
        method: &str,
        args: &[mir::MirExprId],
    ) -> String {
        let recv = self.std_word(args, 0, "0");
        if recv_kind == "Date" {
            let receiver = format!("i64 {recv}");
            match method {
                "getTimestamp" | "hashCode" => {
                    return self
                        .emit_std_i64("@tsp_date_timestamp", std::slice::from_ref(&receiver));
                }
                "getTimezoneOffsetMinutes" => {
                    return self.emit_std_i64("@tsp_date_offset", std::slice::from_ref(&receiver));
                }
                "getYear" => {
                    return self.emit_std_i64("@tsp_date_get_year", std::slice::from_ref(&receiver))
                }
                "getMonth" => {
                    return self
                        .emit_std_i64("@tsp_date_get_month", std::slice::from_ref(&receiver))
                }
                "getDay" => {
                    return self.emit_std_i64("@tsp_date_get_day", std::slice::from_ref(&receiver))
                }
                "getWeekday" => {
                    return self
                        .emit_std_i64("@tsp_date_get_weekday", std::slice::from_ref(&receiver))
                }
                "getHour" => {
                    return self.emit_std_i64("@tsp_date_get_hour", std::slice::from_ref(&receiver))
                }
                "getMinute" => {
                    return self
                        .emit_std_i64("@tsp_date_get_minute", std::slice::from_ref(&receiver))
                }
                "getSecond" => {
                    return self
                        .emit_std_i64("@tsp_date_get_second", std::slice::from_ref(&receiver))
                }
                "getMillisecond" => {
                    return self.emit_std_i64(
                        "@tsp_date_get_millisecond",
                        std::slice::from_ref(&receiver),
                    );
                }
                "toUtc" => {
                    return self.emit_std_i64("@tsp_date_to_utc", std::slice::from_ref(&receiver))
                }
                "toLocal" => {
                    return self.emit_std_i64("@tsp_date_to_local", std::slice::from_ref(&receiver))
                }
                "toIsoString" | "toString" => {
                    return self
                        .emit_std_ptr("@tsp_date_iso_string", std::slice::from_ref(&receiver));
                }
                "addMilliseconds" => {
                    let ms = self.std_word(args, 1, "0");
                    return self.emit_std_i64(
                        "@tsp_date_add_milliseconds",
                        &[receiver, format!("i64 {ms}")],
                    );
                }
                "withYear" | "withMonth" | "withDay" | "withHour" | "withMinute" | "withSecond"
                | "withMillisecond" => {
                    let value = self.std_word(args, 1, "0");
                    let helper = match method {
                        "withYear" => "@tsp_date_with_year",
                        "withMonth" => "@tsp_date_with_month",
                        "withDay" => "@tsp_date_with_day",
                        "withHour" => "@tsp_date_with_hour",
                        "withMinute" => "@tsp_date_with_minute",
                        "withSecond" => "@tsp_date_with_second",
                        _ => "@tsp_date_with_millisecond",
                    };
                    return self.emit_std_i64(helper, &[receiver, format!("i64 {value}")]);
                }
                "equals" => {
                    let other = self.std_word(args, 1, "0");
                    return self
                        .emit_std_i64("@tsp_date_equals", &[receiver, format!("i64 {other}")]);
                }
                "compareTo" => {
                    let other = self.std_word(args, 1, "0");
                    return self
                        .emit_std_i64("@tsp_date_compare", &[receiver, format!("i64 {other}")]);
                }
                _ => {}
            }
        }
        match (recv_kind, method) {
            ("ArrayIterator", "next") => {
                return self.emit_std_i64("@tsp_array_iterator_next", &[format!("i64 {recv}")]);
            }
            ("MapIterator", "next") => {
                return self.emit_std_i64("@tsp_map_iterator_next", &[format!("i64 {recv}")]);
            }
            ("SetIterator", "next") => {
                return self.emit_std_i64("@tsp_set_iterator_next", &[format!("i64 {recv}")]);
            }
            ("Iterator", "self") => return recv,
            ("IteratorObject", "next") => {
                return self.emit_std_i64("@tsp_iterator_helper_next", &[format!("i64 {recv}")]);
            }
            ("IteratorObject", "dispose") => {
                return self.emit_std_i64("@tsp_iterator_helper_dispose", &[format!("i64 {recv}")]);
            }
            ("TimerInterval", "next") => {
                return self.emit_std_i64("@tsp_timer_interval_next", &[format!("i64 {recv}")]);
            }
            ("TimerInterval", "dispose") => {
                return self.emit_std_i64("@tsp_timer_interval_dispose", &[format!("i64 {recv}")]);
            }
            ("TimerInterval", "self") => return recv,
            ("IteratorHelper", "map") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_map",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "filter") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_filter",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "flatMap") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_flat_map",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "take") => {
                let limit = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_take",
                    &[format!("i64 {recv}"), format!("i64 {limit}")],
                );
            }
            ("IteratorHelper", "drop") => {
                let limit = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_drop",
                    &[format!("i64 {recv}"), format!("i64 {limit}")],
                );
            }
            ("IteratorHelper", "forEach") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_for_each",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "reduce") => {
                let cb = self.std_word(args, 1, "0");
                let initial = self.std_word(args, 2, "0");
                let has_init = if args.len() >= 4 {
                    self.std_word(args, 3, "0")
                } else if args.len() >= 3 {
                    "1".to_owned()
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64(
                    "@tsp_iterator_helper_reduce",
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {cb}"),
                        format!("i64 {initial}"),
                        format!("i64 {has_init}"),
                    ],
                );
            }
            ("IteratorHelper", "toArray") => {
                return self
                    .emit_std_i64("@tsp_iterator_helper_to_array", &[format!("i64 {recv}")]);
            }
            ("IteratorHelper", "every") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_every",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "some") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_some",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("IteratorHelper", "find") => {
                let cb = self.std_word(args, 1, "0");
                return self.emit_std_i64(
                    "@tsp_iterator_helper_find",
                    &[format!("i64 {recv}"), format!("i64 {cb}")],
                );
            }
            ("Generator", "trap_reentrant") => {
                self.emit_std_void("@tsp_generator_trap_reentrant", &[]);
                return "0".to_owned();
            }
            ("ArrayIterator" | "MapIterator" | "SetIterator", "dispose") => {
                return self
                    .emit_std_i64("@tsp_collection_iterator_dispose", &[format!("i64 {recv}")]);
            }
            ("Array", "keys" | "values" | "entries" | "iterator") => {
                let arr = self.inttoptr(&recv);
                let mode = match method {
                    "keys" => 0,
                    "values" | "iterator" => 1,
                    _ => 2,
                };
                return self.emit_collection_iterator("$ArrayIterator", &arr, mode);
            }
            ("Map", "keys" | "values" | "entries" | "iterator") => {
                let mp = self.inttoptr(&recv);
                let mode = match method {
                    "keys" => 0,
                    "values" => 1,
                    _ => 2,
                };
                return self.emit_collection_iterator("$MapIterator", &mp, mode);
            }
            ("Set", "keys" | "values" | "entries" | "iterator") => {
                let sp = self.inttoptr(&recv);
                let mode = if method == "entries" { 2 } else { 1 };
                return self.emit_collection_iterator("$SetIterator", &sp, mode);
            }
            ("Map", "getOrInsert") => {
                let key = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_get_or_insert_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "getOrInsertComputed") => {
                let key = self.std_word(args, 1, "0");
                let clos = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_get_or_insert_computed_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {kind}"),
                        format!("i64 {clos}"),
                    ],
                );
            }
            (
                "Set",
                "difference"
                | "intersection"
                | "isDisjointFrom"
                | "isSubsetOf"
                | "isSupersetOf"
                | "symmetricDifference"
                | "union",
            ) => {
                return self.emit_set_algebra(method, &recv, args);
            }
            ("Int" | "Boolean", "hashCode") => return recv,
            ("Float", "hashCode") => {
                let value = self.bitcast_i64_to_double(&recv);
                let is_zero = self.emit_fcmp("oeq", &value, "0.0");
                let zero = self.is_nonzero(&is_zero);
                let hash = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{hash} = select i1 {zero}, i64 0, i64 {recv}"));
                return hash;
            }
            ("Int" | "Float", "compareTo") => {
                let rhs = self.std_word(args, 1, "0");
                let helper = if recv_kind == "Float" {
                    let rhs_kind = self.expression_value_kind(args[1]);
                    let rhs = self.std_to_double(&rhs, rhs_kind);
                    let lhs = self.bitcast_i64_to_double(&recv);
                    return self.emit_std_i64(
                        "@tsp_float_compare",
                        &[format!("double {lhs}"), format!("double {rhs}")],
                    );
                } else {
                    "@tsp_int_compare"
                };
                return self.emit_std_i64(helper, &[format!("i64 {recv}"), format!("i64 {rhs}")]);
            }
            ("String", "equals") => {
                let rhs = self.std_word(args, 1, "0");
                return self.emit_string_compare("==", &recv, &rhs);
            }
            ("String", "compareTo") => {
                let rhs = self.std_word(args, 1, "0");
                let lhs_ptr = self.inttoptr(&recv);
                let rhs_ptr = self.inttoptr(&rhs);
                let cmp = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{cmp} = call i32 @tsp_string_compare_utf16(ptr {lhs_ptr}, ptr {rhs_ptr})"
                ));
                let order = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{order} = add i32 {cmp}, 1"));
                let word = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{word} = zext i32 {order} to i64"));
                return word;
            }
            ("String", "hashCode") => {
                let ptr = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_string_hash", &[format!("ptr {ptr}")]);
            }
            ("String", "get") => {
                let index = self.std_word(args, 1, "0");
                return self.emit_index(args[0], &recv, &index);
            }
            ("String", "iterator") => {
                let class = self
                    .module
                    .classes
                    .iter()
                    .find(|class| class.name == "$StringIterator")
                    .expect("the String iterator class is registered before lowering");
                let class_id = class.class_id;
                let vtable = user_vtable_symbol(&class.name);
                let text = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_iterator_new",
                    &[
                        format!("ptr {text}"),
                        format!("i64 {class_id}"),
                        format!("ptr {vtable}"),
                    ],
                );
            }
            ("StringIterator", "next") => {
                return self.emit_std_i64("@tsp_string_iterator_next", &[format!("i64 {recv}")]);
            }
            ("StringIterator", "dispose") => {
                return self.emit_std_i64("@tsp_string_iterator_dispose", &[format!("i64 {recv}")]);
            }
            ("String", "length") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_strlen", &[format!("ptr {p}")]);
            }
            ("String", "charAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_char_at2",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "charCodeAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_char_code_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "codePointAt") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_string_code_point_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "at") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_at",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("String", "indexOf") | ("String", "lastIndexOf") => {
                let sub = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&sub);
                let p = self.inttoptr(&recv);
                let fname = if method == "indexOf" {
                    "@tsp_string_index_of"
                } else {
                    "@tsp_string_last_index_of"
                };
                let from = if args.len() >= 3 {
                    self.std_word(args, 2, "-1")
                } else if method == "lastIndexOf" {
                    "-1".to_owned()
                } else {
                    "0".to_owned()
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("i64 {from}"),
                    ],
                );
            }
            ("String", "includes") => {
                let sub = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&sub);
                let p = self.inttoptr(&recv);
                let from = self.std_word(args, 2, "0");
                return self.emit_std_i64(
                    "@tsp_string_includes",
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("i64 {from}"),
                    ],
                );
            }
            ("String", "startsWith") | ("String", "endsWith") => {
                let needle = self.std_word(args, 1, "0");
                let np = self.inttoptr(&needle);
                let p = self.inttoptr(&recv);
                let fname = if method == "startsWith" {
                    "@tsp_string_starts_with"
                } else {
                    "@tsp_string_ends_with"
                };
                let def = if method == "startsWith" {
                    "0"
                } else {
                    "9223372036854775807"
                };
                let pos = self.std_word(args, 2, def);
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("ptr {np}"),
                        format!("i64 {pos}"),
                    ],
                );
            }
            ("String", "slice") | ("String", "substring") => {
                let start = self.std_word(args, 1, "0");
                let end = self.std_word(args, 2, "9223372036854775807");
                let p = self.inttoptr(&recv);
                let fname = if method == "slice" {
                    "@tsp_string_slice"
                } else {
                    "@tsp_string_substring"
                };
                return self.emit_std_ptr(
                    fname,
                    &[
                        format!("ptr {p}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
            }
            ("String", "toLowerCase") | ("String", "toUpperCase") => {
                let p = self.inttoptr(&recv);
                let upper = if method == "toUpperCase" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_case",
                    &[format!("ptr {p}"), format!("i64 {upper}")],
                );
            }
            ("String", "isWellFormed") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_string_is_well_formed", &[format!("ptr {p}")]);
            }
            ("String", "toWellFormed") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_string_to_well_formed", &[format!("ptr {p}")]);
            }
            ("String", "normalize") => {
                let p = self.inttoptr(&recv);
                let form = match args.get(1).copied() {
                    Some(arg)
                        if !matches!(
                            self.expression_value_kind(arg),
                            MirValueKind::Undefined | MirValueKind::Null
                        ) =>
                    {
                        let word = self.emit_expression(arg);
                        self.inttoptr(&word)
                    }
                    _ => "null".to_owned(),
                };
                return self.emit_std_ptr(
                    "@tsp_string_normalize",
                    &[format!("ptr {p}"), format!("ptr {form}")],
                );
            }
            ("String", "trim") | ("String", "trimStart") | ("String", "trimEnd") => {
                let p = self.inttoptr(&recv);
                let mode = match method {
                    "trimStart" => "1",
                    "trimEnd" => "2",
                    _ => "0",
                };
                return self.emit_std_ptr(
                    "@tsp_string_trim",
                    &[format!("ptr {p}"), format!("i64 {mode}")],
                );
            }
            ("String", "repeat") => {
                let count = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_repeat",
                    &[format!("ptr {p}"), format!("i64 {count}")],
                );
            }
            ("String", "padStart") | ("String", "padEnd") => {
                let target = self.std_word(args, 1, "0");
                let pad = if let Some(id) = args.get(2) {
                    let w = self.emit_expression(*id);
                    let k = self.expression_value_kind(*id);
                    let s = if k == MirValueKind::String {
                        w
                    } else {
                        self.emit_to_string(&w, k)
                    };
                    let pp = self.inttoptr(&s);
                    format!("ptr {pp}")
                } else {
                    "ptr null".to_owned()
                };
                let p = self.inttoptr(&recv);
                let at_start = if method == "padStart" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_pad",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {target}"),
                        pad,
                        format!("i64 {at_start}"),
                    ],
                );
            }
            ("String", "split") => {
                let sep = if let Some(id) = args.get(1) {
                    let w = self.emit_expression(*id);
                    if self.expression_value_kind(*id) == MirValueKind::Undefined {
                        "ptr null".to_owned()
                    } else {
                        let pp = self.inttoptr(&w);
                        format!("ptr {pp}")
                    }
                } else {
                    "ptr null".to_owned()
                };
                let limit = self.std_word(args, 2, "-1");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_string_split",
                    &[format!("ptr {p}"), sep, format!("i64 {limit}")],
                );
            }
            ("String", "replace") | ("String", "replaceAll") => {
                let search = self.std_word(args, 1, "0");
                let repl = self.std_word(args, 2, "0");
                let sp = self.inttoptr(&search);
                let rp = self.inttoptr(&repl);
                let p = self.inttoptr(&recv);
                let all = if method == "replaceAll" { "1" } else { "0" };
                return self.emit_std_ptr(
                    "@tsp_string_replace",
                    &[
                        format!("ptr {p}"),
                        format!("ptr {sp}"),
                        format!("ptr {rp}"),
                        format!("i64 {all}"),
                    ],
                );
            }
            ("String", "concat") => {
                let mut acc = recv;
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let s = if k == MirValueKind::String {
                        w
                    } else {
                        self.emit_value_to_string(&w, k)
                    };
                    acc = self.emit_string_concat(&acc, &s);
                }
                return acc;
            }
            ("String", "toString") | ("String", "valueOf") => return recv,
            ("Array", "push") => {
                let mut arr_ptr = self.inttoptr(&recv);
                for &arg in args.iter().skip(1) {
                    let v = self.emit_expression(arg);
                    let grown = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown} = call ptr @tsp_array_push(ptr {arr_ptr}, i64 {v})"
                    ));
                    arr_ptr = grown;
                }
                let arr_word = self.ptrtoint(&arr_ptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &arr_word);
                }
                let len = self.load_i64(&arr_ptr);
                return len;
            }
            ("Array", "pop") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_array_pop", &[format!("ptr {p}")]);
            }
            ("Array", "shift") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_array_shift", &[format!("ptr {p}")]);
            }
            ("Array", "unshift") => {
                let mut arr_ptr = self.inttoptr(&recv);
                for &arg in args.iter().skip(1) {
                    let v = self.emit_expression(arg);
                    let grown = self.fn_ctx.fresh_reg();
                    self.fn_ctx.push_inst(&format!(
                        "{grown} = call ptr @tsp_array_unshift(ptr {arr_ptr}, i64 {v})"
                    ));
                    arr_ptr = grown;
                }
                let arr_word = self.ptrtoint(&arr_ptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &arr_word);
                }
                let len = self.load_i64(&arr_ptr);
                return len;
            }
            ("Array", "at") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self
                    .emit_std_i64("@tsp_array_at", &[format!("ptr {p}"), format!("i64 {idx}")]);
            }
            ("Array", "get") => {
                let idx = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_array_index",
                    &[format!("ptr {p}"), format!("i64 {idx}")],
                );
            }
            ("Array", "set") => {
                let idx = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let p = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_array_set",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {idx}"),
                        format!("i64 {val}"),
                    ],
                );
                return "0".to_owned();
            }
            ("Array", "firstIndexOf") | ("Array", "lastIndexOf") | ("Array", "includes") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let p = self.inttoptr(&recv);
                let from = if args.len() >= 3 {
                    self.std_word(args, 2, "0")
                } else if method == "lastIndexOf" {
                    "-1".to_owned()
                } else {
                    "0".to_owned()
                };
                if method == "includes" {
                    return self.emit_std_i64(
                        "@tsp_array_includes",
                        &[
                            format!("ptr {p}"),
                            format!("i64 {val}"),
                            format!("i64 {from}"),
                            format!("i64 {kind}"),
                        ],
                    );
                }
                let last = if method == "lastIndexOf" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find_index",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {val}"),
                        format!("i64 {from}"),
                        format!("i64 {last}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Array", "findLast") | ("Array", "findLastIndex") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let want = if method == "findLastIndex" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find_last",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {want}"),
                    ],
                );
            }
            ("Array", "slice") => {
                let start = self.std_word(args, 1, "0");
                let end = self.std_word(args, 2, "9223372036854775807");
                return self.emit_std_array_slice(&recv, &start, &end);
            }
            ("Array", "clone") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")]);
            }
            ("Array", "concat") => {
                let p = self.inttoptr(&recv);
                let mut acc = self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")]);
                for &arg in args.iter().skip(1) {
                    let w = self.emit_expression(arg);
                    let k = self.expression_value_kind(arg);
                    let accp = self.inttoptr(&acc);
                    if k == MirValueKind::Array {
                        let ap = self.inttoptr(&w);
                        let merged = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{merged} = call ptr @tsp_array_append_all(ptr {accp}, ptr {ap})"
                        ));
                        acc = self.ptrtoint(&merged);
                    } else {
                        let merged = self.fn_ctx.fresh_reg();
                        self.fn_ctx.push_inst(&format!(
                            "{merged} = call ptr @tsp_array_push(ptr {accp}, i64 {w})"
                        ));
                        acc = self.ptrtoint(&merged);
                    }
                }
                return acc;
            }
            ("Array", "join") => {
                let sep = if let Some(id) = args.get(1) {
                    let w = self.emit_expression(*id);
                    let pp = self.inttoptr(&w);
                    format!("ptr {pp}")
                } else {
                    "ptr null".to_owned()
                };
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_join", &[format!("ptr {p}"), sep]);
            }
            ("Array", "reverse") | ("Array", "toReversed") => {
                if method == "toReversed" {
                    let p = self.inttoptr(&recv);
                    let copy = self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")]);
                    let cp = self.inttoptr(&copy);
                    let rev = self.emit_std_ptr("@tsp_array_reverse", &[format!("ptr {cp}")]);
                    return rev;
                }
                let p = self.inttoptr(&recv);
                let res = self.emit_std_ptr("@tsp_array_reverse", &[format!("ptr {p}")]);
                return self.store_array_receiver(args[0], &res);
            }
            ("Array", "fill") => {
                let val = self.std_word(args, 1, "0");
                let start = self.std_word(args, 2, "0");
                let end = self.std_word(args, 3, "9223372036854775807");
                let p = self.inttoptr(&recv);
                let res = self.emit_std_ptr(
                    "@tsp_array_fill",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {val}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
                return self.store_array_receiver(args[0], &res);
            }
            ("Array", "copyWithin") => {
                let target = self.std_word(args, 1, "0");
                let start = self.std_word(args, 2, "0");
                let end = self.std_word(args, 3, "9223372036854775807");
                let p = self.inttoptr(&recv);
                let res = self.emit_std_ptr(
                    "@tsp_array_copy_within",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {target}"),
                        format!("i64 {start}"),
                        format!("i64 {end}"),
                    ],
                );
                return self.store_array_receiver(args[0], &res);
            }
            ("Array", "with") => {
                let idx = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_with",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {idx}"),
                        format!("i64 {val}"),
                    ],
                );
            }
            ("Array", "toSpliced") => {
                let start = self.std_word(args, 1, "0");
                let skip = if args.len() >= 3 {
                    self.std_word(args, 2, "4611686018427387904")
                } else {
                    "4611686018427387904".to_owned()
                };
                let mut items_ptr = "ptr null".to_owned();
                if args.len() > 3 {
                    let items_word = self.emit_array_literal(&args[3..]);
                    let ip = self.inttoptr(&items_word);
                    items_ptr = format!("ptr {ip}");
                }
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_to_spliced",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {start}"),
                        format!("i64 {skip}"),
                        items_ptr,
                    ],
                );
            }
            ("Array", "splice") => {
                let start = self.std_word(args, 1, "0");
                let del = if args.len() >= 3 {
                    self.std_word(args, 2, "4611686018427387904")
                } else {
                    "4611686018427387904".to_owned()
                };
                let mut items_ptr = "ptr null".to_owned();
                if args.len() > 3 {
                    let items_word = self.emit_array_literal(&args[3..]);
                    let ip = self.inttoptr(&items_word);
                    items_ptr = format!("ptr {ip}");
                }
                let p = self.inttoptr(&recv);
                let slot = self.fn_ctx.alloc_slot();
                let newptr = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{newptr} = call ptr @tsp_array_splice(ptr {p}, i64 {start}, i64 {del}, {items_ptr}, ptr {slot})"
                ));
                let newword = self.ptrtoint(&newptr);
                if let mir::MirExpression::Local { name } = self.module.expression(args[0]).clone()
                {
                    self.store_var(&name, &newword);
                }
                return self.load_i64(&slot);
            }
            ("Array", "toString") => {
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_array_to_string", &[format!("ptr {p}")]);
            }
            ("Array", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_array_foreach",
                    &[format!("ptr {p}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Array", "map") | ("Array", "filter") | ("Array", "flatMap") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let fname = match method {
                    "map" => "@tsp_array_map",
                    "filter" => "@tsp_array_filter",
                    _ => "@tsp_array_flat_map",
                };
                return self.emit_std_ptr(fname, &[format!("ptr {p}"), format!("i64 {clos}")]);
            }
            ("Array", "reduce") | ("Array", "reduceRight") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let has_init = if args.len() >= 3 { "1" } else { "0" };
                let init = self.std_word(args, 2, "0");
                let right = if method == "reduceRight" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_reduce",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {init}"),
                        format!("i64 {has_init}"),
                        format!("i64 {right}"),
                    ],
                );
            }
            ("Array", "findFirst") | ("Array", "findFirstIndex") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let want = if method == "findFirstIndex" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_find",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {want}"),
                    ],
                );
            }
            ("Array", "some") | ("Array", "every") => {
                let clos = self.std_word(args, 1, "0");
                let p = self.inttoptr(&recv);
                let we = if method == "every" { "1" } else { "0" };
                return self.emit_std_i64(
                    "@tsp_array_some_every",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {we}"),
                    ],
                );
            }
            ("Array", "flat") => {
                let depth = self.std_word(args, 1, "9223372036854775807");
                let p = self.inttoptr(&recv);
                return self.emit_std_ptr(
                    "@tsp_array_flat",
                    &[format!("ptr {p}"), format!("i64 {depth}")],
                );
            }
            ("Array", "sort") | ("Array", "toSorted") => {
                let has_comparator = args.len() >= 3;
                let clos = if has_comparator {
                    self.std_word(args, 1, "0")
                } else {
                    "0".to_owned()
                };
                let elem_kind = args
                    .last()
                    .and_then(|&id| self.literal_int(id))
                    .unwrap_or(0);
                let arr_word = if method == "toSorted" {
                    let p = self.inttoptr(&recv);
                    self.emit_std_ptr("@tsp_array_copy", &[format!("ptr {p}")])
                } else {
                    recv.clone()
                };
                let p = self.inttoptr(&arr_word);
                let sorted = self.emit_std_ptr(
                    "@tsp_array_sort",
                    &[
                        format!("ptr {p}"),
                        format!("i64 {clos}"),
                        format!("i64 {elem_kind}"),
                    ],
                );
                if method == "sort" {
                    return self.store_array_receiver(args[0], &sorted);
                }
                return sorted;
            }
            ("Int", "toString") => {
                let kind = args
                    .first()
                    .map(|a| self.expression_value_kind(*a))
                    .unwrap_or(MirValueKind::Int);
                if args.len() >= 2 {
                    let radix = self.std_word(args, 1, "10");
                    let v = if kind == MirValueKind::Float {
                        let d = self.bitcast_i64_to_double(&recv);
                        let r = self.fn_ctx.fresh_reg();
                        self.fn_ctx
                            .push_inst(&format!("{r} = fptosi double {d} to i64"));
                        r
                    } else {
                        recv.clone()
                    };
                    return self.emit_std_ptr(
                        "@tsp_int_to_base",
                        &[format!("i64 {v}"), format!("i64 {radix}")],
                    );
                }
                if kind == MirValueKind::Float {
                    let d = self.bitcast_i64_to_double(&recv);
                    return self
                        .emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")]);
                }
                return self.emit_std_ptr("@tsp_int_to_string_heap", &[format!("i64 {recv}")]);
            }
            ("Int", "toInt") => return recv,
            ("Int", "toFloat") => {
                let d = self.sitofp_i64_to_double(&recv);
                return self.bitcast_double_to_i64(&d);
            }
            ("Int", "toInt8")
            | ("Int", "toInt16")
            | ("Int", "toInt32")
            | ("Int", "toUInt8")
            | ("Int", "toUInt16")
            | ("Int", "toUInt32")
            | ("Int", "toUInt64") => {
                let (min, max) = match method {
                    "toInt8" => (-128, 127),
                    "toInt16" => (-32768, 32767),
                    "toInt32" => (-2147483648, 2147483647),
                    "toUInt8" => (0, 255),
                    "toUInt16" => (0, 65535),
                    "toUInt32" => (0, 4294967295),
                    "toUInt64" => (0, i64::MAX),
                    _ => unreachable!(),
                };
                return self.emit_std_i64(
                    "@tsp_int_cast_checked",
                    &[
                        format!("i64 {recv}"),
                        format!("i64 {min}"),
                        format!("i64 {max}"),
                    ],
                );
            }
            ("Float", "isFinite") => {
                return self.emit_std_i64("@tsp_double_is_finite", &[format!("i64 {recv}")]);
            }
            ("Float", "isNaN") => {
                return self.emit_std_i64("@tsp_is_nan", &[format!("i64 {recv}")]);
            }
            ("Float", "isInteger") => {
                return self.emit_std_i64("@tsp_double_is_integer", &[format!("i64 {recv}")]);
            }
            ("Float", "toInt") => {
                return self.emit_std_i64("@tsp_float_to_int_checked", &[format!("i64 {recv}")]);
            }
            ("Float", "toFloat") => return recv,
            ("Float", "toFloat32") => {
                let d = self.bitcast_i64_to_double(&recv);
                let f32_value = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{f32_value} = fptrunc double {d} to float"));
                let rounded = self.fn_ctx.fresh_reg();
                self.fn_ctx
                    .push_inst(&format!("{rounded} = fpext float {f32_value} to double"));
                return self.bitcast_double_to_i64(&rounded);
            }
            ("Float", "toFixed") | ("Float", "toPrecision") | ("Float", "toExponential") => {
                let digits = self.std_word(args, 1, "6");
                let helper = match method {
                    "toFixed" => "@tsp_double_to_fixed",
                    "toPrecision" => "@tsp_double_to_precision",
                    _ => "@tsp_double_to_exponential",
                };
                return self
                    .emit_std_ptr(helper, &[format!("i64 {recv}"), format!("i64 {digits}")]);
            }
            ("Float", "toString") => {
                if args.len() > 1 {
                    let integer =
                        self.emit_std_i64("@tsp_float_to_int_checked", &[format!("i64 {recv}")]);
                    let radix = self.std_word(args, 1, "10");
                    return self.emit_std_ptr(
                        "@tsp_int_to_base",
                        &[format!("i64 {integer}"), format!("i64 {radix}")],
                    );
                }
                let d = self.bitcast_i64_to_double(&recv);
                return self.emit_std_ptr("@tsp_float_to_string_heap", &[format!("double {d}")]);
            }
            ("Boolean", "toString") => {
                let t = self.is_nonzero(&recv);
                let p = self.fn_ctx.fresh_reg();
                self.fn_ctx.push_inst(&format!(
                    "{p} = select i1 {t}, ptr @.tsp_true_str, ptr @.tsp_false_str"
                ));
                return self.ptrtoint(&p);
            }
            ("Boolean", "valueOf") => return recv,
            ("Symbol", "toString") => {
                return self.emit_std_ptr("@tsp_symbol_to_string", &[format!("i64 {recv}")]);
            }
            ("Symbol", "valueOf") => return recv,
            ("Symbol", "description") => {
                return self.emit_std_ptr("@tsp_symbol_desc", &[format!("i64 {recv}")]);
            }
            ("Error", "toString") => {
                return self.emit_std_ptr("@tsp_error_to_string", &[format!("i64 {recv}")]);
            }
            ("Error", "message") => {
                return self.emit_std_ptr("@tsp_error_message", &[format!("i64 {recv}")]);
            }
            ("Error", "name") => {
                return self.emit_std_ptr("@tsp_error_name", &[format!("i64 {recv}")]);
            }
            ("Error", "cause") => {
                return self.emit_std_i64("@tsp_error_cause", &[format!("i64 {recv}")]);
            }
            ("Error", "stack") => {
                return self.emit_std_i64("@tsp_error_stack", &[format!("i64 {recv}")]);
            }
            ("Map", "clone") => {
                let mp = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_map_clone", &[format!("ptr {mp}")]);
            }
            ("Set", "clone") => {
                let sp = self.inttoptr(&recv);
                return self.emit_std_ptr("@tsp_set_clone", &[format!("ptr {sp}")]);
            }
            ("Map", "set") => {
                let key = self.std_word(args, 1, "0");
                let val = self.std_word(args, 2, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_map_set_h",
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "get") | ("Map", "has") | ("Map", "delete") => {
                let key = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let mp = self.inttoptr(&recv);
                let fname = match method {
                    "get" => "@tsp_map_get_h",
                    "has" => "@tsp_map_has_h",
                    _ => "@tsp_map_delete_h",
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {mp}"),
                        format!("i64 {key}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Map", "clear") => {
                let mp = self.inttoptr(&recv);
                self.emit_std_void("@tsp_map_clear", &[format!("ptr {mp}")]);
                return "0".to_owned();
            }
            ("Map", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let mp = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_map_foreach",
                    &[format!("ptr {mp}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Map", "size") => {
                let mp = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_map_size", &[format!("ptr {mp}")]);
            }
            ("Set", "add") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let sp = self.inttoptr(&recv);
                return self.emit_std_i64(
                    "@tsp_set_add_h",
                    &[
                        format!("ptr {sp}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Set", "has") | ("Set", "delete") => {
                let val = self.std_word(args, 1, "0");
                let kind = self.std_kind_code(args, 1);
                let sp = self.inttoptr(&recv);
                let fname = if method == "has" {
                    "@tsp_set_has_h"
                } else {
                    "@tsp_set_delete_h"
                };
                return self.emit_std_i64(
                    fname,
                    &[
                        format!("ptr {sp}"),
                        format!("i64 {val}"),
                        format!("i64 {kind}"),
                    ],
                );
            }
            ("Set", "clear") => {
                let sp = self.inttoptr(&recv);
                self.emit_std_void("@tsp_set_clear", &[format!("ptr {sp}")]);
                return "0".to_owned();
            }
            ("Set", "forEach") => {
                let clos = self.std_word(args, 1, "0");
                let sp = self.inttoptr(&recv);
                self.emit_std_void(
                    "@tsp_set_foreach",
                    &[format!("ptr {sp}"), format!("i64 {clos}")],
                );
                return "0".to_owned();
            }
            ("Set", "size") => {
                let sp = self.inttoptr(&recv);
                return self.emit_std_i64("@tsp_set_size", &[format!("ptr {sp}")]);
            }
            ("Process", "getCurrentProcess") => return "1".to_owned(),
            ("Process", "getArguments") => {
                return self.emit_std_i64("@tsp_process_arguments", &[]);
            }
            ("Process", "getEnvironmentVariable") => {
                let name = self.std_word(args, 1, "0");
                return self.emit_std_i64("@tsp_process_getenv", &[format!("i64 {name}")]);
            }
            ("Process", "getCurrentWorkingDirectory") => {
                return self.emit_std_i64("@tsp_process_cwd", &[]);
            }
            ("Process", "exit") => {
                let code = self.std_word(args, 1, "0");
                self.emit_std_void("@tsp_process_exit", &[format!("i64 {code}")]);
                return "0".to_owned();
            }
            _ => {}
        }
        self.unsupported(format!("标准库调用 `{recv_kind}.{method}`"));
        "0".to_owned()
    }
}
