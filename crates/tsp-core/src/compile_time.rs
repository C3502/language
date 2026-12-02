use crate::annotations::{
    collect_binding_names, declared_value_bindings, ConstantConversion, ConstantValue, Utf16String,
};
use crate::ast::*;
use crate::evaluation::{iteration_values, ArrayWrites, EvalArray};
use crate::project::{
    normalize_project_path, LinkedExport, LinkedImportEnvironment, LinkedProject, LinkedValue,
};
use crate::span::Span;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(crate) const COMPILE_TIME_DIAGNOSTIC_CODE: &str = "compile-time-evaluation";

const INSTRUCTION_BUDGET: usize = 100_000;
const RECURSION_BUDGET: usize = 64;
const VALUE_BUDGET: usize = 10_000;
const RESULT_SIZE_BUDGET: usize = 1_000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum FunctionKey {
    Local {
        path: PathBuf,
        name: String,
    },
    Namespace {
        path: PathBuf,
        local: String,
    },
    Module {
        path: PathBuf,
        local: String,
        exported: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalleeKind {
    Runtime,
    CompileTime,
}

#[derive(Debug, Clone)]
enum Completion {
    Normal,
    Return(ConstantValue),
    MatchYield { value: ConstantValue, span: Span },
    Break,
    Continue,
}

#[derive(Debug, Clone, Default)]
struct Frame {
    type_parameters: HashSet<String>,
    values: HashMap<String, ConstantValue>,
    bindings: HashSet<String>,
}

#[derive(Debug, Clone)]
struct Budget {
    instructions: usize,
    values: usize,
}

#[derive(Debug, Clone)]
struct ModuleState<'a> {
    cast_types: crate::evaluation::CastBindings,
    path: PathBuf,
    source_file: &'a SourceFile,
    imports: LinkedImportEnvironment,
    semantics: crate::annotations::AnnotationSemantics,
    value_bindings: HashSet<String>,
    unavailable_functions: HashSet<String>,
    functions: HashMap<String, FunctionDeclaration>,
    constants: HashMap<String, &'a Expression>,
    annotation_constants: std::cell::RefCell<HashMap<String, ConstantValue>>,
    constant_arrays: std::cell::RefCell<HashMap<(String, Span), EvalArray<ConstantValue>>>,
    enums: HashMap<String, &'a EnumDeclaration>,
}

impl ModuleState<'_> {
    // Annotation operands and top-level calls can run in separate evaluators.
    // Each successful read of the same module binding must expose the same array.
    fn share_constant_array(&self, name: &str, span: Span, value: &mut ConstantValue) {
        if let ConstantValue::Array(array) = value {
            let mut arrays = self.constant_arrays.borrow_mut();
            *array = arrays
                .entry((name.to_owned(), span))
                .or_insert_with(|| {
                    array.freeze(ConstantValue::as_array);
                    array.clone()
                })
                .clone();
        }
    }

    fn declares_value(&self, name: &str) -> bool {
        self.value_bindings.contains(name) || self.unavailable_functions.contains(name)
    }
}

#[derive(Debug)]
pub(crate) struct Context<'a> {
    array_writes: std::rc::Rc<std::cell::RefCell<ArrayWrites<ConstantValue>>>,
    modules: std::rc::Rc<HashMap<PathBuf, ModuleState<'a>>>,
    linked: LinkedProject,
    current_path: PathBuf,
}

impl Clone for Context<'_> {
    fn clone(&self) -> Self {
        Self {
            array_writes: self.array_writes.clone(),
            modules: self.modules.clone(),
            linked: self.linked.clone(),
            current_path: self.current_path.clone(),
        }
    }
}

