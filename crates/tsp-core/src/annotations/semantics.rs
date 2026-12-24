//! Annotations: semantics.

use super::*;

#[derive(Debug, Clone, Default)]
pub(crate) struct AnnotationSemantics {
    pub(super) rules: HashMap<String, UserAnnotationRule>,
    pub(super) macros: HashSet<String>,
    pub(super) builtin_macros: HashMap<String, BuiltinMacro>,
    pub(super) meta_annotations: HashMap<String, MetaAnnotation>,
    pub(super) std_enums: HashMap<String, StdEnum>,
    pub(super) macro_context_imports: HashSet<String>,
    pub(super) ast_value_namespaces: HashSet<String>,
    pub(super) namespaces: HashMap<String, AnnotationNamespace>,
    pub(super) unresolved_relative_imports: HashSet<String>,
    pub(super) constant_imports: HashMap<String, ConstantImport>,
    pub(super) quote_project: Option<LinkedProject>,
    pub(super) module_path: std::path::PathBuf,
}

impl AnnotationSemantics {
    pub(crate) fn is_annotation_name(&self, name: &str) -> bool {
        self.rules.contains_key(name)
            || self.macros.contains(name)
            || self.builtin_macros.contains_key(name)
            || self.meta_annotations.contains_key(name)
    }

    pub(crate) fn from_source(
        source_file: &SourceFile,
        imports: Option<&LinkedImportEnvironment>,
    ) -> Self {
        let mut semantics = Self::default();
        if let Some(imports) = imports {
            semantics.quote_project = Some(imports.project.clone());
            semantics.module_path = imports.current.clone();
        }
        semantics.collect_constant_imports(&source_file.statements, imports);
        semantics.collect_import_bindings(&source_file.statements, imports);
        semantics.collect_local_declarations(
            &source_file.statements,
            &source_file.statements,
            imports,
            source_file.is_standard_library(),
        );
        semantics.collect_local_namespaces(
            &source_file.statements,
            &source_file.statements,
            imports,
        );
        semantics
    }

