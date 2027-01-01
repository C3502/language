//! Top-level declaration collection, `@Implementation` validation, and target lookup.

use tsp_diagnostics::{Diagnostic, Span};
use tsp_pkg::{directory_of, is_relative_specifier, normalize_path};
use tsp_syntax::ast::{
    Annotation, BindingPattern, ClassDeclaration, Declaration, EnumDeclaration, ExportModifier,
    Expr, ExprKind, FunctionDeclaration, Ident, InterfaceDeclaration, LiteralKind,
    MacroDeclaration, ModuleItem, NamespaceDeclaration, SourceFile, StmtKind, TypeNode,
    VariableKind,
};
use tsp_syntax::visit::{self, Visitor};

use crate::module_graph::ModuleId;
use crate::symbol::SymbolId;
use crate::{NameAnalysis, ScopeId};

use super::{ImplementationLink, Linker};

impl Linker<'_> {
    // ------------------------------------------------------------------
    // Pass 1: `@Implementation` usage and argument validation
    // ------------------------------------------------------------------

    pub(super) fn report_invalid_usages(&mut self) {
        let modules: Vec<(std::sync::Arc<SourceFile>, bool)> = self
            .analysis
            .modules
            .iter()
            .map(|module| {
                (
                    std::sync::Arc::clone(&module.ast),
                    module.is_declaration_file,
                )
            })
            .collect();
        for (ast, is_declaration_file) in &modules {
            let mut visitor = UsageVisitor {
                linker: self,
                is_declaration_file: *is_declaration_file,
            };
            visit::walk_source_file(&mut visitor, ast);
        }
    }

    fn validate_arguments(&mut self, annotation: &Annotation) {
        let Some(arguments) = &annotation.arguments else {
            self.error(
                "E5001",
                "`@Implementation` expects 1 or 2 arguments: `path` and an optional `symbol`",
                annotation.span,
                "missing `@Implementation` arguments",
            );
            return;
        };
        if arguments.is_empty() || arguments.len() > 2 {
            self.error(
                "E5001",
                format!(
                    "`@Implementation` expects 1 or 2 arguments, found {}",
                    arguments.len()
                ),
                annotation.span,
                "invalid `@Implementation` arguments",
            );
            return;
        }
        for (index, argument) in arguments.iter().enumerate() {
            let expected = if index == 0 { "path" } else { "symbol" };
            let expr = match argument.as_expr() {
                Some(expr) if !argument.is_spread() => expr,
                _ => {
                    self.error(
                        "E5002",
                        format!(
                            "`@Implementation` {expected} must be a compile-time string literal"
                        ),
                        argument.span(),
                        "not a string literal",
                    );
                    continue;
                }
            };
            if string_literal(expr).is_none() {
                self.error(
                    "E5002",
                    format!("`@Implementation` {expected} must be a compile-time string literal"),
                    expr.span,
                    "not a string literal",
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // Pass 2: link construction
    // ------------------------------------------------------------------

    pub(super) fn build_links(&mut self) {
        let modules: Vec<ModuleId> = self
            .analysis
            .modules
            .iter()
            .filter(|module| module.is_declaration_file && !module.is_stdlib)
            .map(|module| module.id)
            .collect();
        for module in modules {
            let ast = self.analysis.modules.module(module).ast.clone();
            let decls = collect_top_level_decls(self.analysis, module, &ast);
            for decl in decls {
                self.link_declaration(&decl);
            }
        }
    }

    fn link_declaration(&mut self, decl: &TopLevelDecl<'_>) {
        let mut explicit_annotations = decl
            .annotations
            .iter()
            .filter(|annotation| self.is_implementation_annotation(annotation));
        if let Some(annotation) = explicit_annotations.next() {
            if let Some(duplicate) = explicit_annotations.next() {
                self.error(
                    "E5003",
                    "`@Implementation` may only be applied once to a declaration",
                    duplicate.span,
                    "duplicate `@Implementation`",
                );
            }
            let Some(spec) = explicit_spec(annotation) else {
                // Argument diagnostics were already reported in pass 1.
                return;
            };
            self.link_explicit(decl, &spec);
            return;
        }
        let Some(target_module) = self
            .analysis
            .modules
            .default_implementation_module(decl.module)
        else {
            // Pure external contract: no implementation to link or validate.
            return;
        };
        let target_name = decl.name.clone();
        self.link_to(decl, target_module, &target_name, false, None);
    }

    fn link_explicit(&mut self, decl: &TopLevelDecl<'_>, spec: &ExplicitSpec) {
        let Some(target_module) = self
            .analysis
            .modules
            .implementation_module_by_path(decl.module, &spec.path)
        else {
            if !self.has_path_diagnostic(spec.path_span) {
                let message = format!(
                    "cannot resolve implementation module `{}` referenced by `@Implementation`",
                    spec.path
                );
                if self.missing_target_is_a_warning(decl.module, &spec.path) {
                    self.warning(message, spec.path_span, "implementation module not found");
                } else {
                    self.error(
                        "E5004",
                        message,
                        spec.path_span,
                        "implementation module not found",
                    );
                }
            }
            return;
        };
        let target_name = spec.symbol.clone().unwrap_or_else(|| decl.name.clone());
        self.link_to(decl, target_module, &target_name, true, Some(spec));
    }

    fn missing_target_is_a_warning(&self, decl_module: ModuleId, path: &str) -> bool {
        if !is_relative_specifier(path) {
            return false;
        }
        let base = directory_of(&self.analysis.modules.module(decl_module).path);
        !normalize_path(&base, path).ends_with(".d.tsp")
    }

    fn has_path_diagnostic(&self, span: Span) -> bool {
        let matches_span = |diagnostic: &Diagnostic| {
            diagnostic
                .labels
                .iter()
                .any(|label| label.is_primary && label.span == span)
        };
        self.analysis
            .modules
            .diagnostics
            .iter()
            .chain(self.checked.diagnostics.iter())
            .any(matches_span)
    }

    fn link_to(
        &mut self,
        decl: &TopLevelDecl<'_>,
        target_module: ModuleId,
        target_name: &str,
        explicit: bool,
        spec: Option<&ExplicitSpec>,
    ) {
        let Some(target_symbol) = lookup_target_symbol(self.analysis, target_module, target_name)
        else {
            if required_link_kind(&decl.kind) {
                let message = match spec {
                    Some(spec) => format!(
                        "`@Implementation` target `{}` has no declaration named `{target_name}`",
                        spec.path
                    ),
                    None => format!(
                        "no implementation declaration named `{target_name}` found in `{}`",
                        self.analysis.modules.module(target_module).path
                    ),
                };
                self.error(
                    "E5005",
                    message,
                    decl.decl_span,
                    "missing implementation declaration",
                );
            }
            return;
        };
        let Some(target_span) = self.check_declaration(decl, target_symbol) else {
            return;
        };
        let target_module = self.analysis.symbols.symbol(target_symbol).module;
        self.checked.implementation_links.push(ImplementationLink {
            decl_module: decl.module,
            decl_symbol: decl.symbol,
            decl_span: decl.decl_span,
            target_module,
            target_symbol,
            target_span,
            explicit,
        });
    }
}

struct UsageVisitor<'l, 'a> {
    linker: &'l mut Linker<'a>,
    is_declaration_file: bool,
}

impl<'a> Visitor<'a> for UsageVisitor<'_, '_> {
    fn visit_decorator(&mut self, annotation: &'a Annotation) {
        if self.linker.is_implementation_annotation(annotation) {
            if self.is_declaration_file {
                self.linker.validate_arguments(annotation);
            } else {
                self.linker.error(
                    "E5000",
                    "@Implementation is only allowed in .d.tsp declaration files",
                    annotation.span,
                    "@Implementation is only allowed in .d.tsp declaration files",
                );
            }
        }
        visit::walk_decorator(self, annotation);
    }
}

pub(super) struct TopLevelDecl<'a> {
    pub(super) module: ModuleId,
    pub(super) symbol: SymbolId,
    pub(super) name: String,
    pub(super) decl_span: Span,
    pub(super) annotations: Vec<&'a Annotation>,
    pub(super) kind: DeclKind<'a>,
}

pub(super) enum DeclKind<'a> {
    Function(&'a FunctionDeclaration),
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
    Enum(&'a EnumDeclaration),
    Namespace(&'a NamespaceDeclaration),
    Macro(&'a MacroDeclaration),
    Annotation,
    TypeAlias,
    TypeBlock,
    Variable {
        kind: VariableKind,
        ty: Option<&'a TypeNode>,
    },
    Default,
}

struct ExplicitSpec {
    path: String,
    path_span: Span,
    symbol: Option<String>,
}

fn explicit_spec(annotation: &Annotation) -> Option<ExplicitSpec> {
    let arguments = annotation.arguments.as_ref()?;
    if arguments.is_empty() || arguments.len() > 2 {
        return None;
    }
    let path_argument = &arguments[0];
    let path_expr = path_argument.as_expr()?;
    if path_argument.is_spread() {
        return None;
    }
    let path = decode_literal_expr(path_expr)?;
    let symbol = match arguments.get(1) {
        Some(argument) => {
            if argument.is_spread() {
                return None;
            }
            Some(decode_literal_expr(argument.as_expr()?)?)
        }
        None => None,
    };
    Some(ExplicitSpec {
        path,
        path_span: path_expr.span,
        symbol,
    })
}

fn decode_literal_expr(expr: &Expr) -> Option<String> {
    string_literal(expr).map(tsp_syntax::decode_string_literal)
}

fn string_literal(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Literal(literal) => match &literal.kind {
            LiteralKind::String(raw) => Some(raw.as_str()),
            _ => None,
        },
        ExprKind::Paren(inner) => string_literal(inner),
        _ => None,
    }
}

fn required_link_kind(kind: &DeclKind<'_>) -> bool {
    match kind {
        DeclKind::Function(_)
        | DeclKind::Class(_)
        | DeclKind::Interface(_)
        | DeclKind::Enum(_)
        | DeclKind::Namespace(_)
        | DeclKind::Macro(_) => true,
        DeclKind::Variable { kind, .. } => {
            matches!(kind, VariableKind::Const | VariableKind::Let)
        }
        DeclKind::Annotation | DeclKind::TypeAlias | DeclKind::TypeBlock | DeclKind::Default => {
            false
        }
    }
}

fn collect_top_level_decls<'a>(
    analysis: &NameAnalysis,
    module: ModuleId,
    ast: &'a SourceFile,
) -> Vec<TopLevelDecl<'a>> {
    let module_scope = analysis.module_scopes.get(&module).copied();
    let mut decls = Vec::new();
    for item in &ast.items {
        match item {
            ModuleItem::Statement(statement) => match &statement.kind {
                StmtKind::Decl(declaration) => {
                    let mut annotations: Vec<&Annotation> = statement.annotations.iter().collect();
                    annotations.extend(declaration_annotations(declaration));
                    match declaration.as_ref() {
                        Declaration::Class(class) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                class.name.as_ref(),
                                class.export == ExportModifier::ExportDefault,
                                class.span,
                                annotations,
                                DeclKind::Class(class),
                            );
                        }
                        Declaration::Interface(interface) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                Some(&interface.name),
                                false,
                                interface.span,
                                annotations,
                                DeclKind::Interface(interface),
                            );
                        }
                        Declaration::Enum(enumeration) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                Some(&enumeration.name),
                                false,
                                enumeration.span,
                                annotations,
                                DeclKind::Enum(enumeration),
                            );
                        }
                        Declaration::TypeBlock(type_block) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                Some(&type_block.name),
                                false,
                                type_block.span,
                                annotations,
                                DeclKind::TypeBlock,
                            );
                        }
                        Declaration::Function(function) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                function.name.as_ref(),
                                function.export == ExportModifier::ExportDefault,
                                function.span,
                                annotations,
                                DeclKind::Function(function),
                            );
                        }
                        Declaration::Namespace(namespace) => {
                            let first = namespace.name.parts.first();
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                first,
                                false,
                                namespace.span,
                                annotations,
                                DeclKind::Namespace(namespace),
                            );
                        }
                        Declaration::Annotation(annotation_decl) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                Some(&annotation_decl.name),
                                false,
                                annotation_decl.span,
                                annotations,
                                DeclKind::Annotation,
                            );
                        }
                        Declaration::Macro(macro_decl) => {
                            push_named_decl(
                                analysis,
                                module,
                                module_scope,
                                &mut decls,
                                Some(&macro_decl.name),
                                false,
                                macro_decl.span,
                                annotations,
                                DeclKind::Macro(macro_decl),
                            );
                        }
                        Declaration::Effect(_) | Declaration::DeclareGlobal(_) => {}
                    }
                }
                StmtKind::Variable(variable) => {
                    let annotations: Vec<&Annotation> = statement.annotations.iter().collect();
                    let mut idents = Vec::new();
                    binding_idents(&variable.pattern, &mut idents);
                    for ident in idents {
                        let Some(symbol) = analysis.span_refs.get(&ident.span).copied() else {
                            continue;
                        };
                        decls.push(TopLevelDecl {
                            module,
                            symbol,
                            name: ident.name.clone(),
                            decl_span: ident.span,
                            annotations: annotations.clone(),
                            kind: DeclKind::Variable {
                                kind: variable.kind,
                                ty: variable.ty.as_deref(),
                            },
                        });
                    }
                }
                StmtKind::TypeAlias(alias) => {
                    if let Some(symbol) = analysis.span_refs.get(&alias.name.span).copied() {
                        decls.push(TopLevelDecl {
                            module,
                            symbol,
                            name: alias.name.name.clone(),
                            decl_span: alias.name.span,
                            annotations: statement.annotations.iter().collect(),
                            kind: DeclKind::TypeAlias,
                        });
                    }
                }
                _ => {}
            },
            ModuleItem::ExportDefault(default) => {
                // `export default <expr>` owns a synthetic default binding in
                // addition to any named local referenced by the expression.
                // Link that exported binding itself so declaration consumers
                // resolve through the implementation's `default` export.
                if let Some(symbol) = default_export_symbol(analysis, module) {
                    decls.push(TopLevelDecl {
                        module,
                        symbol,
                        name: "default".to_string(),
                        decl_span: default.span,
                        annotations: default.annotations.iter().collect(),
                        kind: DeclKind::Default,
                    });
                }
            }
            ModuleItem::Import(_) | ModuleItem::Export(_) => {}
        }
    }
    decls
}

