//! Type interning arena and standard-library `WellKnownTypes` lookup.
//!
//! Unions and intersections are normalized on construction (flattened,
//! deduplicated, simplified against `never`/`unknown`, and sorted by
//! [`TypeId`]), so canonical type equivalence is integer identity. Library
//! symbols are resolved once from [`NameAnalysis`]; later passes never compare
//! type names.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use crate::{ModuleId, NameAnalysis, SymbolId, SymbolTable};

/// Interned handle of a type in a [`TypeArena`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(pub u32);

impl TypeId {
    pub const ERROR: TypeId = TypeId(0);
    pub const UNKNOWN: TypeId = TypeId(1);
    pub const NEVER: TypeId = TypeId(2);
    pub const VOID: TypeId = TypeId(3);
    pub const NULL: TypeId = TypeId(4);
    pub const UNDEFINED: TypeId = TypeId(5);
    pub const THIS: TypeId = TypeId(6);
}

/// Canonicalizes IEEE-754 bits so every `NaN` and both zeroes compare equal.
pub fn canonical_float_bits(bits: u64) -> u64 {
    let value = f64::from_bits(bits);
    if value.is_nan() {
        f64::NAN.to_bits()
    } else if value == 0.0 {
        0
    } else {
        bits
    }
}

/// A literal type value; floats use canonicalized bit patterns.
#[derive(Clone, Debug)]
pub enum LiteralTypeValue {
    Int(i64),
    FloatBits(u64),
    String(String),
    Bool(bool),
}

impl LiteralTypeValue {
    pub fn float(value: f64) -> Self {
        Self::FloatBits(canonical_float_bits(value.to_bits()))
    }
}

impl PartialEq for LiteralTypeValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::FloatBits(a), Self::FloatBits(b)) => {
                canonical_float_bits(*a) == canonical_float_bits(*b)
            }
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for LiteralTypeValue {}

impl Hash for LiteralTypeValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Int(v) => v.hash(state),
            Self::FloatBits(b) => canonical_float_bits(*b).hash(state),
            Self::String(v) => v.hash(state),
            Self::Bool(v) => v.hash(state),
        }
    }
}

/// One tuple element: optional label, element type, and `...` rest flag.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TupleElementType {
    pub label: Option<String>,
    pub ty: TypeId,
    pub is_rest: bool,
}

/// One callable parameter slot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallableParam {
    pub name: String,
    pub ty: TypeId,
    pub is_optional: bool,
    pub is_rest: bool,
}

/// One exact capability key `(Type, Tag?)` requested or provided by an
/// `@Inject` / `@Provide` annotation.
///
/// Capability keys compare and hash by exact identity: no implicit structural
/// or subtype matching is performed. Lists of keys are kept in canonical
/// (sorted, deduplicated) order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CapabilityKey {
    /// Exact capability type.
    pub ty: TypeId,
    /// Optional compile-time string tag distinguishing instances.
    pub tag: Option<String>,
    /// Operation name when the key describes one operation of a control-flow
    /// `effect` requirement rather than a capability value.
    pub operation: Option<String>,
}

impl CapabilityKey {
    pub fn new(ty: TypeId, tag: Option<String>) -> Self {
        Self {
            ty,
            tag,
            operation: None,
        }
    }

    /// Requirement key for one operation of an `effect` type.
    pub fn effect(ty: TypeId, operation: &str) -> Self {
        Self {
            ty,
            tag: None,
            operation: Some(operation.to_string()),
        }
    }

    /// Whether this key names one operation of a control-flow effect.
    pub fn is_effect(&self) -> bool {
        self.operation.is_some()
    }
}

/// Sorts and deduplicates capability keys into canonical order.
pub fn normalize_capabilities(keys: &mut Vec<CapabilityKey>) {
    keys.sort();
    keys.dedup();
}

/// A normalized effect row: the union of error types a callable may throw,
/// the capabilities and algebraic effects it may require, and the unresolved
/// effect-row variables that still range over concrete rows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EffectRow {
    /// Union of `Error` subtypes that can flow out of the callable.
    pub throws: TypeId,
    /// Concrete capability and algebraic-effect keys, sorted and deduplicated.
    pub injects: Vec<CapabilityKey>,
    /// Uninstantiated effect-row parameter symbols, sorted and deduplicated.
    pub row_vars: Vec<SymbolId>,
}

