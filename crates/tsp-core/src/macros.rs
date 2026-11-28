use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{HashMap, HashSet};

const MAX_EXPANSION_DEPTH: usize = 64;
const MAX_EXECUTION_STEPS: usize = 100_000;
const MAX_MACRO_CALL_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroModule {
    pub specifier: String,
    pub source: String,
}

impl MacroModule {
    pub fn new(specifier: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            specifier: specifier.into(),
            source: source.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MacroExpansion {
    pub source_file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MacroReference {
    module: usize,
    name: usize,
}

#[derive(Debug, Clone)]
enum ImportBinding {
    Builtin(BuiltinFunction),
    Macro(MacroReference),
    Function(MacroReference),
    Namespace(Option<usize>),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinFunction {
    CreateIdentifier,
    CreateClassDeclaration,
    CreateFunctionDeclaration,
    UseMacroContext,
    StringConstructor,
    NumberConstructor,
    BooleanConstructor,
    BigIntConstructor,
}

impl BuiltinFunction {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "createIdentifier" => Self::CreateIdentifier,
            "createClassDeclaration" => Self::CreateClassDeclaration,
            "createFunctionDeclaration" => Self::CreateFunctionDeclaration,
            "useMacroContext" => Self::UseMacroContext,
            "String" => Self::StringConstructor,
            "Number" => Self::NumberConstructor,
            "Boolean" => Self::BooleanConstructor,
            "BigInt" => Self::BigIntConstructor,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
struct ModuleInfo {
    specifier: String,
    source_file: SourceFile,
    macros: Vec<MacroDeclaration>,
    macro_names: HashMap<String, usize>,
    functions: Vec<FunctionDeclaration>,
    function_names: HashMap<String, usize>,
    exports: HashMap<String, ImportBinding>,
    imports: HashMap<String, ImportBinding>,
}

#[derive(Debug)]
struct World {
    modules: Vec<ModuleInfo>,
}

#[derive(Debug, Clone)]
enum MacroNode {
    Statement(Box<Statement>),
    Type(Box<TypeNode>),
    Expression(Box<Expression>),
    Pattern(Pattern),
    Identifier(Identifier),
    Annotation(Annotation),
    ClassMember(ClassMember),
    Parameter(Parameter),
}

impl MacroNode {
    fn kind_name(&self) -> &'static str {
        match self {
            Self::Statement(statement) => statement_kind_name(&statement.kind),
            Self::Type(type_node) => type_kind_name(&type_node.kind),
            Self::Expression(expression) => expression_kind_name(&expression.kind),
            Self::Pattern(_) => "Pattern",
            Self::Identifier(_) => "Identifier",
            Self::Annotation(_) => "Annotation",
            Self::ClassMember(member) => class_member_kind_name(&member.kind),
            Self::Parameter(_) => "Parameter",
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
enum MacroValue {
    Undefined,
    Void,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    BigInt(String),
    Array(Vec<MacroValue>),
    Node(MacroNode),
    Context,
    Opaque(String),
}

impl MacroValue {
    fn type_description(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Void => "void",
            Self::Null => "null",
            Self::Boolean(_) => "Boolean",
            Self::Number(_) => "Number",
            Self::String(_) => "String",
            Self::BigInt(_) => "BigInt",
            Self::Array(_) => "Array",
            Self::Node(node) => node.kind_name(),
            Self::Context => "MacroContext",
            Self::Opaque(_) => "opaque compiler value",
        }
    }
}

#[derive(Debug, Clone)]
struct MacroError {
    span: Span,
    code: &'static str,
    message: String,
}

impl MacroError {
    fn new(span: Span, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            span,
            code,
            message: message.into(),
        }
    }

    fn diagnostic(self) -> Diagnostic {
        Diagnostic::error_with_code(self.span, self.code, self.message)
    }
}

type MacroResult<T> = Result<T, MacroError>;

#[derive(Debug)]
struct ExpansionState {
    diagnostics: Vec<Diagnostic>,
    steps: usize,
}

impl ExpansionState {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            steps: 0,
        }
    }

    fn tick(&mut self, span: Span) -> MacroResult<()> {
        self.steps += 1;
        if self.steps > MAX_EXECUTION_STEPS {
            return Err(MacroError::new(
                span,
                "macro-budget-exceeded",
                format!(
                    "macro expansion exceeded the execution budget of {MAX_EXECUTION_STEPS} steps"
                ),
            ));
        }
        Ok(())
    }

    fn push_error(&mut self, error: MacroError) {
        self.diagnostics.push(error.diagnostic());
    }
}

pub(crate) fn expand_file(source_file: &SourceFile, modules: &[MacroModule]) -> MacroExpansion {
    let mut diagnostics = Vec::new();
    let mut parsed_modules = Vec::new();
    for module in modules {
        match crate::parse_syntax(&module.source) {
            Ok(parsed) => parsed_modules.push((module.specifier.clone(), parsed)),
            Err(errors) => {
                let message = errors
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                diagnostics.push(Diagnostic::error_with_code(
                    Span::empty(0),
                    "macro-module-load",
                    format!(
                        "failed to parse macro module `{}`: {message}",
                        module.specifier
                    ),
                ));
            }
        }
    }

    let world = build_world(source_file.clone(), parsed_modules);
    let mut state = ExpansionState::new();
    state.diagnostics.append(&mut diagnostics);
    let root = world.modules[0].source_file.clone();
    let statements = expand_statement_list(&world, 0, root.statements, 0, &mut state);
    MacroExpansion {
        source_file: SourceFile {
            span: root.span,
            statements,
        },
        diagnostics: state.diagnostics,
    }
}

fn build_world(root: SourceFile, imported_modules: Vec<(String, SourceFile)>) -> World {
    let mut modules = Vec::with_capacity(imported_modules.len() + 1);
    modules.push(ModuleInfo::new("<root>".to_owned(), root));
    for (specifier, file) in imported_modules {
        modules.push(ModuleInfo::new(specifier, file));
    }

    let module_exports = modules
        .iter()
        .enumerate()
        .map(|(index, module)| collect_module_exports(index, module))
        .collect::<Vec<_>>();
    let module_lookup = modules
        .iter()
        .enumerate()
        .map(|(index, module)| (module.specifier.clone(), index))
        .collect::<HashMap<_, _>>();

    for (index, module) in modules.iter_mut().enumerate() {
        let mut imports = HashMap::new();
        collect_imports(
            &module.source_file.statements,
            index,
            &module_lookup,
            &module_exports,
            &mut imports,
        );
        module.imports = imports;
    }

    World { modules }
}

impl ModuleInfo {
    fn new(specifier: String, source_file: SourceFile) -> Self {
        let mut macros = Vec::new();
        let mut functions = Vec::new();
        collect_module_declarations(&source_file.statements, &mut macros, &mut functions);
        let macro_names = macros
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        let function_names = functions
            .iter()
            .enumerate()
            .map(|(index, declaration)| (declaration.name.name.clone(), index))
            .collect();
        Self {
            specifier,
            source_file,
            macros,
            macro_names,
            functions,
            function_names,
            exports: HashMap::new(),
            imports: HashMap::new(),
        }
    }
}

fn collect_module_exports(
    module_index: usize,
    module: &ModuleInfo,
) -> HashMap<String, ImportBinding> {
    let mut exports = HashMap::new();
    collect_exports_from_statements(
        module_index,
        module,
        &module.source_file.statements,
        &mut exports,
    );
    exports
}

fn collect_exports_from_statements(
    module_index: usize,
    module: &ModuleInfo,
    statements: &[Statement],
    exports: &mut HashMap<String, ImportBinding>,
) {
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        match &export.kind {
            ExportKind::Declaration(declaration) => {
                if let Some(name) = declaration_name(declaration) {
                    insert_declaration_export(module_index, module, name, name, exports);
                }
            }
            ExportKind::Named {
                is_type_only: false,
                specifiers,
                source: None,
            } => {
                for specifier in specifiers {
                    let local = module_export_name(&specifier.local);
                    let exported = specifier
                        .exported
                        .as_ref()
                        .map(module_export_name)
                        .unwrap_or_else(|| local.clone());
                    insert_declaration_export(module_index, module, &local, &exported, exports);
                }
            }
            _ => {}
        }
    }
}

fn insert_declaration_export(
    module_index: usize,
    module: &ModuleInfo,
    local: &str,
    exported: &str,
    exports: &mut HashMap<String, ImportBinding>,
) {
    if let Some(index) = module.macro_names.get(local) {
        exports.insert(
            exported.to_owned(),
            ImportBinding::Macro(MacroReference {
                module: module_index,
                name: *index,
            }),
        );
    } else if let Some(index) = module.function_names.get(local) {
        exports.insert(
            exported.to_owned(),
            ImportBinding::Function(MacroReference {
                module: module_index,
                name: *index,
            }),
        );
    }
}

fn collect_module_declarations(
    statements: &[Statement],
    macros: &mut Vec<MacroDeclaration>,
    functions: &mut Vec<FunctionDeclaration>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Macro(declaration) => macros.push(declaration.clone()),
            StatementKind::Function(declaration) => functions.push(declaration.clone()),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => {
                    collect_module_declarations(
                        std::slice::from_ref(declaration),
                        macros,
                        functions,
                    );
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn collect_imports(
    statements: &[Statement],
    module: usize,
    module_lookup: &HashMap<String, usize>,
    exports: &[HashMap<String, ImportBinding>],
    imports: &mut HashMap<String, ImportBinding>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) => {
                let specifier = import.source.value.as_str();
                if specifier == "std/ast" {
                    if let Some(namespace) = &import.namespace_import {
                        imports.insert(namespace.name.clone(), ImportBinding::Namespace(None));
                    }
                    for imported in &import.named_imports {
                        let imported_name = module_export_name(&imported.imported);
                        let local = imported
                            .local
                            .as_ref()
                            .map_or_else(|| imported_name.clone(), |local| local.name.clone());
                        let binding = BuiltinFunction::from_name(&imported_name)
                            .map(ImportBinding::Builtin)
                            .unwrap_or(ImportBinding::Unknown);
                        imports.insert(local, binding);
                    }
                    continue;
                }

                let Some(target) = module_lookup.get(specifier).copied() else {
                    for imported in &import.named_imports {
                        let imported_name = module_export_name(&imported.imported);
                        let local = imported
                            .local
                            .as_ref()
                            .map_or_else(|| imported_name.clone(), |local| local.name.clone());
                        imports.insert(local, ImportBinding::Unknown);
                    }
                    if let Some(namespace) = &import.namespace_import {
                        imports.insert(namespace.name.clone(), ImportBinding::Unknown);
                    }
                    continue;
                };

                if let Some(namespace) = &import.namespace_import {
                    imports.insert(
                        namespace.name.clone(),
                        ImportBinding::Namespace(Some(target)),
                    );
                }
                for imported in &import.named_imports {
                    let imported_name = module_export_name(&imported.imported);
                    let local = imported
                        .local
                        .as_ref()
                        .map_or_else(|| imported_name.clone(), |local| local.name.clone());
                    let binding = exports
                        .get(target)
                        .and_then(|module_exports| module_exports.get(&imported_name))
                        .cloned()
                        .map(|binding| rebind_export(binding, target, module))
                        .unwrap_or(ImportBinding::Unknown);
                    imports.insert(local, binding);
                }
            }
            StatementKind::Namespace(namespace) => {
                collect_imports(&namespace.body, module, module_lookup, exports, imports);
            }
            _ => {}
        }
    }
}

fn rebind_export(binding: ImportBinding, target: usize, _module: usize) -> ImportBinding {
    match binding {
        ImportBinding::Macro(reference) => ImportBinding::Macro(MacroReference {
            module: target,
            name: reference.name,
        }),
        ImportBinding::Function(reference) => ImportBinding::Function(MacroReference {
            module: target,
            name: reference.name,
        }),
        other => other,
    }
}

fn declaration_name(statement: &Statement) -> Option<&str> {
    match &statement.kind {
        StatementKind::Function(declaration) => Some(&declaration.name.name),
        StatementKind::Class(declaration) => Some(&declaration.name.name),
        StatementKind::Interface(declaration) => Some(&declaration.name.name),
        StatementKind::Enum(declaration) => Some(&declaration.name.name),
        StatementKind::TypeAlias(declaration) => Some(&declaration.name.name),
        StatementKind::Namespace(declaration) => declaration
            .name
            .segments
            .last()
            .map(|name| name.name.as_str()),
        StatementKind::Annotation(declaration) => Some(&declaration.name.name),
        StatementKind::Macro(declaration) => Some(&declaration.name.name),
        _ => None,
    }
}

fn module_export_name(name: &ModuleExportName) -> String {
    match name {
        ModuleExportName::Identifier(identifier) => identifier.name.clone(),
        ModuleExportName::String(string) => string.value.clone(),
    }
}

fn resolve_macro<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<(MacroReference, &'a MacroDeclaration)> {
    let current = &world.modules[module];
    let reference = if let Some(index) = current.macro_names.get(name) {
        MacroReference {
            module,
            name: *index,
        }
    } else {
        match current.imports.get(name) {
            Some(ImportBinding::Macro(reference)) => *reference,
            _ => return None,
        }
    };
    let declaration = world
        .modules
        .get(reference.module)?
        .macros
        .get(reference.name)?;
    Some((reference, declaration))
}

fn resolve_function<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<(usize, &'a FunctionDeclaration)> {
    let current = &world.modules[module];
    let (target, index) = if let Some(index) = current.function_names.get(name) {
        (module, *index)
    } else {
        match current.imports.get(name) {
            Some(ImportBinding::Function(reference)) => (reference.module, reference.name),
            _ => return None,
        }
    };
    Some((target, world.modules.get(target)?.functions.get(index)?))
}

fn resolve_builtin(world: &World, module: usize, name: &str) -> Option<BuiltinFunction> {
    if let Some(ImportBinding::Builtin(builtin)) = world.modules[module].imports.get(name) {
        return Some(*builtin);
    }
    BuiltinFunction::from_name(name)
}

fn expand_statement_list(
    world: &World,
    module: usize,
    statements: Vec<Statement>,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    let mut expanded = Vec::new();
    for statement in statements {
        expanded.extend(expand_statement(world, module, statement, depth, state));
    }
    expanded
}

fn expand_statement(
    world: &World,
    module: usize,
    statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Vec<Statement> {
    if depth > MAX_EXPANSION_DEPTH {
        state.push_error(MacroError::new(
            statement.span,
            "macro-recursion-limit",
            format!("macro expansion exceeded the depth limit of {MAX_EXPANSION_DEPTH}"),
        ));
        return vec![statement];
    }
    if let Err(error) = state.tick(statement.span) {
        state.push_error(error);
        return vec![statement];
    }

    if let StatementKind::Export(export) = statement.kind {
        let export_span = export.span;
        return match export.kind {
            ExportKind::Declaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| Statement {
                        span: export_span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export_span,
                            kind: ExportKind::Declaration(Box::new(declaration)),
                        }),
                    })
                    .collect()
            }
            ExportKind::DefaultDeclaration(declaration) => {
                expand_statement(world, module, *declaration, depth, state)
                    .into_iter()
                    .map(|declaration| Statement {
                        span: export_span,
                        kind: StatementKind::Export(ExportDeclaration {
                            span: export_span,
                            kind: ExportKind::DefaultDeclaration(Box::new(declaration)),
                        }),
                    })
                    .collect()
            }
            other => vec![Statement {
                span: statement.span,
                kind: StatementKind::Export(ExportDeclaration {
                    span: export_span,
                    kind: other,
                }),
            }],
        };
    }

    let annotations = statement_annotations(&statement)
        .cloned()
        .unwrap_or_default();
    let mut macro_calls = Vec::new();
    for annotation in &annotations {
        let Some(name) = simple_annotation_name(annotation) else {
            continue;
        };
        if let Some((reference, declaration)) = resolve_macro(world, module, name) {
            macro_calls.push((annotation.clone(), reference, declaration.clone()));
        }
    }

    let mut current = vec![statement];
    for (annotation, reference, declaration) in macro_calls {
        let mut next = Vec::new();
        for candidate in current {
            let mut candidate = remove_annotation_from_statement(candidate, &annotation);
            match execute_statement_macro(
                world,
                module,
                &reference,
                &declaration,
                &annotation,
                &mut candidate,
                state,
            ) {
                Ok(statements) => next.extend(statements),
                Err(error) => {
                    state.push_error(error);
                    next.push(candidate);
                }
            }
        }
        current = next;
    }

    let mut expanded = Vec::new();
    for statement in current {
        let has_follow_up_macro = statement_annotations(&statement).is_some_and(|annotations| {
            annotations.iter().any(|annotation| {
                simple_annotation_name(annotation)
                    .is_some_and(|name| resolve_macro(world, module, name).is_some())
            })
        });
        if has_follow_up_macro {
            expanded.extend(expand_statement(world, module, statement, depth + 1, state));
        } else {
            expanded.push(expand_statement_children(
                world, module, statement, depth, state,
            ));
        }
    }
    expanded
}