/// Keeps the target-selected syntax alive for the duration of standalone validation/expansion.
pub(crate) fn with_program<R>(
    files: &[(PathBuf, SourceFile)],
    entry: &Path,
    target: crate::CompilationTarget,
    run: impl FnOnce(Context<'_>, &LinkedImportEnvironment) -> Result<R, Vec<crate::Diagnostic>>,
) -> Result<R, Vec<crate::Diagnostic>> {
    let linked = crate::project::build_linked_project_from_asts(files);
    let target = crate::CompilationTarget {
        evaluation: crate::EvaluationPhase::CompileTime,
        ..target
    };
    let mut selected = Vec::new();
    let mut unavailable = HashMap::new();
    let mut entry_imports = None;
    for (path, file) in files {
        let imports = linked.import_environment(path, file);
        let semantics = crate::annotations::AnnotationSemantics::from_source(file, Some(&imports));
        let filtered = crate::target::filter_source_file_with_semantics(file, target, &semantics);
        if !filtered.diagnostics.is_empty() {
            return Err(filtered.diagnostics);
        }
        selected.push((path.clone(), filtered.source_file));
        unavailable.insert(path.clone(), filtered.unavailable_functions);
        if path == entry {
            entry_imports = Some(imports);
        }
    }
    let imports = entry_imports.expect("entry is included in the evaluation program");
    let linked = crate::project::build_linked_project_from_asts(&selected);
    let context = Context::new(&selected, linked, unavailable).with_current_module(entry);
    run(context, &imports)
}

impl<'a> Context<'a> {
    pub(crate) fn cast_types(&self) -> Option<&crate::evaluation::CastBindings> {
        Some(&self.modules.get(&self.current_path)?.cast_types)
    }

    pub(crate) fn clone_context(&self) -> Self {
        self.clone()
    }

    pub(crate) fn new(
        modules: &'a [(PathBuf, SourceFile)],
        linked: LinkedProject,
        mut unavailable_functions: HashMap<PathBuf, HashSet<String>>,
    ) -> Self {
        let indices: HashMap<_, _> = modules
            .iter()
            .enumerate()
            .map(|(i, (p, _))| (normalize_project_path(p), i))
            .collect();
        let edges = modules
            .iter()
            .map(|(path, file)| {
                crate::macros::static_type_module_edges(file)
                    .into_iter()
                    .filter_map(|source| {
                        let target = linked.resolve_module(path, &source)?;
                        Some((source, *indices.get(&target.path)?))
                    })
                    .collect::<HashMap<_, _>>()
            })
            .collect::<Vec<_>>();
        let graph = modules
            .iter()
            .zip(&edges)
            .map(|((path, file), edges)| (path.as_path(), file, edges))
            .collect::<Vec<_>>();
        let cast_types = crate::evaluation::CastBindings::for_modules(&graph);
        let module_states = modules
            .iter()
            .zip(cast_types)
            .map(|((path, source_file), cast_types)| {
                let path = normalize_project_path(path);
                let imports = linked.import_environment(&path, source_file);
                let semantics = crate::annotations::AnnotationSemantics::from_source(
                    source_file,
                    Some(&imports),
                );
                let mut state = ModuleState {
                    cast_types,
                    unavailable_functions: unavailable_functions.remove(&path).unwrap_or_default(),
                    path,
                    source_file,
                    imports,
                    semantics,
                    value_bindings: declared_value_bindings(&source_file.statements),
                    functions: HashMap::new(),
                    constants: HashMap::new(),
                    annotation_constants: Default::default(),
                    constant_arrays: Default::default(),
                    enums: HashMap::new(),
                };
                index_statements(&source_file.statements, &mut state);
                (state.path.clone(), state)
            })
            .collect();
        Self {
            array_writes: std::rc::Rc::new(std::cell::RefCell::new(ArrayWrites::new(
                ConstantValue::as_array,
                || ConstantValue::Undefined,
            ))),
            modules: std::rc::Rc::new(module_states),
            linked,
            current_path: PathBuf::new(),
        }
    }

    /// Check annotation defaults and dynamic import operands against their compile-time declarations.
    pub(crate) fn resolve_constant_operands(
        &self,
        target: crate::CompilationTarget,
        extensions: &[crate::project::GlobalInterfaceExtension],
        import_operands: &[Span],
    ) -> Vec<crate::Diagnostic> {
        let module = &self.modules[&self.current_path];
        crate::resolve::constant_operand_diagnostics(
            module.source_file,
            &module.imports,
            &module.unavailable_functions,
            crate::CompilationTarget {
                evaluation: crate::EvaluationPhase::CompileTime,
                ..target
            },
            extensions,
            import_operands,
        )
    }

    pub(crate) fn declaration_scope(&self) -> crate::annotations::nominal::DeclarationScope<'_> {
        crate::annotations::nominal::DeclarationScope {
            project: &self.linked,
            path: &self.current_path,
        }
    }

    pub(crate) fn with_current_module(mut self, path: &std::path::Path) -> Self {
        self.current_path = normalize_project_path(path);
        self
    }

    pub(crate) fn share_constant_array(&self, name: &str, span: Span, value: &mut ConstantValue) {
        if let Some(module) = self.modules.get(&self.current_path) {
            module.share_constant_array(name, span, value);
        }
    }

    fn quote_definition(&self, origin: &QuoteOrigin) -> Option<&ModuleState<'a>> {
        match &origin.module {
            QuoteModule::Local => self.modules.get(&self.current_path),
            QuoteModule::Linked(path) => {
                let module = self.linked.quote_module(path)?;
                self.modules.get(&module.path)
            }
            QuoteModule::Prelude | QuoteModule::Unlinked(_) | QuoteModule::CompileTimeOnly => None,
        }
    }

    pub(crate) fn quoted_constant(
        &self,
        identifier: &Identifier,
        origin: &QuoteOrigin,
    ) -> Result<ConstantValue, EvalError> {
        let module = self.quote_definition(origin).ok_or_else(|| {
            EvalError::new(
                origin.invocation,
                format!(
                    "cannot find quoted constant `{}` in its definition scope",
                    identifier.name
                ),
            )
        })?;
        Evaluator::new(self, module).lookup(&identifier.name, origin.invocation)
    }

    pub(crate) fn imported_constant(
        &self,
        namespace: Option<&str>,
        identifier: &Identifier,
        span: Span,
        active: &[&Expression],
    ) -> Option<Result<ConstantValue, crate::annotations::ConstantEvaluationError>> {
        let (owner, name, initializer) = self.constant_import(namespace, &identifier.name)?;
        if let Some(value) = owner.annotation_constants.borrow().get(name) {
            return Some(Ok(value.clone()));
        }
        Some(
            crate::annotations::evaluate_module_initializer(
                &owner.source_file.statements,
                &owner.semantics,
                self.clone_context().with_current_module(&owner.path),
                name,
                initializer,
                active,
            )
            .inspect(|value| {
                owner
                    .annotation_constants
                    .borrow_mut()
                    .insert(name.to_owned(), value.clone());
            })
            .map_err(|mut error| {
                error.span = span;
                error
            }),
        )
    }

    fn constant_import<'b>(
        &'b self,
        namespace: Option<&str>,
        name: &str,
    ) -> Option<(&'b ModuleState<'a>, &'b str, &'a Expression)> {
        let caller = self.modules.get(&self.current_path)?;
        let export = match namespace {
            Some(namespace) => self.namespace_export(caller, namespace, name)?,
            None => {
                let import = caller.imports.named.get(name)?;
                if import.type_only {
                    return None;
                }
                &import.export
            }
        };
        self.exported_constant(export)
    }

    pub(crate) fn has_named_constant_import(&self, name: &str) -> bool {
        self.constant_import(None, name).is_some()
    }

    pub(crate) fn annotation_default(
        &self,
        identity: &str,
        expression: &Expression,
        active: &[&Expression],
    ) -> Option<Result<ConstantValue, crate::annotations::ConstantEvaluationError>> {
        let path = identity
            .rsplit_once("::")
            .map_or(self.current_path.as_path(), |(path, _)| Path::new(path));
        let owner = self.modules.get(path)?;
        Some(crate::annotations::evaluate_module_initializer(
            &owner.source_file.statements,
            &owner.semantics,
            self.clone_context().with_current_module(&owner.path),
            identity,
            expression,
            active,
        ))
    }

    fn namespace_export<'b>(
        &self,
        caller: &'b ModuleState<'a>,
        namespace: &str,
        name: &str,
    ) -> Option<&'b LinkedExport> {
        let import = caller.imports.namespaces.get(namespace)?;
        if import.type_only {
            return None;
        }
        import.module.exports.get(name)
    }

    fn export_owner<'b>(
        &'b self,
        export: &'b LinkedExport,
    ) -> Option<(&'b ModuleState<'a>, &'b str)> {
        let (path, name) = export.origin.as_deref()?.rsplit_once("::")?;
        Some((self.modules.get(Path::new(path))?, name))
    }

    fn exported_constant<'b>(
        &'b self,
        export: &'b LinkedExport,
    ) -> Option<(&'b ModuleState<'a>, &'b str, &'a Expression)> {
        let LinkedValue::Variable {
            kind: VariableKind::Const,
            ..
        } = export.value.as_ref()?
        else {
            return None;
        };
        let (module, name) = self.export_owner(export)?;
        let initializer = module.constants.get(name).copied()?;
        Some((module, name, initializer))
    }

    pub(crate) fn compile_time_callee_name(
        &self,
        callee: &Expression,
        is_shadowed: impl FnOnce(&str) -> bool,
    ) -> Option<String> {
        let callee = strip_parenthesized(callee);
        let caller = self.modules.get(&self.current_path)?;
        match &callee.kind {
            ExpressionKind::Identifier(identifier) => {
                let name = &identifier.name;
                if is_shadowed(name) {
                    return None;
                }
                if caller.functions.contains_key(name) {
                    return Some(name.clone());
                }
                let import = caller.imports.named.get(name)?;
                if import.type_only || caller.declares_value(name) {
                    return None;
                }
                (self.export_callee_kind(&import.export) == Some(CalleeKind::CompileTime))
                    .then(|| name.clone())
            }
            _ => {
                let (namespace, property) = namespace_callee(callee)?;
                if is_shadowed(&namespace.name) || caller.declares_value(&namespace.name) {
                    return None;
                }
                let export = self.namespace_export(caller, &namespace.name, property)?;
                (self.export_callee_kind(export) == Some(CalleeKind::CompileTime))
                    .then(|| format!("{}.{property}", namespace.name))
            }
        }
    }

    fn export_callee_kind(&self, export: &LinkedExport) -> Option<CalleeKind> {
        let LinkedValue::Function(function) = export.value.as_ref()? else {
            return Some(CalleeKind::Runtime);
        };
        Some(if self.function_owner(export, function).is_some() {
            CalleeKind::CompileTime
        } else {
            CalleeKind::Runtime
        })
    }

    fn resolve_local(
        &self,
        caller: &ModuleState<'a>,
        name: &str,
    ) -> Result<FunctionKey, EvalError> {
        if caller.functions.contains_key(name) {
            return Ok(FunctionKey::Local {
                path: caller.path.clone(),
                name: name.to_owned(),
            });
        }
        if let Some((namespace, property)) = name.split_once('.') {
            let import = caller.imports.namespaces.get(namespace).ok_or_else(|| {
                EvalError::new(
                    Span::empty(0),
                    format!("cannot resolve compile-time function `{name}`"),
                )
            })?;
            if import.type_only {
                return Err(EvalError::new(
                    Span::empty(0),
                    format!("compile-time function `{name}` was imported as a type-only binding"),
                ));
            }
            let export = import.module.exports.get(property).ok_or_else(|| {
                EvalError::new(
                    Span::empty(0),
                    format!("namespace does not export `{property}`"),
                )
            })?;
            let (owner, function) = self.resolve_exported_function(export, name)?;
            return Ok(FunctionKey::Namespace {
                path: owner.path.clone(),
                local: function.name.name.clone(),
            });
        }
        let Some(import) = caller.imports.named.get(name) else {
            return Err(EvalError::new(
                Span::empty(0),
                format!("cannot resolve compile-time function `{name}`"),
            ));
        };
        if import.type_only {
            return Err(EvalError::new(
                Span::empty(0),
                format!("compile-time function `{name}` was imported as a type-only binding"),
            ));
        }
        let (owner, function) = self.resolve_exported_function(&import.export, name)?;
        Ok(FunctionKey::Module {
            path: owner.path.clone(),
            local: name.to_owned(),
            exported: function.name.name.clone(),
        })
    }

    fn resolve_exported_function<'b>(
        &'b self,
        export: &'b LinkedExport,
        name: &str,
    ) -> Result<(&'b ModuleState<'a>, &'b FunctionDeclaration), EvalError> {
        let not_compile_time = || {
            EvalError::new(
                Span::empty(0),
                format!("imported function `{name}` is not marked @Evaluation(CompileTime)"),
            )
        };
        if let Some(LinkedValue::Function(function)) = &export.value {
            let owner = self
                .function_owner(export, function)
                .ok_or_else(not_compile_time)?;
            return Ok((owner, function));
        }
        if self
            .export_owner(export)
            .is_some_and(|(module, local)| module.unavailable_functions.contains(local))
        {
            return Err(not_compile_time());
        }
        Err(EvalError::new(
            Span::empty(0),
            format!("imported binding `{name}` is not a function"),
        ))
    }

    fn function_entry<'b>(
        &'b self,
        caller: &'b ModuleState<'a>,
        key: &FunctionKey,
    ) -> Result<(&'b FunctionDeclaration, &'b ModuleState<'a>), EvalError> {
        match key {
            FunctionKey::Local { name, .. } => caller
                .functions
                .get(name.as_str())
                .map(|entry| (entry, caller))
                .ok_or_else(|| {
                    EvalError::new(
                        Span::empty(0),
                        format!("unknown compile-time function `{name}`"),
                    )
                }),
            FunctionKey::Namespace { path, local } => {
                let module = self.modules.get(path).ok_or_else(|| {
                    EvalError::new(
                        Span::empty(0),
                        format!(
                            "compile-time implementation module `{}` is unavailable",
                            path.display()
                        ),
                    )
                })?;
                module
                    .functions
                    .get(local.as_str())
                    .map(|entry| (entry, module))
                    .ok_or_else(|| {
                        EvalError::new(
                            Span::empty(0),
                            format!(
                                "compile-time function `{local}` is not exported by `{}`",
                                path.display()
                            ),
                        )
                    })
            }
            FunctionKey::Module {
                path,
                local,
                exported,
            } => {
                let module = self.modules.get(path).ok_or_else(|| {
                    EvalError::new(
                        Span::empty(0),
                        format!(
                            "compile-time implementation module `{}` is unavailable",
                            path.display()
                        ),
                    )
                })?;
                module
                    .functions
                    .get(exported.as_str())
                    .map(|entry| (entry, module))
                    .ok_or_else(|| {
                        EvalError::new(
                            Span::empty(0),
                            format!(
                                "compile-time function `{local}` is not exported by `{}`",
                                path.display()
                            ),
                        )
                    })
            }
        }
    }

    fn function_owner<'b>(
        &'b self,
        export: &'b LinkedExport,
        function: &FunctionDeclaration,
    ) -> Option<&'b ModuleState<'a>> {
        let (module, _) = self.export_owner(export)?;
        (module.functions.get(&function.name.name) == Some(function)).then_some(module)
    }

    pub(crate) fn call_named(
        &self,
        name: &str,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
        span: Span,
        local_bindings: HashSet<String>,
    ) -> Result<ConstantValue, EvalError> {
        let caller = self.modules.get(&self.current_path).ok_or_else(|| {
            EvalError::new(
                span,
                format!("cannot resolve compile-time function `{name}`"),
            )
        })?;
        let key = self
            .resolve_local(caller, name)
            .map_err(|error| EvalError::new(span, error.message))?;
        let (entry, module) = self.function_entry(caller, &key)?;
        let mut evaluator = Evaluator::new(self, caller);
        evaluator.frames.push(Frame {
            bindings: local_bindings,
            ..Frame::default()
        });
        evaluator.call_entry(key, entry, module, arguments, type_arguments, span)
    }
}