impl EffectRow {
    pub const EMPTY: Self = Self {
        throws: TypeId::NEVER,
        injects: Vec::new(),
        row_vars: Vec::new(),
    };

    pub fn is_empty(&self) -> bool {
        self.throws == TypeId::NEVER && self.injects.is_empty() && self.row_vars.is_empty()
    }

    /// Sorts and deduplicates every list component into canonical order.
    ///
    /// Effect-row requirements name whole effects: an operation-qualified key
    /// contributed by a call (`Policy.allow`) is widened to its effect type
    /// (`Policy`), matching the spelling of `with Policy` row items. Handlers
    /// and `@Inject` contracts keep their per-operation precision and subtract
    /// the whole-effect requirement.
    pub fn normalize(&mut self) {
        if matches!(self.throws, TypeId::ERROR | TypeId::NEVER) {
            self.throws = TypeId::NEVER;
        }
        for key in &mut self.injects {
            key.operation = None;
        }
        normalize_capabilities(&mut self.injects);
        self.row_vars.sort_unstable();
        self.row_vars.dedup();
    }
}

/// Adds parameter indices to a sorted, deduplicated effect-parameter list.
/// Returns whether the list gained a new index.
pub(crate) fn merge_param_indices(
    target: &mut Vec<usize>,
    extra: impl IntoIterator<Item = usize>,
) -> bool {
    let before = target.len();
    target.extend(extra);
    target.sort_unstable();
    target.dedup();
    target.len() != before
}

/// A call or construct signature.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallableType {
    pub is_constructor: bool,
    pub is_async: bool,
    pub type_params: Vec<SymbolId>,
    pub params: Vec<CallableParam>,
    pub return_type: TypeId,
    /// Error type this callable may throw (`TypeId::NEVER` when it throws
    /// nothing). Sync functions carry `@Throws(...)`; async functions leave
    /// this as `NEVER` and model failures through their `Promise<T, E>` return.
    pub throws: TypeId,
    /// Capability keys this callable requires to be supplied by its caller.
    /// Kept in canonical (sorted, deduplicated) order.
    pub injects: Vec<CapabilityKey>,
    /// Parameter indices whose actual callback callable throws are forwarded to
    /// callers of this callable (`@Forward`). Kept sorted and deduplicated.
    pub throws_params: Vec<usize>,
    /// Parameter indices whose actual callback capabilities are forwarded to
    /// callers of this callable (`@Forward`). Kept sorted and deduplicated.
    pub inject_params: Vec<usize>,
    /// Uninstantiated effect-row variables declared by a trailing `with E`
    /// clause or inherited from an uninstantiated effect-row parameter. Kept
    /// sorted and deduplicated.
    pub with_row_vars: Vec<SymbolId>,
}

/// Every type form interned by the arena.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Error,
    Unknown,
    Never,
    Void,
    Null,
    Undefined,
    This,
    Literal(LiteralTypeValue),
    Nominal {
        symbol: SymbolId,
        args: Vec<TypeId>,
    },
    TypeParam {
        symbol: SymbolId,
        name: String,
    },
    Tuple {
        is_readonly: bool,
        elements: Vec<TupleElementType>,
    },
    Union(Vec<TypeId>),
    Intersection(Vec<TypeId>),
    Callable(CallableType),
    /// A closed or partially-open effect row.
    EffectRow(EffectRow),
    /// Ordered signatures of a first-class overload set. Order specifies the
    /// runtime projection ABI, not the priority of any signature.
    OverloadSet(Vec<TypeId>),
    Namespace(SymbolId),
    ConstructorOf(SymbolId),
}

/// Canonical standard-library symbols resolved once from a [`NameAnalysis`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WellKnownTypes {
    pub int: Option<SymbolId>,
    pub int8: Option<SymbolId>,
    pub int16: Option<SymbolId>,
    pub int32: Option<SymbolId>,
    pub uint8: Option<SymbolId>,
    pub uint16: Option<SymbolId>,
    pub uint32: Option<SymbolId>,
    pub uint64: Option<SymbolId>,
    pub float: Option<SymbolId>,
    pub float32: Option<SymbolId>,
    pub string: Option<SymbolId>,
    pub boolean: Option<SymbolId>,
    pub object: Option<SymbolId>,
    pub regexp: Option<SymbolId>,
    pub error: Option<SymbolId>,
    pub array: Option<SymbolId>,
    pub readonly_array: Option<SymbolId>,
    pub map: Option<SymbolId>,
    pub readonly_map: Option<SymbolId>,
    pub set: Option<SymbolId>,
    pub readonly_set: Option<SymbolId>,
    pub promise: Option<SymbolId>,
    /// Compiler-managed handler context interface (`std::CatchContext`).
    pub catch_context: Option<SymbolId>,
    pub instance_type: Option<SymbolId>,
    pub constructor_parameters: Option<SymbolId>,
}

