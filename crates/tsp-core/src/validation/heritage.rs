//! Validation: heritage.

use super::*;

#[derive(Debug)]
pub(super) struct HeritageDeclaration {
    pub(super) name: String,
    pub(super) kind: HeritageDeclarationKind,
    pub(super) extends: Vec<(String, Span)>,
    pub(super) parents: Vec<(String, Span)>,
    pub(super) type_parameters: HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeritageDeclarationKind {
    Class,
    Interface,
}

pub(super) fn validate_type_alias_cycles(
    statements: &[Statement],
    diagnostics: &mut Vec<Diagnostic>,
) {
    fn direct_alias_target(type_node: &TypeNode) -> Option<&str> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
            TypeNodeKind::Parenthesized(inner) => direct_alias_target(inner),
            _ => None,
        }
    }

    fn unwrapped_statement(statement: &Statement) -> &Statement {
        match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => unwrapped_statement(child),
            _ => statement,
        }
    }

    fn visit_scope(statements: &[Statement], diagnostics: &mut Vec<Diagnostic>) {
        let mut aliases = HashMap::new();
        for statement in statements {
            let statement = unwrapped_statement(statement);
            if let StatementKind::TypeAlias(alias) = &statement.kind {
                if alias.alias_type().is_some() {
                    aliases.entry(alias.name.name.as_str()).or_insert(alias);
                }
            }
        }
        let edges = aliases
            .iter()
            .map(|(name, alias)| {
                let target = alias
                    .alias_type()
                    .and_then(direct_alias_target)
                    .filter(|target| {
                        aliases.contains_key(target)
                            && !alias
                                .type_parameters
                                .iter()
                                .any(|parameter| parameter.name.name == *target)
                    });
                (*name, target)
            })
            .collect::<HashMap<_, _>>();
        let mut states = HashMap::<&str, u8>::new();
        let mut stack = Vec::new();
        let mut reported = HashSet::new();

        fn visit<'a>(
            name: &'a str,
            aliases: &HashMap<&'a str, &'a TypeAliasDeclaration>,
            edges: &HashMap<&'a str, Option<&'a str>>,
            states: &mut HashMap<&'a str, u8>,
            stack: &mut Vec<&'a str>,
            reported: &mut HashSet<String>,
            diagnostics: &mut Vec<Diagnostic>,
        ) {
            states.insert(name, 1);
            stack.push(name);
            if let Some(Some(target)) = edges.get(name) {
                match states.get(target).copied().unwrap_or(0) {
                    0 => visit(target, aliases, edges, states, stack, reported, diagnostics),
                    1 => {
                        let cycle_start = stack
                            .iter()
                            .position(|candidate| *candidate == *target)
                            .unwrap_or(0);
                        let cycle = stack[cycle_start..]
                            .iter()
                            .copied()
                            .chain(std::iter::once(*target))
                            .collect::<Vec<_>>();
                        for name in &cycle[..cycle.len() - 1] {
                            if !reported.insert((*name).to_owned()) {
                                continue;
                            }
                            let Some(alias) = aliases.get(name) else {
                                continue;
                            };
                            diagnostics.push(Diagnostic::error_with_code(
                                alias.name.span,
                                "cyclic-type-alias",
                                format!("type alias cycle: {}", cycle.join(" -> ")),
                            ));
                        }
                    }
                    _ => {}
                }
            }
            stack.pop();
            states.insert(name, 2);
        }

        for name in aliases.keys() {
            if states.get(name).copied().unwrap_or(0) == 0 {
                visit(
                    name,
                    &aliases,
                    &edges,
                    &mut states,
                    &mut stack,
                    &mut reported,
                    diagnostics,
                );
            }
        }

        for statement in statements {
            match &unwrapped_statement(statement).kind {
                StatementKind::Namespace(namespace) => visit_scope(&namespace.body, diagnostics),
                StatementKind::DeclareGlobal(declare_global) => {
                    visit_scope(&declare_global.body, diagnostics);
                }
                _ => {}
            }
        }
    }

    visit_scope(statements, diagnostics);
}

pub(super) fn deduplicate_cyclic_alias_diagnostics(diagnostics: &mut Vec<Diagnostic>) {
    let mut seen = HashSet::new();
    diagnostics.retain(|diagnostic| {
        diagnostic.code.as_deref() != Some("cyclic-type-alias")
            || seen.insert((diagnostic.span.start, diagnostic.span.end))
    });
}

#[derive(Debug, Clone)]
pub(super) struct ProjectTypeAlias {
    pub(super) module: std::path::PathBuf,
    pub(super) namespace: Vec<String>,
    pub(super) declaration: TypeAliasDeclaration,
}

