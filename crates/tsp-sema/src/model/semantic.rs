//! Closed, read-only projections used by the compile-time `Type.*` API.

use std::collections::BTreeMap;

use tsp_syntax::ast::AccessModifier;

use crate::symbol::SymbolId;
use crate::ty::{LiteralTypeValue, Type, TypeId};

use super::SemanticModel;

/// The semantic type category exposed by `std/ast`'s `Type` namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemanticTypeShape {
    Keyword {
        name: String,
    },
    Literal {
        value: LiteralTypeValue,
    },
    Class {
        symbol: SymbolId,
        arguments: Vec<TypeId>,
        base: Option<TypeId>,
        interfaces: Vec<TypeId>,
    },
    Interface {
        symbol: SymbolId,
        arguments: Vec<TypeId>,
        bases: Vec<TypeId>,
    },
    Enum {
        symbol: SymbolId,
        arguments: Vec<TypeId>,
        is_tagged: bool,
    },
    Function {
        is_async: bool,
        parameters: Vec<TypeId>,
        return_type: TypeId,
    },
    Union(Vec<TypeId>),
    Intersection(Vec<TypeId>),
    Tuple {
        is_readonly: bool,
        elements: Vec<TypeId>,
    },
    TypeParameter {
        name: String,
        constraint: Option<TypeId>,
    },
}

/// One declared member with the metadata needed by `Type.Member`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticMember {
    pub symbol: Option<SymbolId>,
    pub name: String,
    pub ty: TypeId,
    pub access: AccessModifier,
    pub is_static: bool,
    pub is_readonly: bool,
    pub is_optional: bool,
    pub is_method: bool,
}

