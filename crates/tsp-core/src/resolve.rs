use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub diagnostics: Vec<Diagnostic>,
}

pub fn resolve(source_file: &SourceFile) -> Resolution {
    let mut resolver = Resolver::new();
    resolver.resolve_source_file(source_file);
    Resolution {
        diagnostics: resolver.diagnostics,
    }
}

pub fn resolve_source(source: &str) -> Result<SourceFile, Vec<Diagnostic>> {
    let source_file = crate::parse(source)?;
    let resolution = resolve(&source_file);
    if resolution.diagnostics.is_empty() {
        Ok(source_file)
    } else {
        Err(resolution.diagnostics)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BindingKind {
    Let,
    Const,
    Function,
    Class,
    Constructor,
    Enum,
    Parameter,
    Import,
    Builtin,
}

impl BindingKind {
    fn is_assignable(self) -> bool {
        matches!(self, Self::Let | Self::Parameter)
    }
}

#[derive(Debug, Clone, Copy)]
struct Binding {
    kind: BindingKind,
    initialized: bool,
    scope_id: usize,
    type_id: Option<usize>,
}

#[derive(Debug, Clone)]
enum StaticType {
    Tuple(usize),
    Class(String),
}

#[derive(Debug, Clone, Default)]
struct ClassInfo {
    readonly_fields: HashSet<String>,
    base: Option<String>,
}

#[derive(Debug, Clone)]
struct ClassContext {
    name: String,
    readonly_initialization: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FunctionSignature {
    parameters: Vec<ParameterSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParameterSignature {
    optional: bool,
    is_rest: bool,
    type_key: Option<String>,
}

struct Scope {
    id: usize,
    is_function_boundary: bool,
    values: HashMap<String, Binding>,
    type_parameters: HashSet<String>,
    function_overloads: HashMap<String, Vec<FunctionSignature>>,
}

#[derive(Debug, Clone, Copy)]
struct Context {
    returns_allowed: bool,
    await_allowed: bool,
    this_allowed: bool,
    super_allowed: bool,
    break_allowed: bool,
    continue_allowed: bool,
}

struct Resolver {
    diagnostics: Vec<Diagnostic>,
    scopes: Vec<Scope>,
    contexts: Vec<Context>,
    class_contexts: Vec<ClassContext>,
    classes: HashMap<String, ClassInfo>,
    types: Vec<StaticType>,
    next_scope_id: usize,
}

impl Resolver {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            scopes: Vec::new(),
            contexts: vec![Context {
                returns_allowed: false,
                await_allowed: true,
                this_allowed: false,
                super_allowed: false,
                break_allowed: false,
                continue_allowed: false,
            }],
            class_contexts: Vec::new(),
            classes: HashMap::new(),
            types: Vec::new(),
            next_scope_id: 1,
        }
    }

    fn resolve_source_file(&mut self, source_file: &SourceFile) {
        self.push_scope();
        self.install_builtins();
        self.push_scope();

        self.predeclare_scope_bindings(&source_file.statements);
        for statement in &source_file.statements {
            self.resolve_statement(statement, true);
        }
        self.resolve_export_lists(&source_file.statements);

        self.pop_scope();
        self.pop_scope();
    }

    fn push_scope(&mut self) {
        self.push_scope_with_boundary(false);
    }

    fn push_function_scope(&mut self) {
        self.push_scope_with_boundary(true);
    }

    fn push_scope_with_boundary(&mut self, is_function_boundary: bool) {
        let id = self.next_scope_id;
        self.next_scope_id += 1;
        self.scopes.push(Scope {
            id,
            is_function_boundary,
            values: HashMap::new(),
            type_parameters: HashSet::new(),
            function_overloads: HashMap::new(),
        });
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn install_builtins(&mut self) {
        for name in [
            "Number",
            "String",
            "Boolean",
            "Error",
            "Promise",
            "Array",
            "Map",
            "Set",
            "Object",
            "Function",
            "AbortController",
            "AbortSignal",
            "NaN",
            "Infinity",
        ] {
            let scope = self.scopes.last_mut().expect("scope exists");
            let scope_id = scope.id;
            scope.values.insert(
                name.to_owned(),
                Binding {
                    kind: BindingKind::Builtin,
                    initialized: true,
                    scope_id,
                    type_id: None,
                },
            );
        }
    }

    fn predeclare_scope_bindings(&mut self, statements: &[Statement]) {
        for statement in statements {
            self.predeclare_statement_binding(statement);
        }
    }

    fn predeclare_statement_binding(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Import(import) => self.predeclare_import(import),
            StatementKind::Function(function) => self.declare_function(function),
            StatementKind::Class(class) if !class.name.name.is_empty() => {
                self.register_class(&class.name.name, class.extends.as_ref(), &class.members);
                self.declare(&class.name, BindingKind::Class, false);
            }
            StatementKind::Interface(interface) => {
                self.register_interface(interface);
            }
            StatementKind::Enum(enum_declaration) => {
                self.declare(&enum_declaration.name, BindingKind::Enum, false);
            }
            StatementKind::Variable(variable) => self.predeclare_variable(variable),
            StatementKind::Using(using_statement) => {
                for declaration in &using_statement.declarations {
                    self.declare(&declaration.name, BindingKind::Const, false);
                }
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.predeclare_statement_binding(inner);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn predeclare_import(&mut self, import: &ImportDeclaration) {
        for local in import_bindings(import) {
            self.declare(local, BindingKind::Import, false);
        }
    }

    fn initialize_import(&mut self, import: &ImportDeclaration) {
        for local in import_bindings(import) {
            if self.current_scope_contains(&local.name) {
                self.initialize_binding_if_kind(local, BindingKind::Import);
            } else {
                self.declare(local, BindingKind::Import, true);
            }
        }
    }

    fn predeclare_variable(&mut self, variable: &VariableStatement) {
        let kind = match variable.kind {
            VariableKind::Let => BindingKind::Let,
            VariableKind::Const => BindingKind::Const,
        };
        for declaration in &variable.declarations {
            self.declare_binding_pattern(&declaration.pattern, kind, false);
            if let Some(type_node) = &declaration.type_node {
                let type_id = self.static_type_for_annotation(type_node);
                if let Some(identifier) = declaration.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, type_id);
                }
            }
        }
    }

    fn ensure_binding_pattern_declared(&mut self, pattern: &BindingPattern, kind: BindingKind) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, kind, false);
                }
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.ensure_binding_pattern_declared(pattern, kind);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.ensure_binding_pattern_declared(&rest.pattern, kind);
                        }
                    }
                }
            }
        }
    }

    fn declare(&mut self, name: &Identifier, kind: BindingKind, initialized: bool) -> bool {
        let existing = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&name.name))
            .copied();

        if let Some(existing) = existing {
            if existing.kind == BindingKind::Function && kind == BindingKind::Function {
                return true;
            }
            self.diagnostics.push(Diagnostic::error(
                name.span,
                format!("duplicate binding `{}`", name.name),
            ));
            return false;
        }

        let scope = self.scopes.last_mut().expect("scope exists");
        let scope_id = scope.id;
        scope.values.insert(
            name.name.clone(),
            Binding {
                kind,
                initialized,
                scope_id,
                type_id: None,
            },
        );
        true
    }

    fn register_class(
        &mut self,
        class_name: &str,
        extends: Option<&ClassHeritage>,
        members: &[ClassMember],
    ) {
        let mut readonly_fields = HashSet::new();
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_readonly => {
                    if let Some(name) = member_name_key(&field.name) {
                        readonly_fields.insert(name);
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    for parameter in &constructor.parameters {
                        if parameter
                            .modifiers
                            .iter()
                            .any(|modifier| matches!(modifier, ParameterModifier::Readonly))
                        {
                            if let Some(identifier) = parameter.pattern.as_identifier() {
                                readonly_fields.insert(identifier.name.clone());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let base = extends.and_then(|heritage| match heritage {
            ClassHeritage::Type(type_node) => type_node_class_name(type_node),
            ClassHeritage::Expression(expression) => {
                direct_identifier(expression).map(|identifier| identifier.name.clone())
            }
        });
        self.classes.insert(
            class_name.to_owned(),
            ClassInfo {
                readonly_fields,
                base,
            },
        );
    }

    fn register_interface(&mut self, interface: &InterfaceDeclaration) {
        let mut readonly_fields = HashSet::new();
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) if field.modifiers.is_readonly => {
                    if let Some(name) = member_name_key(&field.name) {
                        readonly_fields.insert(name);
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) if signature.readonly => {
                    readonly_fields.insert(format!("[{}]", signature.parameter_name.name));
                }
                _ => {}
            }
        }
        let base = interface.extends.first().and_then(type_node_class_name);
        self.classes.insert(
            interface.name.name.clone(),
            ClassInfo {
                readonly_fields,
                base,
            },
        );
    }

    fn is_readonly_field(&self, class_name: &str, field: &str) -> bool {
        let mut current = Some(class_name);
        let mut visited = HashSet::new();
        while let Some(class_name) = current {
            if !visited.insert(class_name) {
                break;
            }
            let Some(info) = self.classes.get(class_name) else {
                break;
            };
            if info.readonly_fields.contains(field) {
                return true;
            }
            current = info.base.as_deref();
        }
        false
    }

    fn intern_type(&mut self, static_type: StaticType) -> usize {
        if let Some(index) = self
            .types
            .iter()
            .position(|candidate| static_type_key(candidate) == static_type_key(&static_type))
        {
            return index;
        }
        let index = self.types.len();
        self.types.push(static_type);
        index
    }

    fn set_binding_type(&mut self, name: &str, type_id: Option<usize>) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.type_id = type_id;
        }
    }

    fn binding_static_type(&self, binding: Binding) -> Option<StaticType> {
        binding
            .type_id
            .and_then(|index| self.types.get(index))
            .cloned()
    }

    fn static_type_for_annotation(&mut self, type_node: &TypeNode) -> Option<usize> {
        let static_type = match &type_node.kind {
            TypeNodeKind::Named { name, .. } => StaticType::Class(name.name.clone()),
            TypeNodeKind::Parenthesized(inner) => {
                return self.static_type_for_annotation(inner);
            }
            TypeNodeKind::Readonly(inner) => {
                return self.static_type_for_annotation(inner);
            }
            TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                StaticType::Tuple(elements.len())
            }
            _ => return None,
        };
        Some(self.intern_type(static_type))
    }

    fn static_type_for_expression(&mut self, expression: &Expression) -> Option<usize> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => return self.static_type_for_expression(inner),
            ExpressionKind::Call { callee, .. } | ExpressionKind::New { callee, .. } => {
                let identifier = direct_identifier(callee)?;
                if self.classes.contains_key(&identifier.name) {
                    return Some(self.intern_type(StaticType::Class(identifier.name.clone())));
                }
            }
            _ => {}
        }
        None
    }

    fn declare_function(&mut self, function: &FunctionDeclaration) {
        if function.name.name.is_empty() {
            return;
        }

        let existing_kind = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&function.name.name))
            .map(|binding| binding.kind);
        if existing_kind != Some(BindingKind::Function)
            && !self.declare(&function.name, BindingKind::Function, true)
        {
            return;
        }

        let signature = function_signature(&function.parameters);
        let name = function.name.name.clone();
        let duplicate = {
            let scope = self.scopes.last_mut().expect("scope exists");
            let signatures = scope.function_overloads.entry(name.clone()).or_default();
            if signatures.contains(&signature) {
                true
            } else {
                signatures.push(signature);
                false
            }
        };

        if duplicate {
            self.diagnostics.push(Diagnostic::error(
                function.name.span,
                format!(
                    "duplicate function overload `{}` with the same parameter signature",
                    name
                ),
            ));
        }
    }

    fn declare_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        kind: BindingKind,
        initialized: bool,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.declare(identifier, kind, initialized);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.declare_binding_pattern(pattern, kind, initialized);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.declare_binding_pattern(&rest.pattern, kind, initialized);
                        }
                    }
                }
            }
        }
    }

    fn initialize_binding_pattern(&mut self, pattern: &BindingPattern) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.initialize_binding(&identifier.name);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.initialize_binding_pattern(pattern);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.initialize_binding_pattern(&rest.pattern);
                        }
                    }
                }
            }
        }
    }

    fn resolve_binding_pattern_defaults(&mut self, pattern: &BindingPattern) {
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
                    self.resolve_binding_pattern_defaults(pattern);
                    if let Some(default_value) = default_value {
                        self.resolve_expression(default_value);
                    }
                }
                ArrayBindingElement::Hole(_) => {}
                ArrayBindingElement::Rest(rest) => {
                    self.resolve_binding_pattern_defaults(&rest.pattern);
                }
            }
        }
    }

    fn initialize_binding(&mut self, name: &str) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.initialized = true;
        }
    }

    fn initialize_binding_if_kind(&mut self, name: &Identifier, kind: BindingKind) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(&name.name))
        {
            if binding.kind == kind {
                binding.initialized = true;
            }
        }
    }

    fn ensure_declared_initialized(&mut self, name: &Identifier, kind: BindingKind) {
        if self.current_scope_contains(&name.name) {
            self.initialize_binding(&name.name);
        } else {
            self.declare(name, kind, true);
        }
    }

    fn declare_type_parameters(&mut self, type_parameters: &[TypeParameter]) {
        let scope = self.scopes.last_mut().expect("scope exists");
        for parameter in type_parameters {
            scope.type_parameters.insert(parameter.name.name.clone());
        }
    }

    fn is_type_parameter(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .any(|scope| scope.type_parameters.contains(name))
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.values.get(name).copied())
    }

    fn check_binding_initialized(&mut self, identifier: &Identifier, binding: Binding) {
        if binding.initialized || self.binding_access_is_deferred(binding.scope_id) {
            return;
        }
        self.diagnostics.push(Diagnostic::error(
            identifier.span,
            format!(
                "cannot access `{}` before its declaration (temporal dead zone)",
                identifier.name
            ),
        ));
    }

    fn binding_access_is_deferred(&self, binding_scope_id: usize) -> bool {
        let mut passed_binding_scope = false;
        for scope in &self.scopes {
            if scope.id == binding_scope_id {
                passed_binding_scope = true;
                continue;
            }
            if passed_binding_scope && scope.is_function_boundary {
                return true;
            }
        }
        false
    }

    fn resolve_identifier(&mut self, identifier: &Identifier) {
        if let Some(binding) = self.lookup(&identifier.name) {
            self.check_binding_initialized(identifier, binding);
        } else if self.is_type_parameter(&identifier.name) {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used as a value",
                    identifier.name
                ),
            ));
        } else {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!("cannot find name `{}`", identifier.name),
            ));
        }
    }

    fn resolve_direct_callee(&mut self, callee: &Expression, is_new: bool) -> bool {
        let Some(identifier) = direct_identifier(callee) else {
            return false;
        };

        if let Some(binding) = self.lookup(&identifier.name) {
            self.check_binding_initialized(identifier, binding);
            if is_new && binding.kind == BindingKind::Function {
                self.diagnostics.push(Diagnostic::error(
                    identifier.span,
                    format!(
                        "cannot construct ordinary function `{}`; ordinary functions are not constructors",
                        identifier.name
                    ),
                ));
            }
            return true;
        }

        if self.is_type_parameter(&identifier.name) {
            let use_site = if is_new {
                "as a constructor"
            } else {
                "as a value"
            };
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used {}",
                    identifier.name, use_site
                ),
            ));
            return true;
        }

        false
    }

    fn current_scope_contains(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.values.contains_key(name))
    }

    fn context(&self) -> Context {
        *self.contexts.last().expect("context exists")
    }

    fn push_context(&mut self, context: Context) {
        self.contexts.push(context);
    }

    fn pop_context(&mut self) {
        self.contexts.pop();
    }

    fn push_class_context(&mut self, name: &str, readonly_initialization: bool) {
        self.class_contexts.push(ClassContext {
            name: name.to_owned(),
            readonly_initialization,
        });
    }

    fn pop_class_context(&mut self) {
        self.class_contexts.pop();
    }

    fn class_context(&self) -> Option<&ClassContext> {
        self.class_contexts.last()
    }

    fn resolve_statement(&mut self, statement: &Statement, is_module_scope: bool) {
        match &statement.kind {
            StatementKind::Import(import) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "import declarations are only allowed at module top level",
                    ));
                }
                self.initialize_import(import);
            }
            StatementKind::Export(export) => {
                if !is_module_scope {
                    self.diagnostics.push(Diagnostic::error(
                        statement.span,
                        "export declarations are only allowed at module top level",
                    ));
                    return;
                }
                self.resolve_export(export);
            }
            StatementKind::Function(function) => {
                if !function.name.name.is_empty()
                    && !self.current_scope_contains(&function.name.name)
                {
                    self.declare_function(function);
                }
                self.resolve_function(function);
            }
            StatementKind::Class(class) => {
                if !class.name.name.is_empty() {
                    self.ensure_declared_initialized(&class.name, BindingKind::Class);
                }
                self.resolve_class(class);
            }
            StatementKind::Enum(enum_declaration) => {
                self.ensure_declared_initialized(&enum_declaration.name, BindingKind::Enum);
                self.resolve_enum(enum_declaration);
            }
            StatementKind::Interface(interface) => {
                let kind = if interface_has_construct_signature(interface) {
                    BindingKind::Constructor
                } else {
                    BindingKind::Class
                };
                self.declare(&interface.name, kind, true);
                self.push_scope();
                self.declare_type_parameters(&interface.type_parameters);
                for member in &interface.members {
                    if let InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) = &member.kind
                    {
                        if let Some(body) = &method.body {
                            self.resolve_callable(
                                &method.type_parameters,
                                &method.parameters,
                                &body.statements,
                                true,
                                method.is_async,
                            );
                        }
                    }
                }
                self.pop_scope();
            }
            StatementKind::Namespace(namespace) => {
                if let Some(segment) = namespace.name.segments.last() {
                    self.declare(segment, BindingKind::Const, true);
                }
                self.push_scope();
                self.predeclare_scope_bindings(&namespace.body);
                for statement in &namespace.body {
                    self.resolve_statement(statement, true);
                }
                self.pop_scope();
            }
            StatementKind::Annotation(annotation) => {
                self.declare(&annotation.name, BindingKind::Const, true);
                if let Some(constructor) = &annotation.constructor {
                    self.resolve_callable(
                        &[],
                        &constructor.parameters,
                        &constructor.body.statements,
                        true,
                        false,
                    );
                }
            }
            StatementKind::Macro(macro_declaration) => {
                self.declare(&macro_declaration.name, BindingKind::Function, true);
                self.resolve_callable(
                    &macro_declaration.type_parameters,
                    &macro_declaration.parameters,
                    &macro_declaration.body.statements,
                    false,
                    false,
                );
            }
            StatementKind::DeclareGlobal(declare_global) => {
                self.push_scope();
                self.predeclare_scope_bindings(&declare_global.body);
                for statement in &declare_global.body {
                    self.resolve_statement(statement, true);
                }
                self.pop_scope();
            }
            StatementKind::Variable(variable) => self.resolve_variable(variable),
            StatementKind::Return(return_statement) => {
                if !self.context().returns_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        return_statement.span,
                        "`return` is only allowed inside a function or arrow function",
                    ));
                }
                if let Some(argument) = &return_statement.argument {
                    self.resolve_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.resolve_expression(&if_statement.condition);
                self.resolve_statement(&if_statement.then_branch, false);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.resolve_statement(else_branch, false);
                }
            }
            StatementKind::While(while_statement) => {
                self.resolve_expression(&while_statement.condition);
                self.resolve_loop_body(&while_statement.body);
            }
            StatementKind::DoWhile(do_while_statement) => {
                self.resolve_loop_body(&do_while_statement.body);
                self.resolve_expression(&do_while_statement.condition);
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => self.resolve_variable(variable),
                        ForInitializer::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.resolve_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.resolve_expression(update);
                }
                self.resolve_loop_body(&for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in_statement) => {
                self.resolve_expression(&for_in_statement.expression);
                self.push_scope();
                self.resolve_for_each_binding(&for_in_statement.binding);
                self.resolve_loop_body(&for_in_statement.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of_statement) => {
                if for_of_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        for_of_statement.span,
                        "`for await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(&for_of_statement.expression);
                self.push_scope();
                self.resolve_for_each_binding(&for_of_statement.binding);
                self.resolve_loop_body(&for_of_statement.body);
                self.pop_scope();
            }
            StatementKind::Break(break_statement) => {
                if !self.context().break_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        break_statement.span,
                        "`break` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Continue(continue_statement) => {
                if !self.context().continue_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        continue_statement.span,
                        "`continue` is only allowed inside a loop",
                    ));
                }
            }
            StatementKind::Try(try_statement) => self.resolve_try(try_statement),
            StatementKind::Using(using_statement) => {
                if using_statement.is_await && !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        using_statement.span,
                        "`await using` is only allowed at module top level or inside an async function",
                    ));
                }
                for declaration in &using_statement.declarations {
                    if !self.current_scope_contains(&declaration.name.name) {
                        self.declare(&declaration.name, BindingKind::Const, false);
                    }
                    if let Some(type_node) = &declaration.type_node {
                        let type_id = self.static_type_for_annotation(type_node);
                        self.set_binding_type(&declaration.name.name, type_id);
                    }
                }
                for declaration in &using_statement.declarations {
                    self.resolve_expression(&declaration.initializer);
                    self.initialize_binding_if_kind(&declaration.name, BindingKind::Const);
                }
            }
            StatementKind::Block(block) => self.resolve_block(block),
            StatementKind::Expression(expression_statement) => {
                self.resolve_expression(&expression_statement.expression);
            }
            StatementKind::Empty => {}
        }
    }

    fn resolve_export(&mut self, export: &ExportDeclaration) {
        match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                self.resolve_statement(inner, true);
            }
            ExportKind::DefaultExpression(expression) => {
                self.resolve_expression(expression);
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => {}
        }
    }

    fn resolve_variable(&mut self, variable: &VariableStatement) {
        let kind = match variable.kind {
            VariableKind::Let => BindingKind::Let,
            VariableKind::Const => BindingKind::Const,
        };
        for declaration in &variable.declarations {
            self.ensure_binding_pattern_declared(&declaration.pattern, kind);
        }

        for declaration in &variable.declarations {
            let declared_type = match &declaration.type_node {
                Some(type_node) => self.static_type_for_annotation(type_node),
                None => None,
            };
            if let Some(initializer) = &declaration.initializer {
                self.resolve_expression(initializer);
            } else {
                if matches!(declaration.pattern, BindingPattern::Array(_)) {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "array destructuring declarations require an initializer",
                    ));
                }
                if variable.kind == VariableKind::Const {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "`const` declarations require an initializer",
                    ));
                }
            }

            self.initialize_binding_pattern(&declaration.pattern);
            if let Some(identifier) = declaration.pattern.as_identifier() {
                let inferred_type = if declaration.type_node.is_none() {
                    declaration
                        .initializer
                        .as_ref()
                        .and_then(|initializer| self.static_type_for_expression(initializer))
                } else {
                    None
                };
                self.set_binding_type(&identifier.name, declared_type.or(inferred_type));
            }
            self.resolve_binding_pattern_defaults(&declaration.pattern);
        }
    }

    fn resolve_for_each_binding(&mut self, binding: &ForEachBinding) {
        match binding {
            ForEachBinding::Variable(variable) => {
                let kind = match variable.kind {
                    VariableKind::Let => BindingKind::Let,
                    VariableKind::Const => BindingKind::Const,
                };
                for declaration in &variable.declarations {
                    self.ensure_binding_pattern_declared(&declaration.pattern, kind);
                }
                for declaration in &variable.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        let type_id = self.static_type_for_annotation(type_node);
                        if let Some(identifier) = declaration.pattern.as_identifier() {
                            self.set_binding_type(&identifier.name, type_id);
                        }
                    }
                    if let Some(initializer) = &declaration.initializer {
                        self.diagnostics.push(Diagnostic::error(
                            declaration.span,
                            "for...in and for...of declarations cannot have an initializer",
                        ));
                        self.resolve_expression(initializer);
                    }
                    self.initialize_binding_pattern(&declaration.pattern);
                }
            }
            ForEachBinding::Expression(expression) => {
                self.check_assignment_target(expression);
                self.resolve_expression(expression);
            }
        }
    }

    fn resolve_loop_body(&mut self, body: &Statement) {
        let context = self.context();
        self.push_context(Context {
            break_allowed: true,
            continue_allowed: true,
            ..context
        });
        self.resolve_statement(body, false);
        self.pop_context();
    }

    fn resolve_try(&mut self, try_statement: &TryStatement) {
        self.resolve_block(&try_statement.body);

        for (index, catch_clause) in try_statement.catch_clauses.iter().enumerate() {
            if catch_clause.parameter.is_none() && index + 1 != try_statement.catch_clauses.len() {
                self.diagnostics.push(Diagnostic::error(
                    catch_clause.span,
                    "a catch-all clause must be the last catch clause",
                ));
            }

            self.push_scope();
            if let Some(parameter) = &catch_clause.parameter {
                if let Some(pattern) = &parameter.pattern {
                    self.declare_catch_pattern(pattern);
                } else if !parameter.name.name.is_empty() {
                    self.declare(&parameter.name, BindingKind::Const, true);
                }
                if let Some(type_node) = &parameter.type_node {
                    let type_id = self.static_type_for_annotation(type_node);
                    self.set_binding_type(&parameter.name.name, type_id);
                }
                if let Some(guard) = &parameter.guard {
                    self.resolve_expression(guard);
                }
            }
            self.resolve_block(&catch_clause.body);
            self.pop_scope();
        }

        if let Some(finally_body) = &try_statement.finally_body {
            self.resolve_block(finally_body);
        }
    }

    fn declare_catch_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => self.declare_catch_binding(identifier),
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_catch_pattern(alternative);
                }
            }
            _ => {}
        }
    }

    fn declare_catch_binding(&mut self, identifier: &Identifier) {
        if !self.current_scope_contains(&identifier.name) {
            self.declare(identifier, BindingKind::Const, true);
        }
    }

    fn declare_match_pattern_bindings(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, BindingKind::Const, true);
                }
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_match_pattern_bindings(alternative);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.declare_match_pattern_bindings(element);
                }
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.declare_match_pattern_bindings(element);
                    }
                }
            }
            PatternKind::Rest(inner) => self.declare_match_pattern_bindings(inner),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::SpecialConstant(_)
            | PatternKind::Type { binding: None, .. } => {}
        }
    }

    fn resolve_block(&mut self, block: &BlockStatement) {
        self.push_scope();
        self.predeclare_scope_bindings(&block.statements);
        for statement in &block.statements {
            self.resolve_statement(statement, false);
        }
        self.pop_scope();
    }

    fn resolve_function(&mut self, function: &FunctionDeclaration) {
        self.resolve_callable(
            &function.type_parameters,
            &function.parameters,
            &function.body.statements,
            false,
            function.is_async,
        );
    }

    fn resolve_callable(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[Parameter],
        body: &[Statement],
        this_allowed: bool,
        await_allowed: bool,
    ) {
        self.push_context(Context {
            returns_allowed: true,
            await_allowed,
            this_allowed,
            super_allowed: this_allowed,
            break_allowed: false,
            continue_allowed: false,
        });
        self.push_function_scope();
        self.declare_type_parameters(type_parameters);
        self.resolve_parameters(parameters);
        self.predeclare_scope_bindings(body);
        for statement in body {
            self.resolve_statement(statement, false);
        }
        self.pop_scope();
        self.pop_context();
    }

    fn resolve_parameters(&mut self, parameters: &[Parameter]) {
        let mut optional_seen = false;

        for (index, parameter) in parameters.iter().enumerate() {
            if parameter.is_rest && index + 1 != parameters.len() {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a rest parameter must be the last parameter",
                ));
            }

            if optional_seen && !parameter.optional && !parameter.is_rest {
                self.diagnostics.push(Diagnostic::error(
                    parameter.span,
                    "a required parameter cannot follow an optional parameter",
                ));
            }
            optional_seen |= parameter.optional;

            self.declare_binding_pattern(&parameter.pattern, BindingKind::Parameter, true);
            if let Some(type_node) = &parameter.type_node {
                let type_id = self.static_type_for_annotation(type_node);
                if let Some(identifier) = parameter.pattern.as_identifier() {
                    self.set_binding_type(&identifier.name, type_id);
                }
            }
            if let Some(default_value) = &parameter.default_value {
                self.resolve_expression(default_value);
            }
            self.resolve_binding_pattern_defaults(&parameter.pattern);
        }
    }

    fn resolve_class(&mut self, class: &ClassDeclaration) {
        self.register_class(&class.name.name, class.extends.as_ref(), &class.members);
        self.push_scope();
        self.declare_type_parameters(&class.type_parameters);
        self.resolve_class_members(&class.name.name, &class.members);
        self.pop_scope();
    }

    fn resolve_class_expression(&mut self, class: &ClassExpression) {
        self.push_scope();
        if let Some(name) = &class.name {
            self.declare(name, BindingKind::Class, true);
            self.register_class(&name.name, class.extends.as_ref(), &class.members);
        }
        self.declare_type_parameters(&class.type_parameters);
        let class_name = class
            .name
            .as_ref()
            .map(|name| name.name.as_str())
            .unwrap_or("");
        self.resolve_class_members(class_name, &class.members);
        self.pop_scope();
    }

    fn resolve_class_members(&mut self, class_name: &str, members: &[ClassMember]) {
        let mut constructor_signatures = Vec::new();
        let mut method_signatures: HashMap<(String, bool), Vec<FunctionSignature>> = HashMap::new();

        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    let Some(initializer) = &field.initializer else {
                        continue;
                    };
                    self.push_class_context(class_name, !field.modifiers.is_static);
                    self.push_context(Context {
                        returns_allowed: false,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                    });
                    self.resolve_expression(initializer);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let key = (name.clone(), method.modifiers.is_static);
                        let signature = function_signature(&method.parameters);
                        let signatures = method_signatures.entry(key).or_default();
                        if signatures.contains(&signature) {
                            self.diagnostics.push(Diagnostic::error(
                                method.name.span(),
                                format!(
                                    "duplicate function overload `{}` with the same parameter signature",
                                    display_member_name(class_name, &name)
                                ),
                            ));
                        } else {
                            signatures.push(signature);
                        }
                    }
                    self.push_class_context(class_name, false);
                    self.resolve_callable(
                        &method.type_parameters,
                        &method.parameters,
                        &method.body.statements,
                        true,
                        method.is_async,
                    );
                    self.pop_class_context();
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(body) = &accessor.body {
                        self.push_class_context(class_name, false);
                        self.resolve_callable(
                            &[],
                            &accessor.parameters,
                            &body.statements,
                            true,
                            accessor.is_async,
                        );
                        self.pop_class_context();
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let signature = function_signature(&constructor.parameters);
                    if constructor_signatures.contains(&signature) {
                        let class_name = if class_name.is_empty() {
                            "anonymous class"
                        } else {
                            class_name
                        };
                        self.diagnostics.push(Diagnostic::error(
                            constructor.span,
                            format!(
                                "duplicate constructor in class `{}` with the same parameter signature",
                                class_name
                            ),
                        ));
                    } else {
                        constructor_signatures.push(signature);
                    }
                    self.push_class_context(class_name, true);
                    self.resolve_callable(
                        &constructor.type_parameters,
                        &constructor.parameters,
                        &constructor.body.statements,
                        true,
                        false,
                    );
                    self.pop_class_context();
                }
                ClassMemberKind::StaticBlock(block) => {
                    self.push_class_context(class_name, false);
                    self.push_context(Context {
                        returns_allowed: false,
                        await_allowed: false,
                        this_allowed: true,
                        super_allowed: true,
                        break_allowed: false,
                        continue_allowed: false,
                    });
                    self.resolve_block(&block.body);
                    self.pop_context();
                    self.pop_class_context();
                }
                ClassMemberKind::IndexSignature(_) => {}
            }
        }
    }

    fn resolve_enum(&mut self, enum_declaration: &EnumDeclaration) {
        for member in &enum_declaration.members {
            if let Some(initializer) = &member.initializer {
                self.resolve_expression(initializer);
            }
        }
    }

    fn resolve_arrow(&mut self, arrow: &ArrowFunctionExpression) {
        let this_allowed = self.context().this_allowed;
        self.push_context(Context {
            returns_allowed: true,
            await_allowed: arrow.is_async,
            this_allowed,
            super_allowed: self.context().super_allowed,
            break_allowed: false,
            continue_allowed: false,
        });
        self.push_function_scope();
        self.declare_type_parameters(&arrow.type_parameters);
        self.resolve_parameters(&arrow.parameters);

        match &arrow.body {
            ArrowFunctionBody::Block(block) => {
                self.predeclare_scope_bindings(&block.statements);
                for statement in &block.statements {
                    self.resolve_statement(statement, false);
                }
            }
            ArrowFunctionBody::Expression(expression) => {
                self.resolve_expression(expression);
            }
        }

        self.pop_scope();
        self.pop_context();
    }

    fn check_assignment_target(&mut self, target: &Expression) {
        match &target.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = self.lookup(&identifier.name) {
                    if !binding.kind.is_assignable() {
                        self.diagnostics.push(Diagnostic::error(
                            identifier.span,
                            format!("cannot assign to `{}`", identifier.name),
                        ));
                    }
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => self.check_readonly_member_assignment(object, property),
            ExpressionKind::Index { object, index, .. } => {
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_readonly_member_assignment_by_name(
                        object,
                        &property.value,
                        index.span,
                    );
                }
            }
            ExpressionKind::Parenthesized(inner) => self.check_assignment_target(inner),
            _ => {}
        }
    }

    fn check_readonly_member_assignment(&mut self, object: &Expression, property: &Identifier) {
        self.check_readonly_member_assignment_by_name(object, &property.name, property.span);
    }

    fn check_readonly_member_assignment_by_name(
        &mut self,
        object: &Expression,
        property: &str,
        span: Span,
    ) {
        let class_name = match &object.kind {
            ExpressionKind::This => {
                let Some(context) = self.class_context() else {
                    return;
                };
                if context.readonly_initialization {
                    return;
                }
                context.name.clone()
            }
            ExpressionKind::Identifier(identifier) => {
                let Some(binding) = self.lookup(&identifier.name) else {
                    return;
                };
                let Some(StaticType::Class(class_name)) = self.binding_static_type(binding) else {
                    return;
                };
                class_name
            }
            ExpressionKind::Parenthesized(inner) => {
                return self.check_readonly_member_assignment_by_name(inner, property, span);
            }
            _ => return,
        };

        if self.is_readonly_field(&class_name, property) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                format!(
                    "cannot assign to readonly field `{}.{}` outside its initializer or constructor",
                    class_name, property
                ),
            ));
        }
    }

    fn check_static_tuple_index(&mut self, object: &Expression, index: &Expression) {
        let ExpressionKind::Identifier(identifier) = &object.kind else {
            return;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return;
        };
        let Some(StaticType::Tuple(length)) = self.binding_static_type(binding) else {
            return;
        };
        let Some(index_value) = static_tuple_index(index) else {
            return;
        };
        if index_value < 0 || index_value as usize >= length {
            self.diagnostics.push(Diagnostic::error_with_code(
                index.span,
                "tuple-index-out-of-bounds",
                format!(
                    "tuple index {index_value} is out of bounds; `{}` has {length} element(s)",
                    identifier.name
                ),
            ));
        }
    }

    fn resolve_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.resolve_identifier(identifier),
            ExpressionKind::Member {
                object,
                property,
                optional: _,
            } => {
                self.resolve_expression(object);
                if property.name == "prototype" || property.name == "__proto__" {
                    self.diagnostics.push(Diagnostic::error(
                        property.span,
                        format!(
                            "prototype access `{}` is not available at the value level",
                            property.name
                        ),
                    ));
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional: _,
            } => {
                self.check_static_tuple_index(object, index);
                self.resolve_expression(object);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    if property.value == "prototype" || property.value == "__proto__" {
                        self.diagnostics.push(Diagnostic::error(
                            property.span,
                            format!(
                                "prototype access `{}` is not available at the value level",
                                property.value
                            ),
                        ));
                    }
                }
                self.resolve_expression(index);
            }
            ExpressionKind::Call {
                callee,
                type_arguments: _,
                arguments,
                trailing_closure,
                optional: _,
            } => {
                if !self.resolve_direct_callee(callee, false) {
                    self.resolve_expression(callee);
                }
                for argument in arguments {
                    self.resolve_call_argument(argument);
                }
                if let Some(closure) = trailing_closure {
                    self.resolve_arrow(closure);
                }
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.resolve_expression(&spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression(inner),
            ExpressionKind::Unary { operand, .. } => self.resolve_expression(operand),
            ExpressionKind::Update { operand, .. } => {
                self.check_assignment_target(operand);
                self.resolve_expression(operand);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.resolve_expression(left);
                self.resolve_expression(right);
            }
            ExpressionKind::InstanceOf {
                value,
                type_node: _,
            } => {
                self.resolve_expression(value);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.resolve_expression(condition);
                self.resolve_expression(when_true);
                self.resolve_expression(when_false);
            }
            ExpressionKind::Assignment {
                target,
                operator: _,
                value,
            } => {
                self.check_assignment_target(target);
                self.resolve_expression(target);
                self.resolve_expression(value);
            }
            ExpressionKind::New {
                callee,
                type_arguments: _,
                arguments,
                trailing_closure,
            } => {
                if !self.resolve_direct_callee(callee, true) {
                    self.resolve_expression(callee);
                }
                for argument in arguments {
                    self.resolve_call_argument(argument);
                }
                if let Some(closure) = trailing_closure {
                    self.resolve_arrow(closure);
                }
            }
            ExpressionKind::Await(inner) => {
                if !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(inner);
            }
            ExpressionKind::Arrow(arrow) => self.resolve_arrow(arrow),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.resolve_expression(argument);
                }
            }
            ExpressionKind::Function(function) => {
                self.resolve_callable(
                    &function.type_parameters,
                    &function.parameters,
                    &function.body.statements,
                    false,
                    function.is_async,
                );
            }
            ExpressionKind::Class(class) => self.resolve_class_expression(class),
            ExpressionKind::Import(import) => self.resolve_expression(&import.argument),
            ExpressionKind::As { expression, .. } => self.resolve_expression(expression),
            ExpressionKind::Match(match_expression) => {
                self.resolve_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.declare_match_pattern_bindings(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.resolve_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.resolve_expression(expression);
                        }
                        MatchArmBody::Block(block) => self.resolve_block(block),
                    }
                    self.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.resolve_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.resolve_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(_) => {}
            ExpressionKind::This => {
                if !self.context().this_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`this` is only available inside class members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::Super => {
                if !self.context().super_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`super` is only available inside class members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::NumberLiteral(_)
            | ExpressionKind::BigIntLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => {}
        }
    }

    fn resolve_call_argument(&mut self, argument: &CallArgument) {
        match argument {
            CallArgument::Expression(expression) => self.resolve_expression(expression),
            CallArgument::Spread(spread) => self.resolve_expression(&spread.argument),
        }
    }

    fn resolve_export_lists(&mut self, statements: &[Statement]) {
        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            let ExportKind::Named {
                is_type_only,
                specifiers,
                source,
            } = &export.kind
            else {
                continue;
            };
            if *is_type_only || source.is_some() {
                continue;
            }

            for specifier in specifiers {
                if specifier.is_type_only {
                    continue;
                }
                let Some(local) = specifier.local.as_identifier() else {
                    continue;
                };
                if self.lookup(&local.name).is_none() {
                    self.diagnostics.push(Diagnostic::error(
                        local.span,
                        format!("cannot find exported name `{}`", local.name),
                    ));
                }
            }
        }
    }
}