fn expand_statement_children(
    world: &World,
    module: usize,
    mut statement: Statement,
    depth: usize,
    state: &mut ExpansionState,
) -> Statement {
    match &mut statement.kind {
        StatementKind::Function(function) => {
            expand_block_children(world, module, &mut function.body, depth + 1, state);
        }
        StatementKind::Class(class) => {
            expand_class_members(world, module, &mut class.members, depth + 1, state);
        }
        StatementKind::Namespace(namespace) => {
            namespace.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut namespace.body),
                depth + 1,
                state,
            );
        }
        StatementKind::DeclareGlobal(global) => {
            global.body = expand_statement_list(
                world,
                module,
                std::mem::take(&mut global.body),
                depth + 1,
                state,
            );
        }
        StatementKind::Block(block) => {
            expand_block_children(world, module, block, depth + 1, state);
        }
        StatementKind::If(branch) => {
            *branch.then_branch = expand_statement_children(
                world,
                module,
                (*branch.then_branch).clone(),
                depth + 1,
                state,
            );
            if let Some(else_branch) = &mut branch.else_branch {
                **else_branch = expand_statement_children(
                    world,
                    module,
                    (**else_branch).clone(),
                    depth + 1,
                    state,
                );
            }
        }
        StatementKind::While(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::For(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForIn(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::ForOf(loop_statement) => {
            *loop_statement.body = expand_statement_children(
                world,
                module,
                (*loop_statement.body).clone(),
                depth + 1,
                state,
            );
        }
        StatementKind::Try(try_statement) => {
            expand_block_children(world, module, &mut try_statement.body, depth + 1, state);
            for clause in &mut try_statement.catch_clauses {
                expand_block_children(world, module, &mut clause.body, depth + 1, state);
            }
            if let Some(finally_body) = &mut try_statement.finally_body {
                expand_block_children(world, module, finally_body, depth + 1, state);
            }
        }
        _ => {}
    }
    statement
}

fn expand_block_children(
    world: &World,
    module: usize,
    block: &mut BlockStatement,
    depth: usize,
    state: &mut ExpansionState,
) {
    block.statements = expand_statement_list(
        world,
        module,
        std::mem::take(&mut block.statements),
        depth,
        state,
    );
}

fn expand_class_members(
    world: &World,
    module: usize,
    members: &mut Vec<ClassMember>,
    depth: usize,
    state: &mut ExpansionState,
) {
    let mut expanded = Vec::new();
    for member in std::mem::take(members) {
        let annotations = member.annotations.clone();
        let macro_calls = annotations
            .iter()
            .filter_map(|annotation| {
                let name = simple_annotation_name(annotation)?;
                let (reference, declaration) = resolve_macro(world, module, name)?;
                Some((annotation.clone(), reference, declaration.clone()))
            })
            .collect::<Vec<_>>();

        if macro_calls.is_empty() {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
            continue;
        }

        let mut current = vec![member];
        for (annotation, reference, declaration) in macro_calls {
            let mut next = Vec::new();
            for mut candidate in current {
                candidate.annotations.retain(|item| item != &annotation);
                match execute_class_member_macro(
                    world,
                    module,
                    &reference,
                    &declaration,
                    &annotation,
                    &mut candidate,
                    state,
                ) {
                    Ok(mut values) => next.append(&mut values),
                    Err(error) => {
                        state.push_error(error);
                        next.push(candidate);
                    }
                }
            }
            current = next;
        }
        for member in current {
            expanded.push(expand_class_member_children(
                world, module, member, depth, state,
            ));
        }
    }
    *members = expanded;
}

fn expand_class_member_children(
    world: &World,
    module: usize,
    mut member: ClassMember,
    depth: usize,
    state: &mut ExpansionState,
) -> ClassMember {
    match &mut member.kind {
        ClassMemberKind::Method(method) => {
            expand_block_children(world, module, &mut method.body, depth + 1, state);
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            if let Some(body) = &mut accessor.body {
                expand_block_children(world, module, body, depth + 1, state);
            }
        }
        ClassMemberKind::Constructor(constructor) => {
            expand_block_children(world, module, &mut constructor.body, depth + 1, state);
        }
        ClassMemberKind::StaticBlock(block) => {
            expand_block_children(world, module, &mut block.body, depth + 1, state);
        }
        _ => {}
    }
    member
}

fn execute_statement_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut Statement,
    state: &mut ExpansionState,
) -> MacroResult<Vec<Statement>> {
    validate_macro_target(declaration, &MacroNode::Statement(Box::new(target.clone())))?;
    let target_value = MacroValue::Node(MacroNode::Statement(Box::new(target.clone())));
    let value = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        target_value,
        state,
    )?;
    validate_macro_return(declaration, &value)?;
    macro_value_to_statements(value, annotation.span)
}

fn execute_class_member_macro(
    world: &World,
    module: usize,
    reference: &MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: &mut ClassMember,
    state: &mut ExpansionState,
) -> MacroResult<Vec<ClassMember>> {
    validate_macro_target(declaration, &MacroNode::ClassMember(target.clone()))?;
    let target_value = MacroValue::Node(MacroNode::ClassMember(target.clone()));
    let value = execute_macro(
        world,
        module,
        *reference,
        declaration,
        annotation,
        target_value,
        state,
    )?;
    validate_macro_return(declaration, &value)?;
    macro_value_to_class_members(value, annotation.span)
}

fn simple_annotation_name(annotation: &Annotation) -> Option<&str> {
    if annotation.name.segments.len() == 1 {
        Some(annotation.name.segments[0].name.as_str())
    } else {
        None
    }
}

fn statement_annotations(statement: &Statement) -> Option<&Vec<Annotation>> {
    match &statement.kind {
        StatementKind::Import(declaration) => Some(&declaration.annotations),
        StatementKind::Function(declaration) => Some(&declaration.annotations),
        StatementKind::Class(declaration) => Some(&declaration.annotations),
        StatementKind::Enum(declaration) => Some(&declaration.annotations),
        StatementKind::Interface(declaration) => Some(&declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&declaration.annotations),
        StatementKind::Macro(declaration) => Some(&declaration.annotations),
        _ => None,
    }
}

fn remove_annotation_from_statement(
    mut statement: Statement,
    annotation: &Annotation,
) -> Statement {
    if let Some(annotations) = statement_annotations_mut(&mut statement) {
        annotations.retain(|item| item != annotation);
    }
    statement
}

fn statement_annotations_mut(statement: &mut Statement) -> Option<&mut Vec<Annotation>> {
    match &mut statement.kind {
        StatementKind::Import(declaration) => Some(&mut declaration.annotations),
        StatementKind::Function(declaration) => Some(&mut declaration.annotations),
        StatementKind::Class(declaration) => Some(&mut declaration.annotations),
        StatementKind::Enum(declaration) => Some(&mut declaration.annotations),
        StatementKind::Interface(declaration) => Some(&mut declaration.annotations),
        StatementKind::TypeAlias(declaration) => Some(&mut declaration.annotations),
        StatementKind::Namespace(declaration) => Some(&mut declaration.annotations),
        StatementKind::Annotation(declaration) => Some(&mut declaration.annotations),
        StatementKind::Macro(declaration) => Some(&mut declaration.annotations),
        _ => None,
    }
}

fn statement_kind_name(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "ImportDeclaration",
        StatementKind::Export(_) => "ExportDeclaration",
        StatementKind::Function(_) => "FunctionDeclaration",
        StatementKind::Class(_) => "ClassDeclaration",
        StatementKind::Enum(_) => "EnumDeclaration",
        StatementKind::Interface(_) => "InterfaceDeclaration",
        StatementKind::TypeAlias(_) => "TypeAliasDeclaration",
        StatementKind::Namespace(_) => "NamespaceDeclaration",
        StatementKind::Annotation(_) => "AnnotationDeclaration",
        StatementKind::Macro(_) => "MacroDeclaration",
        StatementKind::DeclareGlobal(_) => "DeclareGlobalDeclaration",
        StatementKind::Variable(_) => "VariableStatement",
        StatementKind::Return(_) => "ReturnStatement",
        StatementKind::If(_) => "IfStatement",
        StatementKind::While(_) => "WhileStatement",
        StatementKind::DoWhile(_) => "DoWhileStatement",
        StatementKind::For(_) => "ForStatement",
        StatementKind::ForIn(_) => "ForInStatement",
        StatementKind::ForOf(_) => "ForOfStatement",
        StatementKind::Break(_) => "BreakStatement",
        StatementKind::Continue(_) => "ContinueStatement",
        StatementKind::Try(_) => "TryStatement",
        StatementKind::Using(_) => "UsingStatement",
        StatementKind::Block(_) => "BlockStatement",
        StatementKind::Expression(_) => "ExpressionStatement",
        StatementKind::Empty => "EmptyStatement",
    }
}

fn class_member_kind_name(kind: &ClassMemberKind) -> &'static str {
    match kind {
        ClassMemberKind::Field(_) => "ClassFieldDeclaration",
        ClassMemberKind::Method(_) => "MethodDeclaration",
        ClassMemberKind::Getter(_) => "ClassGetterDeclaration",
        ClassMemberKind::Setter(_) => "ClassSetterDeclaration",
        ClassMemberKind::Constructor(_) => "ClassConstructorDeclaration",
        ClassMemberKind::IndexSignature(_) => "IndexSignatureDeclaration",
        ClassMemberKind::StaticBlock(_) => "StaticBlockDeclaration",
    }
}

fn expression_kind_name(kind: &ExpressionKind) -> &'static str {
    match kind {
        ExpressionKind::Identifier(_) => "Identifier",
        ExpressionKind::NumberLiteral(_) => "NumberLiteral",
        ExpressionKind::BigIntLiteral(_) => "BigIntLiteral",
        ExpressionKind::StringLiteral(_) => "StringLiteral",
        ExpressionKind::BooleanLiteral(_) => "BooleanLiteral",
        ExpressionKind::NullLiteral => "NullLiteral",
        ExpressionKind::UndefinedLiteral => "UndefinedLiteral",
        ExpressionKind::ArrayLiteral(_) => "ArrayLiteral",
        ExpressionKind::Call { .. } => "CallExpression",
        ExpressionKind::Member { .. } => "MemberExpression",
        ExpressionKind::Index { .. } => "IndexExpression",
        ExpressionKind::Arrow(_) => "ArrowFunctionExpression",
        ExpressionKind::Function(_) => "FunctionExpression",
        ExpressionKind::Class(_) => "ClassExpression",
        ExpressionKind::Quote(_) => "QuoteExpression",
        ExpressionKind::Match(_) => "MatchExpression",
        ExpressionKind::Template(_) => "TemplateLiteral",
        ExpressionKind::Parenthesized(_) => "ParenthesizedExpression",
        _ => "Expression",
    }
}

fn type_kind_name(kind: &TypeNodeKind) -> &'static str {
    match kind {
        TypeNodeKind::Named { .. } => "TypeReference",
        TypeNodeKind::Qualified { .. } => "TypeReference",
        TypeNodeKind::Array(_) => "ArrayType",
        TypeNodeKind::Tuple(_) => "TupleType",
        TypeNodeKind::Literal(_) => "LiteralType",
        TypeNodeKind::TypeQuery(_) => "TypeQuery",
        TypeNodeKind::Conditional { .. } => "ConditionalType",
        TypeNodeKind::Mapped(_) => "MappedType",
        TypeNodeKind::TemplateLiteral(_) => "TemplateLiteralType",
        TypeNodeKind::Match(_) => "TypeMatchExpression",
        TypeNodeKind::Function(_) => "FunctionType",
        TypeNodeKind::Object(_) => "ObjectType",
        TypeNodeKind::IndexedAccess { .. } => "IndexedAccessType",
        _ => "TypeNode",
    }
}

fn validate_macro_target(declaration: &MacroDeclaration, target: &MacroNode) -> MacroResult<()> {
    let Some(parameter) = declaration.parameters.first() else {
        return Err(MacroError::new(
            declaration.span,
            "macro-target-mismatch",
            "macro declarations require a target parameter",
        ));
    };
    let Some(type_node) = &parameter.type_node else {
        return Err(MacroError::new(
            parameter.span,
            "macro-target-mismatch",
            "the first macro parameter must declare an AST node type",
        ));
    };
    let constraints = declaration
        .type_parameters
        .iter()
        .map(|parameter| (parameter.name.name.as_str(), parameter.constraint.as_ref()))
        .collect::<HashMap<_, _>>();
    if macro_target_matches_type(type_node, target, &constraints, &mut HashSet::new()) {
        Ok(())
    } else {
        Err(MacroError::new(
            parameter.span,
            "macro-target-mismatch",
            format!(
                "macro `{}` expects a {} target, but `{}` was provided",
                declaration.name.name,
                type_node_display_name(type_node),
                target.kind_name()
            ),
        ))
    }
}

