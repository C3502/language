//! Function, closure, parameter, and return inference lowering.

use super::*;

impl MirBuilder {
    pub(in crate::mir::model::lowering) fn lower_function(
        &mut self,
        function: &ast::FunctionDeclaration,
        out: &mut Vec<MirStatement>,
    ) {
        if function.is_generator {
            self.lower_generator_function(function, out);
            return;
        }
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
        let saved_type_params = std::mem::take(&mut self.current_type_params);
        let type_parameters: Vec<String> = function
            .type_parameters
            .iter()
            .map(|p| p.name.name.clone())
            .collect();
        self.current_type_params = type_parameters.clone();
        if !type_parameters.is_empty() {
            for tp in &type_parameters {
                self.declare_local(format!("$type${tp}"), LocalKind::Mutable);
            }
        }
        self.function_param_types.insert(
            fn_name.clone(),
            function
                .parameters
                .iter()
                .map(|p| p.type_node.clone())
                .collect(),
        );
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        self.declare_locals(names.clone());
        for (idx, pname) in names.iter().enumerate() {
            if let Some(ty) = &function.parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
                if let Some(sk) = self.readonly_collection_kind(ty) {
                    self.stdlib_var_kinds.insert(pname.clone(), sk);
                }
            }
        }
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals =
            crate::capture::captured_in_statements(&function.body.statements, &param_set);
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        let return_kind = {
            let inferred = self.infer_statements_return_kind(&body);
            if inferred != MirValueKind::Unknown {
                inferred
            } else {
                let target_ty = if function.is_async {
                    function
                        .return_type
                        .as_ref()
                        .and_then(promise_inner_type_node)
                } else {
                    function.return_type.as_ref()
                };
                target_ty
                    .map(value_kind_from_type_node)
                    .unwrap_or(MirValueKind::Unknown)
            }
        };
        if return_kind != MirValueKind::Unknown {
            if function.is_async {
                self.async_return_kinds.insert(fn_name.clone(), return_kind);
            } else {
                self.function_return_kinds
                    .insert(fn_name.clone(), return_kind);
            }
        }
        let target_cls_ty = if function.is_async {
            function
                .return_type
                .as_ref()
                .and_then(promise_inner_type_node)
        } else {
            function.return_type.as_ref()
        };
        if let Some(sk) = target_cls_ty.and_then(|ty| self.readonly_collection_kind(ty)) {
            self.function_return_stdkinds.insert(fn_name.clone(), sk);
        }
        if let Some(cls) = target_cls_ty.and_then(|ty| self.resolve_type_node_class_name(ty, None))
        {
            if function.is_async {
                self.async_return_classes.insert(fn_name.clone(), cls);
            } else {
                self.function_return_classes.insert(fn_name.clone(), cls);
            }
        }
        self.lower_function_body(
            &fn_name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            Vec::new(),
            type_parameters.clone(),
            boxed_locals,
            body,
            &function.body.span,
            expr_start,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.current_type_params = saved_type_params;
        self.locals.truncate(scope_depth);
    }

    /// Records the statically declared kind of each annotated parameter so
    /// later inference (for example, `Map.groupBy` callback result kinds) can
    /// see through `return param` bodies.
    pub(in crate::mir::model::lowering) fn record_parameter_type_kinds(
        &mut self,
        parameters: &[ast::Parameter],
        names: &[String],
    ) {
        for (parameter, name) in parameters.iter().zip(names.iter()) {
            if let Some(type_node) = &parameter.type_node {
                if let Some(kind) = primitive_kind_from_type_node(type_node) {
                    self.update_local_value_kind(name, kind);
                }
                if let Some(sk) = self.readonly_collection_kind(type_node) {
                    self.stdlib_var_kinds.insert(name.clone(), sk);
                }
            }
        }
    }