    pub(crate) fn prelude_callee(
        &self,
        callee: &Expression,
        is_shadowed: impl FnOnce(&str) -> bool,
    ) -> Option<&'static str> {
        let mut members = Vec::new();
        let root = callee_path(callee, &mut members)?;
        let name = root.name.as_str();
        if let Some(origin) = root.quote_origin.as_deref() {
            match origin.module {
                QuoteModule::Local => {}
                QuoteModule::Prelude => {
                    return if members.is_empty() {
                        std_prelude_value(name)
                    } else {
                        None
                    };
                }
                _ => return None,
            }
        }
        if is_shadowed(name) {
            return None;
        }
        match self.constant_imports.get(name) {
            Some(binding) => binding.resolve(&members),
            None if members.is_empty() => std_prelude_value(name),
            None => None,
        }
    }

    pub(super) fn collect_constant_imports(
        &mut self,
        statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            let StatementKind::Import(import) = &statement.kind else {
                continue;
            };
            if import.is_type_only {
                continue;
            }
            if let Some(namespace) = &import.namespace_import {
                let binding = if import.source.value == "std" {
                    ConstantImport::StdNamespace
                } else {
                    imports
                        .and_then(|imports| imports.namespaces.get(&namespace.name))
                        .filter(|binding| !binding.type_only)
                        .map_or(ConstantImport::Other, |binding| {
                            ConstantImport::from_linked_namespace(&binding.module.exports)
                        })
                };
                self.constant_imports
                    .insert(namespace.name.clone(), binding);
            }
            if let Some(default) = &import.default_import {
                self.insert_constant_import(&default.name, None, imports);
            }
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(local) = specifier
                    .local
                    .as_ref()
                    .or_else(|| specifier.imported.as_identifier())
                else {
                    continue;
                };
                let standard = (import.source.value == "std")
                    .then(|| stdlib::export("std", &module_export_name(&specifier.imported)))
                    .flatten()
                    .filter(|export| export.has_value())
                    .map(|export| export.name);
                self.insert_constant_import(&local.name, standard, imports);
            }
        }
    }

    pub(super) fn insert_constant_import(
        &mut self,
        local: &str,
        standard_name: Option<&'static str>,
        imports: Option<&LinkedImportEnvironment>,
    ) {
        let binding = standard_name
            .map(ConstantImport::Prelude)
            .or_else(|| {
                let binding = imports?
                    .named
                    .get(local)
                    .filter(|binding| !binding.type_only)?;
                ConstantImport::from_linked_export(&binding.export)
            })
            .unwrap_or(ConstantImport::Other);
        self.constant_imports.insert(local.to_owned(), binding);
    }

    pub(crate) fn builtin_macro_for_annotation(
        &self,
        annotation: &Annotation,
    ) -> Option<BuiltinMacro> {
        match self.resolve_annotation(&annotation.name) {
            AnnotationSymbol::BuiltinMacro(builtin) => Some(builtin),
            _ => None,
        }
    }

    pub(crate) fn macro_context_binding<'a>(&self, callee: &'a Expression) -> Option<&'a str> {
        let namespace_binding = |object: &'a Expression| {
            let ExpressionKind::Identifier(identifier) = &strip_parenthesized(object).kind else {
                return None;
            };
            self.ast_value_namespaces
                .contains(&identifier.name)
                .then_some(identifier.name.as_str())
        };
        match &strip_parenthesized(callee).kind {
            ExpressionKind::Identifier(identifier)
                if self.macro_context_imports.contains(&identifier.name) =>
            {
                Some(&identifier.name)
            }
            ExpressionKind::Member {
                object, property, ..
            } if property.name == "useMacroContext" => namespace_binding(object),
            ExpressionKind::Index { object, index, .. } if matches!(&strip_parenthesized(index).kind, ExpressionKind::StringLiteral(key) if key.value == "useMacroContext") => {
                namespace_binding(object)
            }
            _ => None,
        }
    }

    pub(crate) fn resolve_annotation(&self, name: &EntityName) -> AnnotationSymbol {
        let Some((first, rest)) = name.segments.split_first() else {
            return AnnotationSymbol::Unknown;
        };
        if let Some(origin) = first.quote_origin.as_deref() {
            match &origin.module {
                QuoteModule::Local => {}
                QuoteModule::Linked(path) => {
                    let binding = self
                        .quote_project
                        .as_ref()
                        .and_then(|project| project.quote_scope_binding(path, &first.name));
                    return Self::resolve_quoted_annotation(binding, rest);
                }
                QuoteModule::Prelude if first.name == "Diagnostic" && rest.is_empty() => {
                    return AnnotationSymbol::Diagnostic;
                }
                QuoteModule::Prelude | QuoteModule::Unlinked(_) | QuoteModule::CompileTimeOnly => {
                    return AnnotationSymbol::Unknown;
                }
            }
        }
        if rest.is_empty() {
            return self.resolve_simple_symbol(&first.name);
        }
        let Some(namespace) = self.namespaces.get(&first.name) else {
            return if self.unresolved_relative_imports.contains(&first.name) {
                AnnotationSymbol::External
            } else {
                AnnotationSymbol::Unknown
            };
        };
        let mut symbol = AnnotationSymbol::Namespace(namespace.clone());
        for segment in rest {
            let AnnotationSymbol::Namespace(namespace) = symbol else {
                return AnnotationSymbol::Unknown;
            };
            symbol = namespace.resolve_member(&segment.name);
        }
        symbol
    }

    pub(crate) fn resolve_quoted_annotation(
        binding: Option<LinkedQuoteBinding>,
        rest: &[Identifier],
    ) -> AnnotationSymbol {
        let mut symbol = match binding {
            Some(LinkedQuoteBinding::Named { import, .. }) if !import.type_only => {
                symbol_from_linked_export(&import.export)
            }
            Some(LinkedQuoteBinding::Namespace(import)) if !import.type_only => {
                AnnotationSymbol::Namespace(AnnotationNamespace::Project(LinkedNamespace {
                    members: import.module.exports.clone(),
                }))
            }
            Some(LinkedQuoteBinding::Standard {
                specifier,
                member,
                type_only: false,
            }) => {
                return match (specifier.as_str(), member.as_deref(), rest) {
                    ("std", Some(member), []) => std_annotation_symbol(member),
                    ("std", None, [member]) => std_annotation_symbol(&member.name),
                    ("std/ast", Some("Diagnostic"), []) => AnnotationSymbol::Diagnostic,
                    ("std/ast", None, [member]) if member.name == "Diagnostic" => {
                        AnnotationSymbol::Diagnostic
                    }
                    _ => AnnotationSymbol::Unknown,
                };
            }
            _ => return AnnotationSymbol::Unknown,
        };
        for segment in rest {
            let AnnotationSymbol::Namespace(namespace) = symbol else {
                return AnnotationSymbol::Unknown;
            };
            symbol = namespace.resolve_member(&segment.name);
        }
        symbol
    }

    pub(crate) fn std_enum_member<'a>(
        &self,
        expression: &'a Expression,
        expected: StdEnum,
    ) -> Option<&'a str> {
        let expression = strip_parenthesized(expression);
        let ExpressionKind::Member {
            object, property, ..
        } = &expression.kind
        else {
            return None;
        };
        matches!(
            self.resolve_expression_symbol(object),
            AnnotationSymbol::StdEnum(actual) if actual == expected
        )
        .then_some(property.name.as_str())
    }

    pub(super) fn resolve_simple_symbol(&self, name: &str) -> AnnotationSymbol {
        if let Some(rule) = self.rules.get(name) {
            return AnnotationSymbol::UserAnnotation(rule.clone());
        }
        if self.macros.contains(name) {
            return AnnotationSymbol::Macro;
        }
        if let Some(builtin) = self.builtin_macros.get(name) {
            return AnnotationSymbol::BuiltinMacro(*builtin);
        }
        if let Some(meta) = self.meta_annotations.get(name) {
            return AnnotationSymbol::MetaAnnotation(*meta);
        }
        if name == "Diagnostic" {
            return AnnotationSymbol::Diagnostic;
        }
        if self.unresolved_relative_imports.contains(name) {
            return AnnotationSymbol::External;
        }
        AnnotationSymbol::Unknown
    }

    pub(super) fn resolve_expression_symbol(&self, expression: &Expression) -> AnnotationSymbol {
        match &strip_parenthesized(expression).kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(origin) = identifier.quote_origin.as_deref() {
                    if let QuoteModule::Linked(path) = &origin.module {
                        let binding = self.quote_project.as_ref().and_then(|project| {
                            project.quote_scope_binding(path, &identifier.name)
                        });
                        return Self::resolve_quoted_annotation(binding, &[]);
                    }
                    if origin.module != QuoteModule::Local {
                        return AnnotationSymbol::Unknown;
                    }
                }
                self.std_enums
                    .get(&identifier.name)
                    .copied()
                    .map(AnnotationSymbol::StdEnum)
                    .or_else(|| {
                        self.namespaces
                            .get(&identifier.name)
                            .cloned()
                            .map(AnnotationSymbol::Namespace)
                    })
                    .unwrap_or(AnnotationSymbol::Unknown)
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let AnnotationSymbol::Namespace(namespace) = self.resolve_expression_symbol(object)
                else {
                    return AnnotationSymbol::Unknown;
                };
                namespace.resolve_member(&property.name)
            }
            _ => AnnotationSymbol::Unknown,
        }
    }

    pub(super) fn insert_linked_named_import(
        &mut self,
        local: &str,
        imports: &LinkedImportEnvironment,
    ) {
        if let Some(binding) = imports.named.get(local) {
            if !binding.type_only {
                self.insert_imported_symbol(
                    local.to_owned(),
                    symbol_from_linked_export(&binding.export),
                );
                return;
            }
        }
        self.unresolved_relative_imports.insert(local.to_owned());
    }

    pub(super) fn collect_import_bindings(
        &mut self,
        statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            if let StatementKind::Import(import) = &statement.kind {
                let specifier = import.source.value.as_str();
                match specifier {
                    "std" => {
                        if import.is_type_only {
                            continue;
                        }
                        if let Some(namespace) = &import.namespace_import {
                            self.namespaces
                                .insert(namespace.name.clone(), AnnotationNamespace::Std("std"));
                        }
                        for specifier in &import.named_imports {
                            if specifier.is_type_only {
                                continue;
                            }
                            let imported = module_export_name(&specifier.imported);
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            self.insert_imported_symbol(
                                local.name.clone(),
                                std_annotation_symbol(&imported),
                            );
                        }
                    }
                    "std/ast" => {
                        if let Some(namespace) = &import.namespace_import {
                            self.namespaces.insert(
                                namespace.name.clone(),
                                AnnotationNamespace::Std("std/ast"),
                            );
                            if !import.is_type_only {
                                self.ast_value_namespaces.insert(namespace.name.clone());
                            }
                        }
                        for specifier in &import.named_imports {
                            let imported = module_export_name(&specifier.imported);
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            if imported == "useMacroContext"
                                && !import.is_type_only
                                && !specifier.is_type_only
                            {
                                self.macro_context_imports.insert(local.name.clone());
                            }
                        }
                    }
                    _ if stdlib::is_std_specifier(specifier) => {}
                    _ => {
                        let Some(imports) = imports else {
                            if let Some(namespace) = &import.namespace_import {
                                self.unresolved_relative_imports
                                    .insert(namespace.name.clone());
                            }
                            if let Some(default) = &import.default_import {
                                self.unresolved_relative_imports
                                    .insert(default.name.clone());
                            }
                            for specifier in &import.named_imports {
                                let imported = module_export_name(&specifier.imported);
                                let local = specifier
                                    .local
                                    .as_ref()
                                    .map_or(imported, |local| local.name.clone());
                                self.unresolved_relative_imports.insert(local);
                            }
                            continue;
                        };
                        if let Some(default) = &import.default_import {
                            self.insert_linked_named_import(&default.name, imports);
                        }
                        if let Some(namespace) = &import.namespace_import {
                            if let Some(binding) = imports
                                .namespaces
                                .get(&namespace.name)
                                .filter(|binding| !binding.type_only)
                            {
                                self.namespaces.insert(
                                    namespace.name.clone(),
                                    AnnotationNamespace::Project(LinkedNamespace {
                                        members: binding.module.exports.clone(),
                                    }),
                                );
                            } else {
                                self.unresolved_relative_imports
                                    .insert(namespace.name.clone());
                            }
                        }
                        for specifier in &import.named_imports {
                            let Some(local) = specifier
                                .local
                                .as_ref()
                                .or_else(|| specifier.imported.as_identifier())
                            else {
                                continue;
                            };
                            self.insert_linked_named_import(&local.name, imports);
                        }
                    }
                }
            }
            for child in statement_child_statements(statement) {
                self.collect_import_bindings(std::slice::from_ref(child), imports);
            }
        }
    }

    pub(super) fn insert_imported_symbol(&mut self, name: String, symbol: AnnotationSymbol) {
        match symbol {
            AnnotationSymbol::UserAnnotation(rule) => {
                self.rules.insert(name, rule);
            }
            AnnotationSymbol::Macro => {
                self.macros.insert(name);
            }
            AnnotationSymbol::BuiltinMacro(builtin) => {
                self.builtin_macros.insert(name, builtin);
            }
            AnnotationSymbol::StdEnum(std_enum) => {
                self.std_enums.insert(name, std_enum);
            }
            AnnotationSymbol::MetaAnnotation(meta) => {
                self.meta_annotations.insert(name, meta);
            }
            AnnotationSymbol::Namespace(namespace) => {
                self.namespaces.insert(name, namespace);
            }
            AnnotationSymbol::Diagnostic
            | AnnotationSymbol::External
            | AnnotationSymbol::Unknown => {}
        }
    }

    pub(super) fn collect_local_declarations(
        &mut self,
        statements: &[Statement],
        root_statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
        standard_library: bool,
    ) {
        for statement in statements {
            match &statement.kind {
                StatementKind::Annotation(annotation) => {
                    self.rules.insert(
                        annotation.name.name.clone(),
                        annotation_rule_from_declaration(annotation, root_statements, imports),
                    );
                }
                StatementKind::Macro(macro_declaration) => {
                    let builtin = standard_library
                        .then(|| BuiltinMacro::std_declaration(&macro_declaration.name.name))
                        .flatten();
                    if let Some(builtin) = builtin {
                        self.builtin_macros
                            .insert(macro_declaration.name.name.clone(), builtin);
                    } else {
                        self.macros.insert(macro_declaration.name.name.clone());
                    }
                }
                _ => {}
            }
            for child in statement_child_statements(statement) {
                self.collect_local_declarations(
                    std::slice::from_ref(child),
                    root_statements,
                    imports,
                    standard_library,
                );
            }
        }
    }

    pub(super) fn collect_local_namespaces(
        &mut self,
        statements: &[Statement],
        root_statements: &[Statement],
        imports: Option<&LinkedImportEnvironment>,
    ) {
        for statement in statements {
            if let StatementKind::Namespace(namespace) = &statement.kind {
                let members =
                    collect_exported_namespace_symbols(&namespace.body, root_statements, imports);
                insert_local_namespace(&mut self.namespaces, &namespace.name.segments, members);
            }
        }
    }
}