fn macro_target_matches_type(
    type_node: &TypeNode,
    target: &MacroNode,
    constraints: &HashMap<&str, Option<&TypeNode>>,
    seen: &mut HashSet<String>,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => {
            if let Some(constraint) = constraints.get(name.name.as_str()) {
                let Some(constraint) = constraint else {
                    return false;
                };
                if !seen.insert(name.name.clone()) {
                    return false;
                }
                let matches = macro_target_matches_type(constraint, target, constraints, seen);
                seen.remove(&name.name);
                return matches;
            }
            node_matches_type_name(target, &name.name)
        }
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .last()
            .is_some_and(|name| node_matches_type_name(target, &name.name)),
        TypeNodeKind::Parenthesized(inner) => {
            macro_target_matches_type(inner, target, constraints, seen)
        }
        _ => false,
    }
}

fn validate_macro_return(declaration: &MacroDeclaration, value: &MacroValue) -> MacroResult<()> {
    let Some(return_type) = &declaration.return_type else {
        return Ok(());
    };
    if macro_value_matches_return_type(value, return_type, declaration) {
        Ok(())
    } else {
        Err(MacroError::new(
            return_type.span,
            "macro-return-type",
            format!(
                "macro `{}` returned {}, which does not match its declared {} return type",
                declaration.name.name,
                value.type_description(),
                type_node_display_name(return_type)
            ),
        ))
    }
}

fn macro_value_matches_return_type(
    value: &MacroValue,
    return_type: &TypeNode,
    declaration: &MacroDeclaration,
) -> bool {
    let constraint_names = declaration
        .type_parameters
        .iter()
        .map(|parameter| (parameter.name.name.as_str(), parameter.constraint.as_ref()))
        .collect::<HashMap<_, _>>();
    macro_value_matches_type(value, return_type, &constraint_names)
}

fn macro_value_matches_type(
    value: &MacroValue,
    type_node: &TypeNode,
    constraints: &HashMap<&str, Option<&TypeNode>>,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            if let Some(constraint) = constraints.get(name.name.as_str()) {
                return constraint.is_none_or(|constraint| {
                    macro_value_matches_type(value, constraint, constraints)
                });
            }
            match name.name.as_str() {
                "void" => matches!(value, MacroValue::Void | MacroValue::Undefined),
                "unknown" => true,
                "Array" => match value {
                    MacroValue::Array(values) => arguments.first().is_none_or(|element_type| {
                        values
                            .iter()
                            .all(|value| macro_value_matches_type(value, element_type, constraints))
                    }),
                    _ => false,
                },
                type_name => match value {
                    MacroValue::Node(node) => node_matches_type_name(node, type_name),
                    MacroValue::String(_) => type_name == "String",
                    MacroValue::Number(_) => type_name == "Number",
                    MacroValue::Boolean(_) => type_name == "Boolean",
                    MacroValue::BigInt(_) => type_name == "BigInt",
                    MacroValue::Null => type_name == "null",
                    MacroValue::Undefined => type_name == "undefined",
                    MacroValue::Context => type_name == "MacroContext",
                    _ => false,
                },
            }
        }
        TypeNodeKind::Array(element_type) => match value {
            MacroValue::Array(values) => values
                .iter()
                .all(|value| macro_value_matches_type(value, element_type, constraints)),
            _ => false,
        },
        TypeNodeKind::Parenthesized(inner) => macro_value_matches_type(value, inner, constraints),
        _ => true,
    }
}

fn node_matches_type_name(node: &MacroNode, expected: &str) -> bool {
    let actual = node.kind_name();
    actual == expected
        || matches!(
            (expected, actual),
            ("Node", _)
                | ("Declaration", "ClassDeclaration" | "FunctionDeclaration")
                | ("Declaration", "InterfaceDeclaration" | "EnumDeclaration")
                | (
                    "Declaration",
                    "TypeAliasDeclaration" | "NamespaceDeclaration"
                )
                | ("Declaration", "AnnotationDeclaration" | "MacroDeclaration")
                | ("Declaration", "ImportDeclaration" | "ExportDeclaration")
                | ("Statement", "ExpressionStatement" | "BlockStatement")
                | ("Expression", "Identifier")
                | ("Identifier", "Identifier")
                | ("TypeNode", "TypeReference")
                | ("TypeNode", "ArrayType" | "TupleType" | "LiteralType")
                | ("TypeNode", "TypeQuery" | "ConditionalType" | "MappedType")
                | (
                    "TypeNode",
                    "TemplateLiteralType" | "FunctionType" | "ObjectType"
                )
                | ("TypeNode", "IndexedAccessType")
                | ("MethodDeclaration", "MethodDeclaration")
        )
}

fn annotation_type_name(type_node: &TypeNode) -> Option<&str> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.as_str()),
        TypeNodeKind::Qualified { name, .. } => name.segments.last().map(|name| name.name.as_str()),
        _ => None,
    }
}

fn type_node_display_name(type_node: &TypeNode) -> String {
    annotation_type_name(type_node).unwrap_or("AST").to_owned()
}

fn macro_value_to_statements(value: MacroValue, span: Span) -> MacroResult<Vec<Statement>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(vec![*statement]),
        MacroValue::Array(values) => {
            let mut statements = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::Statement(statement)) => {
                        statements.push(*statement);
                    }
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro statement sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(statements)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a declaration cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn macro_value_to_class_members(value: MacroValue, span: Span) -> MacroResult<Vec<ClassMember>> {
    match value {
        MacroValue::Void | MacroValue::Undefined => Ok(Vec::new()),
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(vec![member]),
        MacroValue::Array(values) => {
            let mut members = Vec::with_capacity(values.len());
            for value in values {
                match value {
                    MacroValue::Node(MacroNode::ClassMember(member)) => members.push(member),
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-return-type",
                            format!(
                                "a macro class-member sequence cannot contain {}",
                                other.type_description()
                            ),
                        ));
                    }
                }
            }
            Ok(members)
        }
        other => Err(MacroError::new(
            span,
            "macro-return-type",
            format!(
                "a macro targeting a class member cannot return {}",
                other.type_description()
            ),
        )),
    }
}

