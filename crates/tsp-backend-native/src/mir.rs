//! Target-independent mid-level representation consumed by native emitters.
//!
//! The lowering step translates the macro-expanded AST into a flat command
//! list with structured control flow. The first native milestone only covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.

use tsp::ast::{self, AssignmentOperator, BinaryOperator, UnaryOperator};

use std::collections::BTreeMap;
use tsp::{Diagnostic, Span};

/// A lowered module: ordered statements plus the expression arena.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MirModule {
    pub statements: Vec<MirStatement>,
    pub expressions: Vec<MirExpression>,
    /// The static value kind of every expression, indexed by [`MirExprId`].
    /// The emitter consults this to pick number vs string vs array code paths
    /// for operands and results of operators, calls and index reads.
    pub expression_value_kinds: Vec<MirValueKind>,
    /// Most recent static value kind of every local, keyed by name. The
    /// lowering step resolves identifiers within one function, so a name's
    /// kind is only ever meaningful in the function that declared it; this
    /// map records each name's latest kind so the emitter can still pick
    /// number vs string vs array code paths (e.g. float compound assignment)
    /// after the function-body scope has been popped.
    pub value_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred return value kind of each declared function.
    pub function_return_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred parameter value kinds of each declared function.
    pub function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
    /// Declared parameter count of each declared function. The emitter
    /// consults this to zero-fill the argument registers of calls that
    /// pass fewer arguments than the function declares.
    pub function_param_counts: BTreeMap<String, usize>,
    /// Maps a local variable that holds an arrow function to the module-level
    /// declaration symbol the arrow was lowered into. Because the native
    /// backend has no first-class function values, `let add = (x) => ...`
    /// lowers the arrow to a generated `$arrow_N` declaration and records
    /// `add -> $arrow_N` here; a later `add(...)` call resolves through this
    /// map so the emitter emits a call to the real symbol.
    pub function_aliases: BTreeMap<String, String>,
}

impl MirModule {
    /// Resolves an expression id to its interned expression.
    pub fn expression(&self, id: MirExprId) -> &MirExpression {
        &self.expressions[id.index()]
    }
}

/// A lowered statement. Control flow stays structured so the emitter can pick
/// labels without a full CFG.
#[derive(Debug, Clone, PartialEq)]
pub enum MirStatement {
    Import {
        module: String,
        alias: Option<String>,
    },
    FunctionDecl(MirFunctionDecl),
    Let {
        name: String,
        initializer: Option<MirExprId>,
        mutable: bool,
    },
    Assign {
        target: MirTarget,
        value: MirExprId,
    },
    If {
        condition: MirExprId,
        then_branch: Vec<MirStatement>,
        else_branch: Option<Vec<MirStatement>>,
    },
    While {
        condition: MirExprId,
        body: Vec<MirStatement>,
    },
    DoWhile {
        condition: MirExprId,
        body: Vec<MirStatement>,
    },
    For {
        initializer: Option<Box<MirForInitializer>>,
        condition: Option<MirExprId>,
        update: Option<MirExprId>,
        body: Vec<MirStatement>,
    },
    ForOf {
        item: String,
        iterable: MirExprId,
        body: Vec<MirStatement>,
    },
    Break,
    Continue,
    Expression {
        expression: MirExprId,
    },
    Return {
        value: Option<MirExprId>,
    },
}

/// The initializer of a classic `for` loop: either a `let`/`const` declaration
/// or a bare expression (typically an assignment to an already-declared local).
#[derive(Debug, Clone, PartialEq)]
pub enum MirForInitializer {
    Variable(MirStatement),
    Expression(MirExprId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirFunctionDecl {
    pub name: String,
    pub parameters: Vec<String>,
    /// Whether each parameter may be omitted at the call site (`optional` or
    /// a `default_value` in source). Callers zero-fill the registers of the
    /// missing trailing arguments so the prologue can tell "omitted" (zero)
    /// from "passed" for parameters with defaults.
    pub parameters_optional: Vec<bool>,
    pub return_type: String,
    pub body: Vec<MirStatement>,
    pub span: Option<Span>,
}

/// The shape [`MirBuilder::lower_function_body`] needs from a parameter
/// list: plain names, per-parameter optionality, and default value
/// expressions.
struct MirParameterList {
    names: Vec<String>,
    optional: Vec<bool>,
    defaults: Vec<Option<MirExprId>>,
}

/// Assignment targets accepted by the lowering step.
#[derive(Debug, Clone, PartialEq)]
pub enum MirTarget {
    Local { name: String },
    Index { object: String, index: MirExprId },
}

/// Expressions are interned into a single arena, and referenced by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MirExprId(usize);

impl MirExprId {
    /// The index of this id in the expression arena.
    pub const fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirExpression {
    Missing,
    Literal(MirLiteral),
    Local {
        name: String,
    },
    Binary {
        op: String,
        left: MirExprId,
        right: MirExprId,
    },
    Unary {
        op: String,
        operand: MirExprId,
    },
    Update {
        op: String,
        prefix: bool,
        operand: MirExprId,
    },
    /// A plain assignment. `target` is a local name, or the empty string for
    /// the index form where `value` is a three-element tuple of the object
    /// array, the index and the assigned value.
    Assign {
        target: String,
        op: Option<String>,
        value: MirExprId,
    },
    Call {
        callee: MirExprId,
        args: Vec<MirExprId>,
    },
    Member {
        object: MirExprId,
        property: String,
    },
    Index {
        object: MirExprId,
        index: MirExprId,
    },
    Conditional {
        condition: MirExprId,
        when_true: MirExprId,
        when_false: MirExprId,
    },
    /// A short-circuiting logical operator (`&&`, `||`, `??`). The emitter
    /// evaluates `left` first and jumps straight to the result when the left
    /// operand already decides the outcome, so `right` is only evaluated when
    /// control flow actually reaches it. This is what makes a side effect in
    /// the right operand unobservable when the left operand wins.
    ShortCircuit {
        op: String,
        left: MirExprId,
        right: MirExprId,
    },
    ArrayLiteral {
        elements: Vec<MirExprId>,
        /// The static value kind of each element, parallel to `elements`.
        /// An empty literal records an empty slice; the index-assignment
        /// tuple reuses this variant with the kinds of its three operands.
        element_kinds: Vec<MirValueKind>,
    },
    /// A template literal: `chunks` are the literal chunks and the rendered
    /// interpolated expressions interleaved between them, so
    /// `chunks.len() == parts.len() + 1`. The emitter concatenates every
    /// chunk left to right; the lowering step decides each part's kind so
    /// numbers format as decimals and everything else uses its string value.
    TemplateConcat {
        quasis: Vec<String>,
        parts: Vec<MirExprId>,
    },
    /// A `match` expression lowered into an ordered chain of arms. The
    /// emitter evaluates `subject` once, then tests each arm in source order:
    /// the first arm whose `test` (and optional `guard`) holds wins, and its
    /// `body` produces the value. When no arm matches the result is the native
    /// zero word (`undefined`), mirroring a `match` that falls off the end.
    /// Binding patterns are captured into synthetic locals declared during
    /// lowering, so the body references them by name.
    Match {
        subject: MirExprId,
        /// The synthetic local that holds the evaluated subject. Pattern tests
        /// and captured bindings read the subject through this name so the
        /// subject expression is evaluated exactly once.
        subject_name: String,
        arms: Vec<MirMatchArm>,
    },
}

/// One arm of a lowered [`MirExpression::Match`]. `test` is a pre-lowered
/// boolean expression that is true when the subject matches the arm's pattern
/// (`None` for a catch-all `_`/binding arm, which always matches). `guard` is
/// an optional extra boolean condition that must also hold. `bindings` lists
/// the local names the arm's pattern captures; before the body runs the emitter
/// stores the subject word into each of those slots, so the body reads them by
/// name. The pattern test references the subject through the local named by
/// [`MirExpression::Match::subject_name`].
#[derive(Debug, Clone, PartialEq)]
pub struct MirMatchArm {
    pub test: Option<MirExprId>,
    pub guard: Option<MirExprId>,
    pub bindings: Vec<String>,
    pub body: MirExprId,
}

/// The static value kind of a local or expression, used to pick the right
/// code generation strategy (number vs string vs array vs boolean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MirValueKind {
    #[default]
    Unknown,
    Number,
    Float,
    String,
    Boolean,
    Array,
    BigInt,
    Null,
    Undefined,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirLiteral {
    Number(f64),
    Float(f64),
    BigInt(String),
    String(String),
    Boolean(bool),
    Null,
    Undefined,
}

/// Options for the lowering step.
#[derive(Debug, Clone, Default)]
pub struct LowerOptions {
    pub omit_expression_statements: bool,
}

/// The outcome of lowering a source module into the MIR.
#[derive(Debug, Clone, PartialEq)]
pub struct LowerResult {
    pub module: MirModule,
    pub diagnostics: Vec<Diagnostic>,
}

/// Whether a local can be reassigned after its declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalKind {
    Mutable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalSlot {
    name: String,
    kind: LocalKind,
    value_kind: MirValueKind,
    /// When `value_kind` is `Array`, the static element kinds of every
    /// element of the most recently lowered array literal assigned to this
    /// local. A non-empty slice lets an `Index` read infer the kind of the
    /// element it yields (so `outer[0].length` knows `outer[0]` is an
    /// array); `None` means no information (dynamic or unknown elements).
    array_element_kinds: Option<Vec<MirValueKind>>,
}

#[derive(Debug)]
pub struct MirBuilder {
    module: MirModule,
    expressions: Vec<MirExpression>,
    diagnostics: Vec<Diagnostic>,
    locals: Vec<LocalSlot>,
    options: LowerOptions,
    /// Per-expression value kinds, indexed by the expression arena position.
    expression_value_kinds: Vec<MirValueKind>,
    /// Latest value kind per local name, updated as locals are declared and
    /// reassigned. Unlike [`Self::locals`] this survives scope truncation, so
    /// kinds of function-body locals are still available to the emitter.
    local_value_kinds: BTreeMap<String, MirValueKind>,
    function_return_kinds: BTreeMap<String, MirValueKind>,
    function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
    /// Declared parameter count of every function in the module, used by the
    /// emitter to zero-fill the registers of missing trailing arguments.
    function_param_counts: BTreeMap<String, usize>,
    /// Maps a local holding an arrow function to its generated declaration
    /// symbol; see [`MirModule::function_aliases`].
    function_aliases: BTreeMap<String, String>,
    /// Monotonic counter used to give every array-destructuring source a
    /// unique internal local name, so nested destructuring does not reuse one
    /// frame slot for both the outer and inner source arrays.
    destructure_counter: u32,
}

impl MirBuilder {
    pub fn new(options: &LowerOptions) -> Self {
        Self {
            module: MirModule::default(),
            expressions: Vec::new(),
            diagnostics: Vec::new(),
            locals: Vec::new(),
            options: options.clone(),
            expression_value_kinds: Vec::new(),
            local_value_kinds: BTreeMap::new(),
            function_return_kinds: BTreeMap::new(),
            function_param_kinds: BTreeMap::new(),
            function_param_counts: BTreeMap::new(),
            function_aliases: BTreeMap::new(),
            destructure_counter: 0,
        }
    }

    pub fn options(&self) -> &LowerOptions {
        &self.options
    }

    pub fn push(&mut self, statement: MirStatement) {
        self.module.statements.push(statement);
    }

    /// Finalises the module, moving the expression arena into it.
    pub fn finish(&mut self) {
        self.module.expressions = std::mem::take(&mut self.expressions);
        self.module.expression_value_kinds = std::mem::take(&mut self.expression_value_kinds);
        self.module.value_kinds = std::mem::take(&mut self.local_value_kinds);
        self.module.function_return_kinds = std::mem::take(&mut self.function_return_kinds);
        self.module.function_param_kinds = std::mem::take(&mut self.function_param_kinds);
        self.module.function_param_counts = std::mem::take(&mut self.function_param_counts);
        self.module.function_aliases = std::mem::take(&mut self.function_aliases);
    }

    pub fn statements(&self) -> &[MirStatement] {
        &self.module.statements
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Builds an expression id from a fresh [`MirExpression`].
    pub fn expression_id(&mut self, expression: MirExpression) -> MirExprId {
        if let MirExpression::Local { name } = &expression {
            let kind = self.local_value_kind(name);
            self.expressions.push(expression);
            self.expression_value_kinds.push(kind);
            return MirExprId(self.expressions.len() - 1);
        }
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        let kind = self.infer_expr_value_kind(id);
        self.expression_value_kinds.push(kind);
        id
    }

    pub fn expression(&self, id: MirExprId) -> &MirExpression {
        &self.expressions[id.0]
    }

    fn diagnose(&mut self, span: &Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            *span,
            "backend-unsupported",
            format!("原生后端暂不支持{}", message.into()),
        ));
    }

    fn declare_local(&mut self, name: String, kind: LocalKind) {
        self.local_value_kinds
            .insert(name.clone(), MirValueKind::Unknown);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind: MirValueKind::Unknown,
            array_element_kinds: None,
        });
    }

