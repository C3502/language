//! MIR builder state, local value tracking, and diagnostics.

use super::*;

impl MirBuilder {
    pub fn new(options: &LowerOptions) -> Self {
        let mut builder = Self {
            module: MirModule::default(),
            expressions: Vec::new(),
            diagnostics: Vec::new(),
            locals: Vec::new(),
            options: options.clone(),
            expression_value_kinds: Vec::new(),
            expression_class_names: Vec::new(),
            local_value_kinds: BTreeMap::new(),
            function_return_kinds: BTreeMap::new(),
            function_return_classes: BTreeMap::new(),
            function_return_stdkinds: BTreeMap::new(),
            function_param_kinds: BTreeMap::new(),
            function_param_counts: BTreeMap::new(),
            function_has_rest: BTreeMap::new(),
            function_aliases: BTreeMap::new(),
            destructure_counter: 0,
            arrow_counter: 0,
            globals: BTreeSet::new(),
            const_enums: BTreeMap::new(),
            tagged_enums: BTreeMap::new(),
            tagged_enum_payloads: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            namespace_prefix: None,
            match_block_depth: 0,
            top_level_boxed_locals: BTreeSet::new(),
            classes: BTreeMap::new(),
            class_order: Vec::new(),
            current_class: None,
            in_static_context: false,
            using_scopes: Vec::new(),
            loop_using_depths: Vec::new(),
            fn_using_depth: 0,
            promise_aliases: BTreeSet::from(["Promise".to_owned()]),
            async_return_kinds: BTreeMap::new(),
            async_return_classes: BTreeMap::new(),
            global_class_names: BTreeMap::new(),
            interfaces: BTreeMap::new(),
            hashable_interfaces: BTreeSet::new(),
            interface_defaults: BTreeMap::new(),
            generator_classes: BTreeMap::new(),
            async_generator_classes: BTreeSet::from(["$TimerInterval".to_owned()]),
            in_generator: false,
            generator_field_maps: BTreeMap::new(),
            module_exports: BTreeMap::new(),
            import_aliases: BTreeMap::new(),
            current_module_imports: BTreeMap::new(),
            current_compile_time_imports: BTreeSet::new(),
            interface_order: Vec::new(),
            type_descs: Vec::new(),
            function_type_params: BTreeMap::new(),
            function_param_types: BTreeMap::new(),
            current_type_params: Vec::new(),
            timer_aliases: BTreeSet::new(),
            abort_controller_aliases: BTreeSet::new(),
            abort_signal_aliases: BTreeSet::new(),
            stdlib_aliases: BTreeMap::new(),
            stdlib_namespaces: BTreeMap::new(),
            stdlib_var_kinds: BTreeMap::new(),
            stdlib_expr_kinds: BTreeMap::new(),
            overload_symbols: HashMap::new(),
            overload_candidates: BTreeMap::new(),
        };
        builder.const_enums.insert(
            "SettleMode".to_owned(),
            BTreeMap::from([
                ("FailFast".to_owned(), MirLiteral::Int(0)),
                ("AllSettled".to_owned(), MirLiteral::Int(1)),
            ]),
        );
        builder.tagged_enums.insert(
            "IteratorResult".to_owned(),
            BTreeMap::from([
                ("Yield".to_owned(), (0i64, 1usize)),
                ("Done".to_owned(), (1i64, 1usize)),
            ]),
        );
        builder.tagged_enums.insert(
            "Promise$SettledResult".to_owned(),
            BTreeMap::from([
                ("Fulfilled".to_owned(), (0i64, 1usize)),
                ("Rejected".to_owned(), (1i64, 1usize)),
            ]),
        );
        builder
    }