fn execute_macro(
    world: &World,
    calling_module: usize,
    reference: MacroReference,
    declaration: &MacroDeclaration,
    annotation: &Annotation,
    target: MacroValue,
    state: &mut ExpansionState,
) -> MacroResult<MacroValue> {
    let mut evaluator = Evaluator::new(world, reference.module, state);
    evaluator.call_depth = 0;
    evaluator.bind_macro_parameters(declaration, annotation, target, calling_module)?;
    match evaluator.execute_block(&declaration.body)? {
        Flow::Return(value) => Ok(value),
        Flow::Break | Flow::Continue => Err(MacroError::new(
            declaration.span,
            "macro-execution",
            "macro bodies cannot break or continue outside a loop",
        )),
        Flow::None => Ok(MacroValue::Void),
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
enum Flow {
    None,
    Return(MacroValue),
    Break,
    Continue,
}

struct Evaluator<'a, 'b> {
    world: &'a World,
    module: usize,
    scopes: Vec<HashMap<String, MacroValue>>,
    state: &'b mut ExpansionState,
    call_depth: usize,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    fn new(world: &'a World, module: usize, state: &'b mut ExpansionState) -> Self {
        Self {
            world,
            module,
            scopes: vec![HashMap::new()],
            state,
            call_depth: 0,
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: String, value: MacroValue) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, value);
        }
    }

    fn lookup(&self, name: &str) -> Option<MacroValue> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    fn assign(&mut self, name: &str, value: MacroValue) -> MacroResult<()> {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(slot) = scope.get_mut(name) {
                *slot = value;
                return Ok(());
            }
        }
        Err(MacroError::new(
            Span::empty(0),
            "macro-execution",
            format!("cannot assign to unknown macro binding `{name}`"),
        ))
    }

    fn bind_macro_parameters(
        &mut self,
        declaration: &MacroDeclaration,
        annotation: &Annotation,
        target: MacroValue,
        _calling_module: usize,
    ) -> MacroResult<()> {
        let mut values = vec![target];
        for argument in &annotation.arguments {
            values.push(self.annotation_argument_value(argument)?);
        }
        self.bind_parameters(&declaration.parameters, values, declaration.span)
    }

    fn annotation_argument_value(
        &mut self,
        argument: &AnnotationArgument,
    ) -> MacroResult<MacroValue> {
        match argument {
            AnnotationArgument::Expression(expression) => self.evaluate_expression(expression),
            AnnotationArgument::Type(type_node) => Ok(MacroValue::Node(MacroNode::Type(Box::new(
                type_node.clone(),
            )))),
            AnnotationArgument::Spread(spread) => Err(MacroError::new(
                spread.span,
                "macro-unsupported",
                "spread annotation arguments are not supported by macro V1",
            )),
        }
    }

    fn bind_parameters(
        &mut self,
        parameters: &[Parameter],
        values: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<()> {
        let mut value_index = 0;
        for parameter in parameters {
            let name = binding_name(&parameter.pattern).ok_or_else(|| {
                MacroError::new(
                    parameter.span,
                    "macro-unsupported",
                    "macro parameters must use identifier bindings",
                )
            })?;
            let value = if parameter.is_rest {
                let rest = values.get(value_index..).unwrap_or_default().to_vec();
                value_index = values.len();
                MacroValue::Array(rest)
            } else if let Some(value) = values.get(value_index).cloned() {
                value_index += 1;
                value
            } else if let Some(default_value) = &parameter.default_value {
                self.evaluate_expression(default_value)?
            } else if parameter.optional {
                MacroValue::Undefined
            } else {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!("missing required macro argument `{name}`"),
                ));
            };
            self.bind(name, value);
        }
        if value_index < values.len() {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro received {} extra argument(s)",
                    values.len() - value_index
                ),
            ));
        }
        Ok(())
    }

    fn execute_block(&mut self, block: &BlockStatement) -> MacroResult<Flow> {
        self.push_scope();
        let mut result = Flow::None;
        for statement in &block.statements {
            let flow = self.execute_statement(statement)?;
            if !matches!(flow, Flow::None) {
                result = flow;
                break;
            }
        }
        self.pop_scope();
        Ok(result)
    }

    fn execute_statement(&mut self, statement: &Statement) -> MacroResult<Flow> {
        self.state.tick(statement.span)?;
        match &statement.kind {
            StatementKind::Variable(variable) => {
                for declaration in &variable.declarations {
                    let name = binding_name(&declaration.pattern).ok_or_else(|| {
                        MacroError::new(
                            declaration.span,
                            "macro-unsupported",
                            "macro local declarations must use identifier bindings",
                        )
                    })?;
                    let value = match &declaration.initializer {
                        Some(initializer) => self.evaluate_expression(initializer)?,
                        None => MacroValue::Undefined,
                    };
                    self.bind(name, value);
                }
                Ok(Flow::None)
            }
            StatementKind::Return(return_statement) => {
                let value = match &return_statement.argument {
                    Some(argument) => self.evaluate_expression(argument)?,
                    None => MacroValue::Void,
                };
                Ok(Flow::Return(value))
            }
            StatementKind::If(if_statement) => {
                if truthy(&self.evaluate_expression(&if_statement.condition)?) {
                    self.execute_statement(&if_statement.then_branch)
                } else if let Some(else_branch) = &if_statement.else_branch {
                    self.execute_statement(else_branch)
                } else {
                    Ok(Flow::None)
                }
            }
            StatementKind::Block(block) => self.execute_block(block),
            StatementKind::Expression(expression) => {
                self.evaluate_expression(&expression.expression)?;
                Ok(Flow::None)
            }
            StatementKind::While(while_statement) => {
                while truthy(&self.evaluate_expression(&while_statement.condition)?) {
                    match self.execute_statement(&while_statement.body)? {
                        Flow::None | Flow::Continue => {}
                        Flow::Break => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::None)
            }
            StatementKind::Break(_) => Ok(Flow::Break),
            StatementKind::Continue(_) => Ok(Flow::Continue),
            StatementKind::Empty => Ok(Flow::None),
            _ => Err(MacroError::new(
                statement.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    statement_kind_name(&statement.kind)
                ),
            )),
        }
    }

    fn evaluate_expression(&mut self, expression: &Expression) -> MacroResult<MacroValue> {
        self.state.tick(expression.span)?;
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(value) = self.lookup(&identifier.name) {
                    return Ok(value);
                }
                match self.world.modules[self.module]
                    .imports
                    .get(&identifier.name)
                {
                    Some(ImportBinding::Builtin(builtin)) => {
                        Ok(MacroValue::Opaque(format!("builtin:{builtin:?}")))
                    }
                    _ => Err(MacroError::new(
                        identifier.span,
                        "macro-execution",
                        format!("unknown macro value `{}`", identifier.name),
                    )),
                }
            }
            ExpressionKind::NumberLiteral(value) => {
                let parsed = value.parse::<f64>().map_err(|_| {
                    MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!("invalid numeric literal `{value}`"),
                    )
                })?;
                Ok(MacroValue::Number(parsed))
            }
            ExpressionKind::BigIntLiteral(value) => {
                Ok(MacroValue::BigInt(value.trim_end_matches('n').to_owned()))
            }
            ExpressionKind::StringLiteral(value) => Ok(MacroValue::String(value.value.clone())),
            ExpressionKind::BooleanLiteral(value) => Ok(MacroValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(MacroValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(MacroValue::Undefined),
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            match self.evaluate_expression(&spread.argument)? {
                                MacroValue::Array(inner) => values.extend(inner),
                                other => {
                                    return Err(MacroError::new(
                                        spread.span,
                                        "macro-execution",
                                        format!(
                                            "cannot spread {} in a macro array",
                                            other.type_description()
                                        ),
                                    ));
                                }
                            }
                        }
                        ArrayElement::Hole => values.push(MacroValue::Undefined),
                    }
                }
                Ok(MacroValue::Array(values))
            }
            ExpressionKind::Parenthesized(inner) => self.evaluate_expression(inner),
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_expression(operand)?;
                match (operator, value) {
                    (UnaryOperator::Not, value) => Ok(MacroValue::Boolean(!truthy(&value))),
                    (UnaryOperator::Negate, MacroValue::Number(value)) => {
                        Ok(MacroValue::Number(-value))
                    }
                    (UnaryOperator::Positive, MacroValue::Number(value)) => {
                        Ok(MacroValue::Number(value))
                    }
                    (UnaryOperator::BitwiseNot, MacroValue::Number(value)) => {
                        Ok(MacroValue::Number(!(value as i64) as f64))
                    }
                    (operator, value) => Err(MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!(
                            "operator {operator:?} cannot be applied to {} in a macro",
                            value.type_description()
                        ),
                    )),
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                if *operator == BinaryOperator::LogicalAnd {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                if *operator == BinaryOperator::LogicalOr {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        Ok(left_value)
                    } else {
                        self.evaluate_expression(right)
                    };
                }
                if *operator == BinaryOperator::NullishCoalescing {
                    let left_value = self.evaluate_expression(left)?;
                    return if matches!(left_value, MacroValue::Null | MacroValue::Undefined) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                let left_value = self.evaluate_expression(left)?;
                let right_value = self.evaluate_expression(right)?;
                evaluate_binary(expression.span, *operator, left_value, right_value)
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                if truthy(&self.evaluate_expression(condition)?) {
                    self.evaluate_expression(when_true)
                } else {
                    self.evaluate_expression(when_false)
                }
            }
            ExpressionKind::Call {
                callee, arguments, ..
            } => {
                let mut values = Vec::new();
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        CallArgument::Spread(spread) => {
                            match self.evaluate_expression(&spread.argument)? {
                                MacroValue::Array(inner) => values.extend(inner),
                                other => {
                                    return Err(MacroError::new(
                                        spread.span,
                                        "macro-execution",
                                        format!(
                                            "cannot spread {} as macro call arguments",
                                            other.type_description()
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
                self.evaluate_call(expression.span, callee, values)
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if *optional {
                    return Err(MacroError::new(
                        expression.span,
                        "macro-unsupported",
                        "optional chaining is not supported in macro execution",
                    ));
                }
                let object_value = self.evaluate_expression(object)?;
                self.read_member(property.span, object_value, &property.name)
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    return Err(MacroError::new(
                        expression.span,
                        "macro-unsupported",
                        "optional indexing is not supported in macro execution",
                    ));
                }
                let object_value = self.evaluate_expression(object)?;
                let index_value = self.evaluate_expression(index)?;
                self.read_index(expression.span, object_value, index_value)
            }
            ExpressionKind::Assignment {
                target,
                operator: AssignmentOperator::Assign,
                value,
            } => {
                let value = self.evaluate_expression(value)?;
                let ExpressionKind::Identifier(identifier) = &target.kind else {
                    return Err(MacroError::new(
                        target.span,
                        "macro-unsupported",
                        "macros can only assign to local identifier bindings",
                    ));
                };
                self.assign(&identifier.name, value.clone())?;
                Ok(value)
            }
            ExpressionKind::As { expression, .. } => self.evaluate_expression(expression),
            ExpressionKind::Template(template) => {
                let mut value = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    value.push_str(&quasi.raw);
                    if let Some(expression) = template.expressions.get(index) {
                        value.push_str(&macro_value_to_string(
                            &self.evaluate_expression(expression)?,
                            expression.span,
                        )?);
                    }
                }
                Ok(MacroValue::String(value))
            }
            ExpressionKind::Match(match_expression) => {
                self.evaluate_match(expression.span, match_expression)
            }
            ExpressionKind::Quote(quote) => self.evaluate_quote(quote),
            _ => Err(MacroError::new(
                expression.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    expression_kind_name(&expression.kind)
                ),
            )),
        }
    }

    fn evaluate_call(
        &mut self,
        span: Span,
        callee: &Expression,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if let ExpressionKind::Identifier(identifier) = &callee.kind {
            if let Some(builtin) = resolve_builtin(self.world, self.module, &identifier.name) {
                return self.call_builtin(span, builtin, arguments);
            }
            if let Some((function_module, function)) =
                resolve_function(self.world, self.module, &identifier.name)
            {
                return self.call_user_function(span, function_module, function, arguments);
            }
        }

        if let ExpressionKind::Member {
            object,
            property,
            optional: false,
        } = &callee.kind
        {
            if let ExpressionKind::Identifier(namespace) = &object.kind {
                if let Some(binding) = self.world.modules[self.module].imports.get(&namespace.name)
                {
                    match binding {
                        ImportBinding::Namespace(None) => {
                            if let Some(builtin) = BuiltinFunction::from_name(&property.name) {
                                return self.call_builtin(span, builtin, arguments);
                            }
                        }
                        ImportBinding::Namespace(Some(target)) => {
                            if let Some(binding) =
                                self.world.modules[*target].exports.get(&property.name)
                            {
                                match binding {
                                    ImportBinding::Macro(_) => {
                                        return Err(MacroError::new(
                                            span,
                                            "macro-unsupported",
                                            "macros are invoked with `@Name`, not as ordinary functions",
                                        ));
                                    }
                                    ImportBinding::Function(reference) => {
                                        if let Some(function) = self.world.modules[reference.module]
                                            .functions
                                            .get(reference.name)
                                        {
                                            return self.call_user_function(
                                                span,
                                                reference.module,
                                                function,
                                                arguments,
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            let object_value = self.evaluate_expression(object)?;
            if matches!(object_value, MacroValue::Context) {
                return self.call_context_method(span, &property.name, arguments);
            }
        }

        Err(MacroError::new(
            span,
            "macro-execution",
            "macro V1 can only call std/ast factories, useMacroContext(), user functions, and MacroContext methods",
        ))
    }

    fn call_builtin(
        &mut self,
        span: Span,
        builtin: BuiltinFunction,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match builtin {
            BuiltinFunction::CreateIdentifier => {
                let Some(value) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`createIdentifier` requires a name argument",
                    ));
                };
                Ok(MacroValue::Node(MacroNode::Identifier(
                    identifier_from_value(value, span)?,
                )))
            }
            BuiltinFunction::CreateClassDeclaration => create_class_declaration(&arguments, span),
            BuiltinFunction::CreateFunctionDeclaration => {
                create_function_declaration(&arguments, span)
            }
            BuiltinFunction::UseMacroContext => {
                if arguments.is_empty() {
                    Ok(MacroValue::Context)
                } else {
                    Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`useMacroContext` does not accept arguments",
                    ))
                }
            }
            BuiltinFunction::StringConstructor => Ok(MacroValue::String(
                arguments
                    .first()
                    .map(|value| macro_value_to_string(value, span))
                    .transpose()?
                    .unwrap_or_default(),
            )),
            BuiltinFunction::NumberConstructor => {
                let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let number = match value {
                    MacroValue::Number(value) => value,
                    MacroValue::String(value) => value.parse::<f64>().map_err(|_| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("`Number({value:?})` is not a finite macro number"),
                        )
                    })?,
                    MacroValue::Boolean(value) => {
                        if value {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "`Number` cannot convert this macro value",
                        ));
                    }
                };
                Ok(MacroValue::Number(number))
            }
            BuiltinFunction::BooleanConstructor => {
                Ok(MacroValue::Boolean(arguments.first().is_some_and(truthy)))
            }
            BuiltinFunction::BigIntConstructor => {
                let Some(value) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`BigInt` requires an argument",
                    ));
                };
                match value {
                    MacroValue::BigInt(value) => Ok(MacroValue::BigInt(value.clone())),
                    MacroValue::Number(value) if value.fract() == 0.0 => {
                        Ok(MacroValue::BigInt(format!("{value:.0}")))
                    }
                    MacroValue::String(value) => {
                        if value.parse::<i128>().is_ok() {
                            Ok(MacroValue::BigInt(value.clone()))
                        } else {
                            Err(MacroError::new(
                                span,
                                "macro-execution",
                                format!("`BigInt({value:?})` is not an integer"),
                            ))
                        }
                    }
                    _ => Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`BigInt` cannot convert this macro value",
                    )),
                }
            }
        }
    }

    fn call_context_method(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "report" => {
                let Some(diagnostic) = arguments.first() else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`MacroContext.report` requires a diagnostic message",
                    ));
                };
                let message = match diagnostic {
                    MacroValue::String(message) => message.clone(),
                    MacroValue::Node(MacroNode::Expression(expression)) => {
                        format!("reported macro diagnostic at {:?}", expression.span)
                    }
                    other => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            format!(
                                "`MacroContext.report` expects a String in macro V1, got {}",
                                other.type_description()
                            ),
                        ));
                    }
                };
                self.state.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "macro-reported",
                    message,
                ));
                Ok(MacroValue::Void)
            }
            "getTypeChecker" => Ok(MacroValue::Opaque("TypeChecker".to_owned())),
            "getSourceFile" => Ok(MacroValue::Opaque("SourceFile".to_owned())),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown MacroContext method `{name}`"),
            )),
        }
    }

    fn call_user_function(
        &mut self,
        _span: Span,
        function_module: usize,
        function: &FunctionDeclaration,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if function.is_async || function.is_generator {
            return Err(MacroError::new(
                function.span,
                "macro-unsupported",
                "async and generator functions cannot run in the synchronous macro interpreter",
            ));
        }
        if self.call_depth >= MAX_MACRO_CALL_DEPTH {
            return Err(MacroError::new(
                function.span,
                "macro-recursion-limit",
                format!("macro function calls exceeded the depth limit of {MAX_MACRO_CALL_DEPTH}"),
            ));
        }
        let previous_module = self.module;
        self.module = function_module;
        self.call_depth += 1;
        self.push_scope();
        let result = (|| {
            self.bind_parameters(&function.parameters, arguments, function.span)?;
            match self.execute_block(&function.body)? {
                Flow::Return(value) => Ok(value),
                Flow::Break | Flow::Continue => Err(MacroError::new(
                    function.span,
                    "macro-execution",
                    "macro helper functions cannot break or continue outside a loop",
                )),
                Flow::None => Ok(MacroValue::Undefined),
            }
        })();
        self.pop_scope();
        self.call_depth -= 1;
        self.module = previous_module;
        result
    }

    fn read_member(&self, span: Span, object: MacroValue, name: &str) -> MacroResult<MacroValue> {
        match object {
            MacroValue::Array(values) if name == "length" => {
                Ok(MacroValue::Number(values.len() as f64))
            }
            MacroValue::String(value) if name == "length" => {
                Ok(MacroValue::Number(value.chars().count() as f64))
            }
            MacroValue::Node(MacroNode::Identifier(identifier)) if name == "name" => {
                Ok(MacroValue::String(identifier.name))
            }
            MacroValue::Node(MacroNode::Statement(statement)) => {
                read_statement_member(span, &statement, name)
            }
            MacroValue::Node(MacroNode::ClassMember(member)) => {
                read_class_member(span, &member, name)
            }
            MacroValue::Node(MacroNode::Type(type_node)) => {
                read_type_member(span, &type_node, name)
            }
            MacroValue::Node(MacroNode::Parameter(parameter)) if name == "type" => Ok(parameter
                .type_node
                .clone()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .unwrap_or(MacroValue::Undefined)),
            MacroValue::Opaque(name) => Ok(MacroValue::Opaque(name)),
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not expose macro field `{name}`",
                    other.type_description()
                ),
            )),
        }
    }

    fn read_index(
        &self,
        span: Span,
        object: MacroValue,
        index: MacroValue,
    ) -> MacroResult<MacroValue> {
        match (object, index) {
            (MacroValue::Array(values), MacroValue::Number(index))
                if index >= 0.0 && index.fract() == 0.0 =>
            {
                Ok(values
                    .get(index as usize)
                    .cloned()
                    .unwrap_or(MacroValue::Undefined))
            }
            (MacroValue::String(value), MacroValue::Number(index))
                if index >= 0.0 && index.fract() == 0.0 =>
            {
                Ok(value
                    .chars()
                    .nth(index as usize)
                    .map(|character| MacroValue::String(character.to_string()))
                    .unwrap_or(MacroValue::Undefined))
            }
            (other, _) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("{} cannot be indexed in a macro", other.type_description()),
            )),
        }
    }

    fn evaluate_match(
        &mut self,
        span: Span,
        match_expression: &MatchExpression,
    ) -> MacroResult<MacroValue> {
        let subject = self.evaluate_expression(&match_expression.subject)?;
        for arm in &match_expression.arms {
            if !self.pattern_matches(&arm.pattern, &subject)? {
                continue;
            }
            if let Some(guard) = &arm.guard {
                if !truthy(&self.evaluate_expression(guard)?) {
                    continue;
                }
            }
            return match &arm.body {
                MatchArmBody::Expression(expression) => self.evaluate_expression(expression),
                MatchArmBody::Block(block) => {
                    let previous_len = block.statements.len();
                    if previous_len == 0 {
                        return Ok(MacroValue::Undefined);
                    }
                    self.push_scope();
                    let result = (|| {
                        for statement in &block.statements[..previous_len - 1] {
                            let flow = self.execute_statement(statement)?;
                            if let Flow::Return(value) = flow {
                                return Ok(value);
                            }
                        }
                        match &block.statements[previous_len - 1].kind {
                            StatementKind::Expression(expression) => {
                                self.evaluate_expression(&expression.expression)
                            }
                            _ => Ok(MacroValue::Undefined),
                        }
                    })();
                    self.pop_scope();
                    result
                }
            };
        }
        Err(MacroError::new(
            span,
            "macro-execution",
            "match expression had no matching arm during macro execution",
        ))
    }

    fn pattern_matches(&mut self, pattern: &Pattern, value: &MacroValue) -> MacroResult<bool> {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(identifier) => {
                self.bind(identifier.name.clone(), value.clone());
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(pattern_literal_matches(literal, value)),
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    if self.pattern_matches(pattern, value)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Type { binding, .. } => {
                if let Some(binding) = binding {
                    self.bind(binding.name.clone(), value.clone());
                }
                Ok(true)
            }
            PatternKind::SpecialConstant(identifier) => special_constant_matches(identifier, value),
            _ => Ok(false),
        }
    }

    fn evaluate_quote(&mut self, quote: &QuoteExpression) -> MacroResult<MacroValue> {
        let Some(node) = &quote.body.node else {
            return Err(MacroError::new(
                quote.span,
                "macro-quote",
                "quote expression does not contain parsed AST syntax",
            ));
        };
        let mut interpolations = Vec::new();
        for item in &quote.body.items {
            let QuoteItem::Interpolation(interpolation) = item else {
                continue;
            };
            let value = self.evaluate_expression(&interpolation.expression)?;
            interpolations.push(QuoteInterpolation {
                span: interpolation.span,
                is_spread: interpolation.is_spread,
                value: Some(value),
            });
        }
        substitute_quote_node((**node).clone(), &mut interpolations).map(MacroValue::Node)
    }
}

fn binding_name(pattern: &BindingPattern) -> Option<String> {
    pattern
        .as_identifier()
        .map(|identifier| identifier.name.clone())
}

fn truthy(value: &MacroValue) -> bool {
    match value {
        MacroValue::Undefined | MacroValue::Void | MacroValue::Null => false,
        MacroValue::Boolean(value) => *value,
        MacroValue::Number(value) => *value != 0.0 && !value.is_nan(),
        MacroValue::String(value) => !value.is_empty(),
        MacroValue::BigInt(value) => value != "0",
        MacroValue::Array(_)
        | MacroValue::Node(_)
        | MacroValue::Context
        | MacroValue::Opaque(_) => true,
    }
}

