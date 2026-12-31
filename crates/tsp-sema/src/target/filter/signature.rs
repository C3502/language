//! Normalized callable and type signature formatting.

use tsp_syntax::ast::{
    AccessModifier, KeywordType, LiteralType, Parameter, ReturnValue, TupleElement, TypeKind,
    TypeMatch, TypeMatchArmBody, TypeMatchBlock, TypeMatchBlockItem, TypeMatchPattern, TypeNode,
    TypeParameter, TypeQuery, TypeReference,
};

/// The normalized parts of a callable signature that decide whether two
/// conditional implementations belong to the same implementation group.
pub(super) struct CallableSignature<'a> {
    pub(super) type_params: &'a [TypeParameter],
    pub(super) params: &'a [Parameter],
    pub(super) return_type: Option<&'a TypeNode>,
    pub(super) is_async: bool,
    pub(super) is_generator: bool,
    pub(super) access: Option<AccessModifier>,
    pub(super) is_static: bool,
    pub(super) is_optional: bool,
}

impl CallableSignature<'_> {
    pub(super) fn normalize(&self) -> String {
        let mut signature = String::new();
        if self.is_async {
            signature.push_str("async ");
        }
        if self.is_static {
            signature.push_str("static ");
        }
        if let Some(access) = self.access {
            signature.push_str(match access {
                AccessModifier::Public => "public ",
                AccessModifier::Protected => "protected ",
                AccessModifier::Private => "private ",
            });
        }
        signature.push_str(if self.is_generator {
            "generator"
        } else {
            "function"
        });
        if self.is_optional {
            signature.push('?');
        }
        signature.push_str(&type_parameters_signature(self.type_params));
        signature.push('(');
        for (index, parameter) in self.params.iter().enumerate() {
            if index > 0 {
                signature.push_str(", ");
            }
            if parameter.is_rest {
                signature.push_str("...");
            }
            match parameter.ty.as_ref() {
                Some(ty) => signature.push_str(&type_signature(ty)),
                None => signature.push_str("<untyped>"),
            }
            if parameter.is_optional {
                signature.push('?');
            }
        }
        signature.push_str(") -> ");
        match self.return_type {
            Some(return_type) => signature.push_str(&type_signature(return_type)),
            None => signature.push_str("<inferred>"),
        }
        signature
    }
}

