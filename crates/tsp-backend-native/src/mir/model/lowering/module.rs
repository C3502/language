//! Module graph lowering and builtin runtime registration.

use super::*;

/// Fixed vtable slots shared by every `Iterator.Object` implementation so the
/// runtime helpers can call `next`/`dispose` without a per-class descriptor.
fn iterator_protocol_slot(name: &str) -> Option<usize> {
    Some(match name {
        "next" => 0,
        "iterator" => 1,
        "dispose" => 2,
        "map" => 3,
        "filter" => 4,
        "flatMap" => 5,
        "take" => 6,
        "drop" => 7,
        "forEach" => 8,
        "reduce" => 9,
        "toArray" => 10,
        "every" => 11,
        "some" => 12,
        "find" => 13,
        _ => return None,
    })
}

impl MirBuilder {
    pub(in crate::mir) fn lower(&mut self, source_file: &ast::SourceFile) -> LowerResult {
        self.top_level_boxed_locals =
            crate::capture::captured_in_statements(&source_file.statements, &BTreeSet::new());
        // Pre-register built-in `Error` hierarchy so `class MyError extends Error`,
        // `new Error("msg")`, and `catch (e: Error)` work natively.
        self.register_builtin_errors();
        self.register_string_iterator();
        self.register_collection_iterators();
        self.register_overloads(&source_file.statements);
        self.preregister_declarations(&source_file.statements, None);
        // Install default helper methods before lowering so member calls such
        // as `Iterator.from(...).toArray()` resolve against the class layout.
        self.register_iterator_object_defaults();
        let statements = self.lower_statements(&source_file.statements);
        self.module.statements.extend(statements);
        // Run again to cover classes created lazily during lowering (generators).
        self.register_iterator_object_defaults();
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    pub(in crate::mir) fn lower_loaded_modules(
        &mut self,
        modules: &[crate::modules::LoadedModule],
    ) -> LowerResult {
        self.register_builtin_errors();
        self.register_string_iterator();
        self.register_collection_iterators();
        let entry_idx = modules.len().saturating_sub(1);
        for (idx, loaded) in modules.iter().enumerate() {
            let is_entry = idx == entry_idx;
            let prefix = (!is_entry).then(|| format!("$m{}", loaded.id));
            self.namespace_prefix = prefix.clone();
            self.current_module_imports = loaded.resolved_imports.clone();
            self.current_compile_time_imports = loaded.compile_time_imports.clone();
            self.import_aliases.clear();

            self.populate_module_imports(&loaded.source_file.statements);
            self.register_overloads(&loaded.source_file.statements);

            if let Some(ref p) = prefix {
                self.preregister_module_scope(&loaded.source_file.statements, p, loaded.id);
            } else {
                self.top_level_boxed_locals = crate::capture::captured_in_statements(
                    &loaded.source_file.statements,
                    &BTreeSet::new(),
                );
                self.preregister_declarations(&loaded.source_file.statements, None);
            }
            self.register_iterator_object_defaults();

            let statements = self.lower_statements(&loaded.source_file.statements);
            self.module.statements.extend(statements);

            if !is_entry {
                for slot in &self.locals {
                    if self.globals.contains(&slot.name) {
                        if let Some(ref cls) = slot.class_name {
                            self.global_class_names
                                .insert(slot.name.clone(), cls.clone());
                        }
                    }
                }
                self.locals.clear();
            }
            self.namespace_prefix = None;
            self.current_module_imports.clear();
            self.current_compile_time_imports.clear();
            self.import_aliases.clear();
        }
        self.register_iterator_object_defaults();
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    pub(in crate::mir::model::lowering) fn populate_module_imports(
        &mut self,
        statements: &[ast::Statement],
    ) {
        for stmt in statements {
            let ast::StatementKind::Import(import) = &stmt.kind else {
                continue;
            };
            if import.is_type_only {
                continue;
            }
            let Some(&dep_id) = self.current_module_imports.get(&import.source.value) else {
                continue;
            };
            let dep_exports = self
                .module_exports
                .get(&dep_id)
                .cloned()
                .unwrap_or_default();
            if let Some(ref default_id) = import.default_import {
                if let Some(target) = dep_exports.get("default") {
                    self.import_aliases
                        .insert(default_id.name.clone(), target.clone());
                }
            }
            if let Some(ref ns_id) = import.namespace_import {
                let ns_key = format!("$m{dep_id}$exports");
                self.import_aliases.insert(ns_id.name.clone(), ns_key);
            }
            for spec in &import.named_imports {
                if spec.is_type_only {
                    continue;
                }
                let Some(imported) = spec.imported.as_identifier() else {
                    continue;
                };
                let local = spec.local.as_ref().unwrap_or(imported);
                if let Some(target) = dep_exports.get(&imported.name) {
                    self.import_aliases
                        .insert(local.name.clone(), target.clone());
                }
            }
        }
    }

    pub(in crate::mir::model::lowering) fn preregister_module_scope(
        &mut self,
        statements: &[ast::Statement],
        prefix: &str,
        module_id: usize,
    ) {
        self.namespaces.entry(prefix.to_owned()).or_default();

        // Pass 1: register all top-level module declarations into `namespaces[prefix]` and `globals`.
        for stmt in statements {
            let inner = match &stmt.kind {
                ast::StatementKind::Export(exp) => match &exp.kind {
                    ast::ExportKind::Declaration(d) | ast::ExportKind::DefaultDeclaration(d) => {
                        Some(&**d)
                    }
                    ast::ExportKind::DefaultExpression(_) => {
                        let def_sym = format!("{prefix}$default");
                        self.globals.insert(def_sym);
                        None
                    }
                    _ => None,
                },
                _ => Some(stmt),
            };
            let Some(inner) = inner else { continue };
            match &inner.kind {
                ast::StatementKind::Function(func) => {
                    let qual = format!("{prefix}${}", func.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(func.name.name.clone(), qual);
                }
                ast::StatementKind::Variable(var) => {
                    for decl in &var.declarations {
                        let mut bound = Vec::new();
                        collect_binding_names(&decl.pattern, &mut bound);
                        for name in bound {
                            let qual = format!("{prefix}${name}");
                            self.globals.insert(qual.clone());
                            self.namespaces
                                .entry(prefix.to_owned())
                                .or_default()
                                .insert(name, qual);
                        }
                    }
                }
                ast::StatementKind::Enum(decl) => {
                    let qual = format!("{prefix}${}", decl.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_enum(decl, Some(prefix));
                }
                ast::StatementKind::Class(decl) => {
                    let qual = format!("{prefix}${}", decl.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_class_decl(decl, Some(prefix));
                }
                ast::StatementKind::Namespace(ns) => {
                    self.preregister_namespace(ns, Some(prefix));
                }
                _ => {}
            }
        }

        // Pass 2: build this module's export table.
        let mut exports = BTreeMap::new();
        for stmt in statements {
            let ast::StatementKind::Export(exp) = &stmt.kind else {
                continue;
            };
            match &exp.kind {
                ast::ExportKind::Declaration(inner) => match &inner.kind {
                    ast::StatementKind::Function(f) => {
                        exports.insert(f.name.name.clone(), format!("{prefix}${}", f.name.name));
                    }
                    ast::StatementKind::Class(c) => {
                        exports.insert(c.name.name.clone(), format!("{prefix}${}", c.name.name));
                    }
                    ast::StatementKind::Enum(e) => {
                        exports.insert(e.name.name.clone(), format!("{prefix}${}", e.name.name));
                    }
                    ast::StatementKind::Namespace(ns) => {
                        if let Some(first) = ns.name.segments.first() {
                            exports.insert(first.name.clone(), format!("{prefix}${}", first.name));
                        }
                    }
                    ast::StatementKind::Variable(v) => {
                        for decl in &v.declarations {
                            let mut bound = Vec::new();
                            collect_binding_names(&decl.pattern, &mut bound);
                            for name in bound {
                                exports.insert(name.clone(), format!("{prefix}${name}"));
                            }
                        }
                    }
                    _ => {}
                },
                ast::ExportKind::DefaultDeclaration(inner) => {
                    let target = match &inner.kind {
                        ast::StatementKind::Function(f) => {
                            Some(format!("{prefix}${}", f.name.name))
                        }
                        ast::StatementKind::Class(c) => Some(format!("{prefix}${}", c.name.name)),
                        ast::StatementKind::Enum(e) => Some(format!("{prefix}${}", e.name.name)),
                        _ => None,
                    };
                    if let Some(t) = target {
                        exports.insert("default".to_owned(), t);
                    }
                }
                ast::ExportKind::DefaultExpression(_) => {
                    exports.insert("default".to_owned(), format!("{prefix}$default"));
                }
                ast::ExportKind::Named {
                    is_type_only: false,
                    specifiers,
                    source: None,
                } => {
                    for spec in specifiers {
                        if spec.is_type_only {
                            continue;
                        }
                        let Some(local) = spec.local.as_identifier() else {
                            continue;
                        };
                        let exported = spec
                            .exported
                            .as_ref()
                            .and_then(|e| e.as_identifier())
                            .unwrap_or(local);
                        let resolved = self
                            .namespaces
                            .get(prefix)
                            .and_then(|m| m.get(&local.name))
                            .cloned()
                            .or_else(|| self.import_aliases.get(&local.name).cloned())
                            .unwrap_or_else(|| format!("{prefix}${}", local.name));
                        exports.insert(exported.name.clone(), resolved);
                    }
                }
                ast::ExportKind::Named {
                    is_type_only: false,
                    specifiers,
                    source: Some(src),
                } => {
                    if let Some(&dep_id) = self.current_module_imports.get(&src.value) {
                        if let Some(dep_exports) = self.module_exports.get(&dep_id) {
                            for spec in specifiers {
                                if spec.is_type_only {
                                    continue;
                                }
                                let Some(imported) = spec.local.as_identifier() else {
                                    continue;
                                };
                                let exported = spec
                                    .exported
                                    .as_ref()
                                    .and_then(|e| e.as_identifier())
                                    .unwrap_or(imported);
                                if let Some(target) = dep_exports.get(&imported.name) {
                                    exports.insert(exported.name.clone(), target.clone());
                                }
                            }
                        }
                    }
                }
                ast::ExportKind::All {
                    is_type_only: false,
                    namespace,
                    source: src,
                } => {
                    if let Some(&dep_id) = self.current_module_imports.get(&src.value) {
                        if let Some(dep_exports) = self.module_exports.get(&dep_id).cloned() {
                            if let Some(ns_name) =
                                namespace.as_ref().and_then(|n| n.as_identifier())
                            {
                                let ns_key = format!("{prefix}${}", ns_name.name);
                                self.namespaces.insert(ns_key.clone(), dep_exports);
                                exports.insert(ns_name.name.clone(), ns_key);
                            } else {
                                for (k, v) in dep_exports {
                                    if k != "default" {
                                        exports.insert(k, v);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.namespaces
            .insert(format!("{prefix}$exports"), exports.clone());
        self.module_exports.insert(module_id, exports);
    }

    pub(in crate::mir::model::lowering) fn register_builtin_errors(&mut self) {
        let mut fields = BTreeMap::new();
        fields.insert("message".to_owned(), 0usize);
        fields.insert("name".to_owned(), 1usize);
        fields.insert("cause".to_owned(), 2usize);
        fields.insert("stack".to_owned(), 3usize);
        let mut field_kinds = BTreeMap::new();
        field_kinds.insert("message".to_owned(), MirValueKind::String);
        field_kinds.insert("name".to_owned(), MirValueKind::String);
        field_kinds.insert("cause".to_owned(), MirValueKind::Unknown);
        field_kinds.insert("stack".to_owned(), MirValueKind::Unknown);

        let error_id = (self.class_order.len() + 1) as i64;
        self.class_order.push("Error".to_owned());
        self.classes.insert(
            "Error".to_owned(),
            ClassLayout {
                class_id: error_id,
                name: "Error".to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: fields.clone(),
                field_kinds: field_kinds.clone(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([(
                    "toString".to_owned(),
                    (0, "Error$toString".to_owned(), MirValueKind::String, None),
                )]),
                vtable_methods: vec!["Error$toString".to_owned()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: "Error$ctor".to_owned(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
                has_iterator_helpers: false,
            },
        );
        // Emit `Error$ctor($this, message, cause)` which stores `name`,
        // `message`, and `cause` into words 3, 2, and 4.
        let this_ref = self.expression_id(MirExpression::Local {
            name: "$this".to_owned(),
        });
        let msg_ref = self.expression_id(MirExpression::Local {
            name: "message".to_owned(),
        });
        let cause_ref = self.expression_id(MirExpression::Local {
            name: "cause".to_owned(),
        });
        let name_ref = self.expression_id(MirExpression::Literal(MirLiteral::String(
            "Error".to_owned(),
        )));
        let store = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 2,
            value: msg_ref,
        });
        let store_name = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 3,
            value: name_ref,
        });
        let store_cause = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 4,
            value: cause_ref,
        });
        self.function_param_counts
            .insert("Error$ctor".to_owned(), 3);
        self.function_has_rest
            .insert("Error$ctor".to_owned(), false);
        self.module
            .statements
            .push(MirStatement::FunctionDecl(MirFunctionDecl {
                name: "Error$ctor".to_owned(),
                parameters: vec!["$this".to_owned(), "message".to_owned(), "cause".to_owned()],
                type_parameters: Vec::new(),
                parameters_optional: vec![false, true, true],
                has_rest: false,
                is_async: false,
                captures: Vec::new(),
                boxed_locals: BTreeSet::new(),
                return_type: "void".to_owned(),
                body: vec![
                    MirStatement::Expression {
                        expression: store_name,
                    },
                    MirStatement::Expression { expression: store },
                    MirStatement::Expression {
                        expression: store_cause,
                    },
                ],
                span: None,
            }));
        self.register_builtin_method("Error$toString", "Error_toString", MirValueKind::String);
    }

    pub(in crate::mir::model::lowering) fn register_string_iterator(&mut self) {
        let name = "$StringIterator";
        self.class_order.push(name.to_owned());
        self.classes.insert(
            name.to_owned(),
            ClassLayout {
                class_id: self.class_order.len() as i64,
                name: name.to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: BTreeMap::from([("text".to_owned(), 0), ("byte".to_owned(), 1)]),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([
                    (
                        "next".to_owned(),
                        (
                            0,
                            "$StringIterator$next".to_owned(),
                            MirValueKind::Unknown,
                            None,
                        ),
                    ),
                    (
                        "iterator".to_owned(),
                        (
                            1,
                            "$StringIterator$iterator".to_owned(),
                            MirValueKind::Unknown,
                            Some(name.to_owned()),
                        ),
                    ),
                    (
                        "dispose".to_owned(),
                        (
                            2,
                            "$StringIterator$dispose".to_owned(),
                            MirValueKind::Unknown,
                            None,
                        ),
                    ),
                ]),
                vtable_methods: vec![
                    "$StringIterator$next".to_owned(),
                    "$StringIterator$iterator".to_owned(),
                    "$StringIterator$dispose".to_owned(),
                ],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: String::new(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::String,
                has_iterator_helpers: true,
            },
        );
        self.register_builtin_method(
            "$StringIterator$next",
            "StringIterator_next",
            MirValueKind::Unknown,
        );
        self.register_builtin_method(
            "$StringIterator$dispose",
            "StringIterator_dispose",
            MirValueKind::Unknown,
        );
        self.register_builtin_method(
            "$StringIterator$iterator",
            "Iterator_self",
            MirValueKind::Unknown,
        );
    }

    pub(in crate::mir::model::lowering) fn register_iterator_class(
        &mut self,
        name: &str,
        next_op: &str,
        dispose_op: &str,
    ) {
        self.class_order.push(name.to_owned());
        let next_fn = format!("{name}$next");
        let iter_fn = format!("{name}$iterator");
        let dispose_fn = format!("{name}$dispose");
        self.classes.insert(
            name.to_owned(),
            ClassLayout {
                class_id: self.class_order.len() as i64,
                name: name.to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: BTreeMap::from([
                    ("source".to_owned(), 0),
                    ("index".to_owned(), 1),
                    ("mode".to_owned(), 2),
                    ("done".to_owned(), 3),
                ]),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([
                    (
                        "next".to_owned(),
                        (0, next_fn.clone(), MirValueKind::Unknown, None),
                    ),
                    (
                        "iterator".to_owned(),
                        (
                            1,
                            iter_fn.clone(),
                            MirValueKind::Unknown,
                            Some(name.to_owned()),
                        ),
                    ),
                    (
                        "dispose".to_owned(),
                        (2, dispose_fn.clone(), MirValueKind::Unknown, None),
                    ),
                ]),
                vtable_methods: vec![next_fn.clone(), iter_fn.clone(), dispose_fn.clone()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: String::new(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
                has_iterator_helpers: true,
            },
        );
        self.register_builtin_method(&next_fn, next_op, MirValueKind::Unknown);
        self.register_builtin_method(&iter_fn, "Iterator_self", MirValueKind::Unknown);
        self.register_builtin_method(&dispose_fn, dispose_op, MirValueKind::Unknown);
    }

    pub(in crate::mir::model::lowering) fn register_collection_iterators(&mut self) {
        self.register_iterator_class(
            "$ArrayIterator",
            "ArrayIterator_next",
            "ArrayIterator_dispose",
        );
        self.register_iterator_class("$MapIterator", "MapIterator_next", "MapIterator_dispose");
        self.register_iterator_class("$SetIterator", "SetIterator_next", "SetIterator_dispose");
        self.register_iterator_class(
            "$IteratorObject",
            "IteratorObject_next",
            "IteratorObject_dispose",
        );
        self.register_iterator_class(
            "$TimerInterval",
            "TimerInterval_next",
            "TimerInterval_dispose",
        );
    }

    /// Registers the vtable slots for the 11 default `Iterator.Object` helpers
    /// shared by built-in cursors and user-defined `Iterator.Object` classes.
    /// Runs after every class (including lazily-created generator classes) has
    /// been registered so defaults are installed uniformly.
    pub(in crate::mir::model::lowering) fn register_iterator_object_defaults(&mut self) {
        const HELPERS: &[(&str, &str, usize, bool)] = &[
            ("map", "IteratorHelper_map", 2, true),
            ("filter", "IteratorHelper_filter", 2, true),
            ("flatMap", "IteratorHelper_flatMap", 2, true),
            ("take", "IteratorHelper_take", 2, true),
            ("drop", "IteratorHelper_drop", 2, true),
            ("forEach", "IteratorHelper_forEach", 2, false),
            ("reduce", "IteratorHelper_reduce", 4, false),
            ("toArray", "IteratorHelper_toArray", 1, false),
            ("every", "IteratorHelper_every", 2, false),
            ("some", "IteratorHelper_some", 2, false),
            ("find", "IteratorHelper_find", 2, false),
        ];
        let targets: Vec<String> = self
            .class_order
            .iter()
            .filter(|name| {
                self.classes
                    .get(*name)
                    .is_some_and(|layout| layout.has_iterator_helpers)
            })
            .cloned()
            .collect();
        for class_name in targets {
            for (idx, (method, _op, _param_count, _lazy)) in HELPERS.iter().enumerate() {
                let slot = 3 + idx;
                let Some(layout) = self.classes.get_mut(&class_name) else {
                    continue;
                };
                while layout.vtable_methods.len() <= slot {
                    layout.vtable_methods.push(format!(
                        "{class_name}$__unused{}",
                        layout.vtable_methods.len()
                    ));
                }
                let fn_name = format!("$IteratorObject${method}");
                let entry = layout.vtable_methods[slot].clone();
                let has_user_method = layout.methods.contains_key(*method);
                let is_placeholder = entry.starts_with(&format!("{class_name}$__unused"))
                    || (entry == format!("{class_name}${method}") && !has_user_method);
                if is_placeholder {
                    layout.vtable_methods[slot] = fn_name.clone();
                }
                if is_placeholder && !has_user_method {
                    let ret_cls = if HELPERS[idx].3 {
                        Some("$IteratorObject".to_owned())
                    } else {
                        None
                    };
                    let ret_kind = match *method {
                        "toArray" => MirValueKind::Array,
                        "every" | "some" => MirValueKind::Boolean,
                        _ => MirValueKind::Unknown,
                    };
                    layout
                        .methods
                        .insert((*method).to_owned(), (slot, fn_name, ret_kind, ret_cls));
                }
            }
        }
        for (method, op, param_count, _lazy) in HELPERS {
            let fn_name = format!("$IteratorObject${method}");
            if self.function_param_counts.contains_key(&fn_name) {
                continue;
            }
            self.register_builtin_method_with_params(
                &fn_name,
                op,
                MirValueKind::Unknown,
                *param_count,
                &[],
            );
        }
    }

    pub(in crate::mir::model::lowering) fn register_builtin_method(
        &mut self,
        name: &str,
        op: &str,
        kind: MirValueKind,
    ) {
        self.register_builtin_method_with_params(name, op, kind, 1, &[]);
    }

    pub(in crate::mir::model::lowering) fn register_builtin_method_with_params(
        &mut self,
        name: &str,
        op: &str,
        kind: MirValueKind,
        param_count: usize,
        tail_literals: &[i64],
    ) {
        let mut parameters = vec!["$this".to_owned()];
        let mut args = vec![self.expression_id(MirExpression::Local {
            name: "$this".to_owned(),
        })];
        for idx in 1..param_count {
            let pname = format!("$arg{idx}");
            parameters.push(pname.clone());
            args.push(self.expression_id(MirExpression::Local { name: pname }));
        }
        for &value in tail_literals {
            args.push(self.expression_id(MirExpression::Literal(MirLiteral::Int(value))));
        }
        let result = self.stdlib_make_call(op.to_owned(), args, kind, None);
        self.function_param_counts
            .insert(name.to_owned(), param_count);
        self.function_has_rest.insert(name.to_owned(), false);
        self.module
            .statements
            .push(MirStatement::FunctionDecl(MirFunctionDecl {
                name: name.to_owned(),
                parameters,
                parameters_optional: vec![false; param_count],
                has_rest: false,
                is_async: false,
                type_parameters: Vec::new(),
                captures: Vec::new(),
                boxed_locals: BTreeSet::new(),
                return_type: String::new(),
                body: vec![MirStatement::Return {
                    value: Some(result),
                }],
                span: None,
            }));
    }

    pub(in crate::mir::model::lowering) fn preregister_declarations(
        &mut self,
        statements: &[ast::Statement],
        prefix: Option<&str>,
    ) {
        // Interfaces are registered first so classes implementing them can
        // inherit default method implementations regardless of source order.
        for statement in statements {
            match &statement.kind {
                ast::StatementKind::Interface(decl) => self.register_interface(decl, prefix),
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => {
                        if let ast::StatementKind::Interface(decl) = &inner.kind {
                            self.register_interface(decl, prefix);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for statement in statements {
            match &statement.kind {
                ast::StatementKind::Enum(decl) => {
                    self.register_enum(decl, prefix);
                }
                ast::StatementKind::Class(decl) => {
                    self.register_class_decl(decl, prefix);
                }
                ast::StatementKind::Namespace(ns) => {
                    self.preregister_namespace(ns, prefix);
                }
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => {
                        self.preregister_declarations(std::slice::from_ref(inner), prefix);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    pub(in crate::mir::model::lowering) fn register_interface(
        &mut self,
        decl: &ast::InterfaceDeclaration,
        prefix: Option<&str>,
    ) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let hashable = decl
            .extends
            .iter()
            .any(|ty| self.type_node_mentions_hashable(ty, prefix));
        let extends = decl
            .extends
            .iter()
            .filter_map(|ty| self.resolve_interface_key(ty, prefix))
            .collect();
        if !self.interfaces.contains_key(&key) {
            self.interface_order.push(key.clone());
        }
        if hashable {
            self.hashable_interfaces.insert(key.clone());
        }
        self.interfaces.insert(key, (extends, decl.members.clone()));
    }

    /// Assigns a unique id to an interface declaration key.
    pub(in crate::mir::model::lowering) fn interface_id(&self, key: &str) -> Option<i64> {
        self.interface_order
            .iter()
            .position(|name| name == key)
            .map(|i| i as i64 + 1)
    }

    /// Collects an interface plus all transitively extended interfaces.
    pub(in crate::mir::model::lowering) fn collect_interface_ids(
        &self,
        key: &str,
        visited: &mut BTreeSet<i64>,
        out: &mut Vec<i64>,
    ) {
        let Some(id) = self.interface_id(key) else {
            return;
        };
        if !visited.insert(id) {
            return;
        }
        if let Some((extends, _)) = self.interfaces.get(key) {
            for base in extends {
                self.collect_interface_ids(base, visited, out);
            }
        }
        out.push(id);
    }

    /// Resolves a type node directly to an interface id, if it names one.
    pub(in crate::mir::model::lowering) fn resolve_type_node_interface_id(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> Option<i64> {
        match &ty.kind {
            ast::TypeNodeKind::Named { .. } | ast::TypeNodeKind::Qualified { .. } => {
                let key = self.resolve_interface_key(ty, prefix)?;
                self.interface_id(&key)
            }
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.resolve_type_node_interface_id(inner, prefix)
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn resolve_interface_key(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> Option<String> {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(p) = prefix {
                    let cand = format!("{p}${}", name.name);
                    if self.interfaces.contains_key(&cand) {
                        return Some(cand);
                    }
                }
                if let Some(aliased) = self.import_aliases.get(&name.name) {
                    if self.interfaces.contains_key(aliased) {
                        return Some(aliased.clone());
                    }
                }
                self.interfaces
                    .contains_key(&name.name)
                    .then(|| name.name.clone())
            }
            _ => None,
        }
    }

    /// Whether a type node names the standard `Hashable` protocol (directly
    /// or through a user interface that extends it).
    pub(in crate::mir::model::lowering) fn type_node_mentions_hashable(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> bool {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(key) = self.resolve_interface_key(ty, prefix) {
                    if self.interface_is_hashable(&key) {
                        return true;
                    }
                    // A locally declared interface that merely shares the name
                    // `Hashable` is not the standard protocol.
                    if key == name.name || key.ends_with(&format!("${}", name.name)) {
                        return false;
                    }
                }
                name.name == "Hashable"
            }
            ast::TypeNodeKind::Qualified { name, .. } => name
                .segments
                .last()
                .is_some_and(|segment| segment.name == "Hashable"),
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.type_node_mentions_hashable(inner, prefix)
            }
            _ => false,
        }
    }

    pub(in crate::mir::model::lowering) fn interface_is_hashable(&self, key: &str) -> bool {
        let mut visited = BTreeSet::new();
        self.interface_is_hashable_inner(key, &mut visited)
    }

    pub(in crate::mir::model::lowering) fn interface_is_hashable_inner(
        &self,
        key: &str,
        visited: &mut BTreeSet<String>,
    ) -> bool {
        if !visited.insert(key.to_owned()) {
            return false;
        }
        if self.hashable_interfaces.contains(key) {
            return true;
        }
        if let Some((extends, _)) = self.interfaces.get(key) {
            for base in extends {
                if self.interface_is_hashable_inner(base, visited) {
                    return true;
                }
            }
        }
        false
    }

    pub(in crate::mir::model::lowering) fn collect_interface_default_methods(
        &self,
        interface_key: &str,
        visited: &mut BTreeSet<String>,
        out: &mut Vec<ast::ClassMember>,
    ) {
        if !visited.insert(interface_key.to_owned()) {
            return;
        }
        let Some((extends, members)) = self.interfaces.get(interface_key) else {
            return;
        };
        for ext in extends {
            self.collect_interface_default_methods(ext, visited, out);
        }
        for member in members {
            let ast::InterfaceMemberKind::Method(method) = &member.kind else {
                continue;
            };
            let Some(body) = &method.body else {
                continue;
            };
            out.push(ast::ClassMember {
                span: member.span,
                annotations: Vec::new(),
                kind: ast::ClassMemberKind::Method(ast::ClassMethodDeclaration {
                    span: method.span,
                    modifiers: ast::MemberModifiers::default(),
                    name: method.name.clone(),
                    type_parameters: method.type_parameters.clone(),
                    parameters: method.parameters.clone(),
                    return_type: method.return_type.clone(),
                    body: body.clone(),
                    is_async: method.is_async,
                    is_generator: method.is_generator,
                }),
            });
        }
    }

    pub(in crate::mir::model::lowering) fn class_effective_members(
        &mut self,
        key: &str,
        parent_name: Option<&str>,
        members: &[ast::ClassMember],
        implements: &[ast::TypeNode],
        prefix: Option<&str>,
    ) -> Vec<ast::ClassMember> {
        let mut defaults: Vec<ast::ClassMember> = Vec::new();
        for ty in implements {
            let Some(iface_key) = self.resolve_interface_key(ty, prefix) else {
                continue;
            };
            let mut candidates = Vec::new();
            let mut visited = BTreeSet::new();
            self.collect_interface_default_methods(&iface_key, &mut visited, &mut candidates);
            for candidate in candidates {
                let ast::ClassMemberKind::Method(method) = &candidate.kind else {
                    continue;
                };
                let Some(mname) = member_name_str(&method.name) else {
                    continue;
                };
                let explicit = members.iter().any(|m| match &m.kind {
                    ast::ClassMemberKind::Method(method) => {
                        member_name_str(&method.name).as_deref() == Some(mname.as_str())
                    }
                    _ => false,
                });
                let parent_override = parent_name
                    .and_then(|p| self.classes.get(p))
                    .is_some_and(|layout| layout.methods.contains_key(&mname));
                let already = defaults.iter().any(|m| match &m.kind {
                    ast::ClassMemberKind::Method(method) => {
                        member_name_str(&method.name).as_deref() == Some(mname.as_str())
                    }
                    _ => false,
                });
                if !explicit && !parent_override && !already {
                    defaults.push(candidate);
                }
            }
        }
        let mut combined = members.to_vec();
        combined.extend(defaults);
        self.interface_defaults
            .insert(key.to_owned(), combined.clone());
        combined
    }

    /// Whether a type node names `Iterator.Object` (or the internal `$IteratorObject`).
    #[allow(clippy::only_used_in_recursion)]
    pub(in crate::mir::model::lowering) fn type_node_mentions_iterator_object(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> bool {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                name.name == "$IteratorObject"
                    || self.import_aliases.get(&name.name).is_some_and(|alias| {
                        alias == "$IteratorObject" || alias.ends_with("$Iterator$Object")
                    })
            }
            ast::TypeNodeKind::Qualified { name, .. } => {
                let segments = name
                    .segments
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>();
                segments == ["Iterator", "Object"] || segments == ["$IteratorObject"]
            }
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.type_node_mentions_iterator_object(inner, prefix)
            }
            _ => false,
        }
    }

    pub(in crate::mir::model::lowering) fn preregister_namespace(
        &mut self,
        ns: &ast::NamespaceDeclaration,
        prefix: Option<&str>,
    ) {
        let mut current_key = prefix.map(str::to_owned);
        for segment in &ns.name.segments {
            let next_key = match &current_key {
                Some(p) => format!("{p}${}", segment.name),
                None => segment.name.clone(),
            };
            if let Some(parent_key) = &current_key {
                self.namespaces
                    .entry(parent_key.clone())
                    .or_default()
                    .insert(segment.name.clone(), next_key.clone());
            }
            self.namespaces.entry(next_key.clone()).or_default();
            current_key = Some(next_key);
        }
        let Some(ns_key) = current_key else {
            return;
        };
        for stmt in &ns.body {
            let inner = match &stmt.kind {
                ast::StatementKind::Export(exp) => match &exp.kind {
                    ast::ExportKind::Declaration(d) | ast::ExportKind::DefaultDeclaration(d) => {
                        Some(&**d)
                    }
                    _ => None,
                },
                _ => Some(stmt),
            };
            let Some(inner) = inner else { continue };
            match &inner.kind {
                ast::StatementKind::Function(func) => {
                    let qual = format!("{ns_key}${}", func.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(func.name.name.clone(), qual);
                }
                ast::StatementKind::Variable(var) => {
                    for decl in &var.declarations {
                        if let ast::BindingPattern::Identifier(id) = &decl.pattern {
                            let qual = format!("{ns_key}${}", id.name);
                            self.globals.insert(qual.clone());
                            self.namespaces
                                .entry(ns_key.clone())
                                .or_default()
                                .insert(id.name.clone(), qual);
                        }
                    }
                }
                ast::StatementKind::Enum(decl) => {
                    let qual = format!("{ns_key}${}", decl.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_enum(decl, Some(&ns_key));
                }
                ast::StatementKind::Class(decl) => {
                    let qual = format!("{ns_key}${}", decl.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_class_decl(decl, Some(&ns_key));
                }
                ast::StatementKind::Namespace(nested) => {
                    self.preregister_namespace(nested, Some(&ns_key));
                }
                _ => {}
            }
        }
    }

    pub(in crate::mir::model::lowering) fn register_class_decl(
        &mut self,
        decl: &ast::ClassDeclaration,
        prefix: Option<&str>,
    ) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let parent_name = decl
            .extends
            .as_ref()
            .and_then(|heritage| self.resolve_heritage_class_name(heritage, prefix));
        let members = self.class_effective_members(
            &key,
            parent_name.as_deref(),
            &decl.members,
            &decl.implements,
            prefix,
        );
        let mut iface_ids = Vec::new();
        for ty in &decl.implements {
            if let Some(iface_key) = self.resolve_interface_key(ty, prefix) {
                let mut visited = BTreeSet::new();
                self.collect_interface_ids(&iface_key, &mut visited, &mut iface_ids);
            }
        }
        let type_params = decl
            .type_parameters
            .iter()
            .map(|p| p.name.name.clone())
            .collect();
        let hashable = decl
            .implements
            .iter()
            .any(|ty| self.type_node_mentions_hashable(ty, prefix));
        let iterable_element_kind = self.class_declared_iterable_element_kind(decl);
        let has_iterator_helpers = decl
            .implements
            .iter()
            .any(|ty| self.type_node_mentions_iterator_object(ty, prefix));
        self.register_class_layout(
            &key,
            parent_name,
            &members,
            iface_ids,
            type_params,
            hashable,
            iterable_element_kind,
            has_iterator_helpers,
        );
    }

    /// Infers the element kind a class's iterator protocol yields from its
    /// `keys()`/`next()` return type annotations or implemented interfaces.
    pub(in crate::mir::model::lowering) fn class_declared_iterable_element_kind(
        &self,
        decl: &ast::ClassDeclaration,
    ) -> MirValueKind {
        Self::class_iterable_element_kind(&decl.members, &decl.implements)
    }

    pub(in crate::mir::model::lowering) fn class_iterable_element_kind(
        members: &[ast::ClassMember],
        implements: &[ast::TypeNode],
    ) -> MirValueKind {
        for member in members {
            let ast::ClassMemberKind::Method(method) = &member.kind else {
                continue;
            };
            let Some(name) = member_name_str(&method.name) else {
                continue;
            };
            if !matches!(name.as_str(), "keys" | "next" | "iterator" | "values") {
                continue;
            }
            if let Some(ty) = &method.return_type {
                let kind = iterator_result_element_kind(ty);
                if kind != MirValueKind::Unknown {
                    return kind;
                }
            }
        }
        for ty in implements {
            let kind = iterator_result_element_kind(ty);
            if kind != MirValueKind::Unknown {
                return kind;
            }
        }
        MirValueKind::Unknown
    }

    pub(in crate::mir::model::lowering) fn resolve_heritage_class_name(
        &self,
        heritage: &ast::ClassHeritage,
        prefix: Option<&str>,
    ) -> Option<String> {
        match heritage {
            ast::ClassHeritage::Type(ty) => self.resolve_type_node_class_name(ty, prefix),
            ast::ClassHeritage::Expression(expr) => {
                if let ast::ExpressionKind::Identifier(id) = &expr.kind {
                    if let Some(alias) = self.local_class_ctor_alias(&id.name) {
                        return Some(alias);
                    }
                    if let Some(p) = prefix {
                        let cand = format!("{p}${}", id.name);
                        if self.classes.contains_key(&cand) {
                            return Some(cand);
                        }
                    }
                    if let Some(aliased) = self.import_aliases.get(&id.name) {
                        if self.classes.contains_key(aliased) {
                            return Some(aliased.clone());
                        }
                    }
                    if self.classes.contains_key(&id.name) {
                        return Some(id.name.clone());
                    }
                }
                self.resolve_qualified_name(expr)
                    .filter(|q| self.classes.contains_key(q))
            }
        }
    }

    pub(in crate::mir::model::lowering) fn resolve_type_node_class_name(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> Option<String> {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(p) = prefix {
                    let cand = format!("{p}${}", name.name);
                    if self.classes.contains_key(&cand) {
                        return Some(cand);
                    }
                }
                if let Some(aliased) = self.import_aliases.get(&name.name) {
                    if self.classes.contains_key(aliased) {
                        return Some(aliased.clone());
                    }
                }
                if self.classes.contains_key(&name.name) {
                    return Some(name.name.clone());
                }
                None
            }
            ast::TypeNodeKind::Qualified { name, .. } => {
                let key = self.resolve_entity_name(name);
                if self.classes.contains_key(&key) {
                    Some(key)
                } else if self.type_node_mentions_iterator_object(ty, prefix) {
                    Some("$IteratorObject".to_owned())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn interface_method_names(
        &self,
        interface_key: &str,
        visited: &mut BTreeSet<String>,
        out: &mut Vec<String>,
    ) {
        if !visited.insert(interface_key.to_owned()) {
            return;
        }
        let Some((extends, members)) = self.interfaces.get(interface_key) else {
            return;
        };
        for ext in extends {
            self.interface_method_names(ext, visited, out);
        }
        for member in members {
            if let ast::InterfaceMemberKind::Method(method) = &member.kind {
                if let Some(name) = member_name_str(&method.name) {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
    }

    pub(in crate::mir::model::lowering) fn interface_method_slot(
        &self,
        interface_key: &str,
        method: &str,
    ) -> Option<(usize, MirValueKind, Option<String>)> {
        let iface_id = self.interface_id(interface_key)?;
        for layout in self.classes.values() {
            if !layout.implemented_interfaces.contains(&iface_id) {
                continue;
            }
            if let Some(&(slot, _, ret_kind, ref ret_cls)) = layout.methods.get(method) {
                return Some((slot, ret_kind, ret_cls.clone()));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mir::model::lowering) fn register_class_layout(
        &mut self,
        class_key: &str,
        parent_name: Option<String>,
        members: &[ast::ClassMember],
        iface_ids: Vec<i64>,
        type_params: Vec<String>,
        hashable: bool,
        iterable_element_kind: MirValueKind,
        has_iterator_helpers: bool,
    ) {
        if self.classes.contains_key(class_key) {
            return;
        }
        let class_id = (self.class_order.len() + 1) as i64;
        let parent_hashable = parent_name
            .as_deref()
            .and_then(|p| self.classes.get(p))
            .is_some_and(|layout| layout.hashable);
        let hashable = hashable || parent_hashable;
        let parent_has_iterator_helpers = parent_name
            .as_deref()
            .and_then(|p| self.classes.get(p))
            .is_some_and(|layout| layout.has_iterator_helpers);
        let has_iterator_helpers = has_iterator_helpers || parent_has_iterator_helpers;
        let (
            parent_id,
            mut fields,
            mut field_kinds,
            mut field_classes,
            mut methods,
            mut vtable_methods,
            mut getters,
            mut setters,
            mut implemented_interfaces,
        ) = if let Some(parent_layout) = parent_name
            .as_deref()
            .and_then(|p| self.classes.get(p).cloned())
        {
            (
                parent_layout.class_id,
                parent_layout.fields,
                parent_layout.field_kinds,
                parent_layout.field_classes,
                parent_layout.methods,
                parent_layout.vtable_methods,
                parent_layout.getters,
                parent_layout.setters,
                parent_layout.implemented_interfaces,
            )
        } else {
            (
                0,
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
            )
        };
        for id in iface_ids {
            if !implemented_interfaces.contains(&id) {
                implemented_interfaces.push(id);
            }
        }

        // Reserve vtable slots for interface methods in a deterministic order
        // (sorted interface ids, base interfaces first) before laying out the
        // class's own members, so interface-typed dispatch lands on the same
        // slot for every implementing class.
        let declared_instance_methods: BTreeSet<String> = members
            .iter()
            .filter_map(|member| match &member.kind {
                ast::ClassMemberKind::Method(method) if !method.modifiers.is_static => {
                    member_name_str(&method.name)
                }
                _ => None,
            })
            .collect();
        let mut sorted_ifaces = implemented_interfaces.clone();
        sorted_ifaces.sort_unstable();
        for iface_id in sorted_ifaces {
            let Some(iface_key) = self
                .interface_order
                .get((iface_id - 1).max(0) as usize)
                .cloned()
            else {
                continue;
            };
            let mut names = Vec::new();
            let mut visited = BTreeSet::new();
            self.interface_method_names(&iface_key, &mut visited, &mut names);
            for mname in names {
                if methods.contains_key(&mname) || !declared_instance_methods.contains(&mname) {
                    continue;
                }
                let slot = vtable_methods.len();
                let placeholder = format!("{class_key}${mname}");
                vtable_methods.push(placeholder.clone());
                methods.insert(mname, (slot, placeholder, MirValueKind::Unknown, None));
            }
        }

        let mut static_fields = BTreeMap::new();
        let mut static_methods = BTreeMap::new();
        let mut static_getters = BTreeMap::new();
        let mut static_setters = BTreeMap::new();

        for member in members {
            match &member.kind {
                ast::ClassMemberKind::Field(field) => {
                    let Some(fname) = member_name_str(&field.name) else {
                        continue;
                    };
                    if field.modifiers.is_static {
                        let global_name = format!("{class_key}$static${fname}");
                        self.globals.insert(global_name.clone());
                        if let Some(ty) = &field.type_node {
                            let kind = value_kind_from_type_node(ty);
                            if kind != MirValueKind::Unknown {
                                self.local_value_kinds.insert(global_name.clone(), kind);
                            }
                        }
                        static_fields.insert(fname, global_name);
                    } else if !fields.contains_key(&fname) {
                        let slot = fields.len();
                        fields.insert(fname.clone(), slot);
                        if let Some(ty) = &field.type_node {
                            let kind = value_kind_from_type_node(ty);
                            if kind != MirValueKind::Unknown {
                                field_kinds.insert(fname.clone(), kind);
                            }
                            if let Some(cls) = self.resolve_type_node_class_name(ty, None) {
                                field_classes.insert(fname, cls);
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Constructor(ctor) => {
                    for param in &ctor.parameters {
                        if !param.modifiers.is_empty() {
                            if let ast::BindingPattern::Identifier(id) = &param.pattern {
                                if !fields.contains_key(&id.name) {
                                    let slot = fields.len();
                                    fields.insert(id.name.clone(), slot);
                                    if let Some(ty) = &param.type_node {
                                        let kind = value_kind_from_type_node(ty);
                                        if kind != MirValueKind::Unknown {
                                            field_kinds.insert(id.name.clone(), kind);
                                        }
                                        if let Some(cls) =
                                            self.resolve_type_node_class_name(ty, None)
                                        {
                                            field_classes.insert(id.name.clone(), cls);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Method(method) => {
                    let Some(mname) = member_name_str(&method.name) else {
                        continue;
                    };
                    let ret_kind = method
                        .return_type
                        .as_ref()
                        .map(value_kind_from_type_node)
                        .unwrap_or(MirValueKind::Unknown);
                    let ret_class = method
                        .return_type
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    if method.modifiers.is_static {
                        let fn_name = format!("{class_key}$static${mname}");
                        if ret_kind != MirValueKind::Unknown {
                            self.function_return_kinds.insert(fn_name.clone(), ret_kind);
                        }
                        if let Some(cls) = ret_class {
                            self.function_return_classes.insert(fn_name.clone(), cls);
                        }
                        static_methods.insert(mname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}${mname}");
                        if let Some(&(existing_slot, _, _, _)) = methods.get(&mname) {
                            vtable_methods[existing_slot] = fn_name.clone();
                            methods.insert(mname, (existing_slot, fn_name, ret_kind, ret_class));
                        } else {
                            let slot = match has_iterator_helpers
                                .then(|| iterator_protocol_slot(&mname))
                                .flatten()
                            {
                                Some(canonical) => {
                                    while vtable_methods.len() <= canonical {
                                        let placeholder =
                                            format!("{class_key}$__unused{}", vtable_methods.len());
                                        vtable_methods.push(placeholder);
                                    }
                                    canonical
                                }
                                None => vtable_methods.len(),
                            };
                            if slot < vtable_methods.len() {
                                vtable_methods[slot] = fn_name.clone();
                            } else {
                                vtable_methods.push(fn_name.clone());
                            }
                            methods.insert(mname, (slot, fn_name, ret_kind, ret_class));
                        }
                    }
                }
                ast::ClassMemberKind::Getter(getter) => {
                    let Some(gname) = member_name_str(&getter.name) else {
                        continue;
                    };
                    let ret_kind = getter
                        .return_type
                        .as_ref()
                        .map(value_kind_from_type_node)
                        .unwrap_or(MirValueKind::Unknown);
                    let ret_class = getter
                        .return_type
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    if getter.modifiers.is_static {
                        let fn_name = format!("{class_key}$static$get${gname}");
                        if ret_kind != MirValueKind::Unknown {
                            self.function_return_kinds.insert(fn_name.clone(), ret_kind);
                        }
                        if let Some(cls) = ret_class {
                            self.function_return_classes.insert(fn_name.clone(), cls);
                        }
                        static_getters.insert(gname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}$get${gname}");
                        if let Some(&(existing_slot, _, _)) = getters.get(&gname) {
                            vtable_methods[existing_slot] = fn_name;
                            getters.insert(gname, (existing_slot, ret_kind, ret_class));
                        } else {
                            let slot = vtable_methods.len();
                            vtable_methods.push(fn_name);
                            getters.insert(gname, (slot, ret_kind, ret_class));
                        }
                    }
                }
                ast::ClassMemberKind::Setter(setter) => {
                    let Some(sname) = member_name_str(&setter.name) else {
                        continue;
                    };
                    if setter.modifiers.is_static {
                        let fn_name = format!("{class_key}$static$set${sname}");
                        static_setters.insert(sname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}$set${sname}");
                        if let Some(&existing_slot) = setters.get(&sname) {
                            vtable_methods[existing_slot] = fn_name;
                        } else {
                            let slot = vtable_methods.len();
                            vtable_methods.push(fn_name);
                            setters.insert(sname, slot);
                        }
                    }
                }
                ast::ClassMemberKind::IndexSignature(_) | ast::ClassMemberKind::StaticBlock(_) => {}
            }
        }

        let ctor_fn = format!("{class_key}$ctor");
        self.class_order.push(class_key.to_owned());
        self.classes.insert(
            class_key.to_owned(),
            ClassLayout {
                class_id,
                name: class_key.to_owned(),
                parent_name,
                parent_id,
                fields,
                field_kinds,
                field_classes,
                methods,
                vtable_methods,
                getters,
                setters,
                static_fields,
                static_methods,
                static_getters,
                static_setters,
                ctor_fn,
                implemented_interfaces,
                type_params,
                hashable,
                iterable_element_kind,
                has_iterator_helpers,
            },
        );
    }
}
