//! Closed state shared by all concrete `TypeNode` runtimes.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue};
use super::identifier::IdentifierChild;
use super::keyword_type::KeywordTypeValue;
use super::literal_type::LiteralTypeValue;
use super::qualified_name::NameChild;
use super::tuple_element::TupleElementChild;
use super::type_match_arm::TypeMatchArmChild;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

/// A validated concrete (or bridged abstract) type child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeChild(AstHandle);

impl TypeChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected TypeNode"));
        };
        Self::from_handle(operation, handle)
    }

    pub(in crate::macro_ast) fn from_handle(
        operation: &str,
        handle: AstHandle,
    ) -> Result<Self, AstError> {
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_type_node_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected TypeNode"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }

    fn render_at(&self, minimum: u8) -> String {
        let precedence = self.0.borrow().type_precedence();
        let rendered = self.render();
        if precedence.is_some_and(|precedence| precedence < minimum) {
            format!("({rendered})")
        } else {
            rendered
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

/// A validated expression-position child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ExpressionChild(AstHandle);

impl ExpressionChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Expression"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| super::expression::is_expression_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Expression"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn render_at(&self, minimum: u8) -> String {
        super::expression::render_expression_at(&self.0.borrow(), minimum)
    }

    pub(in crate::macro_ast) fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum TypeNodeData {
    Reference {
        target: NameChild,
        type_arguments: Vec<TypeChild>,
        effect_arguments: Vec<TypeChild>,
    },
    Union {
        types: Vec<TypeChild>,
    },
    Intersection {
        types: Vec<TypeChild>,
    },
    Array {
        element_type: TypeChild,
        is_readonly: bool,
    },
    Tuple {
        elements: Vec<TupleElementChild>,
        is_readonly: bool,
    },
    Literal(LiteralTypeValue),
    /// Source-only literal type forms that are not represented by the public
    /// `std/ast LiteralType` contract (`null` and `undefined`).
    SpecialLiteral(SpecialLiteralTypeValue),
    /// A source-only wildcard used as a type-match pattern. The public
    /// contract has no wildcard type subtype, but keeping it typed prevents
    /// its spelling from depending on an opaque source slice.
    Wildcard,
    Keyword(KeywordTypeValue),
    Query {
        expression: ExpressionChild,
    },
    IndexedAccess {
        object_type: TypeChild,
        index_type: TypeChild,
    },
    Infer {
        identifier: IdentifierChild,
        constraint: Option<TypeChild>,
    },
    Match {
        subject: TypeChild,
        arms: Vec<TypeMatchArmChild>,
    },
    Conditional {
        check_type: TypeChild,
        extends_type: TypeChild,
        then_type: TypeChild,
        else_type: TypeChild,
    },
    Parenthesized {
        type_node: TypeChild,
    },
    /// Internal fallback for parser-accepted `readonly` forms that do not
    /// have a dedicated public subtype. The nested type stays structured.
    Readonly {
        type_node: TypeChild,
    },
}

impl TypeNodeData {
    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Reference {
                target,
                type_arguments,
                effect_arguments,
            } => {
                target.detach();
                for argument in type_arguments {
                    argument.detach();
                }
                for argument in effect_arguments {
                    argument.detach();
                }
            }
            Self::Union { types } | Self::Intersection { types } => {
                for ty in types {
                    ty.detach();
                }
            }
            Self::Array { element_type, .. } => element_type.detach(),
            Self::Tuple { elements, .. } => {
                for element in elements {
                    element.detach();
                }
            }
            Self::Literal(_) | Self::SpecialLiteral(_) | Self::Wildcard | Self::Keyword(_) => {}
            Self::Query { expression } => expression.detach(),
            Self::IndexedAccess {
                object_type,
                index_type,
            } => {
                object_type.detach();
                index_type.detach();
            }
            Self::Infer {
                identifier,
                constraint,
            } => {
                identifier.detach();
                if let Some(constraint) = constraint {
                    constraint.detach();
                }
            }
            Self::Match { subject, arms } => {
                subject.detach();
                for arm in arms {
                    arm.detach();
                }
            }
            Self::Conditional {
                check_type,
                extends_type,
                then_type,
                else_type,
            } => {
                check_type.detach();
                extends_type.detach();
                then_type.detach();
                else_type.detach();
            }
            Self::Parenthesized { type_node } | Self::Readonly { type_node } => type_node.detach(),
        }
    }

    pub(in crate::macro_ast) fn render_with_source(&self, source: Option<&str>) -> String {
        match self {
            Self::Reference {
                target,
                type_arguments,
                effect_arguments,
            } => {
                let mut rendered = target.render();
                rendered.push_str(&render_type_argument_list(type_arguments, effect_arguments));
                rendered
            }
            Self::Union { types } => render_joined(types, " | ", PREC_INTERSECTION),
            Self::Intersection { types } => render_joined(types, " & ", PREC_READONLY),
            Self::Array {
                element_type,
                is_readonly,
            } => format!(
                "{}{}[]",
                if *is_readonly { "readonly " } else { "" },
                element_type.render_at(PREC_POSTFIX)
            ),
            Self::Tuple {
                elements,
                is_readonly,
            } => format!(
                "{}[{}]",
                if *is_readonly { "readonly " } else { "" },
                elements
                    .iter()
                    .map(TupleElementChild::render)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Literal(value) => source.map_or_else(|| value.render(), str::to_owned),
            Self::SpecialLiteral(value) => value.render().to_owned(),
            Self::Wildcard => "_".into(),
            Self::Keyword(value) => value.render(),
            Self::Query { expression } => format!("typeof {}", expression.render()),
            Self::IndexedAccess {
                object_type,
                index_type,
            } => format!(
                "{}[{}]",
                object_type.render_at(PREC_POSTFIX),
                index_type.render()
            ),
            Self::Infer {
                identifier,
                constraint,
            } => {
                let mut rendered = format!("infer {}", identifier.render());
                if let Some(constraint) = constraint {
                    rendered.push_str(" extends ");
                    rendered.push_str(&constraint.render());
                }
                rendered
            }
            Self::Match { subject, arms } => format!(
                "match ({}) {{ {} }}",
                subject.render(),
                arms.iter()
                    .map(TypeMatchArmChild::render)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Conditional {
                check_type,
                extends_type,
                then_type,
                else_type,
            } => format!(
                "{} extends {} ? {} : {}",
                check_type.render_at(PREC_UNION),
                extends_type.render_at(PREC_UNION),
                then_type.render(),
                else_type.render()
            ),
            Self::Parenthesized { type_node } => format!("({})", type_node.render()),
            Self::Readonly { type_node } => format!("readonly {}", type_node.render()),
        }
    }

    fn precedence(&self) -> u8 {
        match self {
            Self::Conditional { .. } => PREC_CONDITIONAL,
            Self::Infer {
                constraint: Some(_),
                ..
            } => PREC_CONDITIONAL,
            Self::Union { .. } => PREC_UNION,
            Self::Intersection { .. } => PREC_INTERSECTION,
            Self::Array {
                is_readonly: true, ..
            }
            | Self::Tuple {
                is_readonly: true, ..
            } => PREC_READONLY,
            Self::Array { .. } | Self::IndexedAccess { .. } => PREC_POSTFIX,
            Self::Reference { .. }
            | Self::Tuple { .. }
            | Self::Literal(_)
            | Self::SpecialLiteral(_)
            | Self::Wildcard
            | Self::Keyword(_)
            | Self::Query { .. }
            | Self::Infer {
                constraint: None, ..
            }
            | Self::Match { .. }
            | Self::Parenthesized { .. }
            | Self::Readonly { .. } => PREC_PRIMARY,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::macro_ast) enum SpecialLiteralTypeValue {
    Null,
    Undefined,
}

impl SpecialLiteralTypeValue {
    fn render(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Undefined => "undefined",
        }
    }
}

impl AstNode {
    fn type_precedence(&self) -> Option<u8> {
        match &self.state {
            NodeState::TypeNode(data) => Some(data.precedence()),
            _ => None,
        }
    }
}

const PREC_CONDITIONAL: u8 = 1;
const PREC_UNION: u8 = 2;
const PREC_INTERSECTION: u8 = 3;
const PREC_READONLY: u8 = 4;
const PREC_POSTFIX: u8 = 5;
const PREC_PRIMARY: u8 = 6;

fn render_joined(types: &[TypeChild], separator: &str, minimum: u8) -> String {
    types
        .iter()
        .map(|ty| ty.render_at(minimum))
        .collect::<Vec<_>>()
        .join(separator)
}

pub(in crate::macro_ast) fn optional_type(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<TypeChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => TypeChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn optional_identifier(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<IdentifierChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => IdentifierChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn type_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<TypeChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| TypeChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected TypeNode[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn type_list_value(types: &[TypeChild]) -> RuntimeValue {
    RuntimeValue::array(types.iter().map(TypeChild::value).collect())
}

pub(in crate::macro_ast) fn optional_bool(
    operation: &str,
    field: &str,
    value: Option<&RuntimeValue>,
) -> Result<bool, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(false),
        Some(RuntimeValue::Bool(value)) => Ok(*value),
        Some(_) => Err(AstError::invalid(
            operation,
            format!("expected Boolean {field} or undefined"),
        )),
    }
}

pub(in crate::macro_ast) fn required_bool(
    operation: &str,
    field: &str,
    value: &RuntimeValue,
) -> Result<bool, AstError> {
    match value {
        RuntimeValue::Bool(value) => Ok(*value),
        _ => Err(AstError::invalid(
            operation,
            format!("expected Boolean {field}"),
        )),
    }
}

pub(in crate::macro_ast) fn tuple_element_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<TupleElementChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| TupleElementChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected TupleElement[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn type_match_arm_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<TypeMatchArmChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| TypeMatchArmChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected TypeMatchArm[] or undefined",
        )),
    }
}

/// Renders a `<...>` type-argument list with an optional trailing `with`
/// effect row. Data type arguments precede `with`; effect-row items follow.
pub(in crate::macro_ast) fn render_type_argument_list(
    type_arguments: &[TypeChild],
    effect_arguments: &[TypeChild],
) -> String {
    if type_arguments.is_empty() && effect_arguments.is_empty() {
        return String::new();
    }
    let mut rendered = String::from("<");
    rendered.push_str(
        &type_arguments
            .iter()
            .map(TypeChild::render)
            .collect::<Vec<_>>()
            .join(", "),
    );
    if !effect_arguments.is_empty() {
        if !type_arguments.is_empty() {
            rendered.push(' ');
        }
        rendered.push_str("with ");
        rendered.push_str(
            &effect_arguments
                .iter()
                .map(TypeChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    rendered.push('>');
    rendered
}

/// Renders a trailing `with E1, E2` escaping-effect clause.
pub(in crate::macro_ast) fn render_with_effects(effects: &[TypeChild]) -> String {
    if effects.is_empty() {
        return String::new();
    }
    format!(
        " with {}",
        effects
            .iter()
            .map(TypeChild::render)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub(in crate::macro_ast) fn children_value(
    children: impl IntoIterator<Item = AstHandle>,
) -> RuntimeValue {
    RuntimeValue::array(
        children
            .into_iter()
            .map(RuntimeValue::from_ast_handle)
            .collect(),
    )
}

pub(in crate::macro_ast) fn is_type_node_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::TypeNode
            | AstNodeKind::TypeReference
            | AstNodeKind::UnionType
            | AstNodeKind::IntersectionType
            | AstNodeKind::ArrayType
            | AstNodeKind::TupleType
            | AstNodeKind::LiteralType
            | AstNodeKind::KeywordType
            | AstNodeKind::TypeQuery
            | AstNodeKind::IndexedAccessType
            | AstNodeKind::InferType
            | AstNodeKind::TypeMatch
            | AstNodeKind::ConditionalType
            | AstNodeKind::ParenthesizedType
    )
}
