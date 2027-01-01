//! Shared storage, source rendering and checked dispatch for AST values.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;

use super::member_contract::{member_kind, Member};
use super::nodes::{
    self,
    annotation::{AnnotationChild, AnnotationData},
    annotation_declaration::AnnotationDeclarationData,
    class_declaration::ClassDeclarationData,
    class_member::ClassMemberData,
    declare_global_declaration::DeclareGlobalDeclarationData,
    diagnostic::DiagnosticData,
    effect_catch_pattern::EffectCatchPatternData,
    effect_declaration::EffectDeclarationData,
    effect_operation::EffectOperationData,
    enum_declaration::EnumDeclarationData,
    enum_member::EnumMemberData,
    export_declaration::ExportDeclarationData,
    export_default_declaration::ExportDefaultDeclarationData,
    export_specifier::ExportSpecifierData,
    expression::ExpressionData,
    function_declaration::FunctionDeclarationData,
    import_declaration::ImportDeclarationData,
    import_specifier::ImportSpecifierData,
    interface_declaration::InterfaceDeclarationData,
    interface_member::InterfaceMemberData,
    interpolation::InterpolationData,
    literal::LiteralData,
    macro_declaration::MacroDeclarationData,
    match_arm::MatchArmData,
    namespace_declaration::NamespaceDeclarationData,
    parameter::ParameterData,
    pattern::PatternData,
    qualified_name::QualifiedNameData,
    quote_expression::QuoteData,
    semantic_type::SemanticTypeData,
    source_file::SourceFileData,
    source_position::SourcePositionData,
    statement::StatementData,
    tuple_element::TupleElementData,
    type_checker::TypeCheckerData,
    type_declaration::TypeDeclarationData,
    type_match_arm::TypeMatchArmData,
    type_node::TypeNodeData,
    type_parameter::TypeParameterData,
};
use super::{dispatch, AstError, AstNodeKind, RuntimeValue, ValueResult};

pub type AstHandle = Rc<RefCell<AstNode>>;

thread_local! {
    /// Nesting depth for renders that must ignore source snapshots everywhere.
    ///
    /// AST renderers call [`AstNode::render`] recursively through their typed
    /// children. A thread-local guard lets the public deep-render entry point
    /// switch that whole tree to canonical rendering without threading a flag
    /// through every node-specific renderer.
    static DEEP_CANONICAL_RENDER_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct DeepCanonicalRenderGuard;

impl DeepCanonicalRenderGuard {
    fn enter() -> Self {
        DEEP_CANONICAL_RENDER_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self
    }
}

impl Drop for DeepCanonicalRenderGuard {
    fn drop(&mut self) {
        DEEP_CANONICAL_RENDER_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });
    }
}

fn deep_canonical_render_active() -> bool {
    DEEP_CANONICAL_RENDER_DEPTH.with(|depth| depth.get() != 0)
}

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

/// Non-syntax values owned by the compile-time macro host.
#[derive(Clone, Debug)]
pub(super) enum HostState {
    Diagnostic(DiagnosticData),
    SourcePosition(SourcePositionData),
    TypeChecker(TypeCheckerData),
    SemanticType(SemanticTypeData),
}

/// Node-specific state is closed; it never participates in generic field lookup.
#[derive(Clone, Debug)]
pub(super) enum NodeState {
    Identifier(String),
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
    ClassDeclaration(ClassDeclarationData),
    InterfaceDeclaration(InterfaceDeclarationData),
    EffectDeclaration(EffectDeclarationData),
    EffectOperation(EffectOperationData),
    EffectCatchPattern(EffectCatchPatternData),
    EnumDeclaration(EnumDeclarationData),
    EnumMember(EnumMemberData),
    TypeDeclaration(TypeDeclarationData),
    FunctionDeclaration(FunctionDeclarationData),
    NamespaceDeclaration(NamespaceDeclarationData),
    AnnotationDeclaration(AnnotationDeclarationData),
    MacroDeclaration(MacroDeclarationData),
    DeclareGlobalDeclaration(DeclareGlobalDeclarationData),
    ImportDeclaration(ImportDeclarationData),
    ImportSpecifier(ImportSpecifierData),
    ExportDeclaration(ExportDeclarationData),
    ExportSpecifier(ExportSpecifierData),
    ExportDefaultDeclaration(ExportDefaultDeclarationData),
    ClassMember(ClassMemberData),
    InterfaceMember(InterfaceMemberData),
    QualifiedName(QualifiedNameData),
    TypeNode(TypeNodeData),
    TupleElement(TupleElementData),
    TypeMatchArm(TypeMatchArmData),
    Quote(QuoteData),
    Rendered(RenderedText),
    Host(HostState),
    Bridged,
}

