//! Formatting for functions, nominal declarations, variables, and parameters.

use tsp_syntax::ast::{
    Annotation, AnnotationDeclaration, ClassDeclaration, ConstantEnumMember, EffectDeclaration,
    EnumConstantValue, EnumDeclaration, FunctionDeclaration, InterfaceDeclaration,
    MacroDeclaration, NamespaceDeclaration, Parameter, TaggedEnumMember, TypeAliasStmt,
    TypeDeclaration, TypeParameter, VariableKind,
};

use crate::handlers::ast_index::EnumMemberRef;

use super::{
    declaration_annotation_prefix, param_text, params_text, params_text_with_forward, return_text,
    slice_span, type_params_text, type_text, ReturnDisplay,
};

/// Formats a function declaration.
#[allow(clippy::too_many_arguments)]
pub fn function_signature(
    decl: &FunctionDeclaration,
    name: &str,
    owner_namespace: Option<&str>,
    source: &str,
    inferred_return: Option<&str>,
    inject_lines: &[String],
    throws_lines: &[String],
    forward_params: &[usize],
) -> String {
    let inject =
        declaration_annotation_prefix(&decl.annotations, source, inject_lines, throws_lines);
    let type_params = type_params_text(&decl.type_params, source);
    let params = params_text_with_forward(&decl.params, source, forward_params);
    let ret = return_text(
        ReturnDisplay {
            return_type: decl.return_type.as_ref(),
            is_async: decl.is_async,
            inferred: inferred_return,
            with_effects: &decl.with_effects,
        },
        source,
    );
    if let Some(namespace) = owner_namespace {
        return format!("{inject}(method) {namespace}.{name}{type_params}{params}{ret}");
    }
    let mut prefix = String::new();
    if decl.is_async {
        prefix.push_str("async ");
    }
    prefix.push_str("function");
    if decl.is_generator {
        prefix.push('*');
    }
    format!("{inject}{prefix} {name}{type_params}{params}{ret}")
}

pub fn class_signature(decl: &ClassDeclaration, source: &str) -> String {
    let name = decl
        .name
        .as_ref()
        .map(|name| name.name.as_str())
        .unwrap_or("default");
    // Class declarations never carry a construction contract on their head.
    // Even if an invalid source still contains `@Inject`, hover stays focused
    // on the class declaration itself.
    let annotations: Vec<Annotation> = decl
        .annotations
        .iter()
        .filter(|annotation| {
            !annotation
                .name
                .parts
                .last()
                .is_some_and(|part| part.name == "Inject")
        })
        .cloned()
        .collect();
    let mut text = declaration_annotation_prefix(&annotations, source, &[], &[]);
    if decl.is_abstract {
        text.push_str("abstract ");
    }
    text.push_str("class ");
    text.push_str(name);
    text.push_str(&type_params_text(&decl.type_params, source));
    if let Some(extends) = &decl.extends {
        text.push_str(" extends ");
        text.push_str(&slice_span(source, extends.span.start, extends.span.end));
    }
    if !decl.implements.is_empty() {
        let parts: Vec<String> = decl
            .implements
            .iter()
            .map(|ty| type_text(ty, source))
            .collect();
        text.push_str(" implements ");
        text.push_str(&parts.join(", "));
    }
    text
}

/// Formats a class constructor hover signature with its resolved capability
/// contract.
#[allow(clippy::too_many_arguments)]
pub fn constructor_signature(
    owner: &str,
    annotations: &[Annotation],
    type_params: &[TypeParameter],
    params: &[Parameter],
    source: &str,
    inject_lines: &[String],
    throws_lines: &[String],
    forward_params: &[usize],
) -> String {
    let inject = declaration_annotation_prefix(annotations, source, inject_lines, throws_lines);
    format!(
        "{inject}(constructor) {owner}.constructor{}{}",
        type_params_text(type_params, source),
        params_text_with_forward(params, source, forward_params)
    )
}

/// Formats an interface declaration line.
pub fn interface_signature(decl: &InterfaceDeclaration, source: &str) -> String {
    let mut text = declaration_annotation_prefix(&decl.annotations, source, &[], &[]);
    text.push_str(&format!(
        "interface {}{}",
        decl.name.name,
        type_params_text(&decl.type_params, source)
    ));
    if !decl.extends.is_empty() {
        let parts: Vec<String> = decl
            .extends
            .iter()
            .map(|ty| type_text(ty, source))
            .collect();
        text.push_str(" extends ");
        text.push_str(&parts.join(", "));
    }
    text
}

/// Formats an `effect` declaration line.
pub fn effect_signature(decl: &EffectDeclaration, source: &str) -> String {
    let mut text = format!(
        "effect {}{}",
        decl.name.name,
        type_params_text(&decl.type_params, source)
    );
    if !decl.extends.is_empty() {
        let parts: Vec<String> = decl
            .extends
            .iter()
            .map(|extends| slice_span(source, extends.span.start, extends.span.end))
            .collect();
        text.push_str(" extends ");
        text.push_str(&parts.join(", "));
    }
    text
}

/// Formats an enum declaration line.
pub fn enum_signature(decl: &EnumDeclaration, source: &str) -> String {
    format!(
        "enum {}{}",
        decl.name.name,
        type_params_text(&decl.type_params, source)
    )
}

