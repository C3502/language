//! Nominal registry: class, interface, and enum declarations collected once.
//!
//! The registry is filled in phases (skeletons, type parameters, inheritance,
//! members) so recursive declarations such as `Node` or `Array<T>` never
//! recurse while lowering. After construction every query is an O(1) lookup.

use std::collections::HashMap;

use tsp_syntax::ast::{
    AccessModifier, Annotation, BindingPattern, ClassDeclaration, ClassMember, EffectDeclaration,
    EnumBody, EnumDeclaration, InterfaceDeclaration, InterfaceMember, Parameter, TypeNode,
    TypeParameter,
};

use crate::ty::arena::{CallableParam, CallableType, CapabilityKey, Type, TypeArena, TypeId};
use crate::ty::lower::{DeclRef, TypeEnv, TypeLowerer};
use crate::ty::TypeWorld;
use crate::{NameAnalysis, ScopeId, SymbolId, SymbolKind};

/// One declared generic parameter with its lowered constraint and default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeParamInfo {
    pub symbol: SymbolId,
    pub name: String,
    pub constraint: Option<TypeId>,
    pub default: Option<TypeId>,
    pub has_default: bool,
    /// Whether this parameter is an effect-row parameter introduced after
    /// `with` rather than an ordinary data type parameter.
    pub is_effect_row: bool,
}

impl TypeParamInfo {
    pub(crate) fn new(
        symbol: SymbolId,
        name: &str,
        constraint: Option<TypeId>,
        default: Option<TypeId>,
        has_default: bool,
    ) -> Self {
        Self {
            symbol,
            name: name.to_string(),
            constraint,
            default,
            has_default,
            is_effect_row: false,
        }
    }

    pub(crate) fn effect_row(symbol: SymbolId, name: &str) -> Self {
        Self {
            symbol,
            name: name.to_string(),
            constraint: None,
            default: None,
            has_default: false,
            is_effect_row: true,
        }
    }
}

/// Selects which capabilities a member declaration contributes.
#[derive(Clone, Copy)]
enum MemberKind {
    Field { readonly: bool },
    Getter,
    Setter,
    Method { is_generator: bool },
}

/// Description of one declared member before it is merged into a scope.
struct MemberSpec {
    ty: TypeId,
    kind: MemberKind,
    optional: bool,
    is_static: bool,
    access: AccessModifier,
    is_abstract: bool,
    has_default: bool,
    /// `@Throws` type of a getter/setter accessor (`NEVER` for other members).
    throws: TypeId,
    /// `@Inject` capabilities declared on a getter/setter accessor.
    injects: Vec<CapabilityKey>,
}

/// An individual method declaration, in lexical overload order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodSig {
    pub ty: TypeId,
    pub access: AccessModifier,
    pub is_abstract: bool,
    pub has_default: bool,
    pub is_generator: bool,
    pub is_optional: bool,
    pub is_static: bool,
}

/// Signature of one class or interface member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberSig {
    pub ty: TypeId,
    /// Type produced when read, or `None` for a write-only accessor.
    pub read_ty: Option<TypeId>,
    /// Type accepted when written, or `None` for a read-only member.
    pub write_ty: Option<TypeId>,
    /// `@Throws` type of the getter accessor (`NEVER` when it throws nothing).
    pub read_throws: TypeId,
    /// `@Throws` type of the setter accessor (`NEVER` when it throws nothing).
    pub write_throws: TypeId,
    /// `@Inject` capabilities declared by the getter accessor.
    pub read_injects: Vec<CapabilityKey>,
    /// `@Inject` capabilities declared by the setter accessor.
    pub write_injects: Vec<CapabilityKey>,
    /// Whether this declaration is made up of accessors rather than a field.
    ///
    /// This distinction matters when resolving a partial accessor override:
    /// fields shadow the complete inherited property, while accessors inherit
    /// whichever direction they do not declare.
    pub is_accessor: bool,
    /// Visibility and abstractness for each independently dispatched accessor.
    pub read_access: AccessModifier,
    pub write_access: AccessModifier,
    pub read_is_abstract: bool,
    pub write_is_abstract: bool,
    pub overloads: Vec<MethodSig>,
    pub is_optional: bool,
    pub is_static: bool,
    pub access: AccessModifier,
    pub is_abstract: bool,
    pub has_default: bool,
}

impl MemberSig {
    pub fn is_readonly(&self) -> bool {
        self.write_ty.is_none()
    }
}

/// Lowered declaration data for a `class`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassInfo {
    pub symbol: SymbolId,
    pub type_params: Vec<TypeParamInfo>,
    pub base_class: Option<TypeId>,
    pub implements: Vec<TypeId>,
    pub members: HashMap<String, MemberSig>,
    /// Capability keys declared by non-static `@Inject` fields. These are
    /// shared by every constructor and let declaration-file emission avoid
    /// repeating requirements already carried by emitted fields.
    pub field_injects: Vec<CapabilityKey>,
    pub constructors: Vec<CallableType>,
    pub constructor_access: Vec<AccessModifier>,
    pub is_abstract: bool,
}

/// Lowered declaration data for an `interface`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceInfo {
    pub symbol: SymbolId,
    pub type_params: Vec<TypeParamInfo>,
    pub extends: Vec<TypeId>,
    pub members: HashMap<String, MemberSig>,
    pub call_signatures: Vec<CallableType>,
    pub construct_signatures: Vec<CallableType>,
}