fn macro_number(value: &MacroValue) -> Option<f64> {
    match value {
        MacroValue::Number(value) => Some(*value),
        MacroValue::Boolean(value) => Some(if *value { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn evaluate_binary(
    span: Span,
    operator: BinaryOperator,
    left: MacroValue,
    right: MacroValue,
) -> MacroResult<MacroValue> {
    match operator {
        BinaryOperator::Add => match (left, right) {
            (MacroValue::Number(left), MacroValue::Number(right)) => {
                Ok(MacroValue::Number(left + right))
            }
            (MacroValue::String(left), MacroValue::String(right)) => {
                Ok(MacroValue::String(format!("{left}{right}")))
            }
            (left, right) => Err(binary_type_error(span, "+", &left, &right)),
        },
        BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide
        | BinaryOperator::Remainder
        | BinaryOperator::Exponent
        | BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => {
            let Some(left_number) = macro_number(&left) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let Some(right_number) = macro_number(&right) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let result = match operator {
                BinaryOperator::Subtract => left_number - right_number,
                BinaryOperator::Multiply => left_number * right_number,
                BinaryOperator::Divide => left_number / right_number,
                BinaryOperator::Remainder => left_number % right_number,
                BinaryOperator::Exponent => left_number.powf(right_number),
                BinaryOperator::ShiftLeft => ((left_number as i64) << (right_number as u32)) as f64,
                BinaryOperator::ShiftRight => {
                    ((left_number as i64) >> (right_number as u32)) as f64
                }
                BinaryOperator::UnsignedShiftRight => {
                    ((left_number as u64) >> (right_number as u32)) as f64
                }
                BinaryOperator::BitwiseAnd => ((left_number as i64) & (right_number as i64)) as f64,
                BinaryOperator::BitwiseOr => ((left_number as i64) | (right_number as i64)) as f64,
                BinaryOperator::BitwiseXor => ((left_number as i64) ^ (right_number as i64)) as f64,
                _ => unreachable!(),
            };
            if !result.is_finite() {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "macro numeric operation did not produce a finite Number",
                ));
            }
            Ok(MacroValue::Number(result))
        }
        BinaryOperator::Equal | BinaryOperator::StrictEqual => {
            Ok(MacroValue::Boolean(macro_values_equal(&left, &right)))
        }
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => {
            Ok(MacroValue::Boolean(!macro_values_equal(&left, &right)))
        }
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            let ordering = match (&left, &right) {
                (MacroValue::Number(left), MacroValue::Number(right)) => left.partial_cmp(right),
                (MacroValue::String(left), MacroValue::String(right)) => Some(left.cmp(right)),
                _ => {
                    return Err(binary_type_error(span, "comparison", &left, &right));
                }
            };
            let Some(ordering) = ordering else {
                return Ok(MacroValue::Boolean(false));
            };
            Ok(MacroValue::Boolean(match operator {
                BinaryOperator::Less => ordering.is_lt(),
                BinaryOperator::LessEqual => ordering.is_le(),
                BinaryOperator::Greater => ordering.is_gt(),
                BinaryOperator::GreaterEqual => ordering.is_ge(),
                _ => unreachable!(),
            }))
        }
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => unreachable!(),
    }
}

fn binary_type_error(
    span: Span,
    operator: &str,
    left: &MacroValue,
    right: &MacroValue,
) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!(
            "macro operator {operator} cannot combine {} and {}",
            left.type_description(),
            right.type_description()
        ),
    )
}

fn macro_values_equal(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::Undefined, MacroValue::Undefined)
        | (MacroValue::Void, MacroValue::Void)
        | (MacroValue::Null, MacroValue::Null) => true,
        (MacroValue::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (MacroValue::Number(left), MacroValue::Number(right)) => left == right,
        (MacroValue::String(left), MacroValue::String(right)) => left == right,
        (MacroValue::BigInt(left), MacroValue::BigInt(right)) => left == right,
        (MacroValue::Node(left), MacroValue::Node(right)) => {
            left.kind_name() == right.kind_name() && macro_nodes_equal(left, right)
        }
        _ => false,
    }
}

fn macro_nodes_equal(left: &MacroNode, right: &MacroNode) -> bool {
    match (left, right) {
        (MacroNode::Identifier(left), MacroNode::Identifier(right)) => left == right,
        (MacroNode::Type(left), MacroNode::Type(right)) => left == right,
        (MacroNode::Statement(left), MacroNode::Statement(right)) => left == right,
        (MacroNode::Expression(left), MacroNode::Expression(right)) => left == right,
        _ => false,
    }
}

fn macro_value_to_string(value: &MacroValue, span: Span) -> MacroResult<String> {
    match value {
        MacroValue::String(value) => Ok(value.clone()),
        MacroValue::Number(value) => Ok(format_number(*value)),
        MacroValue::BigInt(value) => Ok(value.clone()),
        MacroValue::Boolean(value) => Ok(value.to_string()),
        MacroValue::Null => Ok("null".to_owned()),
        MacroValue::Undefined | MacroValue::Void => Ok("undefined".to_owned()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} cannot be converted to a String in a macro",
                other.type_description()
            ),
        )),
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

fn identifier_from_value(value: &MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::String(name) => Ok(Identifier {
            span,
            name: name.clone(),
        }),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier.clone()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "an Identifier factory expects a String or Identifier, got {}",
                other.type_description()
            ),
        )),
    }
}

fn create_class_declaration(arguments: &[MacroValue], span: Span) -> MacroResult<MacroValue> {
    if arguments.len() == 1 {
        if let MacroValue::Node(MacroNode::Statement(statement)) = &arguments[0] {
            if matches!(statement.kind, StatementKind::Class(_)) {
                return Ok(arguments[0].clone());
            }
        }
    }
    let Some(first) = arguments.first() else {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "`createClassDeclaration` requires a class name or an existing class declaration",
        ));
    };
    let name = identifier_from_value(first, span)?;
    let members = match arguments.get(1) {
        Some(MacroValue::Array(values)) => values
            .iter()
            .map(|value| match value {
                MacroValue::Node(MacroNode::ClassMember(member)) => Ok(member.clone()),
                other => Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "class member arrays cannot contain {}",
                        other.type_description()
                    ),
                )),
            })
            .collect::<MacroResult<Vec<_>>>()?,
        Some(MacroValue::Undefined) | None => Vec::new(),
        Some(other) => {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "the second `createClassDeclaration` argument must be an array, got {}",
                    other.type_description()
                ),
            ));
        }
    };
    let class_span = Span::new(name.span.start, name.span.end);
    Ok(MacroValue::Node(MacroNode::Statement(Box::new(
        Statement {
            span: class_span,
            kind: StatementKind::Class(ClassDeclaration {
                span: class_span,
                annotations: Vec::new(),
                name,
                is_abstract: false,
                type_parameters: Vec::new(),
                extends: None,
                implements: Vec::new(),
                members,
            }),
        },
    ))))
}

fn create_function_declaration(arguments: &[MacroValue], span: Span) -> MacroResult<MacroValue> {
    if arguments.len() == 1 {
        if let MacroValue::Node(MacroNode::Statement(statement)) = &arguments[0] {
            if matches!(statement.kind, StatementKind::Function(_)) {
                return Ok(arguments[0].clone());
            }
        }
    }
    let Some(first) = arguments.first() else {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "`createFunctionDeclaration` requires a function name or an existing function declaration",
        ));
    };
    let name = identifier_from_value(first, span)?;
    let mut parameters = Vec::new();
    let mut return_type = None;
    let mut body = BlockStatement {
        span: Span::empty(name.span.end),
        statements: Vec::new(),
    };
    for argument in arguments.iter().skip(1) {
        match argument {
            MacroValue::Array(values)
                if values
                    .iter()
                    .all(|value| matches!(value, MacroValue::Node(MacroNode::Parameter(_)))) =>
            {
                parameters = values
                    .iter()
                    .filter_map(|value| match value {
                        MacroValue::Node(MacroNode::Parameter(parameter)) => {
                            Some(parameter.clone())
                        }
                        _ => None,
                    })
                    .collect();
            }
            MacroValue::Node(MacroNode::Type(type_node)) => {
                return_type = Some((**type_node).clone());
            }
            MacroValue::Node(MacroNode::Statement(statement)) => {
                if let StatementKind::Block(block) = &statement.kind {
                    body = block.clone();
                } else {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "a function body factory argument must be a BlockStatement",
                    ));
                }
            }
            MacroValue::Undefined => {}
            other => {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "unsupported `createFunctionDeclaration` argument {}",
                        other.type_description()
                    ),
                ));
            }
        }
    }
    let function_span = Span::new(name.span.start, body.span.end.max(name.span.end));
    Ok(MacroValue::Node(MacroNode::Statement(Box::new(
        Statement {
            span: function_span,
            kind: StatementKind::Function(FunctionDeclaration {
                span: function_span,
                annotations: Vec::new(),
                name,
                type_parameters: Vec::new(),
                parameters,
                return_type,
                body,
                is_async: false,
                is_generator: false,
            }),
        },
    ))))
}

fn read_statement_member(span: Span, statement: &Statement, name: &str) -> MacroResult<MacroValue> {
    match (&statement.kind, name) {
        (StatementKind::Class(class), "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(class.name.clone())))
        }
        (StatementKind::Class(class), "members") => Ok(MacroValue::Array(
            class
                .members
                .iter()
                .cloned()
                .map(|member| MacroValue::Node(MacroNode::ClassMember(member)))
                .collect(),
        )),
        (StatementKind::Class(class), "typeParameters") => {
            Ok(type_parameters_value(&class.type_parameters))
        }
        (StatementKind::Function(function), "name") => Ok(MacroValue::Node(MacroNode::Identifier(
            function.name.clone(),
        ))),
        (StatementKind::Function(function), "parameters") => Ok(MacroValue::Array(
            function
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        (StatementKind::Function(function), "returnType") => Ok(function
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        (StatementKind::Function(function), "body") => Ok(block_as_statement(&function.body)),
        (StatementKind::Interface(interface), "name") => Ok(MacroValue::Node(
            MacroNode::Identifier(interface.name.clone()),
        )),
        (StatementKind::Interface(interface), "extends") => Ok(MacroValue::Array(
            interface
                .extends
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        (StatementKind::Import(import), "source") => {
            Ok(MacroValue::String(import.source.value.clone()))
        }
        (StatementKind::Block(block), "statements") => Ok(MacroValue::Array(
            block
                .statements
                .iter()
                .cloned()
                .map(|statement| MacroValue::Node(MacroNode::Statement(Box::new(statement))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                statement_kind_name(&statement.kind)
            ),
        )),
    }
}

fn read_class_member(span: Span, member: &ClassMember, name: &str) -> MacroResult<MacroValue> {
    match &member.kind {
        ClassMemberKind::Field(field) if name == "name" => Ok(member_name_value(&field.name)),
        ClassMemberKind::Field(field) if name == "type" => Ok(field
            .type_node
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "name" => Ok(member_name_value(&method.name)),
        ClassMemberKind::Method(method) if name == "parameters" => Ok(MacroValue::Array(
            method
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        ClassMemberKind::Method(method) if name == "returnType" => Ok(method
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "body" => Ok(block_as_statement(&method.body)),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                class_member_kind_name(&member.kind)
            ),
        )),
    }
}

fn read_type_member(span: Span, type_node: &TypeNode, name: &str) -> MacroResult<MacroValue> {
    match (&type_node.kind, name) {
        (TypeNodeKind::Named { name, .. }, "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(name.clone())))
        }
        (TypeNodeKind::Named { arguments, .. }, "arguments") => Ok(MacroValue::Array(
            arguments
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                type_kind_name(&type_node.kind)
            ),
        )),
    }
}

fn member_name_value(name: &MemberName) -> MacroValue {
    match name {
        MemberName::Identifier(identifier) => {
            MacroValue::Node(MacroNode::Identifier(identifier.clone()))
        }
        MemberName::String(string) => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: string.span,
                kind: ExpressionKind::StringLiteral(string.clone()),
            })))
        }
        MemberName::Number { span, text } => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: *span,
                kind: ExpressionKind::NumberLiteral(text.clone()),
            })))
        }
        MemberName::Computed(expression) => {
            MacroValue::Node(MacroNode::Expression(expression.clone()))
        }
    }
}

fn type_parameters_value(parameters: &[TypeParameter]) -> MacroValue {
    MacroValue::Array(
        parameters
            .iter()
            .filter_map(|parameter| {
                parameter
                    .default
                    .as_ref()
                    .map(|default| MacroValue::Node(MacroNode::Type(Box::new(default.clone()))))
            })
            .collect(),
    )
}

fn block_as_statement(block: &BlockStatement) -> MacroValue {
    MacroValue::Node(MacroNode::Statement(Box::new(Statement {
        span: block.span,
        kind: StatementKind::Block(block.clone()),
    })))
}