#[allow(clippy::too_many_arguments)]
fn push_named_decl<'a>(
    analysis: &NameAnalysis,
    module: ModuleId,
    module_scope: Option<ScopeId>,
    decls: &mut Vec<TopLevelDecl<'a>>,
    name: Option<&Ident>,
    is_default: bool,
    fallback_span: Span,
    annotations: Vec<&'a Annotation>,
    kind: DeclKind<'a>,
) {
    if let Some(name) = name {
        let symbol = analysis.span_refs.get(&name.span).copied().or_else(|| {
            module_scope.and_then(|scope| {
                analysis
                    .symbols
                    .lookup_value_in_scope(scope, &name.name)
                    .or_else(|| analysis.symbols.lookup_type_in_scope(scope, &name.name))
            })
        });
        if let Some(symbol) = symbol {
            decls.push(TopLevelDecl {
                module,
                symbol,
                name: name.name.clone(),
                decl_span: name.span,
                annotations,
                kind,
            });
        }
    } else if is_default {
        if let Some(symbol) = default_export_symbol(analysis, module) {
            decls.push(TopLevelDecl {
                module,
                symbol,
                name: "default".to_string(),
                decl_span: fallback_span,
                annotations,
                kind,
            });
        }
    }
}

fn default_export_symbol(analysis: &NameAnalysis, module: ModuleId) -> Option<SymbolId> {
    let target = analysis.symbols.module_exports(module)?.default?;
    target.value.or(target.ty)
}