/// Lowered declaration data for an `effect`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectInfo {
    pub symbol: SymbolId,
    pub type_params: Vec<TypeParamInfo>,
    pub extends: Vec<TypeId>,
    pub members: HashMap<String, MemberSig>,
}

/// One variant of a constant or tagged `enum`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumVariantInfo {
    pub name: String,
    pub symbol: SymbolId,
    pub payload: Vec<TypeId>,
    /// Lowered payload parameters, preserving the authored parameter names and
    /// optional/rest metadata for editor consumers.
    pub params: Vec<CallableParam>,
    /// Authored constant value, when the variant is a constant enum member.
    pub constant_value: Option<String>,
}

/// Lowered declaration data for an `enum`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumInfo {
    pub symbol: SymbolId,
    pub is_tagged: bool,
    pub type_params: Vec<TypeParamInfo>,
    pub variants: Vec<EnumVariantInfo>,
}

/// Read-only tables of every nominal declaration in the loaded modules.
#[derive(Clone, Debug, Default)]
pub struct NominalRegistry {
    classes: HashMap<SymbolId, ClassInfo>,
    interfaces: HashMap<SymbolId, InterfaceInfo>,
    effects: HashMap<SymbolId, EffectInfo>,
    enums: HashMap<SymbolId, EnumInfo>,
    order: Vec<SymbolId>,
}

impl NominalRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lowered declaration data for a `class`.
    pub fn class(&self, symbol: SymbolId) -> Option<&ClassInfo> {
        self.classes.get(&symbol)
    }

    /// Lowered declaration data for an `interface`.
    pub fn interface(&self, symbol: SymbolId) -> Option<&InterfaceInfo> {
        self.interfaces.get(&symbol)
    }

    /// Lowered declaration data for an `effect`.
    pub fn effect(&self, symbol: SymbolId) -> Option<&EffectInfo> {
        self.effects.get(&symbol)
    }

    /// Whether `symbol` names an `effect` declaration.
    pub fn is_effect(&self, symbol: SymbolId) -> bool {
        self.effects.contains_key(&symbol)
    }

    /// Lowered declaration data for an `enum`.
    pub fn enumeration(&self, symbol: SymbolId) -> Option<&EnumInfo> {
        self.enums.get(&symbol)
    }

    /// Type parameters of a nominal declaration in declaration order.
    pub fn type_params(&self, symbol: SymbolId) -> Option<&[TypeParamInfo]> {
        let class = self.classes.get(&symbol).map(|i| i.type_params.as_slice());
        let interface = self
            .interfaces
            .get(&symbol)
            .map(|i| i.type_params.as_slice());
        let enumeration = self.enums.get(&symbol).map(|i| i.type_params.as_slice());
        let effect = self.effects.get(&symbol).map(|i| i.type_params.as_slice());
        class.or(interface).or(effect).or(enumeration)
    }

    /// Looks up a member declared directly on `symbol`.
    pub fn member(&self, symbol: SymbolId, name: &str) -> Option<&MemberSig> {
        self.classes
            .get(&symbol)
            .and_then(|i| i.members.get(name))
            .or_else(|| {
                self.interfaces
                    .get(&symbol)
                    .and_then(|i| i.members.get(name))
            })
            .or_else(|| self.effects.get(&symbol).and_then(|i| i.members.get(name)))
    }

    /// Call signatures of a function-signature interface.
    pub fn call_signatures(&self, symbol: SymbolId) -> Option<&[CallableType]> {
        let info = self.interfaces.get(&symbol)?;
        (!info.call_signatures.is_empty()).then_some(info.call_signatures.as_slice())
    }

    /// Construct signatures of a constructor-signature interface.
    pub fn construct_signatures(&self, symbol: SymbolId) -> Option<&[CallableType]> {
        let info = self.interfaces.get(&symbol)?;
        (!info.construct_signatures.is_empty()).then_some(info.construct_signatures.as_slice())
    }

    /// Constructor signatures of a class, including the synthesized default.
    pub fn constructors(&self, symbol: SymbolId) -> &[CallableType] {
        self.classes
            .get(&symbol)
            .map_or(&[], |i| i.constructors.as_slice())
    }

    /// Direct supertypes: `extends` + `implements` for classes, `extends` for interfaces.
    pub fn supertypes(&self, symbol: SymbolId) -> Vec<TypeId> {
        if let Some(class) = self.classes.get(&symbol) {
            let base = class.base_class.into_iter();
            return base.chain(class.implements.iter().copied()).collect();
        }
        if let Some(effect) = self.effects.get(&symbol) {
            return effect.extends.clone();
        }
        self.interfaces
            .get(&symbol)
            .map(|i| i.extends.clone())
            .unwrap_or_default()
    }

    /// Replaces one method overload's signature while preserving any wrapper
    /// (such as an optional union) that referred to the previous `TypeId`.
    pub(crate) fn replace_method_overload(
        &mut self,
        arena: &mut TypeArena,
        symbol: SymbolId,
        name: &str,
        overload_index: usize,
        new_type: TypeId,
    ) -> bool {
        let member = self
            .classes
            .get_mut(&symbol)
            .and_then(|info| info.members.get_mut(name))
            .or_else(|| {
                self.interfaces
                    .get_mut(&symbol)
                    .and_then(|info| info.members.get_mut(name))
            });
        let Some(member) = member else {
            return false;
        };
        let Some(overload) = member.overloads.get_mut(overload_index) else {
            return false;
        };
        let old_type = overload.ty;
        if old_type == new_type {
            return false;
        }
        overload.ty = new_type;
        member.ty = replace_direct_type(arena, member.ty, old_type, new_type);
        member.read_ty = member
            .read_ty
            .map(|ty| replace_direct_type(arena, ty, old_type, new_type));
        member.write_ty = member
            .write_ty
            .map(|ty| replace_direct_type(arena, ty, old_type, new_type));
        true
    }

    /// Appends inferred callback slots to one class constructor signature.
    pub(crate) fn add_constructor_inject_params(
        &mut self,
        symbol: SymbolId,
        overload_index: usize,
        indices: &[usize],
    ) -> bool {
        let Some(constructor) = self
            .classes
            .get_mut(&symbol)
            .and_then(|info| info.constructors.get_mut(overload_index))
        else {
            return false;
        };
        if indices
            .iter()
            .all(|index| constructor.inject_params.contains(index))
            && indices
                .iter()
                .all(|index| constructor.throws_params.contains(index))
        {
            return false;
        }
        constructor.inject_params.extend(indices.iter().copied());
        constructor.inject_params.sort_unstable();
        constructor.inject_params.dedup();
        constructor.throws_params.extend(indices.iter().copied());
        constructor.throws_params.sort_unstable();
        constructor.throws_params.dedup();
        true
    }

    /// Replaces the inferred synchronous `throws` set of one constructor.
    pub(crate) fn replace_constructor_throws(
        &mut self,
        symbol: SymbolId,
        overload_index: usize,
        throws: TypeId,
    ) -> bool {
        let Some(constructor) = self
            .classes
            .get_mut(&symbol)
            .and_then(|info| info.constructors.get_mut(overload_index))
        else {
            return false;
        };
        if constructor.throws == throws {
            return false;
        }
        constructor.throws = throws;
        true
    }

    /// Replaces the inferred synchronous `throws` set of one getter or
    /// setter accessor.
    pub(crate) fn replace_accessor_throws(
        &mut self,
        symbol: SymbolId,
        name: &str,
        is_getter: bool,
        throws: TypeId,
    ) -> bool {
        let member = self
            .classes
            .get_mut(&symbol)
            .and_then(|info| info.members.get_mut(name))
            .or_else(|| {
                self.interfaces
                    .get_mut(&symbol)
                    .and_then(|info| info.members.get_mut(name))
            });
        let Some(member) = member else {
            return false;
        };
        let slot = if is_getter {
            &mut member.read_throws
        } else {
            &mut member.write_throws
        };
        if *slot == throws {
            return false;
        }
        *slot = throws;
        true
    }

    fn params_mut(&mut self, symbol: SymbolId) -> Option<&mut Vec<TypeParamInfo>> {
        if let Some(info) = self.classes.get_mut(&symbol) {
            return Some(&mut info.type_params);
        }
        if let Some(info) = self.interfaces.get_mut(&symbol) {
            return Some(&mut info.type_params);
        }
        if let Some(info) = self.effects.get_mut(&symbol) {
            return Some(&mut info.type_params);
        }
        self.enums
            .get_mut(&symbol)
            .map(|info| &mut info.type_params)
    }
}