pub(super) fn validate_project_type_alias_cycles(
    compile_time: &crate::compile_time::Context<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    use crate::project::{LinkedExport, LinkedProject, LinkedQuoteBinding, LinkedType};
    use std::collections::BTreeMap;

    fn collect_aliases(
        module: &std::path::Path,
        namespace: &[String],
        locals: &BTreeMap<String, LinkedExport>,
        aliases: &mut BTreeMap<String, ProjectTypeAlias>,
    ) {
        let prefix = format!("{}::", module.display());
        for (name, export) in locals {
            if let Some(LinkedType::TypeAlias {
                declaration,
                canonical,
            }) = &export.ty
            {
                if canonical.starts_with(&prefix) {
                    aliases
                        .entry(canonical.clone())
                        .or_insert_with(|| ProjectTypeAlias {
                            module: module.to_path_buf(),
                            namespace: namespace.to_vec(),
                            declaration: declaration.clone(),
                        });
                }
            }
            if let Some(namespace_export) = &export.namespace {
                let mut nested = namespace.to_vec();
                nested.push(name.clone());
                collect_aliases(module, &nested, &namespace_export.members, aliases);
            }
        }
    }

    fn alias_target(export: &LinkedExport, rest: &[Identifier]) -> Option<String> {
        let mut export = export;
        for segment in rest {
            export = export.namespace.as_ref()?.members.get(&segment.name)?;
        }
        match export.ty.as_ref()? {
            LinkedType::TypeAlias { canonical, .. } => Some(canonical.clone()),
            _ => None,
        }
    }

    fn local_export<'a>(
        module: &'a crate::project::LinkedModule,
        namespace: &[String],
        name: &str,
    ) -> Option<&'a LinkedExport> {
        let mut locals = &module.locals;
        for segment in namespace {
            locals = &locals.get(segment)?.namespace.as_ref()?.members;
        }
        locals.get(name)
    }

    fn binding_target(binding: LinkedQuoteBinding, rest: &[Identifier]) -> Option<String> {
        match binding {
            LinkedQuoteBinding::Named { import, .. } => alias_target(&import.export, rest),
            LinkedQuoteBinding::Namespace(import) => {
                let (first, rest) = rest.split_first()?;
                let export = import.module.exports.get(&first.name)?;
                alias_target(export, rest)
            }
            LinkedQuoteBinding::Standard { .. } => None,
        }
    }

    fn resolve_alias_reference(
        project: &LinkedProject,
        aliases: &BTreeMap<String, ProjectTypeAlias>,
        alias: &ProjectTypeAlias,
        path: &[Identifier],
    ) -> Option<String> {
        let first = path.first()?;
        if alias
            .declaration
            .type_parameters
            .iter()
            .any(|parameter| parameter.name.name == first.name)
        {
            return None;
        }
        let module = project.module(&alias.module)?;
        for depth in (1..=alias.namespace.len()).rev() {
            if let Some(export) = local_export(&module, &alias.namespace[..depth], &first.name) {
                let target = alias_target(export, &path[1..])?;
                return aliases.contains_key(&target).then_some(target);
            }
        }
        let target = binding_target(
            project.quote_scope_binding(&alias.module, &first.name)?,
            &path[1..],
        )?;
        aliases.contains_key(&target).then_some(target)
    }

    fn direct_alias_reference(type_node: &TypeNode) -> Option<Vec<Identifier>> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => Some(vec![name.clone()]),
            TypeNodeKind::Qualified { name, .. } => Some(name.segments.clone()),
            TypeNodeKind::Parenthesized(inner) => direct_alias_reference(inner),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_aliases(
        name: &str,
        aliases: &BTreeMap<String, ProjectTypeAlias>,
        edges: &BTreeMap<String, String>,
        current_module: &std::path::Path,
        states: &mut BTreeMap<String, u8>,
        stack: &mut Vec<String>,
        reported: &mut std::collections::HashSet<String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        states.insert(name.to_owned(), 1);
        stack.push(name.to_owned());
        if let Some(target) = edges.get(name) {
            match states.get(target).copied().unwrap_or(0) {
                0 => visit_aliases(
                    target,
                    aliases,
                    edges,
                    current_module,
                    states,
                    stack,
                    reported,
                    diagnostics,
                ),
                1 => {
                    let cycle_start = stack
                        .iter()
                        .position(|candidate| candidate == target)
                        .unwrap_or(0);
                    let mut cycle = stack[cycle_start..].to_vec();
                    cycle.push(target.clone());
                    for canonical in &cycle[..cycle.len() - 1] {
                        let alias = &aliases[canonical];
                        if alias.module != current_module || !reported.insert(canonical.clone()) {
                            continue;
                        }
                        diagnostics.push(Diagnostic::error_with_code(
                            alias.declaration.name.span,
                            "cyclic-type-alias",
                            format!("type alias cycle: {}", cycle.join(" -> ")),
                        ));
                    }
                }
                _ => {}
            }
        }
        stack.pop();
        states.insert(name.to_owned(), 2);
    }

    let scope = compile_time.declaration_scope();
    let mut aliases = BTreeMap::new();
    for module in scope.project.modules() {
        collect_aliases(&module.path, &[], &module.locals, &mut aliases);
    }
    let edges = aliases
        .iter()
        .filter_map(|(canonical, alias)| {
            let target = alias
                .declaration
                .alias_type()
                .and_then(direct_alias_reference)
                .and_then(|path| resolve_alias_reference(scope.project, &aliases, alias, &path))?;
            Some((canonical.clone(), target))
        })
        .collect::<BTreeMap<_, _>>();
    let mut states = BTreeMap::new();
    let mut stack = Vec::new();
    let mut reported = std::collections::HashSet::new();
    for canonical in aliases.keys() {
        if states.get(canonical).copied().unwrap_or(0) == 0 {
            visit_aliases(
                canonical,
                &aliases,
                &edges,
                scope.path,
                &mut states,
                &mut stack,
                &mut reported,
                diagnostics,
            );
        }
    }
}

