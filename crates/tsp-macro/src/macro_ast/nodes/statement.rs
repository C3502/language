//! Closed state, typed children and source rendering shared by statement nodes.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::{AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue};
use super::effect_catch_pattern::EffectCatchChild;
use super::identifier::IdentifierChild;
use super::pattern::PatternChild;
use super::type_node::{is_type_node_kind, ExpressionChild, TypeChild};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum VariableKindValue {
    Let,
    Const,
    Using,
}

impl VariableKindValue {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        match value {
            RuntimeValue::Int(0) => Ok(Self::Let),
            RuntimeValue::Int(1) => Ok(Self::Const),
            RuntimeValue::Int(2) => Ok(Self::Using),
            _ => Err(AstError::invalid(operation, "expected VariableKind")),
        }
    }

    pub(in crate::macro_ast) fn value(self) -> RuntimeValue {
        RuntimeValue::Int(match self {
            Self::Let => 0,
            Self::Const => 1,
            Self::Using => 2,
        })
    }

    fn keyword(self) -> &'static str {
        match self {
            Self::Let => "let",
            Self::Const => "const",
            Self::Using => "using",
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct StatementChild(AstHandle);

impl StatementChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected Statement"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_statement_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected Statement"))
    }

    fn from_handle(handle: AstHandle) -> Self {
        Self(handle)
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }

    fn kind(&self) -> AstNodeKind {
        self.0.borrow().kind()
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct BlockChild(AstHandle);

impl BlockChild {
    pub(in crate::macro_ast) fn empty() -> Self {
        Self(Rc::new(RefCell::new(AstNode::new(
            AstNodeKind::BlockStatement,
            super::super::core::NodeState::Statement(StatementData::Block {
                statements: Vec::new(),
            }),
        ))))
    }

    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected BlockStatement"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::BlockStatement);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected BlockStatement"))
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

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct CatchChild(AstHandle);

impl CatchChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected CatchClause"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::CatchClause);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected CatchClause"))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct BindingChild(AstHandle);

impl BindingChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected BindingPattern"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| is_binding_pattern_kind(node.kind()));
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected BindingPattern"))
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

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct LoopBinding {
    target: LoopBindingTarget,
    kind: Option<VariableKindValue>,
    is_await: bool,
    type_node: Option<TypeChild>,
}

#[derive(Clone, Debug)]
enum LoopBindingTarget {
    Pattern(BindingChild),
    /// `for (obj.key in/of items)` is valid syntax, but the public
    /// `LoopBinding` contract only exposes a binding pattern. Keep the full
    /// expression typed internally so canonical rendering and child detachment
    /// remain lossless.
    Expression(ExpressionChild),
}

impl LoopBinding {
    pub(in crate::macro_ast) fn plain(binding: BindingChild) -> Self {
        Self {
            target: LoopBindingTarget::Pattern(binding),
            kind: None,
            is_await: false,
            type_node: None,
        }
    }