    fn declare_local_with_kind(&mut self, name: String, kind: LocalKind, value_kind: MirValueKind) {
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: None,
        });
    }

    fn declare_locals(&mut self, names: Vec<String>) {
        for name in names {
            self.local_value_kinds
                .insert(name.clone(), MirValueKind::Unknown);
            self.locals.push(LocalSlot {
                name,
                kind: LocalKind::Mutable,
                value_kind: MirValueKind::Unknown,
                array_element_kinds: None,
            });
        }
    }

    fn local_value_kind(&self, name: &str) -> MirValueKind {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value_kind)
            .unwrap_or(MirValueKind::Unknown)
    }

    /// Records the value kind a local acquires when a new expression is
    /// assigned to it. An existing kind is never weakened back to `Unknown`.
    fn update_local_value_kind(&mut self, name: &str, value_kind: MirValueKind) {
        if value_kind == MirValueKind::Unknown {
            return;
        }
        for slot in self.locals.iter_mut().rev() {
            if slot.name == name {
                if slot.value_kind == MirValueKind::Unknown
                    || (slot.value_kind == MirValueKind::Number
                        && value_kind == MirValueKind::Float)
                {
                    slot.value_kind = value_kind;
                }
                return;
            }
        }
        // No live slot (e.g. a parameter declared in a popped function scope):
        // keep the persistent record in sync so the emitter still sees it.
        let entry = self
            .local_value_kinds
            .entry(name.to_owned())
            .or_insert(MirValueKind::Unknown);
        if *entry == MirValueKind::Unknown
            || (*entry == MirValueKind::Number && value_kind == MirValueKind::Float)
        {
            *entry = value_kind;
        }
    }

    /// Replaces the recorded static element kinds of a local (used when a
    /// local is reassigned): `None` clears them, so index reads of a local
    /// that no longer holds the array literal stay conservatively `Unknown`.
    fn update_local_array_element_kinds(
        &mut self,
        name: &str,
        element_kinds: Option<Vec<MirValueKind>>,
    ) {
        for slot in self.locals.iter_mut().rev() {
            if slot.name == name {
                slot.array_element_kinds = element_kinds;
                return;
            }
        }
    }

    /// Infers the value kind of a lowered expression from its literal or
    /// structural shape. This is a best-effort heuristic used to pick the
    /// right code generation strategy; anything ambiguous stays `Unknown`.
    fn infer_value_kind(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Literal(MirLiteral::Number(_)) => MirValueKind::Number,
            MirExpression::Literal(MirLiteral::Float(_)) => MirValueKind::Float,
            MirExpression::Literal(MirLiteral::String(_)) => MirValueKind::String,
            MirExpression::Literal(MirLiteral::Boolean(_)) => MirValueKind::Boolean,
            MirExpression::Literal(MirLiteral::BigInt(_)) => MirValueKind::BigInt,
            MirExpression::Literal(MirLiteral::Null) => MirValueKind::Null,
            MirExpression::Literal(MirLiteral::Undefined) => MirValueKind::Undefined,
            MirExpression::ArrayLiteral { .. } => MirValueKind::Array,
            MirExpression::Local { name } => self.local_value_kind(name),
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "==" | "!=" | "===" | "!==") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "&&" | "||" | "??") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Unary { op, .. } if op == "!" => MirValueKind::Boolean,
            // An index read yields an element whose kind comes from the
            // static element kinds of the array literal the object was
            // last initialized with. When the object's kind is not
            // statically known (or its elements are not statically known)
            // the result stays `Unknown`: inferring the object's kind would
            // make a number element print through the array-rendering path.
            // Indexing a string yields a one-character string (the byte at
            // that position, matching `charAt`), so the result is always a
            // `String` regardless of the index; indexing an array yields the
            // element kind recorded for the source literal.
            MirExpression::Index { object, .. }
                if self.local_value_kind_of_expr(*object) == MirValueKind::String
                    || self.infer_expr_value_kind(*object) == MirValueKind::String =>
            {
                MirValueKind::String
            }
            MirExpression::Index { object, .. } => self.index_element_kind(*object),
            MirExpression::Member { object, property }
                if property == "length"
                    && self.local_value_kind_of_expr(*object) == MirValueKind::Array =>
            {
                MirValueKind::Number
            }
            _ => MirValueKind::Unknown,
        }
    }

    /// Returns the static element kind an `Index` read of `object` yields, or
    /// `Unknown` when it is not statically known. The information comes from
    /// the element kinds recorded for the array literal the object was last
    /// initialized with, so a chain of index reads only narrows the kind as
    /// far as each level of the literal's structure is itself statically
    /// known.
    fn index_element_kind(&self, object: MirExprId) -> MirValueKind {
        let kinds = self.local_array_element_kinds(object);
        let Some(kinds) = kinds else {
            return MirValueKind::Unknown;
        };
        if kinds.is_empty() {
            return MirValueKind::Unknown;
        }
        let first = kinds[0];
        if kinds.iter().all(|kind| *kind == first) {
            first
        } else {
            MirValueKind::Unknown
        }
    }

    /// Returns the recorded static element kinds of the array literal that
    /// most recently initialized the local named by `id`.
    fn local_array_element_kinds(&self, id: MirExprId) -> Option<&Vec<MirValueKind>> {
        match self.expression(id) {
            MirExpression::Local { name } => self
                .locals
                .iter()
                .rev()
                .find(|slot| slot.name == *name)
                .and_then(|slot| slot.array_element_kinds.as_ref()),
            _ => None,
        }
    }

    fn local_value_kind_of_expr(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Local { name } => self.local_value_kind(name),
            _ => MirValueKind::Unknown,
        }
    }

    /// Infers the value kind of an expression, recursing through the arena so
    /// derived shapes (`number.toString()`, `template`, arithmetic, member
    /// reads) get the kind their runtime representation actually has.
    fn infer_expr_value_kind(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Binary { op, left, right } if op == "+" => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::String || right_kind == MirValueKind::String {
                    MirValueKind::String
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "-" | "*" | "/" | "%" | "**") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            // Binary bitwise ops preserve BigInt
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "&" | "|" | "^" | "<<" | ">>" | ">>>") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            MirExpression::Unary { op, operand } if matches!(op.as_str(), "-" | "+" | "~") => {
                self.infer_expr_value_kind(*operand)
            }
            MirExpression::Member { object, property }
                if property == "length"
                    && matches!(
                        self.infer_expr_value_kind(*object),
                        MirValueKind::Array | MirValueKind::String
                    ) =>
            {
                MirValueKind::Number
            }
            MirExpression::Call { callee, .. } => match self.expression(*callee) {
                MirExpression::Member { property, .. } if property == "toString" => {
                    MirValueKind::String
                }
                MirExpression::Member { property, .. } if property == "charAt" => {
                    MirValueKind::String
                }
                // The rest element of an array destructuring lowers to an
                // internal `__slice__` call, which always yields a fresh
                // array; the emitter only accepts the two-argument form.
                MirExpression::Member { property, .. } if property == "__slice__" => {
                    MirValueKind::Array
                }
                MirExpression::Local { name } => self
                    .function_return_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown),
                _ => MirValueKind::Unknown,
            },
            MirExpression::TemplateConcat { .. } => MirValueKind::String,
            MirExpression::Update { operand, .. } => self.infer_expr_value_kind(*operand),
            // A match yields whichever arm body runs, so its kind is the common
            // kind of every arm body when they agree, and `Unknown` otherwise.
            MirExpression::Match { arms, .. } => {
                let mut iter = arms.iter().map(|arm| self.infer_expr_value_kind(arm.body));
                let first = iter.next().unwrap_or(MirValueKind::Unknown);
                if iter.all(|kind| kind == first) && first != MirValueKind::Unknown {
                    first
                } else {
                    MirValueKind::Unknown
                }
            }
            // The kind of an assignment statement is the target's own kind,
            // never the assigned literal's kind: when `omit_expression_statements`
            // is off, expression statements stay in the arena and get
            // re-inferred, so returning e.g. `Float` for `f += 2.5` would make
            // every later use of `f` emit float code even though `f` itself
            // was only ever declared as a number.
            MirExpression::Assign { target, .. } => self.local_value_kind(target),
            // A short-circuit expression yields one of its operands, so its
            // kind is whatever the two branches can produce; `&&` and `||`
            // additionally decide the result from the left operand alone.
            MirExpression::ShortCircuit { op, left, right } => {
                if matches!(op.as_str(), "&&" | "||") {
                    return MirValueKind::Boolean;
                }
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == right_kind && left_kind != MirValueKind::Unknown {
                    left_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            MirExpression::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let true_kind = self.infer_expr_value_kind(*when_true);
                let false_kind = self.infer_expr_value_kind(*when_false);
                if true_kind == false_kind && true_kind != MirValueKind::Unknown {
                    true_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            _ => self.infer_value_kind(id),
        }
    }

    fn lower(&mut self, source_file: &ast::SourceFile) -> LowerResult {
        let statements = self.lower_statements(&source_file.statements);
        // Arrow functions inside a statement's expression lower to their own
        // module-level declaration and append it to [`MirModule::statements`]
        // during lowering, so those must survive: keep them and append the
        // top-level statements rather than overwriting the vector.
        self.module.statements.extend(statements);
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    fn lower_statements(&mut self, statements: &[ast::Statement]) -> Vec<MirStatement> {
        let mut out = Vec::new();
        for statement in statements {
            if is_compile_time_statement(statement) {
                continue;
            }
            let mut nested = Vec::new();
            match &statement.kind {
                ast::StatementKind::Import(import) => {
                    self.lower_import(import, &statement.span, &mut nested)
                }
                ast::StatementKind::Export(export) => {
                    self.lower_export(export, &mut nested);
                }
                ast::StatementKind::Variable(variable) => {
                    self.lower_variable_statement(variable, &statement.span, &mut nested)
                }
                ast::StatementKind::Function(function) => {
                    self.lower_function(function, &mut nested)
                }
                ast::StatementKind::If(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let then_branch =
                        self.lower_statements(std::slice::from_ref(&statement.then_branch));
                    let else_branch = statement
                        .else_branch
                        .as_ref()
                        .map(|branch| self.lower_statements(std::slice::from_ref(branch)));
                    nested.push(MirStatement::If {
                        condition,
                        then_branch,
                        else_branch,
                    });
                }
                ast::StatementKind::While(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    nested.push(MirStatement::While { condition, body });
                }
                ast::StatementKind::DoWhile(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    nested.push(MirStatement::DoWhile { condition, body });
                }
                ast::StatementKind::For(statement) => {
                    nested.extend(self.lower_for(statement));
                }
                ast::StatementKind::ForOf(statement) => {
                    nested.extend(self.lower_for_of(statement));
                }
                ast::StatementKind::Break(_) => {
                    nested.push(MirStatement::Break);
                }
                ast::StatementKind::Continue(_) => {
                    nested.push(MirStatement::Continue);
                }
                ast::StatementKind::Expression(statement) => {
                    if self.options.omit_expression_statements {
                        continue;
                    }
                    let mut lowered = false;
                    if let ast::ExpressionKind::Assignment {
                        target,
                        operator: AssignmentOperator::Assign,
                        value,
                    } = &statement.expression.kind
                    {
                        if let Some(target_statement) = self.lower_assignment_target(target) {
                            let value = self.lower_expression(value);
                            let value_kind = self.infer_expr_value_kind(value);
                            if let MirTarget::Local { name } = &target_statement {
                                self.update_local_value_kind(name, value_kind);
                                // Reassigning a local to a new array literal
                                // refreshes its recorded element kinds; any
                                // other value clears them, because a stale
                                // element-kind table would misdescribe later
                                // index reads of the overwritten local.
                                if let MirTarget::Local { name } = &target_statement {
                                    let element_kinds = match self.expression(value) {
                                        MirExpression::ArrayLiteral { element_kinds, .. }
                                            if value_kind == MirValueKind::Array =>
                                        {
                                            Some(element_kinds.clone())
                                        }
                                        _ => None,
                                    };
                                    self.update_local_array_element_kinds(name, element_kinds);
                                }
                            }
                            nested.push(MirStatement::Assign {
                                target: target_statement,
                                value,
                            });
                            lowered = true;
                        }
                    }
                    if !lowered {
                        let expression = self.lower_expression(&statement.expression);
                        nested.push(MirStatement::Expression { expression });
                    }
                }
                ast::StatementKind::Return(statement) => {
                    let value = statement
                        .argument
                        .as_ref()
                        .map(|argument| self.lower_expression(argument));
                    nested.push(MirStatement::Return { value });
                }
                ast::StatementKind::Block(block) => {
                    let lowered = self.lower_statements(&block.statements);
                    nested.extend(lowered);
                }
                ast::StatementKind::Empty => {}
                other => {
                    let _ = other;
                    self.diagnose(
                        &statement.span,
                        format!("该语句（`{}`）", statement_kind_name(other)),
                    );
                }
            }
            out.extend(nested);
        }
        out
    }

    /// Lowers an export declaration. Only a plain exported declaration
    /// (function or variable) is representable in the native subset; anything
    /// else produces a diagnostic.
    fn lower_export(&mut self, export: &ast::ExportDeclaration, out: &mut Vec<MirStatement>) {
        match &export.kind {
            ast::ExportKind::Declaration(inner) => {
                out.extend(self.lower_statements(std::slice::from_ref(inner)));
            }
            other => {
                let _ = other;
                self.diagnose(&export.span, "该导出声明");
            }
        }
    }

    fn lower_import(
        &mut self,
        import: &ast::ImportDeclaration,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        if import.default_import.is_some() || import.namespace_import.is_some() {
            self.diagnose(span, "仅支持具名导入");
            return;
        }
        if import.source.value != "std/process" {
            self.diagnose(
                span,
                format!(
                    "仅支持从 `std/process` 导入模块（当前接收 `{}`）",
                    import.source.value
                ),
            );
            return;
        }
        if import.named_imports.is_empty() {
            self.diagnose(span, "空的具名导入列表");
            return;
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported = match specifier.imported.as_identifier() {
                Some(identifier) => identifier,
                None => {
                    self.diagnose(&specifier.span, "仅支持简单名称导入");
                    continue;
                }
            };
            if imported.name != "Console" {
                self.diagnose(
                    &specifier.span,
                    format!(
                        "从 `std/process` 导入 `{}`（目前只支持 `Console`）",
                        imported.name
                    ),
                );
                continue;
            }
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.declare_local(local.name.clone(), LocalKind::Mutable);
            out.push(MirStatement::Import {
                module: "std/process".to_owned(),
                alias: Some(local.name.clone()),
            });
        }
    }

    fn lower_variable_statement(
        &mut self,
        variable: &ast::VariableStatement,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        for declarator in &variable.declarations {
            let mutable = matches!(variable.kind, ast::VariableKind::Let);
            let initializer: Option<&ast::Expression> = declarator.initializer.as_ref();
            let lowered_initializer = match initializer {
                Some(initializer) => Some(self.lower_expression(initializer)),
                None => {
                    if matches!(variable.kind, ast::VariableKind::Const) {
                        self.diagnose(span, "没有初始化器的 `const` 声明");
                    }
                    None
                }
            };
            match &declarator.pattern {
                ast::BindingPattern::Identifier(identifier) => {
                    if let Some(initializer) = lowered_initializer {
                        out.push(MirStatement::Let {
                            name: identifier.name.clone(),
                            initializer: Some(initializer),
                            mutable,
                        });
                        // `let add = (x) => ...` lowers the arrow to a
                        // generated `$arrow_N` declaration; the local `add`
                        // is only a name, so record the binding and let the
                        // emitter route a later `add(...)` call to the real
                        // symbol.
                        if let MirExpression::Local { name } = self.expression(initializer) {
                            if name.starts_with("$arrow_") {
                                self.function_aliases
                                    .insert(identifier.name.clone(), name.clone());
                            }
                        }
                        self.declare_local_from_expression(
                            identifier.name.clone(),
                            initializer,
                            LocalKind::Mutable,
                        );
                    } else {
                        // A `let` without an initializer holds the zero value,
                        // which the emitter writes as zero; declare the local
                        // so later assignments resolve to its slot, and emit
                        // the zeroing store so reads before the first
                        // assignment never observe uninitialized frame memory.
                        out.push(MirStatement::Let {
                            name: identifier.name.clone(),
                            initializer: None,
                            mutable,
                        });
                        self.declare_local(identifier.name.clone(), LocalKind::Mutable);
                    }
                }
                ast::BindingPattern::Array(pattern) => {
                    let Some(initializer) = lowered_initializer else {
                        self.diagnose(&declarator.span, "没有初始化器的数组解构声明");
                        return;
                    };
                    self.lower_array_destructuring(pattern, initializer, mutable, out);
                }
            }
        }
    }

    /// Lowers `let [a, b = 2, ...rest] = init` into plain index reads and, for
    /// the rest element, a slice of the source array. The initializer is
    /// evaluated exactly once into an internal temporary local; every element
    /// read goes through the bounds-checked `_tsp_array_index` helper, so an
    /// element past the end of the source binds to zero (`undefined`), and a
    /// rest element over the end yields an empty array instead of reading
    /// out-of-bounds memory.
    fn lower_array_destructuring(
        &mut self,
        pattern: &ast::ArrayBindingPattern,
        initializer: MirExprId,
        mutable: bool,
        out: &mut Vec<MirStatement>,
    ) {
        // The initializer is evaluated once and cached in an internal local so
        // side effects in it are not repeated per element. The name starts
        // with `$`, which only this path ever introduces as a local, so it
        // cannot collide with a user identifier. Each call takes a fresh
        // suffix so a nested `let [[a], [b]] = ...` binds its inner source to
        // a distinct slot instead of overwriting the outer source, which would
        // otherwise leave later element reads dereferencing a sub-array.
        let index = self.destructure_counter;
        self.destructure_counter += 1;
        let source = format!("$destructure_source_{index}");
        self.declare_local_with_kind(source.clone(), LocalKind::Mutable, MirValueKind::Array);
        out.push(MirStatement::Let {
            name: source.clone(),
            initializer: Some(initializer),
            mutable,
        });

        let mut next_index: i64 = 0;
        for element in &pattern.elements {
            match element {
                ast::ArrayBindingElement::Hole(_) => {
                    next_index += 1;
                }
                ast::ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    let index = next_index;
                    next_index += 1;
                    let object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let index = self
                        .expression_id(MirExpression::Literal(MirLiteral::Number(index as f64)));
                    let read = self.expression_id(MirExpression::Index { object, index });
                    // An out-of-range read yields zero (undefined); a default
                    // value only applies when the element is missing, which is
                    // exactly the `??` test against zero.
                    let value = match default_value {
                        Some(default) => {
                            let default = self.lower_expression(default);
                            self.expression_id(MirExpression::ShortCircuit {
                                op: "??".to_owned(),
                                left: read,
                                right: default,
                            })
                        }
                        None => read,
                    };
                    self.lower_binding_pattern(pattern, value, mutable, out);
                }
                ast::ArrayBindingElement::Rest(rest) => {
                    // The native array layout is `{ i64 length; i64 elements[] }`,
                    // so the element count of a suffix slice is computed from the
                    // length header: `count = max(0, length - start)`. A negative
                    // index is rejected by `_tsp_array_index` (returns zero), but
                    // the length arithmetic must clamp it too so `start` beyond
                    // the end yields an empty array instead of a huge copy.
                    let start = self.expression_id(MirExpression::Literal(MirLiteral::Number(
                        next_index as f64,
                    )));
                    let source_local = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let length_member = self.expression_id(MirExpression::Member {
                        object: source_local,
                        property: "length".to_owned(),
                    });
                    let length_minus_start = self.expression_id(MirExpression::Binary {
                        op: "-".to_owned(),
                        left: length_member,
                        right: start,
                    });
                    // The subtraction clamps at zero through the runtime word
                    // comparison in `??`-free arithmetic: a negative difference
                    // would corrupt the copy, so `max(0, ..)` goes through an
                    // explicit conditional instead.
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Number(0.0)));
                    let negative = self.expression_id(MirExpression::Binary {
                        op: "<".to_owned(),
                        left: length_minus_start,
                        right: zero,
                    });
                    let count = self.expression_id(MirExpression::Conditional {
                        condition: negative,
                        when_true: zero,
                        when_false: length_minus_start,
                    });
                    let object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let callee = self.expression_id(MirExpression::Member {
                        object,
                        property: "__slice__".to_owned(),
                    });
                    let slice = self.expression_id(MirExpression::Call {
                        callee,
                        args: vec![start, count],
                    });
                    self.lower_binding_pattern(&rest.pattern, slice, mutable, out);
                }
            }
        }
    }

    /// Binds one already-evaluated value to a (possibly nested) binding
    /// pattern. Array patterns recurse through [`Self::lower_array_destructuring`].
    fn lower_binding_pattern(
        &mut self,
        pattern: &ast::BindingPattern,
        value: MirExprId,
        mutable: bool,
        out: &mut Vec<MirStatement>,
    ) {
        match pattern {
            ast::BindingPattern::Identifier(identifier) => {
                out.push(MirStatement::Let {
                    name: identifier.name.clone(),
                    initializer: Some(value),
                    mutable,
                });
                self.declare_local_from_expression(
                    identifier.name.clone(),
                    value,
                    LocalKind::Mutable,
                );
            }
            ast::BindingPattern::Array(nested) => {
                self.lower_array_destructuring(nested, value, mutable, out);
            }
        }
    }

    /// Declares a local bound to `initializer` and records both its value
    /// kind and (when the initializer is an array literal) the static element
    /// kinds of that literal, so later `Index` reads of the local can infer
    /// the kind of the element they yield.
    fn declare_local_from_expression(
        &mut self,
        name: String,
        initializer: MirExprId,
        kind: LocalKind,
    ) {
        let value_kind = self.infer_expr_value_kind(initializer);
        let element_kinds = match self.expression(initializer) {
            MirExpression::ArrayLiteral { element_kinds, .. }
                if value_kind == MirValueKind::Array =>
            {
                Some(element_kinds.clone())
            }
            _ => None,
        };
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: element_kinds,
        });
    }

    fn lower_function(&mut self, function: &ast::FunctionDeclaration, out: &mut Vec<MirStatement>) {
        if function.is_async {
            self.diagnose(&function.name.span, "`async` 函数");
            return;
        }
        if function.is_generator {
            self.diagnose(&function.name.span, "生成器函数");
            return;
        }
        let lowered = self.lower_parameters(&function.parameters);
        let MirParameterList {
            names,
            optional,
            defaults,
        } = lowered;
        // A failed parameter lowering (diagnosed, e.g. a rest parameter)
        // yields an empty list; skipping the declaration keeps one diagnostic
        // per offending parameter instead of a cascade.
        if names.len() != function.parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        self.declare_locals(names.clone());
        let body = self.lower_statements(&function.body.statements);
        self.lower_function_body(
            &function.name.name,
            names,
            &optional,
            defaults,
            body,
            &function.body.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
    }

    /// Lowers a parameter list into plain names plus, per parameter, whether
    /// it may be omitted and (if the source carries one) its default value
    /// expression. Every parameter still needs a plain identifier pattern;
    /// destructuring, rest and modifier parameters stay unsupported.
    fn lower_parameters(&mut self, parameters: &[ast::Parameter]) -> MirParameterList {
        let mut names = Vec::with_capacity(parameters.len());
        let mut optional = Vec::with_capacity(parameters.len());
        let mut defaults = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            let Some(name) = self.parameter_name(parameter) else {
                return MirParameterList {
                    names: Vec::new(),
                    optional: Vec::new(),
                    defaults: Vec::new(),
                };
            };
            let default = parameter
                .default_value
                .as_ref()
                .map(|default| self.lower_expression(default));
            optional.push(parameter.optional || default.is_some());
            defaults.push(default);
            names.push(name);
        }
        MirParameterList {
            names,
            optional,
            defaults,
        }
    }

    /// Shared body lowering for a `function` declaration and an arrow
    /// function: declares the parameters, lowers the body, infers the
    /// parameter and return value kinds, and pushes the declaration.
    #[allow(clippy::too_many_arguments)]
    fn lower_function_body(
        &mut self,
        name: &str,
        parameters: Vec<String>,
        optional: &[bool],
        defaults: Vec<Option<MirExprId>>,
        body: Vec<MirStatement>,
        span: &Span,
        expr_start: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let return_kind = self.infer_statements_return_kind(&body);
        // Default expressions run in the function's scope, so they can read
        // earlier parameters; each substituted parameter then holds either the
        // passed value or the default. A missing argument arrives as zero
        // (callers zero-fill the missing registers), which is exactly the
        // falsy condition tested here.
        // The declaration lands in the scope the body was lowered in, so the
        // body's local slots (parameters, `let` bindings, nested arrow
        // functions) resolve correctly where the call site emits it.
        let mut body_with_defaults = Vec::with_capacity(body.len() + defaults.len());
        for (index, default) in defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            let param = &parameters[index];
            body_with_defaults.push(MirStatement::If {
                condition: self.expression_id(MirExpression::Local {
                    name: param.clone(),
                }),
                then_branch: Vec::new(),
                else_branch: Some(vec![MirStatement::Let {
                    name: param.clone(),
                    initializer: Some(*default),
                    mutable: true,
                }]),
            });
        }
        body_with_defaults.extend(body);
        if return_kind != MirValueKind::Unknown {
            self.function_return_kinds
                .insert(name.to_owned(), return_kind);
        }
        let mut param_kinds = Vec::with_capacity(parameters.len());
        for param in &parameters {
            let mut kind = self.local_value_kind(param);
            if kind != MirValueKind::Float && self.param_used_in_float_expr(param, expr_start) {
                kind = MirValueKind::Float;
                self.update_local_value_kind(param, MirValueKind::Float);
                for idx in expr_start..self.expressions.len() {
                    if matches!(&self.expressions[idx], MirExpression::Local { name } if name == param)
                    {
                        self.expression_value_kinds[idx] = MirValueKind::Float;
                    }
                }
            }
            param_kinds.push(kind);
        }
        self.function_param_kinds
            .insert(name.to_owned(), param_kinds);
        self.function_param_counts
            .insert(name.to_owned(), parameters.len());
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: name.to_owned(),
            parameters,
            parameters_optional: optional.to_vec(),
            return_type: "void".to_owned(),
            body: body_with_defaults,
            span: Some(*span),
        }));
    }

    /// Lowers an arrow function into a module-level declaration with a
    /// generated name. The `$` prefix guarantees the name cannot collide with
    /// a user identifier (the lexer allows `$`, but only this path introduces
    /// it as a declaration name), and the returned expression is a local
    /// reference to the generated function.
    fn lower_arrow_function(
        &mut self,
        arrow: &ast::ArrowFunctionExpression,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        if arrow.is_async {
            self.diagnose(&arrow.span, "`async` 箭头函数");
            return self.expression_id(MirExpression::Missing);
        }
        let index = out.len();
        let name = format!("$arrow_{index}");
        let MirParameterList {
            names,
            optional,
            defaults,
        } = self.lower_parameters(&arrow.parameters);
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        self.declare_locals(names.clone());
        let body = match &arrow.body {
            ast::ArrowFunctionBody::Block(block) => self.lower_statements(&block.statements),
            ast::ArrowFunctionBody::Expression(expression) => {
                let value = self.lower_expression(expression);
                vec![MirStatement::Return { value: Some(value) }]
            }
        };
        self.lower_function_body(
            &name,
            names,
            &optional,
            defaults,
            body,
            &arrow.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
        self.expression_id(MirExpression::Local { name })
    }

    fn infer_statements_return_kind(&self, statements: &[MirStatement]) -> MirValueKind {
        let mut inferred = MirValueKind::Unknown;
        for stmt in statements {
            let kind = match stmt {
                MirStatement::Return { value: Some(expr) } => self.infer_expr_value_kind(*expr),
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let a = self.infer_statements_return_kind(then_branch);
                    let b = else_branch
                        .as_deref()
                        .map(|stmts| self.infer_statements_return_kind(stmts))
                        .unwrap_or(MirValueKind::Unknown);
                    if a == MirValueKind::Float || b == MirValueKind::Float {
                        MirValueKind::Float
                    } else if a != MirValueKind::Unknown {
                        a
                    } else {
                        b
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => self.infer_statements_return_kind(body),
                _ => MirValueKind::Unknown,
            };
            if kind == MirValueKind::Float {
                return MirValueKind::Float;
            }
            if inferred == MirValueKind::Unknown && kind != MirValueKind::Unknown {
                inferred = kind;
            }
        }
        inferred
    }

    fn param_used_in_float_expr(&self, param: &str, expr_start: usize) -> bool {
        for idx in expr_start..self.expressions.len() {
            if let MirExpression::Binary { left, right, .. } = &self.expressions[idx] {
                let left_is_param = matches!(self.expression(*left), MirExpression::Local { name } if name == param);
                let right_is_param = matches!(self.expression(*right), MirExpression::Local { name } if name == param);
                let left_kind = self.expression_value_kinds[left.index()];
                let right_kind = self.expression_value_kinds[right.index()];
                if (left_is_param && right_kind == MirValueKind::Float)
                    || (right_is_param && left_kind == MirValueKind::Float)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Lowers a classic `for` loop. The initializer may be a `let`/`const`
    /// declaration or a bare expression; the condition and update are optional.
    /// `break` and `continue` inside the body are lowered as [`MirStatement::Break`]
    /// and [`MirStatement::Continue`], which the emitter resolves against the
    /// innermost enclosing loop.
    fn lower_for(&mut self, statement: &ast::ForStatement) -> Vec<MirStatement> {
        let initializer = match &statement.initializer {
            Some(ast::ForInitializer::Variable(variable)) => {
                let mut statements = Vec::new();
                self.lower_variable_statement(variable, &statement.span, &mut statements);
                if statements.len() != 1 {
                    self.diagnose(&statement.span, "for 初始化器中的多变量声明");
                    return Vec::new();
                }
                Some(Box::new(MirForInitializer::Variable(statements.remove(0))))
            }
            Some(ast::ForInitializer::Expression(expression)) => Some(Box::new(
                MirForInitializer::Expression(self.lower_expression(expression)),
            )),
            None => None,
        };
        let condition = statement
            .condition
            .as_ref()
            .map(|condition| self.lower_expression(condition));
        let update = statement
            .update
            .as_ref()
            .map(|update| self.lower_expression(update));
        let body = self.lower_statements(std::slice::from_ref(&statement.body));
        vec![MirStatement::For {
            initializer,
            condition,
            update,
            body,
        }]
    }

    /// Lowers a `for (item of iterable)` loop. Only the array form is
    /// representable natively; the emitter walks the array's length header
    /// and loads each element into the item local.
    fn lower_for_of(&mut self, statement: &ast::ForOfStatement) -> Vec<MirStatement> {
        if statement.is_await {
            self.diagnose(&statement.span, "`await` 的 `for-of` 循环");
            return Vec::new();
        }
        let (item, mutable) = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-of 的多变量声明");
                    return Vec::new();
                }
                let declarator = &variable.declarations[0];
                match &declarator.pattern {
                    ast::BindingPattern::Identifier(identifier) => (identifier.name.clone(), true),
                    _ => {
                        self.diagnose(&declarator.span, "for-of 的解构绑定");
                        return Vec::new();
                    }
                }
            }
            ast::ForEachBinding::Expression(expression) => match &expression.kind {
                ast::ExpressionKind::Identifier(identifier) => (identifier.name.clone(), true),
                _ => {
                    self.diagnose(&statement.span, "for-of 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let iterable = self.lower_expression(&statement.expression);
        self.declare_local(item.clone(), LocalKind::Mutable);
        let body = self.lower_statements(std::slice::from_ref(&statement.body));
        let _ = mutable;
        vec![MirStatement::ForOf {
            item,
            iterable,
            body,
        }]
    }

    /// Lowers an assignment target into a [`MirTarget`], returning `None` and
    /// diagnosing when the target is not a plain local identifier.
    fn lower_assignment_target(&mut self, target: &ast::Expression) -> Option<MirTarget> {
        match &target.kind {
            ast::ExpressionKind::Identifier(identifier) => Some(MirTarget::Local {
                name: identifier.name.clone(),
            }),
            ast::ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                if let ast::ExpressionKind::Identifier(identifier) = &object.kind {
                    let index = self.lower_expression(index);
                    Some(MirTarget::Index {
                        object: identifier.name.clone(),
                        index,
                    })
                } else {
                    self.diagnose(&target.span, "下标赋值目标不是局部变量");
                    None
                }
            }
            other => {
                self.diagnose(
                    &target.span,
                    format!("该赋值目标（`{}`）", expression_kind_name(other)),
                );
                None
            }
        }
    }

    fn lower_expression(&mut self, expression: &ast::Expression) -> MirExprId {
        match &expression.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                self.expression_id(MirExpression::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::NumberLiteral(text) => {
                let cleaned = text.replace('_', "");
                let literal = if let Some(hex) = cleaned
                    .strip_prefix("0x")
                    .or_else(|| cleaned.strip_prefix("0X"))
                {
                    let v = i64::from_str_radix(hex, 16)
                        .or_else(|_| u64::from_str_radix(hex, 16).map(|u| u as i64))
                        .unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if let Some(bin) = cleaned
                    .strip_prefix("0b")
                    .or_else(|| cleaned.strip_prefix("0B"))
                {
                    let v = i64::from_str_radix(bin, 2).unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if let Some(oct) = cleaned
                    .strip_prefix("0o")
                    .or_else(|| cleaned.strip_prefix("0O"))
                {
                    let v = i64::from_str_radix(oct, 8).unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if cleaned.contains('.') || cleaned.contains('e') || cleaned.contains('E') {
                    MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0))
                } else if cleaned.parse::<i64>().is_ok() {
                    MirLiteral::Number(cleaned.parse::<f64>().unwrap_or(0.0))
                } else {
                    MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0))
                };
                self.expression_id(MirExpression::Literal(literal))
            }
            ast::ExpressionKind::BigIntLiteral(text) => {
                self.expression_id(MirExpression::Literal(MirLiteral::BigInt(text.clone())))
            }
            ast::ExpressionKind::StringLiteral(literal) => self.expression_id(
                MirExpression::Literal(MirLiteral::String(literal.value.clone())),
            ),
            ast::ExpressionKind::BooleanLiteral(value) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Boolean(*value)))
            }
            ast::ExpressionKind::NullLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Null))
            }
            ast::ExpressionKind::UndefinedLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
            }
            ast::ExpressionKind::Parenthesized(inner) => self.lower_expression(inner),
            ast::ExpressionKind::As { expression, .. } => self.lower_expression(expression),
            ast::ExpressionKind::Arrow(arrow) => {
                // Arrow functions become module-level declarations with a
                // generated name; the expression itself is a reference to that
                // declaration, so calling it works through the normal call path.
                let mut nested = Vec::new();
                let reference = self.lower_arrow_function(arrow, &mut nested);
                self.module.statements.extend(nested);
                reference
            }
            ast::ExpressionKind::Unary { operator, operand } => {
                let operand = self.lower_expression(operand);
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand,
                })
            }
            ast::ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let op = binary_operator_text(*operator);
                let left = self.lower_expression(left);
                let right = self.lower_expression(right);
                if matches!(op, "&&" | "||" | "??") {
                    // Short-circuit operators become a dedicated node so the
                    // emitter can branch on the left operand and skip the
                    // right one entirely; a plain `Binary` would evaluate both.
                    self.expression_id(MirExpression::ShortCircuit {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                } else {
                    self.expression_id(MirExpression::Binary {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                }
            }
            ast::ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                if !matches!(operand.kind, ast::ExpressionKind::Identifier(_)) {
                    self.diagnose(&operand.span, "自增/自减的非标识符操作数");
                    return self.expression_id(MirExpression::Missing);
                }
                let op = match operator {
                    ast::UpdateOperator::Increment => "++",
                    ast::UpdateOperator::Decrement => "--",
                };
                let operand = self.lower_expression(operand);
                self.expression_id(MirExpression::Update {
                    op: op.to_owned(),
                    prefix: *prefix,
                    operand,
                })
            }
            ast::ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &target.kind
                {
                    if matches!(operator, AssignmentOperator::Assign) {
                        let object = self.lower_expression(object);
                        let index = self.lower_expression(index);
                        let value = self.lower_expression(value);
                        let tuple = self.expression_id(MirExpression::ArrayLiteral {
                            element_kinds: vec![
                                self.infer_expr_value_kind(object),
                                self.infer_expr_value_kind(index),
                                self.infer_expr_value_kind(value),
                            ],
                            elements: vec![object, index, value],
                        });
                        return self.expression_id(MirExpression::Assign {
                            target: String::new(),
                            op: None,
                            value: tuple,
                        });
                    }
                }
                let name = match self.lower_assignment_target(target) {
                    Some(MirTarget::Local { name }) => name,
                    _ => return self.expression_id(MirExpression::Missing),
                };
                let op = match operator {
                    AssignmentOperator::Assign => None,
                    other => Some(compound_assignment_operator_text(*other).to_owned()),
                };
                let value = self.lower_expression(value);
                self.expression_id(MirExpression::Assign {
                    target: name,
                    op,
                    value,
                })
            }
            ast::ExpressionKind::Call {
                callee,
                arguments,
                optional,
                trailing_closure,
                type_arguments,
            } => {
                if *optional {
                    self.diagnose(&callee.span, "可选调用 `?.()`");
                    return self.expression_id(MirExpression::Missing);
                }
                if trailing_closure.is_some() {
                    self.diagnose(&callee.span, "尾随闭包调用");
                    return self.expression_id(MirExpression::Missing);
                }
                if !type_arguments.is_empty() {
                    self.diagnose(&callee.span, "显式泛型实参调用");
                    return self.expression_id(MirExpression::Missing);
                }
                let callee = self.lower_expression(callee);
                let mut args = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    match argument {
                        ast::CallArgument::Expression(argument) => {
                            args.push(self.lower_expression(argument));
                        }
                        ast::CallArgument::Spread(spread) => {
                            self.diagnose(&spread.span, "展开实参 `...`");
                            args.push(self.expression_id(MirExpression::Missing));
                        }
                    }
                }
                self.expression_id(MirExpression::Call { callee, args })
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if *optional {
                    self.diagnose(&object.span, "可选成员访问 `?.`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let property = property.name.clone();
                self.expression_id(MirExpression::Member { object, property })
            }
            ast::ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.lower_expression(condition);
                let when_true = self.lower_expression(when_true);
                let when_false = self.lower_expression(when_false);
                self.expression_id(MirExpression::Conditional {
                    condition,
                    when_true,
                    when_false,
                })
            }
            ast::ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    self.diagnose(&object.span, "可选索引访问 `?.[]`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let index = self.lower_expression(index);
                self.expression_id(MirExpression::Index { object, index })
            }
            ast::ExpressionKind::ArrayLiteral(elements) => {
                let mut lowered = Vec::with_capacity(elements.len());
                let mut lowered_kinds = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ast::ArrayElement::Expression(expression) => {
                            let lowered_element = self.lower_expression(expression);
                            lowered_kinds.push(self.infer_expr_value_kind(lowered_element));
                            lowered.push(lowered_element);
                        }
                        ast::ArrayElement::Spread(spread) => {
                            self.diagnose(&spread.span, "数组展开 `...`");
                            return self.expression_id(MirExpression::Missing);
                        }
                        ast::ArrayElement::Hole => {
                            self.diagnose(&expression.span, "数组空洞");
                            return self.expression_id(MirExpression::Missing);
                        }
                    }
                }
                self.expression_id(MirExpression::ArrayLiteral {
                    element_kinds: lowered_kinds,
                    elements: lowered,
                })
            }
            ast::ExpressionKind::Template(template) => {
                let mut quasis = Vec::with_capacity(template.quasis.len());
                for quasi in &template.quasis {
                    quasis.push(quasi.raw.clone());
                }
                let mut parts = Vec::with_capacity(template.expressions.len());
                for expression in &template.expressions {
                    parts.push(self.lower_expression(expression));
                }
                self.expression_id(MirExpression::TemplateConcat { quasis, parts })
            }
            ast::ExpressionKind::Match(match_expr) => self.lower_match(match_expr),
            other => {
                let _ = other;
                self.diagnose(
                    &expression.span,
                    format!("该表达式（`{}`）", expression_kind_name(other)),
                );
                self.expression_id(MirExpression::Missing)
            }
        }
    }

    /// Lowers a `match` expression. The subject is evaluated once into a
    /// synthetic local (`$match_subject_{n}`) so every arm test and binding
    /// reads the same value and a subject with side effects runs exactly once.
    /// Each arm becomes a [`MirMatchArm`]: a boolean pattern test, an optional
    /// guard, the local names its binding pattern captures, and the lowered
    /// body. Binding patterns bind the source identifier name directly (declared
    /// as a mutable local), so the body references it by name and the emitter
    /// stores the subject word into that slot before the body runs. Patterns the
    /// native subset cannot test at runtime (type, enum, array, rest, and hole
    /// patterns) are diagnosed as unsupported; literal, wildcard, binding, and
    /// or patterns are fully supported.
    fn lower_match(&mut self, match_expr: &ast::MatchExpression) -> MirExprId {
        let subject = self.lower_expression(&match_expr.subject);
        let subject_kind = self.infer_expr_value_kind(subject);
        // Evaluate the subject once into an internal local. The `$`-prefixed
        // name cannot collide with a user identifier, and the monotonic suffix
        // keeps nested matches on distinct slots.
        let subject_name = self.fresh_match_subject();
        self.declare_local_with_kind(subject_name.clone(), LocalKind::Mutable, subject_kind);
        let mut arms = Vec::with_capacity(match_expr.arms.len());
        for arm in &match_expr.arms {
            // The pattern test reads the subject through the synthetic local so
            // the subject expression itself is never re-evaluated per arm.
            let subject_ref = self.expression_id(MirExpression::Local {
                name: subject_name.clone(),
            });
            let (test, bindings) = self.lower_match_pattern(&arm.pattern, subject_ref);
            // Declare each captured binding *before* the guard lowers, so a
            // guard may read the value the arm binds (e.g. `x if x > 10 =>
            // ...`). The emitter stores the matched subject word into every
            // binding slot before the arm's guard and body run, so the binding
            // local holds the subject value by the time either reads it.
            for name in &bindings {
                self.declare_local(name.clone(), LocalKind::Mutable);
            }
            let guard = arm.guard.as_ref().map(|guard| self.lower_expression(guard));
            let body = self.lower_match_body(&arm.body);
            arms.push(MirMatchArm {
                test,
                guard,
                bindings,
                body,
            });
        }
        self.expression_id(MirExpression::Match {
            subject,
            subject_name,
            arms,
        })
    }

    /// Lowers one arm body. An expression body lowers directly; a block body is
    /// not yet supported by the native subset (it would need statement-level
    /// branching inside the expression), so it is diagnosed.
    fn lower_match_body(&mut self, body: &ast::MatchArmBody) -> MirExprId {
        match body {
            ast::MatchArmBody::Expression(expression) => self.lower_expression(expression),
            ast::MatchArmBody::Block(block) => {
                self.diagnose(&block.span, "match 分支的块体");
                self.expression_id(MirExpression::Missing)
            }
        }
    }

    /// Lowers a match pattern into a boolean test expression over the subject
    /// plus the list of local names it captures. A `None` test means the pattern
    /// always matches (wildcard, hole, or a bare binding), so the emitter treats
    /// that arm as the selected branch without evaluating a comparison.
    fn lower_match_pattern(
        &mut self,
        pattern: &ast::Pattern,
        subject: MirExprId,
    ) -> (Option<MirExprId>, Vec<String>) {
        match &pattern.kind {
            ast::PatternKind::Wildcard | ast::PatternKind::Hole => (None, Vec::new()),
            ast::PatternKind::Binding(identifier) => {
                // A bare binding always matches and captures the subject under
                // the source identifier's own name.
                (None, vec![identifier.name.clone()])
            }
            ast::PatternKind::Literal(literal) => {
                let value = self.lower_pattern_literal(literal);
                let test = self.expression_id(MirExpression::Binary {
                    op: "==".to_owned(),
                    left: subject,
                    right: value,
                });
                (Some(test), Vec::new())
            }
            ast::PatternKind::SpecialConstant(identifier) => {
                // `null` and `undefined` are the only special constants the
                // native representation distinguishes; both are the zero word,
                // so a `null`/`undefined` pattern is tested against zero.
                match identifier.name.as_str() {
                    "null" | "undefined" => {
                        let zero =
                            self.expression_id(MirExpression::Literal(MirLiteral::Number(0.0)));
                        let test = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: subject,
                            right: zero,
                        });
                        (Some(test), Vec::new())
                    }
                    other => {
                        self.diagnose(&pattern.span, format!("特殊常量 `{other}` 模式"));
                        (None, Vec::new())
                    }
                }
            }
            ast::PatternKind::Or(alternatives) => {
                // An or-pattern matches when any alternative matches. Each
                // alternative that yields a test is folded left-to-right with
                // `||`; a wildcard alternative makes the whole pattern always
                // match, and bindings from every alternative are collected.
                let mut tests: Vec<MirExprId> = Vec::new();
                let mut bindings = Vec::new();
                for alternative in alternatives {
                    let (test, alternative_bindings) =
                        self.lower_match_pattern(alternative, subject);
                    bindings.extend(alternative_bindings);
                    match test {
                        None => return (None, bindings),
                        Some(test) => tests.push(test),
                    }
                }
                let combined = tests.into_iter().reduce(|left, right| {
                    self.expression_id(MirExpression::ShortCircuit {
                        op: "||".to_owned(),
                        left,
                        right,
                    })
                });
                (combined, bindings)
            }
            other => {
                self.diagnose(
                    &pattern.span,
                    format!("该模式（`{}`）", match_pattern_kind_name(other)),
                );
                (None, Vec::new())
            }
        }
    }

    /// Lowers a pattern literal into a MIR literal expression.
    fn lower_pattern_literal(&mut self, literal: &ast::PatternLiteral) -> MirExprId {
        match literal {
            ast::PatternLiteral::Number(text) => {
                let cleaned = text.replace('_', "");
                let value = cleaned.parse::<f64>().unwrap_or(0.0);
                self.expression_id(MirExpression::Literal(MirLiteral::Number(value)))
            }
            ast::PatternLiteral::BigInt(text) => {
                self.expression_id(MirExpression::Literal(MirLiteral::BigInt(text.clone())))
            }
            ast::PatternLiteral::String(literal) => self.expression_id(MirExpression::Literal(
                MirLiteral::String(literal.value.clone()),
            )),
            ast::PatternLiteral::Boolean(value) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Boolean(*value)))
            }
            ast::PatternLiteral::Null => {
                self.expression_id(MirExpression::Literal(MirLiteral::Null))
            }
            ast::PatternLiteral::Undefined => {
                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
            }
        }
    }

    /// Hands out a fresh `$match_subject_{n}` local name for a match subject.
    /// The suffix comes from the same monotonic counter that names
    /// destructuring sources, so nested matches never reuse a slot.
    fn fresh_match_subject(&mut self) -> String {
        let index = self.destructure_counter;
        self.destructure_counter += 1;
        format!("$match_subject_{index}")
    }

    fn parameter_name(&mut self, parameter: &ast::Parameter) -> Option<String> {
        if parameter.is_rest {
            self.diagnose(&parameter.span, "剩余参数");
            return None;
        }
        if !parameter.modifiers.is_empty() {
            self.diagnose(&parameter.span, "参数可见性修饰符");
            return None;
        }
        match &parameter.pattern {
            ast::BindingPattern::Identifier(identifier) => Some(identifier.name.clone()),
            ast::BindingPattern::Array(_) => {
                self.diagnose(&parameter.span, "解构参数");
                None
            }
        }
    }
}