pub(super) fn type_parameters_signature(type_params: &[TypeParameter]) -> String {
    if type_params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = type_params
        .iter()
        .map(|parameter| {
            let mut text = parameter.name.name.clone();
            if let Some(constraint) = &parameter.constraint {
                text.push_str(" extends ");
                text.push_str(&type_signature(constraint));
            }
            if let Some(default) = &parameter.default {
                text.push_str(" = ");
                text.push_str(&type_signature(default));
            }
            text
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

pub(super) fn type_signature(ty: &TypeNode) -> String {
    match &ty.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => format!(
            "({} extends {} ? {} : {})",
            type_signature(check),
            type_signature(extends),
            type_signature(true_type),
            type_signature(false_type)
        ),
        TypeKind::Union(types) => normalized_type_list(types, " | "),
        TypeKind::Intersection(types) => normalized_type_list(types, " & "),
        TypeKind::Readonly(inner) => format!("readonly {}", type_signature(inner)),
        TypeKind::Array(inner) => format!("{}[]", type_signature(inner)),
        TypeKind::IndexedAccess { object, index } => {
            format!("{}[{}]", type_signature(object), type_signature(index))
        }
        TypeKind::Reference(reference) => reference_signature(reference),
        TypeKind::Tuple(elements) => tuple_signature(elements),
        TypeKind::Literal(literal) => literal_type_signature(literal),
        TypeKind::Keyword(keyword) => match keyword {
            KeywordType::Unknown => "unknown",
            KeywordType::Never => "never",
            KeywordType::Void => "void",
            KeywordType::This => "this",
        }
        .to_string(),
        TypeKind::TypeQuery(query) => match query {
            TypeQuery::QualifiedName(name) => format!("typeof {}", qualified_name_signature(name)),
            TypeQuery::Import(source) => format!("typeof import({source})"),
        },
        TypeKind::Infer { constraint, .. } => match constraint {
            Some(constraint) => format!("infer extends {}", type_signature(constraint)),
            None => "infer".to_string(),
        },
        TypeKind::Match(type_match) => type_match_signature(type_match),
        TypeKind::Paren(inner) => type_signature(inner),
        TypeKind::Function(function) => {
            let mut text = String::new();
            for annotation in &function.annotations {
                text.push_str(&annotation_signature(annotation));
                text.push(' ');
            }
            text.push_str(&type_parameters_signature(&function.type_params));
            text.push('(');
            let params: Vec<String> = function
                .params
                .iter()
                .map(|parameter| match &parameter.ty {
                    Some(ty) => type_signature(ty),
                    None => "<untyped>".to_string(),
                })
                .collect();
            text.push_str(&params.join(", "));
            text.push_str(") => ");
            text.push_str(&type_signature(&function.return_type));
            text
        }
    }
}

pub(super) fn annotation_signature(annotation: &tsp_syntax::ast::Annotation) -> String {
    let mut text = String::from("@");
    text.push_str(&qualified_name_signature(&annotation.name));
    if let Some(arguments) = &annotation.arguments {
        let parts: Vec<String> = arguments
            .iter()
            .map(|argument| match argument {
                tsp_syntax::ast::AnnotationArg::Type(ty) => type_signature(ty),
                tsp_syntax::ast::AnnotationArg::Expr(expr) => annotation_expr_signature(expr),
                tsp_syntax::ast::AnnotationArg::Spread(expr) => {
                    format!("...{}", annotation_expr_signature(expr))
                }
            })
            .collect();
        text.push('(');
        text.push_str(&parts.join(", "));
        text.push(')');
    }
    text
}

fn annotation_expr_signature(expr: &tsp_syntax::ast::Expr) -> String {
    use tsp_syntax::ast::ExprKind;
    match &expr.kind {
        ExprKind::Ident(ident) => ident.name.clone(),
        ExprKind::Member {
            object, property, ..
        } => format!("{}.{}", annotation_expr_signature(object), property.name),
        ExprKind::Literal(literal) => format!("{literal:?}"),
        _ => "<expr>".to_string(),
    }
}

pub(super) fn normalized_type_list(types: &[TypeNode], separator: &str) -> String {
    let mut parts: Vec<String> = types.iter().map(type_signature).collect();
    parts.sort();
    parts.dedup();
    parts.join(separator)
}

pub(super) fn reference_signature(reference: &TypeReference) -> String {
    let mut text = qualified_name_signature(&reference.name);
    if !reference.type_args.is_empty() {
        let arguments: Vec<String> = reference.type_args.iter().map(type_signature).collect();
        text.push('<');
        text.push_str(&arguments.join(", "));
        text.push('>');
    }
    text
}

pub(super) fn qualified_name_signature(name: &tsp_syntax::ast::QualifiedName) -> String {
    name.parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

pub(super) fn tuple_signature(elements: &[TupleElement]) -> String {
    let parts: Vec<String> = elements
        .iter()
        .map(|element| {
            let mut text = String::new();
            if element.is_rest {
                text.push_str("...");
            }
            // Tuple labels are documentation only; normalize them away so two
            // structurally identical tuples share a signature.
            text.push_str(&type_signature(&element.ty));
            text
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

pub(super) fn literal_type_signature(literal: &LiteralType) -> String {
    match literal {
        LiteralType::Int { negative, raw, .. } => {
            format!(
                "{}{}",
                if *negative { "-" } else { "" },
                raw.replace('_', "")
            )
        }
        LiteralType::Float { negative, raw, .. } => {
            format!(
                "{}{}",
                if *negative { "-" } else { "" },
                raw.replace('_', "")
            )
        }
        LiteralType::String { raw, .. } => raw.clone(),
        LiteralType::Boolean { value, .. } => value.to_string(),
        LiteralType::Null(_) => "null".to_string(),
        LiteralType::Undefined(_) => "undefined".to_string(),
    }
}

pub(super) fn type_match_signature(type_match: &TypeMatch) -> String {
    let arms: Vec<String> = type_match
        .arms
        .iter()
        .map(|arm| {
            let pattern = match &arm.pattern {
                TypeMatchPattern::Wildcard(_) => "_".to_string(),
                TypeMatchPattern::Type(ty) => type_signature(ty),
            };
            let body = match &arm.body {
                TypeMatchArmBody::Type(ty) => type_signature(ty),
                TypeMatchArmBody::Block(block) => type_match_block_signature(block),
            };
            format!("{pattern} => {body}")
        })
        .collect();
    format!(
        "match ({}) {{ {} }}",
        type_signature(&type_match.scrutinee),
        arms.join(", ")
    )
}

pub(super) fn type_match_block_signature(block: &TypeMatchBlock) -> String {
    let mut items: Vec<String> = block
        .items
        .iter()
        .map(|item| match item {
            TypeMatchBlockItem::TypeAlias(alias) => {
                format!("type {} = {}", alias.name.name, type_signature(&alias.ty))
            }
            TypeMatchBlockItem::Return(return_stmt) => match &return_stmt.value {
                Some(ReturnValue::Type(ty)) => format!("return {}", type_signature(ty)),
                Some(ReturnValue::Expr(_)) => "return <expr>".to_string(),
                None => "return".to_string(),
            },
            TypeMatchBlockItem::Match(inner) => type_match_signature(inner),
            TypeMatchBlockItem::Yield { ty, .. } => format!("yield {}", type_signature(ty)),
        })
        .collect();
    if let Some(tail) = &block.tail {
        items.push(type_signature(tail));
    }
    format!("{{ {} }}", items.join("; "))
}
