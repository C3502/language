//! Type node walking used to discover nested declarations.

use tsp_syntax::ast::{
    KeywordType, TypeKind, TypeMatchArmBody, TypeMatchBlockItem, TypeMatchPattern, TypeNode,
    TypeQuery,
};

use super::walker::Walker;
use super::OwnerInfo;

impl<'a> Walker<'a> {
    pub(super) fn ty(&mut self, ty: &'a TypeNode) {
        match &ty.kind {
            TypeKind::Conditional {
                check,
                extends,
                true_type,
                false_type,
            } => {
                self.ty(check);
                self.ty(extends);
                self.ty(true_type);
                self.ty(false_type);
            }
            TypeKind::Union(members) | TypeKind::Intersection(members) => {
                for member in members {
                    self.ty(member);
                }
            }
            TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
                self.ty(inner);
            }
            TypeKind::IndexedAccess { object, index } => {
                self.ty(object);
                self.ty(index);
            }
            TypeKind::Reference(reference) => {
                self.record_qualified_ref(ty.id, &reference.name);
                for arg in &reference.type_args {
                    self.ty(arg);
                }
            }
            TypeKind::Tuple(elements) => {
                for element in elements {
                    self.ty(&element.ty);
                }
            }
            TypeKind::Literal(_) => {}
            TypeKind::Keyword(KeywordType::This) => self.this_spans.push(ty.span),
            TypeKind::Keyword(_) => {}
            TypeKind::TypeQuery(TypeQuery::QualifiedName(name)) => {
                self.record_qualified_ref(ty.id, name);
            }
            TypeKind::TypeQuery(TypeQuery::Import(_)) => {}
            TypeKind::Infer { name, constraint } => {
                self.record_ref(ty.id, name.span);
                if let Some(constraint) = constraint {
                    self.ty(constraint);
                }
            }
            TypeKind::Function(function) => {
                for annotation in &function.annotations {
                    if let Some(arguments) = &annotation.arguments {
                        for argument in arguments {
                            if let Some(ty) = argument.as_type() {
                                self.ty(ty);
                            }
                        }
                    }
                }
                for param in &function.params {
                    if let Some(ty) = &param.ty {
                        self.ty(ty);
                    }
                }
                self.ty(&function.return_type);
            }
            TypeKind::Match(type_match) => self.type_match(type_match),
        }
    }

    pub(super) fn type_match(&mut self, type_match: &'a tsp_syntax::ast::TypeMatch) {
        self.ty(&type_match.scrutinee);
        for arm in &type_match.arms {
            if let TypeMatchPattern::Type(ty) = &arm.pattern {
                self.ty(ty);
            }
            match &arm.body {
                TypeMatchArmBody::Type(ty) => self.ty(ty),
                TypeMatchArmBody::Block(block) => {
                    for item in &block.items {
                        match item {
                            TypeMatchBlockItem::TypeAlias(alias) => {
                                self.type_alias(alias, &OwnerInfo::none())
                            }
                            TypeMatchBlockItem::Return(return_stmt) => {
                                if let Some(value) = &return_stmt.value {
                                    match value {
                                        tsp_syntax::ast::ReturnValue::Expr(expr) => self.expr(expr),
                                        tsp_syntax::ast::ReturnValue::Type(ty) => self.ty(ty),
                                    }
                                }
                            }
                            TypeMatchBlockItem::Match(nested) => self.type_match(nested),
                            TypeMatchBlockItem::Yield { ty, .. } => self.ty(ty),
                        }
                    }
                    if let Some(tail) = &block.tail {
                        self.ty(tail);
                    }
                }
            }
        }
    }
}
