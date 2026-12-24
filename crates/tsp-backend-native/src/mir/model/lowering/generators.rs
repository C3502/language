//! Generator state-machine lowering.

use super::*;

impl MirBuilder {
    pub(in crate::mir::model::lowering) fn lower_generator_function(
        &mut self,
        function: &ast::FunctionDeclaration,
        out: &mut Vec<MirStatement>,
    ) {
        let fn_name = self.function_symbol(function);
        let lowered = self.lower_parameters(&function.parameters);
        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = lowered;
        if names.len() != function.parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();
        self.declare_locals(names.clone());
        for (idx, pname) in names.iter().enumerate() {
            if let Some(ty) = &function.parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut body = Vec::new();
        for (pname, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: pname.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut body);
        }
        let saved_in_generator = self.in_generator;
        self.in_generator = true;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        self.lower_generator_body(
            &fn_name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            body,
            &function.body.span,
            expr_start,
            scope_depth,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mir::model::lowering) fn lower_generator_class_method(
        &mut self,
        fn_name: &str,
        class_key: &str,
        is_static: bool,
        is_async: bool,
        parameters: &[ast::Parameter],
        body_stmts: &[ast::Statement],
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        let lowered = self.lower_parameters(parameters);
        if lowered.names.len() != parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();
        let mut names = Vec::with_capacity(lowered.names.len() + usize::from(!is_static));
        let mut optional = Vec::with_capacity(lowered.optional.len() + usize::from(!is_static));
        let mut defaults: Vec<Option<MirExprId>> =
            Vec::with_capacity(lowered.defaults.len() + usize::from(!is_static));
        if !is_static {
            names.push("$this".to_owned());
            optional.push(false);
            defaults.push(None);
            self.declare_local("$this".to_owned(), LocalKind::Mutable);
            self.update_local_class_name("$this", Some(class_key.to_owned()));
        }
        for (idx, pname) in lowered.names.iter().enumerate() {
            names.push(pname.clone());
            optional.push(lowered.optional[idx]);
            defaults.push(lowered.defaults[idx]);
            self.declare_local(pname.clone(), LocalKind::Mutable);
            if let Some(ty) = &parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if lowered.has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut body = Vec::new();
        for (pname, pattern) in &lowered.destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: pname.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut body);
        }
        let saved_in_generator = self.in_generator;
        self.in_generator = true;
        body.extend(self.lower_statements(body_stmts));
        self.in_generator = saved_in_generator;
        self.lower_generator_body(
            fn_name,
            names,
            &optional,
            defaults,
            lowered.has_rest,
            is_async,
            body,
            span,
            expr_start,
            scope_depth,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mir::model::lowering) fn lower_generator_body(
        &mut self,
        name: &str,
        parameters: Vec<String>,
        optional: &[bool],
        defaults: Vec<Option<MirExprId>>,
        has_rest: bool,
        is_async: bool,
        body: Vec<MirStatement>,
        span: &Span,
        _expr_start: usize,
        scope_depth: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let mut body_with_defaults = Vec::new();
        for (index, default) in defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            let Some(param) = parameters.get(index) else {
                continue;
            };
            body_with_defaults.push(MirStatement::If {
                condition: self.expression_id(MirExpression::Local {
                    name: param.clone(),
                }),
                then_branch: Vec::new(),
                else_branch: Some(vec![MirStatement::Let {
                    name: param.clone(),
                    initializer: Some(*default),
                    mutable: true,
                }]),
            });
        }
        body_with_defaults.extend(body);

        let mut field_names: Vec<String> = vec!["$gen_state".to_owned(), "$gen_ret".to_owned()];
        for param in &parameters {
            if !field_names.contains(param) {
                field_names.push(param.clone());
            }
        }
        for slot in self.locals[scope_depth..].iter() {
            if self.globals.contains(&slot.name) {
                continue;
            }
            if !field_names.contains(&slot.name) {
                field_names.push(slot.name.clone());
            }
        }
        let mut fields: BTreeMap<String, usize> = BTreeMap::new();
        let mut gen_fields: BTreeMap<String, usize> = BTreeMap::new();
        for (slot, fname) in field_names.iter().enumerate() {
            fields.insert(fname.clone(), slot);
            gen_fields.insert(fname.clone(), 2 + slot);
        }

        let gen_class = format!("$Generator${name}");
        let ctor_fn = format!("{gen_class}$ctor");
        let next_fn = format!("{gen_class}$next");
        let iter_fn = format!("{gen_class}$iterator");

        let mut cfg = GenCfg {
            blocks: Vec::new(),
            resume_finally: BTreeMap::new(),
        };
        let entry = cfg.new_block();
        let exit = flatten_gen_block(&body_with_defaults, &mut cfg, entry, None, None, &[], 0);
        if let Some(active) = exit {
            cfg.blocks[active as usize].push(MirStatement::GenReturn { value: None });
        }

        let state_ref = self.expression_id(MirExpression::Local {
            name: "$gen_state".to_owned(),
        });
        let neg_one = self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)));
        let neg_two = self.expression_id(MirExpression::Literal(MirLiteral::Int(-2)));
        let done_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_one,
        });
        let running_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_two,
        });
        let trap_call = self.stdlib_make_call(
            "Generator_trap_reentrant".to_owned(),
            Vec::new(),
            MirValueKind::Unknown,
            None,
        );
        let ret_ref = self.expression_id(MirExpression::Local {
            name: "$gen_ret".to_owned(),
        });
        let mut next_body = vec![
            MirStatement::If {
                condition: done_cond,
                then_branch: vec![MirStatement::GenReturn {
                    value: Some(ret_ref),
                }],
                else_branch: None,
            },
            MirStatement::If {
                condition: running_cond,
                then_branch: vec![MirStatement::Expression {
                    expression: trap_call,
                }],
                else_branch: None,
            },
            MirStatement::Let {
                name: "$gen_dispatch".to_owned(),
                initializer: Some(state_ref),
                mutable: false,
            },
            MirStatement::Assign {
                target: MirTarget::Local {
                    name: "$gen_state".to_owned(),
                },
                value: neg_two,
            },
        ];
        let block_count = cfg.blocks.len();
        for id in 0..block_count {
            let state = self.expression_id(MirExpression::Local {
                name: "$gen_dispatch".to_owned(),
            });
            let lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(id as i64)));
            let cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: state,
                right: lit,
            });
            next_body.push(MirStatement::If {
                condition: cond,
                then_branch: vec![MirStatement::GenGoto(id as u32)],
                else_branch: None,
            });
        }
        next_body.push(MirStatement::GenReturn { value: None });
        for (id, block) in cfg.blocks.iter().enumerate() {
            next_body.push(MirStatement::GenLabel(id as u32));
            next_body.extend(block.clone());
        }

        let class_id = (self.class_order.len() + 1) as i64;
        self.class_order.push(gen_class.clone());
        let mut methods = BTreeMap::new();
        methods.insert(
            "next".to_owned(),
            (0usize, next_fn.clone(), MirValueKind::Unknown, None),
        );
        methods.insert(
            "iterator".to_owned(),
            (
                1usize,
                iter_fn.clone(),
                MirValueKind::Unknown,
                Some(gen_class.clone()),
            ),
        );
        let dispose_fn = format!("{gen_class}$dispose");
        methods.insert(
            "dispose".to_owned(),
            (2usize, dispose_fn.clone(), MirValueKind::Unknown, None),
        );
        self.classes.insert(
            gen_class.clone(),
            ClassLayout {
                class_id,
                name: gen_class.clone(),
                parent_name: None,
                parent_id: 0,
                fields: fields.clone(),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods,
                vtable_methods: vec![next_fn.clone(), iter_fn.clone(), dispose_fn.clone()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: ctor_fn.clone(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
                has_iterator_helpers: true,
            },
        );
        self.generator_field_maps
            .insert(next_fn.clone(), gen_fields.clone());
        if is_async {
            self.async_generator_classes.insert(gen_class.clone());
        }
        self.generator_classes
            .insert(name.to_owned(), gen_class.clone());

        let mut new_args = Vec::with_capacity(parameters.len());
        for param in &parameters {
            let p_ref = self.expression_id(MirExpression::Local {
                name: param.clone(),
            });
            new_args.push(MirCallArg::Value(p_ref));
        }
        let new_obj = self.expression_id_with_meta(
            MirExpression::NewObject {
                class_id,
                class_name: gen_class.clone(),
                field_count: fields.len(),
                ctor_fn: ctor_fn.clone(),
                args: new_args,
                type_descs: Vec::new(),
            },
            MirValueKind::Unknown,
            Some(gen_class.clone()),
        );
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: name.to_owned(),
            parameters: parameters.clone(),
            type_parameters: Vec::new(),
            parameters_optional: optional.to_vec(),
            has_rest,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: vec![MirStatement::Return {
                value: Some(new_obj),
            }],
            span: Some(*span),
        }));
        self.function_return_classes
            .insert(name.to_owned(), gen_class.clone());
        self.function_return_kinds
            .insert(name.to_owned(), MirValueKind::Unknown);
        self.function_param_counts
            .insert(name.to_owned(), parameters.len());
        self.function_has_rest.insert(name.to_owned(), has_rest);
        self.function_param_kinds.insert(
            name.to_owned(),
            vec![MirValueKind::Unknown; parameters.len()],
        );

        let mut ctor_params = vec!["$gen_self".to_owned()];
        ctor_params.extend(parameters.iter().cloned());
        let mut ctor_body = Vec::new();
        for param in &parameters {
            let Some(&offset) = gen_fields.get(param) else {
                continue;
            };
            let self_ref = self.expression_id(MirExpression::Local {
                name: "$gen_self".to_owned(),
            });
            let val = self.expression_id(MirExpression::Local {
                name: param.clone(),
            });
            let store = self.expression_id(MirExpression::HeapStore {
                object: self_ref,
                offset,
                value: val,
            });
            ctor_body.push(MirStatement::Expression { expression: store });
        }
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: ctor_fn,
            parameters: ctor_params,
            type_parameters: Vec::new(),
            parameters_optional: vec![false; parameters.len() + 1],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: ctor_body,
            span: Some(*span),
        }));

        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: next_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: next_body,
            span: Some(*span),
        }));

        let self_ref = self.expression_id(MirExpression::Local {
            name: "$gen_self".to_owned(),
        });
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: iter_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: vec![MirStatement::Return {
                value: Some(self_ref),
            }],
            span: Some(*span),
        }));

        // Per-generator `dispose()`: terminate the state machine and run the
        // active `finally` bodies (innermost first) for the suspended state.
        // A created generator (`$gen_state == 0`) has not entered its body, so
        // no cleanup runs; completed/disposed generators are unaffected.
        let mut dispose_cfg = GenCfg {
            blocks: vec![Vec::new()],
            resume_finally: BTreeMap::new(),
        };
        let gen_self_ref = self.expression_id(MirExpression::Local {
            name: "$gen_self".to_owned(),
        });
        let state_offset = gen_fields.get("$gen_state").copied().unwrap_or(2);
        let neg_one_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)));
        let zero_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let state_ref = self.expression_id(MirExpression::Local {
            name: "$gen_state".to_owned(),
        });
        let neg_two_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(-2)));
        let running_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_two_lit,
        });
        let trap_call = self.stdlib_make_call(
            "Generator_trap_reentrant".to_owned(),
            Vec::new(),
            MirValueKind::Unknown,
            None,
        );
        let mut dispatch: Vec<MirStatement> = vec![MirStatement::If {
            condition: running_cond,
            then_branch: vec![MirStatement::Expression {
                expression: trap_call,
            }],
            else_branch: None,
        }];
        let states: Vec<(u32, Vec<Vec<MirStatement>>)> = cfg
            .resume_finally
            .iter()
            .map(|(&id, fins)| (id, fins.clone()))
            .collect();
        for (state_id, fins) in states {
            let state_lit =
                self.expression_id(MirExpression::Literal(MirLiteral::Int(state_id as i64)));
            let cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: state_ref,
                right: state_lit,
            });
            let cleanup_block = dispose_cfg.new_block();
            dispatch.push(MirStatement::If {
                condition: cond,
                then_branch: vec![MirStatement::GenGoto(cleanup_block)],
                else_branch: None,
            });
            let mut active = Some(cleanup_block);
            for fin in fins.iter().rev() {
                let Some(block) = active else { break };
                active = flatten_gen_block(fin, &mut dispose_cfg, block, None, None, &[], 0);
            }
            if let Some(block) = active {
                let store = self.expression_id(MirExpression::HeapStore {
                    object: gen_self_ref,
                    offset: state_offset,
                    value: neg_one_lit,
                });
                dispose_cfg.blocks[block as usize]
                    .push(MirStatement::Expression { expression: store });
                dispose_cfg.blocks[block as usize].push(MirStatement::Return {
                    value: Some(zero_lit),
                });
            }
        }
        {
            let store = self.expression_id(MirExpression::HeapStore {
                object: gen_self_ref,
                offset: state_offset,
                value: neg_one_lit,
            });
            dispatch.push(MirStatement::Expression { expression: store });
            dispatch.push(MirStatement::Return {
                value: Some(zero_lit),
            });
            dispose_cfg.blocks[0].extend(dispatch);
        }
        let mut dispose_body = Vec::new();
        for (id, block) in dispose_cfg.blocks.iter().enumerate() {
            dispose_body.push(MirStatement::GenLabel(id as u32));
            dispose_body.extend(block.clone());
        }
        self.generator_field_maps
            .insert(dispose_fn.clone(), gen_fields.clone());
        self.function_param_counts.insert(dispose_fn.clone(), 1);
        self.function_has_rest.insert(dispose_fn.clone(), false);
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: dispose_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: dispose_body,
            span: Some(*span),
        }));
    }

    pub(in crate::mir::model::lowering) fn lower_generator_yield(
        &mut self,
        yield_expr: &ast::YieldExpression,
    ) -> Vec<MirStatement> {
        let value = match &yield_expr.argument {
            Some(arg) => self.lower_expression(arg),
            None => self.expression_id(MirExpression::Literal(MirLiteral::Undefined)),
        };
        if !yield_expr.delegate {
            return vec![MirStatement::GenYield { value, resume: 0 }];
        }
        let iterable = value;
        let iterable_class = self.expr_class_name(iterable);
        let mut iterator_expr = None;
        let mut iterator_class = None;
        let mut next_slot = None;
        let mut async_iterator = false;
        if let Some(cls_name) = iterable_class {
            if let Some(layout) = self.classes.get(&cls_name).cloned() {
                if let Some(&(islot, _, ret_kind, ref ret_cls)) = layout.methods.get("iterator") {
                    let ret_cls = ret_cls.clone().or_else(|| {
                        layout
                            .methods
                            .contains_key("next")
                            .then(|| cls_name.clone())
                    });
                    if let Some(icls) = ret_cls {
                        if let Some(ilayout) = self.classes.get(&icls).cloned() {
                            if let Some(&(nslot, _, _, _)) = ilayout.methods.get("next") {
                                let call = self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: iterable,
                                        vtable_slot: islot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    Some(icls.clone()),
                                );
                                iterator_expr = Some(call);
                                async_iterator = self.async_generator_classes.contains(&icls);
                                iterator_class = Some(icls);
                                next_slot = Some(nslot);
                            }
                        }
                    }
                } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                    iterator_expr = Some(iterable);
                    iterator_class = Some(cls_name.clone());
                    async_iterator = self.async_generator_classes.contains(&cls_name);
                    next_slot = Some(nslot);
                }
            }
        }
        let suffix = self.destructure_counter;
        self.destructure_counter += 1;
        if let (Some(next_slot), Some(iterator_expr)) = (next_slot, iterator_expr) {
            let it_temp = format!("$yieldstar_it_{suffix}");
            let done_temp = format!("$yieldstar_done_{suffix}");
            let res_temp = format!("$yieldstar_res_{suffix}");
            let ret_temp = format!("$yieldstar_ret_{suffix}");
            self.declare_local(it_temp.clone(), LocalKind::Mutable);
            if let Some(icls) = iterator_class {
                self.update_local_class_name(&it_temp, Some(icls));
            }
            self.declare_local_with_kind(done_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
            self.declare_local(res_temp.clone(), LocalKind::Mutable);
            self.declare_local(ret_temp.clone(), LocalKind::Mutable);
            let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let zero2 = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let mut out = vec![
                MirStatement::Let {
                    name: it_temp.clone(),
                    initializer: Some(iterator_expr),
                    mutable: true,
                },
                MirStatement::Let {
                    name: done_temp.clone(),
                    initializer: Some(zero),
                    mutable: true,
                },
                MirStatement::Let {
                    name: ret_temp.clone(),
                    initializer: Some(zero2),
                    mutable: true,
                },
            ];
            let done_ref = self.expression_id(MirExpression::Local {
                name: done_temp.clone(),
            });
            let zero_cmp = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let loop_cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: done_ref,
                right: zero_cmp,
            });
            let it_ref = self.expression_id(MirExpression::Local {
                name: it_temp.clone(),
            });
            let next_call = self.expression_id(MirExpression::VirtualCall {
                object: it_ref,
                vtable_slot: next_slot,
                args: Vec::new(),
            });
            let next_expr = if async_iterator {
                self.expression_id(MirExpression::Await { operand: next_call })
            } else {
                next_call
            };
            let res_ref = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let tag_load = self.expression_id(MirExpression::HeapLoad {
                object: res_ref,
                offset: 0,
            });
            let zero_tag = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let is_yield = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: tag_load,
                right: zero_tag,
            });
            let res_ref_val = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let yielded = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_val,
                offset: 1,
            });
            let res_ref_done = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let done_value = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_done,
                offset: 1,
            });
            let ret_assign = MirStatement::Assign {
                target: MirTarget::Local {
                    name: ret_temp.clone(),
                },
                value: done_value,
            };
            let one = self.expression_id(MirExpression::Literal(MirLiteral::Int(1)));
            let done_set = MirStatement::Assign {
                target: MirTarget::Local {
                    name: done_temp.clone(),
                },
                value: one,
            };
            let loop_body = vec![
                MirStatement::Let {
                    name: res_temp,
                    initializer: Some(next_expr),
                    mutable: true,
                },
                MirStatement::If {
                    condition: is_yield,
                    then_branch: vec![MirStatement::GenYield {
                        value: yielded,
                        resume: 0,
                    }],
                    else_branch: Some(vec![ret_assign, done_set]),
                },
            ];
            out.push(MirStatement::While {
                condition: loop_cond,
                body: loop_body,
            });
            let _ = ret_temp;
            return out;
        }
        let arr_temp = format!("$yieldstar_arr_{suffix}");
        let idx_temp = format!("$yieldstar_idx_{suffix}");
        let element_kinds = self.local_array_element_kinds(iterable).cloned();
        self.declare_local_with_kind(arr_temp.clone(), LocalKind::Mutable, MirValueKind::Array);
        self.update_local_array_element_kinds(&arr_temp, element_kinds);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let arr_ref_cond = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref_cond,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let arr_ref_body = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let elem = self.expression_id(MirExpression::Index {
            object: arr_ref_body,
            index: idx_ref_body,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = self.expression_id(MirExpression::Update {
            op: "++".to_owned(),
            prefix: true,
            operand: idx_ref_upd,
        });
        vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::For {
                initializer: Some(Box::new(MirForInitializer::Variable(MirStatement::Let {
                    name: idx_temp,
                    initializer: Some(zero),
                    mutable: true,
                }))),
                condition: Some(cond),
                update: Some(update),
                body: vec![MirStatement::GenYield {
                    value: elem,
                    resume: 0,
                }],
            },
        ]
    }
}