/// A compile-time value carrying one concrete `std/ast` interface.
#[derive(Clone, Debug)]
pub struct AstNode {
    kind: AstNodeKind,
    pub(super) state: NodeState,
    text: String,
    /// Original literal token spelling for source-backed primitive literals.
    ///
    /// This is deliberately internal: the public `std/ast` contract exposes
    /// decoded values, while canonical source rendering must still retain
    /// spellings such as `0x2a`, `1.5e3`, and single-quoted strings until the
    /// literal is mutated.
    pub(super) literal_source: Option<String>,
    /// Exact source text and the canonical rendering it corresponds to.
    ///
    /// Structured nodes built from parsed source keep their original spelling
    /// while their children are untouched. If an exposed child is mutated,
    /// the canonical rendering differs and the macro output reflects that
    /// mutation.
    source_snapshot: Option<(String, String)>,
    pub(super) position: Option<SourcePositionData>,
    /// Loaded module that owns `position`, for semantic model queries.
    pub(super) source_module: Option<ModuleId>,
    /// Parser mode used for source-backed interface member rendering.
    ///
    /// In implementation files the parser normalizes a method/accessor with a
    /// body to `is_default = true`, even though the `default` keyword is not
    /// legal there. Keeping the source mode out of the public AST state lets
    /// canonical rendering reproduce that parser-normalized tree without
    /// emitting an invalid keyword.
    source_is_declaration_file: bool,
    /// Source annotations are execution metadata rather than a public field on
    /// every AST node. They still belong to the node so a child mutation
    /// cannot erase a later macro application while re-rendering its parent.
    leading_annotations: Vec<AnnotationChild>,
}

impl AstNode {
    pub(super) fn new(kind: AstNodeKind, state: NodeState) -> Self {
        Self {
            kind,
            state,
            text: String::new(),
            literal_source: None,
            source_snapshot: None,
            position: None,
            source_module: None,
            source_is_declaration_file: false,
            leading_annotations: Vec::new(),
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
            literal_source: None,
            source_snapshot: None,
            position: Some(SourcePositionData::new(span, source)),
            source_module,
            source_is_declaration_file: source.path().ends_with(".d.tsp"),
            leading_annotations: Vec::new(),
            state: NodeState::Bridged,
        }
    }

    pub(super) fn set_leading_annotations(&mut self, annotations: Vec<AnnotationChild>) {
        self.leading_annotations = annotations;
        let exact = self.text.clone();
        let canonical = self.canonical_render();
        self.preserve_source(exact, canonical);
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
        let slot = FunctionIdentifier {
            range,
            originally_named,
            value,
        };
        match &mut self.state {
            NodeState::FunctionDeclaration(data) => data.set_identifier_slot(slot),
            _ => {
                self.state = NodeState::FunctionDeclaration(
                    FunctionDeclarationData::from_identifier_slot(slot),
                );
            }
        }
    }

    /// Keeps an unchanged parsed spelling while still rendering later edits.
    pub(super) fn preserve_source(&mut self, exact: String, canonical: String) {
        self.source_snapshot = Some((exact, canonical));
    }

    /// Replaces the rendered source associated with a bridged target while
    /// keeping an exact snapshot for an unchanged round trip.
    pub(crate) fn replace_exact_source(&mut self, exact: String) {
        let canonical = self.canonical_render();
        self.text = exact.clone();
        self.preserve_source(exact, canonical);
    }

    pub(super) fn canonical_render(&self) -> String {
        self.render_current()
    }

    pub(super) fn clear_literal_source(&mut self) {
        self.literal_source = None;
    }

    pub(super) fn set_literal_source(&mut self, source: String) {
        self.literal_source = Some(source);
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
        let rendered = self.render_current();
        if deep_canonical_render_active() {
            return rendered;
        }
        if let Some((exact, canonical)) = &self.source_snapshot {
            if &rendered == canonical {
                return exact.clone();
            }
        }
        rendered
    }