/// Replaces `old` below transparent union/intersection wrappers. Callable
/// declaration types themselves are kept opaque: callers update their chosen
/// overload explicitly so structurally shared signatures are not rewritten.
fn replace_direct_type(arena: &mut TypeArena, ty: TypeId, old: TypeId, new: TypeId) -> TypeId {
    if ty == old {
        return new;
    }
    match arena.get(ty).clone() {
        Type::Union(items) => {
            let items = items
                .into_iter()
                .map(|item| replace_direct_type(arena, item, old, new))
                .collect::<Vec<_>>();
            arena.union(&items)
        }
        Type::Intersection(items) => {
            let items = items
                .into_iter()
                .map(|item| replace_direct_type(arena, item, old, new))
                .collect::<Vec<_>>();
            arena.intersection(&items)
        }
        _ => ty,
    }
}

impl TypeWorld {
    /// Builds the nominal registry in four non-recursive phases.
    pub(crate) fn build_registry(&mut self, analysis: &NameAnalysis) {
        let mut lowerer = TypeLowerer::new(analysis, self);
        lowerer.collect_nominals(analysis);
        let order = lowerer.world.registry.order.clone();
        for symbol in order {
            lowerer.fill_nominal_type_params(symbol);
            lowerer.fill_inheritance(symbol);
            lowerer.fill_members(symbol);
        }
    }
}