    /// Finalises the module, moving the expression arena into it.
    pub fn finish(&mut self) {
        self.module.expressions = std::mem::take(&mut self.expressions);
        self.module.expression_value_kinds = std::mem::take(&mut self.expression_value_kinds);
        self.module.expression_class_names = std::mem::take(&mut self.expression_class_names);
        self.module.value_kinds = std::mem::take(&mut self.local_value_kinds);
        self.module.function_return_kinds = std::mem::take(&mut self.function_return_kinds);
        self.module.function_return_classes = std::mem::take(&mut self.function_return_classes);
        self.module.function_param_kinds = std::mem::take(&mut self.function_param_kinds);
        self.module.function_param_counts = std::mem::take(&mut self.function_param_counts);
        self.module.function_has_rest = std::mem::take(&mut self.function_has_rest);
        self.module.function_aliases = std::mem::take(&mut self.function_aliases);
        self.module.globals = std::mem::take(&mut self.globals);
        self.module.top_level_boxed_locals = std::mem::take(&mut self.top_level_boxed_locals);
        self.module.classes = self
            .class_order
            .iter()
            .filter_map(|name| self.classes.get(name))
            .map(|layout| MirClassInfo {
                class_id: layout.class_id,
                name: layout.name.clone(),
                parent_id: layout.parent_id,
                field_count: layout.fields.len(),
                vtable_methods: layout.vtable_methods.clone(),
                interfaces: layout.implemented_interfaces.clone(),
                type_params: layout.type_params.clone(),
                has_iterator_helpers: layout.has_iterator_helpers,
                iter_iterator_slot: layout
                    .methods
                    .get("iterator")
                    .map_or(-1, |(slot, _, _, _)| *slot as i64),
                iter_next_slot: layout
                    .methods
                    .get("next")
                    .map_or(-1, |(slot, _, _, _)| *slot as i64),
                iter_dispose_slot: layout
                    .methods
                    .get("dispose")
                    .map_or(-1, |(slot, _, _, _)| *slot as i64),
                hashable_eq_slot: if layout.hashable {
                    layout
                        .methods
                        .get("equals")
                        .map_or(-1, |(slot, _, _, _)| *slot as i64)
                } else {
                    -1
                },
                hashable_hash_slot: if layout.hashable {
                    layout
                        .methods
                        .get("hashCode")
                        .map_or(-1, |(slot, _, _, _)| *slot as i64)
                } else {
                    -1
                },
                comparable_cmp_slot: layout
                    .methods
                    .get("compareTo")
                    .filter(|(_, _, _, ret_cls)| {
                        ret_cls.as_deref().is_none_or(|cls| cls == "Ordering")
                    })
                    .map_or(-1, |(slot, _, _, _)| *slot as i64),
                equatable_eq_slot: layout
                    .methods
                    .get("equals")
                    .map_or(-1, |(slot, _, _, _)| *slot as i64),
                field_layout: layout
                    .fields
                    .iter()
                    .map(|(fname, &slot)| {
                        (
                            fname.clone(),
                            slot,
                            layout
                                .field_kinds
                                .get(fname)
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            layout.field_classes.get(fname).cloned(),
                        )
                    })
                    .collect(),
            })
            .collect();
        let interface_ids: BTreeMap<&str, i64> = self
            .interface_order
            .iter()
            .enumerate()
            .map(|(i, key)| (key.as_str(), i as i64 + 1))
            .collect();
        self.module.interfaces = self
            .interface_order
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let extends = self
                    .interfaces
                    .get(key)
                    .map(|(ext, _)| {
                        ext.iter()
                            .filter_map(|name| interface_ids.get(name.as_str()).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                MirInterfaceInfo {
                    interface_id: i as i64 + 1,
                    name: key.clone(),
                    extends,
                }
            })
            .collect();
        self.module.type_descs = std::mem::take(&mut self.type_descs);
        self.module.function_type_params = std::mem::take(&mut self.function_type_params);
        self.module.generator_field_maps = std::mem::take(&mut self.generator_field_maps);
    }

    pub fn expression_id(&mut self, expression: MirExpression) -> MirExprId {
        if let MirExpression::Local { name } = &expression {
            let kind = self.local_value_kind(name);
            let cls = self.local_class_name(name);
            let stdk = self.stdlib_var_kinds.get(name).copied();
            self.expressions.push(expression);
            self.expression_value_kinds.push(kind);
            self.expression_class_names.push(cls);
            let id = MirExprId(self.expressions.len() - 1);
            if let Some(sk) = stdk {
                self.stdlib_expr_kinds.insert(id.0, sk);
            }
            return id;
        }
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        let kind = self.infer_expr_value_kind(id);
        let cls = self.infer_expr_class_name(id);
        self.expression_value_kinds.push(kind);
        self.expression_class_names.push(cls);
        id
    }

    pub(in crate::mir::model::lowering) fn expression_id_with_meta(
        &mut self,
        expression: MirExpression,
        kind: MirValueKind,
        class_name: Option<String>,
    ) -> MirExprId {
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        self.expression_value_kinds.push(kind);
        self.expression_class_names.push(class_name);
        id
    }

    pub(in crate::mir::model::lowering) fn expr_class_name(&self, id: MirExprId) -> Option<String> {
        self.expression_class_names.get(id.0).cloned().flatten()
    }

    pub(in crate::mir::model::lowering) fn infer_expr_class_name(
        &self,
        id: MirExprId,
    ) -> Option<String> {
        match self.expression(id) {
            MirExpression::NewObject { class_name, .. } => Some(class_name.clone()),
            MirExpression::AbortControllerNew => Some("$AbortController".to_owned()),
            MirExpression::Local { name } => self.local_class_name(name),
            MirExpression::Call { callee, .. } | MirExpression::SpreadCall { callee, .. } => {
                if let MirExpression::Local { name } = self.expression(*callee) {
                    self.function_return_classes.get(name).cloned()
                } else {
                    None
                }
            }
            MirExpression::Await { operand } => match self.expression(*operand) {
                MirExpression::PromiseResolve { value } => self.expr_class_name(*value),
                MirExpression::Call { callee, .. } | MirExpression::SpreadCall { callee, .. } => {
                    if let MirExpression::Local { name } = self.expression(*callee) {
                        self.async_return_classes.get(name).cloned()
                    } else {
                        None
                    }
                }
                _ => None,
            },
            MirExpression::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let a = self.expr_class_name(*when_true);
                let b = self.expr_class_name(*when_false);
                if a == b {
                    a
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn local_class_name(&self, name: &str) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.class_name.clone())
            .or_else(|| self.global_class_names.get(name).cloned())
    }

    pub(in crate::mir::model::lowering) fn local_class_ctor_alias(
        &self,
        name: &str,
    ) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.class_ctor_alias.clone())
    }