fn pattern_literal_matches(literal: &PatternLiteral, value: &MacroValue) -> bool {
    match (literal, value) {
        (PatternLiteral::Number(left), MacroValue::Number(right)) => {
            left.parse::<f64>().is_ok_and(|left| left == *right)
        }
        (PatternLiteral::BigInt(left), MacroValue::BigInt(right)) => left == right,
        (PatternLiteral::String(left), MacroValue::String(right)) => left.value == *right,
        (PatternLiteral::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (PatternLiteral::Null, MacroValue::Null) => true,
        (PatternLiteral::Undefined, MacroValue::Undefined) => true,
        _ => false,
    }
}

fn special_constant_matches(identifier: &Identifier, value: &MacroValue) -> MacroResult<bool> {
    Ok(match identifier.name.as_str() {
        "undefined" => matches!(value, MacroValue::Undefined),
        "null" => matches!(value, MacroValue::Null),
        "true" => matches!(value, MacroValue::Boolean(true)),
        "false" => matches!(value, MacroValue::Boolean(false)),
        _ => {
            return Err(MacroError::new(
                identifier.span,
                "macro-unsupported",
                format!(
                    "macro match does not support special constant `{}`",
                    identifier.name
                ),
            ));
        }
    })
}

#[derive(Debug, Clone)]
struct QuoteInterpolation {
    span: Span,
    is_spread: bool,
    value: Option<MacroValue>,
}

fn take_single_interpolation(
    interpolations: &mut [QuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if interpolation.is_spread {
        return Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            "a spread quote interpolation is only valid in a node list position",
        ));
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

fn take_spread_interpolation(
    interpolations: &mut [QuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if !interpolation.is_spread {
        return Ok(None);
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

fn ensure_interpolations_consumed(interpolations: &[QuoteInterpolation]) -> MacroResult<()> {
    if let Some(interpolation) = interpolations
        .iter()
        .find(|interpolation| interpolation.value.is_some())
    {
        return Err(MacroError::new(
            interpolation.span,
            "macro-quote-interpolation",
            "a quote interpolation was not inserted in a valid AST position",
        ));
    }
    Ok(())
}

fn substitute_quote_node(
    node: QuoteNode,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MacroNode> {
    let result = match node {
        QuoteNode::Type(type_node) => {
            MacroNode::Type(Box::new(substitute_type_node(type_node, interpolations)?))
        }
        QuoteNode::Statement(statement) => {
            MacroNode::Statement(Box::new(substitute_statement(*statement, interpolations)?))
        }
        QuoteNode::Expression(expression) => MacroNode::Expression(Box::new(
            substitute_expression(*expression, interpolations)?,
        )),
        QuoteNode::Pattern(pattern) => {
            MacroNode::Pattern(substitute_pattern(pattern, interpolations)?)
        }
        QuoteNode::Identifier(identifier) => {
            MacroNode::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        QuoteNode::Annotation(annotation) => {
            MacroNode::Annotation(substitute_annotation(annotation, interpolations)?)
        }
    };
    ensure_interpolations_consumed(interpolations)?;
    Ok(result)
}

fn substitute_statement_list(
    statements: Vec<Statement>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Statement>> {
    let mut result = Vec::with_capacity(statements.len());
    for statement in statements {
        if let Some(value) = take_spread_interpolation(interpolations, statement.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    statement.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of AST nodes",
                ));
            };
            for value in values {
                result.push(value_to_statement(value, statement.span)?);
            }
        } else {
            result.push(substitute_statement(statement, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_class_member_list(
    members: Vec<ClassMember>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<ClassMember>> {
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        if let Some(value) = take_spread_interpolation(interpolations, member.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    member.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of class members",
                ));
            };
            for value in values {
                result.push(value_to_class_member(value, member.span)?);
            }
        } else {
            result.push(substitute_class_member(member, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_parameter_list(
    parameters: Vec<Parameter>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Parameter>> {
    let mut result = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        if let Some(value) = take_spread_interpolation(interpolations, parameter.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    parameter.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of parameters",
                ));
            };
            for value in values {
                result.push(value_to_parameter(value, parameter.span)?);
            }
        } else {
            result.push(substitute_parameter(parameter, interpolations)?);
        }
    }
    Ok(result)
}

fn substitute_type_list(
    types: Vec<TypeNode>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<TypeNode>> {
    let mut result = Vec::with_capacity(types.len());
    for type_node in types {
        if let Some(value) = take_spread_interpolation(interpolations, type_node.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    type_node.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of type nodes",
                ));
            };
            for value in values {
                result.push(value_to_type_node(value, type_node.span)?);
            }
        } else {
            result.push(substitute_type_node(type_node, interpolations)?);
        }
    }
    Ok(result)
}

fn value_to_statement(value: MacroValue, span: Span) -> MacroResult<Statement> {
    match value {
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(*statement),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a statement list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_class_member(value: MacroValue, span: Span) -> MacroResult<ClassMember> {
    match value {
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(member),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a class-member list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_parameter(value: MacroValue, span: Span) -> MacroResult<Parameter> {
    match value {
        MacroValue::Node(MacroNode::Parameter(parameter)) => Ok(parameter),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a parameter list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_expression(value: MacroValue, span: Span) -> MacroResult<Expression> {
    match value {
        MacroValue::Node(MacroNode::Expression(expression)) => Ok(*expression),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(Expression {
            span: identifier.span,
            kind: ExpressionKind::Identifier(identifier),
        }),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an expression interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_identifier(value: MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an identifier interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_type_node(value: MacroValue, span: Span) -> MacroResult<TypeNode> {
    match value {
        MacroValue::Node(MacroNode::Type(type_node)) => Ok(*type_node),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a type interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_pattern(value: MacroValue, span: Span) -> MacroResult<Pattern> {
    match value {
        MacroValue::Node(MacroNode::Pattern(pattern)) => Ok(pattern),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a pattern interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn value_to_annotation(value: MacroValue, span: Span) -> MacroResult<Annotation> {
    match value {
        MacroValue::Node(MacroNode::Annotation(annotation)) => Ok(annotation),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an annotation interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

fn substitute_statement(
    statement: Statement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Statement> {
    if let Some(value) = take_single_interpolation(interpolations, statement.span)? {
        return value_to_statement(value, statement.span);
    }
    let span = statement.span;
    let kind = match statement.kind {
        StatementKind::Import(mut import) => {
            import.annotations = substitute_annotations(import.annotations, interpolations)?;
            if let Some(identifier) = import.default_import.take() {
                import.default_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            if let Some(identifier) = import.namespace_import.take() {
                import.namespace_import = Some(substitute_identifier(identifier, interpolations)?);
            }
            for specifier in &mut import.named_imports {
                specifier.imported =
                    substitute_module_export_name(specifier.imported.clone(), interpolations)?;
                if let Some(local) = specifier.local.take() {
                    specifier.local = Some(substitute_identifier(local, interpolations)?);
                }
            }
            StatementKind::Import(import)
        }
        StatementKind::Export(export) => StatementKind::Export(ExportDeclaration {
            span: export.span,
            kind: match export.kind {
                ExportKind::Declaration(declaration) => ExportKind::Declaration(Box::new(
                    substitute_statement(*declaration, interpolations)?,
                )),
                ExportKind::DefaultDeclaration(declaration) => ExportKind::DefaultDeclaration(
                    Box::new(substitute_statement(*declaration, interpolations)?),
                ),
                ExportKind::DefaultExpression(expression) => ExportKind::DefaultExpression(
                    substitute_expression(expression, interpolations)?,
                ),
                ExportKind::Named {
                    is_type_only,
                    mut specifiers,
                    source,
                } => {
                    for specifier in &mut specifiers {
                        specifier.local =
                            substitute_module_export_name(specifier.local.clone(), interpolations)?;
                        if let Some(exported) = specifier.exported.take() {
                            specifier.exported =
                                Some(substitute_module_export_name(exported, interpolations)?);
                        }
                    }
                    ExportKind::Named {
                        is_type_only,
                        specifiers,
                        source,
                    }
                }
                ExportKind::All {
                    is_type_only,
                    namespace,
                    source,
                } => ExportKind::All {
                    is_type_only,
                    namespace: namespace
                        .map(|namespace| substitute_module_export_name(namespace, interpolations))
                        .transpose()?,
                    source,
                },
            },
        }),
        StatementKind::Function(mut function) => {
            function.annotations = substitute_annotations(function.annotations, interpolations)?;
            function.name = substitute_identifier(function.name, interpolations)?;
            function.type_parameters = function
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            function.parameters = substitute_parameter_list(function.parameters, interpolations)?;
            if let Some(return_type) = function.return_type.take() {
                function.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            function.body = substitute_block(function.body, interpolations)?;
            StatementKind::Function(function)
        }
        StatementKind::Class(mut class) => {
            class.annotations = substitute_annotations(class.annotations, interpolations)?;
            class.name = substitute_identifier(class.name, interpolations)?;
            class.type_parameters = class
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            class.extends = match class.extends {
                Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            class.implements = substitute_type_list(class.implements, interpolations)?;
            class.members = substitute_class_member_list(class.members, interpolations)?;
            StatementKind::Class(class)
        }
        StatementKind::Enum(mut enum_declaration) => {
            enum_declaration.annotations =
                substitute_annotations(enum_declaration.annotations, interpolations)?;
            enum_declaration.name = substitute_identifier(enum_declaration.name, interpolations)?;
            enum_declaration.type_parameters = enum_declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            for member in &mut enum_declaration.members {
                member.name = substitute_identifier(member.name.clone(), interpolations)?;
                member.type_arguments =
                    substitute_type_list(member.type_arguments.clone(), interpolations)?;
                if let Some(fields) = &mut member.fields {
                    for field in fields {
                        field.name = substitute_identifier(field.name.clone(), interpolations)?;
                        field.type_node =
                            substitute_type_node(field.type_node.clone(), interpolations)?;
                    }
                }
                if let Some(initializer) = member.initializer.take() {
                    member.initializer = Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Enum(enum_declaration)
        }
        StatementKind::Interface(mut interface) => {
            interface.annotations = substitute_annotations(interface.annotations, interpolations)?;
            interface.name = substitute_identifier(interface.name, interpolations)?;
            interface.type_parameters = interface
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            interface.extends = substitute_type_list(interface.extends, interpolations)?;
            for member in &mut interface.members {
                member.annotations =
                    substitute_annotations(member.annotations.clone(), interpolations)?;
                substitute_interface_member_kind(&mut member.kind, interpolations)?;
            }
            StatementKind::Interface(interface)
        }
        StatementKind::TypeAlias(mut alias) => {
            alias.annotations = substitute_annotations(alias.annotations, interpolations)?;
            alias.name = substitute_identifier(alias.name, interpolations)?;
            alias.type_parameters = alias
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            alias.type_node = substitute_type_node(alias.type_node, interpolations)?;
            StatementKind::TypeAlias(alias)
        }
        StatementKind::Namespace(mut namespace) => {
            namespace.annotations = substitute_annotations(namespace.annotations, interpolations)?;
            namespace.name = substitute_entity_name(namespace.name, interpolations)?;
            namespace.body = substitute_statement_list(namespace.body, interpolations)?;
            StatementKind::Namespace(namespace)
        }
        StatementKind::Annotation(mut annotation) => {
            annotation.annotations =
                substitute_annotations(annotation.annotations, interpolations)?;
            annotation.name = substitute_identifier(annotation.name, interpolations)?;
            if let Some(constructor) = &mut annotation.constructor {
                constructor.parameters =
                    substitute_parameter_list(constructor.parameters.clone(), interpolations)?;
                constructor.body = substitute_block(constructor.body.clone(), interpolations)?;
            }
            StatementKind::Annotation(annotation)
        }
        StatementKind::Macro(mut declaration) => {
            declaration.annotations =
                substitute_annotations(declaration.annotations, interpolations)?;
            declaration.name = substitute_identifier(declaration.name, interpolations)?;
            declaration.type_parameters = declaration
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            declaration.parameters =
                substitute_parameter_list(declaration.parameters, interpolations)?;
            if let Some(return_type) = declaration.return_type.take() {
                declaration.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            declaration.body = substitute_block(declaration.body, interpolations)?;
            StatementKind::Macro(declaration)
        }
        StatementKind::DeclareGlobal(mut global) => {
            global.body = substitute_statement_list(global.body, interpolations)?;
            StatementKind::DeclareGlobal(global)
        }
        StatementKind::Variable(mut variable) => {
            for declaration in &mut variable.declarations {
                declaration.pattern =
                    substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                if let Some(initializer) = declaration.initializer.take() {
                    declaration.initializer =
                        Some(substitute_expression(initializer, interpolations)?);
                }
            }
            StatementKind::Variable(variable)
        }
        StatementKind::Return(mut return_statement) => {
            if let Some(argument) = return_statement.argument.take() {
                return_statement.argument = Some(substitute_expression(argument, interpolations)?);
            }
            StatementKind::Return(return_statement)
        }
        StatementKind::If(mut if_statement) => {
            if_statement.condition = substitute_expression(if_statement.condition, interpolations)?;
            if_statement.then_branch = Box::new(substitute_statement(
                *if_statement.then_branch,
                interpolations,
            )?);
            if let Some(else_branch) = if_statement.else_branch.take() {
                if_statement.else_branch = Some(Box::new(substitute_statement(
                    *else_branch,
                    interpolations,
                )?));
            }
            StatementKind::If(if_statement)
        }
        StatementKind::While(mut while_statement) => {
            while_statement.condition =
                substitute_expression(while_statement.condition, interpolations)?;
            while_statement.body =
                Box::new(substitute_statement(*while_statement.body, interpolations)?);
            StatementKind::While(while_statement)
        }
        StatementKind::DoWhile(mut do_while) => {
            do_while.body = Box::new(substitute_statement(*do_while.body, interpolations)?);
            do_while.condition = substitute_expression(do_while.condition, interpolations)?;
            StatementKind::DoWhile(do_while)
        }
        StatementKind::For(mut for_statement) => {
            for_statement.initializer = match for_statement.initializer {
                Some(ForInitializer::Variable(mut variable)) => {
                    variable = substitute_variable_statement(variable, interpolations)?;
                    Some(ForInitializer::Variable(variable))
                }
                Some(ForInitializer::Expression(expression)) => Some(ForInitializer::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                None => None,
            };
            for_statement.condition = for_statement
                .condition
                .map(|condition| substitute_expression(condition, interpolations))
                .transpose()?;
            for_statement.update = for_statement
                .update
                .map(|update| substitute_expression(update, interpolations))
                .transpose()?;
            for_statement.body =
                Box::new(substitute_statement(*for_statement.body, interpolations)?);
            StatementKind::For(for_statement)
        }
        StatementKind::ForIn(mut for_in) => {
            for_in.binding = substitute_for_each_binding(for_in.binding, interpolations)?;
            for_in.expression = substitute_expression(for_in.expression, interpolations)?;
            for_in.body = Box::new(substitute_statement(*for_in.body, interpolations)?);
            StatementKind::ForIn(for_in)
        }
        StatementKind::ForOf(mut for_of) => {
            for_of.binding = substitute_for_each_binding(for_of.binding, interpolations)?;
            for_of.expression = substitute_expression(for_of.expression, interpolations)?;
            for_of.body = Box::new(substitute_statement(*for_of.body, interpolations)?);
            StatementKind::ForOf(for_of)
        }
        StatementKind::Break(branch) => StatementKind::Break(branch),
        StatementKind::Continue(continue_statement) => StatementKind::Continue(continue_statement),
        StatementKind::Try(mut try_statement) => {
            try_statement.body = substitute_block(try_statement.body, interpolations)?;
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    parameter.name = substitute_identifier(parameter.name.clone(), interpolations)?;
                    if let Some(type_node) = parameter.type_node.take() {
                        parameter.type_node =
                            Some(substitute_type_node(type_node, interpolations)?);
                    }
                    if let Some(pattern) = parameter.pattern.take() {
                        parameter.pattern = Some(substitute_pattern(pattern, interpolations)?);
                    }
                    if let Some(guard) = parameter.guard.take() {
                        parameter.guard = Some(substitute_expression(guard, interpolations)?);
                    }
                }
                clause.body = substitute_block(clause.body.clone(), interpolations)?;
            }
            if let Some(finally_body) = try_statement.finally_body.take() {
                try_statement.finally_body = Some(substitute_block(finally_body, interpolations)?);
            }
            StatementKind::Try(try_statement)
        }
        StatementKind::Using(mut using_statement) => {
            for declaration in &mut using_statement.declarations {
                declaration.name = substitute_identifier(declaration.name.clone(), interpolations)?;
                if let Some(type_node) = declaration.type_node.take() {
                    declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
                }
                declaration.initializer =
                    substitute_expression(declaration.initializer.clone(), interpolations)?;
            }
            StatementKind::Using(using_statement)
        }
        StatementKind::Block(block) => {
            StatementKind::Block(substitute_block(block, interpolations)?)
        }
        StatementKind::Expression(mut expression) => {
            expression.expression = substitute_expression(expression.expression, interpolations)?;
            StatementKind::Expression(expression)
        }
        StatementKind::Empty => StatementKind::Empty,
    };
    Ok(Statement { span, kind })
}

fn substitute_variable_statement(
    mut variable: VariableStatement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<VariableStatement> {
    for declaration in &mut variable.declarations {
        declaration.pattern =
            substitute_binding_pattern(declaration.pattern.clone(), interpolations)?;
        if let Some(type_node) = declaration.type_node.take() {
            declaration.type_node = Some(substitute_type_node(type_node, interpolations)?);
        }
        if let Some(initializer) = declaration.initializer.take() {
            declaration.initializer = Some(substitute_expression(initializer, interpolations)?);
        }
    }
    Ok(variable)
}

fn substitute_for_each_binding(
    binding: ForEachBinding,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ForEachBinding> {
    Ok(match binding {
        ForEachBinding::Variable(variable) => {
            ForEachBinding::Variable(substitute_variable_statement(variable, interpolations)?)
        }
        ForEachBinding::Expression(expression) => {
            ForEachBinding::Expression(substitute_expression(expression, interpolations)?)
        }
    })
}

fn substitute_binding_pattern(
    pattern: BindingPattern,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<BindingPattern> {
    Ok(match pattern {
        BindingPattern::Identifier(identifier) => {
            BindingPattern::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        BindingPattern::Array(array) => BindingPattern::Array(ArrayBindingPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|element| match element {
                    ArrayBindingElement::Binding {
                        span,
                        pattern,
                        default_value,
                    } => Ok(ArrayBindingElement::Binding {
                        span,
                        pattern: substitute_binding_pattern(pattern, interpolations)?,
                        default_value: default_value
                            .map(|value| substitute_expression(value, interpolations))
                            .transpose()?,
                    }),
                    ArrayBindingElement::Hole(span) => Ok(ArrayBindingElement::Hole(span)),
                    ArrayBindingElement::Rest(rest) => {
                        Ok(ArrayBindingElement::Rest(BindingRestElement {
                            span: rest.span,
                            pattern: Box::new(substitute_binding_pattern(
                                *rest.pattern,
                                interpolations,
                            )?),
                        }))
                    }
                })
                .collect::<MacroResult<Vec<_>>>()?,
        }),
    })
}

fn substitute_class_member(
    member: ClassMember,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ClassMember> {
    if let Some(value) = take_single_interpolation(interpolations, member.span)? {
        return value_to_class_member(value, member.span);
    }
    let span = member.span;
    let annotations = substitute_annotations(member.annotations, interpolations)?;
    let kind = match member.kind {
        ClassMemberKind::Field(mut field) => {
            field.name = substitute_member_name(field.name, interpolations)?;
            if let Some(type_node) = field.type_node.take() {
                field.type_node = Some(substitute_type_node(type_node, interpolations)?);
            }
            if let Some(initializer) = field.initializer.take() {
                field.initializer = Some(substitute_expression(initializer, interpolations)?);
            }
            ClassMemberKind::Field(field)
        }
        ClassMemberKind::Method(mut method) => {
            method.name = substitute_member_name(method.name, interpolations)?;
            method.type_parameters = method
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters = substitute_parameter_list(method.parameters, interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            method.body = substitute_block(method.body, interpolations)?;
            ClassMemberKind::Method(method)
        }
        ClassMemberKind::Getter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Getter(accessor)
        }
        ClassMemberKind::Setter(mut accessor) => {
            accessor.name = substitute_member_name(accessor.name, interpolations)?;
            accessor.parameters = substitute_parameter_list(accessor.parameters, interpolations)?;
            if let Some(return_type) = accessor.return_type.take() {
                accessor.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = accessor.body.take() {
                accessor.body = Some(substitute_block(body, interpolations)?);
            }
            ClassMemberKind::Setter(accessor)
        }
        ClassMemberKind::Constructor(mut constructor) => {
            constructor.type_parameters = constructor
                .type_parameters
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            constructor.parameters =
                substitute_parameter_list(constructor.parameters, interpolations)?;
            constructor.body = substitute_block(constructor.body, interpolations)?;
            ClassMemberKind::Constructor(constructor)
        }
        ClassMemberKind::IndexSignature(mut signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name, interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type, interpolations)?;
            signature.type_node = substitute_type_node(signature.type_node, interpolations)?;
            ClassMemberKind::IndexSignature(signature)
        }
        ClassMemberKind::StaticBlock(mut block) => {
            block.body = substitute_block(block.body, interpolations)?;
            ClassMemberKind::StaticBlock(block)
        }
    };
    Ok(ClassMember {
        span,
        annotations,
        kind,
    })
}

fn substitute_interface_member_kind(
    kind: &mut InterfaceMemberKind,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<()> {
    match kind {
        InterfaceMemberKind::Field(field) => {
            field.name = substitute_member_name(field.name.clone(), interpolations)?;
            field.type_node = substitute_type_node(field.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::Method(method)
        | InterfaceMemberKind::Getter(method)
        | InterfaceMemberKind::Setter(method) => {
            method.name = substitute_member_name(method.name.clone(), interpolations)?;
            method.type_parameters = method
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            method.parameters =
                substitute_parameter_list(method.parameters.clone(), interpolations)?;
            if let Some(return_type) = method.return_type.take() {
                method.return_type = Some(substitute_type_node(return_type, interpolations)?);
            }
            if let Some(body) = method.body.take() {
                method.body = Some(substitute_block(body, interpolations)?);
            }
        }
        InterfaceMemberKind::IndexSignature(signature) => {
            signature.parameter_name =
                substitute_identifier(signature.parameter_name.clone(), interpolations)?;
            signature.parameter_type =
                substitute_type_node(signature.parameter_type.clone(), interpolations)?;
            signature.type_node =
                substitute_type_node(signature.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::CallSignature(signature)
        | InterfaceMemberKind::ConstructSignature(signature) => {
            signature.type_parameters = signature
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            signature.parameters =
                substitute_parameter_list(signature.parameters.clone(), interpolations)?;
            signature.return_type =
                substitute_type_node(signature.return_type.clone(), interpolations)?;
        }
        InterfaceMemberKind::Return(return_declaration) => {
            return_declaration.type_node =
                substitute_type_node(return_declaration.type_node.clone(), interpolations)?;
        }
        InterfaceMemberKind::TypeAlias(alias) => {
            alias.name = substitute_identifier(alias.name.clone(), interpolations)?;
            alias.type_parameters = alias
                .type_parameters
                .clone()
                .into_iter()
                .map(|parameter| substitute_type_parameter(parameter, interpolations))
                .collect::<MacroResult<Vec<_>>>()?;
            alias.type_node = substitute_type_node(alias.type_node.clone(), interpolations)?;
        }
    }
    Ok(())
}

fn substitute_identifier(
    identifier: Identifier,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Identifier> {
    if let Some(value) = take_single_interpolation(interpolations, identifier.span)? {
        return value_to_identifier(value, identifier.span);
    }
    Ok(identifier)
}

fn substitute_entity_name(
    entity_name: EntityName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<EntityName> {
    Ok(EntityName {
        span: entity_name.span,
        segments: entity_name
            .segments
            .into_iter()
            .map(|segment| substitute_identifier(segment, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_annotations(
    annotations: Vec<Annotation>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<Annotation>> {
    annotations
        .into_iter()
        .map(|annotation| substitute_annotation(annotation, interpolations))
        .collect()
}

fn substitute_annotation(
    annotation: Annotation,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Annotation> {
    if let Some(value) = take_single_interpolation(interpolations, annotation.span)? {
        return value_to_annotation(value, annotation.span);
    }
    Ok(Annotation {
        span: annotation.span,
        name: substitute_entity_name(annotation.name, interpolations)?,
        arguments: annotation
            .arguments
            .into_iter()
            .map(|argument| match argument {
                AnnotationArgument::Expression(expression) => Ok(AnnotationArgument::Expression(
                    substitute_expression(expression, interpolations)?,
                )),
                AnnotationArgument::Type(type_node) => Ok(AnnotationArgument::Type(
                    substitute_type_node(type_node, interpolations)?,
                )),
                AnnotationArgument::Spread(spread) => {
                    Ok(AnnotationArgument::Spread(SpreadElement {
                        span: spread.span,
                        argument: Box::new(substitute_expression(
                            *spread.argument,
                            interpolations,
                        )?),
                    }))
                }
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_module_export_name(
    name: ModuleExportName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ModuleExportName> {
    Ok(match name {
        ModuleExportName::Identifier(identifier) => {
            ModuleExportName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ModuleExportName::String(string) => ModuleExportName::String(string),
    })
}

fn substitute_type_parameter(
    parameter: TypeParameter,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeParameter> {
    Ok(TypeParameter {
        span: parameter.span,
        name: substitute_identifier(parameter.name, interpolations)?,
        constraint: parameter
            .constraint
            .map(|constraint| substitute_type_node(constraint, interpolations))
            .transpose()?,
        default: parameter
            .default
            .map(|default| substitute_type_node(default, interpolations))
            .transpose()?,
    })
}

fn substitute_parameter(
    parameter: Parameter,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Parameter> {
    if let Some(value) = take_single_interpolation(interpolations, parameter.span)? {
        return value_to_parameter(value, parameter.span);
    }
    Ok(Parameter {
        span: parameter.span,
        annotations: substitute_annotations(parameter.annotations, interpolations)?,
        pattern: substitute_binding_pattern(parameter.pattern, interpolations)?,
        type_node: parameter
            .type_node
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        default_value: parameter
            .default_value
            .map(|value| substitute_expression(value, interpolations))
            .transpose()?,
        is_rest: parameter.is_rest,
        optional: parameter.optional,
        modifiers: parameter.modifiers,
    })
}

fn substitute_member_name(
    name: MemberName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MemberName> {
    Ok(match name {
        MemberName::Identifier(identifier) => {
            MemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        MemberName::String(string) => MemberName::String(string),
        MemberName::Number { span, text } => MemberName::Number { span, text },
        MemberName::Computed(expression) => MemberName::Computed(Box::new(substitute_expression(
            *expression,
            interpolations,
        )?)),
    })
}

fn substitute_block(
    block: BlockStatement,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<BlockStatement> {
    Ok(BlockStatement {
        span: block.span,
        statements: substitute_statement_list(block.statements, interpolations)?,
    })
}

fn substitute_expression(
    expression: Expression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Expression> {
    if let Some(value) = take_single_interpolation(interpolations, expression.span)? {
        return value_to_expression(value, expression.span);
    }
    let span = expression.span;
    let kind = match expression.kind {
        ExpressionKind::Identifier(identifier) => {
            ExpressionKind::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        ExpressionKind::NumberLiteral(value) => ExpressionKind::NumberLiteral(value),
        ExpressionKind::BigIntLiteral(value) => ExpressionKind::BigIntLiteral(value),
        ExpressionKind::StringLiteral(value) => ExpressionKind::StringLiteral(value),
        ExpressionKind::BooleanLiteral(value) => ExpressionKind::BooleanLiteral(value),
        ExpressionKind::NullLiteral => ExpressionKind::NullLiteral,
        ExpressionKind::UndefinedLiteral => ExpressionKind::UndefinedLiteral,
        ExpressionKind::This => ExpressionKind::This,
        ExpressionKind::Super => ExpressionKind::Super,
        ExpressionKind::ArrayLiteral(elements) => ExpressionKind::ArrayLiteral(
            elements
                .into_iter()
                .map(|element| match element {
                    ArrayElement::Expression(expression) => Ok(ArrayElement::Expression(
                        substitute_expression(expression, interpolations)?,
                    )),
                    ArrayElement::Spread(spread) => Ok(ArrayElement::Spread(SpreadElement {
                        span: spread.span,
                        argument: Box::new(substitute_expression(
                            *spread.argument,
                            interpolations,
                        )?),
                    })),
                    ArrayElement::Hole => Ok(ArrayElement::Hole),
                })
                .collect::<MacroResult<Vec<_>>>()?,
        ),
        ExpressionKind::Parenthesized(inner) => {
            ExpressionKind::Parenthesized(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Unary { operator, operand } => ExpressionKind::Unary {
            operator,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Update {
            operator,
            prefix,
            operand,
        } => ExpressionKind::Update {
            operator,
            prefix,
            operand: Box::new(substitute_expression(*operand, interpolations)?),
        },
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => ExpressionKind::Binary {
            left: Box::new(substitute_expression(*left, interpolations)?),
            operator,
            right: Box::new(substitute_expression(*right, interpolations)?),
        },
        ExpressionKind::InstanceOf { value, type_node } => ExpressionKind::InstanceOf {
            value: Box::new(substitute_expression(*value, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => ExpressionKind::Conditional {
            condition: Box::new(substitute_expression(*condition, interpolations)?),
            when_true: Box::new(substitute_expression(*when_true, interpolations)?),
            when_false: Box::new(substitute_expression(*when_false, interpolations)?),
        },
        ExpressionKind::Assignment {
            target,
            operator,
            value,
        } => ExpressionKind::Assignment {
            target: Box::new(substitute_expression(*target, interpolations)?),
            operator,
            value: Box::new(substitute_expression(*value, interpolations)?),
        },
        ExpressionKind::Call {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
            optional,
        } => ExpressionKind::Call {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
            optional,
        },
        ExpressionKind::Member {
            object,
            property,
            optional,
        } => ExpressionKind::Member {
            object: Box::new(substitute_expression(*object, interpolations)?),
            property: substitute_identifier(property, interpolations)?,
            optional,
        },
        ExpressionKind::Index {
            object,
            index,
            optional,
        } => ExpressionKind::Index {
            object: Box::new(substitute_expression(*object, interpolations)?),
            index: Box::new(substitute_expression(*index, interpolations)?),
            optional,
        },
        ExpressionKind::New {
            callee,
            type_arguments,
            arguments,
            trailing_closure,
        } => ExpressionKind::New {
            callee: Box::new(substitute_expression(*callee, interpolations)?),
            type_arguments: substitute_type_list(type_arguments, interpolations)?,
            arguments: substitute_call_arguments(arguments, interpolations)?,
            trailing_closure: trailing_closure
                .map(|closure| substitute_arrow_function(*closure, interpolations))
                .transpose()?
                .map(Box::new),
        },
        ExpressionKind::Await(inner) => {
            ExpressionKind::Await(Box::new(substitute_expression(*inner, interpolations)?))
        }
        ExpressionKind::Yield(yield_expression) => ExpressionKind::Yield(YieldExpression {
            span: yield_expression.span,
            delegate: yield_expression.delegate,
            argument: yield_expression
                .argument
                .map(|argument| substitute_expression(*argument, interpolations))
                .transpose()?
                .map(Box::new),
        }),
        ExpressionKind::Arrow(arrow) => {
            ExpressionKind::Arrow(Box::new(substitute_arrow_function(*arrow, interpolations)?))
        }
        ExpressionKind::Function(function) => ExpressionKind::Function(Box::new(
            substitute_function_expression(*function, interpolations)?,
        )),
        ExpressionKind::Class(class) => ExpressionKind::Class(Box::new(
            substitute_class_expression(*class, interpolations)?,
        )),
        ExpressionKind::Import(import) => ExpressionKind::Import(Box::new(ImportExpression {
            span: import.span,
            argument: Box::new(substitute_expression(*import.argument, interpolations)?),
        })),
        ExpressionKind::As {
            expression: inner,
            type_node,
        } => ExpressionKind::As {
            expression: Box::new(substitute_expression(*inner, interpolations)?),
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        ExpressionKind::Match(match_expression) => ExpressionKind::Match(Box::new(
            substitute_match_expression(*match_expression, interpolations)?,
        )),
        ExpressionKind::Template(template) => ExpressionKind::Template(TemplateLiteral {
            span: template.span,
            quasis: template.quasis,
            expressions: template
                .expressions
                .into_iter()
                .map(|expression| substitute_expression(expression, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        ExpressionKind::Quote(_) => {
            return Err(MacroError::new(
                span,
                "macro-unsupported",
                "nested quote expressions are not supported by macro V1",
            ));
        }
        ExpressionKind::Annotation(annotation) => ExpressionKind::Annotation(Box::new(
            substitute_annotation(*annotation, interpolations)?,
        )),
    };
    Ok(Expression { span, kind })
}

fn substitute_call_arguments(
    arguments: Vec<CallArgument>,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Vec<CallArgument>> {
    arguments
        .into_iter()
        .map(|argument| match argument {
            CallArgument::Expression(expression) => Ok(CallArgument::Expression(
                substitute_expression(expression, interpolations)?,
            )),
            CallArgument::Spread(spread) => Ok(CallArgument::Spread(SpreadElement {
                span: spread.span,
                argument: Box::new(substitute_expression(*spread.argument, interpolations)?),
            })),
        })
        .collect()
}

fn substitute_arrow_function(
    arrow: ArrowFunctionExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ArrowFunctionExpression> {
    Ok(ArrowFunctionExpression {
        span: arrow.span,
        type_parameters: arrow
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(arrow.parameters, interpolations)?,
        return_type: arrow
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: match arrow.body {
            ArrowFunctionBody::Block(block) => {
                ArrowFunctionBody::Block(substitute_block(block, interpolations)?)
            }
            ArrowFunctionBody::Expression(expression) => ArrowFunctionBody::Expression(Box::new(
                substitute_expression(*expression, interpolations)?,
            )),
        },
        is_async: arrow.is_async,
    })
}

fn substitute_function_expression(
    function: FunctionExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<FunctionExpression> {
    Ok(FunctionExpression {
        span: function.span,
        name: function
            .name
            .map(|name| substitute_identifier(name, interpolations))
            .transpose()?,
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: substitute_parameter_list(function.parameters, interpolations)?,
        return_type: function
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
        body: substitute_block(function.body, interpolations)?,
        is_async: function.is_async,
        is_generator: function.is_generator,
    })
}

fn substitute_class_expression(
    class: ClassExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<ClassExpression> {
    Ok(ClassExpression {
        span: class.span,
        name: class
            .name
            .map(|name| substitute_identifier(name, interpolations))
            .transpose()?,
        is_abstract: class.is_abstract,
        type_parameters: class
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        extends: match class.extends {
            Some(ClassHeritage::Type(type_node)) => Some(ClassHeritage::Type(
                substitute_type_node(type_node, interpolations)?,
            )),
            Some(ClassHeritage::Expression(expression)) => Some(ClassHeritage::Expression(
                substitute_expression(expression, interpolations)?,
            )),
            None => None,
        },
        implements: substitute_type_list(class.implements, interpolations)?,
        members: substitute_class_member_list(class.members, interpolations)?,
    })
}

fn substitute_match_expression(
    match_expression: MatchExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<MatchExpression> {
    Ok(MatchExpression {
        span: match_expression.span,
        subject: Box::new(substitute_expression(
            *match_expression.subject,
            interpolations,
        )?),
        arms: match_expression
            .arms
            .into_iter()
            .map(|arm| {
                Ok(MatchArm {
                    span: arm.span,
                    pattern: substitute_pattern(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_expression(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        MatchArmBody::Expression(expression) => MatchArmBody::Expression(Box::new(
                            substitute_expression(*expression, interpolations)?,
                        )),
                        MatchArmBody::Block(block) => {
                            MatchArmBody::Block(substitute_block(block, interpolations)?)
                        }
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_type_node(
    type_node: TypeNode,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeNode> {
    if let Some(value) = take_single_interpolation(interpolations, type_node.span)? {
        return value_to_type_node(value, type_node.span);
    }
    let span = type_node.span;
    let kind = match type_node.kind {
        TypeNodeKind::Named { name, arguments } => TypeNodeKind::Named {
            name: substitute_identifier(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Qualified { name, arguments } => TypeNodeKind::Qualified {
            name: substitute_entity_name(name, interpolations)?,
            arguments: substitute_type_list(arguments, interpolations)?,
        },
        TypeNodeKind::Infer { name, constraint } => TypeNodeKind::Infer {
            name: substitute_identifier(name, interpolations)?,
            constraint: constraint
                .map(|constraint| substitute_type_node(*constraint, interpolations))
                .transpose()?
                .map(Box::new),
        },
        TypeNodeKind::Wildcard => TypeNodeKind::Wildcard,
        TypeNodeKind::Literal(literal) => TypeNodeKind::Literal(literal),
        TypeNodeKind::TypeQuery(query) => TypeNodeKind::TypeQuery(TypeQuery {
            span: query.span,
            operand: match query.operand {
                TypeQueryOperand::EntityName(name) => {
                    TypeQueryOperand::EntityName(substitute_entity_name(name, interpolations)?)
                }
                TypeQueryOperand::Import(import) => TypeQueryOperand::Import(import),
            },
        }),
        TypeNodeKind::Array(inner) => {
            TypeNodeKind::Array(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => TypeNodeKind::IndexedAccess {
            object_type: Box::new(substitute_type_node(*object_type, interpolations)?),
            index_type: Box::new(substitute_type_node(*index_type, interpolations)?),
        },
        TypeNodeKind::Readonly(inner) => {
            TypeNodeKind::Readonly(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Tuple(elements) => {
            TypeNodeKind::Tuple(substitute_type_list(elements, interpolations)?)
        }
        TypeNodeKind::Optional(inner) => {
            TypeNodeKind::Optional(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Rest(inner) => {
            TypeNodeKind::Rest(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => TypeNodeKind::NamedTupleElement {
            name: substitute_identifier(name, interpolations)?,
            optional,
            type_node: Box::new(substitute_type_node(*type_node, interpolations)?),
        },
        TypeNodeKind::Parenthesized(inner) => {
            TypeNodeKind::Parenthesized(Box::new(substitute_type_node(*inner, interpolations)?))
        }
        TypeNodeKind::Function(function) => {
            TypeNodeKind::Function(substitute_type_function(function, interpolations)?)
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => TypeNodeKind::Conditional {
            check_type: Box::new(substitute_type_node(*check_type, interpolations)?),
            extends_type: Box::new(substitute_type_node(*extends_type, interpolations)?),
            true_type: Box::new(substitute_type_node(*true_type, interpolations)?),
            false_type: Box::new(substitute_type_node(*false_type, interpolations)?),
        },
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => TypeNodeKind::Comparison {
            left: Box::new(substitute_type_node(*left, interpolations)?),
            operator,
            right: Box::new(substitute_type_node(*right, interpolations)?),
        },
        TypeNodeKind::Object(object) => TypeNodeKind::Object(TypeObject {
            members: object
                .members
                .into_iter()
                .map(|member| substitute_type_member(member, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        TypeNodeKind::Mapped(mapped) => TypeNodeKind::Mapped(TypeMapped {
            type_parameter: substitute_identifier(mapped.type_parameter, interpolations)?,
            constraint: Box::new(substitute_type_node(*mapped.constraint, interpolations)?),
            name_type: mapped
                .name_type
                .map(|name_type| substitute_type_node(*name_type, interpolations))
                .transpose()?
                .map(Box::new),
            value_type: Box::new(substitute_type_node(*mapped.value_type, interpolations)?),
            optional: mapped.optional,
            readonly: mapped.readonly,
        }),
        TypeNodeKind::TemplateLiteral(template) => {
            TypeNodeKind::TemplateLiteral(TemplateLiteralType {
                quasis: template.quasis,
                types: substitute_type_list(template.types, interpolations)?,
            })
        }
        TypeNodeKind::Match(type_match) => TypeNodeKind::Match(substitute_type_match_expression(
            type_match,
            interpolations,
        )?),
    };
    Ok(TypeNode { span, kind })
}

fn substitute_type_function(
    function: TypeFunction,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeFunction> {
    Ok(TypeFunction {
        type_parameters: function
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: function
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        type_node: Box::new(substitute_type_node(*function.type_node, interpolations)?),
        is_construct: function.is_construct,
    })
}

fn substitute_type_member(
    member: TypeMember,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMember> {
    let kind = match member.kind {
        TypeMemberKind::Property(property) => TypeMemberKind::Property(TypePropertySignature {
            span: property.span,
            readonly: property.readonly,
            name: substitute_type_member_name(property.name, interpolations)?,
            optional: property.optional,
            type_node: substitute_type_node(property.type_node, interpolations)?,
        }),
        TypeMemberKind::Method(method) => {
            TypeMemberKind::Method(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Getter(method) => {
            TypeMemberKind::Getter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::Setter(method) => {
            TypeMemberKind::Setter(substitute_type_method_signature(method, interpolations)?)
        }
        TypeMemberKind::IndexSignature(signature) => {
            TypeMemberKind::IndexSignature(IndexSignatureDeclaration {
                span: signature.span,
                readonly: signature.readonly,
                parameter_name: substitute_identifier(signature.parameter_name, interpolations)?,
                parameter_type: substitute_type_node(signature.parameter_type, interpolations)?,
                type_node: substitute_type_node(signature.type_node, interpolations)?,
            })
        }
        TypeMemberKind::CallSignature(function) => {
            TypeMemberKind::CallSignature(substitute_type_function(function, interpolations)?)
        }
        TypeMemberKind::ConstructSignature(function) => {
            TypeMemberKind::ConstructSignature(substitute_type_function(function, interpolations)?)
        }
    };
    Ok(TypeMember {
        span: member.span,
        kind,
    })
}

fn substitute_type_method_signature(
    method: TypeMethodSignature,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMethodSignature> {
    Ok(TypeMethodSignature {
        span: method.span,
        name: substitute_type_member_name(method.name, interpolations)?,
        optional: method.optional,
        type_parameters: method
            .type_parameters
            .into_iter()
            .map(|parameter| substitute_type_parameter(parameter, interpolations))
            .collect::<MacroResult<Vec<_>>>()?,
        parameters: method
            .parameters
            .into_iter()
            .map(|parameter| {
                Ok(TypeFunctionParameter {
                    span: parameter.span,
                    name: parameter
                        .name
                        .map(|name| substitute_identifier(name, interpolations))
                        .transpose()?,
                    type_node: substitute_type_node(parameter.type_node, interpolations)?,
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
        return_type: method
            .return_type
            .map(|type_node| substitute_type_node(type_node, interpolations))
            .transpose()?,
    })
}

fn substitute_type_member_name(
    name: TypeMemberName,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMemberName> {
    Ok(match name {
        TypeMemberName::Identifier(identifier) => {
            TypeMemberName::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        TypeMemberName::String(string) => TypeMemberName::String(string),
        TypeMemberName::Number { span, text } => TypeMemberName::Number { span, text },
    })
}

fn substitute_type_match_expression(
    type_match: TypeMatchExpression,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMatchExpression> {
    Ok(TypeMatchExpression {
        span: type_match.span,
        subject: Box::new(substitute_type_node(*type_match.subject, interpolations)?),
        arms: type_match
            .arms
            .into_iter()
            .map(|arm| {
                Ok(TypeMatchArm {
                    span: arm.span,
                    pattern: substitute_type_node(arm.pattern, interpolations)?,
                    guard: arm
                        .guard
                        .map(|guard| substitute_type_node(guard, interpolations))
                        .transpose()?,
                    body: match arm.body {
                        TypeMatchArmBody::Type(type_node) => {
                            TypeMatchArmBody::Type(substitute_type_node(type_node, interpolations)?)
                        }
                        TypeMatchArmBody::Block(block) => TypeMatchArmBody::Block(
                            substitute_type_match_block(block, interpolations)?,
                        ),
                    },
                })
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_type_match_block(
    block: TypeMatchBlock,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<TypeMatchBlock> {
    Ok(TypeMatchBlock {
        span: block.span,
        statements: block
            .statements
            .into_iter()
            .map(|statement| match statement {
                TypeMatchBlockStatement::Yield { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Yield {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Return { span, type_node } => {
                    Ok(TypeMatchBlockStatement::Return {
                        span,
                        type_node: substitute_type_node(type_node, interpolations)?,
                    })
                }
                TypeMatchBlockStatement::Expression {
                    span,
                    type_node,
                    has_semicolon,
                } => Ok(TypeMatchBlockStatement::Expression {
                    span,
                    type_node: substitute_type_node(type_node, interpolations)?,
                    has_semicolon,
                }),
            })
            .collect::<MacroResult<Vec<_>>>()?,
    })
}

fn substitute_pattern(
    pattern: Pattern,
    interpolations: &mut [QuoteInterpolation],
) -> MacroResult<Pattern> {
    if let Some(value) = take_single_interpolation(interpolations, pattern.span)? {
        return value_to_pattern(value, pattern.span);
    }
    let kind = match pattern.kind {
        PatternKind::Wildcard => PatternKind::Wildcard,
        PatternKind::Hole => PatternKind::Hole,
        PatternKind::Binding(identifier) => {
            PatternKind::Binding(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Literal(literal) => PatternKind::Literal(literal),
        PatternKind::SpecialConstant(identifier) => {
            PatternKind::SpecialConstant(substitute_identifier(identifier, interpolations)?)
        }
        PatternKind::Type { binding, type_node } => PatternKind::Type {
            binding: binding
                .map(|binding| substitute_identifier(binding, interpolations))
                .transpose()?,
            type_node: substitute_type_node(type_node, interpolations)?,
        },
        PatternKind::Or(patterns) => PatternKind::Or(
            patterns
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        ),
        PatternKind::Array(array) => PatternKind::Array(ArrayPattern {
            span: array.span,
            elements: array
                .elements
                .into_iter()
                .map(|pattern| substitute_pattern(pattern, interpolations))
                .collect::<MacroResult<Vec<_>>>()?,
        }),
        PatternKind::Enum {
            name,
            member,
            payload,
        } => PatternKind::Enum {
            name: substitute_entity_name(name, interpolations)?,
            member: substitute_identifier(member, interpolations)?,
            payload: payload
                .map(|payload| {
                    payload
                        .into_iter()
                        .map(|pattern| substitute_pattern(pattern, interpolations))
                        .collect::<MacroResult<Vec<_>>>()
                })
                .transpose()?,
        },
        PatternKind::Rest(inner) => {
            PatternKind::Rest(Box::new(substitute_pattern(*inner, interpolations)?))
        }
    };
    Ok(Pattern {
        span: pattern.span,
        kind,
    })
}