impl<'a> TypeLowerer<'a> {
    /// Phase 1: allocate skeletons for every class, interface, and enum.
    fn collect_nominals(&mut self, analysis: &NameAnalysis) {
        for symbol in analysis.symbols.iter_symbols() {
            let id = symbol.id;
            let inserted = match (symbol.kind, self.decl_ref(id)) {
                (SymbolKind::Class, Some(DeclRef::Class(c))) => {
                    let info = ClassInfo {
                        symbol: id,
                        type_params: self.skeleton_params(&c.type_params),
                        base_class: None,
                        implements: Vec::new(),
                        members: HashMap::new(),
                        field_injects: Vec::new(),
                        constructors: Vec::new(),
                        constructor_access: Vec::new(),
                        is_abstract: c.is_abstract,
                    };
                    self.world.registry.classes.insert(id, info).is_none()
                }
                (SymbolKind::Interface, Some(DeclRef::Interface(i))) => {
                    let info = InterfaceInfo {
                        symbol: id,
                        type_params: self.skeleton_params(&i.type_params),
                        extends: Vec::new(),
                        members: HashMap::new(),
                        call_signatures: Vec::new(),
                        construct_signatures: Vec::new(),
                    };
                    self.world.registry.interfaces.insert(id, info).is_none()
                }
                (SymbolKind::Effect, Some(DeclRef::Effect(e))) => {
                    let info = EffectInfo {
                        symbol: id,
                        type_params: self.skeleton_params(&e.type_params),
                        extends: Vec::new(),
                        members: HashMap::new(),
                    };
                    self.world.registry.effects.insert(id, info).is_none()
                }
                (SymbolKind::Enum, Some(DeclRef::Enum(e))) => {
                    let info = EnumInfo {
                        symbol: id,
                        is_tagged: matches!(&e.body, EnumBody::Tagged(_)),
                        type_params: self.skeleton_params(&e.type_params),
                        variants: Vec::new(),
                    };
                    self.world.registry.enums.insert(id, info).is_none()
                }
                _ => false,
            };
            if inserted {
                self.world.registry.order.push(id);
            }
        }
    }
    fn skeleton_params(&self, params: &[TypeParameter]) -> Vec<TypeParamInfo> {
        params
            .iter()
            .filter(|p| !p.name.name.is_empty())
            .filter_map(|p| {
                let symbol = *self.world.span_symbols.get(&p.name.span)?;
                Some(if p.is_effect_row {
                    TypeParamInfo::effect_row(symbol, &p.name.name)
                } else {
                    TypeParamInfo::new(symbol, &p.name.name, None, None, p.default.is_some())
                })
            })
            .collect()
    }

    fn decl_params(&self, symbol: SymbolId) -> Option<Vec<TypeParameter>> {
        match self.decl_ref(symbol)? {
            DeclRef::Class(class) => Some(class.type_params.clone()),
            DeclRef::Interface(item) => Some(item.type_params.clone()),
            DeclRef::Effect(item) => Some(item.type_params.clone()),
            DeclRef::Enum(item) => Some(item.type_params.clone()),
            _ => None,
        }
    }

    /// Phase 2: lowers the constraints and defaults of one nominal declaration.
    pub(crate) fn fill_nominal_type_params(&mut self, symbol: SymbolId) {
        let Some(params) = self.decl_params(symbol) else {
            return;
        };
        if !self.world.type_params_in_progress.insert(symbol) {
            return;
        }
        let env = self.decl_env(symbol, &params);
        let mut lowered = Vec::new();
        for param in params.iter().filter(|p| !p.name.name.is_empty()) {
            let Some(&id) = self.world.span_symbols.get(&param.name.span) else {
                continue;
            };
            let constraint = param.constraint.as_ref().map(|ty| self.lower(ty, &env));
            let default = param.default.as_ref().map(|ty| self.lower(ty, &env));
            let info = if param.is_effect_row {
                TypeParamInfo::effect_row(id, &param.name.name)
            } else {
                TypeParamInfo::new(id, &param.name.name, constraint, default, default.is_some())
            };
            self.world.type_param_infos.insert(id, info.clone());
            lowered.push(info);
        }
        if let Some(slot) = self.world.registry.params_mut(symbol) {
            *slot = lowered;
        }
        self.world.type_params_in_progress.remove(&symbol);
    }

    /// Phase 3: lowers `extends` / `implements` clauses.
    fn fill_inheritance(&mut self, symbol: SymbolId) {
        match self.decl_ref(symbol) {
            Some(DeclRef::Class(class)) => {
                let env = self.decl_env(symbol, &class.type_params);
                let base = class
                    .extends
                    .as_ref()
                    .map(|r| self.lower_type_reference(r, &env));
                let implements = class
                    .implements
                    .iter()
                    .map(|t| self.lower(t, &env))
                    .collect();
                if let Some(info) = self.world.registry.classes.get_mut(&symbol) {
                    info.base_class = base;
                    info.implements = implements;
                }
            }
            Some(DeclRef::Interface(item)) => {
                let env = self.decl_env(symbol, &item.type_params);
                let extends = item.extends.iter().map(|t| self.lower(t, &env)).collect();
                if let Some(info) = self.world.registry.interfaces.get_mut(&symbol) {
                    info.extends = extends;
                }
            }
            Some(DeclRef::Effect(item)) => {
                let env = self.decl_env(symbol, &item.type_params);
                let extends = item
                    .extends
                    .iter()
                    .map(|reference| self.lower_type_reference(reference, &env))
                    .collect();
                if let Some(info) = self.world.registry.effects.get_mut(&symbol) {
                    info.extends = extends;
                }
            }
            _ => {}
        }
    }

    /// Phase 4: lowers member, constructor, call-signature, and variant types.
    fn fill_members(&mut self, symbol: SymbolId) {
        match self.decl_ref(symbol) {
            Some(DeclRef::Class(class)) => self.fill_class(symbol, class),
            Some(DeclRef::Interface(item)) => self.fill_interface(symbol, item),
            Some(DeclRef::Effect(item)) => self.fill_effect(symbol, item),
            Some(DeclRef::Enum(item)) => self.fill_enum(symbol, item),
            _ => {}
        }
    }