fn lookup_target_symbol(analysis: &NameAnalysis, module: ModuleId, name: &str) -> Option<SymbolId> {
    if let Some(exports) = analysis.symbols.module_exports(module) {
        if name == "default" {
            if let Some(target) = exports.default {
                if let Some(symbol) = target.value.or(target.ty) {
                    return Some(symbol);
                }
            }
        } else if let Some(target) = exports.named.get(name) {
            if let Some(symbol) = target.value.or(target.ty) {
                return Some(symbol);
            }
        }
    }
    let scope = *analysis.module_scopes.get(&module)?;
    analysis
        .symbols
        .lookup_value_in_scope(scope, name)
        .or_else(|| analysis.symbols.lookup_type_in_scope(scope, name))
}

pub(super) fn target_functions<'a>(
    analysis: &NameAnalysis,
    ast: &'a SourceFile,
    target_symbol: SymbolId,
) -> Vec<&'a FunctionDeclaration> {
    let mut functions = Vec::new();
    for item in &ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            continue;
        };
        let Declaration::Function(function) = declaration.as_ref() else {
            continue;
        };
        match &function.name {
            Some(name) => {
                if analysis.span_refs.get(&name.span).copied() == Some(target_symbol) {
                    functions.push(function);
                }
            }
            None if analysis.symbols.symbol(target_symbol).name == "default" => {
                functions.push(function);
            }
            None => {}
        }
    }
    functions
}