macro_rules! is_type {
    ($($name:ident => $field:ident),* $(,)?) => {
        $(pub fn $name(&self, symbol: SymbolId) -> bool { self.$field == Some(symbol) })*
    };
}

impl WellKnownTypes {
    pub fn from_analysis(analysis: &NameAnalysis) -> Self {
        let symbols = &analysis.symbols;
        let std = analysis.modules.std;
        let exported = |module, name| exported(symbols, module, name);
        let mut types = Self {
            int: exported(std, "Int"),
            float: exported(std, "Float"),
            string: exported(std, "String"),
            boolean: exported(std, "Boolean"),
            object: exported(std, "Object"),
            regexp: exported(std, "RegExp"),
            error: exported(std, "Error"),
            catch_context: exported(std, "CatchContext"),
            ..Self::default()
        };
        if let Some(int) = types.int {
            types.int8 = symbols.lookup_member_in_namespace(int, "Int8");
            types.int16 = symbols.lookup_member_in_namespace(int, "Int16");
            types.int32 = symbols.lookup_member_in_namespace(int, "Int32");
            types.uint8 = symbols.lookup_member_in_namespace(int, "UInt8");
            types.uint16 = symbols.lookup_member_in_namespace(int, "UInt16");
            types.uint32 = symbols.lookup_member_in_namespace(int, "UInt32");
            types.uint64 = symbols.lookup_member_in_namespace(int, "UInt64");
        }
        types.float32 = types
            .float
            .and_then(|float| symbols.lookup_member_in_namespace(float, "Float32"));
        if let Some(module) = module_by_specifier(analysis, "std/collections") {
            types.array = exported(module, "Array");
            types.readonly_array = exported(module, "ReadonlyArray");
            types.map = exported(module, "Map");
            types.readonly_map = exported(module, "ReadonlyMap");
            types.set = exported(module, "Set");
            types.readonly_set = exported(module, "ReadonlySet");
        }
        if let Some(module) = module_by_specifier(analysis, "std/async") {
            types.promise = exported(module, "Promise");
        }
        if let Some(module) = module_by_specifier(analysis, "std/types") {
            types.instance_type = exported(module, "InstanceType");
            types.constructor_parameters = exported(module, "ConstructorParameters");
        }
        types
    }

    is_type!(is_int => int, is_float => float, is_string => string, is_boolean => boolean);
    is_type!(is_array => array, is_readonly_array => readonly_array, is_promise => promise);
    is_type!(is_catch_context => catch_context);
    is_type!(is_readonly_map => readonly_map, is_readonly_set => readonly_set);

    /// Inclusive value range of a fixed-width integer type.
    pub fn int_range(&self, symbol: SymbolId) -> Option<(i64, i64)> {
        let candidate = Some(symbol);
        let ranges = [
            (self.int8, -128, 127),
            (self.int16, -32_768, 32_767),
            (self.int32, -2_147_483_648, 2_147_483_647),
            (self.uint8, 0, 255),
            (self.uint16, 0, 65_535),
            (self.uint32, 0, 4_294_967_295),
            (self.uint64, 0, i64::MAX),
        ];
        ranges
            .into_iter()
            .find(|(id, _, _)| *id == candidate)
            .map(|(_, low, high)| (low, high))
    }
}

fn module_by_specifier(analysis: &NameAnalysis, specifier: &str) -> Option<ModuleId> {
    analysis
        .modules
        .iter()
        .find(|module| module.specifier == specifier)
        .map(|module| module.id)
}

fn exported(symbols: &SymbolTable, module: ModuleId, name: &str) -> Option<SymbolId> {
    let target = symbols.module_exports(module)?.named.get(name)?;
    target.ty.or(target.value)
}

/// Interns types and normalizes unions and intersections on construction.
#[derive(Clone)]
pub struct TypeArena {
    types: Vec<Type>,
    interner: HashMap<Type, TypeId>,
    well_known: WellKnownTypes,
}

