//! Nominal registry: class, interface, and enum declarations collected once.
//!
//! The registry is filled in phases (skeletons, type parameters, inheritance,
//! members) so recursive declarations such as `Node` or `Array<T>` never
//! recurse while lowering. After construction every query is an O(1) lookup.

use std::collections::HashMap;

use tsp_syntax::ast::{
    AccessModifier, BindingPattern, ClassDeclaration, ClassMember, EnumBody, EnumDeclaration,
    InterfaceDeclaration, InterfaceMember, Parameter, TypeNode, TypeParameter,
};

use crate::ty::arena::{CallableParam, CallableType, Type, TypeId};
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
}

impl TypeParamInfo {
    fn new(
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
        }
    }
}

/// Description of one declared member before it is merged into a scope.
#[derive(Copy, Clone, Debug)]
struct MemberSpec {
    ty: TypeId,
    readonly: bool,
    optional: bool,
    is_static: bool,
    access: AccessModifier,
    is_abstract: bool,
    has_default: bool,
    is_generator: bool,
}

/// Signature of one class or interface member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberSig {
    pub ty: TypeId,
    pub is_readonly: bool,
    pub is_optional: bool,
    pub is_static: bool,
    pub access: AccessModifier,
    pub is_abstract: bool,
    pub has_default: bool,
    pub is_generator: bool,
}