    fn render_current(&self) -> String {
        let rendered = match &self.state {
            NodeState::Identifier(name) => name.clone(),
            NodeState::Literal(data) => data.render_with_source(self.literal_source.as_deref()),
            NodeState::Expression(data) => data.render(),
            NodeState::Annotation(data) => data.render(),
            NodeState::Interpolation(data) => data.render(),
            NodeState::Parameter(data) => data.render(),
            NodeState::TypeParameter(data) => data.render(),
            NodeState::MatchArm(data) => data.render(),
            NodeState::Pattern(data) => data.render(),
            NodeState::Statement(data) => data.render(),
            NodeState::ClassDeclaration(data) => data.render(),
            NodeState::InterfaceDeclaration(data) => data.render(),
            NodeState::EffectDeclaration(data) => data.render(),
            NodeState::EffectOperation(data) => data.render(),
            NodeState::EffectCatchPattern(data) => data.render(),
            NodeState::EnumDeclaration(data) => data.render(),
            NodeState::EnumMember(data) => data.render(),
            NodeState::TypeDeclaration(data) => data.render(),
            NodeState::FunctionDeclaration(data) if deep_canonical_render_active() => {
                data.render_canonical()
            }
            NodeState::FunctionDeclaration(data) => data.render(&self.text),
            NodeState::NamespaceDeclaration(data) => data.render(),
            NodeState::AnnotationDeclaration(data) => data.render(),
            NodeState::MacroDeclaration(data) => data.render(),
            NodeState::DeclareGlobalDeclaration(data) => data.render(),
            NodeState::ImportDeclaration(data) => data.render(),
            NodeState::ImportSpecifier(data) => data.render(),
            NodeState::ExportDeclaration(data) => data.render(),
            NodeState::ExportSpecifier(data) => data.render(),
            NodeState::ExportDefaultDeclaration(data) => data.render(),
            NodeState::ClassMember(data) => data.render(),
            NodeState::InterfaceMember(data) => data.render(self.source_is_declaration_file),
            NodeState::QualifiedName(data) => data.render(),
            NodeState::TypeNode(data) => data.render_with_source(self.literal_source.as_deref()),
            NodeState::TupleElement(data) => data.render(),
            NodeState::TypeMatchArm(data) => data.render(),
            NodeState::Quote(data) => data.render_text(),
            NodeState::Rendered(rendered) => rendered.text.clone(),
            NodeState::Host(HostState::SemanticType(data)) => data.display(),
            NodeState::SourceFile(data) => data.source().text().to_owned(),
            // Bridged nodes are deliberately opaque only when the public AST
            // contract has no concrete state for the syntax they represent.
            // Their raw slice is still the only lossless rendering available.
            NodeState::Bridged => self.text.clone(),
            NodeState::Host(HostState::TypeChecker(_)) => self.text.clone(),
            NodeState::Host(HostState::Diagnostic(_)) => self.text.clone(),
            NodeState::Host(HostState::SourcePosition(_)) => self.text.clone(),
        };
        if self.leading_annotations.is_empty() {
            rendered
        } else {
            let mut prefixed = nodes::annotation::annotation_prefix(&self.leading_annotations);
            prefixed.push_str(&rendered);
            prefixed
        }
    }

    /// Renders this node and every typed descendant from current state.
    ///
    /// Source-backed nodes normally retain their original spelling while no
    /// exposed child has changed. This entry point intentionally bypasses that
    /// optimization for the entire materialized tree, making syntax drops in
    /// source bridging observable in round-trip tests.
    pub fn render_canonical_deep(&self) -> String {
        let _guard = DeepCanonicalRenderGuard::enter();
        self.render_current()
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
            NodeState::ClassDeclaration(data) => data.detach(),
            NodeState::InterfaceDeclaration(data) => data.detach(),
            NodeState::EffectDeclaration(data) => data.detach(),
            NodeState::EffectOperation(data) => data.detach(),
            NodeState::EffectCatchPattern(data) => data.detach(),
            NodeState::EnumDeclaration(data) => data.detach(),
            NodeState::EnumMember(data) => data.detach(),
            NodeState::TypeDeclaration(data) => data.detach(),
            NodeState::FunctionDeclaration(data) => data.detach(),
            NodeState::NamespaceDeclaration(data) => data.detach(),
            NodeState::AnnotationDeclaration(data) => data.detach(),
            NodeState::MacroDeclaration(data) => data.detach(),
            NodeState::DeclareGlobalDeclaration(data) => data.detach(),
            NodeState::ImportDeclaration(data) => data.detach(),
            NodeState::ImportSpecifier(data) => data.detach(),
            NodeState::ExportDeclaration(data) => data.detach(),
            NodeState::ExportSpecifier(data) => data.detach(),
            NodeState::ExportDefaultDeclaration(data) => data.detach(),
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
        for annotation in &mut cloned.leading_annotations {
            annotation.detach();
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