impl TypeArena {
    /// Creates an arena whose first seven entries are the [`TypeId`] constants.
    pub fn new(well_known: WellKnownTypes) -> Self {
        let mut arena = Self {
            types: Vec::new(),
            interner: HashMap::new(),
            well_known,
        };
        for ty in [
            Type::Error,
            Type::Unknown,
            Type::Never,
            Type::Void,
            Type::Null,
            Type::Undefined,
            Type::This,
        ] {
            arena.intern_raw(ty);
        }
        arena
    }

    pub fn well_known(&self) -> &WellKnownTypes {
        &self.well_known
    }

    /// # Panics
    /// Panics if `id` was not produced by this arena.
    pub fn get(&self, id: TypeId) -> &Type {
        &self.types[id.0 as usize]
    }

    /// Interns `ty`, routing unions and intersections through normalization.
    pub fn intern(&mut self, ty: Type) -> TypeId {
        match ty {
            Type::Union(members) => self.union(&members),
            Type::Intersection(members) => self.intersection(&members),
            other => self.intern_raw(other),
        }
    }

    /// Flattens, deduplicates and sorts members; `never` drops out and
    /// `unknown`/`error` absorb.
    pub fn union(&mut self, members: &[TypeId]) -> TypeId {
        self.normalize(members, true)
    }

    /// Flattens, deduplicates, and simplifies an intersection.
    pub fn intersection(&mut self, members: &[TypeId]) -> TypeId {
        self.normalize(members, false)
    }

    fn normalize(&mut self, members: &[TypeId], union: bool) -> TypeId {
        let mut flat = Vec::new();
        for &member in members {
            match self.get(member) {
                Type::Union(inner) if union => flat.extend_from_slice(inner),
                Type::Intersection(inner) if !union => flat.extend_from_slice(inner),
                Type::Error => return TypeId::ERROR,
                Type::Unknown if union => return TypeId::UNKNOWN,
                Type::Unknown => {}
                Type::Never if union => {}
                Type::Never => return TypeId::NEVER,
                _ => flat.push(member),
            }
        }
        flat.sort_unstable();
        flat.dedup();
        match (flat.len(), union) {
            (0, true) => TypeId::NEVER,
            (0, false) => TypeId::UNKNOWN,
            (1, _) => flat[0],
            _ if union => self.intern_raw(Type::Union(flat)),
            _ => self.intern_raw(Type::Intersection(flat)),
        }
    }

    pub fn nominal(&mut self, symbol: SymbolId, args: Vec<TypeId>) -> TypeId {
        self.intern_raw(Type::Nominal { symbol, args })
    }

    /// Interns a normalized effect row.
    pub fn effect_row(&mut self, row: EffectRow) -> TypeId {
        let mut row = row;
        row.normalize();
        self.intern_raw(Type::EffectRow(row))
    }

    /// Interns an empty effect row (`never`, no capabilities, no variables).
    pub fn empty_effect_row(&mut self) -> TypeId {
        self.effect_row(EffectRow::EMPTY)
    }

    /// Merges `other` into `row`, unioning throws through the arena.
    pub fn merge_effect_row(&mut self, row: &mut EffectRow, other: &EffectRow) {
        row.throws = self.union(&[row.throws, other.throws]);
        row.injects.extend(other.injects.iter().cloned());
        row.row_vars.extend(other.row_vars.iter().copied());
        row.normalize();
    }

    /// Looks up an already-interned type without allocating a new entry.
    pub fn find(&self, ty: &Type) -> Option<TypeId> {
        self.interner.get(&canonical_key(ty)).copied()
    }

    /// Looks up the canonical union of `members` without allocating.
    ///
    /// Returns `Some(TypeId::ERROR)` or `Some(TypeId::UNKNOWN)` when one of
    /// the members is absorbing, matching [`TypeArena::union`].
    pub fn lookup_union(&self, members: &[TypeId]) -> Option<TypeId> {
        let mut flat = Vec::new();
        for &member in members {
            if let Some(absorbing) = self.flatten_union_member(member, &mut flat) {
                return Some(absorbing);
            }
        }
        flat.sort_unstable();
        flat.dedup();
        match flat.len() {
            0 => Some(TypeId::NEVER),
            1 => Some(flat[0]),
            _ => self.find(&Type::Union(flat)),
        }
    }