impl From<MemberSpec> for MemberSig {
    fn from(spec: MemberSpec) -> Self {
        Self {
            ty: spec.ty,
            is_readonly: spec.readonly,
            is_optional: spec.optional,
            is_static: spec.is_static,
            access: spec.access,
            is_abstract: spec.is_abstract,
            has_default: spec.has_default,
            is_generator: spec.is_generator,
        }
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

/// One variant of a constant or tagged `enum`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumVariantInfo {
    pub name: String,
    pub symbol: SymbolId,
    pub payload: Vec<TypeId>,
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
        class.or(interface).or(enumeration)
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
        self.interfaces
            .get(&symbol)
            .map(|i| i.extends.clone())
            .unwrap_or_default()
    }
    fn params_mut(&mut self, symbol: SymbolId) -> Option<&mut Vec<TypeParamInfo>> {
        if let Some(info) = self.classes.get_mut(&symbol) {
            return Some(&mut info.type_params);
        }
        if let Some(info) = self.interfaces.get_mut(&symbol) {
            return Some(&mut info.type_params);
        }
        self.enums
            .get_mut(&symbol)
            .map(|info| &mut info.type_params)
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
                Some(TypeParamInfo::new(
                    symbol,
                    &p.name.name,
                    None,
                    None,
                    p.default.is_some(),
                ))
            })
            .collect()
    }

    fn decl_params(&self, symbol: SymbolId) -> Option<Vec<TypeParameter>> {
        match self.decl_ref(symbol)? {
            DeclRef::Class(class) => Some(class.type_params.clone()),
            DeclRef::Interface(item) => Some(item.type_params.clone()),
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
            lowered.push(TypeParamInfo::new(
                id,
                &param.name.name,
                constraint,
                default,
                default.is_some(),
            ));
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
            _ => {}
        }
    }

    /// Phase 4: lowers member, constructor, call-signature, and variant types.
    fn fill_members(&mut self, symbol: SymbolId) {
        match self.decl_ref(symbol) {
            Some(DeclRef::Class(class)) => self.fill_class(symbol, class),
            Some(DeclRef::Interface(item)) => self.fill_interface(symbol, item),
            Some(DeclRef::Enum(item)) => self.fill_enum(symbol, item),
            _ => {}
        }
    }
    fn fill_class(&mut self, symbol: SymbolId, class: &ClassDeclaration) {
        let env = self.decl_env(symbol, &class.type_params);
        let instance = self.instance_type_of(symbol);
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
                            readonly: *is_readonly,
                            optional: *is_optional,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            is_generator: false,
                        },
                    );
                }
                ClassMember::Method {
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
                    ..
                } => {
                    let sig = self.method_sig(
                        type_params,
                        params,
                        return_type.as_ref(),
                        *is_async,
                        *is_optional,
                        &env,
                    );
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty: sig,
                            readonly: false,
                            optional: *is_optional,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            is_generator: *is_generator,
                        },
                    );
                }
                ClassMember::Getter {
                    access,
                    is_static,
                    is_abstract,
                    name,
                    return_type,
                    ..
                } => {
                    let ty = self.lower_or_unknown(return_type.as_ref(), &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            readonly: true,
                            optional: false,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            is_generator: false,
                        },
                    );
                }
                ClassMember::Setter {
                    access,
                    is_static,
                    is_abstract,
                    name,
                    param,
                    ..
                } => {
                    let ty = self.lower_param(param, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            readonly: false,
                            optional: false,
                            is_static: *is_static,
                            access: access.unwrap_or(AccessModifier::Public),
                            is_abstract: *is_abstract,
                            has_default: false,
                            is_generator: false,
                        },
                    );
                }
                ClassMember::Constructor {
                    access,
                    type_params,
                    params,
                    ..
                } => {
                    let sig = self.constructor_sig(type_params, params, &env, instance);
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
                                readonly: param.is_readonly,
                                optional: param.is_optional,
                                is_static: false,
                                access: param.access.unwrap_or(AccessModifier::Public),
                                is_abstract: false,
                                has_default: false,
                                is_generator: false,
                            },
                        );
                    }
                }
                ClassMember::StaticBlock { .. } => {}
            }
        }
        if constructors.is_empty() {
            constructors.push(self.constructor_sig(&[], &[], &env, instance));
            constructor_access.push(AccessModifier::Public);
        }
        if let Some(info) = self.world.registry.classes.get_mut(&symbol) {
            info.members = members;
            info.constructors = constructors;
            info.constructor_access = constructor_access;
        }
    }
    fn fill_interface(&mut self, symbol: SymbolId, interface: &InterfaceDeclaration) {
        let env = self.decl_env(symbol, &interface.type_params);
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
                            readonly: *is_readonly,
                            optional: *is_optional,
                            is_static: false,
                            access: AccessModifier::Public,
                            is_abstract: true,
                            has_default: false,
                            is_generator: false,
                        },
                    );
                }
                InterfaceMember::Method {
                    is_default,
                    name,
                    is_optional,
                    type_params,
                    params,
                    return_type,
                    ..
                } => {
                    let sig = self.method_sig(
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        *is_optional,
                        &env,
                    );
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty: sig,
                            readonly: false,
                            optional: *is_optional,
                            is_static: false,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            is_generator: false,
                        },
                    );
                }
                InterfaceMember::Getter {
                    is_default,
                    name,
                    return_type,
                    ..
                } => {
                    let ty = self.lower_or_unknown(return_type.as_ref(), &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            readonly: true,
                            optional: false,
                            is_static: false,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            is_generator: false,
                        },
                    );
                }
                InterfaceMember::Setter {
                    is_default,
                    name,
                    param,
                    ..
                } => {
                    let ty = self.lower_param(param, &env);
                    self.add_member(
                        &mut members,
                        &name.name,
                        MemberSpec {
                            ty,
                            readonly: false,
                            optional: false,
                            is_static: false,
                            access: AccessModifier::Public,
                            is_abstract: !*is_default,
                            has_default: *is_default,
                            is_generator: false,
                        },
                    );
                }
                InterfaceMember::CallSignature {
                    type_params,
                    params,
                    return_type,
                    ..
                } => {
                    let sig = self.lower_method(
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        false,
                        env.scope,
                    );
                    call_signatures.push(sig);
                }
                InterfaceMember::ConstructSignature {
                    type_params,
                    params,
                    return_type,
                    ..
                } => {
                    let sig = self.lower_method(
                        type_params,
                        params,
                        return_type.as_ref(),
                        false,
                        true,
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
                    variants.push(EnumVariantInfo {
                        name,
                        symbol,
                        payload: Vec::new(),
                    });
                }
            }
            EnumBody::Tagged(members) => {
                for member in members {
                    let symbol = self.enum_member_symbol(symbol, &member.name.name);
                    let payload = member
                        .params
                        .iter()
                        .map(|p| self.lower_or_unknown(p.ty.as_ref(), &env))
                        .collect();
                    let name = member.name.name.clone();
                    variants.push(EnumVariantInfo {
                        name,
                        symbol,
                        payload,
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
                self.world.arena.intern(Type::TypeParam {
                    symbol: p.symbol,
                    name: p.name,
                })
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
    fn method_sig(
        &mut self,
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        is_async: bool,
        is_optional: bool,
        env: &TypeEnv,
    ) -> TypeId {
        let callable =
            self.lower_method(type_params, params, return_type, is_async, false, env.scope);
        let ty = self.world.arena.intern(Type::Callable(callable));
        self.optional(ty, is_optional)
    }

    fn lower_or_unknown(&mut self, ty: Option<&TypeNode>, env: &TypeEnv) -> TypeId {
        ty.map_or(TypeId::UNKNOWN, |ty| self.lower(ty, env))
    }
    fn constructor_sig(
        &mut self,
        type_params: &[TypeParameter],
        params: &[Parameter],
        env: &TypeEnv,
        instance: TypeId,
    ) -> CallableType {
        let type_scope = self.type_scope_for_params(type_params, env.scope);
        let callable_env = TypeEnv::new(type_scope);
        let params = self.lower_params(params, &callable_env);
        let type_params = type_params
            .iter()
            .filter_map(|p| self.world.span_symbols.get(&p.name.span).copied())
            .collect();
        CallableType {
            is_constructor: true,
            is_async: false,
            type_params,
            params,
            return_type: instance,
        }
    }
    fn lower_method(
        &mut self,
        type_params: &[TypeParameter],
        params: &[Parameter],
        return_type: Option<&TypeNode>,
        is_async: bool,
        is_constructor: bool,
        parent_scope: ScopeId,
    ) -> CallableType {
        let env = TypeEnv::new(self.type_scope_for_params(type_params, parent_scope));
        let type_params = type_params
            .iter()
            .filter_map(|p| self.world.span_symbols.get(&p.name.span).copied())
            .collect();
        let params = self.lower_params(params, &env);
        let return_type = self.lower_or_unknown(return_type, &env);
        CallableType {
            is_constructor,
            is_async,
            type_params,
            params,
            return_type,
        }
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
                is_optional: param.is_optional,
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
        let sig = MemberSig::from(spec);
        let Some(existing) = members.get_mut(name) else {
            members.insert(name.to_string(), sig);
            return;
        };
        // Getter/setter pairs merge into one readable+writable property.
        if existing.is_readonly != sig.is_readonly {
            existing.is_readonly = false;
            existing.is_abstract &= spec.is_abstract;
            existing.has_default |= spec.has_default;
            return;
        }
        let previous = existing.ty;
        let both_callable = matches!(self.world.arena.get(previous), Type::Callable(_))
            && matches!(self.world.arena.get(sig.ty), Type::Callable(_));
        if both_callable {
            existing.ty = self.world.arena.intersection(&[previous, sig.ty]);
        }
    }
}

fn param_name(param: &Parameter) -> String {
    match &param.pattern {
        BindingPattern::Ident { name, .. } => name.name.clone(),
        BindingPattern::Array { .. } => String::new(),
    }
}
