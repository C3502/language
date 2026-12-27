//! Closed state, shared modifiers and rendering for concrete class members.

use super::super::NodeOperations;
use super::class_constructor_declaration::ClassConstructorData;
use super::class_field_declaration::ClassFieldData;
use super::class_getter_declaration::ClassGetterData;
use super::class_method_declaration::ClassMethodData;
use super::class_setter_declaration::ClassSetterData;
use super::parameter::AccessModifierValue;
use super::static_block_declaration::StaticBlockData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

/// The closed set of concrete class member payloads.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum ClassMemberData {
    Field(ClassFieldData),
    Method(ClassMethodData),
    Getter(ClassGetterData),
    Setter(ClassSetterData),
    Constructor(ClassConstructorData),
    StaticBlock(StaticBlockData),
}

impl ClassMemberData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Field(data) => data.render(),
            Self::Method(data) => data.render(),
            Self::Getter(data) => data.render(),
            Self::Setter(data) => data.render(),
            Self::Constructor(data) => data.render(),
            Self::StaticBlock(data) => data.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Field(data) => data.detach(),
            Self::Method(data) => data.detach(),
            Self::Getter(data) => data.detach(),
            Self::Setter(data) => data.detach(),
            Self::Constructor(data) => data.detach(),
            Self::StaticBlock(data) => data.detach(),
        }
    }
}

/// Appends `public`, `protected` or `private` when an access modifier is set.
pub(in crate::macro_ast) fn push_access_modifier(
    rendered: &mut String,
    access_modifier: Option<AccessModifierValue>,
) {
    if let Some(access_modifier) = access_modifier {
        rendered.push_str(access_modifier.keyword());
        rendered.push(' ');
    }
}

/// Appends one member modifier keyword followed by a space when present.
pub(in crate::macro_ast) fn push_modifier(rendered: &mut String, keyword: &str, present: bool) {
    if present {
        rendered.push_str(keyword);
        rendered.push(' ');
    }
}