    pub(in crate::mir::model::lowering) fn update_local_class_name(
        &mut self,
        name: &str,
        class_name: Option<String>,
    ) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.class_name = class_name;
        }
    }

    pub(in crate::mir::model::lowering) fn update_local_class_ctor_alias(
        &mut self,
        name: &str,
        alias: Option<String>,
    ) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.class_ctor_alias = alias;
        }
    }

    pub(in crate::mir::model::lowering) fn local_interface_name(
        &self,
        name: &str,
    ) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.interface_name.clone())
    }

    pub(in crate::mir::model::lowering) fn update_local_interface_name(
        &mut self,
        name: &str,
        interface_name: Option<String>,
    ) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.interface_name = interface_name;
        }
    }

    pub(in crate::mir::model::lowering) fn expr_interface_name(
        &self,
        id: MirExprId,
    ) -> Option<String> {
        match self.expression(id) {
            MirExpression::Local { name } => self.local_interface_name(name),
            _ => None,
        }
    }

    pub fn expression(&self, id: MirExprId) -> &MirExpression {
        &self.expressions[id.0]
    }

    pub(in crate::mir::model::lowering) fn diagnose(
        &mut self,
        span: &Span,
        message: impl Into<String>,
    ) {
        self.diagnostics.push(Diagnostic::error_with_code(
            *span,
            "backend-unsupported",
            format!("原生后端暂不支持{}", message.into()),
        ));
    }

    pub(in crate::mir::model::lowering) fn declare_local(&mut self, name: String, kind: LocalKind) {
        self.local_value_kinds
            .insert(name.clone(), MirValueKind::Unknown);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind: MirValueKind::Unknown,
            array_element_kinds: None,
            class_name: None,
            class_ctor_alias: None,
            interface_name: None,
        });
    }

    pub(in crate::mir::model::lowering) fn declare_local_with_kind(
        &mut self,
        name: String,
        kind: LocalKind,
        value_kind: MirValueKind,
    ) {
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: None,
            class_name: None,
            class_ctor_alias: None,
            interface_name: None,
        });
    }

    pub(in crate::mir::model::lowering) fn declare_locals(&mut self, names: Vec<String>) {
        for name in names {
            self.local_value_kinds
                .insert(name.clone(), MirValueKind::Unknown);
            self.locals.push(LocalSlot {
                name,
                kind: LocalKind::Mutable,
                value_kind: MirValueKind::Unknown,
                array_element_kinds: None,
                class_name: None,
                class_ctor_alias: None,
                interface_name: None,
            });
        }
    }

    pub(in crate::mir::model::lowering) fn local_value_kind(&self, name: &str) -> MirValueKind {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value_kind)
            .unwrap_or_else(|| {
                self.local_value_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown)
            })
    }

    /// Records the value kind a local acquires when a new expression is
    /// assigned to it. An existing kind is never weakened back to `Unknown`.
    pub(in crate::mir::model::lowering) fn update_local_value_kind(
        &mut self,
        name: &str,
        value_kind: MirValueKind,
    ) {
        if value_kind == MirValueKind::Unknown {
            return;
        }
        for slot in self.locals.iter_mut().rev() {
            if slot.name == name {
                if slot.value_kind == MirValueKind::Unknown
                    || (slot.value_kind == MirValueKind::Int && value_kind == MirValueKind::Float)
                {
                    slot.value_kind = value_kind;
                }
                return;
            }
        }
        // No live slot (e.g. a parameter declared in a popped function scope):
        // keep the persistent record in sync so the emitter still sees it.
        let entry = self
            .local_value_kinds
            .entry(name.to_owned())
            .or_insert(MirValueKind::Unknown);
        if *entry == MirValueKind::Unknown
            || (*entry == MirValueKind::Int && value_kind == MirValueKind::Float)
        {
            *entry = value_kind;
        }
    }

    /// Replaces the recorded static element kinds of a local (used when a
    /// local is reassigned): `None` clears them, so index reads of a local
    /// that no longer holds the array literal stay conservatively `Unknown`.
    pub(in crate::mir::model::lowering) fn update_local_array_element_kinds(
        &mut self,
        name: &str,
        element_kinds: Option<Vec<MirValueKind>>,
    ) {
        for slot in self.locals.iter_mut().rev() {
            if slot.name == name {
                slot.array_element_kinds = element_kinds;
                return;
            }
        }
    }

    /// Infers the value kind of a lowered expression from its literal or
    /// structural shape. This is a best-effort heuristic used to pick the
    /// right code generation strategy; anything ambiguous stays `Unknown`.
    pub(in crate::mir::model::lowering) fn infer_value_kind(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Literal(MirLiteral::Int(_)) => MirValueKind::Int,
            MirExpression::Literal(MirLiteral::Float(_)) => MirValueKind::Float,
            MirExpression::Literal(MirLiteral::String(_)) => MirValueKind::String,
            MirExpression::Literal(MirLiteral::Boolean(_)) => MirValueKind::Boolean,
            MirExpression::Literal(MirLiteral::Null) => MirValueKind::Null,
            MirExpression::Literal(MirLiteral::Undefined) => MirValueKind::Undefined,
            MirExpression::ArrayLiteral { .. } | MirExpression::ArrayConcat { .. } => {
                MirValueKind::Array
            }
            MirExpression::SpecialTest { .. } | MirExpression::InstanceOf { .. } => {
                MirValueKind::Boolean
            }
            MirExpression::Local { name } => self.local_value_kind(name),
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "==" | "!=" | "===" | "!==") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "&&" | "||" | "??") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Unary { op, .. } if op == "!" => MirValueKind::Boolean,
            // An index read yields an element whose kind comes from the
            // static element kinds of the array literal the object was
            // last initialized with. When the object's kind is not
            // statically known (or its elements are not statically known)
            // the result stays `Unknown`: inferring the object's kind would
            // make a number element print through the array-rendering path.
            // Indexing a string yields a one-character string (the byte at
            // that position, matching `charAt`), so the result is always a
            // `String` regardless of the index; indexing an array yields the
            // element kind recorded for the source literal.
            MirExpression::Index { object, .. }
                if self.local_value_kind_of_expr(*object) == MirValueKind::String
                    || self.infer_expr_value_kind(*object) == MirValueKind::String =>
            {
                MirValueKind::String
            }
            MirExpression::Index { object, .. } => self.index_element_kind(*object),
            MirExpression::Member { object, property }
                if property == "length"
                    && self.local_value_kind_of_expr(*object) == MirValueKind::Array =>
            {
                MirValueKind::Int
            }
            MirExpression::StringCodePointAt { .. } => MirValueKind::String,
            MirExpression::StringCodePointStep { .. } => MirValueKind::Int,
            _ => MirValueKind::Unknown,
        }
    }

    /// Returns the static element kind an `Index` read of `object` yields, or
    /// `Unknown` when it is not statically known. The information comes from
    /// the element kinds recorded for the array literal the object was last
    /// initialized with, so a chain of index reads only narrows the kind as
    /// far as each level of the literal's structure is itself statically
    /// known.
    pub(in crate::mir::model::lowering) fn index_element_kind(
        &self,
        object: MirExprId,
    ) -> MirValueKind {
        self.array_element_kind_of(object)
    }

    /// Returns the common static element kind of an array literal or of the
    /// array literal that most recently initialized a local, or Unknown.
    pub(in crate::mir::model::lowering) fn array_element_kind_of(
        &self,
        object: MirExprId,
    ) -> MirValueKind {
        let kinds = match self.expression(object) {
            MirExpression::ArrayLiteral { element_kinds, .. } => Some(element_kinds),
            _ => self.local_array_element_kinds(object),
        };
        let Some(kinds) = kinds else {
            return MirValueKind::Unknown;
        };
        if kinds.is_empty() {
            return MirValueKind::Unknown;
        }
        let first = kinds[0];
        if kinds.iter().all(|kind| *kind == first) {
            first
        } else {
            MirValueKind::Unknown
        }
    }

    /// Returns the recorded static element kinds of the array literal that
    /// most recently initialized the local named by `id`.
    pub(in crate::mir::model::lowering) fn local_array_element_kinds(
        &self,
        id: MirExprId,
    ) -> Option<&Vec<MirValueKind>> {
        match self.expression(id) {
            MirExpression::Local { name } => self
                .locals
                .iter()
                .rev()
                .find(|slot| slot.name == *name)
                .and_then(|slot| slot.array_element_kinds.as_ref()),
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn local_value_kind_of_expr(
        &self,
        id: MirExprId,
    ) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Local { name } => self.local_value_kind(name),
            _ => MirValueKind::Unknown,
        }
    }

    /// Infers the value kind of an expression, recursing through the arena so
    /// derived shapes (`number.toString()`, `template`, arithmetic, member
    /// reads) get the kind their runtime representation actually has.
    pub(in crate::mir::model::lowering) fn infer_expr_value_kind(
        &self,
        id: MirExprId,
    ) -> MirValueKind {
        if let Some(kind) = self.expression_value_kinds.get(id.0).copied() {
            if kind != MirValueKind::Unknown {
                return kind;
            }
        }
        match self.expression(id) {
            MirExpression::Binary { op, left, right } if op == "+" => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::String || right_kind == MirValueKind::String {
                    MirValueKind::String
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else {
                    MirValueKind::Int
                }
            }
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "-" | "*" | "/" | "%" | "**") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else {
                    MirValueKind::Int
                }
            }
            // Binary bitwise ops preserve the integer value model.
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "&" | "|" | "^" | "<<" | ">>" | ">>>") =>
            {
                MirValueKind::Int
            }
            MirExpression::Unary { op, operand } if matches!(op.as_str(), "-" | "+" | "~") => {
                self.infer_expr_value_kind(*operand)
            }
            MirExpression::Member { object, property }
                if property == "length"
                    && matches!(
                        self.infer_expr_value_kind(*object),
                        MirValueKind::Array | MirValueKind::String
                    ) =>
            {
                MirValueKind::Int
            }
            MirExpression::Call { callee, .. }
            | MirExpression::SpreadCall { callee, .. }
            | MirExpression::OptionalCall { callee, .. } => {
                if let MirExpression::Local { name } = self.expression(*callee) {
                    if name.starts_with("$std:") {
                        return self.expression_value_kinds[id.0];
                    }
                }
                match self.expression(*callee) {
                    MirExpression::Member { property, .. } if property == "toString" => {
                        MirValueKind::String
                    }
                    MirExpression::Member { property, .. } if property == "charAt" => {
                        MirValueKind::String
                    }
                    MirExpression::Member { property, .. } if property == "__slice__" => {
                        MirValueKind::Array
                    }
                    MirExpression::Local { name } => self
                        .function_return_kinds
                        .get(name)
                        .or_else(|| {
                            self.function_aliases
                                .get(name)
                                .and_then(|target| self.function_return_kinds.get(target))
                        })
                        .copied()
                        .unwrap_or(MirValueKind::Unknown),
                    _ => MirValueKind::Unknown,
                }
            }
            MirExpression::OptionalMember { object, property }
                if property == "length"
                    && matches!(
                        self.infer_expr_value_kind(*object),
                        MirValueKind::Array
                            | MirValueKind::String
                            | MirValueKind::Null
                            | MirValueKind::Undefined
                            | MirValueKind::Unknown
                    ) =>
            {
                MirValueKind::Int
            }
            MirExpression::PromiseResolve { .. }
            | MirExpression::PromiseReject { .. }
            | MirExpression::PromiseNew { .. }
            | MirExpression::PromiseCombinator { .. }
            | MirExpression::PromiseWithResolvers
            | MirExpression::TypeDesc(_)
            | MirExpression::TypeDescBuild { .. }
            | MirExpression::ClassTypeArg { .. }
            | MirExpression::AbortControllerNew
            | MirExpression::AbortSignalAbort { .. }
            | MirExpression::AbortSignalTimeout { .. }
            | MirExpression::AbortSignalAny { .. }
            | MirExpression::Dispose { .. }
            | MirExpression::InstanceOfDesc { .. } => {
                if matches!(self.expression(id), MirExpression::InstanceOfDesc { .. }) {
                    MirValueKind::Boolean
                } else {
                    MirValueKind::Unknown
                }
            }
            MirExpression::AsCastDesc { .. } => MirValueKind::Unknown,
            MirExpression::GenericCall { callee, .. } => match self.expression(*callee) {
                MirExpression::Local { name } => self
                    .function_return_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown),
                _ => MirValueKind::Unknown,
            },
            MirExpression::Member { property, .. }
                if property == "aborted" || property == "active" =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Await { operand } => match self.expression(*operand) {
                MirExpression::PromiseResolve { value } => self.infer_expr_value_kind(*value),
                // `Promise.all` resolves to an array of the settled values;
                // `race` and `any` resolve to a single value, so only `all`
                // makes the awaited result statically known to be an array.
                MirExpression::PromiseCombinator {
                    kind: crate::mir::MirPromiseCombinator::All,
                    ..
                } => MirValueKind::Array,
                MirExpression::Call { callee, .. }
                | MirExpression::SpreadCall { callee, .. }
                | MirExpression::OptionalCall { callee, .. } => {
                    let awaited_std_kind = match self.expression(*callee) {
                        MirExpression::Local { name } => match name.as_str() {
                            "$std:Int_parse"
                            | "$std:Int_Int8_parse"
                            | "$std:Int_Int16_parse"
                            | "$std:Int_Int32_parse"
                            | "$std:Int_UInt8_parse"
                            | "$std:Int_UInt16_parse"
                            | "$std:Int_UInt32_parse"
                            | "$std:Int_UInt64_parse" => Some(MirValueKind::Int),
                            "$std:Float_parse" | "$std:Float_Float32_parse" => {
                                Some(MirValueKind::Float)
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(kind) = awaited_std_kind {
                        return kind;
                    }
                    let direct_kind = self
                        .expression_value_kinds
                        .get(operand.0)
                        .copied()
                        .unwrap_or(MirValueKind::Unknown);
                    if direct_kind != MirValueKind::Unknown {
                        direct_kind
                    } else {
                        match self.expression(*callee) {
                            MirExpression::Local { name } => self
                                .async_return_kinds
                                .get(name)
                                .or_else(|| {
                                    self.function_aliases
                                        .get(name)
                                        .and_then(|target| self.async_return_kinds.get(target))
                                })
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            _ => MirValueKind::Unknown,
                        }
                    }
                }
                _ => MirValueKind::Unknown,
            },
            MirExpression::TemplateConcat { .. } => MirValueKind::String,
            MirExpression::Update { operand, .. } => self.infer_expr_value_kind(*operand),
            MirExpression::UpdateField { .. } | MirExpression::UpdateIndex { .. } => {
                MirValueKind::Int
            }
            // A match yields whichever arm body runs, so its kind is the common
            // kind of every arm body when they agree, and `Unknown` otherwise.
            MirExpression::Match { arms, .. } => {
                let mut iter = arms.iter().map(|arm| match &arm.body {
                    MirMatchBody::Expr(expr) => self.infer_expr_value_kind(*expr),
                    MirMatchBody::Block(stmts) => self.infer_match_block_yield_kind(stmts),
                });
                let first = iter.next().unwrap_or(MirValueKind::Unknown);
                if iter.all(|kind| kind == first) && first != MirValueKind::Unknown {
                    first
                } else {
                    MirValueKind::Unknown
                }
            }
            // The kind of an assignment statement is the target's own kind,
            // never the assigned literal's kind: when `omit_expression_statements`
            // is off, expression statements stay in the arena and get
            // re-inferred, so returning e.g. `Float` for `f += 2.5` would make
            // every later use of `f` emit float code even though `f` itself
            // was only ever declared as a number.
            MirExpression::Assign { target, .. } => self.local_value_kind(target),
            // A short-circuit expression yields one of its operands, so its
            // kind is whatever the two branches can produce; `&&` and `||`
            // additionally decide the result from the left operand alone.
            MirExpression::ShortCircuit { op, left, right } => {
                if matches!(op.as_str(), "&&" | "||") {
                    return MirValueKind::Boolean;
                }
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == right_kind && left_kind != MirValueKind::Unknown {
                    left_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            MirExpression::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let true_kind = self.infer_expr_value_kind(*when_true);
                let false_kind = self.infer_expr_value_kind(*when_false);
                if true_kind == false_kind && true_kind != MirValueKind::Unknown {
                    true_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            _ => self.infer_value_kind(id),
        }
    }
}