    /// Maps nominal read-only collection view annotations to the mutable
    /// backing collection kind used for standard-library lowering.
    pub(in crate::mir::model::lowering) fn readonly_collection_kind(
        &self,
        ty: &ast::TypeNode,
    ) -> Option<StdKind> {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                let raw = self
                    .import_aliases
                    .get(&name.name)
                    .map(String::as_str)
                    .or_else(|| self.stdlib_aliases.get(&name.name).map(String::as_str))
                    .unwrap_or(name.name.as_str());
                let tail = raw.rsplit('$').next().unwrap_or(raw);
                match tail {
                    "ReadonlyMap" => Some(StdKind::Map),
                    "ReadonlySet" => Some(StdKind::Set),
                    "Date" => Some(StdKind::Date),
                    _ => None,
                }
            }
            ast::TypeNodeKind::Qualified { name, .. } => {
                let tail = name
                    .segments
                    .last()
                    .map(|segment| segment.name.as_str())
                    .unwrap_or("");
                match tail {
                    "ReadonlyMap" => Some(StdKind::Map),
                    "ReadonlySet" => Some(StdKind::Set),
                    "Date" => Some(StdKind::Date),
                    _ => None,
                }
            }
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.readonly_collection_kind(inner)
            }
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn lower_parameters(
        &mut self,
        parameters: &[ast::Parameter],
    ) -> MirParameterList {
        let mut names = Vec::with_capacity(parameters.len());
        let mut optional = Vec::with_capacity(parameters.len());
        let mut defaults = Vec::with_capacity(parameters.len());
        let mut destructurings = Vec::new();
        let mut has_rest = false;
        for (index, parameter) in parameters.iter().enumerate() {
            if !parameter.modifiers.is_empty() {
                self.diagnose(&parameter.span, "参数可见性修饰符");
                return MirParameterList {
                    names: Vec::new(),
                    optional: Vec::new(),
                    defaults: Vec::new(),
                    has_rest: false,
                    destructurings: Vec::new(),
                };
            }
            if parameter.is_rest {
                if index + 1 != parameters.len() {
                    self.diagnose(&parameter.span, "非末尾的剩余参数");
                    return MirParameterList {
                        names: Vec::new(),
                        optional: Vec::new(),
                        defaults: Vec::new(),
                        has_rest: false,
                        destructurings: Vec::new(),
                    };
                }
                has_rest = true;
            }
            let name = match &parameter.pattern {
                ast::BindingPattern::Identifier(identifier) => identifier.name.clone(),
                ast::BindingPattern::Array(array_pattern) => {
                    let synth = format!("$param_{}", self.destructure_counter);
                    self.destructure_counter += 1;
                    destructurings.push((synth.clone(), array_pattern.clone()));
                    synth
                }
            };
            let default = parameter
                .default_value
                .as_ref()
                .map(|default| self.lower_expression(default));
            optional.push(parameter.optional || default.is_some());
            defaults.push(default);
            names.push(name);
        }
        MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        }
    }

    /// Shared body lowering for `function` declarations, arrow functions, and
    /// function expressions.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::mir::model::lowering) fn lower_function_body(
        &mut self,
        name: &str,
        parameters: Vec<String>,
        optional: &[bool],
        defaults: Vec<Option<MirExprId>>,
        has_rest: bool,
        is_async: bool,
        captures: Vec<String>,
        type_parameters: Vec<String>,
        boxed_locals: BTreeSet<String>,
        body: Vec<MirStatement>,
        span: &Span,
        expr_start: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let return_kind = self.infer_statements_return_kind(&body);
        let return_stdkind = self.infer_statements_return_stdkind(&body);
        let mut body_with_defaults = Vec::with_capacity(body.len() + defaults.len());
        for (index, default) in defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            let param = &parameters[index];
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
        if return_kind != MirValueKind::Unknown {
            if is_async {
                self.async_return_kinds.insert(name.to_owned(), return_kind);
            } else {
                self.function_return_kinds
                    .insert(name.to_owned(), return_kind);
            }
        }
        let mut param_kinds = Vec::with_capacity(parameters.len());
        for param in &parameters {
            let mut kind = self.local_value_kind(param);
            if kind != MirValueKind::Float && self.param_used_in_float_expr(param, expr_start) {
                kind = MirValueKind::Float;
                self.update_local_value_kind(param, MirValueKind::Float);
                for idx in expr_start..self.expressions.len() {
                    if matches!(&self.expressions[idx], MirExpression::Local { name } if name == param)
                    {
                        self.expression_value_kinds[idx] = MirValueKind::Float;
                    }
                }
            }
            param_kinds.push(kind);
        }
        self.function_param_kinds
            .insert(name.to_owned(), param_kinds);
        self.function_param_counts
            .insert(name.to_owned(), parameters.len());
        self.function_has_rest.insert(name.to_owned(), has_rest);
        if !type_parameters.is_empty() {
            self.function_type_params
                .insert(name.to_owned(), type_parameters.clone());
        }
        if let Some(sk) = return_stdkind {
            self.function_return_stdkinds
                .entry(name.to_owned())
                .or_insert(sk);
        }
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: name.to_owned(),
            parameters,
            type_parameters,
            parameters_optional: optional.to_vec(),
            has_rest,
            is_async,
            captures,
            boxed_locals,
            return_type: "void".to_owned(),
            body: body_with_defaults,
            span: Some(*span),
        }));
    }

    pub(in crate::mir::model::lowering) fn current_captureable_locals(&self) -> BTreeSet<String> {
        self.locals
            .iter()
            .filter(|slot| !self.globals.contains(&slot.name))
            .map(|slot| slot.name.clone())
            .collect()
    }

    /// Lowers an arrow function into a module-level declaration plus a
    /// [`MirExpression::MakeClosure`] expression capturing any referenced outer
    /// locals.
    pub(in crate::mir::model::lowering) fn lower_arrow_function(
        &mut self,
        arrow: &ast::ArrowFunctionExpression,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.lower_arrow_function_inner(arrow, true, out)
    }

    pub(in crate::mir::model::lowering) fn lower_arrow_function_inner(
        &mut self,
        arrow: &ast::ArrowFunctionExpression,
        implicit_tail_return: bool,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.arrow_counter += 1;
        let name = format!("$arrow_{}", self.arrow_counter);
        let available_outer = self.current_captureable_locals();
        let captures = crate::capture::free_vars_in_arrow(arrow, &available_outer);

        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = self.lower_parameters(&arrow.parameters);
        if names.len() != arrow.parameters.len() {
            return self.expression_id(MirExpression::Missing);
        }

        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        for cap in &captures {
            param_set.insert(cap.clone());
        }
        self.declare_locals(names.clone());
        self.record_parameter_type_kinds(&arrow.parameters, &names);
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals = match &arrow.body {
            ast::ArrowFunctionBody::Block(block) => {
                crate::capture::captured_in_statements(&block.statements, &param_set)
            }
            ast::ArrowFunctionBody::Expression(expr) => {
                let mut tmp = BTreeSet::new();
                // Check if the expression body itself contains nested closures capturing locals.
                if let ast::ExpressionKind::Arrow(inner) = &expr.kind {
                    for v in crate::capture::free_vars_in_arrow(inner, &param_set) {
                        tmp.insert(v);
                    }
                }
                tmp
            }
        };
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        match &arrow.body {
            ast::ArrowFunctionBody::Block(block) => {
                if implicit_tail_return {
                    if let Some((last, prefix)) = block.statements.split_last() {
                        if let ast::StatementKind::Expression(expr_stmt) = &last.kind {
                            if !expr_stmt.has_semicolon {
                                body.extend(self.lower_statements(prefix));
                                let value = self.lower_expression(&expr_stmt.expression);
                                body.push(MirStatement::Return { value: Some(value) });
                            } else {
                                body.extend(self.lower_statements(&block.statements));
                            }
                        } else {
                            body.extend(self.lower_statements(&block.statements));
                        }
                    }
                } else {
                    body.extend(self.lower_statements(&block.statements));
                }
            }
            ast::ArrowFunctionBody::Expression(expression) => {
                let value = self.lower_expression(expression);
                body.push(MirStatement::Return { value: Some(value) });
            }
        }
        self.in_generator = saved_in_generator;
        let target_ty = if arrow.is_async {
            arrow.return_type.as_ref().and_then(promise_inner_type_node)
        } else {
            arrow.return_type.as_ref()
        };
        if let Some(sk) = target_ty.and_then(|ty| self.readonly_collection_kind(ty)) {
            self.function_return_stdkinds.insert(name.clone(), sk);
        }
        self.lower_function_body(
            &name,
            names,
            &optional,
            defaults,
            has_rest,
            arrow.is_async,
            captures.clone(),
            Vec::new(),
            boxed_locals,
            body,
            &arrow.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
        self.expression_id(MirExpression::MakeClosure {
            function: name,
            captures,
        })
    }

    pub(in crate::mir::model::lowering) fn lower_function_expression(
        &mut self,
        function: &ast::FunctionExpression,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.arrow_counter += 1;
        let name = format!("$fnexpr_{}", self.arrow_counter);
        let available_outer = self.current_captureable_locals();
        let captures = crate::capture::free_vars_in_function_expr(function, &available_outer);

        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = self.lower_parameters(&function.parameters);
        if names.len() != function.parameters.len() {
            return self.expression_id(MirExpression::Missing);
        }

        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        for cap in &captures {
            param_set.insert(cap.clone());
        }
        self.declare_locals(names.clone());
        self.record_parameter_type_kinds(&function.parameters, &names);
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals =
            crate::capture::captured_in_statements(&function.body.statements, &param_set);
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        let target_ty = if function.is_async {
            function
                .return_type
                .as_ref()
                .and_then(promise_inner_type_node)
        } else {
            function.return_type.as_ref()
        };
        if let Some(sk) = target_ty.and_then(|ty| self.readonly_collection_kind(ty)) {
            self.function_return_stdkinds.insert(name.clone(), sk);
        }
        self.lower_function_body(
            &name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            captures.clone(),
            Vec::new(),
            boxed_locals,
            body,
            &function.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
        self.expression_id(MirExpression::MakeClosure {
            function: name,
            captures,
        })
    }

    pub(in crate::mir::model::lowering) fn infer_match_block_yield_kind(
        &self,
        statements: &[MirStatement],
    ) -> MirValueKind {
        let mut inferred = MirValueKind::Unknown;
        for stmt in statements {
            let kind = match stmt {
                MirStatement::MatchYield { value } => self.infer_expr_value_kind(*value),
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let a = self.infer_match_block_yield_kind(then_branch);
                    let b = else_branch
                        .as_deref()
                        .map(|s| self.infer_match_block_yield_kind(s))
                        .unwrap_or(MirValueKind::Unknown);
                    if a != MirValueKind::Unknown {
                        a
                    } else {
                        b
                    }
                }
                _ => MirValueKind::Unknown,
            };
            if kind != MirValueKind::Unknown {
                inferred = kind;
            }
        }
        inferred
    }

    pub(in crate::mir::model::lowering) fn infer_statements_return_class(
        &self,
        statements: &[MirStatement],
    ) -> Option<String> {
        for stmt in statements {
            match stmt {
                MirStatement::Return { value: Some(expr) } => {
                    if let Some(cls) = self.expr_class_name(*expr) {
                        return Some(cls);
                    }
                }
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    if let Some(cls) = self.infer_statements_return_class(then_branch) {
                        return Some(cls);
                    }
                    if let Some(branch) = else_branch {
                        if let Some(cls) = self.infer_statements_return_class(branch) {
                            return Some(cls);
                        }
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => {
                    if let Some(cls) = self.infer_statements_return_class(body) {
                        return Some(cls);
                    }
                }
                _ => {}
            }
        }
        None
    }

    pub(in crate::mir::model::lowering) fn infer_statements_return_kind(
        &self,
        statements: &[MirStatement],
    ) -> MirValueKind {
        let mut inferred = MirValueKind::Unknown;
        for stmt in statements {
            let kind = match stmt {
                MirStatement::Return { value: Some(expr) } => self.infer_expr_value_kind(*expr),
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let a = self.infer_statements_return_kind(then_branch);
                    let b = else_branch
                        .as_deref()
                        .map(|stmts| self.infer_statements_return_kind(stmts))
                        .unwrap_or(MirValueKind::Unknown);
                    if a == MirValueKind::Float || b == MirValueKind::Float {
                        MirValueKind::Float
                    } else if a != MirValueKind::Unknown {
                        a
                    } else {
                        b
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => self.infer_statements_return_kind(body),
                MirStatement::Try {
                    body,
                    catches,
                    finally_body,
                } => {
                    let mut best = self.infer_statements_return_kind(body);
                    for c in catches {
                        let k = self.infer_statements_return_kind(&c.body);
                        if best == MirValueKind::Unknown && k != MirValueKind::Unknown {
                            best = k;
                        }
                    }
                    if let Some(fin) = finally_body {
                        let k = self.infer_statements_return_kind(fin);
                        if best == MirValueKind::Unknown && k != MirValueKind::Unknown {
                            best = k;
                        }
                    }
                    best
                }
                _ => MirValueKind::Unknown,
            };
            if kind == MirValueKind::Float {
                return MirValueKind::Float;
            }
            if inferred == MirValueKind::Unknown && kind != MirValueKind::Unknown {
                inferred = kind;
            }
        }
        inferred
    }

    pub(in crate::mir::model::lowering) fn infer_statements_return_stdkind(
        &self,
        statements: &[MirStatement],
    ) -> Option<StdKind> {
        let mut inferred = None;
        for stmt in statements {
            let found = match stmt {
                MirStatement::Return { value: Some(expr) } => {
                    self.stdlib_expr_kinds.get(&expr.0).copied()
                }
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => self
                    .infer_statements_return_stdkind(then_branch)
                    .or_else(|| {
                        else_branch
                            .as_deref()
                            .and_then(|stmts| self.infer_statements_return_stdkind(stmts))
                    }),
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => self.infer_statements_return_stdkind(body),
                MirStatement::Try {
                    body,
                    catches,
                    finally_body,
                } => {
                    let mut best = self.infer_statements_return_stdkind(body);
                    for c in catches {
                        if best.is_none() {
                            best = self.infer_statements_return_stdkind(&c.body);
                        }
                    }
                    if best.is_none() {
                        if let Some(fin) = finally_body {
                            best = self.infer_statements_return_stdkind(fin);
                        }
                    }
                    best
                }
                _ => None,
            };
            if found.is_some() {
                inferred = found;
                break;
            }
        }
        inferred
    }

    pub(in crate::mir::model::lowering) fn param_used_in_float_expr(
        &self,
        param: &str,
        expr_start: usize,
    ) -> bool {
        for idx in expr_start..self.expressions.len() {
            if let MirExpression::Binary { left, right, .. } = &self.expressions[idx] {
                let left_is_param = matches!(self.expression(*left), MirExpression::Local { name } if name == param);
                let right_is_param = matches!(self.expression(*right), MirExpression::Local { name } if name == param);
                let left_kind = self.expression_value_kinds[left.index()];
                let right_kind = self.expression_value_kinds[right.index()];
                if (left_is_param && right_kind == MirValueKind::Float)
                    || (right_is_param && left_kind == MirValueKind::Float)
                {
                    return true;
                }
            }
        }
        false
    }
}