/// Formats one enum member, including payloads or constant values.
pub fn enum_member_signature(owner: &str, member: EnumMemberRef<'_>, source: &str) -> String {
    match member {
        EnumMemberRef::Constant(member) => constant_enum_member_signature(owner, member),
        EnumMemberRef::Tagged(member) => tagged_enum_member_signature(owner, member, source),
    }
}

fn constant_enum_member_signature(owner: &str, member: &ConstantEnumMember) -> String {
    let mut text = format!("(enum member) {owner}.{}", member.name.name);
    if let Some(value) = &member.value {
        text.push_str(" = ");
        match value {
            EnumConstantValue::Int { negative, raw } => {
                if *negative {
                    text.push('-');
                }
                text.push_str(raw);
            }
            EnumConstantValue::String(raw) => text.push_str(raw),
        }
    }
    text
}

fn tagged_enum_member_signature(owner: &str, member: &TaggedEnumMember, source: &str) -> String {
    format!(
        "(enum member) {owner}.{}({})",
        member.name.name,
        member
            .params
            .iter()
            .map(|param| param_text(param, source))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Formats a type alias declaration line.
pub fn type_alias_signature(alias: &TypeAliasStmt, source: &str) -> String {
    format!(
        "type {}{} = {}",
        alias.name.name,
        type_params_text(&alias.type_params, source),
        type_text(&alias.ty, source)
    )
}

/// Formats a type declaration (`type Name<T> = ...` or `type Name<T> { ... }`).
pub fn type_block_signature(decl: &TypeDeclaration, source: &str) -> String {
    let head = format!(
        "type {}{}",
        decl.name.name,
        type_params_text(&decl.type_params, source)
    );
    match &decl.ty {
        Some(ty) => format!("{head} = {}", type_text(ty, source)),
        None => head,
    }
}

/// Formats a namespace declaration line.
pub fn namespace_signature(decl: &NamespaceDeclaration) -> String {
    let name = decl
        .name
        .parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".");
    format!("namespace {name}")
}

/// Formats an annotation declaration line.
pub fn annotation_signature(decl: &AnnotationDeclaration, source: &str) -> String {
    match &decl.constructor_params {
        Some(params) if !params.is_empty() => {
            format!(
                "annotation {}{}",
                decl.name.name,
                params_text(params, source)
            )
        }
        _ => format!("annotation {}", decl.name.name),
    }
}

/// Formats a macro declaration line.
pub fn macro_signature(
    decl: &MacroDeclaration,
    source: &str,
    inferred_return: Option<&str>,
) -> String {
    macro_signature_with_params(decl, &decl.params, source, inferred_return)
}

/// Formats a macro invocation signature with an explicit parameter slice.
///
/// Annotation invocation uses this to omit the compiler-supplied declaration
/// target parameter that callers of `@Macro(...)` never write.
pub fn macro_signature_with_params(
    decl: &MacroDeclaration,
    params: &[Parameter],
    source: &str,
    inferred_return: Option<&str>,
) -> String {
    let mut text = String::new();
    if decl.is_async {
        text.push_str("async ");
    }
    text.push_str("macro ");
    text.push_str(&decl.name.name);
    text.push_str(&type_params_text(&decl.type_params, source));
    text.push_str(&params_text(params, source));
    text.push_str(&return_text(
        ReturnDisplay {
            return_type: decl.return_type.as_ref(),
            is_async: decl.is_async,
            inferred: inferred_return,
            with_effects: &[],
        },
        source,
    ));
    text
}

/// Formats a variable declaration line, prefixing locals with `(local var)`.
pub fn variable_signature(
    kind: VariableKind,
    is_top_level: bool,
    name: &str,
    ty: Option<&str>,
) -> String {
    let keyword = match kind {
        VariableKind::Let => "let",
        VariableKind::Const => "const",
        VariableKind::Using => "using",
    };
    let mut text = String::new();
    if !is_top_level {
        text.push_str("(local var) ");
    }
    text.push_str(keyword);
    text.push(' ');
    text.push_str(name);
    if let Some(ty) = ty {
        text.push_str(": ");
        text.push_str(ty);
    }
    text
}

/// Formats a match or catch pattern binding as a `const`/`let` declaration.
pub fn pattern_binding_signature(is_mutable: bool, name: &str, ty: Option<&str>) -> String {
    let mut text = String::new();
    text.push_str(if is_mutable { "let" } else { "const" });
    text.push(' ');
    text.push_str(name);
    if let Some(ty) = ty {
        text.push_str(": ");
        text.push_str(ty);
    }
    text
}

/// Formats a parameter declaration line.
pub fn parameter_signature(param: &Parameter, ty: Option<&str>, source: &str) -> String {
    let mut text = String::from("(parameter) ");
    if param.is_rest {
        text.push_str("...");
    }
    match &param.pattern {
        tsp_syntax::ast::BindingPattern::Ident { name, .. } => text.push_str(&name.name),
        tsp_syntax::ast::BindingPattern::Array { span, .. } => {
            text.push_str(&slice_span(source, span.start, span.end));
        }
    }
    if param.is_optional && !param.is_rest {
        text.push('?');
    }
    if let Some(ty) = ty {
        text.push_str(": ");
        text.push_str(ty);
    }
    text
}

/// Formats a type parameter declaration line.
pub fn type_parameter_signature(
    param: &TypeParameter,
    owner_display: &str,
    source: &str,
) -> String {
    let mut text = format!("(type parameter) {} in {owner_display}", param.name.name);
    if let Some(constraint) = &param.constraint {
        text.push_str(" extends ");
        text.push_str(&type_text(constraint, source));
    }
    text
}