fn import_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    if import.is_type_only {
        return Vec::new();
    }

    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        if specifier.is_type_only {
            continue;
        }
        let local = specifier
            .local
            .as_ref()
            .or_else(|| specifier.imported.as_identifier())
            .expect("string import names require an explicit local binding");
        bindings.push(local);
    }
    bindings
}

fn static_type_key(static_type: &StaticType) -> String {
    match static_type {
        StaticType::Tuple(length) => format!("tuple:{length}"),
        StaticType::Class(name) => format!("class:{name}"),
    }
}

fn tuple_has_static_length(elements: &[TypeNode]) -> bool {
    elements.iter().all(|element| {
        !matches!(
            element.kind,
            TypeNodeKind::Rest(_)
                | TypeNodeKind::Optional(_)
                | TypeNodeKind::NamedTupleElement { optional: true, .. }
        )
    })
}

fn type_node_class_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Parenthesized(inner) => type_node_class_name(inner),
        _ => None,
    }
}

fn static_tuple_index(expression: &Expression) -> Option<i128> {
    match &expression.kind {
        ExpressionKind::NumberLiteral(text) => {
            let normalized = text.replace('_', "");
            if normalized.contains(['.', 'e', 'E']) {
                return None;
            }
            normalized.parse().ok()
        }
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => static_tuple_index(operand).map(|index| -index),
        ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => static_tuple_index(operand),
        ExpressionKind::Parenthesized(inner) => static_tuple_index(inner),
        _ => None,
    }
}

