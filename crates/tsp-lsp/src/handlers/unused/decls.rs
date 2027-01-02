use tsp_diagnostics::Span;
use tsp_sema::module_graph::LoadedModule;
use tsp_sema::SemanticModel;
use tsp_syntax::ast::{AccessModifier, ArrowFnParams, ClassMember, Expr, ExprKind, VariableKind};
use tsp_syntax::visit::{self, Visitor};

use super::exemptions::ExemptionInfo;
use super::{
    is_in_inactive, is_underscore_name, raw_symbol_target, symbol_is_exported, Candidate, SpanKey,
    CATEGORY_MEMBER_FIELD, CATEGORY_MEMBER_GETTER, CATEGORY_MEMBER_METHOD, CATEGORY_MEMBER_SETTER,
};
use crate::handlers::ast_index::{DeclKind, ModuleIndex};

fn candidate_name(raw_text: &str, span: Span, namespace: bool) -> Option<String> {
    let text = raw_text.get(span.start as usize..span.end as usize)?;
    if text.is_empty() || text.contains(char::is_whitespace) || (!namespace && text.contains('.')) {
        return None;
    }
    Some(text.to_string())
}

pub(super) fn collect_candidate_declarations(
    model: &SemanticModel,
    raw_text: &str,
    module: &LoadedModule,
    index: &ModuleIndex<'_>,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for entry in &index.decls {
        if is_in_inactive(entry.name_span, &module.inactive_regions) {
            continue;
        }
        match &entry.kind {
            DeclKind::Class(class) if class.name.is_none() => continue,
            DeclKind::Function(function) if function.name.is_none() => continue,
            _ => {}
        }
        let Some(name) = candidate_name(
            raw_text,
            entry.name_span,
            matches!(entry.kind, DeclKind::Namespace(_)),
        ) else {
            continue;
        };
        match &entry.kind {
            DeclKind::Class(_)
            | DeclKind::Interface(_)
            | DeclKind::Effect(_)
            | DeclKind::Enum(_)
            | DeclKind::TypeBlock(_)
            | DeclKind::Function(_)
            | DeclKind::Namespace(_)
            | DeclKind::Annotation(_)
            | DeclKind::Macro(_)
            | DeclKind::TypeAlias(_) => {
                if exemptions.exported_spans.contains(&entry.name_span)
                    || exemptions.macro_annotated_spans.contains(&entry.name_span)
                    || symbol_is_exported(model, entry.name_span)
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-declaration",
                    entry.name_span,
                    entry.full_span,
                    true,
                );
            }
            DeclKind::Variable { kind, .. } => {
                if *kind == VariableKind::Using
                    || is_underscore_name(&name)
                    || exemptions.exported_spans.contains(&entry.name_span)
                    || exemptions.macro_annotated_spans.contains(&entry.name_span)
                    || exemptions.provide_spans.contains(&entry.name_span)
                    || symbol_is_exported(model, entry.name_span)
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-variable",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::Parameter { param } => {
                if is_underscore_name(&name)
                    || exemptions.parameters.contains(&param.span)
                    || param.access.is_some()
                    || param.is_readonly
                {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::PatternBinding {
                is_catch_param,
                is_match_param,
                ..
            } => {
                if is_underscore_name(&name) || exemptions.parameters.contains(&entry.full_span) {
                    continue;
                }
                let code = if *is_catch_param || *is_match_param {
                    "unused-parameter"
                } else {
                    "unused-variable"
                };
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    code,
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::ResumeBinding => {
                if is_underscore_name(&name) || exemptions.parameters.contains(&entry.full_span) {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::TypeParameter { .. } => {
                if is_underscore_name(&name) {
                    continue;
                }
                add_symbol_candidate(
                    model,
                    raw_text,
                    out,
                    "unused-type-parameter",
                    entry.name_span,
                    entry.full_span,
                    false,
                );
            }
            DeclKind::ClassMember { member, .. } => {
                let (access, category) = match member {
                    ClassMember::Field { access, .. } => (*access, CATEGORY_MEMBER_FIELD),
                    ClassMember::Method { access, .. } => (*access, CATEGORY_MEMBER_METHOD),
                    ClassMember::Getter { access, .. } => (*access, CATEGORY_MEMBER_GETTER),
                    ClassMember::Setter { access, .. } => (*access, CATEGORY_MEMBER_SETTER),
                    ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => (None, 0),
                };
                if access != Some(AccessModifier::Private) || category == 0 {
                    continue;
                }
                let Some(symbol) = model.symbol_at_exact_span(entry.name_span) else {
                    continue;
                };
                out.push(Candidate {
                    code: "unused-member",
                    name: name.clone(),
                    name_span: entry.name_span,
                    message: format!("private member `{name}` is never used"),
                    full_span: entry.full_span,
                    symbol,
                    target: SpanKey {
                        path: module.path.clone(),
                        start: entry.name_span.start,
                        end: entry.name_span.end,
                    },
                    group: Some((symbol, category)),
                    self_filter: true,
                });
            }
            DeclKind::EnumMember { .. }
            | DeclKind::EffectOperation { .. }
            | DeclKind::InterfaceMember { .. } => {}
        }
    }

    // A shorthand arrow parameter (`x => x`) has no Parameter AST node and is
    // therefore not represented in the shared declaration index.
    let mut arrows = ArrowParameterCollector {
        model,
        raw_text,
        out,
    };
    arrows.visit_source_file(&module.ast);
}

fn add_symbol_candidate(
    model: &SemanticModel,
    raw_text: &str,
    out: &mut Vec<Candidate>,
    code: &'static str,
    name_span: Span,
    full_span: Span,
    self_filter: bool,
) {
    let Some(name) = candidate_name(raw_text, name_span, false) else {
        return;
    };
    let Some(symbol) = model.symbol_at_exact_span(name_span) else {
        return;
    };
    let Some(target) = raw_symbol_target(model, symbol) else {
        return;
    };
    let category = match code {
        "unused-declaration" => 1,
        "unused-variable" => 2,
        "unused-parameter" => 3,
        "unused-type-parameter" => 4,
        _ => return,
    };
    let message = match code {
        "unused-declaration" | "unused-variable" => {
            format!("`{name}` is declared but never used")
        }
        "unused-parameter" => format!("parameter `{name}` is never used"),
        "unused-type-parameter" => format!("type parameter `{name}` is never used"),
        _ => format!("`{name}` is never used"),
    };
    out.push(Candidate {
        code,
        name: name.clone(),
        name_span,
        message,
        full_span,
        symbol,
        target,
        group: Some((symbol, category)),
        self_filter,
    });
}

struct ArrowParameterCollector<'a> {
    model: &'a SemanticModel,
    raw_text: &'a str,
    out: &'a mut Vec<Candidate>,
}

impl<'a> Visitor<'a> for ArrowParameterCollector<'_> {
    fn visit_expr(&mut self, node: &'a Expr) {
        if let ExprKind::ArrowFunction(arrow) = &node.kind {
            if let ArrowFnParams::Ident(ident) = &arrow.params {
                let name = ident.name.as_str();
                if !name.is_empty() && !is_underscore_name(name) {
                    add_symbol_candidate(
                        self.model,
                        self.raw_text,
                        self.out,
                        "unused-parameter",
                        ident.span,
                        arrow.span,
                        false,
                    );
                }
            }
        }
        visit::walk_expr(self, node);
    }
}
