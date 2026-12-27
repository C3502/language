//! Closed state, shared modifiers and rendering for concrete class members.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::AstHandle;
use super::super::{AstError, AstNodeKind, NodeOperations, RuntimeValue};
use super::class_constructor_declaration::ClassConstructorData;
use super::class_field_declaration::ClassFieldData;
use super::class_getter_declaration::ClassGetterData;
use super::class_method_declaration::ClassMethodData;
use super::class_setter_declaration::ClassSetterData;
use super::parameter::AccessModifierValue;
use super::static_block_declaration::StaticBlockData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

/// A validated concrete class member child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ClassMemberChild(AstHandle);

impl ClassMemberChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected ClassMember"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_class_member_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected ClassMember"))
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

pub(in crate::macro_ast) fn class_member_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<ClassMemberChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| ClassMemberChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected ClassMember[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn class_member_list_value(members: &[ClassMemberChild]) -> RuntimeValue {
    RuntimeValue::array(members.iter().map(ClassMemberChild::value).collect())
}

fn is_class_member_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::ClassMember
            | AstNodeKind::ClassFieldDeclaration
            | AstNodeKind::ClassMethodDeclaration
            | AstNodeKind::ClassGetterDeclaration
            | AstNodeKind::ClassSetterDeclaration
            | AstNodeKind::ClassConstructorDeclaration
            | AstNodeKind::StaticBlockDeclaration
    )
}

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
    pub(in crate::macro_ast) fn annotations(&self) -> &[super::annotation::AnnotationChild] {
        match self {
            Self::Field(data) => data.annotations(),
            Self::Method(data) => data.annotations(),
            Self::Getter(data) => data.annotations(),
            Self::Setter(data) => data.annotations(),
            Self::Constructor(data) => data.annotations(),
            Self::StaticBlock(data) => data.annotations(),
        }
    }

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