pub(super) fn target_macro<'a>(
    analysis: &NameAnalysis,
    ast: &'a SourceFile,
    target_symbol: SymbolId,
) -> Option<&'a MacroDeclaration> {
    for item in &ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            continue;
        };
        let Declaration::Macro(macro_declaration) = declaration.as_ref() else {
            continue;
        };
        if analysis
            .span_refs
            .get(&macro_declaration.name.span)
            .copied()
            == Some(target_symbol)
        {
            return Some(macro_declaration);
        }
    }
    None
}

pub(super) fn target_variable_type<'a>(
    analysis: &NameAnalysis,
    ast: &'a SourceFile,
    target_symbol: SymbolId,
) -> Option<&'a TypeNode> {
    for item in &ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Variable(variable) = &statement.kind else {
            continue;
        };
        let mut idents = Vec::new();
        binding_idents(&variable.pattern, &mut idents);
        if idents
            .iter()
            .any(|ident| analysis.span_refs.get(&ident.span).copied() == Some(target_symbol))
        {
            return variable.ty.as_deref();
        }
    }
    None
}

fn binding_idents<'a>(pattern: &'a BindingPattern, out: &mut Vec<&'a Ident>) {
    match pattern {
        BindingPattern::Ident { name, .. } => out.push(name),
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                binding_idents(element, out);
            }
            if let Some(rest) = rest {
                binding_idents(rest, out);
            }
        }
    }
}

fn declaration_annotations(declaration: &Declaration) -> &[Annotation] {
    match declaration {
        Declaration::Class(declaration) => &declaration.annotations,
        Declaration::Interface(declaration) => &declaration.annotations,
        Declaration::Effect(declaration) => &declaration.annotations,
        Declaration::Enum(declaration) => &declaration.annotations,
        Declaration::TypeBlock(declaration) => &declaration.annotations,
        Declaration::Function(declaration) => &declaration.annotations,
        Declaration::Namespace(declaration) => &declaration.annotations,
        Declaration::Annotation(declaration) => &declaration.annotations,
        Declaration::Macro(declaration) => &declaration.annotations,
        Declaration::DeclareGlobal(_) => &[],
    }
}