pub(super) fn validate_heritage_declarations(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut declarations = Vec::new();
    let mut local = LocalHeritage::default();
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                _ => statement,
            },
            _ => statement,
        };
        match &statement.kind {
            StatementKind::Class(class) => {
                local.classes.insert(&class.name.name, class);
                let mut extends = Vec::new();
                let mut parents = Vec::new();
                if let Some(heritage) = &class.extends {
                    if let Some((name, span)) = class_heritage_name(heritage) {
                        extends.push((name.clone(), span));
                        parents.push((name, span));
                    }
                }
                parents.extend(class.implements.iter().filter_map(type_heritage_name));
                declarations.push(HeritageDeclaration {
                    name: class.name.name.clone(),
                    kind: HeritageDeclarationKind::Class,
                    extends,
                    parents,
                    type_parameters: class
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Interface(interface) => {
                local
                    .interfaces
                    .entry(&interface.name.name)
                    .or_default()
                    .push(interface);
                let extends = interface
                    .extends
                    .iter()
                    .filter_map(type_heritage_name)
                    .collect::<Vec<_>>();
                declarations.push(HeritageDeclaration {
                    name: interface.name.name.clone(),
                    kind: HeritageDeclarationKind::Interface,
                    extends: extends.clone(),
                    parents: extends,
                    type_parameters: interface
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone())
                        .collect(),
                });
            }
            StatementKind::Namespace(namespace) => {
                let mut path = String::new();
                for segment in &namespace.name.segments {
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(&segment.name);
                    local.namespaces.insert(path.clone());
                }
                validate_heritage_declarations(&namespace.body, semantics, diagnostics);
            }
            StatementKind::Import(import) => {
                if let Some(name) = &import.namespace_import {
                    local.namespaces.insert(name.name.clone());
                }
            }
            StatementKind::TypeAlias(alias) => {
                local.aliases.insert(&alias.name.name, alias);
            }
            StatementKind::DeclareGlobal(declare_global) => {
                validate_heritage_declarations(&declare_global.body, semantics, diagnostics);
            }
            _ => {}
        }
    }

    for declaration in &declarations {
        for (parent, span) in &declaration.parents {
            if !declaration.type_parameters.contains(parent)
                && local.namespaces.contains(parent)
                && !local.classes.contains_key(parent.as_str())
                && !local.interfaces.contains_key(parent.as_str())
            {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "invalid-heritage",
                    format!("namespace `{parent}` cannot be a heritage target"),
                ));
            }
        }
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.parents {
            if !seen.insert(parent.as_str()) {
                diagnostics.push(Diagnostic::error(
                    *span,
                    format!(
                        "duplicate inherited type `{parent}` in `{}`",
                        declaration.name
                    ),
                ));
            }
        }
    }

    let declaration_indices = declarations
        .iter()
        .enumerate()
        .map(|(index, declaration)| (declaration.name.as_str(), index))
        .collect::<HashMap<_, _>>();
    for declaration in &declarations {
        let mut seen = HashSet::new();
        for (parent, span) in &declaration.extends {
            if declaration.type_parameters.contains(parent) || !seen.insert(parent.as_str()) {
                continue;
            }
            let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
                continue;
            };
            let parent_kind = declarations[parent_index].kind;
            match (declaration.kind, parent_kind) {
                (HeritageDeclarationKind::Interface, HeritageDeclarationKind::Class) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "interface-extends-class",
                        format!(
                            "interface `{}` cannot extend class `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                (HeritageDeclarationKind::Class, HeritageDeclarationKind::Interface) => {
                    diagnostics.push(Diagnostic::error_with_code(
                        *span,
                        "class-extends-interface",
                        format!(
                            "class `{}` cannot extend interface `{parent}`",
                            declaration.name
                        ),
                    ));
                }
                _ => {}
            }
        }
    }
    let mut states = vec![0_u8; declarations.len()];
    for index in 0..declarations.len() {
        if states[index] == 0 {
            visit_heritage(
                index,
                &declarations,
                &declaration_indices,
                &mut states,
                diagnostics,
            );
        }
    }
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => child,
            _ => statement,
        };
        match &statement.kind {
            StatementKind::Class(class) => {
                local.check_class(class, diagnostics);
                let outer = declaration_type_bindings(&class.type_parameters);
                for target in &class.implements {
                    local.check_parent_instance(target, &outer, semantics, diagnostics);
                }
            }
            StatementKind::TypeAlias(alias) => {
                if let Some(type_node) = alias.alias_type() {
                    local.check_parent_instance(
                        type_node,
                        &declaration_type_bindings(&alias.type_parameters),
                        semantics,
                        diagnostics,
                    );
                }
            }
            StatementKind::Interface(interface) => {
                let outer = declaration_type_bindings(&interface.type_parameters);
                if interface.extends.len() > 1 {
                    local.check_inherited_members(interface, &outer, None, diagnostics);
                }
                for parent in &interface.extends {
                    local.check_parent_instance(parent, &outer, semantics, diagnostics);
                }
            }
            _ => {}
        }
    }

    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(ExportDeclaration {
                kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
                ..
            }) => child,
            _ => statement,
        };
        let mut visitor = HeritageNestedVisitor {
            semantics,
            local: &local,
            diagnostics,
        };
        visit_statement_expressions(statement, &mut visitor);
        validate_heritage_nested_scopes(statement, semantics, diagnostics);
    }
}