    /// Lowers the pure abstract synchronous operations of one `effect`.
    fn fill_effect(&mut self, symbol: SymbolId, effect: &EffectDeclaration) {
        let env = self.decl_env(symbol, &effect.type_params);
        let mut members = HashMap::new();
        for operation in &effect.operations {
            let sig = self.method_sig(
                &operation.annotations,
                &operation.type_params,
                &operation.params,
                Some(&operation.return_type),
                false,
                &[],
                &env,
            );
            self.add_member(
                &mut members,
                &operation.name.name,
                MemberSpec {
                    ty: sig,
                    kind: MemberKind::Method {
                        is_generator: false,
                    },
                    optional: false,
                    is_static: false,
                    access: AccessModifier::Public,
                    is_abstract: true,
                    has_default: false,
                    throws: TypeId::NEVER,
                    injects: Vec::new(),
                },
            );
        }
        if let Some(info) = self.world.registry.effects.get_mut(&symbol) {
            info.members = members;
        }
    }
    fn fill_class(&mut self, symbol: SymbolId, class: &ClassDeclaration) {
        let env = self.decl_env(symbol, &class.type_params);
        let instance = self.instance_type_of(symbol);
        let mut field_injects = Vec::new();
        for member in &class.members {
            if let ClassMember::Field {
                annotations,
                is_static: false,
                ty: Some(ty),
                ..
            } = member
            {
                let field_ty = self.lower(ty, &env);
                field_injects.extend(self.binding_injects_from_annotations(annotations, field_ty));
            }
        }
        crate::ty::arena::normalize_capabilities(&mut field_injects);
        let mut members = HashMap::new();
        let mut constructors = Vec::new();
        let mut constructor_access = Vec::new();
        for member in &class.members {
            match member {
                ClassMember::Field {
                    access,
                    is_static,
                    is_abstract,
                    is_readonly,
                    name,
                    is_optional,
                    ty,
                    ..
                } => {
                    let ty = self.field_sig(ty.as_ref(), *is_optional, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Field {
                                readonly: *is_readonly,
                            },
                            optional: *is_optional,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            throws: TypeId::NEVER,
                            injects: Vec::new(),
                        },
                    );
                }
                ClassMember::Method {
                    annotations,
                    access,
                    is_static,
                    is_abstract,
                    is_async,
                    is_generator,
                    name,
                    is_optional,
                    type_params,
                    params,
                    return_type,
                    with_effects,
                    ..
                } => {
                    let sig = self.method_sig(
                        annotations,
                        type_params,
                        params,
                        return_type.as_ref(),
                        *is_async,
                        with_effects,
                        &env,
                    );
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty: sig,
                            kind: MemberKind::Method {
                                is_generator: *is_generator,
                            },
                            optional: *is_optional,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            throws: TypeId::NEVER,
                            injects: Vec::new(),
                        },
                    );
                }
                ClassMember::Getter {
                    annotations,
                    access,
                    is_static,
                    is_abstract,
                    name,
                    return_type,
                    ..
                } => {
                    let ty = self.lower_or_unknown(return_type.as_ref(), &env);
                    let throws = self.throws_from_annotations(annotations, &env, false);
                    let injects = self.injects_from_annotations(annotations, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Getter,
                            optional: false,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            throws,
                            injects,
                        },
                    );
                }
                ClassMember::Setter {
                    annotations,
                    access,
                    is_static,
                    is_abstract,
                    name,
                    param,
                    ..
                } => {
                    let ty = self.lower_param(param, &env);
                    let throws = self.throws_from_annotations(annotations, &env, false);
                    let injects = self.injects_from_annotations(annotations, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Setter,
                            optional: false,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            throws,
                            injects,
                        },
                    );
                }
                ClassMember::Constructor {
                    annotations,
                    access,
                    type_params,
                    params,
                    ..
                } => {
                    let sig =
                        self.constructor_sig(annotations, type_params, params, &env, instance);
                    constructors.push(sig);
                    constructor_access.push(access.unwrap_or(AccessModifier::Public));
                    for param in params {
                        if param.access.is_none() && !param.is_readonly {
                            continue;
                        }
                        let BindingPattern::Ident { name, .. } = &param.pattern else {
                            continue;
                        };
                        let ty = self.lower_param(param, &env);
                        self.add_member(
                            &mut members,
                            &name.name,
                            MemberSpec {
                                ty,
                                kind: MemberKind::Field {
                                    readonly: param.is_readonly,
                                },
                                optional: param.is_optional,
                                is_static: false,
                                access: param.access.unwrap_or(AccessModifier::Public),
                                is_abstract: false,
                                has_default: false,
                                throws: TypeId::NEVER,
                                injects: Vec::new(),
                            },
                        );
                    }
                }
                ClassMember::StaticBlock { .. } => {}
            }
        }
        if constructors.is_empty() {
            constructors.push(self.constructor_sig(&[], &[], &[], &env, instance));
            constructor_access.push(AccessModifier::Public);
        }
        for constructor in &mut constructors {
            constructor.injects.extend(field_injects.iter().cloned());
            crate::ty::arena::normalize_capabilities(&mut constructor.injects);
        }
        if let Some(info) = self.world.registry.classes.get_mut(&symbol) {
            info.members = members;
            info.field_injects = field_injects;
            info.constructors = constructors;
            info.constructor_access = constructor_access;
        }
    }
    fn fill_interface(&mut self, symbol: SymbolId, interface: &InterfaceDeclaration) {
        let env = self.decl_env(symbol, &interface.type_params);
        let is_constructor_interface = interface
            .members
            .iter()
            .any(|member| matches!(member, InterfaceMember::ConstructSignature { .. }));
        let mut members = HashMap::new();
        let mut call_signatures = Vec::new();
        let mut construct_signatures = Vec::new();
        for member in &interface.members {
            match member {
                InterfaceMember::Field {
                    is_readonly,
                    name,
                    is_optional,
                    ty,
                    ..
                } => {
                    let ty = self.field_sig(Some(ty), *is_optional, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Field {
                                readonly: *is_readonly,
                            },
                            optional: *is_optional,
                            is_static: is_constructor_interface,
                            access: AccessModifier::Public,
                            is_abstract: true,
                            has_default: false,
                            throws: TypeId::NEVER,
                            injects: Vec::new(),
                        },
                    );
                }
                InterfaceMember::Method {
                    annotations,
                    is_default,
                    name,
                    is_optional,
                    type_params,
                    params,
                    return_type,
                    with_effects,
                    ..
                } => {
                    let sig = self.method_sig(
                        annotations,
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        with_effects,
                        &env,
                    );
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty: sig,
                            kind: MemberKind::Method {
                                is_generator: false,
                            },
                            optional: *is_optional,
                            is_static: is_constructor_interface,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            throws: TypeId::NEVER,
                            injects: Vec::new(),
                        },
                    );
                }
                InterfaceMember::Getter {
                    annotations,
                    is_default,
                    name,
                    return_type,
                    ..
                } => {
                    let ty = self.lower_or_unknown(return_type.as_ref(), &env);
                    let throws = self.throws_from_annotations(annotations, &env, false);
                    let injects = self.injects_from_annotations(annotations, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Getter,
                            optional: false,
                            is_static: is_constructor_interface,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            throws,
                            injects,
                        },
                    );
                }
                InterfaceMember::Setter {
                    annotations,
                    is_default,
                    name,
                    param,
                    ..
                } => {
                    let ty = self.lower_param(param, &env);
                    let throws = self.throws_from_annotations(annotations, &env, false);
                    let injects = self.injects_from_annotations(annotations, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            kind: MemberKind::Setter,
                            optional: false,
                            is_static: is_constructor_interface,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            throws,
                            injects,
                        },
                    );
                }
                InterfaceMember::CallSignature {
                    annotations,
                    type_params,
                    params,
                    return_type,
                    with_effects,
                    ..
                } => {
                    let mut combined = interface.annotations.clone();
                    combined.extend(annotations.iter().cloned());
                    let sig = self.lower_method(
                        &combined,
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        false,
                        with_effects,
                        env.scope,
                    );
                    call_signatures.push(sig);
                }
                InterfaceMember::ConstructSignature {
                    annotations,
                    type_params,
                    params,
                    return_type,
                    ..
                } => {
                    let sig = self.lower_method(
                        annotations,
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        true,
                        &[],
                        env.scope,
                    );
                    construct_signatures.push(sig);
                }
            }
        }
        if let Some(info) = self.world.registry.interfaces.get_mut(&symbol) {
            info.members = members;
            info.call_signatures = call_signatures;
            info.construct_signatures = construct_signatures;
        }
    }
    fn fill_enum(&mut self, symbol: SymbolId, enumeration: &EnumDeclaration) {
        let env = self.decl_env(symbol, &enumeration.type_params);
        let mut variants = Vec::new();
        match &enumeration.body {
            EnumBody::Constant(members) => {
                for member in members {
                    let symbol = self.enum_member_symbol(symbol, &member.name.name);
                    let name = member.name.name.clone();
                    let constant_value = member.value.as_ref().map(|value| match value {
                        tsp_syntax::ast::EnumConstantValue::Int { negative, raw } => {
                            if *negative {
                                format!("-{raw}")
                            } else {
                                raw.clone()
                            }
                        }
                        tsp_syntax::ast::EnumConstantValue::String(raw) => raw.clone(),
                    });
                    variants.push(EnumVariantInfo {
                        name,
                        symbol,
                        payload: Vec::new(),
                        params: Vec::new(),
                        constant_value,
                    });
                }
            }
            EnumBody::Tagged(members) => {
                for member in members {
                    let symbol = self.enum_member_symbol(symbol, &member.name.name);
                    let params = self.lower_params(&member.params, &env);
                    let payload = params.iter().map(|param| param.ty).collect();
                    let name = member.name.name.clone();
                    variants.push(EnumVariantInfo {
                        name,
                        symbol,
                        payload,
                        params,
                        constant_value: None,
                    });
                }
            }
        }
        if let Some(info) = self.world.registry.enums.get_mut(&symbol) {
            info.variants = variants;
        }
    }
    fn enum_member_symbol(&self, enumeration: SymbolId, name: &str) -> SymbolId {
        self.analysis
            .symbols
            .lookup_member_in_namespace(enumeration, name)
            .unwrap_or(enumeration)
    }
    fn instance_type_of(&mut self, symbol: SymbolId) -> TypeId {
        let params = self
            .world
            .registry
            .type_params(symbol)
            .unwrap_or(&[])
            .to_vec();
        let args = params
            .into_iter()
            .map(|p| {
                if p.is_effect_row {
                    self.world.arena.effect_row(crate::ty::arena::EffectRow {
                        throws: TypeId::NEVER,
                        injects: Vec::new(),
                        row_vars: vec![p.symbol],
                    })
                } else {
                    self.world.arena.intern(Type::TypeParam {
                        symbol: p.symbol,
                        name: p.name,
                    })
                }
            })
            .collect();
        self.world.arena.nominal(symbol, args)
    }

    fn decl_env(&self, symbol: SymbolId, params: &[TypeParameter]) -> TypeEnv {
        TypeEnv::new(self.type_scope_for_params(params, self.world.decl_scope(symbol)))
    }

    fn optional(&mut self, ty: TypeId, is_optional: bool) -> TypeId {
        if is_optional {
            self.world.arena.optional(ty)
        } else {
            ty
        }
    }

    fn field_sig(&mut self, ty: Option<&TypeNode>, optional: bool, env: &TypeEnv) -> TypeId {
        let ty = self.lower_or_unknown(ty, env);
        self.optional(ty, optional)
    }
    #[allow(clippy::too_many_arguments)]
    fn method_sig(
        &mut self,
        annotations: &[Annotation],
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        is_async: bool,
        with_effects: &[TypeNode],
        env: &TypeEnv,
    ) -> TypeId {
        let callable = self.lower_method(
            annotations,
            type_params,
            params,
            return_type,
            is_async,
            false,
            with_effects,
            env.scope,
        );
        self.world.arena.intern(Type::Callable(callable))
    }

    fn lower_or_unknown(&mut self, ty: Option<&TypeNode>, env: &TypeEnv) -> TypeId {
        ty.map_or(TypeId::UNKNOWN, |ty| self.lower(ty, env))
    }
    fn constructor_sig(
        &mut self,
        annotations: &[Annotation],
        type_params: &[TypeParameter],
        params: &[Parameter],
        env: &TypeEnv,
        instance: TypeId,
    ) -> CallableType {
        let type_scope = self.type_scope_for_params(type_params, env.scope);
        let callable_env = TypeEnv::new(type_scope);
        let type_params = self.record_type_params(type_params, &callable_env);
        let ast_params = params;
        let params = self.lower_params(ast_params, &callable_env);
        let (throws, _) =
            self.throws_and_params_from_annotations(annotations, &callable_env, false, &params);
        let (injects, _) =
            self.injects_and_params_from_annotations(annotations, &callable_env, &params);
        let forward = self.forward_params_from_params(ast_params, &params);
        CallableType {
            is_constructor: true,
            is_async: false,
            type_params,
            params,
            return_type: instance,
            throws,
            injects,
            throws_params: forward.clone(),
            inject_params: forward,
            with_row_vars: Vec::new(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn lower_method(
        &mut self,
        annotations: &[Annotation],
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        is_async: bool,
        is_constructor: bool,
        with_effects: &[TypeNode],
        parent_scope: ScopeId,
    ) -> CallableType {
        let env = TypeEnv::new(self.type_scope_for_params(type_params, parent_scope));
        let type_params = self.record_type_params(type_params, &env);
        let ast_params = params;
        let params = self.lower_params(ast_params, &env);
        let return_type = self.lower_or_unknown(return_type, &env);
        let (mut throws, _) =
            self.throws_and_params_from_annotations(annotations, &env, is_async, &params);
        let (mut injects, _) = self.injects_and_params_from_annotations(annotations, &env, &params);
        let mut with_row_vars = Vec::new();
        self.merge_with_effects(
            with_effects,
            &env,
            &mut throws,
            &mut injects,
            &mut with_row_vars,
        );
        let forward = self.forward_params_from_params(ast_params, &params);
        CallableType {
            is_constructor,
            is_async,
            type_params,
            params,
            return_type,
            throws,
            injects,
            throws_params: forward.clone(),
            inject_params: forward,
            with_row_vars,
        }
    }

    /// Merges the items of a trailing `with ...` clause into a callable's
    /// error union, capability keys, and unresolved effect-row variables.
    pub(crate) fn merge_with_effects(
        &mut self,
        with_effects: &[TypeNode],
        env: &TypeEnv,
        throws: &mut TypeId,
        injects: &mut Vec<CapabilityKey>,
        with_row_vars: &mut Vec<SymbolId>,
    ) {
        if with_effects.is_empty() {
            return;
        }
        let row = self.lower_effect_row_items(with_effects, env);
        *throws = self.world.arena.union(&[*throws, row.throws]);
        injects.extend(row.injects);
        crate::ty::arena::normalize_capabilities(injects);
        with_row_vars.extend(row.row_vars);
        with_row_vars.sort_unstable();
        with_row_vars.dedup();
    }

    pub(crate) fn record_type_params(
        &mut self,
        type_params: &[TypeParameter],
        env: &TypeEnv,
    ) -> Vec<SymbolId> {
        let mut symbols = Vec::new();
        for param in type_params {
            let Some(symbol) = self.world.span_symbols.get(&param.name.span).copied() else {
                continue;
            };
            let info = if param.is_effect_row {
                TypeParamInfo::effect_row(symbol, &param.name.name)
            } else {
                let constraint = param.constraint.as_ref().map(|ty| self.lower(ty, env));
                let default = param.default.as_ref().map(|ty| self.lower(ty, env));
                TypeParamInfo::new(
                    symbol,
                    &param.name.name,
                    constraint,
                    default,
                    default.is_some(),
                )
            };
            self.world.type_param_infos.insert(symbol, info);
            symbols.push(symbol);
        }
        symbols
    }
    pub(crate) fn lower_params(
        &mut self,
        params: &[Parameter],
        env: &TypeEnv,
    ) -> Vec<CallableParam> {
        params
            .iter()
            .map(|param| CallableParam {
                name: param_name(param),
                ty: self.lower_param(param, env),
                is_optional: param.is_optional || param.default.is_some(),
                is_rest: param.is_rest,
            })
            .collect()
    }

    fn lower_param(&mut self, param: &Parameter, env: &TypeEnv) -> TypeId {
        let lowered = self.lower_or_unknown(param.ty.as_ref(), env);
        self.optional(lowered, param.is_optional)
    }
    fn add_member(
        &mut self,
        members: &mut HashMap<String, MemberSig>,
        name: &str,
        spec: MemberSpec,
    ) {
        let ty = spec.ty;
        let mut sig = MemberSig {
            ty,
            read_ty: None,
            write_ty: None,
            read_throws: TypeId::NEVER,
            write_throws: TypeId::NEVER,
            read_injects: Vec::new(),
            write_injects: Vec::new(),
            is_accessor: matches!(spec.kind, MemberKind::Getter | MemberKind::Setter),
            read_access: spec.access,
            write_access: spec.access,
            read_is_abstract: false,
            write_is_abstract: false,
            overloads: Vec::new(),
            is_optional: spec.optional,
            is_static: spec.is_static,
            access: spec.access,
            is_abstract: spec.is_abstract,
            has_default: spec.has_default,
        };
        match spec.kind {
            MemberKind::Field { readonly } => {
                sig.read_ty = Some(ty);
                sig.write_ty = (!readonly).then_some(ty);
                sig.read_is_abstract = spec.is_abstract;
                sig.write_is_abstract = spec.is_abstract;
            }
            MemberKind::Getter => {
                sig.read_ty = Some(ty);
                sig.read_is_abstract = spec.is_abstract;
                sig.read_throws = spec.throws;
                sig.read_injects = spec.injects;
            }
            MemberKind::Setter => {
                sig.write_ty = Some(ty);
                sig.write_is_abstract = spec.is_abstract;
                sig.write_throws = spec.throws;
                sig.write_injects = spec.injects;
            }
            MemberKind::Method { is_generator } => {
                sig.overloads.push(MethodSig {
                    ty,
                    access: spec.access,
                    is_abstract: spec.is_abstract,
                    has_default: spec.has_default,
                    is_generator,
                    is_optional: spec.optional,
                    is_static: spec.is_static,
                });
                sig.ty = self.optional(ty, spec.optional);
                sig.read_ty = Some(sig.ty);
                sig.write_ty = Some(sig.ty);
                sig.read_is_abstract = spec.is_abstract;
                sig.write_is_abstract = spec.is_abstract;
            }
        }
        let Some(existing) = members.get_mut(name) else {
            members.insert(name.to_string(), sig);
            return;
        };
        if !existing.overloads.is_empty() && !sig.overloads.is_empty() {
            // Keep every declaration (including abstract and optional ones),
            // and also expose their merged type for ordinary member lookup.
            existing.overloads.extend(sig.overloads);
            if existing.is_static != sig.is_static {
                return;
            }
            existing.is_optional &= sig.is_optional;
            let signatures: Vec<_> = existing
                .overloads
                .iter()
                .filter(|method| method.is_static == existing.is_static)
                .map(|method| method.ty)
                .collect();
            let intersection = self.world.arena.intersection(&signatures);
            existing.ty = self.optional(intersection, existing.is_optional);
            existing.read_ty = Some(existing.ty);
            existing.write_ty = Some(existing.ty);
        } else if !existing.is_accessor && !sig.is_accessor {
            // A field declaration shadows any inherited property. Duplicate
            // fields are diagnosed elsewhere; keep the first declaration here.
        } else if existing.is_accessor && !sig.is_accessor {
            // Within one declaration, a field is the complete property and
            // therefore takes precedence over accessor fragments.
            *existing = sig;
            return;
        } else if existing.is_accessor && sig.is_accessor {
            // Whichever accessor comes first, reads use the getter's return
            // type and writes use the setter's parameter type.
            if existing.read_ty.is_none() {
                existing.read_ty = sig.read_ty;
                existing.read_access = sig.read_access;
                existing.read_is_abstract = sig.read_is_abstract;
                existing.read_throws = sig.read_throws;
                existing.read_injects = sig.read_injects;
            }
            if existing.write_ty.is_none() {
                existing.write_ty = sig.write_ty;
                existing.write_access = sig.write_access;
                existing.write_is_abstract = sig.write_is_abstract;
                existing.write_throws = sig.write_throws;
                existing.write_injects = sig.write_injects;
            }
            existing.ty = existing.read_ty.or(existing.write_ty).unwrap_or(ty);
        }
        if existing.is_accessor {
            existing.is_abstract = existing.read_ty.is_some_and(|_| existing.read_is_abstract)
                || existing
                    .write_ty
                    .is_some_and(|_| existing.write_is_abstract);
        } else {
            existing.is_abstract &= sig.is_abstract;
        }
        existing.has_default |= sig.has_default;
    }
}

fn param_name(param: &Parameter) -> String {
    match &param.pattern {
        BindingPattern::Ident { name, .. } => name.name.clone(),
        BindingPattern::Array { .. } => String::new(),
    }
}
