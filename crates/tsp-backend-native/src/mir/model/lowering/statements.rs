//! Statement, import, variable, and disposal lowering.

use super::*;

impl MirBuilder {
    pub(in crate::mir::model::lowering) fn lower_statements(
        &mut self,
        statements: &[ast::Statement],
    ) -> Vec<MirStatement> {
        self.using_scopes.push(Vec::new());
        let mut out = self.lower_statement_sequence(statements);
        let depth = self.using_scopes.len() - 1;
        if !self.in_generator {
            self.emit_using_disposals_from(depth, &mut out);
        }
        self.using_scopes.pop();
        out
    }

    /// Lowers a statement sequence within the current block scope. Inside a
    /// generator body, a `using` declaration wraps the remainder of the block
    /// in a `try/finally` so that disposal also runs when the generator is
    /// suspended and externally disposed.
    pub(in crate::mir::model::lowering) fn lower_statement_sequence(
        &mut self,
        statements: &[ast::Statement],
    ) -> Vec<MirStatement> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < statements.len() {
            let statement = &statements[index];
            index += 1;
            if is_compile_time_statement(statement) {
                continue;
            }
            if self.in_generator {
                if let ast::StatementKind::Using(using_stmt) = &statement.kind {
                    let scope_index = self.using_scopes.len() - 1;
                    let before = self.using_scopes[scope_index].len();
                    let mut nested = Vec::new();
                    self.lower_using_statement(using_stmt, &mut nested);
                    let entries: Vec<(String, Option<String>, bool)> =
                        self.using_scopes[scope_index][before..].to_vec();
                    let rest = self.lower_statement_sequence(&statements[index..]);
                    let mut finally_body = Vec::new();
                    self.emit_using_disposals_entries(&entries, &mut finally_body);
                    out.extend(nested);
                    out.push(MirStatement::Try {
                        body: rest,
                        catches: Vec::new(),
                        finally_body: Some(finally_body),
                    });
                    break;
                }
            }
            let mut nested = Vec::new();
            match &statement.kind {
                ast::StatementKind::Import(import) => self.lower_import(import, &statement.span),
                ast::StatementKind::Export(export) => {
                    self.lower_export(export, &mut nested);
                }
                ast::StatementKind::Variable(variable) => {
                    if self.in_generator
                        && variable.declarations.len() == 1
                        && matches!(
                            variable.declarations[0].pattern,
                            ast::BindingPattern::Identifier(_)
                        )
                        && matches!(
                            variable.declarations[0]
                                .initializer
                                .as_ref()
                                .map(|e| &e.kind),
                            Some(ast::ExpressionKind::Yield(_))
                        )
                    {
                        let declarator = &variable.declarations[0];
                        let ast::BindingPattern::Identifier(identifier) = &declarator.pattern
                        else {
                            unreachable!()
                        };
                        let Some(ast::ExpressionKind::Yield(yield_expr)) =
                            declarator.initializer.as_ref().map(|e| &e.kind)
                        else {
                            unreachable!()
                        };
                        nested.extend(self.lower_generator_yield(yield_expr));
                        let name = self.qual_name(&identifier.name);
                        let mutable = matches!(variable.kind, ast::VariableKind::Let);
                        let undef =
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                        nested.push(MirStatement::Let {
                            name: name.clone(),
                            initializer: Some(undef),
                            mutable,
                        });
                        self.declare_local(name, LocalKind::Mutable);
                    } else {
                        self.lower_variable_statement(variable, &statement.span, &mut nested)
                    }
                }
                ast::StatementKind::Using(using_stmt) => {
                    self.lower_using_statement(using_stmt, &mut nested);
                }
                ast::StatementKind::Function(function) => {
                    self.lower_function(function, &mut nested)
                }
                ast::StatementKind::Class(decl) => {
                    let key = self.qual_name(&decl.name.name);
                    let members = self
                        .interface_defaults
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| decl.members.clone());
                    self.lower_class(&key, &members, &decl.span, &mut nested);
                }
                ast::StatementKind::Enum(_) | ast::StatementKind::Interface(_) => {}
                ast::StatementKind::Namespace(ns) => {
                    self.lower_namespace(ns, &mut nested);
                }
                ast::StatementKind::If(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let then_branch =
                        self.lower_statements(std::slice::from_ref(&statement.then_branch));
                    let else_branch = statement
                        .else_branch
                        .as_ref()
                        .map(|branch| self.lower_statements(std::slice::from_ref(branch)));
                    nested.push(MirStatement::If {
                        condition,
                        then_branch,
                        else_branch,
                    });
                }
                ast::StatementKind::While(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    self.loop_using_depths.push(self.using_scopes.len());
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    self.loop_using_depths.pop();
                    nested.push(MirStatement::While { condition, body });
                }
                ast::StatementKind::DoWhile(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    self.loop_using_depths.push(self.using_scopes.len());
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    self.loop_using_depths.pop();
                    nested.push(MirStatement::DoWhile { condition, body });
                }
                ast::StatementKind::For(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::ForOf(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for_of(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::ForIn(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for_in(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::Break(_) => {
                    if !self.in_generator {
                        if let Some(&depth) = self.loop_using_depths.last() {
                            self.emit_using_disposals_from(depth, &mut nested);
                        }
                    }
                    nested.push(MirStatement::Break);
                }
                ast::StatementKind::Continue(_) => {
                    if !self.in_generator {
                        if let Some(&depth) = self.loop_using_depths.last() {
                            self.emit_using_disposals_from(depth, &mut nested);
                        }
                    }
                    nested.push(MirStatement::Continue);
                }
                ast::StatementKind::Expression(statement) => {
                    if self.options.omit_expression_statements {
                        continue;
                    }
                    if self.in_generator && self.match_block_depth == 0 {
                        if let ast::ExpressionKind::Yield(yield_expr) = &statement.expression.kind {
                            let stmts = self.lower_generator_yield(yield_expr);
                            nested.extend(stmts);
                            out.extend(nested);
                            continue;
                        }
                    }
                    if self.match_block_depth > 0 {
                        if let ast::ExpressionKind::Yield(yield_expr) = &statement.expression.kind {
                            if !yield_expr.delegate {
                                let value = match &yield_expr.argument {
                                    Some(arg) => self.lower_expression(arg),
                                    None => self.expression_id(MirExpression::Literal(
                                        MirLiteral::Undefined,
                                    )),
                                };
                                nested.push(MirStatement::MatchYield { value });
                                out.extend(nested);
                                continue;
                            }
                        }
                    }
                    let mut lowered = false;
                    if let ast::ExpressionKind::Assignment {
                        target,
                        operator: AssignmentOperator::Assign,
                        value,
                    } = &statement.expression.kind
                    {
                        if let Some(target_statement) = self.lower_assignment_target(target) {
                            let value = self.lower_expression(value);
                            let value_kind = self.infer_expr_value_kind(value);
                            if let MirTarget::Local { name } = &target_statement {
                                self.update_local_value_kind(name, value_kind);
                                // Reassigning a local to a new array literal
                                // refreshes its recorded element kinds; any
                                // other value clears them, because a stale
                                // element-kind table would misdescribe later
                                // index reads of the overwritten local.
                                if let MirTarget::Local { name } = &target_statement {
                                    let element_kinds = match self.expression(value) {
                                        MirExpression::ArrayLiteral { element_kinds, .. }
                                            if value_kind == MirValueKind::Array =>
                                        {
                                            Some(element_kinds.clone())
                                        }
                                        _ => None,
                                    };
                                    self.update_local_array_element_kinds(name, element_kinds);
                                }
                            }
                            nested.push(MirStatement::Assign {
                                target: target_statement,
                                value,
                            });
                            lowered = true;
                        }
                    }
                    if !lowered {
                        let expression = self.lower_expression(&statement.expression);
                        nested.push(MirStatement::Expression { expression });
                    }
                }
                ast::StatementKind::Return(statement) => {
                    let has_usings = !self.in_generator
                        && self.using_scopes[self.fn_using_depth..]
                            .iter()
                            .any(|s| !s.is_empty());
                    if has_usings {
                        let value = statement
                            .argument
                            .as_ref()
                            .map(|argument| self.lower_expression(argument));
                        let ret_val = value.map(|expr| {
                            let tmp = format!("$ret_{}", self.destructure_counter);
                            self.destructure_counter += 1;
                            self.declare_local_from_expression(
                                tmp.clone(),
                                expr,
                                LocalKind::Mutable,
                            );
                            nested.push(MirStatement::Let {
                                name: tmp.clone(),
                                initializer: Some(expr),
                                mutable: false,
                            });
                            self.expression_id(MirExpression::Local { name: tmp })
                        });
                        self.emit_using_disposals_from(self.fn_using_depth, &mut nested);
                        nested.push(MirStatement::Return { value: ret_val });
                    } else {
                        let value = statement
                            .argument
                            .as_ref()
                            .map(|argument| self.lower_expression(argument));
                        nested.push(MirStatement::Return { value });
                    }
                }
                ast::StatementKind::Try(try_stmt) => {
                    self.lower_try_statement(try_stmt, &mut nested);
                }
                ast::StatementKind::Block(block) => {
                    let lowered = self.lower_statements(&block.statements);
                    nested.extend(lowered);
                }
                ast::StatementKind::Empty => {}
                other => {
                    let _ = other;
                    self.diagnose(
                        &statement.span,
                        format!("该语句（`{}`）", statement_kind_name(other)),
                    );
                }
            }
            out.extend(nested);
        }
        out
    }

    /// Lowers an export declaration. Only a plain exported declaration
    /// (function or variable) is representable in the native subset; anything
    /// else produces a diagnostic.
    pub(in crate::mir::model::lowering) fn lower_export(
        &mut self,
        export: &ast::ExportDeclaration,
        out: &mut Vec<MirStatement>,
    ) {
        match &export.kind {
            ast::ExportKind::Declaration(inner) | ast::ExportKind::DefaultDeclaration(inner) => {
                out.extend(self.lower_statements(std::slice::from_ref(inner)));
            }
            ast::ExportKind::DefaultExpression(expr) => {
                let value = self.lower_expression(expr);
                if let Some(prefix) = &self.namespace_prefix {
                    let default_global = format!("{prefix}$default");
                    if self.globals.contains(&default_global) {
                        let kind = self.infer_expr_value_kind(value);
                        if kind != MirValueKind::Unknown {
                            self.local_value_kinds.insert(default_global.clone(), kind);
                        }
                        if let Some(cls) = self.expr_class_name(value) {
                            self.global_class_names.insert(default_global.clone(), cls);
                        }
                        out.push(MirStatement::Let {
                            name: default_global,
                            initializer: Some(value),
                            mutable: false,
                        });
                        return;
                    }
                }
                out.push(MirStatement::Expression { expression: value });
            }
            ast::ExportKind::Named {
                is_type_only: true, ..
            }
            | ast::ExportKind::All {
                is_type_only: true, ..
            } => {}
            ast::ExportKind::Named {
                is_type_only: false,
                source: None,
                ..
            } => {}
            // Re-exports of compile-time-only modules are erased, and
            // re-exports from relative modules are resolved by the module
            // graph.
            ast::ExportKind::Named {
                is_type_only: false,
                source: Some(src),
                ..
            }
            | ast::ExportKind::All {
                is_type_only: false,
                source: src,
                ..
            } if is_compile_time_only_std_module(&src.value)
                || crate::modules::is_relative_specifier(&src.value) => {}
            ast::ExportKind::Named {
                is_type_only: false,
                source: Some(src),
                ..
            }
            | ast::ExportKind::All {
                is_type_only: false,
                source: src,
                ..
            } if self.current_module_imports.contains_key(&src.value) => {}
            other => {
                let _ = other;
                self.diagnose(&export.span, "该导出声明");
            }
        }
    }

    pub(in crate::mir::model::lowering) fn lower_import(
        &mut self,
        import: &ast::ImportDeclaration,
        span: &Span,
    ) {
        if import.is_type_only {
            return;
        }
        // Ignore pure type-only specifier lists (`import { type Foo } from ...`).
        if import.default_import.is_none()
            && import.namespace_import.is_none()
            && !import.named_imports.is_empty()
            && import.named_imports.iter().all(|s| s.is_type_only)
        {
            return;
        }
        // `std/ast` and `std/types` are compile-time-only standard
        // library modules (spec 1.13.4 / 1.13.5): they expose the compiler
        // AST surface and pure type contracts, so importing them never
        // produces a runtime binding. The import is erased instead of being
        // reported as unsupported.
        if is_compile_time_only_std_module(&import.source.value) {
            return;
        }
        // Relative module imports are resolved during multi-module graph lowering.
        if self
            .current_module_imports
            .contains_key(&import.source.value)
        {
            return;
        }
        // A relative import that only binds compile-time declarations (macros,
        // annotations, interfaces or types) is erased: importing a macro must
        // not require the target module at runtime.
        if self
            .current_compile_time_imports
            .contains(&import.source.value)
        {
            return;
        }
        if let Some(ns) = &import.namespace_import {
            let module = import.source.value.clone();
            if module.starts_with("std") {
                if module == "std/encoding" {
                    self.register_json_value_enum("JsonValue");
                }
                self.stdlib_namespaces.insert(ns.name.clone(), module);
                return;
            }
            self.diagnose(span, "仅支持具名导入");
            return;
        }
        if import.source.value == "std/async" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                let local = specifier.local.as_ref().unwrap_or(imported);
                match imported.name.as_str() {
                    "Promise" => {
                        self.promise_aliases.insert(local.name.clone());
                    }
                    "AbortController" => {
                        self.abort_controller_aliases.insert(local.name.clone());
                    }
                    "AbortSignal" => {
                        self.abort_signal_aliases.insert(local.name.clone());
                    }
                    "SettleMode" => {
                        let values = BTreeMap::from([
                            ("FailFast".to_owned(), MirLiteral::Int(0)),
                            ("AllSettled".to_owned(), MirLiteral::Int(1)),
                        ]);
                        self.const_enums.insert(local.name.clone(), values);
                    }
                    "Timer" => {
                        self.timer_aliases.insert(local.name.clone());
                    }
                    _ => {}
                }
            }
            return;
        }
        if import.source.value == "std/operator" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                if imported.name == "Ordering" {
                    let local = specifier.local.as_ref().unwrap_or(imported);
                    let mut values = BTreeMap::new();
                    values.insert("Less".to_owned(), MirLiteral::Int(0));
                    values.insert("Equal".to_owned(), MirLiteral::Int(1));
                    values.insert("Greater".to_owned(), MirLiteral::Int(2));
                    values.insert("Unordered".to_owned(), MirLiteral::Int(3));
                    self.const_enums.insert(local.name.clone(), values);
                }
            }
            return;
        }
        if import.source.value == "std/time" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                let local = specifier.local.as_ref().unwrap_or(imported);
                match imported.name.as_str() {
                    "Month" => {
                        let values = BTreeMap::from([
                            ("January".to_owned(), MirLiteral::Int(1)),
                            ("February".to_owned(), MirLiteral::Int(2)),
                            ("March".to_owned(), MirLiteral::Int(3)),
                            ("April".to_owned(), MirLiteral::Int(4)),
                            ("May".to_owned(), MirLiteral::Int(5)),
                            ("June".to_owned(), MirLiteral::Int(6)),
                            ("July".to_owned(), MirLiteral::Int(7)),
                            ("August".to_owned(), MirLiteral::Int(8)),
                            ("September".to_owned(), MirLiteral::Int(9)),
                            ("October".to_owned(), MirLiteral::Int(10)),
                            ("November".to_owned(), MirLiteral::Int(11)),
                            ("December".to_owned(), MirLiteral::Int(12)),
                        ]);
                        self.const_enums.insert(local.name.clone(), values);
                    }
                    "Weekday" => {
                        let values = BTreeMap::from([
                            ("Monday".to_owned(), MirLiteral::Int(1)),
                            ("Tuesday".to_owned(), MirLiteral::Int(2)),
                            ("Wednesday".to_owned(), MirLiteral::Int(3)),
                            ("Thursday".to_owned(), MirLiteral::Int(4)),
                            ("Friday".to_owned(), MirLiteral::Int(5)),
                            ("Saturday".to_owned(), MirLiteral::Int(6)),
                            ("Sunday".to_owned(), MirLiteral::Int(7)),
                        ]);
                        self.const_enums.insert(local.name.clone(), values);
                    }
                    "Date" => {
                        self.stdlib_aliases
                            .insert(local.name.clone(), "Date".to_owned());
                    }
                    other => {
                        self.stdlib_aliases
                            .insert(local.name.clone(), other.to_owned());
                    }
                }
            }
            return;
        }
        if import.source.value == "std/encoding" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                let local = specifier.local.as_ref().unwrap_or(imported);
                if imported.name == "JsonValue" {
                    self.register_json_value_enum(&local.name);
                } else {
                    self.stdlib_aliases
                        .insert(local.name.clone(), imported.name.clone());
                }
            }
            return;
        }
        let module = import.source.value.clone();
        if !matches!(
            module.as_str(),
            "std"
                | "std/prelude"
                | "std/memory"
                | "std/collections"
                | "std/process"
                | "std/math"
                | "std/encoding"
        ) {
            self.diagnose(
                span,
                format!("仅支持从标准库模块导入（当前接收 `{}`）", module),
            );
            return;
        }
        if import.named_imports.is_empty() {
            return;
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported = match specifier.imported.as_identifier() {
                Some(identifier) => identifier,
                None => {
                    self.diagnose(&specifier.span, "仅支持简单名称导入");
                    continue;
                }
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.stdlib_aliases
                .insert(local.name.clone(), imported.name.clone());
        }
    }

    pub(in crate::mir::model::lowering) fn lower_variable_statement(
        &mut self,
        variable: &ast::VariableStatement,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        for declarator in &variable.declarations {
            let mutable = matches!(variable.kind, ast::VariableKind::Let);
            let initializer: Option<&ast::Expression> = declarator.initializer.as_ref();
            let lowered_initializer = match initializer {
                Some(initializer) => Some(self.lower_expression(initializer)),
                None => {
                    if matches!(variable.kind, ast::VariableKind::Const) {
                        self.diagnose(span, "没有初始化器的 `const` 声明");
                    }
                    None
                }
            };
            let annotated_kind = declarator
                .type_node
                .as_ref()
                .map(value_kind_from_type_node)
                .filter(|kind| *kind != MirValueKind::Unknown);
            if let (Some(initializer), Some(target_kind)) = (lowered_initializer, annotated_kind) {
                self.adapt_numeric_literal(initializer, target_kind);
            }
            match &declarator.pattern {
                ast::BindingPattern::Identifier(identifier) => {
                    let bound_name = self.qual_name(&identifier.name);
                    let annotated_class = declarator
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    let annotated_interface = declarator
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.resolve_interface_key(ty, None));
                    let annotated_stdkind = declarator
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.readonly_collection_kind(ty));
                    let ctor_alias = initializer.and_then(|init| match &init.kind {
                        ast::ExpressionKind::Class(cls_expr) => {
                            let cls_key = cls_expr
                                .name
                                .as_ref()
                                .map(|id| id.name.clone())
                                .unwrap_or_else(|| format!("$class_{}", self.class_order.len()));
                            Some(cls_key)
                        }
                        _ => None,
                    });
                    if let Some(initializer) = lowered_initializer {
                        out.push(MirStatement::Let {
                            name: bound_name.clone(),
                            initializer: Some(initializer),
                            mutable,
                        });
                        if let MirExpression::MakeClosure { function, captures } =
                            self.expression(initializer)
                        {
                            if captures.is_empty() {
                                self.function_aliases
                                    .insert(bound_name.clone(), function.clone());
                            }
                        }
                        if let Some(sk) = self
                            .stdlib_expr_kinds
                            .get(&initializer.0)
                            .copied()
                            .or(annotated_stdkind)
                        {
                            self.stdlib_var_kinds.insert(bound_name.clone(), sk);
                        }
                        self.declare_local_from_expression(
                            bound_name.clone(),
                            initializer,
                            LocalKind::Mutable,
                        );
                        if let Some(kind) = annotated_kind {
                            self.update_local_value_kind(&bound_name, kind);
                        }
                        if let Some(cls) = annotated_class {
                            self.update_local_class_name(&bound_name, Some(cls));
                        }
                        if let Some(iface) = annotated_interface {
                            self.update_local_interface_name(&bound_name, Some(iface));
                        }
                        if let Some(alias) = ctor_alias {
                            self.update_local_class_ctor_alias(&bound_name, Some(alias));
                        }
                    } else {
                        out.push(MirStatement::Let {
                            name: bound_name.clone(),
                            initializer: None,
                            mutable,
                        });
                        self.declare_local(bound_name.clone(), LocalKind::Mutable);
                        if let Some(sk) = annotated_stdkind {
                            self.stdlib_var_kinds.insert(bound_name.clone(), sk);
                        }
                        if let Some(cls) = annotated_class {
                            self.update_local_class_name(&bound_name, Some(cls));
                        }
                        if let Some(iface) = annotated_interface {
                            self.update_local_interface_name(&bound_name, Some(iface));
                        }
                    }
                }
                ast::BindingPattern::Array(pattern) => {
                    let Some(initializer) = lowered_initializer else {
                        self.diagnose(&declarator.span, "没有初始化器的数组解构声明");
                        return;
                    };
                    self.lower_array_destructuring(pattern, initializer, mutable, out);
                }
            }
        }
    }

    pub(in crate::mir::model::lowering) fn adapt_numeric_literal(
        &mut self,
        id: MirExprId,
        target_kind: MirValueKind,
    ) {
        if target_kind != MirValueKind::Float {
            return;
        }
        let MirExpression::Literal(MirLiteral::Int(value)) = self.expression(id).clone() else {
            return;
        };
        self.expressions[id.0] = MirExpression::Literal(MirLiteral::Float(value as f64));
        self.expression_value_kinds[id.0] = MirValueKind::Float;
    }

    /// Lowers `let [a, b = 2, ...rest] = init` into plain index reads and, for
    /// the rest element, a slice of the source array. The initializer is
    /// evaluated exactly once into an internal temporary local; every element
    /// read goes through the bounds-checked `_tsp_array_index` helper, so an
    /// element past the end of the source binds to zero (`undefined`), and a
    /// rest element over the end yields an empty array instead of reading
    /// out-of-bounds memory.
    pub(in crate::mir::model::lowering) fn lower_array_destructuring(
        &mut self,
        pattern: &ast::ArrayBindingPattern,
        initializer: MirExprId,
        mutable: bool,
        out: &mut Vec<MirStatement>,
    ) {
        // The initializer is evaluated once and cached in an internal local so
        // side effects in it are not repeated per element. The name starts
        // with `$`, which only this path ever introduces as a local, so it
        // cannot collide with a user identifier. Each call takes a fresh
        // suffix so a nested `let [[a], [b]] = ...` binds its inner source to
        // a distinct slot instead of overwriting the outer source, which would
        // otherwise leave later element reads dereferencing a sub-array.
        let index = self.destructure_counter;
        self.destructure_counter += 1;
        let source = format!("$destructure_source_{index}");
        self.declare_local_with_kind(source.clone(), LocalKind::Mutable, MirValueKind::Array);
        out.push(MirStatement::Let {
            name: source.clone(),
            initializer: Some(initializer),
            mutable,
        });

        let mut next_index: i64 = 0;
        for element in &pattern.elements {
            match element {
                ast::ArrayBindingElement::Hole(_) => {
                    next_index += 1;
                }
                ast::ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    let index = next_index;
                    next_index += 1;
                    let object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let index = self.expression_id(MirExpression::Literal(MirLiteral::Int(index)));
                    let len_object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let len = self.expression_id(MirExpression::Member {
                        object: len_object,
                        property: "length".to_owned(),
                    });
                    let in_bounds = self.expression_id(MirExpression::Binary {
                        op: "<".to_owned(),
                        left: index,
                        right: len,
                    });
                    let in_range_read = self.expression_id(MirExpression::Index { object, index });
                    let missing = self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                    let read = self.expression_id(MirExpression::Conditional {
                        condition: in_bounds,
                        when_true: in_range_read,
                        when_false: missing,
                    });
                    // An out-of-range read yields zero (undefined); a default
                    // value only applies when the element is missing, which is
                    // exactly the `??` test against zero.
                    let value = match default_value {
                        Some(default) => {
                            let default = self.lower_expression(default);
                            self.expression_id(MirExpression::ShortCircuit {
                                op: "??".to_owned(),
                                left: read,
                                right: default,
                            })
                        }
                        None => read,
                    };
                    self.lower_binding_pattern(pattern, value, mutable, out);
                }
                ast::ArrayBindingElement::Rest(rest) => {
                    // The native array layout is `{ i64 length; i64 elements[] }`,
                    // so the element count of a suffix slice is computed from the
                    // length header: `count = max(0, length - start)`. A negative
                    // index is rejected by `_tsp_array_index` (returns zero), but
                    // the length arithmetic must clamp it too so `start` beyond
                    // the end yields an empty array instead of a huge copy.
                    let start =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(next_index)));
                    let source_local = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let length_member = self.expression_id(MirExpression::Member {
                        object: source_local,
                        property: "length".to_owned(),
                    });
                    let length_minus_start = self.expression_id(MirExpression::Binary {
                        op: "-".to_owned(),
                        left: length_member,
                        right: start,
                    });
                    // The subtraction clamps at zero through the runtime word
                    // comparison in `??`-free arithmetic: a negative difference
                    // would corrupt the copy, so `max(0, ..)` goes through an
                    // explicit conditional instead.
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                    let negative = self.expression_id(MirExpression::Binary {
                        op: "<".to_owned(),
                        left: length_minus_start,
                        right: zero,
                    });
                    let count = self.expression_id(MirExpression::Conditional {
                        condition: negative,
                        when_true: zero,
                        when_false: length_minus_start,
                    });
                    let object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let callee = self.expression_id(MirExpression::Member {
                        object,
                        property: "__slice__".to_owned(),
                    });
                    let slice = self.expression_id(MirExpression::Call {
                        callee,
                        args: vec![start, count],
                    });
                    self.lower_binding_pattern(&rest.pattern, slice, mutable, out);
                }
            }
        }
    }

    /// Binds one already-evaluated value to a (possibly nested) binding
    /// pattern. Array patterns recurse through [`Self::lower_array_destructuring`].
    pub(in crate::mir::model::lowering) fn lower_binding_pattern(
        &mut self,
        pattern: &ast::BindingPattern,
        value: MirExprId,
        mutable: bool,
        out: &mut Vec<MirStatement>,
    ) {
        match pattern {
            ast::BindingPattern::Identifier(identifier) => {
                let qual = self.qual_name(&identifier.name);
                let bound_name = if self.globals.contains(&qual) {
                    qual
                } else {
                    identifier.name.clone()
                };
                out.push(MirStatement::Let {
                    name: bound_name.clone(),
                    initializer: Some(value),
                    mutable,
                });
                self.declare_local_from_expression(bound_name, value, LocalKind::Mutable);
            }
            ast::BindingPattern::Array(nested) => {
                self.lower_array_destructuring(nested, value, mutable, out);
            }
        }
    }

    /// Declares a local bound to `initializer` and records both its value
    /// kind and (when the initializer is an array literal) the static element
    /// kinds of that literal, so later `Index` reads of the local can infer
    /// the kind of the element they yield.
    pub(in crate::mir::model::lowering) fn declare_local_from_expression(
        &mut self,
        name: String,
        initializer: MirExprId,
        kind: LocalKind,
    ) {
        let value_kind = self.infer_expr_value_kind(initializer);
        let element_kinds = match self.expression(initializer) {
            MirExpression::ArrayLiteral { element_kinds, .. }
                if value_kind == MirValueKind::Array =>
            {
                Some(element_kinds.clone())
            }
            _ => None,
        };
        let class_name = self.expr_class_name(initializer);
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: element_kinds,
            class_name,
            class_ctor_alias: None,
            interface_name: None,
        });
    }

    pub(in crate::mir::model::lowering) fn lower_try_statement(
        &mut self,
        try_stmt: &ast::TryStatement,
        out: &mut Vec<MirStatement>,
    ) {
        let body = self.lower_statements(&try_stmt.body.statements);
        let mut catches = Vec::with_capacity(try_stmt.catch_clauses.len());
        for clause in &try_stmt.catch_clauses {
            let scope_depth = self.locals.len();
            let mut binding = None;
            let mut test_class_ids = Vec::new();
            let mut guard = None;
            if let Some(param) = &clause.parameter {
                let name = param.name.name.clone();
                let mut class_names = Vec::new();
                if let Some(pat) = &param.pattern {
                    self.collect_catch_classes_from_pattern(pat, &mut class_names);
                } else if let Some(ty) = &param.type_node {
                    self.collect_catch_classes_from_type(ty, &mut class_names);
                }
                for cname in &class_names {
                    if let Some(layout) = self.classes.get(cname) {
                        if !test_class_ids.contains(&layout.class_id) {
                            test_class_ids.push(layout.class_id);
                        }
                    }
                }
                let binding_class = if class_names.len() == 1 {
                    Some(class_names[0].clone())
                } else if class_names.len() > 1 {
                    self.common_ancestor_class(&class_names)
                } else {
                    Some("Error".to_owned())
                };
                self.declare_local(name.clone(), LocalKind::Mutable);
                self.update_local_class_name(&name, binding_class);
                binding = Some(name);
                if let Some(g) = &param.guard {
                    guard = Some(self.lower_expression(g));
                }
            }
            let catch_body = self.lower_statements(&clause.body.statements);
            self.locals.truncate(scope_depth);
            catches.push(MirCatchClause {
                binding,
                test_class_ids,
                guard,
                body: catch_body,
            });
        }
        let finally_body = try_stmt
            .finally_body
            .as_ref()
            .map(|b| self.lower_statements(&b.statements));
        out.push(MirStatement::Try {
            body,
            catches,
            finally_body,
        });
    }

    pub(in crate::mir::model::lowering) fn collect_catch_classes_from_type(
        &self,
        ty: &ast::TypeNode,
        out: &mut Vec<String>,
    ) {
        match &ty.kind {
            ast::TypeNodeKind::Union(members) => {
                for t in members {
                    self.collect_catch_classes_from_type(t, out);
                }
            }
            ast::TypeNodeKind::Parenthesized(inner) => {
                self.collect_catch_classes_from_type(inner, out);
            }
            _ => {
                if let Some(cls) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    if !out.contains(&cls) {
                        out.push(cls);
                    }
                }
            }
        }
    }

    pub(in crate::mir::model::lowering) fn collect_catch_classes_from_pattern(
        &self,
        pat: &ast::Pattern,
        out: &mut Vec<String>,
    ) {
        match &pat.kind {
            ast::PatternKind::Type { type_node, .. } => {
                self.collect_catch_classes_from_type(type_node, out);
            }
            ast::PatternKind::Or(pats) => {
                for p in pats {
                    self.collect_catch_classes_from_pattern(p, out);
                }
            }
            _ => {}
        }
    }

    pub(in crate::mir::model::lowering) fn common_ancestor_class(
        &self,
        names: &[String],
    ) -> Option<String> {
        let first = names.first()?;
        let mut chain = Vec::new();
        let mut cur = Some(first.as_str());
        while let Some(c) = cur {
            chain.push(c.to_owned());
            cur = self
                .classes
                .get(c)
                .and_then(|layout| layout.parent_name.as_deref());
        }
        chain.into_iter().find(|candidate| {
            names.iter().all(|name| {
                let mut cur = Some(name.as_str());
                while let Some(c) = cur {
                    if c == candidate {
                        return true;
                    }
                    cur = self
                        .classes
                        .get(c)
                        .and_then(|layout| layout.parent_name.as_deref());
                }
                false
            })
        })
    }

    pub(in crate::mir::model::lowering) fn lower_new_object_for_class(
        &mut self,
        class_key: &str,
        arguments: &[ast::CallArgument],
        trailing_closure: Option<&ast::ArrowFunctionExpression>,
        type_arguments: &[ast::TypeNode],
    ) -> MirExprId {
        let layout = self.classes[class_key].clone();
        let mut call_args =
            Vec::with_capacity(arguments.len() + usize::from(trailing_closure.is_some()));
        for arg in arguments {
            match arg {
                ast::CallArgument::Expression(e) => {
                    call_args.push(MirCallArg::Value(self.lower_expression(e)));
                }
                ast::CallArgument::Spread(s) => {
                    call_args.push(MirCallArg::Spread(self.lower_expression(&s.argument)));
                }
            }
        }
        if let Some(closure) = trailing_closure {
            let mut nested = Vec::new();
            let clos_expr = self.lower_arrow_function_inner(closure, true, &mut nested);
            self.module.statements.extend(nested);
            call_args.push(MirCallArg::Value(clos_expr));
        }
        let mut type_descs = Vec::new();
        if !layout.type_params.is_empty() {
            for ty in type_arguments {
                if let Some(expr) = self.type_desc_expr_for_node(ty) {
                    type_descs.push(expr);
                }
            }
            if type_descs.is_empty() && type_arguments.is_empty() {
                if let Some(MirCallArg::Value(first)) = call_args.first() {
                    for _ in 0..layout.type_params.len() {
                        let expr = self.infer_type_desc_expr(*first);
                        type_descs.push(expr);
                    }
                }
            }
        }
        self.expression_id_with_meta(
            MirExpression::NewObject {
                class_id: layout.class_id,
                class_name: layout.name.clone(),
                field_count: layout.fields.len(),
                ctor_fn: layout.ctor_fn,
                args: call_args,
                type_descs,
            },
            MirValueKind::Unknown,
            Some(layout.name),
        )
    }
}