pub(super) fn validate_class_expression_heritage(
    class: &ClassExpression,
    local: &LocalHeritage<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let name = class
        .name
        .as_ref()
        .map_or("anonymous class", |identifier| identifier.name.as_str());
    let type_parameters = class
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.name.as_str())
        .collect::<HashSet<_>>();
    let extends = class.extends.as_ref().and_then(class_heritage_name);
    if let Some((parent, span)) = &extends {
        if !type_parameters.contains(parent.as_str()) {
            let has_class_or_interface = local.classes.contains_key(parent.as_str())
                || local.interfaces.contains_key(parent.as_str());
            if local.namespaces.contains(parent) && !has_class_or_interface {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "invalid-heritage",
                    format!("namespace `{parent}` cannot be a heritage target"),
                ));
            }
            if local.interfaces.contains_key(parent.as_str())
                && !local.classes.contains_key(parent.as_str())
            {
                diagnostics.push(Diagnostic::error_with_code(
                    *span,
                    "class-extends-interface",
                    format!("class `{name}` cannot extend interface `{parent}`"),
                ));
            }
        }
    }
    let mut parents = Vec::new();
    if let Some(parent) = extends {
        parents.push(parent);
    }
    parents.extend(class.implements.iter().filter_map(type_heritage_name));

    let mut seen = HashSet::new();
    for (parent, span) in &parents {
        if type_parameters.contains(parent.as_str()) {
            continue;
        }
        if !seen.insert(parent.as_str()) {
            diagnostics.push(Diagnostic::error(
                *span,
                format!("duplicate inherited type `{parent}` in `{name}`"),
            ));
        }
    }
}

pub(super) fn validate_heritage_nested_scopes(
    statement: &Statement,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let statement = match &statement.kind {
        StatementKind::Export(ExportDeclaration {
            kind: ExportKind::Declaration(child) | ExportKind::DefaultDeclaration(child),
            ..
        }) => child.as_ref(),
        _ => statement,
    };
    match &statement.kind {
        StatementKind::Function(function) => {
            validate_heritage_declarations(&function.body.statements, semantics, diagnostics);
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => validate_heritage_declarations(
                        &method.body.statements,
                        semantics,
                        diagnostics,
                    ),
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            validate_heritage_declarations(
                                &body.statements,
                                semantics,
                                diagnostics,
                            );
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => validate_heritage_declarations(
                        &constructor.body.statements,
                        semantics,
                        diagnostics,
                    ),
                    ClassMemberKind::StaticBlock(block) => validate_heritage_declarations(
                        &block.body.statements,
                        semantics,
                        diagnostics,
                    ),
                    ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if let Some(body) = &method.body {
                        validate_heritage_declarations(&body.statements, semantics, diagnostics);
                    }
                }
            }
        }
        StatementKind::Macro(macro_declaration) => {
            validate_heritage_declarations(
                &macro_declaration.body.statements,
                semantics,
                diagnostics,
            );
        }
        StatementKind::Annotation(annotation) => {
            if let Some(constructor) = &annotation.constructor {
                validate_heritage_declarations(
                    &constructor.body.statements,
                    semantics,
                    diagnostics,
                );
            }
        }
        StatementKind::If(if_statement) => {
            validate_heritage_statement_scope(&if_statement.then_branch, semantics, diagnostics);
            if let Some(else_branch) = &if_statement.else_branch {
                validate_heritage_statement_scope(else_branch, semantics, diagnostics);
            }
        }
        StatementKind::While(while_statement) => {
            validate_heritage_statement_scope(&while_statement.body, semantics, diagnostics);
        }
        StatementKind::DoWhile(do_while_statement) => {
            validate_heritage_statement_scope(&do_while_statement.body, semantics, diagnostics);
        }
        StatementKind::For(for_statement) => {
            validate_heritage_statement_scope(&for_statement.body, semantics, diagnostics);
        }
        StatementKind::ForIn(for_in_statement) => {
            validate_heritage_statement_scope(&for_in_statement.body, semantics, diagnostics);
        }
        StatementKind::ForOf(for_of_statement) => {
            validate_heritage_statement_scope(&for_of_statement.body, semantics, diagnostics);
        }
        StatementKind::Try(try_statement) => {
            validate_heritage_declarations(&try_statement.body.statements, semantics, diagnostics);
            for clause in &try_statement.catch_clauses {
                validate_heritage_declarations(&clause.body.statements, semantics, diagnostics);
            }
            if let Some(finally_body) = &try_statement.finally_body {
                validate_heritage_declarations(&finally_body.statements, semantics, diagnostics);
            }
        }
        StatementKind::Block(block) => {
            validate_heritage_declarations(&block.statements, semantics, diagnostics);
        }
        StatementKind::Import(_)
        | StatementKind::Export(_)
        | StatementKind::Enum(_)
        | StatementKind::TypeAlias(_)
        | StatementKind::Namespace(_)
        | StatementKind::DeclareGlobal(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
}

pub(super) fn validate_heritage_statement_scope(
    statement: &Statement,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let StatementKind::Block(block) = &statement.kind {
        validate_heritage_declarations(&block.statements, semantics, diagnostics);
    } else {
        validate_heritage_declarations(std::slice::from_ref(statement), semantics, diagnostics);
    }
}

#[derive(Default)]
pub(super) struct LocalHeritage<'a> {
    pub(super) interfaces: HashMap<&'a str, Vec<&'a InterfaceDeclaration>>,
    pub(super) classes: HashMap<&'a str, &'a ClassDeclaration>,
    pub(super) aliases: HashMap<&'a str, &'a TypeAliasDeclaration>,
    pub(super) namespaces: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum ContractType {
    Named(String, Vec<Self>),
    Literal(&'static str, String),
    Parameter(Span),
    MethodParameter(usize),
    Deferred(Span),
}

impl ContractType {
    pub(super) fn is_known(&self) -> bool {
        match self {
            Self::Deferred(_) => false,
            Self::Named(_, arguments) => arguments.iter().all(Self::is_known),
            _ => true,
        }
    }
}

pub(super) type TypeBindings = HashMap<String, ContractType>;

pub(super) fn declaration_type_bindings(parameters: &[TypeParameter]) -> TypeBindings {
    parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.name.clone(),
                ContractType::Parameter(parameter.span),
            )
        })
        .collect()
}

