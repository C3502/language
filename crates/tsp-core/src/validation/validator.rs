//! Validation: validator.

use super::*;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct YieldContext {
    pub(super) generator: bool,
    pub(super) match_target: bool,
    pub(super) generator_finally: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeComputationFlow {
    Returns,
    FallsThrough,
}

#[derive(Default)]
pub(super) struct Validator<'a> {
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) interface_depth: usize,
    pub(super) infer_allowed: usize,
    pub(super) wildcard_allowed: usize,
    pub(super) annotation_value_depth: usize,
    pub(super) in_macro: bool,
    pub(super) semantics: AnnotationSemantics,
    pub(super) match_subject_scopes: Vec<HashMap<String, Option<MatchSubjectDomain>>>,
    pub(super) match_enums: HashMap<String, MatchEnumDomain>,
    pub(super) static_paths: ConstantStrings<'a>,
    pub(super) module_expression_strings: ModuleExpressionStrings,
}

impl Validator<'_> {
    pub(super) fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    pub(super) fn error_with_code(
        &mut self,
        span: Span,
        code: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.diagnostics
            .push(Diagnostic::error_with_code(span, code, message));
    }

    pub(super) fn push_match_subject_scope(&mut self) {
        self.match_subject_scopes.push(HashMap::new());
    }

    pub(super) fn pop_match_subject_scope(&mut self) {
        if self.match_subject_scopes.len() > 1 {
            self.match_subject_scopes.pop();
        }
    }

    pub(super) fn match_subject_domain_for_type(
        &self,
        type_node: &TypeNode,
    ) -> Option<MatchSubjectDomain> {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } if arguments.is_empty() => self
                .match_enums
                .get(&name.name)
                .cloned()
                .map(MatchSubjectDomain::Enum)
                .or(match name.name.as_str() {
                    "Int" => Some(MatchSubjectDomain::Int),
                    "String" => Some(MatchSubjectDomain::String),
                    "Boolean" => Some(MatchSubjectDomain::Boolean),
                    _ => None,
                }),
            TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => self
                .match_enums
                .get(&entity_name_key(name))
                .cloned()
                .map(MatchSubjectDomain::Enum),
            TypeNodeKind::Parenthesized(inner) => self.match_subject_domain_for_type(inner),
            _ => None,
        }
    }

    pub(super) fn match_subject_domain_for_expression(
        &self,
        expression: &Expression,
    ) -> Option<MatchSubjectDomain> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                for scope in self.match_subject_scopes.iter().rev() {
                    if let Some(domain) = scope.get(&identifier.name) {
                        return domain.clone();
                    }
                }
                None
            }
            ExpressionKind::Parenthesized(inner) => self.match_subject_domain_for_expression(inner),
            ExpressionKind::IntLiteral(_) => Some(MatchSubjectDomain::Int),
            ExpressionKind::StringLiteral(_) => Some(MatchSubjectDomain::String),
            ExpressionKind::BooleanLiteral(_) => Some(MatchSubjectDomain::Boolean),
            ExpressionKind::Template(template) if template.expressions.is_empty() => {
                Some(MatchSubjectDomain::String)
            }
            _ => None,
        }
    }

    pub(super) fn declare_match_binding(
        &mut self,
        pattern: &BindingPattern,
        type_node: Option<&TypeNode>,
    ) {
        let domain = match pattern {
            BindingPattern::Identifier(_) => {
                type_node.and_then(|type_node| self.match_subject_domain_for_type(type_node))
            }
            BindingPattern::Array(_) => None,
        };
        let mut names = Vec::new();
        collect_binding_names(pattern, &mut names);
        for name in names {
            self.declare_match_name(name, domain.clone());
        }
    }

    pub(super) fn declare_match_name(&mut self, name: String, domain: Option<MatchSubjectDomain>) {
        if let Some(scope) = self.match_subject_scopes.last_mut() {
            scope.insert(name, domain);
        }
    }

    pub(super) fn parameter_binding_names(parameters: &[Parameter]) -> Vec<String> {
        let mut names = Vec::new();
        for parameter in parameters {
            collect_binding_names(&parameter.pattern, &mut names);
        }
        names
    }

    pub(super) fn binding_pattern_names(pattern: &BindingPattern) -> Vec<String> {
        crate::ast_helpers::binding_pattern_names(pattern)
    }

    pub(super) fn initializer_directly_references(expression: &Expression, name: &str) -> bool {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => identifier.name == name,
            ExpressionKind::Parenthesized(inner) => {
                Self::initializer_directly_references(inner, name)
            }
            _ => false,
        }
    }

    pub(super) fn check_match_literal_domains(
        &mut self,
        pattern: &Pattern,
        domain: &MatchSubjectDomain,
    ) {
        match &pattern.kind {
            PatternKind::Literal(literal) if !literal_intersects_domain(domain, literal) => {
                self.error_with_code(
                    pattern.span,
                    "unreachable-match-arm",
                    format!(
                        "match pattern cannot match subject type `{}`",
                        domain.label()
                    ),
                );
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.check_match_literal_domains(alternative, domain);
                }
            }
            PatternKind::Rest(inner) => self.check_match_literal_domains(inner, domain),
            _ => {}
        }
    }

    pub(super) fn check_match_reachability(
        &mut self,
        match_expression: &MatchExpression,
        subject_domain: Option<&MatchSubjectDomain>,
    ) {
        let mut covered = Vec::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable match arm after an unguarded catch-all pattern",
                ));
                continue;
            }

            if arm.guard.is_none() {
                if let Some(domain) = subject_domain {
                    self.check_match_literal_domains(&arm.pattern, domain);
                }
            }

            let mut duplicate_keys = Vec::new();
            collect_pattern_duplicate_keys(&arm.pattern, &mut duplicate_keys);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in duplicate_keys {
                if !seen_in_arm.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate match pattern in the same arm",
                    ));
                }
            }
            let alternatives = pattern_coverage_alternatives(&arm.pattern, &self.match_enums);
            if arm.guard.is_none() {
                for (span, coverage) in &alternatives {
                    if coverage_covered_by_previous(&covered, coverage) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            *span,
                            "duplicate-match-pattern",
                            "match pattern is already covered by an earlier arm",
                        ));
                    }
                }
                let catch_all = alternatives
                    .iter()
                    .any(|(_, coverage)| matches!(coverage, MatchCoverage::Any));
                covered.extend(alternatives.into_iter().map(|(_, coverage)| coverage));
                if catch_all {
                    covered_all = true;
                }
            }
        }
    }

    pub(super) fn check_type_match_reachability(&mut self, match_expression: &TypeMatchExpression) {
        let mut covered = HashSet::new();
        let mut covered_all = false;
        for arm in &match_expression.arms {
            if covered_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "unreachable type match arm after an unguarded wildcard pattern",
                ));
                continue;
            }

            let mut keys = Vec::new();
            let mut catch_all = false;
            collect_type_pattern_coverage(&arm.pattern, &mut keys, &mut catch_all);
            let mut seen_in_arm = HashSet::new();
            for (key, span) in keys {
                if !seen_in_arm.insert(key.clone()) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "duplicate type match pattern in the same arm",
                    ));
                } else if arm.guard.is_none() && !covered.insert(key) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "duplicate-match-pattern",
                        "type match pattern is already covered by an earlier arm",
                    ));
                }
            }
            if arm.guard.is_none() && catch_all {
                covered_all = true;
            }
        }
    }

    pub(super) fn default_export_limit(&mut self, statements: &[Statement]) {
        let mut seen_default_export = false;
        let mut exported_names = HashSet::new();
        let mut function_exports = HashSet::new();
        let mut non_function_exports = HashSet::new();
        let mergeable_declarations = mergeable_namespace_declarations(statements);

        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };

            match &export.kind {
                ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                    if seen_default_export {
                        self.error(
                            statement.span,
                            "a module may contain at most one `export default`",
                        );
                    } else {
                        seen_default_export = true;
                    }
                    exported_names.insert("default".to_owned());
                }
                ExportKind::Declaration(declaration) => {
                    let is_function = matches!(declaration.kind, StatementKind::Function(_));
                    for name in declaration_export_names(declaration) {
                        let duplicate = !exported_names.insert(name.clone());
                        let allowed_overload = is_function
                            && function_exports.contains(&name)
                            && !non_function_exports.contains(&name);
                        if is_function {
                            function_exports.insert(name.clone());
                        } else {
                            non_function_exports.insert(name.clone());
                        }
                        if duplicate && !mergeable_declarations.contains(&name) && !allowed_overload
                        {
                            self.error(statement.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::Named { specifiers, .. } => {
                    for specifier in specifiers {
                        let name = specifier.exported.as_ref().unwrap_or(&specifier.local);
                        let name = module_export_name_value(name);
                        if name == "default" {
                            if seen_default_export {
                                self.error(
                                    specifier.span,
                                    "a module may contain at most one `export default`",
                                );
                            } else {
                                seen_default_export = true;
                            }
                        }
                        if !exported_names.insert(name.clone()) {
                            self.error(specifier.span, format!("duplicate export name `{name}`"));
                        }
                    }
                }
                ExportKind::All {
                    namespace: Some(namespace),
                    ..
                } => {
                    let name = module_export_name_value(namespace);
                    if name == "default" {
                        if seen_default_export {
                            self.error(
                                statement.span,
                                "a module may contain at most one `export default`",
                            );
                        } else {
                            seen_default_export = true;
                        }
                    }
                    if !exported_names.insert(name.clone()) {
                        self.error(statement.span, format!("duplicate export name `{name}`"));
                    }
                }
                ExportKind::All {
                    namespace: None, ..
                } => {}
            }
        }
    }

    pub(super) fn statements(
        &mut self,
        statements: &[Statement],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.static_paths.push_scope(statements);
        for statement in statements {
            let declaration = match &statement.kind {
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => inner,
                    _ => continue,
                },
                _ => statement,
            };
            if matches!(
                declaration.kind,
                StatementKind::Function(_)
                    | StatementKind::Class(_)
                    | StatementKind::Enum(_)
                    | StatementKind::Namespace(_)
                    | StatementKind::Variable(_)
            ) {
                if let Some(scope) = self.match_subject_scopes.last_mut() {
                    for name in declaration_export_names(declaration) {
                        scope.entry(name).or_insert(None);
                    }
                }
            }
        }
        for statement in statements {
            self.statement(statement, context, in_trailing_closure);
        }
        self.static_paths.pop_scope();
    }

    pub(super) fn statement(
        &mut self,
        statement: &Statement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        if let StatementKind::Variable(variable) = &statement.kind {
            for declaration in &variable.declarations {
                if let Some(initializer) = &declaration.initializer {
                    let mut reported = HashSet::new();
                    for name in Self::binding_pattern_names(&declaration.pattern) {
                        if Self::initializer_directly_references(initializer, &name)
                            && reported.insert(name.clone())
                        {
                            self.error_with_code(
                                initializer.span,
                                "uninitialized-binding-trap",
                                format!(
                                    "reading `{name}` before its initializer completes is a Trap"
                                ),
                            );
                        }
                    }
                }
            }
        }

        match &statement.kind {
            StatementKind::Import(_) | StatementKind::Empty => {}
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.statement(inner, context, in_trailing_closure);
                }
                ExportKind::DefaultExpression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Function(function) => {
                self.function_declaration(function, context, in_trailing_closure);
            }
            StatementKind::Class(class) => {
                self.class(class, context, in_trailing_closure);
            }
            StatementKind::Enum(enum_declaration) => {
                self.type_parameters(&enum_declaration.type_parameters);
                let category = enum_declaration.category();
                if let Some(message) = category.diagnostic() {
                    self.error_with_code(enum_declaration.span, "enum-category", message);
                    return;
                }
                if category == EnumCategory::Constant {
                    let values = crate::pattern_values::enum_values(enum_declaration);
                    let mut follows_string = false;
                    for member in &enum_declaration.members {
                        if member.initializer.is_some() {
                            follows_string = values
                                .get(member.name.name.as_str())
                                .is_some_and(|value| value.is_string());
                        } else if follows_string {
                            self.error_with_code(member.name.span, "enum-initializer", "an enum member after a string-valued member requires an explicit initializer");
                        }
                    }
                }
                for member in &enum_declaration.members {
                    if let Some(fields) = &member.fields {
                        for field in fields {
                            self.type_node(&field.type_node);
                        }
                    }
                    if let Some(initializer) = &member.initializer {
                        self.expression(initializer, context, in_trailing_closure);
                    }
                }
            }
            StatementKind::Interface(interface) => {
                self.interface(interface, context, in_trailing_closure);
            }
            StatementKind::TypeAlias(type_alias) => match &type_alias.body {
                TypeAliasBody::Alias(type_node) => {
                    self.type_parameters(&type_alias.type_parameters);
                    self.type_node(type_node);
                }
                TypeAliasBody::Computation(block) => {
                    self.type_parameters(&type_alias.type_parameters);
                    if let Some(return_type) = &type_alias.return_type {
                        self.type_node(return_type);
                    }
                    let flow = self.validate_type_computation_block(block);
                    if flow == TypeComputationFlow::FallsThrough {
                        self.error_with_code(
                            type_alias.span,
                            "type-computation-return",
                            "type computation must return a type on all normal paths",
                        );
                    }
                }
            },
            StatementKind::Namespace(namespace) => {
                self.push_match_subject_scope();
                self.statements(&namespace.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
            }
            StatementKind::Annotation(annotation) => {
                if let Some(constructor) = &annotation.constructor {
                    self.push_match_subject_scope();
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                    self.pop_match_subject_scope();
                }
            }
            StatementKind::Macro(macro_declaration) => {
                let outer_in_macro = std::mem::replace(&mut self.in_macro, true);
                self.push_match_subject_scope();
                self.type_parameters(&macro_declaration.type_parameters);
                self.parameters(&macro_declaration.parameters, context, in_trailing_closure);
                if let Some(return_type) = &macro_declaration.return_type {
                    self.type_node(return_type);
                }
                self.statements(
                    &macro_declaration.body.statements,
                    YieldContext::default(),
                    false,
                );
                self.pop_match_subject_scope();
                self.in_macro = outer_in_macro;
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.statements(&declare_global.body, context, in_trailing_closure);
            }
            StatementKind::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure)
            }
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            StatementKind::If(if_statement) => {
                self.expression(&if_statement.condition, context, in_trailing_closure);
                self.statement(&if_statement.then_branch, context, in_trailing_closure);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.statement(else_branch, context, in_trailing_closure);
                }
            }
            StatementKind::While(while_statement) => {
                self.expression(&while_statement.condition, context, in_trailing_closure);
                self.statement(&while_statement.body, context, in_trailing_closure);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.statement(&do_while_statement.body, context, in_trailing_closure);
                self.expression(&do_while_statement.condition, context, in_trailing_closure);
            }
            StatementKind::For(for_statement) => {
                self.static_paths
                    .push_for_scope(for_statement.initializer.as_ref());
                self.push_match_subject_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.variable(variable, context, in_trailing_closure);
                        }
                        ForInitializer::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.expression(condition, context, in_trailing_closure);
                }
                if let Some(update) = &for_statement.update {
                    self.expression(update, context, in_trailing_closure);
                }
                self.statement(&for_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
                self.static_paths.pop_scope();
            }
            StatementKind::ForIn(for_in_statement) => {
                self.static_paths
                    .push_iteration_scope(&for_in_statement.binding);
                self.push_match_subject_scope();
                self.for_each_binding(&for_in_statement.binding, context, in_trailing_closure);
                self.expression(&for_in_statement.expression, context, in_trailing_closure);
                self.statement(&for_in_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
                self.static_paths.pop_scope();
            }
            StatementKind::ForOf(for_of_statement) => {
                self.static_paths
                    .push_iteration_scope(&for_of_statement.binding);
                if for_of_statement.is_await && in_trailing_closure {
                    self.error(
                        for_of_statement.span,
                        "`for await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                    self.static_paths.pop_scope();
                }
                self.push_match_subject_scope();
                self.for_each_binding(&for_of_statement.binding, context, in_trailing_closure);
                self.expression(&for_of_statement.expression, context, in_trailing_closure);
                self.statement(&for_of_statement.body, context, in_trailing_closure);
                self.pop_match_subject_scope();
            }
            StatementKind::Break(_) | StatementKind::Continue(_) => {}
            StatementKind::Try(try_statement) => {
                self.block(&try_statement.body, context, in_trailing_closure);
                for (index, clause) in try_statement.catch_clauses.iter().enumerate() {
                    self.static_paths
                        .push_catch_scope(clause.parameter.as_ref());
                    self.push_match_subject_scope();
                    if clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len()
                    {
                        self.error(
                            clause.span,
                            "a catch-all clause must be the last catch clause",
                        );
                    }
                    if let Some(parameter) = &clause.parameter {
                        if let Some(pattern) = &parameter.pattern {
                            self.pattern(pattern);
                        }
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.expression(guard, context, in_trailing_closure);
                        }
                        let domain = parameter
                            .type_node
                            .as_ref()
                            .and_then(|type_node| self.match_subject_domain_for_type(type_node));
                        self.declare_match_name(parameter.name.name.clone(), domain);
                    }
                    self.block(&clause.body, context, in_trailing_closure);
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.block(
                        finally_body,
                        YieldContext {
                            generator: context.generator,
                            match_target: context.match_target,
                            generator_finally: context.generator,
                        },
                        in_trailing_closure,
                    );
                }
            }
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && in_trailing_closure {
                    self.error(
                        using_statement.span,
                        "`await using` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                for declaration in &using_statement.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.type_node(type_node);
                    }
                    self.expression(&declaration.initializer, context, in_trailing_closure);
                    let domain = declaration
                        .type_node
                        .as_ref()
                        .and_then(|type_node| self.match_subject_domain_for_type(type_node));
                    self.declare_match_name(declaration.name.name.clone(), domain);
                }
            }
            StatementKind::Block(block) => {
                self.block(block, context, in_trailing_closure);
            }
            StatementKind::Expression(expression_statement) => {
                self.expression(
                    &expression_statement.expression,
                    context,
                    in_trailing_closure,
                );
            }
        }
    }

    pub(super) fn variable(
        &mut self,
        variable: &VariableStatement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for declaration in &variable.declarations {
            self.binding_pattern(&declaration.pattern, context, in_trailing_closure);
            if let Some(type_node) = &declaration.type_node {
                self.type_node(type_node);
            }
            if let Some(initializer) = &declaration.initializer {
                self.expression(initializer, context, in_trailing_closure);
            }
            self.declare_match_binding(&declaration.pattern, declaration.type_node.as_ref());
        }
    }

    pub(super) fn for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                self.variable(variable, context, in_trailing_closure);
            }
            ForEachBinding::Expression(expression) => {
                if !is_valid_assignment_target(expression) {
                    self.error(expression.span, "invalid assignment target");
                }
                self.expression(expression, context, in_trailing_closure);
            }
        }
    }

    pub(super) fn block(
        &mut self,
        block: &BlockStatement,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.statements(&block.statements, context, in_trailing_closure);
        self.pop_match_subject_scope();
    }

    pub(super) fn function_declaration(
        &mut self,
        function: &FunctionDeclaration,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&function.type_parameters);
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&function.parameters));
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: function.is_generator,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    pub(super) fn function_expression(
        &mut self,
        function: &FunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&function.type_parameters);
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&function.parameters));
        self.parameters(&function.parameters, outer_context, in_trailing_closure);
        if let Some(return_type) = &function.return_type {
            self.type_node(return_type);
        }
        self.statements(
            &function.body.statements,
            YieldContext {
                generator: true,
                match_target: false,
                generator_finally: false,
            },
            false,
        );
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    pub(super) fn arrow(
        &mut self,
        arrow: &ArrowFunctionExpression,
        outer_context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.push_match_subject_scope();
        self.type_parameters(&arrow.type_parameters);
        for parameter in &arrow.parameters {
            for annotation in &parameter.annotations {
                self.error(
                    annotation.span,
                    "annotations are not allowed on arrow function parameters",
                );
            }
        }
        let body_in_trailing_closure = in_trailing_closure && !arrow.is_async;
        self.static_paths
            .push_shadow_scope(Self::parameter_binding_names(&arrow.parameters));
        self.parameters(&arrow.parameters, outer_context, body_in_trailing_closure);
        if let Some(return_type) = &arrow.return_type {
            self.type_node(return_type);
        }
        match &arrow.body {
            ArrowFunctionBody::Expression(expression) => {
                self.expression(
                    expression,
                    YieldContext::default(),
                    body_in_trailing_closure,
                );
            }
            ArrowFunctionBody::Block(block) => {
                self.block(block, YieldContext::default(), body_in_trailing_closure);
            }
        }
        self.static_paths.pop_scope();
        self.pop_match_subject_scope();
    }

    pub(super) fn class(
        &mut self,
        class: &ClassDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.class_parts(
            class.is_abstract,
            &class.type_parameters,
            class.extends.as_ref(),
            &class.implements,
            &class.members,
            context,
            in_trailing_closure,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn class_parts(
        &mut self,
        is_abstract_class: bool,
        type_parameters: &[TypeParameter],
        extends: Option<&ClassHeritage>,
        implements: &[TypeNode],
        members: &[ClassMember],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.type_parameters(type_parameters);
        let mut accessor_access = HashMap::new();
        if let Some(extends) = extends {
            match extends {
                ClassHeritage::Type(type_node) => self.type_node(type_node),
                ClassHeritage::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
            }
        }
        for interface in implements {
            self.type_node(interface);
        }

        for member in members {
            if let ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) =
                &member.kind
            {
                if let Some(name) = member_name_key(&accessor.name) {
                    let key = (accessor.modifiers.is_static, name);
                    let access = access_key(accessor.modifiers.access);
                    let getter = matches!(member.kind, ClassMemberKind::Getter(_));
                    let previous = accessor_access.entry(key).or_insert((getter, access));
                    if previous.0 != getter && previous.1 != access {
                        self.error_with_code(
                            accessor.name.span(),
                            "accessor-access-mismatch",
                            "getter and setter must have the same access modifier",
                        );
                    }
                }
            }
            let member_modifiers = match &member.kind {
                ClassMemberKind::Field(field) => Some(&field.modifiers),
                ClassMemberKind::Method(method) => Some(&method.modifiers),
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    Some(&accessor.modifiers)
                }
                ClassMemberKind::Constructor(constructor) => Some(&constructor.modifiers),
                ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => None,
            };
            if member_modifiers.is_some_and(|modifiers| modifiers.is_override) && extends.is_none()
            {
                self.error(
                    member.span,
                    "`override` is only valid in a class with a base class",
                );
            }
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    if field.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if field.initializer.is_some() {
                            self.error(field.span, "an abstract field cannot have an initializer");
                        }
                        if field.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if field.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if let Some(type_node) = &field.type_node {
                        self.type_node(type_node);
                    }
                    if let Some(initializer) = &field.initializer {
                        self.expression(initializer, YieldContext::default(), in_trailing_closure);
                    }
                }
                ClassMemberKind::Method(method) => {
                    self.push_match_subject_scope();
                    self.member_name(&method.name, in_trailing_closure);
                    if method.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if method.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if method.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if !method.body.span.is_empty() {
                            self.error(method.body.span, "an abstract method cannot have a body");
                        }
                        if method.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                        if method.is_async {
                            self.error(member.span, "an abstract method cannot be async");
                        }
                        if method.is_generator {
                            self.error(member.span, "an abstract method cannot be a generator");
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&method.parameters));
                    self.parameters(&method.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    self.statements(
                        &method.body.statements,
                        YieldContext {
                            generator: method.is_generator,
                            match_target: false,
                            generator_finally: false,
                        },
                        false,
                    );
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    self.push_match_subject_scope();
                    self.member_name(&accessor.name, in_trailing_closure);
                    if accessor.is_async {
                        self.error(member.span, "class accessors cannot be async");
                    }
                    if accessor.modifiers.is_readonly {
                        self.error(
                            member.span,
                            "`readonly` is only valid on class fields and parameter properties",
                        );
                    }
                    if accessor.modifiers.is_abstract {
                        if !is_abstract_class {
                            self.error(
                                member.span,
                                "a non-abstract class cannot declare an abstract member",
                            );
                        }
                        if accessor.modifiers.is_static {
                            self.error(member.span, "a static class member cannot be abstract");
                        }
                        if accessor.body.is_some() {
                            self.error(member.span, "an abstract accessor cannot have a body");
                        }
                        if accessor.modifiers.access == Some(AccessModifier::Private) {
                            self.error(member.span, "an abstract class member cannot be private");
                        }
                    }
                    if matches!(member.kind, ClassMemberKind::Getter(_)) {
                        if !accessor.parameters.is_empty() {
                            self.error(member.span, "a getter cannot declare parameters");
                        }
                    } else {
                        if accessor.parameters.len() != 1 {
                            self.error(member.span, "a setter must declare exactly one parameter");
                        } else {
                            let parameter = &accessor.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "a setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if accessor.return_type.is_some() {
                            self.error(member.span, "a setter cannot declare a return type");
                        }
                    }
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&accessor.parameters));
                    self.parameters(&accessor.parameters, context, in_trailing_closure);
                    if let Some(return_type) = &accessor.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &accessor.body {
                        self.statements(&body.statements, YieldContext::default(), false);
                    }
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::Constructor(constructor) => {
                    self.push_match_subject_scope();
                    if constructor.modifiers.is_readonly {
                        self.error(member.span, "a constructor cannot be readonly");
                    }
                    self.type_parameters(&constructor.type_parameters);
                    self.static_paths
                        .push_shadow_scope(Self::parameter_binding_names(&constructor.parameters));
                    self.parameters(&constructor.parameters, context, in_trailing_closure);
                    self.statements(&constructor.body.statements, YieldContext::default(), false);
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
                ClassMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.push_match_subject_scope();
                    self.statements(&block.body.statements, YieldContext::default(), false);
                    self.pop_match_subject_scope();
                }
            }
        }
    }

    pub(super) fn interface(
        &mut self,
        interface: &InterfaceDeclaration,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.interface_depth += 1;
        for parameter in &interface.type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
        for parent in &interface.extends {
            self.type_node(parent);
        }

        let has_call = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::CallSignature(_)));
        let has_construct = interface
            .members
            .iter()
            .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)));

        if has_call && has_construct {
            self.error(
                interface.span,
                "function signature and constructor signature interfaces cannot be mixed",
            );
        } else if has_call
            && interface
                .members
                .iter()
                .any(|member| !matches!(member.kind, InterfaceMemberKind::CallSignature(_)))
        {
            self.error(
                interface.span,
                "function signature interfaces may only contain call signatures",
            );
        } else if has_construct {
            for member in &interface.members {
                if matches!(member.kind, InterfaceMemberKind::CallSignature(_)) {
                    self.error(
                        member.span,
                        "function signature and constructor signature interfaces cannot be mixed",
                    );
                }
                if matches!(member.kind, InterfaceMemberKind::IndexSignature(_)) {
                    self.error_with_code(
                        member.span,
                        "construct-signature-member",
                        "constructor signature interfaces may only declare named static-side member contracts",
                    );
                }
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if method.body.is_some() {
                        self.error(
                            member.span,
                            "constructor signature interfaces may only declare static-side member contracts",
                        );
                    }
                }
            }
        }

        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    self.member_name(&field.name, in_trailing_closure);
                    self.type_node(&field.type_node);
                }
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.member_name(&method.name, in_trailing_closure);
                    if matches!(member.kind, InterfaceMemberKind::Getter(_)) {
                        if !method.parameters.is_empty() {
                            self.error(
                                member.span,
                                "an interface getter cannot declare parameters",
                            );
                        }
                    } else if matches!(member.kind, InterfaceMemberKind::Setter(_)) {
                        if method.parameters.len() != 1 {
                            self.error(
                                member.span,
                                "an interface setter must declare exactly one parameter",
                            );
                        } else {
                            let parameter = &method.parameters[0];
                            if parameter.is_rest
                                || parameter.optional
                                || parameter.default_value.is_some()
                            {
                                self.error(
                                    parameter.span,
                                    "an interface setter parameter cannot be optional, rest, or have a default value",
                                );
                            }
                        }
                        if method.return_type.is_some() {
                            self.error(
                                member.span,
                                "an interface setter cannot declare a return type",
                            );
                        }
                    }
                    self.type_parameters(&method.type_parameters);
                    for parameter in &method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        self.type_node(return_type);
                    }
                    if let Some(body) = &method.body {
                        self.statements(
                            &body.statements,
                            YieldContext {
                                generator: method.is_generator,
                                match_target: false,
                                generator_finally: false,
                            },
                            false,
                        );
                    }
                }
                InterfaceMemberKind::CallSignature(signature)
                | InterfaceMemberKind::ConstructSignature(signature) => {
                    self.type_parameters(&signature.type_parameters);
                    for parameter in &signature.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.type_node(type_node);
                        }
                    }
                    self.type_node(&signature.return_type);
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    self.type_node(&signature.parameter_type);
                    self.type_node(&signature.type_node);
                }
            }
        }

        let _ = (context, in_trailing_closure);
        self.interface_depth -= 1;
    }

    pub(super) fn validate_type_computation_block(
        &mut self,
        block: &TypeComputationBlock,
    ) -> TypeComputationFlow {
        let mut returns = false;
        let mut saw_terminating_return = false;
        let mut terminated_with_return_never = false;
        let mut reported_unreachable = false;

        for statement in &block.statements {
            if saw_terminating_return && !reported_unreachable {
                let message = if terminated_with_return_never {
                    "unreachable statement after `return never` in a type computation block"
                } else {
                    "unreachable statement after `return` in a type computation block"
                };
                self.error_with_code(statement.span(), "unreachable-type-computation", message);
                reported_unreachable = true;
            }

            let flow = self.validate_type_computation_statement(statement);
            if flow == TypeComputationFlow::Returns {
                returns = true;
                saw_terminating_return = true;
                terminated_with_return_never = matches!(
                    statement,
                    TypeComputationStatement::Return(return_type)
                        if type_node_is_never(&return_type.type_node)
                );
            }
        }

        if returns {
            TypeComputationFlow::Returns
        } else {
            TypeComputationFlow::FallsThrough
        }
    }

    pub(super) fn type_computation_condition(&mut self, condition: &TypeNode) {
        if !is_type_computation_condition(condition) {
            self.error_with_code(
                condition.span,
                "type-computation-condition",
                "type computation conditions must be a boolean literal, `instanceof`, or `==` comparison",
            );
        }
        self.type_node(condition);
    }

    pub(super) fn validate_type_computation_statement(
        &mut self,
        statement: &TypeComputationStatement,
    ) -> TypeComputationFlow {
        match statement {
            TypeComputationStatement::TypeAlias(type_alias) => {
                self.type_parameters(&type_alias.type_parameters);
                if let TypeAliasBody::Alias(type_node) = &type_alias.body {
                    self.type_node(type_node);
                }
                TypeComputationFlow::FallsThrough
            }
            TypeComputationStatement::Return(return_type) => {
                self.type_node(&return_type.type_node);
                TypeComputationFlow::Returns
            }
            TypeComputationStatement::If(if_statement) => {
                self.type_computation_condition(&if_statement.condition);
                let then_flow = self.validate_type_computation_block(&if_statement.then_branch);
                let else_flow = if_statement
                    .else_branch
                    .as_ref()
                    .map_or(TypeComputationFlow::FallsThrough, |else_branch| {
                        self.validate_type_computation_statement(else_branch)
                    });
                if then_flow == TypeComputationFlow::Returns
                    && else_flow == TypeComputationFlow::Returns
                {
                    TypeComputationFlow::Returns
                } else {
                    TypeComputationFlow::FallsThrough
                }
            }
            TypeComputationStatement::Block(block) => self.validate_type_computation_block(block),
        }
    }

    pub(super) fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            if let Some(constraint) = &parameter.constraint {
                self.type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.type_node(default);
            }
        }
    }

    pub(super) fn member_name(&mut self, name: &MemberName, in_trailing_closure: bool) {
        if let MemberName::Computed(expression) = name {
            self.expression(expression, YieldContext::default(), in_trailing_closure);
        }
    }

    pub(super) fn parameters(
        &mut self,
        parameters: &[Parameter],
        _context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for parameter in parameters {
            self.binding_pattern(
                &parameter.pattern,
                YieldContext::default(),
                in_trailing_closure,
            );
            if let Some(type_node) = &parameter.type_node {
                self.type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.expression(default_value, YieldContext::default(), in_trailing_closure);
            }
            let type_node = if parameter.optional || parameter.is_rest {
                None
            } else {
                parameter.type_node.as_ref()
            };
            self.declare_match_binding(&parameter.pattern, type_node);
        }
    }

    pub(super) fn binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        let BindingPattern::Array(array) = pattern else {
            return;
        };
        for element in &array.elements {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    self.binding_pattern(pattern, context, in_trailing_closure);
                    if let Some(default_value) = default_value {
                        self.expression(default_value, context, in_trailing_closure);
                    }
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => {
                    self.binding_pattern(&rest.pattern, context, in_trailing_closure);
                }
            }
        }
    }

    pub(super) fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => self.type_node(type_node),
            PatternKind::Or(alternatives) => {
                let mut expected = None;
                for alternative in alternatives {
                    self.pattern(alternative);
                    let mut bindings = Vec::new();
                    pattern_bindings(alternative, &mut bindings);
                    let mut names = HashSet::new();
                    for binding in &bindings {
                        if !names.insert(binding.name.clone()) {
                            self.error(
                                binding.span,
                                format!(
                                    "binding `{}` is repeated within one pattern alternative",
                                    binding.name
                                ),
                            );
                        }
                    }
                    if let Some(expected) = &expected {
                        if names != *expected {
                            self.error(
                                alternative.span,
                                "all `||` pattern alternatives must bind the same variable names",
                            );
                        }
                    } else {
                        expected = Some(names);
                    }
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.pattern(element);
                }
                self.reject_duplicate_pattern_bindings(&array.elements);
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.pattern(element);
                    }
                    self.reject_duplicate_pattern_bindings(payload);
                }
            }
            PatternKind::Rest(inner) => {
                self.pattern(inner);
            }
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
        }
    }

    pub(super) fn reject_duplicate_pattern_bindings(&mut self, patterns: &[Pattern]) {
        let mut bindings = Vec::new();
        for pattern in patterns {
            pattern_bindings(pattern, &mut bindings);
        }
        let mut names = HashSet::new();
        for binding in bindings {
            if !names.insert(binding.name.clone()) {
                self.error(
                    binding.span,
                    format!(
                        "binding `{}` is repeated within one pattern alternative",
                        binding.name
                    ),
                );
            }
        }
    }

    pub(super) fn expression(
        &mut self,
        expression: &Expression,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        match &expression.kind {
            ExpressionKind::Identifier(_)
            | ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.expression(expression, context, in_trailing_closure);
                        }
                        ArrayElement::Spread(spread) => {
                            self.expression(&spread.argument, context, in_trailing_closure);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => {
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Unary { operand, .. } => {
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Update { operand, .. } => {
                if !is_valid_update_target(operand) {
                    self.error(operand.span, "invalid update target");
                }
                self.expression(operand, context, in_trailing_closure);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left, context, in_trailing_closure);
                self.expression(right, context, in_trailing_closure);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.expression(value, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expression(condition, context, in_trailing_closure);
                self.expression(when_true, context, in_trailing_closure);
                self.expression(when_false, context, in_trailing_closure);
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if !is_valid_assignment_target(target) {
                    self.error(target.span, "invalid assignment target");
                }
                if *operator != AssignmentOperator::Assign
                    && matches!(target.kind, ExpressionKind::ArrayLiteral(_))
                {
                    self.error(
                        target.span,
                        "destructuring assignment only supports the `=` operator",
                    );
                }
                self.expression(target, context, in_trailing_closure);
                self.expression(value, context, in_trailing_closure);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                if !self.in_macro
                    && self
                        .semantics
                        .macro_context_binding(callee)
                        .is_some_and(|binding| {
                            !self
                                .match_subject_scopes
                                .iter()
                                .any(|scope| scope.contains_key(binding))
                        })
                {
                    self.error_with_code(
                        expression.span,
                        "invalid-macro-context",
                        "`useMacroContext()` is only available during macro expansion",
                    );
                }
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Member { object, .. } => {
                self.expression(object, context, in_trailing_closure);
            }
            ExpressionKind::Index {
                object,
                index,
                optional: _,
            } => {
                self.expression(object, context, in_trailing_closure);
                self.expression(index, context, in_trailing_closure);
                self.module_expression_strings
                    .record(index, self.static_paths.property_key(index));
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.expression(callee, context, in_trailing_closure);
                for type_argument in type_arguments {
                    self.type_node(type_argument);
                }
                self.call_arguments(arguments, context, in_trailing_closure);
                if let Some(closure) = trailing_closure {
                    self.arrow(closure, context, true);
                }
            }
            ExpressionKind::Await(inner) => {
                if in_trailing_closure {
                    self.error(
                        expression.span,
                        "`await` is not allowed in a trailing closure; use an explicit async arrow function",
                    );
                }
                self.expression(inner, context, in_trailing_closure);
            }
            ExpressionKind::Yield(yield_expression) => {
                if yield_expression.delegate && yield_expression.argument.is_none() {
                    self.error(
                        yield_expression.span,
                        "`yield*` requires a delegation operand",
                    );
                }
                if context.generator_finally && !context.match_target {
                    self.error(
                        yield_expression.span,
                        "a generator cannot yield from a `finally` block",
                    );
                }
                if yield_expression.delegate {
                    if context.match_target {
                        self.error(
                            yield_expression.span,
                            "`yield*` is not allowed in a match branch",
                        );
                    } else if !context.generator {
                        self.error(
                            yield_expression.span,
                            "`yield*` is only allowed inside a generator function",
                        );
                    }
                } else if !context.match_target && !context.generator {
                    self.error(
                        yield_expression.span,
                        "`yield` is only allowed in a generator function or match branch",
                    );
                }
                if let Some(argument) = &yield_expression.argument {
                    self.expression(argument, context, in_trailing_closure);
                }
            }
            ExpressionKind::Arrow(arrow) => {
                self.arrow(arrow, context, false);
            }
            ExpressionKind::Function(function) => {
                self.function_expression(function, context, in_trailing_closure);
            }
            ExpressionKind::Class(class) => {
                self.class_parts(
                    class.is_abstract,
                    &class.type_parameters,
                    class.extends.as_ref(),
                    &class.implements,
                    &class.members,
                    context,
                    in_trailing_closure,
                );
            }
            ExpressionKind::Import(import) => {
                if let Some(path) = self.static_paths.resolve(&import.argument) {
                    if !matches!(import.argument.kind, ExpressionKind::StringLiteral(_)) {
                        self.module_expression_strings
                            .computed_imports
                            .push(import.argument.span);
                    }
                    self.module_expression_strings
                        .record(&import.argument, Some(path));
                } else {
                    self.error(
                        import.argument.span,
                        "dynamic import requires a compile-time determinable module path",
                    );
                }
                self.expression(&import.argument, context, in_trailing_closure);
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.expression(inner, context, in_trailing_closure);
                self.type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                let subject_domain =
                    self.match_subject_domain_for_expression(&match_expression.subject);
                self.expression(&match_expression.subject, context, in_trailing_closure);
                self.check_match_reachability(match_expression, subject_domain.as_ref());
                for arm in &match_expression.arms {
                    self.pattern(&arm.pattern);
                    let arm_context = YieldContext {
                        generator: context.generator,
                        match_target: true,
                        generator_finally: context.generator_finally,
                    };
                    self.push_match_subject_scope();
                    let mut bindings = Vec::new();
                    pattern_bindings(&arm.pattern, &mut bindings);
                    let shadow_names = bindings
                        .iter()
                        .map(|binding| binding.name.clone())
                        .collect::<Vec<_>>();
                    for binding in bindings {
                        self.declare_match_name(binding.name.clone(), None);
                    }
                    self.static_paths.push_shadow_scope(shadow_names);
                    if let Some(guard) = &arm.guard {
                        self.expression(guard, arm_context, in_trailing_closure);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.expression(expression, arm_context, in_trailing_closure);
                        }
                        MatchArmBody::Block(block) => {
                            self.block(block, arm_context, in_trailing_closure);
                        }
                    }
                    self.static_paths.pop_scope();
                    self.pop_match_subject_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for embedded in &template.expressions {
                    self.expression(embedded, context, in_trailing_closure);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.expression(&interpolation.expression, context, in_trailing_closure);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                if self.annotation_value_depth == 0 {
                    self.error(
                        expression.span,
                        "annotations are not expressions; use `@` only in declaration positions or nested annotation arguments",
                    );
                } else {
                    self.annotation_arguments(annotation, context, in_trailing_closure);
                }
            }
        }
    }

    pub(super) fn call_arguments(
        &mut self,
        arguments: &[CallArgument],
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                CallArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
    }

    pub(super) fn annotation_arguments(
        &mut self,
        annotation: &Annotation,
        context: YieldContext,
        in_trailing_closure: bool,
    ) {
        self.annotation_value_depth += 1;
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => {
                    self.expression(expression, context, in_trailing_closure);
                }
                AnnotationArgument::Type(type_node) => {
                    self.type_node(type_node);
                }
                AnnotationArgument::Spread(spread) => {
                    self.expression(&spread.argument, context, in_trailing_closure);
                }
            }
        }
        self.annotation_value_depth -= 1;
    }

    pub(super) fn type_node(&mut self, type_node: &TypeNode) {
        if self.interface_depth > 0 && matches!(type_node.kind, TypeNodeKind::Function(_)) {
            self.error(
                type_node.span,
                "interface declarations cannot use inline arrow function types; refer to a named function interface",
            );
        }

        match &type_node.kind {
            TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
                for argument in arguments {
                    self.type_node(argument);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if self.infer_allowed == 0 {
                    self.error(
                        type_node.span,
                        "`infer` is only valid in conditional `extends` clauses and type-match patterns",
                    );
                }
                if let Some(constraint) = constraint {
                    self.type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard => {
                if self.wildcard_allowed == 0 {
                    self.error(
                        type_node.span,
                        "the wildcard type is only valid in type-match patterns",
                    );
                }
            }
            TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.type_node(object_type);
                self.type_node(index_type);
            }
            TypeNodeKind::Readonly(inner) => {
                if !is_readonly_type_operand(inner) {
                    self.error(
                        type_node.span,
                        "`readonly` is only valid on array and tuple types",
                    );
                }
                self.type_node(inner);
            }
            TypeNodeKind::Tuple(elements)
            | TypeNodeKind::Union(elements)
            | TypeNodeKind::Intersection(elements) => {
                for element in elements {
                    self.type_node(element);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.type_node(&parameter.type_node);
                }
                self.type_node(&function.type_node);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.type_node(check_type);
                self.infer_allowed += 1;
                self.type_node(extends_type);
                self.infer_allowed -= 1;
                self.type_node(true_type);
                self.type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.type_node(left);
                self.type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.type_node(&property.type_node);
                        }
                        TypeMemberKind::Method(method) => {
                            self.type_parameters(&method.type_parameters);
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Getter(method) => {
                            if !method.parameters.is_empty() {
                                self.error(method.span, "a getter cannot declare parameters");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::Setter(method) => {
                            if method.parameters.len() != 1 {
                                self.error(
                                    method.span,
                                    "a setter must declare exactly one parameter",
                                );
                            } else {
                                let parameter = &method.parameters[0];
                                if parameter.is_rest || parameter.optional {
                                    self.error(
                                        parameter.span,
                                        "a setter parameter cannot be optional or rest",
                                    );
                                }
                            }
                            if method.return_type.is_some() {
                                self.error(method.span, "a setter cannot declare a return type");
                            }
                            for parameter in &method.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.type_node(return_type);
                            }
                        }
                        TypeMemberKind::CallSignature(signature)
                        | TypeMemberKind::ConstructSignature(signature) => {
                            self.type_parameters(&signature.type_parameters);
                            for parameter in &signature.parameters {
                                self.type_node(&parameter.type_node);
                            }
                            self.type_node(&signature.type_node);
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.type_node(&signature.parameter_type);
                            self.type_node(&signature.type_node);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.type_node(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.type_node(name_type);
                }
                self.type_node(&mapped.value_type);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.type_node(&match_expression.subject);
                self.check_type_match_reachability(match_expression);
                for arm in &match_expression.arms {
                    if let Some(span) = first_inline_function_type(&arm.pattern)
                        .or_else(|| first_anonymous_callable_signature(&arm.pattern))
                    {
                        self.error(
                            span,
                            "type match patterns must refer to a named function interface instead of an inline arrow function type",
                        );
                    }
                    self.infer_allowed += 1;
                    self.wildcard_allowed += 1;
                    self.type_node(&arm.pattern);
                    self.wildcard_allowed -= 1;
                    self.infer_allowed -= 1;
                    if let Some(guard) = &arm.guard {
                        self.type_computation_condition(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            let mut terminated_with_yield = false;
                            let mut reported_unreachable = false;
                            for (index, statement) in block.statements.iter().enumerate() {
                                let statement_span = match statement {
                                    TypeMatchBlockStatement::Yield { span, .. }
                                    | TypeMatchBlockStatement::Return { span, .. }
                                    | TypeMatchBlockStatement::Expression { span, .. } => *span,
                                };
                                if terminated_with_yield && !reported_unreachable {
                                    self.error_with_code(
                                        statement_span,
                                        "unreachable-type-computation",
                                        "unreachable statement after `yield` in a type match block",
                                    );
                                    reported_unreachable = true;
                                }
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. } => {
                                        self.type_node(type_node);
                                        terminated_with_yield = true;
                                    }
                                    TypeMatchBlockStatement::Expression {
                                        span,
                                        type_node,
                                        has_semicolon,
                                    } => {
                                        if !has_semicolon && index + 1 != block.statements.len() {
                                            self.error(
                                                *span,
                                                "a type match block expression without a semicolon must be the final statement",
                                            );
                                        }
                                        self.type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
