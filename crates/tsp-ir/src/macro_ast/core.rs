//! Shared storage, source rendering and checked dispatch for AST values.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;

use super::member_contract::{member_kind, Member};
use super::nodes::{
    self, annotation::AnnotationData, class_member::ClassMemberData, diagnostic::DiagnosticData,
    expression::ExpressionData, interface_member::InterfaceMemberData,
    interpolation::InterpolationData, literal::LiteralData, match_arm::MatchArmData,
    parameter::ParameterData, pattern::PatternData, qualified_name::QualifiedNameData,
    quote_expression::QuoteData, semantic_type::SemanticTypeData, source_file::SourceFileData,
    source_position::SourcePositionData, statement::StatementData, tuple_element::TupleElementData,
    type_checker::TypeCheckerData, type_match_arm::TypeMatchArmData, type_node::TypeNodeData,
    type_parameter::TypeParameterData,
};
use super::{dispatch, AstError, AstNodeKind, RuntimeValue, ValueResult};

pub type AstHandle = Rc<RefCell<AstNode>>;

/// A byte-for-byte copy of source text at an offset in a rendered fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderedOrigin {
    pub(crate) offset: u32,
    pub(crate) span: Span,
}

impl RenderedOrigin {
    /// Keeps the part copied by an edit and translates its output offset.
    pub(crate) fn copy(self, start: u32, end: u32, dest: u32) -> Option<Self> {
        let from = start.max(self.offset);
        let to = end.min(self.offset + self.span.len());
        (from < to).then(|| {
            let origin_start = self.span.start + (from - self.offset);
            Self {
                offset: dest + (from - start),
                span: Span::new(self.span.source, origin_start, origin_start + (to - from)),
            }
        })
    }
}

/// Rendered syntax with out-of-band hygiene ranges and original quote bytes.
#[derive(Clone, Debug, Default)]
pub(crate) struct RenderedText {
    pub(crate) text: String,
    pub(crate) origins: Vec<RenderedOrigin>,
    pub(crate) raw_ranges: Vec<(u32, u32)>,
}

impl RenderedText {
    pub(crate) fn join(parts: impl IntoIterator<Item = Self>) -> Self {
        let mut result = Self::default();
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                result.text.push('\n');
            }
            result.append(part);
        }
        result
    }

    pub(crate) fn append(&mut self, other: Self) {
        let offset = self.text.len() as u32;
        self.text.push_str(&other.text);
        self.origins
            .extend(other.origins.into_iter().map(|mut origin| {
                origin.offset += offset;
                origin
            }));
        self.raw_ranges.extend(
            other
                .raw_ranges
                .into_iter()
                .map(|(start, end)| (offset + start, offset + end)),
        );
    }
}

impl From<String> for RenderedText {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

/// Source-backed identifier slot, including an empty range for an anonymous function.
#[derive(Clone, Debug)]
pub(super) struct FunctionIdentifier {
    pub(super) range: Range<usize>,
    pub(super) originally_named: bool,
    pub(super) value: Option<AstHandle>,
}

/// Node-specific state is closed; it never participates in generic field lookup.
#[derive(Clone, Debug)]
pub(super) enum NodeState {
    Identifier(String),
    Diagnostic(DiagnosticData),
    SourcePosition(SourcePositionData),
    SourceFile(SourceFileData),
    Literal(LiteralData),
    Expression(ExpressionData),
    Interpolation(InterpolationData),
    Annotation(AnnotationData),
    Parameter(ParameterData),
    TypeParameter(TypeParameterData),
    MatchArm(MatchArmData),
    Pattern(PatternData),
    Statement(StatementData),
    ClassMember(ClassMemberData),
    InterfaceMember(InterfaceMemberData),
    QualifiedName(QualifiedNameData),
    TypeNode(TypeNodeData),
    TupleElement(TupleElementData),
    TypeMatchArm(TypeMatchArmData),
    FunctionDeclaration(FunctionIdentifier),
    Quote(QuoteData),
    Rendered(RenderedText),
    TypeChecker(TypeCheckerData),
    SemanticType(SemanticTypeData),
    Bridged,
}

/// A compile-time value carrying one concrete `std/ast` interface.
#[derive(Clone, Debug)]
pub struct AstNode {
    kind: AstNodeKind,
    pub(super) state: NodeState,
    text: String,
    pub(super) position: Option<SourcePositionData>,
    /// Loaded module that owns `position`, for semantic model queries.
    source_module: Option<ModuleId>,
}

impl AstNode {
    pub(super) fn new(kind: AstNodeKind, state: NodeState) -> Self {
        Self {
            kind,
            state,
            text: String::new(),
            position: None,
            source_module: None,
        }
    }