#[derive(PartialEq, Eq)]
pub(super) enum InheritedMember {
    Property {
        writable: bool,
        value: ContractType,
    },
    Method {
        parameters: SignatureShape<ContractType>,
        result: ContractType,
    },
}

impl LocalHeritage<'_> {
    pub(super) fn contract_type(&self, node: &TypeNode, bindings: &TypeBindings) -> ContractType {
        self.expand_type(node, bindings, &mut HashSet::new())
    }

    pub(super) fn expand_type(
        &self,
        node: &TypeNode,
        bindings: &TypeBindings,
        aliases: &mut HashSet<Span>,
    ) -> ContractType {
        match &node.kind {
            TypeNodeKind::Parenthesized(inner) => self.expand_type(inner, bindings, aliases),
            TypeNodeKind::Array(element) => ContractType::Named(
                "Array".into(),
                vec![self.expand_type(element, bindings, aliases)],
            ),
            TypeNodeKind::Literal(literal) => {
                let (family, value) = match literal {
                    TypeLiteral::String(text) => ("String", text.value.clone()),
                    TypeLiteral::Boolean(value) => ("Boolean", value.to_string()),
                    TypeLiteral::Int(value) => {
                        let value = crate::annotations::parse_int_literal(value)
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| value.replace('_', ""));
                        ("Int", value)
                    }
                    TypeLiteral::Float(value) => {
                        let value = crate::annotations::parse_float_literal(value)
                            .map(|value| format!("{value:?}"))
                            .unwrap_or_else(|| value.replace('_', ""));
                        ("Float", value)
                    }
                    TypeLiteral::Null => return ContractType::Named("null".into(), Vec::new()),
                    TypeLiteral::Undefined => {
                        return ContractType::Named("undefined".into(), Vec::new())
                    }
                };
                ContractType::Literal(family, value)
            }
            TypeNodeKind::NamedTupleElement {
                optional: false,
                type_node,
                ..
            } => self.expand_type(type_node, bindings, aliases),
            TypeNodeKind::Tuple(elements)
                if !elements.iter().any(|node| {
                    matches!(
                        &node.kind,
                        TypeNodeKind::Optional(_)
                            | TypeNodeKind::Rest(_)
                            | TypeNodeKind::NamedTupleElement { optional: true, .. }
                    )
                }) =>
            {
                ContractType::Named(
                    "[]".into(),
                    elements
                        .iter()
                        .map(|element| self.expand_type(element, bindings, aliases))
                        .collect(),
                )
            }
            TypeNodeKind::Union(members) => ContractType::Named(
                "|".into(),
                members
                    .iter()
                    .map(|member| self.expand_type(member, bindings, aliases))
                    .collect(),
            ),
            TypeNodeKind::Intersection(members) => ContractType::Named(
                "&".into(),
                members
                    .iter()
                    .map(|member| self.expand_type(member, bindings, aliases))
                    .collect(),
            ),
            TypeNodeKind::Named { name, arguments } => {
                if let Some(bound) = bindings.get(&name.name) {
                    return bound.clone();
                }
                let arguments: Vec<_> = arguments
                    .iter()
                    .map(|argument| self.expand_type(argument, bindings, aliases))
                    .collect();
                if let Some(alias) = self.aliases.get(name.name.as_str()) {
                    let Some(alias_type) = alias.alias_type() else {
                        return ContractType::Deferred(node.span);
                    };
                    if alias.type_parameters.len() != arguments.len() || !aliases.insert(alias.span)
                    {
                        return ContractType::Deferred(node.span);
                    }
                    let inner = alias
                        .type_parameters
                        .iter()
                        .zip(arguments)
                        .map(|(parameter, value)| (parameter.name.name.clone(), value))
                        .collect();
                    let result = self.expand_type(alias_type, &inner, aliases);
                    aliases.remove(&alias.span);
                    return result;
                }
                ContractType::Named(name.name.clone(), arguments)
            }
            _ => ContractType::Deferred(node.span),
        }
    }

    pub(super) fn instance_bindings(
        &self,
        parameters: &[TypeParameter],
        arguments: &[ContractType],
    ) -> TypeBindings {
        let mut bindings = TypeBindings::new();
        for (index, parameter) in parameters.iter().enumerate() {
            let value = arguments
                .get(index)
                .cloned()
                .or_else(|| {
                    parameter
                        .default
                        .as_ref()
                        .map(|node| self.contract_type(node, &bindings))
                })
                .unwrap_or(ContractType::Parameter(parameter.span));
            bindings.insert(parameter.name.name.clone(), value);
        }
        bindings
    }

    pub(super) fn definitely_not_assignable(
        &self,
        source: &ContractType,
        target: &ContractType,
    ) -> bool {
        let scalar = |name: &str| {
            matches!(
                name,
                "Int" | "String" | "Float" | "Boolean" | "null" | "undefined"
            )
        };
        match (source, target) {
            (ContractType::Literal(left, first), ContractType::Literal(right, second)) => {
                return left != right || first != second
            }
            (ContractType::Literal(family, _), ContractType::Named(name, _)) => {
                return name == "never" || (scalar(name) && name != family)
            }
            (ContractType::Named(name, _), ContractType::Literal(_, _)) => {
                return scalar(name) || name == "unknown"
            }
            _ => {}
        }
        let (ContractType::Named(source, source_args), ContractType::Named(target, target_args)) =
            (source, target)
        else {
            return false;
        };
        if source == target {
            if matches!(source.as_str(), "ReadonlyArray" | "Promise")
                && source_args.len() == target_args.len()
            {
                return source_args
                    .iter()
                    .zip(target_args)
                    .any(|(left, right)| self.definitely_not_assignable(left, right));
            }
            if matches!(source.as_str(), "Array" | "[]") && source_args.len() == target_args.len() {
                return source_args.iter().zip(target_args).any(|(left, right)| {
                    self.definitely_not_assignable(left, right)
                        || self.definitely_not_assignable(right, left)
                });
            }
            return source == "[]" && source_args.len() != target_args.len();
        }
        if source == "never" || target == "unknown" {
            return false;
        }
        if (scalar(source) || source == "unknown") && (scalar(target) || target == "never") {
            return true;
        }
        if (scalar(source) && self.classes.contains_key(target.as_str()))
            || (scalar(target) && self.classes.contains_key(source.as_str()))
        {
            return true;
        }
        if self.classes.contains_key(target.as_str()) {
            let mut current = source.clone();
            let mut visited = HashSet::new();
            while let Some(class) = self.classes.get(current.as_str()) {
                if current == *target || !visited.insert(current.clone()) {
                    return false;
                }
                match &class.extends {
                    None => return true,
                    Some(parent) => match class_heritage_name(parent) {
                        Some((name, _)) => current = name,
                        None => return false,
                    },
                }
            }
        }
        false
    }

    pub(super) fn incompatible(&self, first: &InheritedMember, second: &InheritedMember) -> bool {
        match (first, second) {
            (
                InheritedMember::Property {
                    writable: first_writable,
                    value: first,
                },
                InheritedMember::Property {
                    writable: second_writable,
                    value: second,
                },
            ) => {
                let distinct_nominal = match (first, second) {
                    (ContractType::Named(left, _), ContractType::Named(right, _))
                        if left != right =>
                    {
                        self.is_nominal(left) && self.is_nominal(right)
                    }
                    _ => false,
                };
                (*first_writable && *second_writable && distinct_nominal)
                    || (*first_writable && self.definitely_not_assignable(first, second))
                    || (*second_writable && self.definitely_not_assignable(second, first))
            }
            (
                InheritedMember::Method {
                    parameters: first_params,
                    result: first,
                },
                InheritedMember::Method {
                    parameters: second_params,
                    result: second,
                },
            ) => {
                first_params == second_params
                    && first_params
                        .parameters
                        .iter()
                        .filter_map(|parameter| parameter.type_key.as_ref())
                        .all(ContractType::is_known)
                    && first_params
                        .type_parameters
                        .iter()
                        .flat_map(|parameter| [&parameter.constraint, &parameter.default])
                        .flatten()
                        .all(ContractType::is_known)
                    && self.definitely_not_assignable(first, second)
                    && self.definitely_not_assignable(second, first)
            }
            _ => true,
        }
    }

    pub(super) fn is_nominal(&self, name: &str) -> bool {
        self.classes.contains_key(name)
            || self.interfaces.get(name).is_some_and(|declarations| {
                declarations.iter().all(|interface| {
                    interface.annotations.is_empty()
                        && interface.members.iter().all(|member| {
                            !matches!(
                                member.kind,
                                InterfaceMemberKind::CallSignature(_)
                                    | InterfaceMemberKind::ConstructSignature(_)
                            )
                        })
                })
            })
    }

    pub(super) fn interface_member(
        &self,
        member: &InterfaceMember,
        bindings: &TypeBindings,
    ) -> Option<(String, InheritedMember)> {
        let (name, shape) = match &member.kind {
            InterfaceMemberKind::Field(field) => (
                &field.name,
                InheritedMember::Property {
                    writable: !field.modifiers.is_readonly,
                    value: self.contract_type(&field.type_node, bindings),
                },
            ),
            InterfaceMemberKind::Getter(method) | InterfaceMemberKind::Setter(method) => {
                let setter = matches!(&member.kind, InterfaceMemberKind::Setter(_));
                let node = if setter {
                    method.parameters.first()?.type_node.as_ref()?
                } else {
                    method.return_type.as_ref()?
                };
                (
                    &method.name,
                    InheritedMember::Property {
                        writable: setter,
                        value: self.contract_type(node, bindings),
                    },
                )
            }
            InterfaceMemberKind::Method(method) => {
                let mut inner = bindings.clone();
                for (index, parameter) in method.type_parameters.iter().enumerate() {
                    inner.insert(
                        parameter.name.name.clone(),
                        ContractType::MethodParameter(index),
                    );
                }
                let parameters =
                    parameter_signature(&method.type_parameters, &method.parameters, |node| {
                        self.contract_type(node, &inner)
                    });
                (
                    &method.name,
                    InheritedMember::Method {
                        parameters,
                        result: method
                            .return_type
                            .as_ref()
                            .map(|node| self.contract_type(node, &inner))
                            .unwrap_or(ContractType::Deferred(method.span)),
                    },
                )
            }
            _ => return None,
        };
        Some((member_name_key(name)?, shape))
    }

    pub(super) fn collect_parent_members(
        &self,
        parent: &TypeNode,
        outer: &TypeBindings,
        active: &mut HashSet<Span>,
        visited: &mut HashSet<(Span, Vec<ContractType>)>,
        members: &mut Vec<(String, InheritedMember)>,
    ) {
        let ContractType::Named(name, arguments) = self.contract_type(parent, outer) else {
            return;
        };
        let Some(parents) = self.interfaces.get(name.as_str()) else {
            return;
        };
        for interface in parents {
            if !active.insert(interface.span) {
                continue;
            }
            let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
            let instance = interface
                .type_parameters
                .iter()
                .map(|parameter| bindings[&parameter.name.name].clone())
                .collect();
            if visited.insert((interface.span, instance)) {
                members.extend(
                    interface
                        .members
                        .iter()
                        .filter_map(|member| self.interface_member(member, &bindings)),
                );
                for base in &interface.extends {
                    self.collect_parent_members(base, &bindings, active, visited, members);
                }
            }
            active.remove(&interface.span);
        }
    }

    pub(super) fn check_parent_instance(
        &self,
        target: &TypeNode,
        outer: &TypeBindings,
        _semantics: &AnnotationSemantics,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let ContractType::Named(name, arguments) = self.contract_type(target, outer) else {
            return;
        };
        let Some(parents) = self.interfaces.get(name.as_str()) else {
            return;
        };
        for interface in parents {
            if interface.extends.len() > 1 && !interface.type_parameters.is_empty() {
                let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
                self.check_inherited_members(interface, &bindings, Some(target.span), diagnostics);
            }
        }
    }

    pub(super) fn check_inherited_members(
        &self,
        interface: &InterfaceDeclaration,
        outer: &TypeBindings,
        use_site: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut inherited: HashMap<String, Vec<InheritedMember>> = HashMap::new();
        let mut reported = HashSet::new();
        let mut visited = HashSet::new();
        for parent in &interface.extends {
            let mut members = Vec::new();
            self.collect_parent_members(
                parent,
                outer,
                &mut HashSet::from([interface.span]),
                &mut visited,
                &mut members,
            );
            for (name, member) in &members {
                if inherited.get(name).is_some_and(|previous| {
                    previous
                        .iter()
                        .any(|other| self.incompatible(member, other))
                }) && reported.insert(name.clone())
                {
                    diagnostics.push(Diagnostic::error_with_code(use_site.unwrap_or(parent.span), "inherited-member-conflict",
                        format!("incompatible inherited contracts for member `{name}` in interface `{}`", interface.name.name)));
                }
            }
            for (name, member) in members {
                inherited.entry(name).or_default().push(member);
            }
        }
    }

    pub(super) fn static_members<'b>(
        &'b self,
        mut class: &'b ClassDeclaration,
        name: &str,
    ) -> Option<Vec<&'b ClassMemberKind>> {
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(class.span) {
                return None;
            }
            let members: Vec<_> = class
                .members
                .iter()
                .filter_map(|member| {
                    let (modifiers, key) = match &member.kind {
                        ClassMemberKind::Field(field) => (&field.modifiers, &field.name),
                        ClassMemberKind::Method(method) => (&method.modifiers, &method.name),
                        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                            (&accessor.modifiers, &accessor.name)
                        }
                        _ => return None,
                    };
                    (modifiers.is_static && member_name_key(key).as_deref() == Some(name))
                        .then_some(&member.kind)
                })
                .collect();
            if members.is_empty()
                && (self.namespaces.contains(&class.name.name) || !class.annotations.is_empty())
            {
                return None;
            }
            if !members.is_empty() || class.extends.is_none() {
                return Some(members);
            }
            let (parent, _) = class_heritage_name(class.extends.as_ref()?)?;
            class = self.classes.get(parent.as_str())?;
        }
    }

    pub(super) fn check_static_contract(
        &self,
        class: &ClassDeclaration,
        interface: &InterfaceDeclaration,
        bindings: &TypeBindings,
        span: Span,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for member in &interface.members {
            let (key, optional) = match &member.kind {
                InterfaceMemberKind::Field(field) => (&field.name, field.optional),
                InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) => (&method.name, method.optional),
                _ => continue,
            };
            let Some(name) = member_name_key(key) else {
                continue;
            };
            if name == "prototype" {
                continue;
            }
            let Some(candidates) = self.static_members(class, &name) else {
                continue;
            };
            if candidates.is_empty() && optional {
                continue;
            }
            let compatible = |actual: Option<&TypeNode>, required: Option<&TypeNode>, writable| {
                let (Some(actual), Some(required)) = (actual, required) else {
                    return true;
                };
                let actual = self.contract_type(actual, &TypeBindings::new());
                let required = self.contract_type(required, bindings);
                if writable {
                    !self.definitely_not_assignable(&required, &actual)
                } else {
                    !self.definitely_not_assignable(&actual, &required)
                }
            };
            let property = |ty: Option<&TypeNode>, writable: bool| {
                candidates.iter().any(|candidate| match candidate {
                    ClassMemberKind::Field(field) => {
                        let inferred_family = if field.type_node.is_none() {
                            field
                                .initializer
                                .as_ref()
                                .and_then(|value| match value.kind {
                                    ExpressionKind::IntLiteral(_) => Some("Int"),
                                    ExpressionKind::StringLiteral(_) => Some("String"),
                                    ExpressionKind::BooleanLiteral(_) => Some("Boolean"),
                                    ExpressionKind::FloatLiteral(_) => Some("Float"),
                                    _ => None,
                                })
                        } else {
                            None
                        };
                        let wrong_family = inferred_family.zip(ty).is_some_and(|(family, ty)| {
                            let required = self.contract_type(ty, bindings);
                            if let ContractType::Literal(required_family, _) = required {
                                return family != required_family;
                            }
                            let actual = ContractType::Named(family.into(), Vec::new());
                            if writable {
                                self.definitely_not_assignable(&required, &actual)
                            } else {
                                self.definitely_not_assignable(&actual, &required)
                            }
                        });
                        access_key(field.modifiers.access) == 0
                            && (!writable || !field.modifiers.is_readonly)
                            && (optional || !field.optional)
                            && !wrong_family
                            && compatible(field.type_node.as_ref(), ty, writable)
                    }
                    ClassMemberKind::Getter(getter) => {
                        !writable
                            && access_key(getter.modifiers.access) == 0
                            && compatible(getter.return_type.as_ref(), ty, false)
                    }
                    ClassMemberKind::Setter(setter) => {
                        writable
                            && access_key(setter.modifiers.access) == 0
                            && compatible(
                                setter
                                    .parameters
                                    .first()
                                    .and_then(|parameter| parameter.type_node.as_ref()),
                                ty,
                                true,
                            )
                    }
                    _ => false,
                })
            };
            let satisfied = match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    property(Some(&field.type_node), false)
                        && (field.modifiers.is_readonly || property(Some(&field.type_node), true))
                }
                InterfaceMemberKind::Getter(getter) => property(getter.return_type.as_ref(), false),
                InterfaceMemberKind::Setter(setter) => property(
                    setter
                        .parameters
                        .first()
                        .and_then(|parameter| parameter.type_node.as_ref()),
                    true,
                ),
                InterfaceMemberKind::Method(required) => candidates.iter().any(|candidate| {
                    let ClassMemberKind::Method(actual) = candidate else {
                        return false;
                    };
                    if access_key(actual.modifiers.access) != 0 {
                        return false;
                    }
                    let minimum = |parameters: &[Parameter]| {
                        parameters
                            .iter()
                            .rposition(|parameter| {
                                !parameter.optional && parameter.default_value.is_none()
                            })
                            .map_or(0, |index| index + 1)
                    };
                    actual.parameters.len() >= required.parameters.len()
                        && minimum(&actual.parameters) <= minimum(&required.parameters)
                        && actual.parameters.iter().zip(&required.parameters).all(
                            |(actual, required)| {
                                compatible(
                                    actual.type_node.as_ref(),
                                    required.type_node.as_ref(),
                                    true,
                                )
                            },
                        )
                        && compatible(
                            actual.return_type.as_ref(),
                            required.return_type.as_ref(),
                            false,
                        )
                }),
                _ => continue,
            };
            if !satisfied {
                diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "implements-static-member",
                    format!(
                        "class `{}` must provide compatible public static member `{name}` for `{}`",
                        class.name.name, interface.name.name
                    ),
                ));
            }
        }
    }

    pub(super) fn check_class(&self, class: &ClassDeclaration, diagnostics: &mut Vec<Diagnostic>) {
        let binds = |name: &str| {
            class
                .type_parameters
                .iter()
                .any(|parameter| parameter.name.name == name)
        };
        for contract in &class.implements {
            let TypeNodeKind::Named { name, arguments } = &contract.kind else {
                continue;
            };
            if binds(&name.name) {
                continue;
            }
            let Some(interfaces) = self.interfaces.get(name.name.as_str()) else {
                continue;
            };
            for interface in interfaces {
                if interface
                    .members
                    .iter()
                    .any(|member| matches!(member.kind, InterfaceMemberKind::CallSignature(_)))
                {
                    diagnostics.push(Diagnostic::error_with_code(
                        contract.span,
                        "implements-call-signature",
                        format!(
                            "instances of class `{}` do not provide the call signature of `{}`",
                            class.name.name, name.name
                        ),
                    ));
                }
                if interface
                    .members
                    .iter()
                    .any(|member| matches!(member.kind, InterfaceMemberKind::ConstructSignature(_)))
                {
                    let outer = declaration_type_bindings(&class.type_parameters);
                    let arguments: Vec<_> = arguments
                        .iter()
                        .map(|node| self.contract_type(node, &outer))
                        .collect();
                    let bindings = self.instance_bindings(&interface.type_parameters, &arguments);
                    self.check_static_contract(
                        class,
                        interface,
                        &bindings,
                        contract.span,
                        diagnostics,
                    );
                }
            }
        }
    }
}

