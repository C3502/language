//! Closed state and rendering shared by concrete interface members.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::AstHandle;
use super::super::{AstError, AstNodeKind, NodeOperations, RuntimeValue};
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

/// A validated concrete interface member child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct InterfaceMemberChild(AstHandle);

impl InterfaceMemberChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected InterfaceMember"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_interface_member_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected InterfaceMember"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

pub(in crate::macro_ast) fn interface_member_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<InterfaceMemberChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| InterfaceMemberChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected InterfaceMember[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn interface_member_list_value(
    members: &[InterfaceMemberChild],
) -> RuntimeValue {
    RuntimeValue::array(members.iter().map(InterfaceMemberChild::value).collect())
}

fn is_interface_member_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::InterfaceMember
            | AstNodeKind::InterfaceFieldDeclaration
            | AstNodeKind::InterfaceMethodDeclaration
            | AstNodeKind::InterfaceGetterDeclaration
            | AstNodeKind::InterfaceSetterDeclaration
            | AstNodeKind::InterfaceCallSignature
            | AstNodeKind::InterfaceConstructSignature
    )
}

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
    pub(in crate::macro_ast) fn annotations(&self) -> &[super::annotation::AnnotationChild] {
        match self {
            Self::Field(data) => data.annotations(),
            Self::Method(data) => data.annotations(),
            Self::Getter(data) => data.annotations(),
            Self::Setter(data) => data.annotations(),
            Self::CallSignature(data) => data.annotations(),
            Self::ConstructSignature(data) => data.annotations(),
        }
    }

    pub(in crate::macro_ast) fn render(&self, declaration_file: bool) -> String {
        match self {
            Self::Field(data) => data.render(),
            Self::Method(data) => data.render(declaration_file),
            Self::Getter(data) => data.render(declaration_file),
            Self::Setter(data) => data.render(declaration_file),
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