    pub(in crate::macro_ast) fn declaration(
        binding: BindingChild,
        kind: VariableKindValue,
        is_await: bool,
        type_node: Option<TypeChild>,
    ) -> Self {
        Self {
            target: LoopBindingTarget::Pattern(binding),
            kind: Some(kind),
            is_await,
            type_node,
        }
    }

    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        BindingChild::parse(operation, value).map(Self::plain)
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        match &self.target {
            LoopBindingTarget::Pattern(binding) => binding.value(),
            LoopBindingTarget::Expression(expression) => expression.value(),
        }
    }

    pub(in crate::macro_ast) fn set_binding(&mut self, binding: BindingChild) {
        self.target = LoopBindingTarget::Pattern(binding);
    }

    fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_await {
            rendered.push_str("await ");
        }
        if let Some(kind) = self.kind {
            rendered.push_str(kind.keyword());
            rendered.push(' ');
        }
        match &self.target {
            LoopBindingTarget::Pattern(binding) => rendered.push_str(&binding.render()),
            LoopBindingTarget::Expression(expression) => rendered.push_str(&expression.render()),
        }
        if let Some(type_node) = &self.type_node {
            rendered.push_str(": ");
            rendered.push_str(&type_node.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match &mut self.target {
            LoopBindingTarget::Pattern(binding) => binding.detach(),
            LoopBindingTarget::Expression(expression) => expression.detach(),
        }
        if let Some(type_node) = &mut self.type_node {
            type_node.detach();
        }
    }

    pub(in crate::macro_ast) fn expression(expression: ExpressionChild) -> Self {
        Self {
            target: LoopBindingTarget::Expression(expression),
            kind: None,
            is_await: false,
            type_node: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeParameterChild(AstHandle);

impl TypeParameterChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected TypeParameter"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::TypeParameter);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected TypeParameter"))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    /// Whether this parameter introduces an escaping effect row (`<T with E>`).
    pub(in crate::macro_ast) fn is_effect_row(&self) -> bool {
        match &self.0.borrow().state {
            NodeState::TypeParameter(data) => data.is_effect_row,
            _ => false,
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }

    pub(in crate::macro_ast) fn handle(&self) -> AstHandle {
        Rc::clone(&self.0)
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum StatementOrExpressionChild {
    Statement(StatementChild),
    Expression(ExpressionChild),
}

impl StatementOrExpressionChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(
                operation,
                "expected Statement or Expression",
            ));
        };
        let kind = handle
            .try_borrow()
            .map_err(|_| AstError::invalid(operation, "AST node is already borrowed"))?
            .kind();
        if is_statement_kind(kind) {
            Ok(Self::Statement(StatementChild::from_handle(handle)))
        } else if super::expression::is_expression_kind(kind) {
            ExpressionChild::parse(operation, value).map(Self::Expression)
        } else {
            Err(AstError::invalid(
                operation,
                "expected Statement or Expression",
            ))
        }
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        match self {
            Self::Statement(child) => child.value(),
            Self::Expression(child) => child.value(),
        }
    }

    fn render(&self) -> String {
        match self {
            Self::Statement(child) => child.render(),
            Self::Expression(child) => child.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Statement(child) => child.detach(),
            Self::Expression(child) => child.detach(),
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum ExpressionOrTypeChild {
    Expression(ExpressionChild),
    Type(TypeChild),
}

impl ExpressionOrTypeChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(
                operation,
                "expected Expression or TypeNode",
            ));
        };
        let kind = handle
            .try_borrow()
            .map_err(|_| AstError::invalid(operation, "AST node is already borrowed"))?
            .kind();
        if super::expression::is_expression_kind(kind) {
            ExpressionChild::parse(operation, value).map(Self::Expression)
        } else if is_type_node_kind(kind) {
            TypeChild::parse(operation, value).map(Self::Type)
        } else {
            Err(AstError::invalid(
                operation,
                "expected Expression or TypeNode",
            ))
        }
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        match self {
            Self::Expression(child) => child.value(),
            Self::Type(child) => child.value(),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Expression(child) => child.render(),
            Self::Type(child) => child.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Expression(child) => child.detach(),
            Self::Type(child) => child.detach(),
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum ExpressionOrBlockChild {
    Expression(ExpressionChild),
    Block(BlockChild),
}

impl ExpressionOrBlockChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(
                operation,
                "expected Expression or BlockStatement",
            ));
        };
        let kind = handle
            .try_borrow()
            .map_err(|_| AstError::invalid(operation, "AST node is already borrowed"))?
            .kind();
        if super::expression::is_expression_kind(kind) {
            ExpressionChild::parse(operation, value).map(Self::Expression)
        } else if kind == AstNodeKind::BlockStatement {
            BlockChild::parse(operation, value).map(Self::Block)
        } else {
            Err(AstError::invalid(
                operation,
                "expected Expression or BlockStatement",
            ))
        }
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        match self {
            Self::Expression(child) => child.value(),
            Self::Block(child) => child.value(),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Expression(child) => child.render(),
            Self::Block(child) => child.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Expression(child) => child.detach(),
            Self::Block(child) => child.detach(),
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum StatementData {
    Block {
        statements: Vec<StatementChild>,
    },
    Variable {
        variable_kind: VariableKindValue,
        pattern: BindingChild,
        type_node: Option<TypeChild>,
        initializer: Option<ExpressionChild>,
        is_await: bool,
        is_exported: bool,
    },
    Type {
        identifier: IdentifierChild,
        type_parameters: Vec<TypeParameterChild>,
        type_node: TypeChild,
        is_exported: bool,
    },
    If {
        condition: ExpressionChild,
        then_branch: StatementChild,
        else_branch: Option<StatementChild>,
    },
    While {
        label: Option<IdentifierChild>,
        condition: ExpressionChild,
        body: StatementChild,
    },
    DoWhile {
        label: Option<IdentifierChild>,
        condition: ExpressionChild,
        body: StatementChild,
    },
    For {
        label: Option<IdentifierChild>,
        initializer: Option<StatementOrExpressionChild>,
        condition: Option<ExpressionChild>,
        update: Option<ExpressionChild>,
        body: StatementChild,
    },
    ForIn {
        label: Option<IdentifierChild>,
        binding: LoopBinding,
        expression: ExpressionChild,
        body: StatementChild,
    },
    ForOf {
        label: Option<IdentifierChild>,
        binding: LoopBinding,
        expression: ExpressionChild,
        body: StatementChild,
        is_await: bool,
    },
    Return {
        value: Option<ExpressionOrTypeChild>,
    },
    Throw {
        value: ExpressionChild,
    },
    Break {
        label: Option<IdentifierChild>,
    },
    Continue {
        label: Option<IdentifierChild>,
    },
    Try {
        body: BlockChild,
        catches: Vec<CatchChild>,
        finally_block: Option<BlockChild>,
    },
    Catch {
        pattern: Option<PatternChild>,
        effect: Option<EffectCatchChild>,
        guard: Option<ExpressionChild>,
        body: BlockChild,
    },
    Expression {
        expression: ExpressionChild,
        has_semicolon: bool,
    },
    /// Internal type-computation items. They are represented as generic
    /// statements because `std/ast` has no public subtype for type-level
    /// `match`, `yield`, or a block tail.
    TypeMatch {
        type_match: TypeChild,
    },
    TypeYield {
        type_node: TypeChild,
    },
    TypeTail {
        type_node: TypeChild,
    },
}

impl StatementData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Block { statements } => {
                let mut rendered = String::from("{");
                if !statements.is_empty() {
                    rendered.push(' ');
                    let statements = statements
                        .iter()
                        .map(StatementChild::render)
                        .collect::<Vec<_>>();
                    for (index, statement) in statements.iter().enumerate() {
                        if index > 0 {
                            let previous = statements[index - 1].trim_end();
                            if previous.ends_with(';') {
                                rendered.push(' ');
                            } else {
                                rendered.push('\n');
                            }
                        }
                        rendered.push_str(statement);
                    }
                    rendered.push(' ');
                }
                rendered.push('}');
                rendered
            }
            Self::Variable {
                variable_kind,
                pattern,
                type_node,
                initializer,
                is_await,
                is_exported,
            } => {
                let mut rendered = String::new();
                if *is_exported {
                    rendered.push_str("export ");
                }
                if *is_await {
                    rendered.push_str("await ");
                }
                rendered.push_str(variable_kind.keyword());
                rendered.push(' ');
                rendered.push_str(&pattern.render());
                if let Some(type_node) = type_node {
                    rendered.push_str(": ");
                    rendered.push_str(&type_node.render());
                }
                if let Some(initializer) = initializer {
                    rendered.push_str(" = ");
                    rendered.push_str(&initializer.render());
                }
                rendered.push(';');
                rendered
            }
            Self::Type {
                identifier,
                type_parameters,
                type_node,
                is_exported,
            } => {
                let mut rendered = String::new();
                if *is_exported {
                    rendered.push_str("export ");
                }
                rendered.push_str("type ");
                rendered.push_str(&identifier.render());
                if !type_parameters.is_empty() {
                    rendered.push('<');
                    rendered.push_str(
                        &type_parameters
                            .iter()
                            .map(|parameter| parameter.0.borrow().render())
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    rendered.push('>');
                }
                rendered.push_str(" = ");
                rendered.push_str(&type_node.render());
                rendered.push(';');
                rendered
            }
            Self::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let then_is_nested_if =
                    else_branch.is_some() && then_branch.kind() == AstNodeKind::IfStatement;
                let mut rendered = format!(
                    "if ({}) {}",
                    condition.render(),
                    render_branch(then_branch, then_is_nested_if)
                );
                if let Some(else_branch) = else_branch {
                    rendered.push_str(" else ");
                    rendered.push_str(&else_branch.render());
                }
                rendered
            }
            Self::While {
                label,
                condition,
                body,
            } => format!(
                "{}while ({}) {}",
                render_label(label),
                condition.render(),
                body.render()
            ),
            Self::DoWhile {
                label,
                condition,
                body,
            } => format!(
                "{}do {} while ({});",
                render_label(label),
                body.render(),
                condition.render()
            ),
            Self::For {
                label,
                initializer,
                condition,
                update,
                body,
            } => {
                let initializer = initializer
                    .as_ref()
                    .map_or_else(String::new, render_for_initializer);
                let condition = condition
                    .as_ref()
                    .map_or_else(String::new, ExpressionChild::render);
                let update = update
                    .as_ref()
                    .map_or_else(String::new, ExpressionChild::render);
                format!(
                    "{}for ({initializer}; {condition}; {update}) {}",
                    render_label(label),
                    body.render()
                )
            }
            Self::ForIn {
                label,
                binding,
                expression,
                body,
            } => format!(
                "{}for ({} in {}) {}",
                render_label(label),
                binding.render(),
                expression.render(),
                body.render()
            ),
            Self::ForOf {
                label,
                binding,
                expression,
                body,
                is_await,
            } => format!(
                "{}for{} ({} of {}) {}",
                render_label(label),
                if *is_await { " await" } else { "" },
                binding.render(),
                expression.render(),
                body.render()
            ),
            Self::Return { value } => match value {
                Some(value) => format!("return {};", value.render()),
                None => "return;".into(),
            },
            Self::Throw { value } => format!("throw {};", value.render()),
            Self::Break { label } => format!("break{};", render_label_suffix(label)),
            Self::Continue { label } => format!("continue{};", render_label_suffix(label)),
            Self::Try {
                body,
                catches,
                finally_block,
            } => {
                let mut rendered = format!("try {}", body.render());
                for catch in catches {
                    rendered.push(' ');
                    rendered.push_str(&catch.render());
                }
                if let Some(finally_block) = finally_block {
                    rendered.push_str(" finally ");
                    rendered.push_str(&finally_block.render());
                }
                rendered
            }
            Self::Catch {
                pattern,
                effect,
                guard,
                body,
            } => {
                let mut rendered = String::from("catch");
                if let Some(effect) = effect {
                    rendered.push_str(" (");
                    rendered.push_str(&effect.render());
                    rendered.push(')');
                } else if let Some(pattern) = pattern {
                    rendered.push_str(" (");
                    rendered.push_str(&pattern.render());
                    rendered.push(')');
                }
                if let Some(guard) = guard {
                    rendered.push_str(" if (");
                    rendered.push_str(&guard.render());
                    rendered.push(')');
                }
                rendered.push(' ');
                rendered.push_str(&body.render());
                rendered
            }
            Self::Expression {
                expression,
                has_semicolon,
            } => {
                let mut rendered = expression.render();
                if *has_semicolon {
                    rendered.push(';');
                }
                rendered
            }
            Self::TypeMatch { type_match } => type_match.render(),
            Self::TypeYield { type_node } => format!("yield {};", type_node.render()),
            Self::TypeTail { type_node } => type_node.render(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Block { statements } => {
                for statement in statements {
                    statement.detach();
                }
            }
            Self::Variable {
                pattern,
                type_node,
                initializer,
                ..
            } => {
                pattern.detach();
                if let Some(type_node) = type_node {
                    type_node.detach();
                }
                if let Some(initializer) = initializer {
                    initializer.detach();
                }
            }
            Self::Type {
                identifier,
                type_parameters,
                type_node,
                ..
            } => {
                identifier.detach();
                for parameter in type_parameters {
                    parameter.detach();
                }
                type_node.detach();
            }
            Self::If {
                condition,
                then_branch,
                else_branch,
            } => {
                condition.detach();
                then_branch.detach();
                if let Some(else_branch) = else_branch {
                    else_branch.detach();
                }
            }
            Self::While {
                label,
                condition,
                body,
            }
            | Self::DoWhile {
                label,
                condition,
                body,
            } => {
                if let Some(label) = label {
                    label.detach();
                }
                condition.detach();
                body.detach();
            }
            Self::For {
                label,
                initializer,
                condition,
                update,
                body,
            } => {
                if let Some(label) = label {
                    label.detach();
                }
                if let Some(initializer) = initializer {
                    initializer.detach();
                }
                if let Some(condition) = condition {
                    condition.detach();
                }
                if let Some(update) = update {
                    update.detach();
                }
                body.detach();
            }
            Self::ForIn {
                label,
                binding,
                expression,
                body,
            }
            | Self::ForOf {
                label,
                binding,
                expression,
                body,
                ..
            } => {
                if let Some(label) = label {
                    label.detach();
                }
                binding.detach();
                expression.detach();
                body.detach();
            }
            Self::Return { value } => {
                if let Some(value) = value {
                    value.detach();
                }
            }
            Self::Throw { value } => value.detach(),
            Self::Break { label } | Self::Continue { label } => {
                if let Some(label) = label {
                    label.detach();
                }
            }
            Self::Try {
                body,
                catches,
                finally_block,
            } => {
                body.detach();
                for catch in catches {
                    catch.detach();
                }
                if let Some(finally_block) = finally_block {
                    finally_block.detach();
                }
            }
            Self::Catch {
                pattern,
                effect,
                guard,
                body,
            } => {
                if let Some(pattern) = pattern {
                    pattern.detach();
                }
                if let Some(effect) = effect {
                    effect.detach();
                }
                if let Some(guard) = guard {
                    guard.detach();
                }
                body.detach();
            }
            Self::Expression { expression, .. } => expression.detach(),
            Self::TypeMatch { type_match } => type_match.detach(),
            Self::TypeYield { type_node } | Self::TypeTail { type_node } => type_node.detach(),
        }
    }
}