pub(super) fn visit_heritage(
    index: usize,
    declarations: &[HeritageDeclaration],
    declaration_indices: &HashMap<&str, usize>,
    states: &mut [u8],
    diagnostics: &mut Vec<Diagnostic>,
) {
    states[index] = 1;
    for (parent, span) in &declarations[index].parents {
        if declarations[index].type_parameters.contains(parent) {
            continue;
        }
        let Some(parent_index) = declaration_indices.get(parent.as_str()).copied() else {
            continue;
        };
        if states[parent_index] == 1 {
            diagnostics.push(Diagnostic::error(
                *span,
                format!("circular inheritance involving `{parent}`"),
            ));
        } else if states[parent_index] == 0 {
            visit_heritage(
                parent_index,
                declarations,
                declaration_indices,
                states,
                diagnostics,
            );
        }
    }
    states[index] = 2;
}

pub(super) fn class_heritage_name(heritage: &ClassHeritage) -> Option<(String, Span)> {
    match heritage {
        ClassHeritage::Type(type_node) => type_heritage_name(type_node),
        ClassHeritage::Expression(expression) => expression_heritage_name(expression),
    }
}

pub(super) fn type_heritage_name(type_node: &TypeNode) -> Option<(String, Span)> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some((name.name.clone(), name.span)),
        TypeNodeKind::Parenthesized(inner) => type_heritage_name(inner),
        TypeNodeKind::Qualified { name, .. } => Some((
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
            type_node.span,
        )),
        _ => None,
    }
}

pub(super) fn expression_heritage_name(expression: &Expression) -> Option<(String, Span)> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some((identifier.name.clone(), identifier.span)),
        ExpressionKind::Parenthesized(inner) => expression_heritage_name(inner),
        _ => None,
    }
}