    /// The concrete interface used by dispatch and diagnostics.
    pub const fn kind(&self) -> AstNodeKind {
        self.kind
    }

    /// Wraps a parsed target without exposing parser-only metadata as fields.
    pub fn bridged(kind: AstNodeKind, text: String, span: Span, source: &SourceFile) -> Self {
        Self::bridged_in_module(kind, text, span, source, None)
    }

    /// Wraps parsed source with its loaded-module provenance.
    pub(crate) fn bridged_in_module(
        kind: AstNodeKind,
        text: String,
        span: Span,
        source: &SourceFile,
        source_module: Option<ModuleId>,
    ) -> Self {
        Self {
            kind,
            text,
            position: Some(SourcePositionData::new(span, source)),
            source_module,
            state: NodeState::Bridged,
        }
    }

    pub(crate) fn set_function_identifier_slot(
        &mut self,
        range: Range<usize>,
        identifier: Option<(String, Span)>,
        source: &SourceFile,
    ) {
        let originally_named = identifier.is_some();
        let value = identifier.map(|(name, span)| {
            let mut node = nodes::identifier::identifier(name);
            node.position = Some(SourcePositionData::new(span, source));
            node.source_module = self.source_module;
            Rc::new(RefCell::new(node))
        });
        self.state = NodeState::FunctionDeclaration(FunctionIdentifier {
            range,
            originally_named,
            value,
        });
    }

    /// Original byte range, when this value comes from parsed source.
    pub fn source_span(&self) -> Option<Span> {
        self.position.as_ref().map(|position| position.span)
    }

    pub(crate) fn source_module(&self) -> Option<ModuleId> {
        self.source_module
    }

    /// Equivalent source text. Hygiene and provenance are stored separately.
    pub fn render(&self) -> String {
        match &self.state {
            NodeState::Identifier(name) => name.clone(),
            NodeState::Literal(data) => data.render(),
            NodeState::Expression(data) => data.render(),
            NodeState::Annotation(data) => data.render(),
            NodeState::Interpolation(data) => data.render(),
            NodeState::Parameter(data) => data.render(),
            NodeState::TypeParameter(data) => data.render(),
            NodeState::MatchArm(data) => data.render(),
            NodeState::Pattern(data) => data.render(),
            NodeState::Statement(data) => data.render(),
            NodeState::ClassMember(data) => data.render(),
            NodeState::InterfaceMember(data) => data.render(),
            NodeState::QualifiedName(data) => data.render(),
            NodeState::TypeNode(data) => data.render(),
            NodeState::TupleElement(data) => data.render(),
            NodeState::TypeMatchArm(data) => data.render(),
            NodeState::FunctionDeclaration(slot) => {
                let mut text = self.text.clone();
                let identifier = slot
                    .value
                    .as_ref()
                    .map(|identifier| identifier.borrow().render());
                if let Some(identifier) = identifier {
                    let inserted = if slot.originally_named {
                        identifier
                    } else {
                        format!(" {identifier}")
                    };
                    text.replace_range(slot.range.clone(), &inserted);
                } else if slot.originally_named {
                    text.replace_range(slot.range.clone(), "");
                }
                text
            }
            NodeState::Quote(data) => data.render_text(),
            NodeState::Rendered(rendered) => rendered.text.clone(),
            NodeState::SemanticType(data) => data.display(),
            NodeState::SourceFile(data) => data.source().text().to_owned(),
            _ => self.text.clone(),
        }
    }