pub(super) fn std_annotation_symbol(name: &str) -> AnnotationSymbol {
    let Some(export) = stdlib::export("std", name) else {
        return AnnotationSymbol::Unknown;
    };
    std_annotation_symbol_for_export(&export)
}

pub(super) fn std_annotation_symbol_for_export(export: &stdlib::StdExport) -> AnnotationSymbol {
    if let Some(builtin) = BuiltinMacro::from_std_identity(export.identity) {
        return AnnotationSymbol::BuiltinMacro(builtin);
    }
    if let Some(meta) = MetaAnnotation::from_std_identity(export.identity) {
        return AnnotationSymbol::MetaAnnotation(meta);
    }
    StdEnum::from_std_export(export.name)
        .map(AnnotationSymbol::StdEnum)
        .unwrap_or(AnnotationSymbol::Unknown)
}

pub(super) fn symbol_from_linked_export(export: &LinkedExport) -> AnnotationSymbol {
    let Some(value) = &export.value else {
        return AnnotationSymbol::Unknown;
    };
    if let Some(standard) = export.origin.as_deref().and_then(|identity| {
        stdlib::module_exports("std")?
            .iter()
            .find(|candidate| candidate.identity == identity)
    }) {
        return std_annotation_symbol_for_export(standard);
    }
    match value {
        LinkedValue::Annotation(annotation) => {
            AnnotationSymbol::UserAnnotation(annotation.rule.clone())
        }
        LinkedValue::Macro(_) => AnnotationSymbol::Macro,
        _ => match &export.namespace {
            Some(namespace) => {
                AnnotationSymbol::Namespace(AnnotationNamespace::Project(namespace.clone()))
            }
            None => AnnotationSymbol::Unknown,
        },
    }
}

