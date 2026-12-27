//! `EnumMember`: constant or parenthesized tagged member, with optional initializer.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::optional_expression;
use super::type_node::ExpressionChild;
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EnumMemberData {
    identifier: IdentifierChild,
    parameters: Vec<ParameterChild>,
    has_parameters: bool,
    initializer: Option<ExpressionChild>,
}

impl EnumMemberData {
    pub(in crate::macro_ast) fn from_constant(
        syntax: &syntax::ConstantEnumMember,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            parameters: Vec::new(),
            has_parameters: false,
            initializer: syntax
                .value
                .as_ref()
                .and_then(|value| source_bridge::initializer(value, syntax.span, source, module)),
        }
    }

    pub(in crate::macro_ast) fn from_tagged(
        syntax: &syntax::TaggedEnumMember,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            parameters: source_bridge::parameters(&syntax.params, source, module),
            has_parameters: true,
            initializer: None,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.identifier.render();
        if self.has_parameters {
            rendered.push('(');
            rendered.push_str(
                &self
                    .parameters
                    .iter()
                    .map(ParameterChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push(')');
        }
        if let Some(initializer) = &self.initializer {
            rendered.push_str(" = ");
            rendered.push_str(&initializer.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        if let Some(initializer) = &mut self.initializer {
            initializer.detach();
        }
    }

    fn is_tagged(&self) -> bool {
        self.has_parameters
    }
}

/// A validated enum member child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EnumMemberChild(AstHandle);

impl EnumMemberChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected EnumMember"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::EnumMember);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected EnumMember"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    fn is_tagged(&self) -> bool {
        matches!(
            &self.0.borrow().state,
            NodeState::EnumMember(data) if data.is_tagged()
        )
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

pub(in crate::macro_ast) fn enum_member_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<EnumMemberChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| EnumMemberChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected EnumMember[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn enum_member_list_value(members: &[EnumMemberChild]) -> RuntimeValue {
    RuntimeValue::array(members.iter().map(EnumMemberChild::value).collect())
}

pub(in crate::macro_ast) fn any_enum_member_is_tagged(members: &[EnumMemberChild]) -> bool {
    members.iter().any(EnumMemberChild::is_tagged)
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "EnumMember.create";
    check_arity(OPERATION, args, 1, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let (parameters, has_parameters) = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => (Vec::new(), false),
        Some(_) => (parameter_list(OPERATION, args.get(1))?, true),
    };
    let initializer = optional_expression(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EnumMember,
        NodeState::EnumMember(EnumMemberData {
            identifier,
            parameters,
            has_parameters,
            initializer,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::EnumMember(data) = &node.state else {
        return Err(node.invalid(member, "not an enum member"));
    };
    match member {
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getIdentifier" | "getInitializer" => (0, 0),
        "setIdentifier" => (1, 1),
        "setInitializer" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::EnumMember(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an enum member"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getInitializer" => Ok(data
            .initializer
            .as_ref()
            .map_or(RuntimeValue::Undefined, ExpressionChild::value)),
        "setInitializer" => {
            data.initializer = optional_expression(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