    fn flatten_union_member(&self, id: TypeId, out: &mut Vec<TypeId>) -> Option<TypeId> {
        match self.get(id) {
            Type::Error => Some(TypeId::ERROR),
            Type::Unknown => Some(TypeId::UNKNOWN),
            Type::Never => None,
            Type::Union(inner) => {
                for &member in inner {
                    if let Some(absorbing) = self.flatten_union_member(member, out) {
                        return Some(absorbing);
                    }
                }
                None
            }
            _ => {
                out.push(id);
                None
            }
        }
    }

    /// Substitutes type parameters and returns an interned type when the
    /// result already exists; otherwise falls back to the original type.
    ///
    /// This is the read-only counterpart of [`crate::ty::substitute`] used by
    /// read-only query APIs such as member summaries and disposal checks.
    pub fn substitute_lookup(&self, ty: TypeId, subst: &HashMap<SymbolId, TypeId>) -> TypeId {
        if subst.is_empty() {
            return ty;
        }
        substitute_lookup_inner(self, ty, subst, 0).unwrap_or(ty)
    }

    /// Returns `T` for a canonical `Array<T>` or `ReadonlyArray<T>`.
    pub fn array_element(&self, ty: TypeId) -> Option<TypeId> {
        let Type::Nominal { symbol, args } = self.get(ty) else {
            return None;
        };
        let wk = &self.well_known;
        if args.len() != 1 || !(wk.is_array(*symbol) || wk.is_readonly_array(*symbol)) {
            return None;
        }
        Some(args[0])
    }

    pub fn array(&mut self, element: TypeId, is_readonly: bool) -> TypeId {
        let symbol = if is_readonly {
            self.well_known.readonly_array
        } else {
            self.well_known.array
        };
        symbol.map_or(TypeId::ERROR, |symbol| self.nominal(symbol, vec![element]))
    }

    pub fn optional(&mut self, ty: TypeId) -> TypeId {
        self.union(&[ty, TypeId::UNDEFINED])
    }

    pub fn nullable(&mut self, ty: TypeId) -> TypeId {
        self.union(&[ty, TypeId::NULL])
    }

    pub fn display(&self, id: TypeId, symbols: &SymbolTable) -> String {
        let mut out = String::new();
        self.write_type(id, symbols, 0, &mut out);
        out
    }

