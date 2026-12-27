//! Closed state and rendering shared by concrete interface members.

use super::super::NodeOperations;
use super::interface_call_signature::InterfaceCallSignatureData;
use super::interface_construct_signature::InterfaceConstructSignatureData;
use super::interface_field_declaration::InterfaceFieldData;
use super::interface_getter_declaration::InterfaceGetterData;
use super::interface_method_declaration::InterfaceMethodData;
use super::interface_setter_declaration::InterfaceSetterData;
use super::parameter::ParameterChild;
use super::statement::TypeParameterChild;
use super::type_node::TypeChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

/// The closed set of concrete interface member payloads.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum InterfaceMemberData {
    Field(InterfaceFieldData),
    Method(InterfaceMethodData),
    Getter(InterfaceGetterData),
    Setter(InterfaceSetterData),
    CallSignature(InterfaceCallSignatureData),
    ConstructSignature(InterfaceConstructSignatureData),
}

impl InterfaceMemberData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Field(data) => data.render(),
            Self::Method(data) => data.render(),
            Self::Getter(data) => data.render(),
            Self::Setter(data) => data.render(),
            Self::CallSignature(data) => data.render(),
            Self::ConstructSignature(data) => data.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Field(data) => data.detach(),
            Self::Method(data) => data.detach(),
            Self::Getter(data) => data.detach(),
            Self::Setter(data) => data.detach(),
            Self::CallSignature(data) => data.detach(),
            Self::ConstructSignature(data) => data.detach(),
        }
    }
}

/// Renders `(<T>)?(params)(: R)?;` shared by call and construct signatures.
pub(in crate::macro_ast) fn render_signature_tail(
    type_parameters: &[TypeParameterChild],
    parameters: &[ParameterChild],
    return_type: &Option<TypeChild>,
) -> String {
    let mut rendered = String::new();
    if !type_parameters.is_empty() {
        rendered.push('<');
        rendered.push_str(
            &type_parameters
                .iter()
                .map(TypeParameterChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
        rendered.push('>');
    }
    rendered.push('(');
    rendered.push_str(
        &parameters
            .iter()
            .map(ParameterChild::render)
            .collect::<Vec<_>>()
            .join(", "),
    );
    rendered.push(')');
    if let Some(return_type) = return_type {
        rendered.push_str(": ");
        rendered.push_str(&return_type.render());
    }
    rendered.push(';');
    rendered
}
