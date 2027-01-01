//! `EffectCatchPattern`: `Eff.op(patterns...), resume` in a control-flow `catch`.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::pattern::{pattern_list, pattern_list_value, PatternChild};
use super::type_node::TypeChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EffectCatchPatternData {
    effect: TypeChild,
    operation: IdentifierChild,
    resume: IdentifierChild,
    parameters: Vec<PatternChild>,
}

impl EffectCatchPatternData {
    pub(in crate::macro_ast) fn new(
        effect: TypeChild,
        operation: IdentifierChild,
        resume: IdentifierChild,
        parameters: Vec<PatternChild>,
    ) -> Self {
        Self {
            effect,
            operation,
            resume,
            parameters,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        format!(
            "{}.{}({}), {}",
            self.effect.render(),
            self.operation.render(),
            self.parameters
                .iter()
                .map(PatternChild::render)
                .collect::<Vec<_>>()
                .join(", "),
            self.resume.render()
        )
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.effect.detach();
        self.operation.detach();
        self.resume.detach();
        for parameter in &mut self.parameters {
            parameter.detach();
        }
    }
}

/// A validated `EffectCatchPattern` child with detached-clone support.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct EffectCatchChild(AstHandle);

impl EffectCatchChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected EffectCatchPattern"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::EffectCatchPattern);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected EffectCatchPattern"))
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

pub(in crate::macro_ast) fn optional_effect_catch(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<EffectCatchChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => EffectCatchChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "EffectCatchPattern.create";
    check_arity(OPERATION, args, 3, 4)?;
    let effect = TypeChild::parse(OPERATION, &args[0])?;
    let operation = IdentifierChild::parse(OPERATION, &args[1])?;
    let resume = IdentifierChild::parse(OPERATION, &args[2])?;
    let parameters = pattern_list(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::EffectCatchPattern,
        NodeState::EffectCatchPattern(EffectCatchPatternData {
            effect,
            operation,
            resume,
            parameters,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::EffectCatchPattern(data) = &node.state else {
        return Err(node.invalid(member, "not an effect catch pattern"));
    };
    match member {
        "parameters" => Ok(pattern_list_value(&data.parameters)),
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
        "getEffect" | "getOperation" | "getResume" => (0, 0),
        "setEffect" | "setOperation" | "setResume" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::EffectCatchPattern(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an effect catch pattern"));
    };
    match member {
        "getEffect" => Ok(data.effect.value()),
        "setEffect" => {
            data.effect = TypeChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getOperation" => Ok(data.operation.value()),
        "setOperation" => {
            data.operation = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getResume" => Ok(data.resume.value()),
        "setResume" => {
            data.resume = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