    fn intern_raw(&mut self, ty: Type) -> TypeId {
        let key = canonical_key(&ty);
        if let Some(&id) = self.interner.get(&key) {
            return id;
        }
        let id = TypeId(self.types.len() as u32);
        self.types.push(ty);
        self.interner.insert(key, id);
        id
    }
    fn write_type(&self, id: TypeId, symbols: &SymbolTable, depth: u32, out: &mut String) {
        if depth > 32 {
            out.push_str("...");
            return;
        }
        let next = depth + 1;
        match self.get(id) {
            Type::Error => out.push_str("error"),
            Type::Unknown => out.push_str("unknown"),
            Type::Never => out.push_str("never"),
            Type::Void => out.push_str("void"),
            Type::Null => out.push_str("null"),
            Type::Undefined => out.push_str("undefined"),
            Type::This => out.push_str("this"),
            Type::Literal(value) => out.push_str(&fmt_literal(value)),
            Type::Nominal { symbol, args } => {
                out.push_str(&symbols.symbol(*symbol).name);
                self.write_args(args, symbols, next, out);
            }
            Type::TypeParam { name, .. } => out.push_str(name),
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                out.push_str(if *is_readonly { "readonly [" } else { "[" });
                for (i, e) in elements.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    if let Some(label) = &e.label {
                        let _ = write!(out, "{label}: ");
                    }
                    out.push_str(if e.is_rest { "..." } else { "" });
                    self.write_type(e.ty, symbols, next, out);
                }
                out.push(']');
            }
            Type::Union(members) => self.write_members(members, " | ", false, symbols, next, out),
            Type::Intersection(members) => {
                self.write_members(members, " & ", true, symbols, next, out)
            }
            Type::OverloadSet(signatures) => {
                out.push_str("overload { ");
                for (index, signature) in signatures.iter().enumerate() {
                    if index != 0 {
                        out.push_str("; ");
                    }
                    self.write_type(*signature, symbols, next, out);
                }
                out.push_str(" }");
            }
            Type::Callable(c) => {
                if c.throws != TypeId::NEVER {
                    out.push_str("@Throws(");
                    self.write_type(c.throws, symbols, next, out);
                    out.push_str(") ");
                }
                write_injects(c, symbols, self, next, out);
                out.push_str(if c.is_constructor { "new " } else { "" });
                out.push_str(if c.is_async { "async " } else { "" });
                out.push('(');
                for (i, p) in c.params.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    if c.throws_params.contains(&i) || c.inject_params.contains(&i) {
                        out.push_str("@Forward ");
                    }
                    out.push_str(if p.is_rest { "..." } else { "" });
                    if !p.name.is_empty() {
                        let _ = write!(out, "{}", p.name);
                        out.push_str(if p.is_optional { "?: " } else { ": " });
                    }
                    if p.is_optional && !p.is_rest {
                        self.write_optional_param_type(p.ty, symbols, next, out);
                    } else {
                        self.write_type(p.ty, symbols, next, out);
                    }
                }
                out.push_str(") => ");
                self.write_type(c.return_type, symbols, next, out);
                if !c.with_row_vars.is_empty() {
                    out.push_str(" with ");
                    for (i, symbol) in c.with_row_vars.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(&symbols.symbol(*symbol).name);
                    }
                }
            }
            Type::EffectRow(row) => {
                self.write_effect_row_items(row, symbols, next, out);
            }
            Type::Namespace(symbol) => {
                let _ = write!(out, "typeof {}", symbols.symbol(*symbol).name);
            }
            Type::ConstructorOf(symbol) => {
                let _ = write!(out, "new {}", symbols.symbol(*symbol).name);
            }
        }
    }
    fn write_optional_param_type(
        &self,
        ty: TypeId,
        symbols: &SymbolTable,
        depth: u32,
        out: &mut String,
    ) {
        if let Type::Union(members) = self.get(ty) {
            let non_undefined: Vec<TypeId> = members
                .iter()
                .copied()
                .filter(|&member| member != TypeId::UNDEFINED)
                .collect();
            if !non_undefined.is_empty() && non_undefined.len() < members.len() {
                if non_undefined.len() == 1 {
                    self.write_type(non_undefined[0], symbols, depth, out);
                } else {
                    self.write_members(&non_undefined, " | ", false, symbols, depth, out);
                }
                return;
            }
        }
        self.write_type(ty, symbols, depth, out);
    }

    fn write_args(&self, args: &[TypeId], symbols: &SymbolTable, depth: u32, out: &mut String) {
        if args.is_empty() {
            return;
        }
        let has_visible = args.iter().any(|arg| match self.get(*arg) {
            Type::EffectRow(row) => !row.is_empty(),
            _ => true,
        });
        if !has_visible {
            return;
        }
        out.push('<');
        let mut first = true;
        for arg in args {
            if let Type::EffectRow(row) = self.get(*arg) {
                if row.is_empty() {
                    continue;
                }
                out.push_str(if first { "with " } else { " with " });
                self.write_effect_row_items(row, symbols, depth, out);
                first = false;
            } else {
                if !first {
                    out.push_str(", ");
                }
                self.write_type(*arg, symbols, depth, out);
                first = false;
            }
        }
        out.push('>');
    }

    /// Writes the comma-separated contents of an effect row.
    fn write_effect_row_items(
        &self,
        row: &EffectRow,
        symbols: &SymbolTable,
        depth: u32,
        out: &mut String,
    ) {
        let mut first = true;
        for symbol in &row.row_vars {
            if !first {
                out.push_str(", ");
            }
            first = false;
            out.push_str(&symbols.symbol(*symbol).name);
        }
        for key in &row.injects {
            if !first {
                out.push_str(", ");
            }
            first = false;
            self.write_type(key.ty, symbols, depth, out);
            if let Some(operation) = &key.operation {
                out.push('.');
                out.push_str(operation);
            }
        }
        let mut throws = Vec::new();
        self.collect_row_throws(row.throws, &mut throws, 0);
        for ty in throws {
            if !first {
                out.push_str(", ");
            }
            first = false;
            self.write_type(ty, symbols, depth, out);
        }
    }

    fn collect_row_throws(&self, ty: TypeId, out: &mut Vec<TypeId>, depth: u32) {
        if depth > 32 || ty == TypeId::NEVER || ty == TypeId::ERROR {
            return;
        }
        match self.get(ty) {
            Type::Union(members) => {
                for member in members {
                    self.collect_row_throws(*member, out, depth + 1);
                }
            }
            _ => out.push(ty),
        }
    }
    fn write_members(
        &self,
        members: &[TypeId],
        sep: &str,
        parens: bool,
        symbols: &SymbolTable,
        depth: u32,
        out: &mut String,
    ) {
        for (i, member) in members.iter().enumerate() {
            out.push_str(if i > 0 { sep } else { "" });
            let wrap = parens && matches!(self.get(*member), Type::Union(_));
            out.push_str(if wrap { "(" } else { "" });
            self.write_type(*member, symbols, depth, out);
            out.push_str(if wrap { ")" } else { "" });
        }
    }
}
fn write_injects(
    callable: &CallableType,
    symbols: &SymbolTable,
    arena: &TypeArena,
    depth: u32,
    out: &mut String,
) {
    if callable.injects.is_empty() {
        return;
    }
    let untagged: Vec<&CapabilityKey> = callable
        .injects
        .iter()
        .filter(|key| key.tag.is_none())
        .collect();
    if !untagged.is_empty() {
        out.push_str("@Inject(");
        let mut first = true;
        for key in &untagged {
            if !first {
                out.push_str(", ");
            }
            first = false;
            arena.write_type(key.ty, symbols, depth, out);
        }
        out.push_str(") ");
    }
    for key in callable.injects.iter().filter(|key| key.tag.is_some()) {
        out.push_str("@Inject(");
        arena.write_type(key.ty, symbols, depth, out);
        out.push_str(", \"");
        out.push_str(
            &key.tag
                .clone()
                .unwrap_or_default()
                .replace('\\', "\\\\")
                .replace('"', "\\\""),
        );
        out.push_str("\") ");
    }
}
fn fmt_literal(value: &LiteralTypeValue) -> String {
    match value {
        LiteralTypeValue::Int(v) => v.to_string(),
        LiteralTypeValue::FloatBits(bits) => {
            let v = f64::from_bits(canonical_float_bits(*bits));
            if v.is_nan() {
                "NaN".into()
            } else if v.is_infinite() {
                if v.is_sign_negative() {
                    "-Infinity"
                } else {
                    "Infinity"
                }
                .into()
            } else if v.fract() == 0.0 {
                format!("{v:.1}")
            } else {
                format!("{v}")
            }
        }
        LiteralTypeValue::String(v) => {
            format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
        }
        LiteralTypeValue::Bool(v) => v.to_string(),
    }
}