pub(crate) fn into_constant_error(error: EvalError) -> crate::annotations::ConstantEvaluationError {
    crate::annotations::ConstantEvaluationError::new_with_code(
        error.span,
        COMPILE_TIME_DIAGNOSTIC_CODE,
        error.message,
    )
}

// None means that a link short-circuited. A live link may itself produce undefined.
pub(crate) type ChainValue = Option<ConstantValue>;

pub(crate) fn chain_receiver(value: ChainValue, optional: bool) -> ChainValue {
    value.filter(|value| {
        !optional || !matches!(value, ConstantValue::Null | ConstantValue::Undefined)
    })
}

// Grouping ends propagation, but the grouped callee still needs to be evaluated.
pub(crate) fn callee_contains_optional_link(expression: &Expression) -> bool {
    match &strip_parenthesized(expression).kind {
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => *optional || callee_contains_optional_link(object),
        ExpressionKind::Call {
            callee, optional, ..
        } => *optional || callee_contains_optional_link(callee),
        _ => false,
    }
}

pub(crate) fn evaluate_call_arguments<'e, E>(
    arguments: &'e [CallArgument],
    mut evaluate: impl FnMut(&'e Expression) -> Result<ConstantValue, E>,
    invalid_spread: impl Fn(Span) -> E,
) -> Result<Vec<ConstantValue>, E> {
    let mut values = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => values.push(evaluate(expression)?),
            CallArgument::Spread(spread) => {
                let ConstantValue::Array(items) = evaluate(&spread.argument)? else {
                    return Err(invalid_spread(spread.span));
                };
                values.extend(items.snapshot().iter().cloned());
            }
        }
    }
    Ok(values)
}

fn namespace_callee(callee: &Expression) -> Option<(&Identifier, &str)> {
    let (object, name) = match &strip_parenthesized(callee).kind {
        ExpressionKind::Member {
            object, property, ..
        } => (object, property.name.as_str()),
        ExpressionKind::Index { object, index, .. } => {
            let ExpressionKind::StringLiteral(key) = &strip_parenthesized(index).kind else {
                return None;
            };
            (object, key.value.as_str())
        }
        _ => return None,
    };
    let ExpressionKind::Identifier(namespace) = &strip_parenthesized(object).kind else {
        return None;
    };
    Some((namespace, name))
}

pub(crate) fn strip_parenthesized(mut expression: &Expression) -> &Expression {
    while let ExpressionKind::Parenthesized(inner) = &expression.kind {
        expression = inner;
    }
    expression
}

fn index_statements<'a>(statements: &'a [Statement], state: &mut ModuleState<'a>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    index_statements(std::slice::from_ref(inner.as_ref()), state);
                }
                _ => {}
            },
            StatementKind::Function(function) => {
                index_function(function, state);
            }
            StatementKind::Variable(variable) if variable.kind == VariableKind::Const => {
                for declaration in &variable.declarations {
                    if let (Some(name), Some(initializer)) = (
                        declaration.pattern.as_identifier(),
                        &declaration.initializer,
                    ) {
                        state.constants.insert(name.name.clone(), initializer);
                    }
                }
            }
            StatementKind::Variable(_) => {}
            StatementKind::Enum(enum_declaration) => {
                state
                    .enums
                    .insert(enum_declaration.name.name.clone(), enum_declaration);
            }
            StatementKind::Namespace(namespace) => {
                index_statements(&namespace.body, state);
            }
            _ => {}
        }
    }
}

fn index_function<'a>(function: &'a FunctionDeclaration, state: &mut ModuleState<'a>) {
    let is_compile_time = function.annotations.iter().any(|annotation| {
        state.semantics.builtin_macro_for_annotation(annotation)
            == Some(crate::annotations::BuiltinMacro::Evaluation)
            && annotation.arguments.iter().any(|argument| {
                let AnnotationArgument::Expression(expression) = argument else {
                    return false;
                };
                state
                    .semantics
                    .std_enum_member(expression, crate::annotations::StdEnum::EvaluationTarget)
                    == Some("CompileTime")
            })
    });
    if !is_compile_time {
        return;
    }
    state
        .functions
        .insert(function.name.name.clone(), function.clone());
}

#[derive(Debug, Clone)]
pub(crate) struct EvalError {
    span: Span,
    message: String,
    completion: Option<Box<Completion>>,
}

impl EvalError {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
            completion: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum ScalarKey {
    Number(u64),
    BigInt(crate::bigint::BigInt),
    String(String),
    UnpairedString(Utf16String),
    Boolean(bool),
    Null,
    Undefined,
    Enum(String, String),
}

type EvaluationKey = (FunctionKey, Vec<ScalarKey>, Vec<TypeNode>);
type EvaluationCacheEntry = (EvaluationKey, ConstantValue);

enum Place<'a> {
    Binding(&'a Identifier),
    Element(EvalArray<ConstantValue>, usize),
}

struct Evaluator<'a, 'b> {
    context: &'b Context<'a>,
    module: &'b ModuleState<'a>,
    frames: Vec<Frame>,
    active: Vec<Option<EvaluationKey>>,
    active_constants: Vec<(PathBuf, String)>,
    cache: Vec<EvaluationCacheEntry>,
    constant_cache: Vec<((PathBuf, String), ConstantValue)>,
    budget: Budget,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    fn new(context: &'b Context<'a>, caller: &'b ModuleState<'a>) -> Self {
        Self {
            context,
            module: caller,
            frames: Vec::new(),
            active: Vec::new(),
            active_constants: Vec::new(),
            cache: Vec::new(),
            constant_cache: Vec::new(),
            budget: Budget {
                instructions: 0,
                values: 0,
            },
        }
    }

    fn evaluate_arguments(
        &mut self,
        arguments: &[CallArgument],
    ) -> Result<Vec<ConstantValue>, EvalError> {
        evaluate_call_arguments(
            arguments,
            |expr| self.evaluate_expression(expr),
            |span| EvalError::new(span, "compile-time spread arguments require an array"),
        )
    }