fn interface_has_construct_signature(interface: &InterfaceDeclaration) -> bool {
    interface
        .members
        .iter()
        .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)))
}

fn direct_identifier(expression: &Expression) -> Option<&Identifier> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier),
        ExpressionKind::Parenthesized(inner) => direct_identifier(inner),
        _ => None,
    }
}

fn function_signature(parameters: &[Parameter]) -> FunctionSignature {
    FunctionSignature {
        parameters: parameters
            .iter()
            .map(|parameter| ParameterSignature {
                optional: parameter.optional,
                is_rest: parameter.is_rest,
                type_key: parameter.type_node.as_ref().map(type_key),
            })
            .collect(),
    }
}

fn member_name_key(name: &MemberName) -> Option<String> {
    match name {
        MemberName::Identifier(identifier) => Some(identifier.name.clone()),
        MemberName::String(string) => Some(string.value.clone()),
        MemberName::Number { text, .. } => Some(text.clone()),
        MemberName::Computed(_) => None,
    }
}

fn display_member_name(class_name: &str, member_name: &str) -> String {
    if class_name.is_empty() {
        member_name.to_owned()
    } else {
        format!("{}.{}", class_name, member_name)
    }
}

fn type_key(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            format!("named({};{})", name.name, type_arguments_key(arguments))
        }
        TypeNodeKind::Qualified { name, arguments } => format!(
            "qualified({};{})",
            entity_name_key(name),
            type_arguments_key(arguments)
        ),
        TypeNodeKind::Infer(name) => format!("infer({})", name.name),
        TypeNodeKind::Wildcard => "wildcard".to_owned(),
        TypeNodeKind::Literal(literal) => format!("literal({})", type_literal_key(literal)),
        TypeNodeKind::TypeQuery(query) => match &query.operand {
            TypeQueryOperand::EntityName(name) => {
                format!("typeof({})", entity_name_key(name))
            }
            TypeQueryOperand::Import(source) => {
                format!("import_typeof({:?})", source.value)
            }
        },
        TypeNodeKind::Array(inner) => format!("array({})", type_key(inner)),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => format!(
            "indexed_access({};{})",
            type_key(object_type),
            type_key(index_type)
        ),
        TypeNodeKind::Readonly(inner) => format!("readonly({})", type_key(inner)),
        TypeNodeKind::Tuple(elements) => format!("tuple({})", type_list_key(elements)),
        TypeNodeKind::Optional(inner) => format!("optional({})", type_key(inner)),
        TypeNodeKind::Rest(inner) => format!("rest({})", type_key(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "named_tuple({};{};{})",
            name.name,
            optional,
            type_key(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => type_key(inner),
        TypeNodeKind::Function(function) => type_function_key(function),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => format!(
            "conditional({};{};{};{})",
            type_key(check_type),
            type_key(extends_type),
            type_key(true_type),
            type_key(false_type)
        ),
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => format!(
            "comparison({};{:?};{})",
            type_key(left),
            operator,
            type_key(right)
        ),
        TypeNodeKind::Object(object) => format!("object({})", type_object_key(object)),
        TypeNodeKind::Mapped(mapped) => format!(
            "mapped({};{};{};{};{:?};{:?})",
            mapped.type_parameter.name,
            type_key(&mapped.constraint),
            mapped
                .name_type
                .as_ref()
                .map(|name_type| type_key(name_type))
                .unwrap_or_default(),
            type_key(&mapped.value_type),
            mapped.optional,
            mapped.readonly
        ),
        TypeNodeKind::TemplateLiteral(template) => format!(
            "template({};{})",
            template
                .quasis
                .iter()
                .map(|quasi| format!("{:?}", quasi.raw))
                .collect::<Vec<_>>()
                .join(","),
            type_list_key(&template.types)
        ),
        TypeNodeKind::Match(match_expression) => format!(
            "match({};{})",
            type_key(&match_expression.subject),
            match_expression
                .arms
                .iter()
                .map(type_match_arm_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn type_arguments_key(arguments: &[TypeNode]) -> String {
    type_list_key(arguments)
}

fn type_list_key(types: &[TypeNode]) -> String {
    types.iter().map(type_key).collect::<Vec<_>>().join(",")
}

fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(value) => format!("string({:?})", value.value),
        TypeLiteral::Number(value) => format!("number({})", value),
        TypeLiteral::BigInt(value) => format!("bigint({})", value),
        TypeLiteral::Boolean(value) => format!("boolean({})", value),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "undefined".to_owned(),
    }
}

fn type_parameter_key(parameter: &TypeParameter) -> String {
    format!(
        "{}:{}:{}",
        parameter.name.name,
        parameter
            .constraint
            .as_ref()
            .map(type_key)
            .unwrap_or_default(),
        parameter.default.as_ref().map(type_key).unwrap_or_default()
    )
}

fn type_function_key(function: &TypeFunction) -> String {
    format!(
        "function({};{};{};{};{})",
        function.is_construct,
        function
            .type_parameters
            .iter()
            .map(type_parameter_key)
            .collect::<Vec<_>>()
            .join(","),
        function
            .parameters
            .iter()
            .map(|parameter| format!(
                "{}:{}:{}",
                parameter.optional,
                parameter.is_rest,
                type_key(&parameter.type_node)
            ))
            .collect::<Vec<_>>()
            .join(","),
        type_key(&function.type_node),
        function.parameters.len()
    )
}

fn type_object_key(object: &TypeObject) -> String {
    object
        .members
        .iter()
        .map(|member| match &member.kind {
            TypeMemberKind::Property(property) => format!(
                "property({};{};{};{})",
                property.readonly,
                type_member_name_key(&property.name),
                property.optional,
                type_key(&property.type_node)
            ),
            TypeMemberKind::Method(method) => format!(
                "method({};{};{};{};{})",
                type_member_name_key(&method.name),
                method.optional,
                method
                    .type_parameters
                    .iter()
                    .map(type_parameter_key)
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .parameters
                    .iter()
                    .map(|parameter| format!(
                        "{}:{}:{}",
                        parameter.optional,
                        parameter.is_rest,
                        type_key(&parameter.type_node)
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Getter(method) => format!(
                "getter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Setter(method) => format!(
                "setter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::CallSignature(function) => {
                format!("call({})", type_function_key(function))
            }
            TypeMemberKind::ConstructSignature(function) => {
                format!("construct({})", type_function_key(function))
            }
            TypeMemberKind::IndexSignature(signature) => format!(
                "index_signature({};{};{})",
                signature.readonly,
                type_key(&signature.parameter_type),
                type_key(&signature.type_node)
            ),
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn type_member_name_key(name: &TypeMemberName) -> String {
    match name {
        TypeMemberName::Identifier(identifier) => identifier.name.clone(),
        TypeMemberName::String(string) => string.value.clone(),
        TypeMemberName::Number { text, .. } => text.clone(),
    }
}

fn type_match_arm_key(arm: &TypeMatchArm) -> String {
    format!(
        "{}:{}:{}",
        type_key(&arm.pattern),
        arm.guard.as_ref().map(type_key).unwrap_or_default(),
        match &arm.body {
            TypeMatchArmBody::Type(type_node) => type_key(type_node),
            TypeMatchArmBody::Block(block) => block
                .statements
                .iter()
                .map(|statement| match statement {
                    TypeMatchBlockStatement::Yield { type_node, .. } => {
                        format!("yield({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Return { type_node, .. } => {
                        format!("return({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Expression {
                        type_node,
                        has_semicolon,
                        ..
                    } => format!("expression({},{has_semicolon})", type_key(type_node)),
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    )
}
