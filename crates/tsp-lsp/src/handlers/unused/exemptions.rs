use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_sema::{SemanticModel, SymbolKind};
use tsp_syntax::ast::{
    Annotation, ClassDeclaration, ClassMember, Declaration, EnumBody, InterfaceMember, SourceFile,
    Statement, StmtKind,
};
use tsp_syntax::visit::{self, Visitor};

use super::exports::ScopeExportedCollector;
use crate::handlers::ast_index::{binding_idents, DeclKind, ModuleIndexCache};

pub(super) struct ExemptionInfo {
    pub(super) ambient_spans: Vec<Span>,
    pub(super) exported_spans: HashSet<Span>,
    pub(super) local_export_names: HashMap<String, HashSet<String>>,
    pub(super) macro_annotated_spans: HashSet<Span>,
    pub(super) provide_spans: HashSet<Span>,
    pub(super) parameters: HashSet<Span>,
}

impl ExemptionInfo {
    pub(super) fn collect(
        model: &SemanticModel,
        cache: &ModuleIndexCache,
        ast: &SourceFile,
    ) -> Self {
        let mut exported = ScopeExportedCollector::new(model);
        exported.collect_module_items(&ast.items, "", false);
        let provide = ProvideSpans::collect(model, ast);
        let parameters = ParamExemptions::collect(model, cache, ast);
        let macro_annotated = MacroAnnotatedSpans::collect(model, ast);
        Self {
            ambient_spans: exported.ambient_spans,
            exported_spans: exported.exported_spans,
            local_export_names: exported.local_export_names,
            macro_annotated_spans: macro_annotated.spans,
            provide_spans: provide.spans,
            parameters: parameters.parameters,
        }
    }
}

/// Declarations annotated with a user-defined macro are consumed by macro
/// expansion; the macro may rewrite or emit references that plain name
/// resolution cannot see, so they are never treated as dead declarations.
struct MacroAnnotatedSpans {
    spans: HashSet<Span>,
}

impl MacroAnnotatedSpans {
    fn collect(model: &SemanticModel, ast: &SourceFile) -> Self {
        let mut collector = MacroAnnotatedCollector {
            model,
            spans: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            spans: collector.spans,
        }
    }
}

struct MacroAnnotatedCollector<'a> {
    model: &'a SemanticModel,
    spans: HashSet<Span>,
}

impl<'a> Visitor<'a> for MacroAnnotatedCollector<'_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if has_user_macro_annotation(self.model, &node.annotations) {
            match &node.kind {
                StmtKind::Variable(variable) => {
                    self.spans.extend(
                        binding_idents(&variable.pattern)
                            .into_iter()
                            .map(|ident| ident.span),
                    );
                }
                StmtKind::TypeAlias(alias) => {
                    self.spans.insert(alias.name.span);
                }
                _ => {}
            }
        }
        visit::walk_statement(self, node);
    }

    fn visit_declaration(&mut self, node: &'a Declaration) {
        let (annotations, name_span): (&[Annotation], Option<Span>) = match node {
            Declaration::Class(item) => (&item.annotations, item.name.as_ref().map(|n| n.span)),
            Declaration::Function(item) => (&item.annotations, item.name.as_ref().map(|n| n.span)),
            Declaration::Interface(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Effect(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Enum(item) => (&item.annotations, Some(item.name.span)),
            Declaration::TypeBlock(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Annotation(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Macro(item) => (&item.annotations, Some(item.name.span)),
            Declaration::Namespace(item) => (
                &item.annotations,
                item.name.parts.first().map(|part| part.span),
            ),
            Declaration::DeclareGlobal(_) => (&[], None),
        };
        if let Some(span) = name_span {
            if has_user_macro_annotation(self.model, annotations) {
                self.spans.insert(span);
            }
        }
        visit::walk_declaration(self, node);
    }
}

fn has_user_macro_annotation(model: &SemanticModel, annotations: &[Annotation]) -> bool {
    let analysis = model.analysis();
    annotations.iter().any(|annotation| {
        let Some(symbol) = analysis.span_refs.get(&annotation.name.span).copied() else {
            return false;
        };
        let info = analysis.symbols.symbol(symbol);
        info.kind == SymbolKind::Macro && !analysis.modules.module(info.module).is_stdlib
    })
}

struct ProvideSpans {
    spans: HashSet<Span>,
}

impl ProvideSpans {
    fn collect(model: &SemanticModel, ast: &SourceFile) -> Self {
        let mut collector = ProvideCollector {
            model,
            spans: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            spans: collector.spans,
        }
    }
}

struct ProvideCollector<'a> {
    model: &'a SemanticModel,
    spans: HashSet<Span>,
}

impl<'a> Visitor<'a> for ProvideCollector<'_> {
    fn visit_statement(&mut self, node: &'a Statement) {
        if let StmtKind::Variable(variable) = &node.kind {
            if node
                .annotations
                .iter()
                .any(|annotation| self.model.is_std_macro_annotation(annotation, "Provide"))
            {
                self.spans.extend(
                    binding_idents(&variable.pattern)
                        .into_iter()
                        .map(|ident| ident.span),
                );
            }
        }
        visit::walk_statement(self, node);
    }
}

struct ParamExemptions {
    parameters: HashSet<Span>,
}

impl ParamExemptions {
    fn collect(model: &SemanticModel, cache: &ModuleIndexCache, ast: &SourceFile) -> Self {
        let mut collector = ParamExemptionCollector {
            model,
            cache,
            parameters: HashSet::new(),
        };
        collector.visit_source_file(ast);
        Self {
            parameters: collector.parameters,
        }
    }
}

struct ParamExemptionCollector<'a> {
    model: &'a SemanticModel,
    cache: &'a ModuleIndexCache,
    parameters: HashSet<Span>,
}