/// Labels, parameter names, and type-parameter spellings do not affect identity.
fn canonical_key(ty: &Type) -> Type {
    match ty {
        Type::Tuple {
            is_readonly,
            elements,
        } => Type::Tuple {
            is_readonly: *is_readonly,
            elements: elements
                .iter()
                .map(|e| TupleElementType {
                    label: None,
                    ty: e.ty,
                    is_rest: e.is_rest,
                })
                .collect(),
        },
        Type::Callable(c) => {
            let mut injects = c.injects.clone();
            normalize_capabilities(&mut injects);
            let mut with_row_vars = c.with_row_vars.clone();
            with_row_vars.sort_unstable();
            with_row_vars.dedup();
            Type::Callable(CallableType {
                params: c
                    .params
                    .iter()
                    .map(|p| CallableParam {
                        name: String::new(),
                        ..p.clone()
                    })
                    .collect(),
                injects,
                with_row_vars,
                ..c.clone()
            })
        }
        Type::EffectRow(row) => {
            let mut row = row.clone();
            row.normalize();
            Type::EffectRow(row)
        }
        Type::TypeParam { symbol, .. } => Type::TypeParam {
            symbol: *symbol,
            name: String::new(),
        },
        other => other.clone(),
    }
}

fn substitute_lookup_inner(
    arena: &TypeArena,
    ty: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> Option<TypeId> {
    if depth > 32 {
        return None;
    }
    let next = depth + 1;
    match arena.get(ty) {
        Type::TypeParam { symbol, .. } => subst.get(symbol).copied(),
        Type::Nominal { symbol, args } => {
            let mapped = args
                .iter()
                .map(|arg| substitute_lookup_inner(arena, *arg, subst, next))
                .collect::<Option<Vec<_>>>()?;
            arena.find(&Type::Nominal {
                symbol: *symbol,
                args: mapped,
            })
        }
        Type::Union(members) => {
            let mapped = members
                .iter()
                .map(|member| substitute_lookup_inner(arena, *member, subst, next))
                .collect::<Option<Vec<_>>>()?;
            arena.lookup_union(&mapped)
        }
        Type::Intersection(members) => {
            let mut mapped = members
                .iter()
                .map(|member| substitute_lookup_inner(arena, *member, subst, next))
                .collect::<Option<Vec<_>>>()?;
            mapped.sort_unstable();
            mapped.dedup();
            match mapped.len() {
                0 => Some(TypeId::UNKNOWN),
                1 => Some(mapped[0]),
                _ => arena.find(&Type::Intersection(mapped)),
            }
        }
        Type::Tuple {
            is_readonly,
            elements,
        } => {
            let mut changed = false;
            let mut mapped = Vec::with_capacity(elements.len());
            for element in elements {
                let ty = substitute_lookup_inner(arena, element.ty, subst, next)?;
                changed |= ty != element.ty;
                mapped.push(TupleElementType {
                    ty,
                    ..element.clone()
                });
            }
            if !changed {
                return Some(ty);
            }
            arena.find(&Type::Tuple {
                is_readonly: *is_readonly,
                elements: mapped,
            })
        }
        Type::EffectRow(row) => {
            let mut changed = false;
            let mut throws = substitute_lookup_inner(arena, row.throws, subst, next)?;
            changed |= throws != row.throws;
            let mut injects = Vec::with_capacity(row.injects.len());
            for key in &row.injects {
                let mapped = substitute_lookup_inner(arena, key.ty, subst, next)?;
                changed |= mapped != key.ty;
                injects.push(CapabilityKey {
                    ty: mapped,
                    tag: key.tag.clone(),
                    operation: key.operation.clone(),
                });
            }
            let mut row_vars = Vec::with_capacity(row.row_vars.len());
            for var in &row.row_vars {
                match subst.get(var).copied() {
                    Some(mapped) => match arena.get(mapped) {
                        Type::EffectRow(concrete) => {
                            changed = true;
                            throws = arena.lookup_union(&[throws, concrete.throws])?;
                            injects.extend(concrete.injects.iter().cloned());
                            row_vars.extend(concrete.row_vars.iter().copied());
                        }
                        Type::TypeParam { symbol, .. } => {
                            row_vars.push(*symbol);
                        }
                        _ => {}
                    },
                    None => row_vars.push(*var),
                }
            }
            normalize_capabilities(&mut injects);
            row_vars.sort_unstable();
            row_vars.dedup();
            if !changed {
                return Some(ty);
            }
            arena.find(&Type::EffectRow(EffectRow {
                throws,
                injects,
                row_vars,
            }))
        }
        Type::Callable(callable) => {
            let mut changed = false;
            let mut params = Vec::with_capacity(callable.params.len());
            for param in &callable.params {
                let ty = substitute_lookup_inner(arena, param.ty, subst, next)?;
                changed |= ty != param.ty;
                params.push(CallableParam {
                    ty,
                    ..param.clone()
                });
            }
            let return_type = substitute_lookup_inner(arena, callable.return_type, subst, next)?;
            changed |= return_type != callable.return_type;
            let mut throws = substitute_lookup_inner(arena, callable.throws, subst, next)?;
            changed |= throws != callable.throws;
            let mut injects = Vec::with_capacity(callable.injects.len());
            for key in &callable.injects {
                let mapped = substitute_lookup_inner(arena, key.ty, subst, next)?;
                changed |= mapped != key.ty;
                injects.push(CapabilityKey {
                    ty: mapped,
                    tag: key.tag.clone(),
                    operation: key.operation.clone(),
                });
            }
            let mut with_row_vars = Vec::with_capacity(callable.with_row_vars.len());
            for var in &callable.with_row_vars {
                match subst.get(var).copied() {
                    Some(mapped) => match arena.get(mapped) {
                        Type::EffectRow(concrete) => {
                            changed = true;
                            throws = arena.lookup_union(&[throws, concrete.throws])?;
                            injects.extend(concrete.injects.iter().cloned());
                            with_row_vars.extend(concrete.row_vars.iter().copied());
                        }
                        Type::TypeParam { symbol, .. } => with_row_vars.push(*symbol),
                        _ => {}
                    },
                    None => with_row_vars.push(*var),
                }
            }
            normalize_capabilities(&mut injects);
            with_row_vars.sort_unstable();
            with_row_vars.dedup();
            changed |= injects != callable.injects;
            changed |= with_row_vars != callable.with_row_vars;
            if !changed {
                return Some(ty);
            }
            arena.find(&Type::Callable(CallableType {
                params,
                return_type,
                throws,
                injects,
                with_row_vars,
                ..callable.clone()
            }))
        }
        _ => Some(ty),
    }
}
