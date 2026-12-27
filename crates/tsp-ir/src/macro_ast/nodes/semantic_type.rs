//! Semantic `Type` values backed by one immutable compiler snapshot.

use std::sync::Arc;

use tsp_sema::ty::{is_assignable, is_equivalent, TypeId};

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use crate::eval::host::TypeCheckerSnapshot;
use crate::ir::ORDERING_ENUM;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct SemanticTypeData {
    snapshot: Arc<TypeCheckerSnapshot>,
    ty: TypeId,
}

impl SemanticTypeData {
    pub(in crate::macro_ast) fn display(&self) -> String {
        self.snapshot.model().display_type(self.ty)
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn value(snapshot: Arc<TypeCheckerSnapshot>, ty: TypeId) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        AstNodeKind::Type,
        NodeState::SemanticType(SemanticTypeData { snapshot, ty }),
    ))
}

fn invoke(
    node: &mut AstNode,
    _receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    if !matches!(member, "toString" | "equals" | "compareTo") {
        return Err(node.unsupported(member));
    }
    let expected = usize::from(member != "toString");
    check_arity(&operation, args, expected, expected)?;
    let NodeState::SemanticType(receiver) = &node.state else {
        return Err(node.invalid(member, "not a semantic type"));
    };
    if member == "toString" {
        return Ok(RuntimeValue::String(receiver.display()));
    }
    let Some(operand_node) = args[0].ast_node() else {
        return Err(AstError::invalid(&operation, "expected Type"));
    };
    let NodeState::SemanticType(operand) = &operand_node.state else {
        return Err(AstError::invalid(&operation, "expected Type"));
    };
    if !receiver.snapshot.same_model(&operand.snapshot) {
        return Err(AstError::invalid(
            operation,
            "types belong to different semantic snapshots",
        ));
    }
    let model = receiver.snapshot.model();
    if member == "equals" {
        return Ok(RuntimeValue::Bool(is_equivalent(
            model.types(),
            receiver.ty,
            operand.ty,
        )));
    }
    let variant = match (
        is_assignable(model.world(), receiver.ty, operand.ty),
        is_assignable(model.world(), operand.ty, receiver.ty),
    ) {
        (true, true) => 1,
        (true, false) => 0,
        (false, true) => 2,
        (false, false) => 3,
    };
    Ok(RuntimeValue::Enum {
        enum_id: ORDERING_ENUM,
        variant,
        payload: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::ORDERING_ENUM;
    use tsp_sema::SemanticModel;

    fn variant(left: &RuntimeValue, member: &str, right: &RuntimeValue) -> RuntimeValue {
        let handle = left.ast_handle().unwrap();
        let result = handle
            .borrow_mut()
            .call(left, member, std::slice::from_ref(right))
            .unwrap();
        result
    }

    #[test]
    fn equality_and_ordering_use_type_equivalence_and_subtyping() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/semantic-type-unit.tsp",
            "function narrow(): Int { return 0 }\nfunction wide(): Int | String { return 0 }\nfunction text(): String { return \"\" }\n",
        ));
        let entry = model.modules().entry;
        let narrow_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "narrow")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("narrow function type");
        let wide_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "wide")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("wide function type");
        let different_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "text")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("text function type");
        let snapshot = Arc::new(TypeCheckerSnapshot::new(model, entry));
        let narrow = value(Arc::clone(&snapshot), narrow_type);
        let narrow_again = value(Arc::clone(&snapshot), narrow_type);
        let wide = value(Arc::clone(&snapshot), wide_type);
        let different = value(snapshot, different_type);

        assert_eq!(
            variant(&narrow, "equals", &narrow_again),
            RuntimeValue::Bool(true)
        );
        assert_eq!(variant(&narrow, "equals", &wide), RuntimeValue::Bool(false));
        for (left, right, expected) in [
            (&narrow, &wide, 0),
            (&wide, &narrow, 2),
            (&narrow, &different, 3),
        ] {
            assert_eq!(
                variant(left, "compareTo", right),
                RuntimeValue::Enum {
                    enum_id: ORDERING_ENUM,
                    variant: expected,
                    payload: Vec::new(),
                }
            );
        }
    }
}