pub fn lower(source_file: &ast::SourceFile, options: &LowerOptions) -> LowerResult {
    MirBuilder::new(options).lower(source_file)
}

fn binary_operator_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Exponent => "**",
        BinaryOperator::Equal => "==",
        BinaryOperator::NotEqual => "!=",
        BinaryOperator::StrictEqual => "===",
        BinaryOperator::StrictNotEqual => "!==",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::NullishCoalescing => "??",
    }
}

/// Maps a compound-assignment operator (`+=` and friends) to the binary
/// operator the emitter applies to the current value and the right operand.
fn compound_assignment_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::AddAssign => "+",
        AssignmentOperator::SubtractAssign => "-",
        AssignmentOperator::MultiplyAssign => "*",
        AssignmentOperator::DivideAssign => "/",
        AssignmentOperator::RemainderAssign => "%",
        AssignmentOperator::ExponentAssign => "**",
        AssignmentOperator::LogicalAndAssign => "&&",
        AssignmentOperator::LogicalOrAssign => "||",
        AssignmentOperator::NullishAssign => "??",
        AssignmentOperator::BitwiseAndAssign => "&",
        AssignmentOperator::BitwiseOrAssign => "|",
        AssignmentOperator::BitwiseXorAssign => "^",
        AssignmentOperator::ShiftLeftAssign => "<<",
        AssignmentOperator::ShiftRightAssign => ">>",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>",
        AssignmentOperator::Assign => "=",
    }
}