fn render_branch(statement: &StatementChild, force_block: bool) -> String {
    let rendered = statement.render();
    if force_block && statement.kind() != AstNodeKind::BlockStatement {
        format!("{{ {rendered} }}")
    } else {
        rendered
    }
}

fn render_label(label: &Option<IdentifierChild>) -> String {
    label
        .as_ref()
        .map_or_else(String::new, |label| format!("{}: ", label.render()))
}

fn render_label_suffix(label: &Option<IdentifierChild>) -> String {
    label
        .as_ref()
        .map_or_else(String::new, |label| format!(" {}", label.render()))
}

fn render_for_initializer(initializer: &StatementOrExpressionChild) -> String {
    let rendered = initializer.render();
    match initializer {
        StatementOrExpressionChild::Statement(_) => {
            rendered.strip_suffix(';').unwrap_or(&rendered).to_owned()
        }
        StatementOrExpressionChild::Expression(_) => rendered,
    }
}

pub(in crate::macro_ast) fn statement_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<StatementChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| StatementChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Statement[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn catch_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<CatchChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| CatchChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected CatchClause[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn optional_statement(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<StatementChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => StatementChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn optional_statement_or_expression(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<StatementOrExpressionChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => StatementOrExpressionChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn optional_expression_or_type(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<ExpressionOrTypeChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => ExpressionOrTypeChild::parse(operation, value).map(Some),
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

pub(in crate::macro_ast) fn optional_pattern(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<PatternChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => PatternChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn optional_expression(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<ExpressionChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => ExpressionChild::parse(operation, value).map(Some),
    }
}

pub(in crate::macro_ast) fn optional_block(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<BlockChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value) => BlockChild::parse(operation, value).map(Some),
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

fn handles_value(handles: impl IntoIterator<Item = AstHandle>) -> RuntimeValue {
    RuntimeValue::array(
        handles
            .into_iter()
            .map(RuntimeValue::from_ast_handle)
            .collect(),
    )
}

pub(in crate::macro_ast) fn statement_list_value(statements: &[StatementChild]) -> RuntimeValue {
    handles_value(statements.iter().map(StatementChild::handle))
}

pub(in crate::macro_ast) fn catch_list_value(catches: &[CatchChild]) -> RuntimeValue {
    handles_value(catches.iter().map(CatchChild::handle))
}

pub(in crate::macro_ast) fn type_parameter_list_value(
    parameters: &[TypeParameterChild],
) -> RuntimeValue {
    handles_value(parameters.iter().map(TypeParameterChild::handle))
}

pub(in crate::macro_ast) fn type_parameter_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<TypeParameterChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| TypeParameterChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected TypeParameter[] or undefined",
        )),
    }
}

fn is_binding_pattern_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::BindingPattern | AstNodeKind::IdentifierPattern | AstNodeKind::ArrayPattern
    )
}