impl ParamExemptionCollector<'_> {
    fn exempt_params(&mut self, params: &[tsp_syntax::ast::Parameter]) {
        self.parameters
            .extend(params.iter().map(|parameter| parameter.span));
    }

    fn exempt_class(&mut self, class: &ClassDeclaration, members: &[ClassMember]) {
        let overrides = class_override_names(self.model, self.cache, class);
        for member in members {
            match member {
                ClassMember::Method {
                    name,
                    params,
                    body,
                    is_abstract,
                    ..
                } => {
                    if body.is_none() || *is_abstract || overrides.contains(name.name.as_str()) {
                        self.exempt_params(params);
                    }
                }
                ClassMember::Setter {
                    name,
                    param,
                    body,
                    is_abstract,
                    ..
                } => {
                    if body.is_none() || *is_abstract || overrides.contains(name.name.as_str()) {
                        self.parameters.insert(param.span);
                    }
                }
                ClassMember::Constructor { params, body, .. } => {
                    if body.is_none() {
                        self.exempt_params(params);
                    } else {
                        for param in params {
                            if param.access.is_some() || param.is_readonly {
                                self.parameters.insert(param.span);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'a> Visitor<'a> for ParamExemptionCollector<'_> {
    fn visit_declaration(&mut self, node: &'a Declaration) {
        match node {
            Declaration::Function(function) if function.body.is_none() => {
                self.exempt_params(&function.params);
            }
            Declaration::Macro(macro_decl) if macro_decl.body.is_none() => {
                self.exempt_params(&macro_decl.params);
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method { params, body, .. } => {
                            if body.is_none() {
                                self.exempt_params(params);
                            }
                        }
                        InterfaceMember::Setter { param, body, .. } => {
                            if body.is_none() {
                                self.parameters.insert(param.span);
                            }
                        }
                        InterfaceMember::CallSignature { params, .. }
                        | InterfaceMember::ConstructSignature { params, .. } => {
                            self.exempt_params(params);
                        }
                        _ => {}
                    }
                }
            }
            Declaration::Effect(effect) => {
                for operation in &effect.operations {
                    self.exempt_params(&operation.params);
                }
            }
            Declaration::Enum(enumeration) => {
                if let EnumBody::Tagged(members) = &enumeration.body {
                    for member in members {
                        self.exempt_params(&member.params);
                    }
                }
            }
            Declaration::Annotation(annotation) => {
                if let Some(params) = &annotation.constructor_params {
                    self.exempt_params(params);
                }
            }
            Declaration::Class(class) => self.exempt_class(class, &class.members),
            _ => {}
        }
        visit::walk_declaration(self, node);
    }
}

fn class_override_names(
    model: &SemanticModel,
    cache: &ModuleIndexCache,
    class: &ClassDeclaration,
) -> HashSet<String> {
    let mut names = HashSet::new();
    let Some(class_name) = &class.name else {
        return names;
    };
    let Some(class_symbol) = model.symbol_at_exact_span(class_name.span) else {
        return names;
    };
    for ancestor in model.nominal_hierarchy(class_symbol).into_iter().skip(1) {
        let info = model.symbols().symbol(ancestor);
        let Some(module) = model
            .modules()
            .iter()
            .find(|module| module.id == info.module)
        else {
            continue;
        };
        let index = cache.get(module.source_id, &module.ast);
        let Some(entry) = index.decl_by_span(info.decl_span) else {
            continue;
        };
        match entry.kind {
            DeclKind::Class(class) => {
                for member in &class.members {
                    match member {
                        ClassMember::Method { name, .. } | ClassMember::Setter { name, .. } => {
                            names.insert(name.name.clone());
                        }
                        _ => {}
                    }
                }
            }
            DeclKind::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method { name, .. }
                        | InterfaceMember::Setter { name, .. } => {
                            names.insert(name.name.clone());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    names
}
