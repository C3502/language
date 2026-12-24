//! Resolver support: 类成员契约、callable 契约和兼容性模型。

use super::*;

#[derive(Debug, Clone, Default)]
pub(super) struct InterfaceContract {
    pub(super) required_members: HashSet<String>,
    pub(super) bases: Vec<String>,
    pub(super) base_types: Vec<TypeNode>,
    pub(super) type_parameters: Vec<TypeParameter>,
    pub(super) properties: HashMap<String, PropertyContract>,
    pub(super) default_properties: HashMap<String, PropertyContract>,
    pub(super) static_properties: HashMap<String, PropertyContract>,
    pub(super) methods: HashMap<String, Vec<CallableContract>>,
    pub(super) static_methods: HashMap<String, Vec<CallableContract>>,
    pub(super) default_methods: HashMap<String, Vec<CallableContract>>,
    pub(super) call_signatures: Vec<CallableContract>,
    pub(super) construct_signatures: Vec<CallableContract>,
    pub(super) index_signatures: Vec<IndexSignatureContract>,
    pub(super) unsupported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct IndexSignatureContract {
    pub(super) span: Span,
    pub(super) parameter_type: TypeNode,
    pub(super) type_node: TypeNode,
    pub(super) readonly: bool,
}

#[derive(Debug, Clone)]
pub(super) struct OverrideMember {
    pub(super) owner: String,
    pub(super) contract: ClassMemberContract,
    pub(super) access: MemberAccess,
}

#[derive(Debug, Clone)]
pub(super) enum OverrideLookup {
    Found(OverrideMember),
    NotFound,
    StaticMismatch,
    Unknown,
}

#[derive(Debug, Clone)]
pub(super) struct ClassContext {
    pub(super) name: String,
    pub(super) readonly_initialization: bool,
    pub(super) outer_scope_count: usize,
    pub(super) is_static: bool,
    pub(super) is_constructor: bool,
}

#[derive(Debug, Clone)]
pub(super) struct KnownReceiverMember {
    pub(super) class_name: String,
    pub(super) class_arguments: Vec<usize>,
    pub(super) is_static: bool,
    pub(super) instance_class: Option<String>,
    pub(super) type_id: Option<usize>,
}

#[derive(Debug, Clone)]
pub(super) struct KnownReceiver {
    pub(super) members: Vec<KnownReceiverMember>,
    pub(super) is_intersection: bool,
}

impl KnownReceiver {
    pub(super) fn named(member: KnownReceiverMember) -> Self {
        Self {
            members: vec![member],
            is_intersection: false,
        }
    }

    pub(super) fn intersection(members: Vec<KnownReceiverMember>) -> Option<Self> {
        (!members.is_empty()).then_some(Self {
            members,
            is_intersection: true,
        })
    }

    pub(super) fn single(&self) -> Option<&KnownReceiverMember> {
        (!self.is_intersection && self.members.len() == 1).then(|| &self.members[0])
    }