pub(super) fn collect_exported_namespace_symbols(
    statements: &[Statement],
    root_statements: &[Statement],
    imports: Option<&LinkedImportEnvironment>,
) -> HashMap<String, AnnotationSymbol> {
    let mut symbols = HashMap::new();
    for statement in statements {
        let StatementKind::Export(export) = &statement.kind else {
            continue;
        };
        let declaration = match &export.kind {
            ExportKind::Declaration(declaration) => declaration.as_ref(),
            ExportKind::DefaultDeclaration(_)
            | ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => continue,
        };
        match &declaration.kind {
            StatementKind::Annotation(annotation) => {
                symbols.insert(
                    annotation.name.name.clone(),
                    AnnotationSymbol::UserAnnotation(annotation_rule_from_declaration(
                        annotation,
                        root_statements,
                        imports,
                    )),
                );
            }
            StatementKind::Macro(macro_declaration) => {
                symbols.insert(macro_declaration.name.name.clone(), AnnotationSymbol::Macro);
            }
            StatementKind::Namespace(namespace) => {
                symbols.insert(
                    namespace
                        .name
                        .segments
                        .last()
                        .map_or_else(String::new, |segment| segment.name.clone()),
                    AnnotationSymbol::Namespace(AnnotationNamespace::Local(
                        collect_exported_namespace_symbols(
                            &namespace.body,
                            root_statements,
                            imports,
                        ),
                    )),
                );
            }
            _ => {}
        }
    }
    symbols
}

pub(super) fn insert_local_namespace(
    namespaces: &mut HashMap<String, AnnotationNamespace>,
    segments: &[Identifier],
    members: HashMap<String, AnnotationSymbol>,
) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    if rest.is_empty() {
        namespaces.insert(first.name.clone(), AnnotationNamespace::Local(members));
        return;
    }
    let entry = namespaces
        .entry(first.name.clone())
        .or_insert_with(|| AnnotationNamespace::Local(HashMap::new()));
    let AnnotationNamespace::Local(existing) = entry else {
        return;
    };
    let mut nested = HashMap::new();
    insert_local_namespace(&mut nested, rest, members);
    for (name, namespace) in nested {
        existing.insert(name, AnnotationSymbol::Namespace(namespace));
    }
}

pub(super) fn strip_parenthesized(mut expression: &Expression) -> &Expression {
    while let ExpressionKind::Parenthesized(inner) = &expression.kind {
        expression = inner;
    }
    expression
}
