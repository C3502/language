//! Tree shaking: scanner.

use super::*;

pub(super) struct Scanner<'a> {
    pub(super) module: &'a Path,
    pub(super) info: &'a ModuleInfo,
    pub(super) all_infos: &'a BTreeMap<PathBuf, ModuleInfo>,
    pub(super) state: &'a mut ShakeState,
    pub(super) scopes: Vec<HashMap<String, Option<String>>>,
}

impl<'a> Scanner<'a> {
    pub(super) fn new(
        info: &'a ModuleInfo,
        all_infos: &'a BTreeMap<PathBuf, ModuleInfo>,
        state: &'a mut ShakeState,
    ) -> Self {
        Self {
            module: &info.path,
            info,
            all_infos,
            state,
            scopes: Vec::new(),
        }
    }

    pub(super) fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope| scope.contains_key(name))
    }

    pub(super) fn lookup_type(&self, name: &str) -> Option<String> {
        for scope in self.scopes.iter().rev() {
            if let Some(found) = scope.get(name) {
                return found.clone();
            }
        }
        self.info.top_var_types.get(name).cloned()
    }

    pub(super) fn record_ref(&mut self, name: &str) {
        if !self.is_local(name) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .plain_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
        }
    }

    pub(super) fn record_value_ref(&mut self, name: &str) {
        if !self.is_local(name) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .plain_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
            self.state
                .value_refs
                .insert((self.module.to_path_buf(), name.to_owned()));
        }
    }

    pub(super) fn record_member_access(&mut self, receiver: &str, property: &str) {
        self.state.member_names.insert(property.to_owned());
        if !self.is_local(receiver) {
            self.state
                .referenced_names
                .insert((self.module.to_path_buf(), receiver.to_owned()));
            self.state
                .value_refs
                .insert((self.module.to_path_buf(), receiver.to_owned()));
            self.state.member_receivers.insert((
                self.module.to_path_buf(),
                receiver.to_owned(),
                property.to_owned(),
            ));
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub(super) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(super) fn insert_local(&mut self, name: String, type_name: Option<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, type_name);
        }
    }

    pub(super) fn precollect_block_bindings(&mut self, statements: &[Statement]) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Function(function) => {
                    if !function.name.name.is_empty() {
                        self.insert_local(function.name.name.clone(), None);
                    }
                }
                StatementKind::Class(class) => {
                    if !class.name.name.is_empty() {
                        self.insert_local(class.name.name.clone(), None);
                    }
                }
                StatementKind::Enum(enum_declaration) => {
                    if !enum_declaration.name.name.is_empty() {
                        self.insert_local(enum_declaration.name.name.clone(), None);
                    }
                }
                StatementKind::Interface(interface) => {
                    if !interface.name.name.is_empty() {
                        self.insert_local(interface.name.name.clone(), None);
                    }
                }
                StatementKind::TypeAlias(alias) => {
                    if !alias.name.name.is_empty() {
                        self.insert_local(alias.name.name.clone(), None);
                    }
                }
                StatementKind::Namespace(namespace) => {
                    if let Some(name) = entity_name_first(&namespace.name) {
                        self.insert_local(name, None);
                    }
                }
                StatementKind::Variable(variable) => {
                    for declarator in &variable.declarations {
                        let type_name = declarator
                            .type_node
                            .as_ref()
                            .and_then(type_node_name)
                            .or_else(|| {
                                declarator
                                    .initializer
                                    .as_ref()
                                    .and_then(expression_literal_type)
                            });
                        for name in binding_pattern_names(&declarator.pattern) {
                            self.insert_local(name, type_name.clone());
                        }
                    }
                }
                StatementKind::Export(export) => match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                        self.precollect_block_bindings(std::slice::from_ref(inner.as_ref()))
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    pub(super) fn scan_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Function(function) => self.scan_function_declaration(function),
            StatementKind::Class(class) => self.scan_class_declaration(class),
            StatementKind::Enum(enum_declaration) => {
                for member in &enum_declaration.members {
                    if let Some(initializer) = &member.initializer {
                        self.scan_expression(initializer);
                    }
                }
            }
            StatementKind::Interface(interface) => self.scan_interface(interface),
            StatementKind::TypeAlias(alias) => {
                self.push_scope();
                for parameter in &alias.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                match &alias.body {
                    TypeAliasBody::Alias(node) => self.scan_type_node(node),
                    TypeAliasBody::Computation(block) => self.scan_type_computation(block),
                }
                self.pop_scope();
            }
            StatementKind::Namespace(namespace) => self.scan_namespace(namespace),
            StatementKind::Annotation(_) | StatementKind::Macro(_) => {}
            StatementKind::DeclareGlobal(declare_global) => {
                self.scan_declare_global(declare_global)
            }
            StatementKind::Variable(variable) => self.scan_variable_statement(variable),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.scan_statement(inner)
                }
                ExportKind::DefaultExpression(expression) => self.scan_expression(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => {}
            },
            StatementKind::Return(return_statement) => {
                if let Some(argument) = &return_statement.argument {
                    self.scan_expression(argument);
                }
            }
            StatementKind::If(if_statement) => {
                self.scan_expression(&if_statement.condition);
                self.push_scope();
                self.scan_statement(&if_statement.then_branch);
                self.pop_scope();
                if let Some(else_branch) = &if_statement.else_branch {
                    self.push_scope();
                    self.scan_statement(else_branch);
                    self.pop_scope();
                }
            }
            StatementKind::While(while_statement) => {
                self.scan_expression(&while_statement.condition);
                self.push_scope();
                self.scan_statement(&while_statement.body);
                self.pop_scope();
            }
            StatementKind::DoWhile(do_while) => {
                self.scan_expression(&do_while.condition);
                self.push_scope();
                self.scan_statement(&do_while.body);
                self.pop_scope();
            }
            StatementKind::For(for_statement) => {
                self.push_scope();
                if let Some(initializer) = &for_statement.initializer {
                    match initializer {
                        ForInitializer::Variable(variable) => {
                            self.scan_variable_statement(variable);
                        }
                        ForInitializer::Expression(expression) => {
                            self.scan_expression(expression);
                        }
                    }
                }
                if let Some(condition) = &for_statement.condition {
                    self.scan_expression(condition);
                }
                if let Some(update) = &for_statement.update {
                    self.scan_expression(update);
                }
                self.scan_statement(&for_statement.body);
                self.pop_scope();
            }
            StatementKind::ForIn(for_in) => {
                self.push_scope();
                match &for_in.binding {
                    ForEachBinding::Variable(variable) => self.scan_variable_statement(variable),
                    ForEachBinding::Expression(expression) => self.scan_expression(expression),
                }
                self.scan_expression(&for_in.expression);
                self.scan_statement(&for_in.body);
                self.pop_scope();
            }
            StatementKind::ForOf(for_of) => {
                self.push_scope();
                match &for_of.binding {
                    ForEachBinding::Variable(variable) => self.scan_variable_statement(variable),
                    ForEachBinding::Expression(expression) => self.scan_expression(expression),
                }
                self.scan_expression(&for_of.expression);
                self.scan_statement(&for_of.body);
                self.pop_scope();
            }
            StatementKind::Try(try_statement) => {
                self.push_scope();
                self.scan_block(&try_statement.body);
                self.pop_scope();
                for clause in &try_statement.catch_clauses {
                    self.push_scope();
                    if let Some(parameter) = &clause.parameter {
                        let type_name = parameter.type_node.as_ref().and_then(type_node_name);
                        self.insert_local(parameter.name.name.clone(), type_name);
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(pattern) = &parameter.pattern {
                            self.scan_pattern(pattern);
                        }
                        if let Some(guard) = &parameter.guard {
                            self.scan_expression(guard);
                        }
                    }
                    self.scan_block(&clause.body);
                    self.pop_scope();
                }
                if let Some(finally_body) = &try_statement.finally_body {
                    self.push_scope();
                    self.scan_block(finally_body);
                    self.pop_scope();
                }
            }
            StatementKind::Using(using) => {
                for declarator in &using.declarations {
                    if let Some(type_node) = &declarator.type_node {
                        self.scan_type_node(type_node);
                    }
                    self.scan_expression(&declarator.initializer);
                    self.insert_local(declarator.name.name.clone(), None);
                }
            }
            StatementKind::Block(block) => {
                self.push_scope();
                self.scan_block(block);
                self.pop_scope();
            }
            StatementKind::Expression(expression) => {
                self.scan_expression(&expression.expression);
            }
            StatementKind::Import(_)
            | StatementKind::Break(_)
            | StatementKind::Continue(_)
            | StatementKind::Empty => {}
        }
    }

    pub(super) fn scan_block(&mut self, block: &BlockStatement) {
        self.precollect_block_bindings(&block.statements);
        for statement in &block.statements {
            self.scan_statement(statement);
        }
    }

    pub(super) fn scan_variable_statement(&mut self, variable: &VariableStatement) {
        for declarator in &variable.declarations {
            if let Some(type_node) = &declarator.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(initializer) = &declarator.initializer {
                self.scan_expression(initializer);
            }
            let type_name = declarator
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    declarator
                        .initializer
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            for name in binding_pattern_names(&declarator.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
    }

    pub(super) fn scan_function_declaration(&mut self, function: &FunctionDeclaration) {
        self.push_scope();
        for parameter in &function.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &function.return_type {
            self.scan_type_node(return_type);
        }
        self.scan_block(&function.body);
        self.pop_scope();
    }

    pub(super) fn scan_class_declaration(&mut self, class: &ClassDeclaration) {
        self.push_scope();
        for parameter in &class.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        if let Some(heritage) = &class.extends {
            match heritage {
                ClassHeritage::Type(node) => self.scan_type_node(node),
                ClassHeritage::Expression(expression) => self.scan_expression(expression),
            }
        }
        for interface in &class.implements {
            self.scan_type_node(interface);
        }
        for member in &class.members {
            if !class_member_kept(
                self.info,
                &class.name.name,
                member,
                self.state,
                self.all_infos,
            ) {
                continue;
            }
            self.scan_class_member(member);
        }
        self.pop_scope();
    }

    pub(super) fn scan_class_expression(&mut self, class: &ClassExpression) {
        self.push_scope();
        for parameter in &class.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        if let Some(heritage) = &class.extends {
            match heritage {
                ClassHeritage::Type(node) => self.scan_type_node(node),
                ClassHeritage::Expression(expression) => self.scan_expression(expression),
            }
        }
        for interface in &class.implements {
            self.scan_type_node(interface);
        }
        for member in &class.members {
            self.scan_class_member(member);
        }
        self.pop_scope();
    }

    pub(super) fn scan_class_member(&mut self, member: &ClassMember) {
        if let Some(computed) = member.kind.computed_name() {
            self.scan_expression(computed);
        }
        match &member.kind {
            ClassMemberKind::Field(field) => {
                if let Some(type_node) = &field.type_node {
                    self.scan_type_node(type_node);
                }
                if let Some(initializer) = &field.initializer {
                    self.scan_expression(initializer);
                }
            }
            ClassMemberKind::Method(method) => {
                self.push_scope();
                for parameter in &method.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                for parameter in &method.parameters {
                    let type_name = parameter
                        .type_node
                        .as_ref()
                        .and_then(type_node_name)
                        .or_else(|| {
                            parameter
                                .default_value
                                .as_ref()
                                .and_then(expression_literal_type)
                        });
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                if let Some(return_type) = &method.return_type {
                    self.scan_type_node(return_type);
                }
                self.scan_block(&method.body);
                self.pop_scope();
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                self.push_scope();
                for parameter in &accessor.parameters {
                    let type_name = parameter.type_node.as_ref().and_then(type_node_name);
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                if let Some(return_type) = &accessor.return_type {
                    self.scan_type_node(return_type);
                }
                if let Some(body) = &accessor.body {
                    self.scan_block(body);
                }
                self.pop_scope();
            }
            ClassMemberKind::Constructor(constructor) => {
                self.push_scope();
                for parameter in &constructor.parameters {
                    let type_name = parameter
                        .type_node
                        .as_ref()
                        .and_then(type_node_name)
                        .or_else(|| {
                            parameter
                                .default_value
                                .as_ref()
                                .and_then(expression_literal_type)
                        });
                    if let Some(type_node) = &parameter.type_node {
                        self.scan_type_node(type_node);
                    }
                    if let Some(default_value) = &parameter.default_value {
                        self.scan_expression(default_value);
                    }
                    for name in binding_pattern_names(&parameter.pattern) {
                        self.insert_local(name, type_name.clone());
                    }
                }
                self.scan_block(&constructor.body);
                self.pop_scope();
            }
            ClassMemberKind::StaticBlock(block) => {
                self.push_scope();
                self.scan_block(&block.body);
                self.pop_scope();
            }
            ClassMemberKind::IndexSignature(index) => {
                self.scan_type_node(&index.parameter_type);
                self.scan_type_node(&index.type_node);
            }
        }
    }

    pub(super) fn scan_interface(&mut self, interface: &InterfaceDeclaration) {
        self.push_scope();
        for parameter in &interface.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for base in &interface.extends {
            self.scan_type_node(base);
        }
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => self.scan_type_node(&field.type_node),
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => {
                    self.push_scope();
                    for parameter in &method.type_parameters {
                        self.insert_local(parameter.name.name.clone(), None);
                        if let Some(constraint) = &parameter.constraint {
                            self.scan_type_node(constraint);
                        }
                        if let Some(default) = &parameter.default {
                            self.scan_type_node(default);
                        }
                    }
                    for parameter in &method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(default_value) = &parameter.default_value {
                            self.scan_expression(default_value);
                        }
                        for name in binding_pattern_names(&parameter.pattern) {
                            self.insert_local(name, None);
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        self.scan_type_node(return_type);
                    }
                    if let Some(body) = &method.body {
                        self.scan_block(body);
                    }
                    self.pop_scope();
                }
                InterfaceMemberKind::IndexSignature(index) => {
                    self.scan_type_node(&index.parameter_type);
                    self.scan_type_node(&index.type_node);
                }
                InterfaceMemberKind::CallSignature(call)
                | InterfaceMemberKind::ConstructSignature(call) => {
                    self.push_scope();
                    for parameter in &call.type_parameters {
                        self.insert_local(parameter.name.name.clone(), None);
                        if let Some(constraint) = &parameter.constraint {
                            self.scan_type_node(constraint);
                        }
                        if let Some(default) = &parameter.default {
                            self.scan_type_node(default);
                        }
                    }
                    for parameter in &call.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            self.scan_type_node(type_node);
                        }
                        if let Some(default_value) = &parameter.default_value {
                            self.scan_expression(default_value);
                        }
                    }
                    self.scan_type_node(&call.return_type);
                    self.pop_scope();
                }
            }
        }
        self.pop_scope();
    }

    pub(super) fn scan_namespace(&mut self, namespace: &NamespaceDeclaration) {
        let name = entity_name_first(&namespace.name).unwrap_or_default();
        let opaque = self
            .state
            .namespace_opaque
            .contains(&(self.module.to_path_buf(), name.clone()))
            || self
                .state
                .plain_refs
                .contains(&(self.module.to_path_buf(), name.clone()));
        let exported_requested = export_requests_local_name(self.info, &name, self.state);
        for statement in &namespace.body {
            let keep_all = opaque || exported_requested;
            if !keep_all && !self.namespace_member_kept(statement) {
                continue;
            }
            self.scan_statement(statement);
        }
    }

    pub(super) fn namespace_member_kept(&self, statement: &Statement) -> bool {
        let names = declaration_names_in_statement(statement);
        if names.is_empty() {
            return true;
        }
        names
            .iter()
            .any(|name| self.state.member_names.contains(name))
    }

    pub(super) fn scan_declare_global(&mut self, declare_global: &DeclareGlobalDeclaration) {
        for statement in &declare_global.body {
            let StatementKind::Interface(interface) = &statement.kind else {
                continue;
            };
            for member in &interface.members {
                let name = interface_member_name(&member.kind).unwrap_or_default();
                match &member.kind {
                    InterfaceMemberKind::Method(method)
                    | InterfaceMemberKind::Getter(method)
                    | InterfaceMemberKind::Setter(method) => {
                        if method.body.is_none() {
                            continue;
                        }
                        if !self.state.member_names.contains(&name) && !is_protocol_method(&name) {
                            continue;
                        }
                        self.push_scope();
                        for parameter in &method.parameters {
                            if let Some(type_node) = &parameter.type_node {
                                self.scan_type_node(type_node);
                            }
                            if let Some(default_value) = &parameter.default_value {
                                self.scan_expression(default_value);
                            }
                            for binding in binding_pattern_names(&parameter.pattern) {
                                self.insert_local(binding, None);
                            }
                        }
                        if let Some(return_type) = &method.return_type {
                            self.scan_type_node(return_type);
                        }
                        if let Some(body) = &method.body {
                            self.scan_block(body);
                        }
                        self.pop_scope();
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn scan_type_computation(&mut self, block: &TypeComputationBlock) {
        for statement in &block.statements {
            match statement {
                TypeComputationStatement::TypeAlias(alias) => {
                    self.push_scope();
                    self.insert_local(alias.name.name.clone(), None);
                    match &alias.body {
                        TypeAliasBody::Alias(node) => self.scan_type_node(node),
                        TypeAliasBody::Computation(inner) => self.scan_type_computation(inner),
                    }
                    self.pop_scope();
                }
                TypeComputationStatement::Return(return_type) => {
                    self.scan_type_node(&return_type.type_node)
                }
                TypeComputationStatement::If(if_statement) => {
                    self.scan_type_node(&if_statement.condition);
                    self.scan_type_computation(&if_statement.then_branch);
                    if let Some(else_branch) = &if_statement.else_branch {
                        self.scan_type_computation_statement(else_branch);
                    }
                }
                TypeComputationStatement::Block(inner) => self.scan_type_computation(inner),
            }
        }
    }

    pub(super) fn scan_type_computation_statement(&mut self, statement: &TypeComputationStatement) {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                self.push_scope();
                self.insert_local(alias.name.name.clone(), None);
                match &alias.body {
                    TypeAliasBody::Alias(node) => self.scan_type_node(node),
                    TypeAliasBody::Computation(inner) => self.scan_type_computation(inner),
                }
                self.pop_scope();
            }
            TypeComputationStatement::Return(return_type) => {
                self.scan_type_node(&return_type.type_node)
            }
            TypeComputationStatement::If(if_statement) => {
                self.scan_type_node(&if_statement.condition);
                self.scan_type_computation(&if_statement.then_branch);
                if let Some(else_branch) = &if_statement.else_branch {
                    self.scan_type_computation_statement(else_branch);
                }
            }
            TypeComputationStatement::Block(inner) => self.scan_type_computation(inner),
        }
    }

    pub(super) fn scan_type_node(&mut self, node: &TypeNode) {
        match &node.kind {
            TypeNodeKind::Named { name, arguments } => {
                self.record_ref(&name.name);
                for argument in arguments {
                    self.scan_type_node(argument);
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if let Some(first) = name.segments.first() {
                    self.record_ref(&first.name);
                }
                for argument in arguments {
                    self.scan_type_node(argument);
                }
            }
            TypeNodeKind::Infer { name, constraint } => {
                self.insert_local(name.name.clone(), None);
                if let Some(constraint) = constraint {
                    self.scan_type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::EntityName(name) => {
                    if let Some(first) = name.segments.first() {
                        self.record_value_ref(&first.name);
                    }
                }
                TypeQueryOperand::Import(_) => {}
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.scan_type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.scan_type_node(object_type);
                self.scan_type_node(index_type);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.scan_type_node(element);
                }
            }
            TypeNodeKind::Union(types) | TypeNodeKind::Intersection(types) => {
                for ty in types {
                    self.scan_type_node(ty);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.scan_type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.push_scope();
                for parameter in &function.type_parameters {
                    self.insert_local(parameter.name.name.clone(), None);
                    if let Some(constraint) = &parameter.constraint {
                        self.scan_type_node(constraint);
                    }
                    if let Some(default) = &parameter.default {
                        self.scan_type_node(default);
                    }
                }
                for parameter in &function.parameters {
                    self.scan_type_node(&parameter.type_node);
                    if let Some(name) = &parameter.name {
                        self.insert_local(name.name.clone(), None);
                    }
                }
                self.scan_type_node(&function.type_node);
                self.pop_scope();
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.scan_type_node(check_type);
                self.scan_type_node(extends_type);
                self.scan_type_node(true_type);
                self.scan_type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.scan_type_node(left);
                self.scan_type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.scan_type_node(&property.type_node)
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            for parameter in &method.type_parameters {
                                self.insert_local(parameter.name.name.clone(), None);
                                if let Some(constraint) = &parameter.constraint {
                                    self.scan_type_node(constraint);
                                }
                                if let Some(default) = &parameter.default {
                                    self.scan_type_node(default);
                                }
                            }
                            for parameter in &method.parameters {
                                self.scan_type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.scan_type_node(return_type);
                            }
                            self.pop_scope();
                        }
                        TypeMemberKind::IndexSignature(index) => {
                            self.scan_type_node(&index.parameter_type);
                            self.scan_type_node(&index.type_node);
                        }
                        TypeMemberKind::CallSignature(function)
                        | TypeMemberKind::ConstructSignature(function) => {
                            self.push_scope();
                            for parameter in &function.parameters {
                                self.scan_type_node(&parameter.type_node);
                            }
                            self.scan_type_node(&function.type_node);
                            self.pop_scope();
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.push_scope();
                self.insert_local(mapped.type_parameter.name.clone(), None);
                self.scan_type_node(&mapped.constraint);
                if let Some(name_type) = &mapped.name_type {
                    self.scan_type_node(name_type);
                }
                self.scan_type_node(&mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for ty in &template.types {
                    self.scan_type_node(ty);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.scan_type_node(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.scan_type_node(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.scan_type_node(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(ty) => self.scan_type_node(ty),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.scan_type_node(type_node)
                                    }
                                }
                            }
                        }
                    }
                    self.pop_scope();
                }
            }
        }
    }

    pub(super) fn scan_pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole | PatternKind::Literal(_) => {}
            PatternKind::Binding(identifier) => {
                self.insert_local(identifier.name.clone(), None);
            }
            PatternKind::FloatConstant(_) => {}
            PatternKind::Type { binding, type_node } => {
                if let Some(binding) = binding {
                    self.insert_local(binding.name.clone(), None);
                }
                self.scan_type_node(type_node);
            }
            PatternKind::Or(patterns) => {
                for inner in patterns {
                    self.scan_pattern(inner);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.scan_pattern(element);
                }
            }
            PatternKind::Enum { name, payload, .. } => {
                if let Some(first) = name.segments.first() {
                    self.record_ref(&first.name);
                }
                if let Some(payload) = payload {
                    for inner in payload {
                        self.scan_pattern(inner);
                    }
                }
            }
            PatternKind::Rest(inner) => self.scan_pattern(inner),
        }
    }

    pub(super) fn infer_arg_type(&self, expression: &Expression) -> ArgInfo {
        match &expression.kind {
            ExpressionKind::IntLiteral(_) => ArgInfo::Known("Int".to_owned()),
            ExpressionKind::FloatLiteral(_) => ArgInfo::Known("Float".to_owned()),
            ExpressionKind::StringLiteral(_) => ArgInfo::Known("String".to_owned()),
            ExpressionKind::BooleanLiteral(_) => ArgInfo::Known("Boolean".to_owned()),
            ExpressionKind::NullLiteral => ArgInfo::Known("null".to_owned()),
            ExpressionKind::UndefinedLiteral => ArgInfo::Known("undefined".to_owned()),
            ExpressionKind::ArrayLiteral(_) => ArgInfo::Known("Array".to_owned()),
            ExpressionKind::New { callee, .. } => match &callee.kind {
                ExpressionKind::Identifier(identifier) => ArgInfo::Known(identifier.name.clone()),
                _ => ArgInfo::Unknown,
            },
            ExpressionKind::As { type_node, .. } => type_node_name(type_node)
                .map(ArgInfo::Known)
                .unwrap_or(ArgInfo::Unknown),
            ExpressionKind::Identifier(identifier) => self
                .lookup_type(&identifier.name)
                .map(ArgInfo::Known)
                .unwrap_or(ArgInfo::Unknown),
            ExpressionKind::Parenthesized(inner) => self.infer_arg_type(inner),
            _ => ArgInfo::Unknown,
        }
    }

    pub(super) fn scan_call_arguments(&mut self, arguments: &[CallArgument]) -> CallSite {
        let mut args = Vec::with_capacity(arguments.len());
        let mut has_spread = false;
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    self.scan_expression(expression);
                    args.push(self.infer_arg_type(expression));
                }
                CallArgument::Spread(spread) => {
                    has_spread = true;
                    self.scan_expression(&spread.argument);
                    args.push(ArgInfo::Unknown);
                }
            }
        }
        CallSite {
            arg_count: arguments.len(),
            args,
            has_spread,
        }
    }

    pub(super) fn scan_member(&mut self, object: &Expression, property: &Identifier) {
        self.state.member_names.insert(property.name.clone());
        match &object.kind {
            ExpressionKind::Identifier(identifier) => {
                if !self.is_local(&identifier.name) {
                    self.record_member_access(&identifier.name, &property.name);
                }
            }
            ExpressionKind::Parenthesized(inner) => match &inner.kind {
                ExpressionKind::Identifier(identifier) => {
                    if !self.is_local(&identifier.name) {
                        self.record_member_access(&identifier.name, &property.name);
                    }
                }
                _ => self.scan_expression(object),
            },
            ExpressionKind::This | ExpressionKind::Super => {}
            _ => self.scan_expression(object),
        }
    }

    pub(super) fn scan_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::This
            | ExpressionKind::Super => {}
            ExpressionKind::Identifier(identifier) => self.record_value_ref(&identifier.name),
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => self.scan_expression(expression),
                        ArrayElement::Spread(spread) => self.scan_expression(&spread.argument),
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.scan_expression(inner),
            ExpressionKind::Unary { operand, .. } => self.scan_expression(operand),
            ExpressionKind::Update { operand, .. } => self.scan_expression(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.scan_expression(left);
                self.scan_expression(right);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.scan_expression(value);
                self.scan_type_node(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.scan_expression(condition);
                self.scan_expression(when_true);
                self.scan_expression(when_false);
            }
            ExpressionKind::Assignment { target, value, .. } => {
                self.scan_expression(target);
                self.scan_expression(value);
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                ..
            } => {
                let site = self.scan_call_arguments(arguments);
                for argument in type_arguments {
                    self.scan_type_node(argument);
                }
                match &callee.kind {
                    ExpressionKind::Identifier(identifier) => {
                        if !self.is_local(&identifier.name) {
                            self.record_ref(&identifier.name);
                            let sites = self
                                .state
                                .call_sites
                                .entry((self.module.to_path_buf(), identifier.name.clone()))
                                .or_default();
                            if !sites.contains(&site) {
                                sites.push(site);
                            }
                        }
                    }
                    ExpressionKind::Member {
                        object, property, ..
                    } => {
                        self.scan_member(object, property);
                    }
                    _ => self.scan_expression(callee),
                }
                if let Some(closure) = trailing_closure {
                    self.scan_arrow(closure);
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => self.scan_member(object, property),
            ExpressionKind::Index { object, index, .. } => {
                self.scan_expression(object);
                self.scan_expression(index);
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                self.scan_call_arguments(arguments);
                for argument in type_arguments {
                    self.scan_type_node(argument);
                }
                match &callee.kind {
                    ExpressionKind::Identifier(identifier) => {
                        self.record_value_ref(&identifier.name);
                    }
                    ExpressionKind::Member {
                        object, property, ..
                    } => self.scan_member(object, property),
                    _ => self.scan_expression(callee),
                }
                if let Some(closure) = trailing_closure {
                    self.scan_arrow(closure);
                }
            }
            ExpressionKind::Await(inner) => self.scan_expression(inner),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.scan_expression(argument);
                }
            }
            ExpressionKind::Arrow(arrow) => self.scan_arrow(arrow),
            ExpressionKind::Function(function) => self.scan_function_expression(function),
            ExpressionKind::Class(class) => self.scan_class_expression(class),
            ExpressionKind::Import(import_expression) => {
                self.scan_expression(&import_expression.argument);
                match &import_expression.argument.kind {
                    ExpressionKind::StringLiteral(string) => {
                        self.state
                            .dynamic_imports
                            .insert((self.module.to_path_buf(), string.value.clone()));
                    }
                    ExpressionKind::Template(template) if template.expressions.is_empty() => {
                        let specifier = template
                            .quasis
                            .iter()
                            .map(|quasi| quasi.raw.as_str())
                            .collect::<String>();
                        self.state
                            .dynamic_imports
                            .insert((self.module.to_path_buf(), specifier));
                    }
                    _ => {
                        self.state
                            .dynamic_import_unknown
                            .insert(self.module.to_path_buf());
                    }
                }
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                self.scan_expression(inner);
                self.scan_type_node(type_node);
            }
            ExpressionKind::Match(match_expression) => {
                self.scan_expression(&match_expression.subject);
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.scan_pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.scan_expression(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.scan_expression(expression),
                        MatchArmBody::Block(block) => {
                            self.scan_block(block);
                        }
                    }
                    self.pop_scope();
                }
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.scan_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.scan_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                for argument in &annotation.arguments {
                    if let AnnotationArgument::Expression(expression) = argument {
                        self.scan_expression(expression);
                    }
                }
            }
        }
    }

    pub(super) fn scan_arrow(&mut self, arrow: &ArrowFunctionExpression) {
        self.push_scope();
        for parameter in &arrow.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &arrow.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &arrow.return_type {
            self.scan_type_node(return_type);
        }
        match &arrow.body {
            ArrowFunctionBody::Block(block) => self.scan_block(block),
            ArrowFunctionBody::Expression(expression) => self.scan_expression(expression),
        }
        self.pop_scope();
    }

    pub(super) fn scan_function_expression(&mut self, function: &FunctionExpression) {
        self.push_scope();
        for parameter in &function.type_parameters {
            self.insert_local(parameter.name.name.clone(), None);
            if let Some(constraint) = &parameter.constraint {
                self.scan_type_node(constraint);
            }
            if let Some(default) = &parameter.default {
                self.scan_type_node(default);
            }
        }
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            if let Some(type_node) = &parameter.type_node {
                self.scan_type_node(type_node);
            }
            if let Some(default_value) = &parameter.default_value {
                self.scan_expression(default_value);
            }
            for name in binding_pattern_names(&parameter.pattern) {
                self.insert_local(name, type_name.clone());
            }
        }
        if let Some(return_type) = &function.return_type {
            self.scan_type_node(return_type);
        }
        self.scan_block(&function.body);
        self.pop_scope();
    }
}