    pub(super) fn display_name(&self) -> String {
        self.single().map_or_else(
            || "intersection".to_owned(),
            |member| member.class_name.clone(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PropertyContract {
    pub(super) span: Span,
    pub(super) type_node: Option<TypeNode>,
    pub(super) initializer: Option<Expression>,
    pub(super) readonly: bool,
    pub(super) optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CallableContract {
    pub(super) span: Span,
    pub(super) is_std_parse_ast: bool,
    pub(super) descriptor_owner: Option<DescriptorCallable>,
    pub(super) namespace_block: Option<NamespaceBlock>,
    pub(super) access: MemberAccess,
    pub(super) type_parameters: Vec<TypeParameter>,
    pub(super) parameters: Vec<ParameterContract>,
    pub(super) return_type: Option<TypeNode>,
    pub(super) inferred_return_type: Option<usize>,
    pub(super) optional: bool,
    pub(super) is_async: bool,
    pub(super) is_construct: bool,
}

#[derive(Debug, Clone)]
pub(super) struct CallableContractInstance {
    pub(super) contract: CallableContract,
    pub(super) substitutions: HashMap<String, usize>,
}

#[derive(Debug, Clone)]
pub(super) struct ReceiverMemberView {
    pub(super) owner: String,
    pub(super) is_static: bool,
    pub(super) contract: ClassMemberContract,
    pub(super) substitutions: HashMap<String, usize>,
}

#[derive(Debug, Clone)]
pub(super) struct StaticProtocolSignature {
    pub(super) parameters: Vec<usize>,
    pub(super) return_type: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParameterContract {
    pub(super) span: Span,
    pub(super) type_node: Option<TypeNode>,
    pub(super) optional: bool,
    pub(super) is_rest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FunctionSignature {
    pub(super) type_parameters: Vec<String>,
    pub(super) parameters: Vec<ParameterSignature>,
}

#[derive(Debug, Clone, Eq)]
pub(super) struct ParameterSignature {
    pub(super) optional: bool,
    pub(super) is_rest: bool,
    pub(super) type_key: Option<String>,
    pub(super) type_kind: ParameterTypeKind,
    pub(super) type_node: Option<TypeNode>,
}

impl PartialEq for ParameterSignature {
    fn eq(&self, other: &Self) -> bool {
        self.optional == other.optional
            && self.is_rest == other.is_rest
            && self.type_key == other.type_key
            && self.type_kind == other.type_kind
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ParameterTypeKind {
    Any,
    Named(String),
    Int,
    String,
    Boolean,
    Float,
    Symbol,
    Array(Box<ParameterTypeKind>),
    ReadonlyArray(Box<ParameterTypeKind>),
    Promise {
        value: Box<ParameterTypeKind>,
        error: Box<ParameterTypeKind>,
    },
    Intersection(Vec<ParameterTypeKind>),
    Tuple(Vec<ParameterTypeKind>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SignatureCompatibility {
    Accepted,
    Mismatch(usize),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeParameterVariance {
    Covariant,
    Contravariant,
    Invariant,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VariancePolarity {
    Covariant,
    Contravariant,
}

impl VariancePolarity {
    pub(super) fn flip(self) -> Self {
        match self {
            Self::Covariant => Self::Contravariant,
            Self::Contravariant => Self::Covariant,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct VarianceWalk {
    pub(super) covariant: bool,
    pub(super) contravariant: bool,
}

impl VarianceWalk {
    pub(super) fn observe(&mut self, polarity: VariancePolarity) {
        match polarity {
            VariancePolarity::Covariant => self.covariant = true,
            VariancePolarity::Contravariant => self.contravariant = true,
        }
    }

    pub(super) fn observe_invariant(&mut self) {
        self.covariant = true;
        self.contravariant = true;
    }

    pub(super) fn found(&self) -> bool {
        self.covariant || self.contravariant
    }

    pub(super) fn finish(self) -> TypeParameterVariance {
        match (self.covariant, self.contravariant) {
            (true, false) => TypeParameterVariance::Covariant,
            (false, true) => TypeParameterVariance::Contravariant,
            (true, true) => TypeParameterVariance::Invariant,
            (false, false) => TypeParameterVariance::Absent,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum SpreadExpansion {
    Exact(Vec<usize>),
    Sequence(usize),
    Unknown,
    Invalid(usize),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ArrayLiteralEntry<'a> {
    Expression(&'a Expression),
    Type { type_id: usize, span: Span },
    Hole(Span),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContractCompatibility {
    Compatible,
    Mismatch,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OverrideContractStatus {
    Compatible,
    GenericMismatch,
    SignatureMismatch,
    Unknown,
}

#[derive(Debug, Clone)]
pub(super) enum ClassMemberContract {
    Property(Box<PropertyContract>),
    Method(Vec<CallableContract>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DisposeSupport {
    Sync,
    Async,
    Mixed,
    Invalid,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum IterationSemantics {
    Sync,
    Async,
    Mixed,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct IterationElement {
    pub(super) element_type: usize,
    pub(super) semantics: IterationSemantics,
    pub(super) error_type: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForOfFailure {
    NotIterable,
    Asynchronous,
}