pub(in crate::macro_ast) fn is_statement_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Statement
            | AstNodeKind::Declaration
            | AstNodeKind::AnnotationDeclaration
            | AstNodeKind::BlockStatement
            | AstNodeKind::BreakStatement
            | AstNodeKind::ClassDeclaration
            | AstNodeKind::ContinueStatement
            | AstNodeKind::DeclareGlobalDeclaration
            | AstNodeKind::DoWhileStatement
            | AstNodeKind::EffectDeclaration
            | AstNodeKind::EnumDeclaration
            | AstNodeKind::ExportDeclaration
            | AstNodeKind::ExportDefaultDeclaration
            | AstNodeKind::ExpressionStatement
            | AstNodeKind::ForInStatement
            | AstNodeKind::ForOfStatement
            | AstNodeKind::ForStatement
            | AstNodeKind::FunctionDeclaration
            | AstNodeKind::IfStatement
            | AstNodeKind::ImportDeclaration
            | AstNodeKind::InterfaceDeclaration
            | AstNodeKind::IterationStatement
            | AstNodeKind::MacroDeclaration
            | AstNodeKind::NamespaceDeclaration
            | AstNodeKind::ReturnStatement
            | AstNodeKind::TryStatement
            | AstNodeKind::TypeDeclaration
            | AstNodeKind::TypeStatement
            | AstNodeKind::VariableStatement
            | AstNodeKind::WhileStatement
    )
}