    fn call_entry(
        &mut self,
        key: FunctionKey,
        entry: &FunctionDeclaration,
        module: &'b ModuleState<'a>,
        arguments: &[CallArgument],
        type_arguments: &[TypeNode],
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        if entry.is_async || entry.is_generator {
            return Err(EvalError::new(
                span,
                "compile-time functions cannot be async or generators",
            ));
        }
        let values = self.evaluate_arguments(arguments)?;
        // A reference argument can be mutated, and a reference result can be a
        // fresh allocation. Memoize only calls with value-semantic inputs/results.
        let cache_key = values
            .iter()
            .map(scalar_key)
            .collect::<Option<Vec<_>>>()
            .map(|arguments| (key.clone(), arguments, type_arguments.to_vec()));
        if let Some(cache_key) = &cache_key {
            if let Some((_, value)) = self.cache.iter().find(|(cached, _)| cached == cache_key) {
                let value = value.clone();
                self.charge_result(&value, span)?;
                return Ok(value);
            }
            if self
                .active
                .iter()
                .flatten()
                .any(|active| active == cache_key)
            {
                return Err(EvalError::new(
                    span,
                    format!(
                        "compile-time recursive dependency cycle through `{}`",
                        function_key_name(&key)
                    ),
                ));
            }
        }
        if self.active.len() >= RECURSION_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation recursion budget exceeded",
            ));
        }
        self.active.push(cache_key.clone());
        let previous_module = std::mem::replace(&mut self.module, module);
        let previous_frames = std::mem::take(&mut self.frames);
        let result = (|| {
            let frame = self.bind_parameters(entry, &values, type_arguments)?;
            self.frames.push(frame);
            self.execute_block(&entry.body)
        })();
        self.frames = previous_frames;
        self.module = previous_module;
        self.active.pop();
        let value = match result? {
            Completion::Return(value) => value,
            Completion::Normal | Completion::Break | Completion::Continue => {
                ConstantValue::Undefined
            }
            Completion::MatchYield { span, .. } => {
                return Err(EvalError::new(
                    span,
                    "compile-time yield must belong to a match branch",
                ));
            }
        };
        self.charge_result(&value, span)?;
        if let Some(cache_key) = cache_key {
            if !matches!(
                value,
                ConstantValue::Array(_) | ConstantValue::Annotation { .. }
            ) {
                self.cache.push((cache_key, value.clone()));
            }
        }
        Ok(value)
    }

    fn bind_parameters(
        &mut self,
        entry: &FunctionDeclaration,
        values: &[ConstantValue],
        type_arguments: &[TypeNode],
    ) -> Result<Frame, EvalError> {
        let mut frame = Frame::default();
        for parameter in &entry.parameters {
            collect_binding_names(&parameter.pattern, &mut frame.bindings);
        }
        for (index, parameter) in entry.type_parameters.iter().enumerate() {
            frame.type_parameters.insert(parameter.name.name.clone());
            let value = type_arguments
                .get(index)
                .map(type_node_name)
                .unwrap_or_default();
            frame
                .values
                .insert(parameter.name.name.clone(), ConstantValue::String(value));
        }
        for (index, parameter) in entry.parameters.iter().enumerate() {
            self.frames.push(frame.clone());
            let value = if parameter.is_rest {
                ConstantValue::Array(values.get(index..).unwrap_or_default().to_vec().into())
            } else if let Some(value) = values
                .get(index)
                .filter(|value| !matches!(value, ConstantValue::Undefined))
            {
                value.clone()
            } else if let Some(default_value) = &parameter.default_value {
                let default_value = default_value.clone();
                match self.evaluate_expression(&default_value) {
                    Ok(value) => value,
                    Err(error) => {
                        self.frames.pop();
                        return Err(error);
                    }
                }
            } else {
                ConstantValue::Undefined
            };
            let mut evaluator = Some(&mut *self);
            let result = bind_pattern(&parameter.pattern, value, &mut frame.values, &mut evaluator);
            self.frames.pop();
            result?;
        }
        Ok(frame)
    }

    fn charge(&mut self, span: Span, amount: usize) -> Result<(), EvalError> {
        self.budget.instructions =
            self.budget
                .instructions
                .checked_add(amount)
                .ok_or_else(|| {
                    EvalError::new(span, "compile-time evaluation instruction budget exceeded")
                })?;
        if self.budget.instructions > INSTRUCTION_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation instruction budget exceeded",
            ));
        }
        Ok(())
    }

    fn charge_value(&mut self, value: &ConstantValue, span: Span) -> Result<(), EvalError> {
        self.charge_value_size(value_size(value), span)
    }

    fn charge_value_size(&mut self, size: usize, span: Span) -> Result<(), EvalError> {
        self.budget.values = self.budget.values.checked_add(size).ok_or_else(|| {
            EvalError::new(span, "compile-time evaluation memory budget exceeded")
        })?;
        if self.budget.values > VALUE_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation memory budget exceeded",
            ));
        }
        Ok(())
    }

    fn charge_result(&mut self, value: &ConstantValue, span: Span) -> Result<(), EvalError> {
        if value_size(value) > RESULT_SIZE_BUDGET {
            return Err(EvalError::new(
                span,
                "compile-time evaluation result-size budget exceeded",
            ));
        }
        Ok(())
    }

    fn execute_block(&mut self, block: &BlockStatement) -> Result<Completion, EvalError> {
        self.execute_block_with_tail(block, false)
    }

    fn execute_block_with_tail(
        &mut self,
        block: &BlockStatement,
        match_tail: bool,
    ) -> Result<Completion, EvalError> {
        self.frames.push(Frame {
            bindings: declared_value_bindings(&block.statements),
            ..Frame::default()
        });
        let result = self.execute_statements(&block.statements, match_tail);
        self.frames.pop();
        result
    }

    fn execute_statements(
        &mut self,
        statements: &[Statement],
        match_tail: bool,
    ) -> Result<Completion, EvalError> {
        for (index, statement) in statements.iter().enumerate() {
            if match_tail && index + 1 == statements.len() {
                if let Some(tail) = match_tail_expression(statement) {
                    self.charge(statement.span, 1)?;
                    return Ok(Completion::MatchYield {
                        value: self.evaluate_expression(tail)?,
                        span: tail.span,
                    });
                }
            }
            match self.execute_statement(statement)? {
                Completion::Normal => {}
                completion => return Ok(completion),
            }
        }
        Ok(Completion::Normal)
    }

    fn execute_statement(&mut self, statement: &Statement) -> Result<Completion, EvalError> {
        self.execute_statement_inner(statement)
            .or_else(|mut error| error.completion.take().map(|flow| *flow).ok_or(error))
    }

    fn execute_statement_inner(&mut self, statement: &Statement) -> Result<Completion, EvalError> {
        self.charge(statement.span, 1)?;
        match &statement.kind {
            StatementKind::Variable(variable) => {
                self.execute_variable_statement(variable)?;
                Ok(Completion::Normal)
            }
            StatementKind::Expression(expression) => {
                if let ExpressionKind::Yield(yield_expression) =
                    &strip_parenthesized(&expression.expression).kind
                {
                    return Ok(Completion::MatchYield {
                        value: self.evaluate_match_yield(yield_expression)?,
                        span: yield_expression.span,
                    });
                }
                if let ExpressionKind::Match(arm) =
                    &strip_parenthesized(&expression.expression).kind
                {
                    self.evaluate_match(arm)?;
                } else {
                    self.evaluate_expression(&expression.expression)?;
                }
                Ok(Completion::Normal)
            }
            StatementKind::Return(return_statement) => {
                let value = match &return_statement.argument {
                    Some(argument) => self.evaluate_expression(argument)?,
                    None => ConstantValue::Undefined,
                };
                Ok(Completion::Return(value))
            }
            StatementKind::If(if_statement) => {
                let condition = self.evaluate_expression(&if_statement.condition)?;
                if crate::annotations::constant_is_truthy(&condition) {
                    self.execute_statement(&if_statement.then_branch)
                } else if let Some(else_branch) = &if_statement.else_branch {
                    self.execute_statement(else_branch)
                } else {
                    Ok(Completion::Normal)
                }
            }
            StatementKind::Block(block) => self.execute_block(block),
            StatementKind::While(while_statement) => {
                let mut iterations = 0usize;
                while crate::annotations::constant_is_truthy(
                    &self.evaluate_expression(&while_statement.condition)?,
                ) {
                    iterations += 1;
                    if iterations > INSTRUCTION_BUDGET {
                        return Err(EvalError::new(
                            while_statement.span,
                            "compile-time evaluation instruction budget exceeded",
                        ));
                    }
                    match self.execute_statement(&while_statement.body)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        completion => return Ok(completion),
                    }
                }
                Ok(Completion::Normal)
            }
            StatementKind::DoWhile(do_while) => loop {
                match self.execute_statement(&do_while.body)? {
                    Completion::Normal | Completion::Continue => {}
                    Completion::Break => break Ok(Completion::Normal),
                    completion => break Ok(completion),
                }
                if !crate::annotations::constant_is_truthy(
                    &self.evaluate_expression(&do_while.condition)?,
                ) {
                    break Ok(Completion::Normal);
                }
            },
            StatementKind::For(for_statement) => {
                self.frames.push(Frame::default());
                let result = self.execute_for(for_statement);
                self.frames.pop();
                result
            }
            StatementKind::ForIn(for_in) => {
                let source = self.evaluate_expression(&for_in.expression)?;
                let keys =
                    iteration_keys(source.as_array(), source.string_units()).ok_or_else(|| {
                        EvalError::new(
                            for_in.expression.span,
                            "compile-time for-in requires an array or String",
                        )
                    })?;
                self.execute_for_each(
                    &for_in.binding,
                    &for_in.body,
                    keys.map(ConstantValue::String),
                )
            }
            StatementKind::ForOf(for_of) => {
                if for_of.is_await {
                    return Err(EvalError::new(
                        statement.span,
                        "compile-time functions cannot use await",
                    ));
                }
                let iterable = self.evaluate_expression(&for_of.expression)?;
                let elements = iteration_values(
                    iterable.as_array(),
                    iterable.string_units(),
                    ConstantValue::from_utf16_string,
                )
                .ok_or_else(|| {
                    EvalError::new(
                        for_of.expression.span,
                        "compile-time for-of requires an array or String",
                    )
                })?;
                self.execute_for_each(&for_of.binding, &for_of.body, elements)
            }
            StatementKind::Break(_) => Ok(Completion::Break),
            StatementKind::Continue(_) => Ok(Completion::Continue),
            StatementKind::Empty => Ok(Completion::Normal),
            StatementKind::Try(_)
            | StatementKind::Using(_)
            | StatementKind::Function(_)
            | StatementKind::Export(_)
            | StatementKind::Class(_)
            | StatementKind::Enum(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Namespace(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Import(_) => Err(EvalError::new(
                statement.span,
                "compile-time functions cannot execute this statement",
            )),
        }
    }

    fn execute_for_each(
        &mut self,
        binding: &ForEachBinding,
        body: &Statement,
        elements: impl Iterator<Item = ConstantValue>,
    ) -> Result<Completion, EvalError> {
        for element in elements {
            self.frames.push(Frame::default());
            let result = self
                .bind_for_each_binding(binding, element)
                .and_then(|()| self.execute_statement(body));
            self.frames.pop();
            match result? {
                Completion::Normal | Completion::Continue => {}
                Completion::Break => break,
                completion => return Ok(completion),
            }
        }
        Ok(Completion::Normal)
    }

    fn execute_for(&mut self, for_statement: &ForStatement) -> Result<Completion, EvalError> {
        match &for_statement.initializer {
            Some(ForInitializer::Variable(variable)) => {
                self.execute_variable_statement(variable)?;
            }
            Some(ForInitializer::Expression(expression)) => {
                self.evaluate_expression(expression)?;
            }
            None => {}
        }
        let mut iterations = 0usize;
        loop {
            if let Some(condition) = &for_statement.condition {
                if !crate::annotations::constant_is_truthy(&self.evaluate_expression(condition)?) {
                    break;
                }
            }
            iterations += 1;
            if iterations > INSTRUCTION_BUDGET {
                return Err(EvalError::new(
                    for_statement.span,
                    "compile-time evaluation instruction budget exceeded",
                ));
            }
            match self.execute_statement(&for_statement.body)? {
                Completion::Normal | Completion::Continue => {}
                Completion::Break => break,
                completion => return Ok(completion),
            }
            if let Some(update) = &for_statement.update {
                self.evaluate_expression(update)?;
            }
        }
        Ok(Completion::Normal)
    }

    fn execute_variable_statement(
        &mut self,
        variable: &VariableStatement,
    ) -> Result<(), EvalError> {
        let frame = self.frames.last_mut().ok_or_else(|| {
            EvalError::new(
                variable.span,
                "compile-time evaluation frame is unavailable",
            )
        })?;
        for declarator in &variable.declarations {
            collect_binding_names(&declarator.pattern, &mut frame.bindings);
        }
        for declarator in &variable.declarations {
            let value = match &declarator.initializer {
                Some(initializer) => self.evaluate_expression(initializer)?,
                None => ConstantValue::Undefined,
            };
            self.charge_value(&value, declarator.span)?;
            let mut frame_values = self
                .frames
                .last()
                .map(|frame| frame.values.clone())
                .unwrap_or_default();
            let mut evaluator = Some(&mut *self);
            bind_pattern(
                &declarator.pattern,
                value,
                &mut frame_values,
                &mut evaluator,
            )?;
            if let Some(frame) = self.frames.last_mut() {
                frame.values = frame_values;
            }
        }
        Ok(())
    }

    fn bind_for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        value: ConstantValue,
    ) -> Result<(), EvalError> {
        match binding {
            ForEachBinding::Variable(variable) => {
                let Some(declarator) = variable.declarations.first() else {
                    return Ok(());
                };
                self.charge_value(&value, declarator.span)?;
                let frame = self.frames.last_mut().ok_or_else(|| {
                    EvalError::new(
                        variable.span,
                        "compile-time evaluation frame is unavailable",
                    )
                })?;
                collect_binding_names(&declarator.pattern, &mut frame.bindings);
                let mut frame_values = frame.values.clone();
                let mut evaluator = Some(&mut *self);
                bind_pattern(
                    &declarator.pattern,
                    value,
                    &mut frame_values,
                    &mut evaluator,
                )?;
                if let Some(frame) = self.frames.last_mut() {
                    frame.values = frame_values;
                }
                Ok(())
            }
            ForEachBinding::Expression(expression) => self.assign_expression(expression, value),
        }
    }

    fn evaluate_expression(&mut self, expression: &Expression) -> Result<ConstantValue, EvalError> {
        let value = self
            .evaluate_chain(expression)?
            .unwrap_or(ConstantValue::Undefined);
        if matches!(value, ConstantValue::BigInt(_)) {
            self.charge_value(&value, expression.span)?;
        }
        Ok(value)
    }

    fn evaluate_chain(&mut self, expression: &Expression) -> Result<ChainValue, EvalError> {
        self.charge(expression.span, 1)?;
        let value = match &expression.kind {
            ExpressionKind::NumberLiteral(text) => parse_number(text, expression.span),
            ExpressionKind::BigIntLiteral(text) => parse_bigint(text, expression.span),
            ExpressionKind::StringLiteral(string) => {
                Ok(ConstantValue::String(string.value.clone()))
            }
            ExpressionKind::BooleanLiteral(value) => Ok(ConstantValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(ConstantValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(ConstantValue::Undefined),
            ExpressionKind::Parenthesized(inner) => self.evaluate_expression(inner),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_expression(inner)?;
                crate::evaluation::checked_cast(value, type_node, &self.module.cast_types, |name| {
                    self.frames
                        .iter()
                        .any(|frame| frame.type_parameters.contains(name))
                })
                .map_err(|message| EvalError::new(expression.span, message))
            }
            ExpressionKind::Identifier(identifier) => {
                self.lookup_identifier(identifier, expression.span)
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            match self.evaluate_expression(&spread.argument)? {
                                ConstantValue::Array(elements) => {
                                    values.extend(elements.snapshot().iter().cloned())
                                }
                                _ => {
                                    return Err(EvalError::new(
                                        spread.span,
                                        "compile-time array spread requires an array",
                                    ));
                                }
                            }
                        }
                        ArrayElement::Hole => values.push(ConstantValue::Undefined),
                    }
                }
                let value = ConstantValue::Array(values.into());
                self.charge_value(&value, expression.span)?;
                Ok(value)
            }
            ExpressionKind::Unary { operator, operand } => self.evaluate_unary(*operator, operand),
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.evaluate_binary(*operator, left, right, expression.span),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.evaluate_expression(condition)?;
                if crate::annotations::constant_is_truthy(&condition) {
                    self.evaluate_expression(when_true)
                } else {
                    self.evaluate_expression(when_false)
                }
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                let place = self.resolve_place(target)?;
                let current = if *operator == AssignmentOperator::Assign {
                    None
                } else {
                    Some(self.read_place(&place, target.span)?)
                };
                if let Some(current) = &current {
                    let short_circuit = match operator {
                        AssignmentOperator::LogicalAndAssign => {
                            !crate::annotations::constant_is_truthy(current)
                        }
                        AssignmentOperator::LogicalOrAssign => {
                            crate::annotations::constant_is_truthy(current)
                        }
                        AssignmentOperator::NullishAssign => {
                            !matches!(current, ConstantValue::Null | ConstantValue::Undefined)
                        }
                        _ => false,
                    };
                    if short_circuit {
                        return Ok(Some(current.clone()));
                    }
                }
                let value = self.evaluate_expression(value)?;
                let value = if *operator == AssignmentOperator::Assign {
                    value
                } else {
                    let Some(current) = current else {
                        return Err(EvalError::new(
                            expression.span,
                            "compile-time compound assignment is missing its current value",
                        ));
                    };
                    match operator {
                        AssignmentOperator::LogicalAndAssign
                        | AssignmentOperator::LogicalOrAssign
                        | AssignmentOperator::NullishAssign => value,
                        _ => self.apply_binary(
                            assignment_binary_operator(*operator),
                            current,
                            value,
                            expression.span,
                        )?,
                    }
                };
                self.write_place(place, value.clone(), target.span)?;
                Ok(value)
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let place = self.resolve_place(operand)?;
                let current = self.read_place(&place, operand.span)?;
                let delta = match operator {
                    UpdateOperator::Increment => 1,
                    UpdateOperator::Decrement => -1,
                };
                let value = match current {
                    ConstantValue::Number(value) => ConstantValue::Number(value + f64::from(delta)),
                    ConstantValue::BigInt(ref value) => ConstantValue::BigInt(
                        crate::bigint::bounded(value + delta)
                            .map_err(|message| EvalError::new(expression.span, message))?,
                    ),
                    _ => {
                        return Err(EvalError::new(
                            expression.span,
                            "compile-time update expressions require a Number or BigInt",
                        ));
                    }
                };
                self.write_place(place, value.clone(), operand.span)?;
                Ok(if *prefix { value } else { current })
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                optional,
                ..
            } => {
                return self.evaluate_call(
                    callee,
                    type_arguments,
                    arguments,
                    *optional,
                    expression.span,
                )
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(object) = chain_receiver(self.evaluate_chain(object)?, *optional) else {
                    return Ok(None);
                };
                let index = self.evaluate_expression(index)?;
                crate::annotations::evaluate_constant_index(&object, &index, expression.span)
                    .map_err(annotated_eval_error)
            }
            ExpressionKind::Template(template) => self.evaluate_template(template),
            ExpressionKind::Match(match_expression) => {
                self.evaluate_match(match_expression)?.ok_or_else(|| {
                    EvalError::new(
                        expression.span,
                        "compile-time match arm must produce a value",
                    )
                })
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => return self.evaluate_member(object, property, *optional, expression.span),
            ExpressionKind::Await(_)
            | ExpressionKind::Import(_)
            | ExpressionKind::New { .. }
            | ExpressionKind::This
            | ExpressionKind::Super
            | ExpressionKind::Arrow(_)
            | ExpressionKind::Function(_)
            | ExpressionKind::Class(_)
            | ExpressionKind::Quote(_)
            | ExpressionKind::Annotation(_)
            | ExpressionKind::InstanceOf { .. } => Err(EvalError::new(
                expression.span,
                "compile-time functions cannot use this expression",
            )),
            ExpressionKind::Yield(yield_expression) => Err(EvalError::new(
                yield_expression.span,
                "compile-time yield must be a match branch statement or result expression",
            )),
        }?;
        Ok(Some(value))
    }

    fn evaluate_call(
        &mut self,
        callee: &Expression,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, EvalError> {
        let conversion = self
            .module
            .semantics
            .prelude_callee(callee, |name| {
                self.has_frame_binding(name) || self.module.declares_value(name)
            })
            .and_then(ConstantConversion::from_std_name);
        if let Some(conversion) = conversion {
            let values = self.evaluate_arguments(arguments)?;
            let [value] = values.as_slice() else {
                return Err(EvalError::new(
                    span,
                    "compile-time conversions require exactly one argument",
                ));
            };
            return crate::annotations::apply_constant_conversion(conversion, value.clone(), span)
                .map(Some)
                .map_err(annotated_eval_error);
        }
        let (key, binding_module) = match self.resolve_call_target(callee, span) {
            Ok(target) => target,
            Err(error) if optional || callee_contains_optional_link(callee) => {
                if chain_receiver(self.evaluate_chain(callee)?, optional).is_none() {
                    return Ok(None);
                }
                self.evaluate_arguments(arguments)?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let (entry, module) = self.context.function_entry(binding_module, &key)?;
        self.call_entry(key, entry, module, arguments, type_arguments, span)
            .map(Some)
    }

    fn resolve_call_target(
        &self,
        callee: &Expression,
        span: Span,
    ) -> Result<(FunctionKey, &'b ModuleState<'a>), EvalError> {
        let invalid_callee = || {
            EvalError::new(
                span,
                "compile-time calls must target a named compile-time function or conversion",
            )
        };
        let (name, binding_module) = match &strip_parenthesized(callee).kind {
            ExpressionKind::Identifier(identifier) => {
                let module = self.binding_module(identifier).ok_or_else(invalid_callee)?;
                if identifier.quote_origin.is_none() && self.has_frame_binding(&identifier.name) {
                    return Err(EvalError::new(
                        span,
                        format!(
                            "compile-time binding `{}` is not a compile-time function",
                            identifier.name
                        ),
                    ));
                }
                (Cow::Borrowed(identifier.name.as_str()), module)
            }
            _ => {
                let (namespace, property) = namespace_callee(callee).ok_or_else(invalid_callee)?;
                let module = self.binding_module(namespace).ok_or_else(invalid_callee)?;
                if (namespace.quote_origin.is_none() && self.has_frame_binding(&namespace.name))
                    || module.declares_value(&namespace.name)
                    || !module.imports.namespaces.contains_key(&namespace.name)
                {
                    return Err(invalid_callee());
                }
                (Cow::Owned(format!("{}.{property}", namespace.name)), module)
            }
        };
        let key = self
            .context
            .resolve_local(binding_module, &name)
            .map_err(|error| EvalError::new(span, error.message))?;
        Ok((key, binding_module))
    }

    fn has_frame_binding(&self, name: &str) -> bool {
        self.frames
            .iter()
            .any(|frame| frame.values.contains_key(name) || frame.bindings.contains(name))
    }

    fn binding_module(&self, identifier: &Identifier) -> Option<&'b ModuleState<'a>> {
        match identifier.quote_origin.as_deref() {
            Some(origin) => self.context.quote_definition(origin),
            None => Some(self.module),
        }
    }

    fn lookup(&mut self, name: &str, span: Span) -> Result<ConstantValue, EvalError> {
        if let Some(value) = self.lookup_optional(name) {
            return Ok(value);
        }
        let module = self.module;
        if !self.has_frame_binding(name) {
            if let Some(initializer) = module.constants.get(name).copied() {
                return self.evaluate_module_constant(module, name, initializer);
            }
            if let Some((owner, name, initializer)) = module
                .imports
                .named
                .get(name)
                .filter(|import| !import.type_only && !module.declares_value(name))
                .and_then(|import| self.context.exported_constant(&import.export))
            {
                return self.evaluate_module_constant(owner, name, initializer);
            }
        }
        Err(EvalError::new(
            span,
            format!("unknown compile-time binding `{name}`"),
        ))
    }

    fn lookup_identifier(
        &mut self,
        identifier: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        let Some(origin) = identifier.quote_origin.as_deref() else {
            return self.lookup(&identifier.name, span);
        };
        let definition = self.binding_module(identifier).ok_or_else(|| {
            EvalError::new(
                origin.invocation,
                format!(
                    "cannot find quoted constant `{}` in its definition scope",
                    identifier.name
                ),
            )
        })?;
        let previous = std::mem::replace(&mut self.module, definition);
        let frames = std::mem::take(&mut self.frames);
        let result = self.lookup(&identifier.name, origin.invocation);
        self.frames = frames;
        self.module = previous;
        result
    }

    fn lookup_optional(&self, name: &str) -> Option<ConstantValue> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.values.get(name).cloned())
    }

    fn evaluate_module_constant(
        &mut self,
        module: &'b ModuleState<'a>,
        name: &str,
        initializer: &Expression,
    ) -> Result<ConstantValue, EvalError> {
        let key = (module.path.clone(), name.to_owned());
        if let Some(value) = self
            .constant_cache
            .iter()
            .find(|(cached_key, _)| cached_key == &key)
            .map(|(_, value)| value.clone())
        {
            return Ok(value);
        }
        if self.active_constants.contains(&key) {
            return Err(EvalError::new(
                initializer.span,
                format!("compile-time constant cycle through `{name}`"),
            ));
        }
        self.active_constants.push(key.clone());
        let previous_module = std::mem::replace(&mut self.module, module);
        let frames = std::mem::take(&mut self.frames);
        let result = self.evaluate_expression(initializer);
        self.frames = frames;
        self.module = previous_module;
        self.active_constants.pop();
        let mut value = result?;
        self.charge_value(&value, initializer.span)?;
        module.share_constant_array(name, initializer.span, &mut value);
        self.constant_cache.push((key, value.clone()));
        Ok(value)
    }

    fn assign_expression(
        &mut self,
        expression: &Expression,
        value: ConstantValue,
    ) -> Result<(), EvalError> {
        let place = self.resolve_place(expression)?;
        self.write_place(place, value, expression.span)
    }

    fn read_place(&mut self, place: &Place<'_>, span: Span) -> Result<ConstantValue, EvalError> {
        match place {
            Place::Binding(id) => self.lookup_identifier(id, span),
            Place::Element(array, index) => array
                .snapshot()
                .get(*index)
                .cloned()
                .ok_or_else(|| EvalError::new(span, "array index is out of bounds")),
        }
    }

    fn write_place(
        &mut self,
        place: Place<'_>,
        value: ConstantValue,
        span: Span,
    ) -> Result<(), EvalError> {
        match place {
            Place::Binding(id) => {
                for frame in self.frames.iter_mut().rev() {
                    if let Some(slot) = frame.values.get_mut(&id.name) {
                        *slot = value;
                        return Ok(());
                    }
                }
                Err(EvalError::new(
                    span,
                    format!("unknown compile-time binding `{}`", id.name),
                ))
            }
            Place::Element(array, index) => self
                .context
                .array_writes
                .borrow_mut()
                .set(&array, index, value)
                .map_err(|msg| EvalError::new(span, msg)),
        }
    }

    fn resolve_place<'e>(&mut self, expression: &'e Expression) -> Result<Place<'e>, EvalError> {
        let expression = strip_parenthesized(expression);
        match &expression.kind {
            ExpressionKind::Identifier(id) => Ok(Place::Binding(id)),
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    return Err(EvalError::new(
                        expression.span,
                        "compile-time optional indexing cannot be assigned",
                    ));
                }
                let object_value = self.evaluate_expression(object)?;
                let index_value = self.evaluate_expression(index)?;
                let index = crate::annotations::constant_index_value(&index_value, index.span)
                    .map_err(annotated_eval_error)?;
                match object_value {
                    ConstantValue::Array(elements) => {
                        if index >= elements.len() {
                            return Err(EvalError::new(
                                expression.span,
                                "annotation constant array index is out of bounds",
                            ));
                        }
                        Ok(Place::Element(elements, index))
                    }
                    value if value.is_string() => Err(EvalError::new(
                        expression.span,
                        "annotation constant String values are immutable and cannot be indexed for assignment",
                    )),
                    other => Err(EvalError::new(
                        expression.span,
                        format!(
                            "compile-time index assignment is not supported for `{}` values",
                            other.category()
                        ),
                    )),
                }
            }
            ExpressionKind::Member { .. } => Err(EvalError::new(
                expression.span,
                "compile-time member assignments are not supported; only identifiers and array indices are writable",
            )),
            _ => Err(EvalError::new(
                expression.span,
                "compile-time assignments only support identifiers and array indices",
            )),
        }
    }

    fn evaluate_unary(
        &mut self,
        operator: UnaryOperator,
        operand: &Expression,
    ) -> Result<ConstantValue, EvalError> {
        let value = self.evaluate_expression(operand)?;
        crate::annotations::apply_constant_unary(operator, value, operand.span)
            .map_err(annotated_eval_error)
    }

    fn evaluate_binary(
        &mut self,
        operator: BinaryOperator,
        left: &Expression,
        right: &Expression,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        let left_value = self.evaluate_expression(left)?;
        let left_truthy = crate::annotations::constant_is_truthy(&left_value);
        match operator {
            BinaryOperator::LogicalAnd if !left_truthy => return Ok(left_value),
            BinaryOperator::LogicalOr if left_truthy => return Ok(left_value),
            BinaryOperator::NullishCoalescing
                if !matches!(left_value, ConstantValue::Null | ConstantValue::Undefined) =>
            {
                return Ok(left_value);
            }
            _ => {}
        }
        let right_value = self.evaluate_expression(right)?;
        match operator {
            BinaryOperator::LogicalAnd
            | BinaryOperator::LogicalOr
            | BinaryOperator::NullishCoalescing => Ok(right_value),
            _ => self.apply_binary(operator, left_value, right_value, span),
        }
    }

    fn apply_binary(
        &mut self,
        operator: BinaryOperator,
        left: ConstantValue,
        right: ConstantValue,
        span: Span,
    ) -> Result<ConstantValue, EvalError> {
        match (operator, left, right) {
            (BinaryOperator::Add, ConstantValue::String(left), ConstantValue::String(right)) => {
                let size = left.len().saturating_add(right.len()).saturating_add(1);
                self.charge_value_size(size, span)?;
                Ok(ConstantValue::String(left + &right))
            }
            (operator, left, right) => {
                let value = crate::annotations::apply_constant_binary(operator, left, right, span)
                    .map_err(annotated_eval_error)?;
                if value.is_string() {
                    self.charge_value(&value, span)?;
                }
                Ok(value)
            }
        }
    }

    fn evaluate_template(
        &mut self,
        template: &TemplateLiteral,
    ) -> Result<ConstantValue, EvalError> {
        let mut value = Utf16String::default();
        for (index, quasi) in template.quasis.iter().enumerate() {
            crate::annotations::push_cooked_utf16_quasi(&mut value, &quasi.raw);
            if let Some(expression) = template.expressions.get(index) {
                let expression_value = self.evaluate_expression(expression)?;
                let Some(text) = crate::annotations::constant_to_string(&expression_value) else {
                    return Err(EvalError::new(
                        expression.span,
                        "compile-time template interpolation cannot convert the value to String",
                    ));
                };
                value.push_string(&text);
            }
        }
        let value = ConstantValue::from_utf16_string(value);
        self.charge_value(&value, template.span)?;
        Ok(value)
    }

    fn evaluate_match(
        &mut self,
        expression: &MatchExpression,
    ) -> Result<Option<ConstantValue>, EvalError> {
        let subject = self.evaluate_expression(&expression.subject)?;
        for arm in &expression.arms {
            let mut bindings = HashMap::new();
            if !self.match_pattern(&arm.pattern.kind, &subject, &mut bindings)? {
                continue;
            }
            if let Some(guard) = &arm.guard {
                self.frames.push(Frame {
                    values: bindings.clone(),
                    ..Frame::default()
                });
                let guard_value = self.evaluate_expression(guard);
                self.frames.pop();
                if !crate::annotations::constant_is_truthy(&guard_value?) {
                    continue;
                }
            }
            self.frames.push(Frame {
                values: bindings,
                ..Frame::default()
            });
            let result = match &arm.body {
                MatchArmBody::Expression(expression) => {
                    if let ExpressionKind::Yield(yield_expression) =
                        &strip_parenthesized(expression).kind
                    {
                        self.evaluate_match_yield(yield_expression)
                    } else {
                        self.evaluate_expression(expression)
                    }
                }
                .map(Some),
                MatchArmBody::Block(block) => {
                    self.execute_block_with_tail(block, true)
                        .and_then(|flow| match flow {
                            Completion::MatchYield { value, .. } => Ok(Some(value)),
                            Completion::Normal => Ok(None),
                            completion => Err(EvalError {
                                span: arm.span,
                                message: "match control flow escaped its statement".to_owned(),
                                completion: Some(Box::new(completion)),
                            }),
                        })
                }
            };
            self.frames.pop();
            return result;
        }
        Err(EvalError::new(
            expression.span,
            "compile-time match has no matching arm",
        ))
    }

    fn evaluate_match_yield(
        &mut self,
        expression: &YieldExpression,
    ) -> Result<ConstantValue, EvalError> {
        if expression.delegate {
            return Err(EvalError::new(
                expression.span,
                "compile-time match cannot delegate yield",
            ));
        }
        let value = match &expression.argument {
            Some(argument) => self.evaluate_expression(argument)?,
            None => ConstantValue::Undefined,
        };
        self.charge_value(&value, expression.span)?;
        Ok(value)
    }

    fn match_pattern(
        &mut self,
        pattern: &PatternKind,
        subject: &ConstantValue,
        bindings: &mut HashMap<String, ConstantValue>,
    ) -> Result<bool, EvalError> {
        match pattern {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(name) => {
                bindings.insert(name.name.clone(), subject.clone());
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(
                crate::annotations::constant_matches_pattern_literal(subject, literal),
            ),
            PatternKind::Or(patterns) => {
                for alternative in patterns {
                    let mut alternative_bindings = HashMap::new();
                    if self.match_pattern(&alternative.kind, subject, &mut alternative_bindings)? {
                        bindings.extend(alternative_bindings);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Array(array_pattern) => {
                let ConstantValue::Array(elements) = subject else {
                    return Ok(false);
                };
                let elements = elements.snapshot();
                let rest_position = array_pattern
                    .elements
                    .iter()
                    .position(|element| matches!(element.kind, PatternKind::Rest(_)));
                if let Some(rest_index) = rest_position {
                    if array_pattern
                        .elements
                        .iter()
                        .enumerate()
                        .any(|(index, element)| {
                            index != rest_index && matches!(element.kind, PatternKind::Rest(_))
                        })
                        || rest_index + 1 != array_pattern.elements.len()
                    {
                        return Err(EvalError::new(
                            array_pattern.span,
                            "compile-time array patterns allow one trailing rest pattern",
                        ));
                    }
                    if elements.len() < rest_index {
                        return Ok(false);
                    }
                    for (index, element) in array_pattern.elements.iter().enumerate() {
                        if index == rest_index {
                            let PatternKind::Rest(inner) = &element.kind else {
                                unreachable!("checked rest pattern position");
                            };
                            let rest = ConstantValue::Array(elements[rest_index..].to_vec().into());
                            if !self.match_pattern(&inner.kind, &rest, bindings)? {
                                return Ok(false);
                            }
                        } else if !self.match_pattern(&element.kind, &elements[index], bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                } else {
                    if elements.len() != array_pattern.elements.len() {
                        return Ok(false);
                    }
                    for (index, element) in array_pattern.elements.iter().enumerate() {
                        if !self.match_pattern(&element.kind, &elements[index], bindings)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
            }
            PatternKind::Rest(_) => Err(EvalError::new(
                arm_pattern_span(pattern),
                "a rest pattern is only valid inside an array pattern",
            )),
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let ConstantValue::Enum {
                    name: actual_name,
                    member: actual_member,
                } = subject
                else {
                    return Ok(false);
                };
                let scope = crate::annotations::nominal::DeclarationScope {
                    project: &self.context.linked,
                    path: &self.module.path,
                };
                if let Some(crate::project::LinkedType::Enum {
                    declaration,
                    canonical,
                }) = scope.lookup(&name.segments, name.span, true)
                {
                    return Ok(payload.is_none()
                        && *actual_name
                            == crate::annotations::nominal::enum_identity(
                                &canonical,
                                &declaration,
                            )
                        && crate::pattern_values::same_enum_member(
                            &declaration,
                            actual_member,
                            &member.name,
                        ));
                }
                let expected_name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if *actual_name != expected_name {
                    return Ok(false);
                }
                if actual_member != &member.name
                    && !self.module.enums.get(&expected_name).is_some_and(|decl| {
                        crate::pattern_values::same_enum_member(decl, actual_member, &member.name)
                    })
                {
                    return Ok(false);
                }
                if let Some(_expected_payload) = payload {
                    return Err(EvalError::new(
                        name.span,
                        "compile-time match does not support data-carrying enum variants",
                    ));
                }
                Ok(true)
            }
            PatternKind::SpecialConstant(name) => {
                Ok(matches!(subject, ConstantValue::Number(value)
                if crate::pattern_values::matches_special_number(&name.name, *value)))
            }
            PatternKind::Type { .. } => Err(EvalError::new(
                arm_pattern_span(pattern),
                "compile-time match does not support this pattern",
            )),
        }
    }

    fn evaluate_member(
        &mut self,
        object: &Expression,
        property: &Identifier,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, EvalError> {
        if let Some(path) = crate::annotations::nominal::member_path(object) {
            if path[0].quote_origin.is_some() || !self.has_frame_binding(&path[0].name) {
                let scope = crate::annotations::nominal::DeclarationScope {
                    project: &self.context.linked,
                    path: &self.module.path,
                };
                if let Some(crate::project::LinkedType::Enum {
                    declaration,
                    canonical,
                }) = scope.lookup(&path, object.span, true)
                {
                    return crate::annotations::nominal::enum_constant(
                        &declaration,
                        &canonical,
                        property,
                    )
                    .map(Some)
                    .map_err(annotated_eval_error);
                }
            }
        }
        let binding = match &strip_parenthesized(object).kind {
            ExpressionKind::Identifier(identifier)
                if identifier.quote_origin.is_some()
                    || !self.has_frame_binding(&identifier.name) =>
            {
                self.binding_module(identifier)
                    .map(|module| (identifier, module))
            }
            _ => None,
        };
        if let Some((identifier, module)) = binding {
            if !module.declares_value(&identifier.name) {
                if let Some((owner, name, initializer)) = self
                    .context
                    .namespace_export(module, &identifier.name, &property.name)
                    .and_then(|export| self.context.exported_constant(export))
                {
                    return self
                        .evaluate_module_constant(owner, name, initializer)
                        .map(Some);
                }
            }
        }
        let enum_binding = binding.and_then(|(identifier, module)| {
            module
                .enums
                .get(&identifier.name)
                .map(|declaration| (identifier, declaration))
        });
        let Some((identifier, enum_declaration)) = enum_binding else {
            let Some(value) = chain_receiver(self.evaluate_chain(object)?, optional) else {
                return Ok(None);
            };
            if property.name == "length" {
                return crate::annotations::evaluate_constant_length(value, span)
                    .map(Some)
                    .map_err(annotated_eval_error);
            }
            return Err(EvalError::new(
                property.span,
                format!(
                    "cannot read compile-time member `{}` of `{}`",
                    property.name,
                    value.category()
                ),
            ));
        };
        let member = enum_declaration
            .members
            .iter()
            .find(|member| member.name.name == property.name)
            .ok_or_else(|| {
                EvalError::new(
                    property.span,
                    format!(
                        "unknown enum member `{}.{}`",
                        identifier.name, property.name
                    ),
                )
            })?;
        if member.fields.is_some() || member.member_type.is_some() {
            return Err(EvalError::new(
                span,
                "compile-time evaluation cannot construct data-carrying or transparent enum members",
            ));
        }
        Ok(Some(ConstantValue::Enum {
            name: identifier.name.clone(),
            member: property.name.clone(),
        }))
    }
}

fn annotated_eval_error(error: crate::annotations::ConstantEvaluationError) -> EvalError {
    let message = error.message;
    EvalError::new(error.span, message)
}

pub(crate) fn match_tail_expression(statement: &Statement) -> Option<&Expression> {
    let StatementKind::Expression(expression) = &statement.kind else {
        return None;
    };
    (!expression.has_semicolon
        && !matches!(
            strip_parenthesized(&expression.expression).kind,
            ExpressionKind::Yield(_)
        ))
    .then_some(&expression.expression)
}

pub(crate) fn iteration_keys<T>(
    array: Option<&EvalArray<T>>,
    units: Option<impl Iterator<Item = u16>>,
) -> Option<impl Iterator<Item = String>> {
    let length = array.map(EvalArray::len).or_else(|| Some(units?.count()))?;
    Some((0..length).map(|index| index.to_string()))
}

fn assignment_binary_operator(operator: AssignmentOperator) -> BinaryOperator {
    match operator {
        AssignmentOperator::Assign => BinaryOperator::Equal,
        AssignmentOperator::AddAssign => BinaryOperator::Add,
        AssignmentOperator::SubtractAssign => BinaryOperator::Subtract,
        AssignmentOperator::MultiplyAssign => BinaryOperator::Multiply,
        AssignmentOperator::DivideAssign => BinaryOperator::Divide,
        AssignmentOperator::RemainderAssign => BinaryOperator::Remainder,
        AssignmentOperator::ExponentAssign => BinaryOperator::Exponent,
        AssignmentOperator::LogicalAndAssign => BinaryOperator::LogicalAnd,
        AssignmentOperator::LogicalOrAssign => BinaryOperator::LogicalOr,
        AssignmentOperator::NullishAssign => BinaryOperator::NullishCoalescing,
        AssignmentOperator::BitwiseAndAssign => BinaryOperator::BitwiseAnd,
        AssignmentOperator::BitwiseOrAssign => BinaryOperator::BitwiseOr,
        AssignmentOperator::BitwiseXorAssign => BinaryOperator::BitwiseXor,
        AssignmentOperator::ShiftLeftAssign => BinaryOperator::ShiftLeft,
        AssignmentOperator::ShiftRightAssign => BinaryOperator::ShiftRight,
        AssignmentOperator::UnsignedShiftRightAssign => BinaryOperator::UnsignedShiftRight,
    }
}

fn bind_pattern<'a>(
    pattern: &BindingPattern,
    value: ConstantValue,
    bindings: &mut HashMap<String, ConstantValue>,
    evaluator: &mut Option<&mut Evaluator<'a, '_>>,
) -> Result<(), EvalError> {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            bindings.insert(identifier.name.clone(), value);
            Ok(())
        }
        BindingPattern::Array(array) => {
            let ConstantValue::Array(values) = value else {
                return Err(EvalError::new(
                    pattern.span(),
                    "compile-time array bindings require an array value",
                ));
            };
            for (index, element) in array.elements.iter().enumerate() {
                let element_value = values
                    .snapshot()
                    .get(index)
                    .cloned()
                    .unwrap_or(ConstantValue::Undefined);
                match element {
                    crate::ast::ArrayBindingElement::Binding {
                        pattern,
                        default_value,
                        ..
                    } => {
                        if matches!(element_value, ConstantValue::Undefined) {
                            if let (Some(default_value), Some(evaluator)) =
                                (default_value, evaluator.as_deref_mut())
                            {
                                let value = evaluator.evaluate_expression(default_value)?;
                                let mut nested = Some(evaluator);
                                bind_pattern(pattern, value, bindings, &mut nested)?;
                            } else if let Some(default_value) = default_value {
                                bind_pattern(
                                    pattern,
                                    ConstantValue::String(default_value.span.start.to_string()),
                                    bindings,
                                    &mut None,
                                )?;
                            } else {
                                bind_pattern(pattern, element_value, bindings, evaluator)?;
                            }
                        } else {
                            bind_pattern(pattern, element_value, bindings, evaluator)?;
                        }
                    }
                    crate::ast::ArrayBindingElement::Rest(rest) => {
                        let rest_value = ConstantValue::Array(
                            values
                                .snapshot()
                                .get(index..)
                                .unwrap_or_default()
                                .to_vec()
                                .into(),
                        );
                        bind_pattern(&rest.pattern, rest_value, bindings, evaluator)?;
                    }
                    crate::ast::ArrayBindingElement::Hole(_) => {}
                }
            }
            Ok(())
        }
    }
}

fn parse_number(text: &str, span: Span) -> Result<ConstantValue, EvalError> {
    crate::annotations::parse_number_literal(text)
        .filter(|value| value.is_finite())
        .map(ConstantValue::Number)
        .ok_or_else(|| EvalError::new(span, "compile-time number literal is not finite"))
}

fn parse_bigint(text: &str, span: Span) -> Result<ConstantValue, EvalError> {
    crate::bigint::literal(text)
        .map(ConstantValue::BigInt)
        .map_err(|message| EvalError::new(span, message))
}

fn type_node_name(node: &TypeNode) -> String {
    match &node.kind {
        TypeNodeKind::Named { name, .. } => name.name.clone(),
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join("."),
        _ => String::new(),
    }
}

fn value_size(value: &ConstantValue) -> usize {
    fn shallow_size(value: &ConstantValue) -> usize {
        match value {
            ConstantValue::String(text) => 1 + text.len(),
            ConstantValue::UnpairedString(text) => 1 + std::mem::size_of_val(text.units()),
            ConstantValue::BigInt(integer) => 1 + integer.bits().div_ceil(8) as usize,
            _ => 1,
        }
    }

    let (first, owner) = match value {
        ConstantValue::Array(array) => (array.snapshot(), Some(array.id())),
        ConstantValue::Annotation { arguments, .. } => (arguments.as_slice().into(), None),
        value => return shallow_size(value),
    };
    let mut size = 1;
    let mut active = HashSet::new();
    active.extend(owner);
    let mut stack = vec![(first, 0, owner)];
    while let Some((values, index, owner)) = stack.last_mut() {
        let Some(value) = values.get(*index) else {
            if let Some(owner) = owner {
                active.remove(owner);
            }
            stack.pop();
            continue;
        };
        *index += 1;
        size += shallow_size(value);
        match value {
            ConstantValue::Array(array) if active.insert(array.id()) => {
                let children = (array.snapshot(), 0, Some(array.id()));
                stack.push(children);
            }
            ConstantValue::Annotation { arguments, .. } => {
                let children = (arguments.as_slice().into(), 0, None);
                stack.push(children);
            }
            _ => {}
        }
        if size > VALUE_BUDGET {
            break;
        }
    }
    size
}

fn scalar_key(value: &ConstantValue) -> Option<ScalarKey> {
    Some(match value {
        ConstantValue::Number(n) => ScalarKey::Number(n.to_bits()),
        ConstantValue::String(s) => ScalarKey::String(s.clone()),
        ConstantValue::UnpairedString(s) => ScalarKey::UnpairedString(s.clone()),
        ConstantValue::BigInt(n) => ScalarKey::BigInt(n.clone()),
        ConstantValue::Boolean(b) => ScalarKey::Boolean(*b),
        ConstantValue::Null => ScalarKey::Null,
        ConstantValue::Undefined => ScalarKey::Undefined,
        ConstantValue::Enum { name, member } => ScalarKey::Enum(name.clone(), member.clone()),
        ConstantValue::Array(_) | ConstantValue::Annotation { .. } => return None,
    })
}

fn function_key_name(key: &FunctionKey) -> &str {
    match key {
        FunctionKey::Local { name, .. } => name,
        FunctionKey::Namespace { local, .. } => local,
        FunctionKey::Module { local, .. } => local,
    }
}

fn arm_pattern_span(pattern: &PatternKind) -> Span {
    match pattern {
        PatternKind::Binding(identifier) => identifier.span,
        PatternKind::Literal(literal) => match literal {
            PatternLiteral::String(literal) => literal.span,
            _ => Span::empty(0),
        },
        PatternKind::SpecialConstant(identifier) => identifier.span,
        PatternKind::Type { binding, .. } => binding
            .as_ref()
            .map_or(Span::empty(0), |identifier| identifier.span),
        PatternKind::Or(patterns) => patterns
            .first()
            .map_or(Span::empty(0), |pattern| arm_pattern_span(&pattern.kind)),
        PatternKind::Array(pattern) => pattern.span,
        PatternKind::Enum { name, .. } => name.span,
        PatternKind::Rest(pattern) => arm_pattern_span(&pattern.kind),
        PatternKind::Wildcard | PatternKind::Hole => Span::empty(0),
    }
}
