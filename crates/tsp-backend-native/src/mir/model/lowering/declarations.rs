//! Class, enum, namespace, and overload declaration lowering.

use super::*;

impl MirBuilder {
    pub(in crate::mir::model::lowering) fn lower_class(
        &mut self,
        class_key: &str,
        members: &[ast::ClassMember],
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        let Some(layout) = self.classes.get(class_key).cloned() else {
            return;
        };

        // 1. Collect instance field initializers in declaration order.
        let instance_field_inits: Vec<(usize, &ast::Expression, String)> = members
            .iter()
            .filter_map(|m| {
                let ast::ClassMemberKind::Field(f) = &m.kind else {
                    return None;
                };
                if f.modifiers.is_static {
                    return None;
                }
                let fname = member_name_str(&f.name)?;
                let slot = *layout.fields.get(&fname)?;
                let init = f.initializer.as_ref()?;
                Some((slot, init, fname))
            })
            .collect();

        // 2. Lower constructor (explicit or default).
        let explicit_ctor = members.iter().find_map(|m| match &m.kind {
            ast::ClassMemberKind::Constructor(c) => Some(c),
            _ => None,
        });

        let saved_class = self.current_class.replace(class_key.to_owned());
        let saved_static = self.in_static_context;
        self.in_static_context = false;

        let mut fn_decls = Vec::new();
        {
            let expr_start = self.expressions.len();
            let scope_depth = self.locals.len();
            let saved_fn_using = self.fn_using_depth;
            self.fn_using_depth = self.using_scopes.len();

            let mut param_names = vec!["$this".to_owned()];
            let mut param_optional = vec![false];
            let mut param_defaults: Vec<Option<MirExprId>> = vec![None];
            let mut has_rest = false;
            let mut param_props: Vec<(usize, String, String)> = Vec::new();
            let mut destructurings = Vec::new();

            self.declare_local("$this".to_owned(), LocalKind::Mutable);
            self.update_local_class_name("$this", Some(class_key.to_owned()));

            if let Some(ctor) = explicit_ctor {
                for (idx, param) in ctor.parameters.iter().enumerate() {
                    if param.is_rest && idx + 1 == ctor.parameters.len() {
                        has_rest = true;
                    }
                    let pname = match &param.pattern {
                        ast::BindingPattern::Identifier(id) => id.name.clone(),
                        ast::BindingPattern::Array(arr) => {
                            let synth = format!("$param_{}", self.destructure_counter);
                            self.destructure_counter += 1;
                            destructurings.push((synth.clone(), arr.clone()));
                            synth
                        }
                    };
                    let default = param
                        .default_value
                        .as_ref()
                        .map(|d| self.lower_expression(d));
                    param_optional.push(param.optional || default.is_some());
                    param_defaults.push(default);
                    param_names.push(pname.clone());
                    self.declare_local(pname.clone(), LocalKind::Mutable);
                    if let Some(ty) = &param.type_node {
                        let kind = value_kind_from_type_node(ty);
                        self.update_local_value_kind(&pname, kind);
                        let cls = self.resolve_type_node_class_name(ty, None);
                        self.update_local_class_name(&pname, cls);
                        if let Some(sk) = self.readonly_collection_kind(ty) {
                            self.stdlib_var_kinds.insert(pname.clone(), sk);
                        }
                    }
                    if !param.modifiers.is_empty() {
                        if let Some(&slot) = layout.fields.get(&pname) {
                            param_props.push((slot, pname.clone(), pname));
                        }
                    }
                }
            }

            let mut ctor_body = Vec::new();
            for (pname, arr_pat) in &destructurings {
                let init = self.expression_id(MirExpression::Local {
                    name: pname.clone(),
                });
                self.lower_array_destructuring(arr_pat, init, true, &mut ctor_body);
            }

            let emit_field_and_prop_inits = |builder: &mut Self, target: &mut Vec<MirStatement>| {
                for &(slot, init_expr, ref fname) in &instance_field_inits {
                    let this_ref = builder.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    let val = builder.lower_expression(init_expr);
                    let val_kind = builder.infer_expr_value_kind(val);
                    if val_kind != MirValueKind::Unknown {
                        if let Some(cls) = builder.classes.get_mut(class_key) {
                            cls.field_kinds.entry(fname.clone()).or_insert(val_kind);
                        }
                    }
                    let store = builder.expression_id(MirExpression::HeapStore {
                        object: this_ref,
                        offset: 2 + slot,
                        value: val,
                    });
                    target.push(MirStatement::Expression { expression: store });
                }
                for &(slot, ref pname, ref fname) in &param_props {
                    let this_ref = builder.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    let val = builder.expression_id(MirExpression::Local {
                        name: pname.clone(),
                    });
                    let val_kind = builder.infer_expr_value_kind(val);
                    if val_kind != MirValueKind::Unknown {
                        if let Some(cls) = builder.classes.get_mut(class_key) {
                            cls.field_kinds.entry(fname.clone()).or_insert(val_kind);
                        }
                    }
                    let store = builder.expression_id(MirExpression::HeapStore {
                        object: this_ref,
                        offset: 2 + slot,
                        value: val,
                    });
                    target.push(MirStatement::Expression { expression: store });
                }
            };

            let saved_in_generator = self.in_generator;
            self.in_generator = false;
            if let Some(ctor) = explicit_ctor {
                let super_pos = ctor.body.statements.iter().position(is_super_call_stmt);
                if let Some(pos) = super_pos {
                    ctor_body.extend(self.lower_statements(&ctor.body.statements[..=pos]));
                    emit_field_and_prop_inits(self, &mut ctor_body);
                    ctor_body.extend(self.lower_statements(&ctor.body.statements[pos + 1..]));
                } else {
                    if let Some(parent_name) = &layout.parent_name {
                        if let Some(parent_layout) = self.classes.get(parent_name).cloned() {
                            let callee = self.expression_id(MirExpression::Local {
                                name: parent_layout.ctor_fn,
                            });
                            let this_ref = self.expression_id(MirExpression::Local {
                                name: "$this".to_owned(),
                            });
                            let call = self.expression_id(MirExpression::Call {
                                callee,
                                args: vec![this_ref],
                            });
                            ctor_body.push(MirStatement::Expression { expression: call });
                        }
                    }
                    emit_field_and_prop_inits(self, &mut ctor_body);
                    ctor_body.extend(self.lower_statements(&ctor.body.statements));
                }
            } else {
                if let Some(parent_name) = &layout.parent_name {
                    if let Some(parent_layout) = self.classes.get(parent_name).cloned() {
                        let callee = self.expression_id(MirExpression::Local {
                            name: parent_layout.ctor_fn,
                        });
                        let this_ref = self.expression_id(MirExpression::Local {
                            name: "$this".to_owned(),
                        });
                        let call = self.expression_id(MirExpression::Call {
                            callee,
                            args: vec![this_ref],
                        });
                        ctor_body.push(MirStatement::Expression { expression: call });
                    }
                }
                emit_field_and_prop_inits(self, &mut ctor_body);
            }
            self.in_generator = saved_in_generator;

            let param_set: BTreeSet<String> = self.locals[scope_depth..]
                .iter()
                .map(|s| s.name.clone())
                .collect();
            let boxed_locals = explicit_ctor
                .map(|c| crate::capture::captured_in_statements(&c.body.statements, &param_set))
                .unwrap_or_default();

            self.lower_function_body(
                &layout.ctor_fn,
                param_names,
                &param_optional,
                param_defaults,
                has_rest,
                false,
                Vec::new(),
                Vec::new(),
                boxed_locals,
                ctor_body,
                span,
                expr_start,
                &mut fn_decls,
            );
            self.fn_using_depth = saved_fn_using;
            self.locals.truncate(scope_depth);
        }

        // 3. Lower instance & static methods, getters, setters, static field initializers, and static blocks.
        for member in members {
            match &member.kind {
                ast::ClassMemberKind::Method(method) => {
                    if method.modifiers.is_abstract {
                        continue;
                    }
                    let Some(mname) = member_name_str(&method.name) else {
                        continue;
                    };
                    let is_static = method.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static${mname}")
                    } else {
                        format!("{class_key}${mname}")
                    };
                    self.in_static_context = is_static;
                    if method.is_generator {
                        self.lower_generator_class_method(
                            &fn_name,
                            class_key,
                            is_static,
                            method.is_async,
                            &method.parameters,
                            &method.body.statements,
                            &method.span,
                            &mut fn_decls,
                        );
                    } else {
                        self.lower_class_method_like(
                            &fn_name,
                            class_key,
                            is_static,
                            method.is_async,
                            &method.parameters,
                            method.return_type.as_ref(),
                            &method.body.statements,
                            &method.span,
                            &mut fn_decls,
                        );
                    }
                    if !is_static {
                        let inferred_ret = self
                            .function_return_kinds
                            .get(&fn_name)
                            .copied()
                            .unwrap_or(MirValueKind::Unknown);
                        let inferred_cls = self.function_return_classes.get(&fn_name).cloned();
                        if let Some(cls) = self.classes.get_mut(class_key) {
                            if let Some(entry) = cls.methods.get_mut(&mname) {
                                if entry.2 == MirValueKind::Unknown
                                    && inferred_ret != MirValueKind::Unknown
                                {
                                    entry.2 = inferred_ret;
                                }
                                if entry.3.is_none() && inferred_cls.is_some() {
                                    entry.3 = inferred_cls;
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Getter(getter) => {
                    let Some(body) = &getter.body else { continue };
                    let Some(gname) = member_name_str(&getter.name) else {
                        continue;
                    };
                    let is_static = getter.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static$get${gname}")
                    } else {
                        format!("{class_key}$get${gname}")
                    };
                    self.in_static_context = is_static;
                    self.lower_class_method_like(
                        &fn_name,
                        class_key,
                        is_static,
                        getter.is_async,
                        &getter.parameters,
                        getter.return_type.as_ref(),
                        &body.statements,
                        &getter.span,
                        &mut fn_decls,
                    );
                    if !is_static {
                        let inferred_ret = self
                            .function_return_kinds
                            .get(&fn_name)
                            .copied()
                            .unwrap_or(MirValueKind::Unknown);
                        if let Some(cls) = self.classes.get_mut(class_key) {
                            if let Some(entry) = cls.getters.get_mut(&gname) {
                                if entry.1 == MirValueKind::Unknown
                                    && inferred_ret != MirValueKind::Unknown
                                {
                                    entry.1 = inferred_ret;
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Setter(setter) => {
                    let Some(body) = &setter.body else { continue };
                    let Some(sname) = member_name_str(&setter.name) else {
                        continue;
                    };
                    let is_static = setter.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static$set${sname}")
                    } else {
                        format!("{class_key}$set${sname}")
                    };
                    self.in_static_context = is_static;
                    self.lower_class_method_like(
                        &fn_name,
                        class_key,
                        is_static,
                        setter.is_async,
                        &setter.parameters,
                        None,
                        &body.statements,
                        &setter.span,
                        &mut fn_decls,
                    );
                }
                ast::ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    let Some(fname) = member_name_str(&field.name) else {
                        continue;
                    };
                    if let Some(init) = &field.initializer {
                        let global_name = format!("{class_key}$static${fname}");
                        self.in_static_context = true;
                        let val = self.lower_expression(init);
                        let kind = self.infer_expr_value_kind(val);
                        if kind != MirValueKind::Unknown {
                            self.local_value_kinds.insert(global_name.clone(), kind);
                        }
                        out.push(MirStatement::Let {
                            name: global_name,
                            initializer: Some(val),
                            mutable: true,
                        });
                    }
                }
                ast::ClassMemberKind::StaticBlock(block) => {
                    self.in_static_context = true;
                    let stmts = self.lower_statements(&block.body.statements);
                    out.extend(stmts);
                }
                _ => {}
            }
        }

        self.in_static_context = saved_static;
        self.current_class = saved_class;
        self.module.statements.extend(fn_decls);
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mir::model::lowering) fn lower_class_method_like(
        &mut self,
        fn_name: &str,
        class_key: &str,
        is_static: bool,
        is_async: bool,
        parameters: &[ast::Parameter],
        return_type: Option<&ast::TypeNode>,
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
                if let Some(sk) = self.readonly_collection_kind(ty) {
                    self.stdlib_var_kinds.insert(pname.clone(), sk);
                }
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
        let param_set: BTreeSet<String> = self.locals[scope_depth..]
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let boxed_locals = crate::capture::captured_in_statements(body_stmts, &param_set);
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(body_stmts));
        self.in_generator = saved_in_generator;

        let ret_kind = {
            let inferred = self.infer_statements_return_kind(&body);
            if inferred != MirValueKind::Unknown {
                inferred
            } else {
                let target_ty = if is_async {
                    return_type.and_then(promise_inner_type_node)
                } else {
                    return_type
                };
                target_ty
                    .map(value_kind_from_type_node)
                    .unwrap_or(MirValueKind::Unknown)
            }
        };
        if ret_kind != MirValueKind::Unknown {
            if is_async {
                self.async_return_kinds.insert(fn_name.to_owned(), ret_kind);
            } else {
                self.function_return_kinds
                    .insert(fn_name.to_owned(), ret_kind);
            }
        }
        let target_cls_ty = if is_async {
            return_type.and_then(promise_inner_type_node)
        } else {
            return_type
        };
        if let Some(sk) = target_cls_ty.and_then(|ty| self.readonly_collection_kind(ty)) {
            self.function_return_stdkinds.insert(fn_name.to_owned(), sk);
        }
        if let Some(cls) = target_cls_ty.and_then(|ty| self.resolve_type_node_class_name(ty, None))
        {
            if is_async {
                self.async_return_classes.insert(fn_name.to_owned(), cls);
            } else {
                self.function_return_classes.insert(fn_name.to_owned(), cls);
            }
        } else if let Some(cls) = self.infer_statements_return_class(&body) {
            if is_async {
                self.async_return_classes.insert(fn_name.to_owned(), cls);
            } else {
                self.function_return_classes.insert(fn_name.to_owned(), cls);
            }
        }
        self.lower_function_body(
            fn_name,
            names,
            &optional,
            defaults,
            lowered.has_rest,
            is_async,
            Vec::new(),
            Vec::new(),
            boxed_locals,
            body,
            span,
            expr_start,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    pub(in crate::mir::model::lowering) fn emit_using_disposals_from(
        &mut self,
        from_depth: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let scopes: Vec<Vec<(String, Option<String>, bool)>> =
            self.using_scopes[from_depth..].to_vec();
        for scope in scopes.into_iter().rev() {
            self.emit_using_disposals_entries(&scope, out);
        }
    }

    pub(in crate::mir::model::lowering) fn emit_using_disposals_entries(
        &mut self,
        entries: &[(String, Option<String>, bool)],
        out: &mut Vec<MirStatement>,
    ) {
        for (name, class_name, is_await) in entries.iter().rev() {
            let obj = self.expression_id(MirExpression::Local { name: name.clone() });
            let is_dispose_intrinsic = self.abort_controller_aliases.contains(name)
                || matches!(class_name.as_deref(), Some("$AbortController" | "$Timer"));
            if is_dispose_intrinsic {
                let expr = self.expression_id(MirExpression::Dispose { value: obj });
                out.push(MirStatement::Expression { expression: expr });
                continue;
            }
            let slot_opt = class_name
                .as_deref()
                .and_then(|cls| self.classes.get(cls))
                .and_then(|layout| layout.methods.get("dispose"))
                .map(|&(slot, _, _, _)| slot)
                .or_else(|| {
                    let mut candidates: Vec<usize> = self
                        .classes
                        .values()
                        .filter_map(|c| c.methods.get("dispose").map(|&(s, _, _, _)| s))
                        .collect();
                    candidates.dedup();
                    (candidates.len() == 1).then_some(candidates[0])
                });
            if let Some(vslot) = slot_opt {
                let call = self.expression_id(MirExpression::VirtualCall {
                    object: obj,
                    vtable_slot: vslot,
                    args: Vec::new(),
                });
                let expr = if *is_await {
                    self.expression_id(MirExpression::Await { operand: call })
                } else {
                    call
                };
                out.push(MirStatement::Expression { expression: expr });
            }
        }
    }

    pub(in crate::mir::model::lowering) fn lower_using_statement(
        &mut self,
        using_stmt: &ast::UsingStatement,
        out: &mut Vec<MirStatement>,
    ) {
        for decl in &using_stmt.declarations {
            let init = self.lower_expression(&decl.initializer);
            let cls = self.expr_class_name(init).or_else(|| {
                decl.type_node
                    .as_ref()
                    .and_then(|ty| self.resolve_type_node_class_name(ty, None))
            });
            out.push(MirStatement::Let {
                name: decl.name.name.clone(),
                initializer: Some(init),
                mutable: false,
            });
            self.declare_local_from_expression(decl.name.name.clone(), init, LocalKind::Mutable);
            if cls.is_some() {
                self.update_local_class_name(&decl.name.name, cls.clone());
            }
            if let Some(scope) = self.using_scopes.last_mut() {
                scope.push((decl.name.name.clone(), cls, using_stmt.is_await));
            }
        }
    }

    pub(in crate::mir::model::lowering) fn register_enum(
        &mut self,
        decl: &ast::EnumDeclaration,
        prefix: Option<&str>,
    ) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let is_tagged = decl.members.iter().any(|m| m.fields.is_some());
        if is_tagged {
            let mut variants = BTreeMap::new();
            let mut payloads = BTreeMap::new();
            for (tag, member) in decl.members.iter().enumerate() {
                let arity = member.fields.as_ref().map_or(0, Vec::len);
                variants.insert(member.name.name.clone(), (tag as i64, arity));
                if let Some(fields) = &member.fields {
                    let kinds = fields
                        .iter()
                        .map(|field| payload_kind_from_type_node(&field.type_node))
                        .collect();
                    payloads.insert(member.name.name.clone(), kinds);
                }
            }
            self.tagged_enums.insert(key.clone(), variants);
            self.tagged_enum_payloads.insert(key.clone(), payloads);
        } else {
            let mut values = BTreeMap::new();
            let mut next_int: i64 = 0;
            for member in &decl.members {
                let lit = match &member.initializer {
                    Some(expr) => match eval_const_enum_expr(expr) {
                        Some(MirLiteral::Int(n)) => {
                            next_int = n.saturating_add(1);
                            MirLiteral::Int(n)
                        }
                        Some(other) => other,
                        None => {
                            let v = next_int;
                            next_int = next_int.saturating_add(1);
                            MirLiteral::Int(v)
                        }
                    },
                    None => {
                        let v = next_int;
                        next_int = next_int.saturating_add(1);
                        MirLiteral::Int(v)
                    }
                };
                values.insert(member.name.name.clone(), lit);
            }
            self.const_enums.insert(key, values);
        }
    }

    /// Registers the `std/encoding` `JsonValue` tagged enum under `name`.
    ///
    /// The standard-library module is declaration-only and never lowered as a
    /// source module, so its enum shape and payload kinds are installed here.
    pub(in crate::mir::model::lowering) fn register_json_value_enum(&mut self, name: &str) {
        let variants = BTreeMap::from([
            ("Null".to_owned(), (0i64, 0usize)),
            ("Boolean".to_owned(), (1i64, 1usize)),
            ("Number".to_owned(), (2i64, 1usize)),
            ("String".to_owned(), (3i64, 1usize)),
            ("Array".to_owned(), (4i64, 1usize)),
            ("Object".to_owned(), (5i64, 1usize)),
        ]);
        let payloads = BTreeMap::from([
            ("Boolean".to_owned(), vec![(MirValueKind::Boolean, None)]),
            ("Number".to_owned(), vec![(MirValueKind::Float, None)]),
            ("String".to_owned(), vec![(MirValueKind::String, None)]),
            ("Array".to_owned(), vec![(MirValueKind::Array, None)]),
            (
                "Object".to_owned(),
                vec![(MirValueKind::Unknown, Some(StdKind::Map))],
            ),
        ]);
        self.tagged_enums.insert(name.to_owned(), variants);
        self.tagged_enum_payloads.insert(name.to_owned(), payloads);
    }

    pub(in crate::mir::model::lowering) fn lower_namespace(
        &mut self,
        ns: &ast::NamespaceDeclaration,
        out: &mut Vec<MirStatement>,
    ) {
        let mut full_prefix = self.namespace_prefix.clone();
        for segment in &ns.name.segments {
            full_prefix = Some(match full_prefix {
                Some(p) => format!("{p}${}", segment.name),
                None => segment.name.clone(),
            });
        }
        let saved_prefix = self
            .namespace_prefix
            .replace(full_prefix.unwrap_or_default());
        let lowered = self.lower_statements(&ns.body);
        self.namespace_prefix = saved_prefix;
        out.extend(lowered);
    }

    pub(in crate::mir::model::lowering) fn qual_name(&self, name: &str) -> String {
        match &self.namespace_prefix {
            Some(p) => format!("{p}${name}"),
            None => name.to_owned(),
        }
    }

    pub(in crate::mir::model::lowering) fn register_overloads(
        &mut self,
        statements: &[ast::Statement],
    ) {
        let mut grouped: BTreeMap<String, Vec<ast::FunctionDeclaration>> = BTreeMap::new();
        for statement in statements {
            let function = match &statement.kind {
                ast::StatementKind::Function(function) => Some(function),
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => match &inner.kind {
                        ast::StatementKind::Function(function) => Some(function),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            if let Some(function) = function {
                grouped
                    .entry(self.qual_name(&function.name.name))
                    .or_default()
                    .push(function.clone());
            }
        }
        for (name, functions) in grouped {
            if functions.len() < 2 {
                continue;
            }
            let mut candidates = Vec::new();
            for (slot, function) in functions.iter().enumerate() {
                let symbol = format!("{name}__tsp_overload_{slot}");
                self.overload_symbols
                    .insert((name.clone(), function.span), symbol);
                candidates.push((
                    function.span,
                    function
                        .parameters
                        .iter()
                        .map(|parameter| {
                            parameter
                                .type_node
                                .as_ref()
                                .map(mir_kind_from_type_node)
                                .unwrap_or(MirValueKind::Unknown)
                        })
                        .collect(),
                ));
            }
            self.overload_candidates.insert(name, candidates);
        }
    }

    pub(in crate::mir::model::lowering) fn function_symbol(
        &self,
        function: &ast::FunctionDeclaration,
    ) -> String {
        let name = self.qual_name(&function.name.name);
        self.overload_symbols
            .get(&(name.clone(), function.span))
            .cloned()
            .unwrap_or(name)
    }

    pub(in crate::mir::model::lowering) fn select_overload_symbol(
        &self,
        name: &str,
        args: &[MirExprId],
    ) -> Option<String> {
        let resolved = self
            .resolve_scoped_name(name)
            .unwrap_or_else(|| self.qual_name(name));
        let candidates = self.overload_candidates.get(&resolved)?;
        let mut matches = candidates.iter().filter(|(_, parameters)| {
            parameters.len() == args.len()
                && parameters.iter().zip(args).all(|(expected, actual)| {
                    *expected == MirValueKind::Unknown
                        || *expected == self.infer_expr_value_kind(*actual)
                })
        });
        let (span, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        self.overload_symbols.get(&(resolved, *span)).cloned()
    }

    pub(in crate::mir::model::lowering) fn resolve_scoped_name(
        &self,
        name: &str,
    ) -> Option<String> {
        if self.locals.iter().any(|s| s.name == name) {
            return None;
        }
        if let Some(mut prefix) = self.namespace_prefix.as_deref() {
            loop {
                if let Some(sym) = self.namespaces.get(prefix).and_then(|m| m.get(name)) {
                    return Some(sym.clone());
                }
                let cand = format!("{prefix}${name}");
                if self.globals.contains(&cand)
                    || self.function_param_counts.contains_key(&cand)
                    || self.namespaces.contains_key(&cand)
                    || self.const_enums.contains_key(&cand)
                    || self.tagged_enums.contains_key(&cand)
                    || self.classes.contains_key(&cand)
                {
                    return Some(cand);
                }
                match prefix.rsplit_once('$') {
                    Some((parent, _)) if !parent.is_empty() => prefix = parent,
                    _ => break,
                }
            }
        }
        if let Some(aliased) = self.import_aliases.get(name) {
            return Some(aliased.clone());
        }
        None
    }

    pub(in crate::mir::model::lowering) fn resolve_qualified_name(
        &self,
        expr: &ast::Expression,
    ) -> Option<String> {
        match &expr.kind {
            ast::ExpressionKind::This if self.in_static_context => self.current_class.clone(),
            ast::ExpressionKind::Identifier(id) => {
                if let Some(alias) = self.local_class_ctor_alias(&id.name) {
                    return Some(alias);
                }
                if let Some(resolved) = self.resolve_scoped_name(&id.name) {
                    if self.namespaces.contains_key(&resolved)
                        || self.const_enums.contains_key(&resolved)
                        || self.tagged_enums.contains_key(&resolved)
                        || self.classes.contains_key(&resolved)
                        || self.globals.contains(&resolved)
                    {
                        return Some(resolved);
                    }
                }
                if self.namespaces.contains_key(&id.name)
                    || self.const_enums.contains_key(&id.name)
                    || self.tagged_enums.contains_key(&id.name)
                    || self.classes.contains_key(&id.name)
                {
                    return Some(id.name.clone());
                }
                None
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                if let ast::ExpressionKind::Identifier(id) = &object.kind {
                    if self.stdlib_namespaces.get(&id.name).map(String::as_str)
                        == Some("std/encoding")
                        && property.name == "JsonValue"
                    {
                        return Some("JsonValue".to_owned());
                    }
                }
                let parent = self.resolve_qualified_name(object)?;
                if let Some(cls) = self.classes.get(&parent) {
                    if let Some(global_sym) = cls.static_fields.get(&property.name) {
                        return Some(global_sym.clone());
                    }
                }
                self.namespaces
                    .get(&parent)
                    .and_then(|members| members.get(&property.name))
                    .cloned()
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn resolve_entity_name(
        &self,
        entity: &ast::EntityName,
    ) -> String {
        let mut segments = entity.segments.iter();
        let Some(first) = segments.next() else {
            return String::new();
        };
        let mut current = if let Some(resolved) = self.resolve_scoped_name(&first.name) {
            if self.namespaces.contains_key(&resolved)
                || self.const_enums.contains_key(&resolved)
                || self.tagged_enums.contains_key(&resolved)
                || self.classes.contains_key(&resolved)
            {
                resolved
            } else {
                first.name.clone()
            }
        } else {
            first.name.clone()
        };
        for seg in segments {
            if self.stdlib_namespaces.get(&current).map(String::as_str) == Some("std/encoding")
                && seg.name == "JsonValue"
            {
                current = "JsonValue".to_owned();
                continue;
            }
            if let Some(next) = self
                .namespaces
                .get(&current)
                .and_then(|members| members.get(&seg.name))
            {
                current = next.clone();
            } else {
                current = format!("{current}${}", seg.name);
            }
        }
        current
    }
}