fn is_compile_time_statement(statement: &ast::Statement) -> bool {
    matches!(
        statement.kind,
        ast::StatementKind::Interface(_)
            | ast::StatementKind::TypeAlias(_)
            | ast::StatementKind::Annotation(_)
            | ast::StatementKind::Macro(_)
            | ast::StatementKind::DeclareGlobal(_)
    )
}

fn statement_kind_name(kind: &ast::StatementKind) -> &'static str {
    match kind {
        ast::StatementKind::Import(_) => "import",
        ast::StatementKind::Export(_) => "export",
        ast::StatementKind::Function(_) => "function",
        ast::StatementKind::Class(_) => "class",
        ast::StatementKind::Enum(_) => "enum",
        ast::StatementKind::Interface(_) => "interface",
        ast::StatementKind::TypeAlias(_) => "type",
        ast::StatementKind::Namespace(_) => "namespace",
        ast::StatementKind::Annotation(_) => "annotation",
        ast::StatementKind::Macro(_) => "macro",
        ast::StatementKind::DeclareGlobal(_) => "declare global",
        ast::StatementKind::Variable(_) => "let/const",
        ast::StatementKind::Return(_) => "return",
        ast::StatementKind::If(_) => "if",
        ast::StatementKind::While(_) => "while",
        ast::StatementKind::DoWhile(_) => "do-while",
        ast::StatementKind::For(_) => "for",
        ast::StatementKind::ForIn(_) => "for-in",
        ast::StatementKind::ForOf(_) => "for-of",
        ast::StatementKind::Break(_) => "break",
        ast::StatementKind::Continue(_) => "continue",
        ast::StatementKind::Try(_) => "try",
        ast::StatementKind::Using(_) => "using",
        ast::StatementKind::Block(_) => "block",
        ast::StatementKind::Expression(_) => "expression",
        ast::StatementKind::Empty => "empty",
    }
}