    pub(crate) fn render_fragment(&self) -> RenderedText {
        match &self.state {
            NodeState::Quote(data) => data.render(),
            NodeState::Rendered(rendered) => rendered.clone(),
            _ => self.render().into(),
        }
    }

    /// Deep-copies the node and any mutable syntax children it exposes.
    pub fn clone_node(&self) -> Self {
        let mut cloned = self.clone();
        match &mut cloned.state {
            NodeState::FunctionDeclaration(slot) => {
                slot.value = slot
                    .value
                    .as_ref()
                    .map(|identifier| Rc::new(RefCell::new(identifier.borrow().clone_node())));
            }
            NodeState::QualifiedName(data) => data.detach(),
            NodeState::Expression(data) => data.detach(),
            NodeState::Annotation(data) => data.detach(),
            NodeState::Interpolation(data) => data.detach(),
            NodeState::Parameter(data) => data.detach(),
            NodeState::TypeParameter(data) => data.detach(),
            NodeState::MatchArm(data) => data.detach(),
            NodeState::Quote(data) => data.detach(),
            NodeState::Pattern(data) => data.detach(),
            NodeState::Statement(data) => data.detach(),
            NodeState::ClassMember(data) => data.detach(),
            NodeState::InterfaceMember(data) => data.detach(),
            NodeState::TypeNode(data) => data.detach(),
            NodeState::TupleElement(data) => data.detach(),
            NodeState::TypeMatchArm(data) => data.detach(),
            _ => {}
        }
        cloned
    }

    /// Reads a declared property or returns a declared method bound to its receiver.
    pub fn get_member(&self, receiver: &RuntimeValue, member: &str) -> ValueResult {
        match member_kind(self.kind, member) {
            Some(Member::Method) => Ok(RuntimeValue::bound_method(
                receiver.clone(),
                vec![member.into()],
            )),
            Some(Member::Readonly | Member::Writable) => dispatch::operations(self.kind)
                .read
                .map_or_else(|| Err(self.unsupported(member)), |read| read(self, member)),
            None => Err(self.undeclared(member)),
        }
    }

    /// Writes a declared writable property. Nodes cannot be extended dynamically.
    pub fn set_member(&mut self, member: &str, value: RuntimeValue) -> Result<(), AstError> {
        match member_kind(self.kind, member) {
            Some(Member::Writable) => {
                let write = dispatch::operations(self.kind)
                    .write
                    .ok_or_else(|| self.unsupported(member))?;
                write(self, member, value)
            }
            Some(_) => Err(self.invalid(member, "not a writable property")),
            None => Err(self.undeclared(member)),
        }
    }

    /// Calls a declared AST method. An optional result is absent only for an
    /// implemented method whose signature permits that result.
    pub fn call(
        &mut self,
        receiver: &RuntimeValue,
        member: &str,
        args: &[RuntimeValue],
    ) -> ValueResult {
        match member_kind(self.kind, member) {
            Some(Member::Method) => {}
            Some(_) => return Err(self.invalid(member, "not a method")),
            None => return Err(self.undeclared(member)),
        }
        if self.kind.is_syntax_node() {
            if let Some(value) = nodes::node::invoke_base(self, member, args) {
                return value;
            }
        }
        let invoke = dispatch::operations(self.kind)
            .invoke
            .ok_or_else(|| self.unsupported(member))?;
        invoke(self, receiver, member, args)
    }

    pub(super) fn operation(&self, member: &str) -> String {
        format!("{}.{member}", self.kind.contract_name())
    }

    pub(super) fn unsupported(&self, member: &str) -> AstError {
        AstError::unsupported(self.operation(member))
    }

    pub(super) fn invalid(&self, member: &str, detail: &str) -> AstError {
        AstError::invalid(self.operation(member), detail)
    }

    fn undeclared(&self, member: &str) -> AstError {
        AstError::undeclared(self.kind.contract_name(), member)
    }
}
