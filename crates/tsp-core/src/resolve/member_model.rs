//! Resolver support: class、enum 和成员访问模型。

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MemberAccess {
    Public,
    Protected,
    Private,
}

impl MemberAccess {
    pub(super) fn from_modifier(access: Option<AccessModifier>) -> Self {
        match access {
            Some(AccessModifier::Private) => Self::Private,
            Some(AccessModifier::Protected) => Self::Protected,
            Some(AccessModifier::Public) | None => Self::Public,
        }
    }

    pub(super) fn is_public(self) -> bool {
        self == Self::Public
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ClassInfo {
    pub(super) annotation: bool,
    pub(super) descriptor_owner: Option<DescriptorCallable>,
    pub(super) readonly_fields: HashSet<String>,
    pub(super) static_readonly_fields: HashSet<String>,
    pub(super) bases: Vec<String>,
    pub(super) base_types: Vec<TypeNode>,
    pub(super) type_parameters: Vec<TypeParameter>,
    pub(super) implemented_interfaces: Vec<String>,
    pub(super) implemented_interface_types: Vec<TypeNode>,
    pub(super) implemented_std_interfaces: Vec<String>,
    pub(super) instance_members: HashSet<String>,
    pub(super) static_members: HashSet<String>,
    pub(super) instance_access: HashMap<String, MemberAccess>,
    pub(super) static_access: HashMap<String, MemberAccess>,
    pub(super) instance_properties: HashMap<String, PropertyContract>,
    pub(super) static_properties: HashMap<String, PropertyContract>,
    pub(super) instance_methods: HashMap<String, Vec<CallableContract>>,
    pub(super) static_methods: HashMap<String, Vec<CallableContract>>,
    pub(super) index_signatures: Vec<IndexSignatureContract>,
    pub(super) installed_default_methods: HashMap<String, Vec<CallableContract>>,
    pub(super) installed_default_properties: HashMap<String, Vec<PropertyContract>>,
    pub(super) constructors: Vec<CallableContract>,
    pub(super) constructor_access: Option<MemberAccess>,
    pub(super) constructor_signatures: Vec<FunctionSignature>,
    pub(super) is_abstract: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct EnumInfo {
    pub(super) namespace_block: Option<NamespaceBlock>,
    pub(super) standard_name: Option<&'static str>,
    pub(super) category: EnumCategory,
    pub(super) members: HashSet<String>,
    pub(super) payload_arities: HashMap<String, usize>,
    pub(super) payload_fields: HashMap<String, Vec<TypeNode>>,
    pub(super) constant_values: HashMap<String, String>,
    pub(super) type_parameters: Vec<TypeParameter>,
    pub(super) type_parameter_names: Vec<String>,
}

impl EnumInfo {
    pub(super) fn from_std(
        standard_name: &'static str,
        members: &'static [stdlib::StdEnumMember],
        type_parameter_names: &'static [&'static str],
    ) -> Self {
        let category = if members
            .iter()
            .any(|member| member.kind == stdlib::StdEnumMemberKind::Tagged)
        {
            EnumCategory::Tagged
        } else if members.is_empty() {
            EnumCategory::Empty
        } else {
            EnumCategory::Constant
        };
        Self {
            namespace_block: None,
            standard_name: Some(standard_name),
            category,
            constant_values: HashMap::new(),
            members: members
                .iter()
                .map(|member| member.name.to_owned())
                .collect(),
            payload_arities: members
                .iter()
                .filter(|member| member.kind == stdlib::StdEnumMemberKind::Tagged)
                .map(|member| (member.name.to_owned(), member.fields.len()))
                .collect(),
            payload_fields: members
                .iter()
                .filter(|member| member.kind == stdlib::StdEnumMemberKind::Tagged)
                .map(|member| {
                    (
                        member.name.to_owned(),
                        member
                            .fields
                            .iter()
                            .filter_map(|field| std_type_node(field.type_name))
                            .collect(),
                    )
                })
                .collect(),
            type_parameters: type_parameter_names
                .iter()
                .map(|name| TypeParameter {
                    span: Span::empty(0),
                    name: Identifier::new(Span::empty(0), *name),
                    constraint: None,
                    default: None,
                })
                .collect(),
            type_parameter_names: type_parameter_names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        }
    }
}