impl SemanticModel {
    /// Classifies a concrete semantic type without losing generic arguments.
    pub fn semantic_type_shape(&self, ty: TypeId) -> Option<SemanticTypeShape> {
        let arena = &self.world.arena;
        let registry = &self.world.registry;
        let shape = match arena.get(ty) {
            Type::Unknown => keyword("unknown"),
            Type::Never => keyword("never"),
            Type::Void => keyword("void"),
            Type::Null => keyword("null"),
            Type::Undefined => keyword("undefined"),
            Type::This => keyword("this"),
            Type::Literal(value) => SemanticTypeShape::Literal {
                value: value.clone(),
            },
            Type::Nominal { symbol, args } => {
                let symbol = *symbol;
                if let Some(name) = self.primitive_keyword(symbol) {
                    keyword(&name)
                } else if let Some(class) = registry.class(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, args);
                    SemanticTypeShape::Class {
                        symbol,
                        arguments: args.clone(),
                        base: class
                            .base_class
                            .map(|base| arena.substitute_lookup(base, &subst)),
                        interfaces: class
                            .implements
                            .iter()
                            .map(|base| arena.substitute_lookup(*base, &subst))
                            .collect(),
                    }
                } else if let Some(interface) = registry.interface(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, args);
                    SemanticTypeShape::Interface {
                        symbol,
                        arguments: args.clone(),
                        bases: interface
                            .extends
                            .iter()
                            .map(|base| arena.substitute_lookup(*base, &subst))
                            .collect(),
                    }
                } else {
                    let enumeration = registry.enumeration(symbol)?;
                    SemanticTypeShape::Enum {
                        symbol,
                        arguments: args.clone(),
                        is_tagged: enumeration.is_tagged,
                    }
                }
            }
            Type::TypeParam { symbol, name } => SemanticTypeShape::TypeParameter {
                name: name.clone(),
                constraint: self
                    .world
                    .type_param_info(*symbol)
                    .and_then(|info| info.constraint),
            },
            Type::Tuple {
                is_readonly,
                elements,
            } => SemanticTypeShape::Tuple {
                is_readonly: *is_readonly,
                elements: elements.iter().map(|element| element.ty).collect(),
            },
            Type::Union(members) => SemanticTypeShape::Union(members.clone()),
            Type::Intersection(members) => SemanticTypeShape::Intersection(members.clone()),
            Type::Callable(callable) => SemanticTypeShape::Function {
                is_async: callable.is_async,
                parameters: callable.params.iter().map(|param| param.ty).collect(),
                return_type: callable.return_type,
            },
            Type::Error | Type::OverloadSet(_) | Type::Namespace(_) | Type::ConstructorOf(_) => {
                return None
            }
        };
        Some(shape)
    }

    /// Lists declared, inherited, static and private members by name.
    pub fn semantic_members_of_type(&self, ty: TypeId) -> Vec<SemanticMember> {
        let mut members = BTreeMap::new();
        self.collect_semantic_members(ty, &mut members, 0);
        members.into_values().collect()
    }

    /// Looks up one member with the same policy as `semantic_members_of_type`.
    pub fn semantic_member_of_type(&self, ty: TypeId, name: &str) -> Option<SemanticMember> {
        self.semantic_members_of_type(ty)
            .into_iter()
            .find(|member| member.name == name)
    }

    fn primitive_keyword(&self, symbol: SymbolId) -> Option<String> {
        let known = self.world.arena.well_known();
        [
            known.int,
            known.int8,
            known.int16,
            known.int32,
            known.uint8,
            known.uint16,
            known.uint32,
            known.uint64,
            known.float,
            known.float32,
            known.string,
            known.boolean,
        ]
        .into_iter()
        .flatten()
        .find(|candidate| *candidate == symbol)
        .map(|_| self.analysis.symbols.symbol(symbol).name.clone())
    }

    fn collect_semantic_members(
        &self,
        ty: TypeId,
        out: &mut BTreeMap<String, SemanticMember>,
        depth: u32,
    ) {
        if depth > 24 {
            return;
        }
        let arena = &self.world.arena;
        let registry = &self.world.registry;
        match arena.get(ty) {
            Type::Nominal { symbol, args } => {
                let symbol = *symbol;
                let args = args.clone();
                if let Some(class) = registry.class(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, &args);
                    self.insert_semantic_members(symbol, &class.members, &subst, out);
                    for base in registry.supertypes(symbol) {
                        self.collect_semantic_members(
                            arena.substitute_lookup(base, &subst),
                            out,
                            depth + 1,
                        );
                    }
                } else if let Some(interface) = registry.interface(symbol) {
                    let subst = crate::flow::type_param_subst(registry, symbol, &args);
                    self.insert_semantic_members(symbol, &interface.members, &subst, out);
                    for base in &interface.extends {
                        self.collect_semantic_members(
                            arena.substitute_lookup(*base, &subst),
                            out,
                            depth + 1,
                        );
                    }
                }
            }
            Type::Union(members) | Type::Intersection(members) => {
                for member in members {
                    self.collect_semantic_members(*member, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn insert_semantic_members(
        &self,
        owner: SymbolId,
        members: &std::collections::HashMap<String, crate::ty::MemberSig>,
        subst: &std::collections::HashMap<SymbolId, TypeId>,
        out: &mut BTreeMap<String, SemanticMember>,
    ) {
        for (name, signature) in members {
            if out.contains_key(name) {
                continue;
            }
            let ty = self
                .world
                .arena
                .substitute_lookup(signature.read_ty.unwrap_or(signature.ty), subst);
            let symbol = self
                .analysis
                .symbols
                .lookup_member_in_namespace(owner, name);
            let is_method = !signature.overloads.is_empty()
                || crate::flow::is_callable_type(&self.world.arena, ty);
            out.insert(
                name.clone(),
                SemanticMember {
                    symbol,
                    name: name.clone(),
                    ty,
                    access: signature.access,
                    is_static: signature.is_static,
                    is_readonly: signature.is_readonly(),
                    is_optional: signature.is_optional,
                    is_method,
                },
            );
        }
    }
}

fn keyword(name: &str) -> SemanticTypeShape {
    SemanticTypeShape::Keyword {
        name: name.to_string(),
    }
}
