//! Compile-time evaluation: 编译期上下文构造、导入常量和导出函数解析。

use super::*;
use errors::namespace_callee;
use evaluator::EvalError;
use evaluator::Evaluator;
use indexing::index_statements;
use model::{CalleeKind, Frame, FunctionKey, ModuleState};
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

    pub(crate) fn quote_definition(&self, origin: &QuoteOrigin) -> Option<&ModuleState<'a>> {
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

    pub(crate) fn constant_import<'b>(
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

    pub(crate) fn namespace_export<'b>(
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

    pub(crate) fn export_owner<'b>(
        &'b self,
        export: &'b LinkedExport,
    ) -> Option<(&'b ModuleState<'a>, &'b str)> {
        let (path, name) = export.origin.as_deref()?.rsplit_once("::")?;
        Some((self.modules.get(Path::new(path))?, name))
    }

    pub(crate) fn exported_constant<'b>(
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

    pub(crate) fn export_callee_kind(&self, export: &LinkedExport) -> Option<CalleeKind> {
        let LinkedValue::Functions(functions) = export.value.as_ref()? else {
            return Some(CalleeKind::Runtime);
        };
        let compile_time = functions
            .iter()
            .any(|function| self.function_owner(export, function).is_some());
        Some(if compile_time {
            CalleeKind::CompileTime
        } else {
            CalleeKind::Runtime
        })
    }

    pub(crate) fn resolve_local(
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

    pub(crate) fn resolve_exported_function<'b>(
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
        if let Some(LinkedValue::Functions(functions)) = &export.value {
            for function in functions {
                if let Some(owner) = self.function_owner(export, function) {
                    return Ok((owner, function));
                }
            }
            return Err(not_compile_time());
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

    pub(crate) fn function_entry<'b>(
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

    pub(crate) fn function_owner<'b>(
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