fn expression_kind_name(kind: &ast::ExpressionKind) -> &'static str {
    match kind {
        ast::ExpressionKind::Identifier(_) => "identifier",
        ast::ExpressionKind::NumberLiteral(_) => "number",
        ast::ExpressionKind::BigIntLiteral(_) => "bigint",
        ast::ExpressionKind::StringLiteral(_) => "string",
        ast::ExpressionKind::BooleanLiteral(_) => "boolean",
        ast::ExpressionKind::NullLiteral => "null",
        ast::ExpressionKind::UndefinedLiteral => "undefined",
        ast::ExpressionKind::This => "this",
        ast::ExpressionKind::Super => "super",
        ast::ExpressionKind::ArrayLiteral(_) => "array",
        ast::ExpressionKind::Parenthesized(_) => "parenthesized",
        ast::ExpressionKind::Unary { .. } => "unary",
        ast::ExpressionKind::Update { .. } => "update",
        ast::ExpressionKind::Binary { .. } => "binary",
        ast::ExpressionKind::InstanceOf { .. } => "instanceof",
        ast::ExpressionKind::Conditional { .. } => "conditional",
        ast::ExpressionKind::Assignment { .. } => "assignment",
        ast::ExpressionKind::Call { .. } => "call",
        ast::ExpressionKind::Member { .. } => "member",
        ast::ExpressionKind::Index { .. } => "index",
        ast::ExpressionKind::New { .. } => "new",
        ast::ExpressionKind::Await(_) => "await",
        ast::ExpressionKind::Yield(_) => "yield",
        ast::ExpressionKind::Arrow(_) => "arrow function",
        ast::ExpressionKind::Function(_) => "function expression",
        ast::ExpressionKind::Class(_) => "class expression",
        ast::ExpressionKind::Import(_) => "dynamic import",
        ast::ExpressionKind::As { .. } => "as",
        ast::ExpressionKind::Match(_) => "match",
        ast::ExpressionKind::Template(_) => "template literal",
        ast::ExpressionKind::Quote(_) => "quote",
        ast::ExpressionKind::Annotation(_) => "annotation",
    }
}

/// Human-readable name of a match pattern kind, used in the
/// `backend-unsupported` diagnostic for patterns the native subset cannot test.
fn match_pattern_kind_name(kind: &ast::PatternKind) -> &'static str {
    match kind {
        ast::PatternKind::Wildcard => "wildcard",
        ast::PatternKind::Hole => "hole",
        ast::PatternKind::Binding(_) => "binding",
        ast::PatternKind::Literal(_) => "literal",
        ast::PatternKind::SpecialConstant(_) => "special-constant",
        ast::PatternKind::Type { .. } => "type",
        ast::PatternKind::Or(_) => "or",
        ast::PatternKind::Array(_) => "array",
        ast::PatternKind::Enum { .. } => "enum",
        ast::PatternKind::Rest(_) => "rest",
    }
}
