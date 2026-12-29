//! `Parameter`: modifiers, annotations, binding pattern, type and default.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, AnnotationChild};
use super::statement::BindingChild;
use super::type_node::{optional_type, required_bool, ExpressionChild, TypeChild};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum AccessModifierValue {
    Public = 0,
    Protected = 1,
    Private = 2,
}

impl AccessModifierValue {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        match value {
            RuntimeValue::Int(0) => Ok(Self::Public),
            RuntimeValue::Int(1) => Ok(Self::Protected),
            RuntimeValue::Int(2) => Ok(Self::Private),
            _ => Err(AstError::invalid(operation, "expected AccessModifier")),
        }
    }

    pub(in crate::macro_ast) fn value(self) -> RuntimeValue {
        RuntimeValue::Int(self as i64)
    }

    pub(in crate::macro_ast) fn keyword(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Protected => "protected",
            Self::Private => "private",
        }
    }
}

pub(in crate::macro_ast) fn optional_access_modifier(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<AccessModifierValue>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => AccessModifierValue::parse(operation, value).map(Some),
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ParameterData {
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
    pub(in crate::macro_ast) pattern: BindingChild,
    pub(in crate::macro_ast) type_node: Option<TypeChild>,
    pub(in crate::macro_ast) default_value: Option<ExpressionChild>,
    pub(in crate::macro_ast) access_modifier: Option<AccessModifierValue>,
    pub(in crate::macro_ast) is_optional: bool,
    pub(in crate::macro_ast) is_rest: bool,
    pub(in crate::macro_ast) is_readonly: bool,
}

impl ParameterData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        let mut prefix = Vec::new();
        prefix.extend(self.annotations.iter().map(AnnotationChild::render));
        if let Some(access_modifier) = self.access_modifier {
            prefix.push(access_modifier.keyword().to_owned());
        }
        if self.is_readonly {
            prefix.push("readonly".to_owned());
        }
        if !prefix.is_empty() {
            rendered.push_str(&prefix.join(" "));
            rendered.push(' ');
        }
        if self.is_rest {
            rendered.push_str("...");
        }
        rendered.push_str(&self.pattern.render());
        if self.is_optional {
            rendered.push('?');
        }
        if let Some(type_node) = &self.type_node {
            rendered.push_str(": ");
            rendered.push_str(&type_node.render());
        }
        if let Some(default_value) = &self.default_value {
            rendered.push_str(" = ");
            rendered.push_str(&default_value.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for annotation in &mut self.annotations {
            annotation.detach();
        }
        self.pattern.detach();
        if let Some(type_node) = &mut self.type_node {
            type_node.detach();
        }
        if let Some(default_value) = &mut self.default_value {
            default_value.detach();
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ParameterChild(AstHandle);

impl ParameterChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Parameter"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::Parameter);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Parameter"))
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

pub(in crate::macro_ast) fn parameter_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<ParameterChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| ParameterChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Parameter[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn parameter_list_value(parameters: &[ParameterChild]) -> RuntimeValue {
    RuntimeValue::array(parameters.iter().map(ParameterChild::value).collect())
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Parameter.create";
    check_arity(OPERATION, args, 1, 4)?;
    let pattern = BindingChild::parse(OPERATION, &args[0])?;
    let type_node = optional_type(OPERATION, args.get(1))?;
    let default_value = match args.get(2) {
        None | Some(RuntimeValue::Undefined) => None,
        Some(value) => Some(ExpressionChild::parse(OPERATION, value)?),
    };
    let access_modifier = optional_access_modifier(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::Parameter,
        NodeState::Parameter(ParameterData {
            annotations: Vec::new(),
            pattern,
            type_node,
            default_value,
            access_modifier,
            is_optional: false,
            is_rest: false,
            is_readonly: false,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Parameter(data) = &node.state else {
        return Err(node.invalid(member, "not a parameter"));
    };
    match member {
        "isOptional" => Ok(RuntimeValue::Bool(data.is_optional)),
        "isRest" => Ok(RuntimeValue::Bool(data.is_rest)),
        "isReadonly" => Ok(RuntimeValue::Bool(data.is_readonly)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Parameter(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a parameter"));
    };
    match member {
        "isOptional" => {
            data.is_optional = required_bool(&operation, "isOptional", &value)?;
        }
        "isRest" => {
            data.is_rest = required_bool(&operation, "isRest", &value)?;
        }
        "isReadonly" => {
            data.is_readonly = required_bool(&operation, "isReadonly", &value)?;
        }
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getPattern" | "getType" | "getDefaultValue" | "getAccessModifier" => (0, 0),
        "setPattern" => (1, 1),
        "setType" | "setDefaultValue" | "setAccessModifier" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Parameter(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a parameter"));
    };
    match member {
        "getPattern" => Ok(data.pattern.value()),
        "setPattern" => {
            data.pattern = BindingChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getType" => Ok(data
            .type_node
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setType" => {
            data.type_node = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getDefaultValue" => Ok(data
            .default_value
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setDefaultValue" => {
            data.default_value = match args.first() {
                None | Some(RuntimeValue::Undefined) => None,
                Some(value) => Some(ExpressionChild::parse(&operation, value)?),
            };
            Ok(receiver.clone())
        }
        "getAccessModifier" => Ok(data
            .access_modifier
            .map_or(RuntimeValue::Undefined, |modifier| modifier.value())),
        "setAccessModifier" => {
            data.access_modifier = optional_access_modifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
