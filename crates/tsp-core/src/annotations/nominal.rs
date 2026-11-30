use super::*;
use crate::project::LinkedType;
use std::path::Path;

/// The names in an annotation signature belong to the declaration's module.
#[derive(Clone, Copy)]
pub(crate) struct DeclarationScope<'a> {
    pub project: &'a LinkedProject,
    pub path: &'a Path,
}

impl<'a> DeclarationScope<'a> {
    pub fn for_identity(self, identity: &'a str) -> Self {
        match identity.rsplit_once("::") {
            Some((path, _)) => Self {
                path: Path::new(path),
                ..self
            },
            None => self,
        }
    }

    /// Follow type-only aliases in their definition scope until the nominal declaration is found.
    pub fn nominal_type(self, ty: &TypeNode) -> Option<LinkedType> {
        fn resolve(
            scope: DeclarationScope<'_>,
            ty: &TypeNode,
            seen: &mut HashSet<String>,
        ) -> Option<LinkedType> {
            if let TypeNodeKind::Parenthesized(inner) = &ty.kind {
                return resolve(scope, inner, seen);
            }
            match scope.lookup(type_path(ty)?, ty.span, false)? {
                ty @ (LinkedType::Annotation { .. } | LinkedType::Enum { .. }) => Some(ty),
                LinkedType::TypeAlias {
                    declaration,
                    canonical,
                } if declaration.type_parameters.is_empty() && seen.insert(canonical.clone()) => {
                    resolve(scope.for_identity(&canonical), &declaration.type_node, seen)
                }
                _ => None,
            }
        }
        resolve(self, ty, &mut HashSet::new())
    }

    pub fn lookup(
        self,
        names: &[Identifier],
        span: Span,
        require_value: bool,
    ) -> Option<LinkedType> {
        let (first, rest) = names.split_first()?;
        let path = match first.quote_origin.as_deref().map(|origin| &origin.module) {
            Some(QuoteModule::Linked(path)) => path.as_path(),
            Some(QuoteModule::Local) | None => self.path,
            _ => return None,
        };
        let module = self.project.quote_module(path)?;
        let segments = names.iter().map(|id| id.name.clone()).collect::<Vec<_>>();
        if let Some(ty) = module.namespace_type_reference(span, &segments) {
            return Some(ty.clone());
        }
        let binding = self.project.quote_scope_binding(path, &first.name)?;
        let (export, rest) = match &binding {
            LinkedQuoteBinding::Named { import, .. } if !require_value || !import.type_only => {
                (&import.export, rest)
            }
            LinkedQuoteBinding::Namespace(import) if !require_value || !import.type_only => {
                let (member, tail) = rest.split_first()?;
                let export = import.module.exports.get(&member.name)?;
                (export, tail)
            }
            _ => return None,
        };
        member_type(export, rest, require_value)
    }
}

fn member_type(
    mut export: &LinkedExport,
    rest: &[Identifier],
    require_value: bool,
) -> Option<LinkedType> {
    for segment in rest {
        export = export.namespace.as_ref()?.members.get(&segment.name)?;
    }
    if require_value {
        return match export.value.as_ref()? {
            LinkedValue::Enum {
                declaration,
                canonical,
            } => Some(LinkedType::Enum {
                declaration: declaration.clone(),
                canonical: canonical.clone(),
            }),
            LinkedValue::Annotation(annotation) => Some(LinkedType::Annotation {
                declaration: annotation.declaration.clone(),
                canonical: annotation.rule.identity.clone(),
            }),
            _ => None,
        };
    }
    export.ty.clone()
}

pub(crate) fn member_path(expr: &Expression) -> Option<Vec<Identifier>> {
    match &strip_parenthesized(expr).kind {
        ExpressionKind::Identifier(id) => Some(vec![id.clone()]),
        ExpressionKind::Member {
            object, property, ..
        } => {
            let mut path = member_path(object)?;
            path.push(property.clone());
            Some(path)
        }
        _ => None,
    }
}

pub(crate) fn enum_identity(canonical: &str, declaration: &EnumDeclaration) -> String {
    if canonical.starts_with("std:") {
        declaration.name.name.clone()
    } else {
        canonical.to_owned()
    }
}

pub(crate) fn enum_constant(
    declaration: &EnumDeclaration,
    canonical: &str,
    member: &Identifier,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if declaration.members.iter().any(|m| m.fields.is_some()) {
        return Err(ConstantEvaluationError::new(
            member.span,
            "annotation values cannot reference data-carrying enum variants",
        ));
    }
    if !declaration
        .members
        .iter()
        .any(|m| m.name.name == member.name)
    {
        return Err(ConstantEvaluationError::new(
            member.span,
            format!(
                "unknown enum member `{}.{}`",
                declaration.name.name, member.name
            ),
        ));
    }
    Ok(ConstantValue::Enum {
        name: enum_identity(canonical, declaration),
        member: member.name.clone(),
    })
}

fn type_path(ty: &TypeNode) -> Option<&[Identifier]> {
    match &ty.kind {
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            Some(std::slice::from_ref(name))
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => Some(&name.segments),
        _ => None,
    }
}
