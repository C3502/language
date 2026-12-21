//! Target-independent mid-level representation consumed by native emitters.
//!
//! The lowering step translates the macro-expanded AST into a flat command
//! list with structured control flow. The first native milestone only covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.

use tsp::ast::{self, AssignmentOperator, BinaryOperator, UnaryOperator};

use std::collections::{BTreeMap, BTreeSet, HashMap};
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
    /// Per-expression static class name, when known (used by JSON serialization).
    pub expression_class_names: Vec<Option<String>>,
    /// Most recent static value kind of every local, keyed by name.
    pub value_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred return value kind of each declared function.
    pub function_return_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred return class of each declared function, when it returns an instance.
    pub function_return_classes: BTreeMap<String, String>,
    /// Inferred parameter value kinds of each declared function.
    pub function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
    /// Declared parameter count of each declared function (including rest).
    pub function_param_counts: BTreeMap<String, usize>,
    /// Whether the final parameter of a declared function is a `...rest` parameter.
    pub function_has_rest: BTreeMap<String, bool>,
    /// Maps a local variable that holds a zero-capture arrow function to the
    /// module-level declaration symbol (used for type hints like float promotion).
    pub function_aliases: BTreeMap<String, String>,
    /// Names stored in module-level globals (e.g. namespace variables and
    /// static class fields).
    pub globals: BTreeSet<String>,
    /// Top-level locals in `@tsp_main` that are captured by nested closures
    /// and therefore heap-boxed into 8-byte cells.
    pub top_level_boxed_locals: BTreeSet<String>,
    /// Class metadata (ids, parent chain, field counts, vtable method names)
    /// used by the emitter to lay out vtables, `new`, and `instanceof`.
    pub classes: Vec<MirClassInfo>,
    /// Nominal interface metadata (unique ids and transitive base ids).
    pub interfaces: Vec<MirInterfaceInfo>,
    /// Static generic RTTI type descriptors referenced by `MirExpression::TypeDesc`.
    pub type_descs: Vec<MirTypeDesc>,
    /// Generic type parameter names of each declared function.
    pub function_type_params: BTreeMap<String, Vec<String>>,
    /// Generator resume functions: map local name -> iterator object word offset.
    pub generator_field_maps: BTreeMap<String, BTreeMap<String, usize>>,
}

/// Runtime metadata for one lowered interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirInterfaceInfo {
    pub interface_id: i64,
    pub name: String,
    pub extends: Vec<i64>,
}

/// One node of the static generic RTTI descriptor graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirTypeDesc {
    Primitive(i64),
    Class { id: i64, args: Vec<usize> },
    Interface { id: i64, args: Vec<usize> },
    Union(Vec<usize>),
    Intersection(Vec<usize>),
    Array(usize),
    Tuple(Vec<usize>),
}

/// Runtime metadata for one lowered class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirClassInfo {
    pub class_id: i64,
    pub name: String,
    pub parent_id: i64,
    pub field_count: usize,
    /// Method function names ordered by vtable slot index. Each entry refers to
    /// a `MirFunctionDecl` whose uniform thunk is stored in the class vtable.
    pub vtable_methods: Vec<String>,
    /// Transitive implemented interface ids (including superclass and base interfaces).
    pub interfaces: Vec<i64>,
    /// Generic type parameter names declared on this class.
    pub type_params: Vec<String>,
    /// Ordered field layout: (name, slot, value kind, class name).
    pub field_layout: Vec<(String, usize, MirValueKind, Option<String>)>,
    /// Vtable slot of `equals` when the class implements `Hashable`, else `-1`.
    pub hashable_eq_slot: i64,
    /// Vtable slot of `hashCode` when the class implements `Hashable`, else `-1`.
    pub hashable_hash_slot: i64,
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
    /// Flat state-machine labels used inside lowered generator bodies.
    GenLabel(u32),
    GenGoto(u32),
    GenBranch {
        condition: MirExprId,
        when_true: u32,
        when_false: u32,
    },
    /// Suspends a generator, returning a `IteratorResult.Yield(value)` and
    /// resuming at `resume` on the next `.next()` call.
    GenYield {
        value: MirExprId,
        resume: u32,
    },
    /// Completes a generator with `IteratorResult.Done(value)`.
    GenReturn {
        value: Option<MirExprId>,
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
    /// Yields a value from a `match` block arm and jumps to the enclosing
    /// `match` expression's end label.
    MatchYield {
        value: MirExprId,
    },
    /// `try { body } catch (...) { ... } finally { ... }` statement for async
    /// rejection handling.
    Try {
        body: Vec<MirStatement>,
        catches: Vec<MirCatchClause>,
        finally_body: Option<Vec<MirStatement>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirCatchClause {
    pub binding: Option<String>,
    /// Empty means catch-all; non-empty matches if `err instanceof cid` for any `cid`.
    pub test_class_ids: Vec<i64>,
    pub guard: Option<MirExprId>,
    pub body: Vec<MirStatement>,
}

/// The initializer of a classic `for` loop: either a `let`/`const` declaration
/// or a bare expression (typically an assignment to an already-declared local).
#[derive(Debug, Clone, PartialEq)]
pub enum MirForInitializer {
    Variable(MirStatement),
    Expression(MirExprId),
    Multiple(Vec<MirStatement>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirFunctionDecl {
    pub name: String,
    pub parameters: Vec<String>,
    /// Generic type parameter names (passed as hidden descriptor arguments).
    pub type_parameters: Vec<String>,
    /// Whether each parameter may be omitted at the call site (`optional` or
    /// a `default_value` in source).
    pub parameters_optional: Vec<bool>,
    /// True when the final parameter is a `...rest` array parameter.
    pub has_rest: bool,
    /// True when the function is `async` and wraps its return/rejection in a `Promise`.
    pub is_async: bool,
    /// Outer variables captured by this closure, in environment slot order.
    pub captures: Vec<String>,
    /// Locals declared in this function (or its parameters) that are captured
    /// by a nested closure and must be heap-boxed into 8-byte cells.
    pub boxed_locals: BTreeSet<String>,
    pub return_type: String,
    pub body: Vec<MirStatement>,
    pub span: Option<Span>,
}

/// The shape [`MirBuilder::lower_function_body`] needs from a parameter
/// list: plain names, per-parameter optionality, default expressions, rest
/// flag, and any prologue statements emitted for destructuring parameters.
struct MirParameterList {
    names: Vec<String>,
    optional: Vec<bool>,
    defaults: Vec<Option<MirExprId>>,
    has_rest: bool,
    destructurings: Vec<(String, ast::ArrayBindingPattern)>,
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
    /// Reads one Unicode code point from a string at a UTF-16 code-unit index.
    /// This is used by `for...of`, whose iteration unit differs from indexing.
    StringCodePointAt {
        object: MirExprId,
        index: MirExprId,
    },
    /// Returns the number of UTF-16 code units consumed by the code point at
    /// the given string index. This keeps native `for...of` aligned with
    /// JavaScript when a code point is represented by a surrogate pair.
    StringCodePointStep {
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
        /// The synthetic local that holds the evaluated subject.
        subject_name: String,
        arms: Vec<MirMatchArm>,
    },
    /// An array literal containing one or more `...spread` segments.
    ArrayConcat {
        elements: Vec<MirArraySegment>,
    },
    /// A call containing one or more `...spread` arguments.
    SpreadCall {
        callee: MirExprId,
        args: Vec<MirCallArg>,
    },
    /// `++` / `--` applied to an array element. The object and index are
    /// evaluated exactly once, bounds-checked, updated and stored back.
    UpdateIndex {
        object: MirExprId,
        index: MirExprId,
        op: String,
        prefix: bool,
        kind: MirValueKind,
    },
    /// `++` / `--` applied to a class instance field, returning the old or
    /// updated value and always performing the store.
    UpdateField {
        object: MirExprId,
        offset: usize,
        op: String,
        prefix: bool,
    },
    /// A tagged enum constructed with one or more spread arguments.
    TaggedEnumSpread {
        tag: i64,
        segments: Vec<MirArraySegment>,
    },
    /// Runtime-checked `as` cast. Traps when the value cannot be cast to the
    /// target class or primitive kind.
    AsCast {
        value: MirExprId,
        target_class_id: Option<i64>,
        target_kind: Option<MirValueKind>,
        known_kind: MirValueKind,
    },
    /// Optional member read `object?.property`.
    OptionalMember {
        object: MirExprId,
        property: String,
    },
    /// Optional index read `object?.[index]`.
    OptionalIndex {
        object: MirExprId,
        index: MirExprId,
    },
    /// Optional call `callee?.(args...)`.
    OptionalCall {
        callee: MirExprId,
        args: Vec<MirCallArg>,
    },
    /// Allocates a tagged enum heap object `{ i64 tag, i64 fields... }`.
    TaggedEnum {
        tag: i64,
        fields: Vec<MirExprId>,
    },
    /// Reads word `offset` (in 8-byte words) from a non-null heap object.
    HeapLoad {
        object: MirExprId,
        offset: usize,
    },
    /// Allocates or references a closure object `{ ptr thunk, i64 cap_count, ptr cap_cells... }`.
    MakeClosure {
        function: String,
        captures: Vec<String>,
    },
    /// Special numeric test (`NaN` / `Infinity`) for `match` patterns.
    SpecialTest {
        kind: MirSpecialTest,
        operand: MirExprId,
    },
    /// Stores `value` into word `offset` of heap object `object`, returning `value`.
    HeapStore {
        object: MirExprId,
        offset: usize,
        value: MirExprId,
    },
    /// Allocates a class instance `{ i64 class_id, ptr vtable, i64 fields... }`
    /// and invokes its constructor function. `type_descs` are hidden type
    /// argument descriptor words attached to generic instances.
    NewObject {
        class_id: i64,
        class_name: String,
        field_count: usize,
        ctor_fn: String,
        args: Vec<MirCallArg>,
        type_descs: Vec<MirExprId>,
    },
    /// Calls a virtual method through `object`'s vtable at `vtable_slot`,
    /// passing `object` as the receiver (`argv[0]`).
    VirtualCall {
        object: MirExprId,
        vtable_slot: usize,
        args: Vec<MirCallArg>,
    },
    /// Runtime `value instanceof ClassName` check walking the class parent table.
    InstanceOf {
        value: MirExprId,
        target_class_id: i64,
    },
    /// Unwraps a `Promise` or triggers rejection propagation if it is rejected.
    Await {
        operand: MirExprId,
    },
    /// `Promise.resolve(value)`
    PromiseResolve {
        value: MirExprId,
    },
    /// `Promise.reject(reason)`
    PromiseReject {
        reason: MirExprId,
    },
    /// `new Promise(executor)`
    PromiseNew {
        executor: MirExprId,
    },
    /// Runtime RTTI check against a type descriptor word.
    InstanceOfDesc {
        value: MirExprId,
        target: MirExprId,
    },
    /// Checked `as` cast against a type descriptor; traps on mismatch.
    AsCastDesc {
        value: MirExprId,
        target: MirExprId,
    },
    /// Reference to a static descriptor constant (word pointer to descriptor).
    TypeDesc(usize),
    /// Dynamically builds a descriptor `{kind, id, args[]}`.
    TypeDescBuild {
        kind: i64,
        id: i64,
        args: Vec<MirExprId>,
    },
    /// Reads descriptor type argument `index` attached to an object instance.
    ClassTypeArg {
        object: MirExprId,
        index: usize,
    },
    /// Direct call to a generic function with hidden type descriptor arguments.
    GenericCall {
        callee: MirExprId,
        args: Vec<MirExprId>,
        type_args: Vec<MirExprId>,
    },
    /// Promise combinator (`all`, `race`, `allSettled`, `any`).
    PromiseCombinator {
        kind: MirPromiseCombinator,
        values: MirExprId,
        iterable_plan: Option<MirIterablePlan>,
    },
    /// `Promise.withResolvers()`.
    PromiseWithResolvers,
    /// `setTimeout(callback, delayMs, ...args)`.
    SetTimeout {
        callback: MirExprId,
        delay: Option<MirExprId>,
        args: Vec<MirExprId>,
    },
    /// `clearTimeout(handle)`.
    ClearTimeout {
        handle: Option<MirExprId>,
    },
    /// `new AbortController()`.
    AbortControllerNew,
    /// `AbortSignal.abort(reason?)`.
    AbortSignalAbort {
        reason: Option<MirExprId>,
    },
}

/// Promise combinator identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirPromiseCombinator {
    All,
    Race,
    AllSettled,
    Any,
}

/// Statically resolved synchronous iterator dispatch for an iterable object.
///
/// Native code uses the class vtable slots to materialize a generic iterable
/// into the array representation consumed by the promise runtime helpers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirIterablePlan {
    pub iterator_slot: Option<usize>,
    pub next_slot: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirArraySegment {
    Value(MirExprId),
    Spread(MirExprId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirCallArg {
    Value(MirExprId),
    Spread(MirExprId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirSpecialTest {
    IsNaN,
    IsInfinity,
    IsPositiveInfinity,
    IsNegativeInfinity,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirMatchBody {
    Expr(MirExprId),
    Block(Vec<MirStatement>),
}

/// One arm of a lowered [`MirExpression::Match`].
#[derive(Debug, Clone, PartialEq)]
pub struct MirMatchArm {
    pub test: Option<MirExprId>,
    pub guard: Option<MirExprId>,
    /// `(local_name, value_expr)` pairs bound after the pattern matches and
    /// before the guard and body execute.
    pub bindings: Vec<(String, MirExprId)>,
    pub body: MirMatchBody,
}

/// The static value kind of a local or expression, used to pick the right
/// code generation strategy (number vs string vs array vs boolean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MirValueKind {
    #[default]
    Unknown,
    Int,
    Float,
    String,
    Boolean,
    Array,
    Null,
    Undefined,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirLiteral {
    Int(i64),
    Float(f64),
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

/// Result of lowering one match pattern: an optional runtime test and the
/// captured bindings (name, value expression, narrowed interface name).
type MatchPatternBindings = Vec<(String, MirExprId, Option<String>)>;
type MatchPatternResult = (Option<MirExprId>, MatchPatternBindings);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalSlot {
    name: String,
    kind: LocalKind,
    value_kind: MirValueKind,
    array_element_kinds: Option<Vec<MirValueKind>>,
    /// When the local holds an instance of a known class, its qualified class name.
    class_name: Option<String>,
    /// When the local holds a class constructor alias (e.g. `const C = class {}`).
    class_ctor_alias: Option<String>,
    /// When the local is statically typed as an interface, its qualified interface key.
    interface_name: Option<String>,
}

/// Compile-time layout tracked while lowering classes.
#[derive(Debug, Clone)]
struct ClassLayout {
    class_id: i64,
    name: String,
    parent_name: Option<String>,
    parent_id: i64,
    /// Instance field name -> 0-based field slot (stored at heap word `2 + slot`).
    fields: BTreeMap<String, usize>,
    /// Instance field name -> static value kind.
    field_kinds: BTreeMap<String, MirValueKind>,
    /// Instance field name -> static class name (if the field holds a class instance).
    field_classes: BTreeMap<String, String>,
    /// Method name -> `(vtable_slot, concrete_fn_name, return_kind, return_class)`.
    methods: BTreeMap<String, (usize, String, MirValueKind, Option<String>)>,
    /// Ordered vtable function names.
    vtable_methods: Vec<String>,
    /// Getter property name -> vtable slot of `$get_<prop>`.
    getters: BTreeMap<String, (usize, MirValueKind, Option<String>)>,
    /// Setter property name -> vtable slot of `$set_<prop>`.
    setters: BTreeMap<String, usize>,
    /// Static field name -> global symbol name.
    static_fields: BTreeMap<String, String>,
    /// Static method name -> function symbol name.
    static_methods: BTreeMap<String, String>,
    /// Static getter name -> function symbol name.
    static_getters: BTreeMap<String, String>,
    /// Static setter name -> function symbol name.
    static_setters: BTreeMap<String, String>,
    /// Constructor function symbol name (`<Class>$ctor`).
    ctor_fn: String,
    /// Transitive implemented interface ids.
    implemented_interfaces: Vec<i64>,
    /// Generic type parameter names.
    type_params: Vec<String>,
    /// True when the class implements `Hashable` (directly, through an
    /// interface, or by inheriting from a `Hashable` class).
    hashable: bool,
    /// Static element kind produced by the class's iterator protocol, when
    /// the class declaration makes it statically known.
    iterable_element_kind: MirValueKind,
}

#[derive(Debug)]
pub struct MirBuilder {
    module: MirModule,
    expressions: Vec<MirExpression>,
    diagnostics: Vec<Diagnostic>,
    locals: Vec<LocalSlot>,
    options: LowerOptions,
    expression_value_kinds: Vec<MirValueKind>,
    /// Per-expression static class name (parallel to `expressions`), when known.
    expression_class_names: Vec<Option<String>>,
    local_value_kinds: BTreeMap<String, MirValueKind>,
    function_return_kinds: BTreeMap<String, MirValueKind>,
    function_return_classes: BTreeMap<String, String>,
    function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
    function_param_counts: BTreeMap<String, usize>,
    function_has_rest: BTreeMap<String, bool>,
    function_aliases: BTreeMap<String, String>,
    destructure_counter: u32,
    arrow_counter: usize,
    globals: BTreeSet<String>,
    const_enums: BTreeMap<String, BTreeMap<String, MirLiteral>>,
    tagged_enums: BTreeMap<String, BTreeMap<String, (i64, usize)>>,
    namespaces: BTreeMap<String, BTreeMap<String, String>>,
    namespace_prefix: Option<String>,
    match_block_depth: usize,
    top_level_boxed_locals: BTreeSet<String>,
    /// Class layouts keyed by qualified class name.
    classes: BTreeMap<String, ClassLayout>,
    /// Ordered class names in registration order (class_id = index + 1).
    class_order: Vec<String>,
    /// Active class name when lowering inside a class body (`this` / `super`).
    current_class: Option<String>,
    /// True when lowering inside a static method or `static {}` block.
    in_static_context: bool,
    /// Stack of lexical scopes tracking active `using` bindings `(local_name, class_name, is_await)`.
    using_scopes: Vec<Vec<(String, Option<String>, bool)>>,
    /// Depth of `using_scopes` at the start of each enclosing loop (for `break`/`continue` cleanup).
    loop_using_depths: Vec<usize>,
    /// Depth of `using_scopes` at the start of the current function (for `return` cleanup).
    fn_using_depth: usize,
    /// Aliases bound to `std/async`'s `Promise`.
    promise_aliases: BTreeSet<String>,
    /// Unwrapped fulfillment value kind of `async` functions/methods.
    async_return_kinds: BTreeMap<String, MirValueKind>,
    /// Unwrapped fulfillment class name of `async` functions/methods.
    async_return_classes: BTreeMap<String, String>,
    /// Class names of module-level globals (persisted across module boundaries).
    global_class_names: BTreeMap<String, String>,
    /// Interface declarations (key -> (extends names, members)).
    interfaces: BTreeMap<String, (Vec<String>, Vec<ast::InterfaceMember>)>,
    /// Interfaces that directly extend the standard `Hashable` protocol.
    hashable_interfaces: BTreeSet<String>,
    /// Default methods attached to classes that implement an interface.
    interface_defaults: BTreeMap<String, Vec<ast::ClassMember>>,
    /// Generator function key -> synthetic iterator class name.
    generator_classes: BTreeMap<String, String>,
    /// Synthetic iterator classes produced by `async function*`.
    async_generator_classes: BTreeSet<String>,
    /// True while lowering a generator body so `yield` is accepted.
    in_generator: bool,
    /// Generator next-function frame field maps (function name -> name -> offset).
    generator_field_maps: BTreeMap<String, BTreeMap<String, usize>>,
    /// Exported symbol map per loaded module (`module_id -> (export_name -> qualified_symbol)`).
    module_exports: BTreeMap<usize, BTreeMap<String, String>>,
    /// Active module's imported local aliases (`local_name -> target_qualified_symbol`).
    import_aliases: BTreeMap<String, String>,
    /// Active module's resolved relative import specifiers (`specifier -> dep_module_id`).
    current_module_imports: BTreeMap<String, usize>,
    /// Active module's relative specifiers whose bindings are all
    /// compile-time-only declarations in the target module. Such imports are
    /// erased instead of demanding a runtime binding.
    current_compile_time_imports: BTreeSet<String>,
    /// Interface declaration keys in registration order (interface_id = index + 1).
    interface_order: Vec<String>,
    /// Static RTTI descriptors registered during lowering.
    type_descs: Vec<MirTypeDesc>,
    /// Generic type parameters of each declared function.
    function_type_params: BTreeMap<String, Vec<String>>,
    /// Parameter type nodes of generic functions (for type-argument inference).
    function_param_types: BTreeMap<String, Vec<Option<ast::TypeNode>>>,
    /// Type parameter names lexically in scope while lowering the current function.
    current_type_params: Vec<String>,
    /// Aliases of `std/async` runtime symbols.
    timeout_aliases: BTreeSet<String>,
    clear_timeout_aliases: BTreeSet<String>,
    abort_controller_aliases: BTreeSet<String>,
    abort_signal_aliases: BTreeSet<String>,
    stdlib_aliases: BTreeMap<String, String>,
    stdlib_namespaces: BTreeMap<String, String>,
    stdlib_var_kinds: BTreeMap<String, StdKind>,
    stdlib_expr_kinds: BTreeMap<usize, StdKind>,
    overload_symbols: HashMap<(String, Span), String>,
    overload_candidates: BTreeMap<String, Vec<(Span, Vec<MirValueKind>)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdKind {
    Map,
    Set,
    ArrayBuffer,
    TypedArray(u8),
    DataView,
    Error,
    Symbol,
    RegExp,
}

fn mir_kind_from_type_node(type_node: &ast::TypeNode) -> MirValueKind {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, .. } => match name.name.as_str() {
            "Int" | "BigInt" => MirValueKind::Int,
            "Float" | "Number" => MirValueKind::Float,
            "String" => MirValueKind::String,
            "Boolean" => MirValueKind::Boolean,
            "Array" | "ReadonlyArray" => MirValueKind::Array,
            _ => MirValueKind::Unknown,
        },
        ast::TypeNodeKind::Array(_) | ast::TypeNodeKind::Tuple(_) => MirValueKind::Array,
        ast::TypeNodeKind::Optional(inner)
        | ast::TypeNodeKind::Parenthesized(inner)
        | ast::TypeNodeKind::Readonly(inner)
        | ast::TypeNodeKind::Rest(inner) => mir_kind_from_type_node(inner),
        ast::TypeNodeKind::Union(types) => {
            let mut kinds = types.iter().map(mir_kind_from_type_node);
            let first = kinds.next().unwrap_or(MirValueKind::Unknown);
            if first != MirValueKind::Unknown && kinds.all(|kind| kind == first) {
                first
            } else {
                MirValueKind::Unknown
            }
        }
        _ => MirValueKind::Unknown,
    }
}

impl MirBuilder {
    pub fn new(options: &LowerOptions) -> Self {
        let mut builder = Self {
            module: MirModule::default(),
            expressions: Vec::new(),
            diagnostics: Vec::new(),
            locals: Vec::new(),
            options: options.clone(),
            expression_value_kinds: Vec::new(),
            expression_class_names: Vec::new(),
            local_value_kinds: BTreeMap::new(),
            function_return_kinds: BTreeMap::new(),
            function_return_classes: BTreeMap::new(),
            function_param_kinds: BTreeMap::new(),
            function_param_counts: BTreeMap::new(),
            function_has_rest: BTreeMap::new(),
            function_aliases: BTreeMap::new(),
            destructure_counter: 0,
            arrow_counter: 0,
            globals: BTreeSet::new(),
            const_enums: BTreeMap::new(),
            tagged_enums: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            namespace_prefix: None,
            match_block_depth: 0,
            top_level_boxed_locals: BTreeSet::new(),
            classes: BTreeMap::new(),
            class_order: Vec::new(),
            current_class: None,
            in_static_context: false,
            using_scopes: Vec::new(),
            loop_using_depths: Vec::new(),
            fn_using_depth: 0,
            promise_aliases: BTreeSet::from(["Promise".to_owned()]),
            async_return_kinds: BTreeMap::new(),
            async_return_classes: BTreeMap::new(),
            global_class_names: BTreeMap::new(),
            interfaces: BTreeMap::new(),
            hashable_interfaces: BTreeSet::new(),
            interface_defaults: BTreeMap::new(),
            generator_classes: BTreeMap::new(),
            async_generator_classes: BTreeSet::new(),
            in_generator: false,
            generator_field_maps: BTreeMap::new(),
            module_exports: BTreeMap::new(),
            import_aliases: BTreeMap::new(),
            current_module_imports: BTreeMap::new(),
            current_compile_time_imports: BTreeSet::new(),
            interface_order: Vec::new(),
            type_descs: Vec::new(),
            function_type_params: BTreeMap::new(),
            function_param_types: BTreeMap::new(),
            current_type_params: Vec::new(),
            timeout_aliases: BTreeSet::new(),
            clear_timeout_aliases: BTreeSet::new(),
            abort_controller_aliases: BTreeSet::new(),
            abort_signal_aliases: BTreeSet::new(),
            stdlib_aliases: BTreeMap::new(),
            stdlib_namespaces: BTreeMap::new(),
            stdlib_var_kinds: BTreeMap::new(),
            stdlib_expr_kinds: BTreeMap::new(),
            overload_symbols: HashMap::new(),
            overload_candidates: BTreeMap::new(),
        };
        builder.tagged_enums.insert(
            "IteratorResult".to_owned(),
            BTreeMap::from([
                ("Yield".to_owned(), (0i64, 1usize)),
                ("Done".to_owned(), (1i64, 1usize)),
            ]),
        );
        builder.tagged_enums.insert(
            "PromiseSettledResult".to_owned(),
            BTreeMap::from([
                ("Fulfilled".to_owned(), (0i64, 1usize)),
                ("Rejected".to_owned(), (1i64, 1usize)),
            ]),
        );
        builder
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
        self.module.expression_class_names = std::mem::take(&mut self.expression_class_names);
        self.module.value_kinds = std::mem::take(&mut self.local_value_kinds);
        self.module.function_return_kinds = std::mem::take(&mut self.function_return_kinds);
        self.module.function_return_classes = std::mem::take(&mut self.function_return_classes);
        self.module.function_param_kinds = std::mem::take(&mut self.function_param_kinds);
        self.module.function_param_counts = std::mem::take(&mut self.function_param_counts);
        self.module.function_has_rest = std::mem::take(&mut self.function_has_rest);
        self.module.function_aliases = std::mem::take(&mut self.function_aliases);
        self.module.globals = std::mem::take(&mut self.globals);
        self.module.top_level_boxed_locals = std::mem::take(&mut self.top_level_boxed_locals);
        self.module.classes = self
            .class_order
            .iter()
            .filter_map(|name| self.classes.get(name))
            .map(|layout| MirClassInfo {
                class_id: layout.class_id,
                name: layout.name.clone(),
                parent_id: layout.parent_id,
                field_count: layout.fields.len(),
                vtable_methods: layout.vtable_methods.clone(),
                interfaces: layout.implemented_interfaces.clone(),
                type_params: layout.type_params.clone(),
                hashable_eq_slot: if layout.hashable {
                    layout
                        .methods
                        .get("equals")
                        .map_or(-1, |(slot, _, _, _)| *slot as i64)
                } else {
                    -1
                },
                hashable_hash_slot: if layout.hashable {
                    layout
                        .methods
                        .get("hashCode")
                        .map_or(-1, |(slot, _, _, _)| *slot as i64)
                } else {
                    -1
                },
                field_layout: layout
                    .fields
                    .iter()
                    .map(|(fname, &slot)| {
                        (
                            fname.clone(),
                            slot,
                            layout
                                .field_kinds
                                .get(fname)
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            layout.field_classes.get(fname).cloned(),
                        )
                    })
                    .collect(),
            })
            .collect();
        let interface_ids: BTreeMap<&str, i64> = self
            .interface_order
            .iter()
            .enumerate()
            .map(|(i, key)| (key.as_str(), i as i64 + 1))
            .collect();
        self.module.interfaces = self
            .interface_order
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let extends = self
                    .interfaces
                    .get(key)
                    .map(|(ext, _)| {
                        ext.iter()
                            .filter_map(|name| interface_ids.get(name.as_str()).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                MirInterfaceInfo {
                    interface_id: i as i64 + 1,
                    name: key.clone(),
                    extends,
                }
            })
            .collect();
        self.module.type_descs = std::mem::take(&mut self.type_descs);
        self.module.function_type_params = std::mem::take(&mut self.function_type_params);
        self.module.generator_field_maps = std::mem::take(&mut self.generator_field_maps);
    }

    pub fn statements(&self) -> &[MirStatement] {
        &self.module.statements
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn expression_id(&mut self, expression: MirExpression) -> MirExprId {
        if let MirExpression::Local { name } = &expression {
            let kind = self.local_value_kind(name);
            let cls = self.local_class_name(name);
            let stdk = self.stdlib_var_kinds.get(name).copied();
            self.expressions.push(expression);
            self.expression_value_kinds.push(kind);
            self.expression_class_names.push(cls);
            let id = MirExprId(self.expressions.len() - 1);
            if let Some(sk) = stdk {
                self.stdlib_expr_kinds.insert(id.0, sk);
            }
            return id;
        }
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        let kind = self.infer_expr_value_kind(id);
        let cls = self.infer_expr_class_name(id);
        self.expression_value_kinds.push(kind);
        self.expression_class_names.push(cls);
        id
    }

    fn expression_id_with_meta(
        &mut self,
        expression: MirExpression,
        kind: MirValueKind,
        class_name: Option<String>,
    ) -> MirExprId {
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        self.expression_value_kinds.push(kind);
        self.expression_class_names.push(class_name);
        id
    }

    fn expr_class_name(&self, id: MirExprId) -> Option<String> {
        self.expression_class_names.get(id.0).cloned().flatten()
    }

    fn infer_expr_class_name(&self, id: MirExprId) -> Option<String> {
        match self.expression(id) {
            MirExpression::NewObject { class_name, .. } => Some(class_name.clone()),
            MirExpression::Local { name } => self.local_class_name(name),
            MirExpression::Call { callee, .. } | MirExpression::SpreadCall { callee, .. } => {
                if let MirExpression::Local { name } = self.expression(*callee) {
                    self.function_return_classes.get(name).cloned()
                } else {
                    None
                }
            }
            MirExpression::Await { operand } => match self.expression(*operand) {
                MirExpression::PromiseResolve { value } => self.expr_class_name(*value),
                MirExpression::Call { callee, .. } | MirExpression::SpreadCall { callee, .. } => {
                    if let MirExpression::Local { name } = self.expression(*callee) {
                        self.async_return_classes.get(name).cloned()
                    } else {
                        None
                    }
                }
                _ => None,
            },
            MirExpression::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let a = self.expr_class_name(*when_true);
                let b = self.expr_class_name(*when_false);
                if a == b {
                    a
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn local_class_name(&self, name: &str) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.class_name.clone())
            .or_else(|| self.global_class_names.get(name).cloned())
    }

    fn local_class_ctor_alias(&self, name: &str) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.class_ctor_alias.clone())
    }

    fn update_local_class_name(&mut self, name: &str, class_name: Option<String>) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.class_name = class_name;
        }
    }

    fn update_local_class_ctor_alias(&mut self, name: &str, alias: Option<String>) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.class_ctor_alias = alias;
        }
    }

    fn local_interface_name(&self, name: &str) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .and_then(|slot| slot.interface_name.clone())
    }

    fn update_local_interface_name(&mut self, name: &str, interface_name: Option<String>) {
        if let Some(slot) = self.locals.iter_mut().rev().find(|s| s.name == name) {
            slot.interface_name = interface_name;
        }
    }

    fn expr_interface_name(&self, id: MirExprId) -> Option<String> {
        match self.expression(id) {
            MirExpression::Local { name } => self.local_interface_name(name),
            _ => None,
        }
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
            class_name: None,
            class_ctor_alias: None,
            interface_name: None,
        });
    }

    fn declare_local_with_kind(&mut self, name: String, kind: LocalKind, value_kind: MirValueKind) {
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: None,
            class_name: None,
            class_ctor_alias: None,
            interface_name: None,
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
                class_name: None,
                class_ctor_alias: None,
                interface_name: None,
            });
        }
    }

    fn local_value_kind(&self, name: &str) -> MirValueKind {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value_kind)
            .unwrap_or_else(|| {
                self.local_value_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown)
            })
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
                    || (slot.value_kind == MirValueKind::Int && value_kind == MirValueKind::Float)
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
            || (*entry == MirValueKind::Int && value_kind == MirValueKind::Float)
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
            MirExpression::Literal(MirLiteral::Int(_)) => MirValueKind::Int,
            MirExpression::Literal(MirLiteral::Float(_)) => MirValueKind::Float,
            MirExpression::Literal(MirLiteral::String(_)) => MirValueKind::String,
            MirExpression::Literal(MirLiteral::Boolean(_)) => MirValueKind::Boolean,
            MirExpression::Literal(MirLiteral::Null) => MirValueKind::Null,
            MirExpression::Literal(MirLiteral::Undefined) => MirValueKind::Undefined,
            MirExpression::ArrayLiteral { .. } | MirExpression::ArrayConcat { .. } => {
                MirValueKind::Array
            }
            MirExpression::SpecialTest { .. } | MirExpression::InstanceOf { .. } => {
                MirValueKind::Boolean
            }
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
                MirValueKind::Int
            }
            MirExpression::StringCodePointAt { .. } => MirValueKind::String,
            MirExpression::StringCodePointStep { .. } => MirValueKind::Int,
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
        self.array_element_kind_of(object)
    }

    /// Returns the common static element kind of an array literal or of the
    /// array literal that most recently initialized a local, or Unknown.
    fn array_element_kind_of(&self, object: MirExprId) -> MirValueKind {
        let kinds = match self.expression(object) {
            MirExpression::ArrayLiteral { element_kinds, .. } => Some(element_kinds),
            _ => self.local_array_element_kinds(object),
        };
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
        if let Some(kind) = self.expression_value_kinds.get(id.0).copied() {
            if kind != MirValueKind::Unknown {
                return kind;
            }
        }
        match self.expression(id) {
            MirExpression::Binary { op, left, right } if op == "+" => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::String || right_kind == MirValueKind::String {
                    MirValueKind::String
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else {
                    MirValueKind::Int
                }
            }
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "-" | "*" | "/" | "%" | "**") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else {
                    MirValueKind::Int
                }
            }
            // Binary bitwise ops preserve the integer value model.
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "&" | "|" | "^" | "<<" | ">>" | ">>>") =>
            {
                MirValueKind::Int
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
                MirValueKind::Int
            }
            MirExpression::Call { callee, .. }
            | MirExpression::SpreadCall { callee, .. }
            | MirExpression::OptionalCall { callee, .. } => {
                if let MirExpression::Local { name } = self.expression(*callee) {
                    if name.starts_with("$std:") {
                        return self.expression_value_kinds[id.0];
                    }
                }
                match self.expression(*callee) {
                    MirExpression::Member { property, .. } if property == "toString" => {
                        MirValueKind::String
                    }
                    MirExpression::Member { property, .. } if property == "charAt" => {
                        MirValueKind::String
                    }
                    MirExpression::Member { property, .. } if property == "__slice__" => {
                        MirValueKind::Array
                    }
                    MirExpression::Local { name } => self
                        .function_return_kinds
                        .get(name)
                        .or_else(|| {
                            self.function_aliases
                                .get(name)
                                .and_then(|target| self.function_return_kinds.get(target))
                        })
                        .copied()
                        .unwrap_or(MirValueKind::Unknown),
                    _ => MirValueKind::Unknown,
                }
            }
            MirExpression::OptionalMember { object, property }
                if property == "length"
                    && matches!(
                        self.infer_expr_value_kind(*object),
                        MirValueKind::Array
                            | MirValueKind::String
                            | MirValueKind::Null
                            | MirValueKind::Undefined
                            | MirValueKind::Unknown
                    ) =>
            {
                MirValueKind::Int
            }
            MirExpression::PromiseResolve { .. }
            | MirExpression::PromiseReject { .. }
            | MirExpression::PromiseNew { .. }
            | MirExpression::PromiseCombinator { .. }
            | MirExpression::PromiseWithResolvers
            | MirExpression::TypeDesc(_)
            | MirExpression::TypeDescBuild { .. }
            | MirExpression::ClassTypeArg { .. }
            | MirExpression::AbortControllerNew
            | MirExpression::AbortSignalAbort { .. }
            | MirExpression::InstanceOfDesc { .. } => {
                if matches!(self.expression(id), MirExpression::InstanceOfDesc { .. }) {
                    MirValueKind::Boolean
                } else {
                    MirValueKind::Unknown
                }
            }
            MirExpression::SetTimeout { .. } => MirValueKind::Int,
            MirExpression::ClearTimeout { .. } | MirExpression::AsCastDesc { .. } => {
                MirValueKind::Unknown
            }
            MirExpression::GenericCall { callee, .. } => match self.expression(*callee) {
                MirExpression::Local { name } => self
                    .function_return_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown),
                _ => MirValueKind::Unknown,
            },
            MirExpression::Member { property, .. } if property == "aborted" => {
                MirValueKind::Boolean
            }
            MirExpression::Await { operand } => match self.expression(*operand) {
                MirExpression::PromiseResolve { value } => self.infer_expr_value_kind(*value),
                MirExpression::Call { callee, .. }
                | MirExpression::SpreadCall { callee, .. }
                | MirExpression::OptionalCall { callee, .. } => {
                    let awaited_std_kind = match self.expression(*callee) {
                        MirExpression::Local { name } => match name.as_str() {
                            "$std:Int_parse"
                            | "$std:Int_Int8_parse"
                            | "$std:Int_Int16_parse"
                            | "$std:Int_Int32_parse"
                            | "$std:Int_UInt8_parse"
                            | "$std:Int_UInt16_parse"
                            | "$std:Int_UInt32_parse"
                            | "$std:Int_UInt64_parse" => Some(MirValueKind::Int),
                            "$std:Float_parse" | "$std:Float_Float32_parse" => {
                                Some(MirValueKind::Float)
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(kind) = awaited_std_kind {
                        return kind;
                    }
                    let direct_kind = self
                        .expression_value_kinds
                        .get(operand.0)
                        .copied()
                        .unwrap_or(MirValueKind::Unknown);
                    if direct_kind != MirValueKind::Unknown {
                        direct_kind
                    } else {
                        match self.expression(*callee) {
                            MirExpression::Local { name } => self
                                .async_return_kinds
                                .get(name)
                                .or_else(|| {
                                    self.function_aliases
                                        .get(name)
                                        .and_then(|target| self.async_return_kinds.get(target))
                                })
                                .copied()
                                .unwrap_or(MirValueKind::Unknown),
                            _ => MirValueKind::Unknown,
                        }
                    }
                }
                _ => MirValueKind::Unknown,
            },
            MirExpression::TemplateConcat { .. } => MirValueKind::String,
            MirExpression::Update { operand, .. } => self.infer_expr_value_kind(*operand),
            MirExpression::UpdateField { .. } | MirExpression::UpdateIndex { .. } => {
                MirValueKind::Int
            }
            // A match yields whichever arm body runs, so its kind is the common
            // kind of every arm body when they agree, and `Unknown` otherwise.
            MirExpression::Match { arms, .. } => {
                let mut iter = arms.iter().map(|arm| match &arm.body {
                    MirMatchBody::Expr(expr) => self.infer_expr_value_kind(*expr),
                    MirMatchBody::Block(stmts) => self.infer_match_block_yield_kind(stmts),
                });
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
        self.top_level_boxed_locals =
            crate::capture::captured_in_statements(&source_file.statements, &BTreeSet::new());
        // Pre-register built-in `Error` hierarchy so `class MyError extends Error`,
        // `new Error("msg")`, and `catch (e: Error)` work natively.
        self.register_builtin_errors();
        self.register_string_iterator();
        self.register_collection_iterators();
        self.register_overloads(&source_file.statements);
        self.preregister_declarations(&source_file.statements, None);
        let statements = self.lower_statements(&source_file.statements);
        self.module.statements.extend(statements);
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    fn lower_loaded_modules(&mut self, modules: &[crate::modules::LoadedModule]) -> LowerResult {
        self.register_builtin_errors();
        self.register_string_iterator();
        self.register_collection_iterators();
        let entry_idx = modules.len().saturating_sub(1);
        for (idx, loaded) in modules.iter().enumerate() {
            let is_entry = idx == entry_idx;
            let prefix = (!is_entry).then(|| format!("$m{}", loaded.id));
            self.namespace_prefix = prefix.clone();
            self.current_module_imports = loaded.resolved_imports.clone();
            self.current_compile_time_imports = loaded.compile_time_imports.clone();
            self.import_aliases.clear();

            self.populate_module_imports(&loaded.source_file.statements);
            self.register_overloads(&loaded.source_file.statements);

            if let Some(ref p) = prefix {
                self.preregister_module_scope(&loaded.source_file.statements, p, loaded.id);
            } else {
                self.top_level_boxed_locals = crate::capture::captured_in_statements(
                    &loaded.source_file.statements,
                    &BTreeSet::new(),
                );
                self.preregister_declarations(&loaded.source_file.statements, None);
            }

            let statements = self.lower_statements(&loaded.source_file.statements);
            self.module.statements.extend(statements);

            if !is_entry {
                for slot in &self.locals {
                    if self.globals.contains(&slot.name) {
                        if let Some(ref cls) = slot.class_name {
                            self.global_class_names
                                .insert(slot.name.clone(), cls.clone());
                        }
                    }
                }
                self.locals.clear();
            }
            self.namespace_prefix = None;
            self.current_module_imports.clear();
            self.current_compile_time_imports.clear();
            self.import_aliases.clear();
        }
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
    }

    fn populate_module_imports(&mut self, statements: &[ast::Statement]) {
        for stmt in statements {
            let ast::StatementKind::Import(import) = &stmt.kind else {
                continue;
            };
            if import.is_type_only {
                continue;
            }
            let Some(&dep_id) = self.current_module_imports.get(&import.source.value) else {
                continue;
            };
            let dep_exports = self
                .module_exports
                .get(&dep_id)
                .cloned()
                .unwrap_or_default();
            if let Some(ref default_id) = import.default_import {
                if let Some(target) = dep_exports.get("default") {
                    self.import_aliases
                        .insert(default_id.name.clone(), target.clone());
                }
            }
            if let Some(ref ns_id) = import.namespace_import {
                let ns_key = format!("$m{dep_id}$exports");
                self.import_aliases.insert(ns_id.name.clone(), ns_key);
            }
            for spec in &import.named_imports {
                if spec.is_type_only {
                    continue;
                }
                let Some(imported) = spec.imported.as_identifier() else {
                    continue;
                };
                let local = spec.local.as_ref().unwrap_or(imported);
                if let Some(target) = dep_exports.get(&imported.name) {
                    self.import_aliases
                        .insert(local.name.clone(), target.clone());
                }
            }
        }
    }

    fn preregister_module_scope(
        &mut self,
        statements: &[ast::Statement],
        prefix: &str,
        module_id: usize,
    ) {
        self.namespaces.entry(prefix.to_owned()).or_default();

        // Pass 1: register all top-level module declarations into `namespaces[prefix]` and `globals`.
        for stmt in statements {
            let inner = match &stmt.kind {
                ast::StatementKind::Export(exp) => match &exp.kind {
                    ast::ExportKind::Declaration(d) | ast::ExportKind::DefaultDeclaration(d) => {
                        Some(&**d)
                    }
                    ast::ExportKind::DefaultExpression(_) => {
                        let def_sym = format!("{prefix}$default");
                        self.globals.insert(def_sym);
                        None
                    }
                    _ => None,
                },
                _ => Some(stmt),
            };
            let Some(inner) = inner else { continue };
            match &inner.kind {
                ast::StatementKind::Function(func) => {
                    let qual = format!("{prefix}${}", func.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(func.name.name.clone(), qual);
                }
                ast::StatementKind::Variable(var) => {
                    for decl in &var.declarations {
                        let mut bound = Vec::new();
                        collect_binding_names(&decl.pattern, &mut bound);
                        for name in bound {
                            let qual = format!("{prefix}${name}");
                            self.globals.insert(qual.clone());
                            self.namespaces
                                .entry(prefix.to_owned())
                                .or_default()
                                .insert(name, qual);
                        }
                    }
                }
                ast::StatementKind::Enum(decl) => {
                    let qual = format!("{prefix}${}", decl.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_enum(decl, Some(prefix));
                }
                ast::StatementKind::Class(decl) => {
                    let qual = format!("{prefix}${}", decl.name.name);
                    self.namespaces
                        .entry(prefix.to_owned())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_class_decl(decl, Some(prefix));
                }
                ast::StatementKind::Namespace(ns) => {
                    self.preregister_namespace(ns, Some(prefix));
                }
                _ => {}
            }
        }

        // Pass 2: build this module's export table.
        let mut exports = BTreeMap::new();
        for stmt in statements {
            let ast::StatementKind::Export(exp) = &stmt.kind else {
                continue;
            };
            match &exp.kind {
                ast::ExportKind::Declaration(inner) => match &inner.kind {
                    ast::StatementKind::Function(f) => {
                        exports.insert(f.name.name.clone(), format!("{prefix}${}", f.name.name));
                    }
                    ast::StatementKind::Class(c) => {
                        exports.insert(c.name.name.clone(), format!("{prefix}${}", c.name.name));
                    }
                    ast::StatementKind::Enum(e) => {
                        exports.insert(e.name.name.clone(), format!("{prefix}${}", e.name.name));
                    }
                    ast::StatementKind::Namespace(ns) => {
                        if let Some(first) = ns.name.segments.first() {
                            exports.insert(first.name.clone(), format!("{prefix}${}", first.name));
                        }
                    }
                    ast::StatementKind::Variable(v) => {
                        for decl in &v.declarations {
                            let mut bound = Vec::new();
                            collect_binding_names(&decl.pattern, &mut bound);
                            for name in bound {
                                exports.insert(name.clone(), format!("{prefix}${name}"));
                            }
                        }
                    }
                    _ => {}
                },
                ast::ExportKind::DefaultDeclaration(inner) => {
                    let target = match &inner.kind {
                        ast::StatementKind::Function(f) => {
                            Some(format!("{prefix}${}", f.name.name))
                        }
                        ast::StatementKind::Class(c) => Some(format!("{prefix}${}", c.name.name)),
                        ast::StatementKind::Enum(e) => Some(format!("{prefix}${}", e.name.name)),
                        _ => None,
                    };
                    if let Some(t) = target {
                        exports.insert("default".to_owned(), t);
                    }
                }
                ast::ExportKind::DefaultExpression(_) => {
                    exports.insert("default".to_owned(), format!("{prefix}$default"));
                }
                ast::ExportKind::Named {
                    is_type_only: false,
                    specifiers,
                    source: None,
                } => {
                    for spec in specifiers {
                        if spec.is_type_only {
                            continue;
                        }
                        let Some(local) = spec.local.as_identifier() else {
                            continue;
                        };
                        let exported = spec
                            .exported
                            .as_ref()
                            .and_then(|e| e.as_identifier())
                            .unwrap_or(local);
                        let resolved = self
                            .namespaces
                            .get(prefix)
                            .and_then(|m| m.get(&local.name))
                            .cloned()
                            .or_else(|| self.import_aliases.get(&local.name).cloned())
                            .unwrap_or_else(|| format!("{prefix}${}", local.name));
                        exports.insert(exported.name.clone(), resolved);
                    }
                }
                ast::ExportKind::Named {
                    is_type_only: false,
                    specifiers,
                    source: Some(src),
                } => {
                    if let Some(&dep_id) = self.current_module_imports.get(&src.value) {
                        if let Some(dep_exports) = self.module_exports.get(&dep_id) {
                            for spec in specifiers {
                                if spec.is_type_only {
                                    continue;
                                }
                                let Some(imported) = spec.local.as_identifier() else {
                                    continue;
                                };
                                let exported = spec
                                    .exported
                                    .as_ref()
                                    .and_then(|e| e.as_identifier())
                                    .unwrap_or(imported);
                                if let Some(target) = dep_exports.get(&imported.name) {
                                    exports.insert(exported.name.clone(), target.clone());
                                }
                            }
                        }
                    }
                }
                ast::ExportKind::All {
                    is_type_only: false,
                    namespace,
                    source: src,
                } => {
                    if let Some(&dep_id) = self.current_module_imports.get(&src.value) {
                        if let Some(dep_exports) = self.module_exports.get(&dep_id).cloned() {
                            if let Some(ns_name) =
                                namespace.as_ref().and_then(|n| n.as_identifier())
                            {
                                let ns_key = format!("{prefix}${}", ns_name.name);
                                self.namespaces.insert(ns_key.clone(), dep_exports);
                                exports.insert(ns_name.name.clone(), ns_key);
                            } else {
                                for (k, v) in dep_exports {
                                    if k != "default" {
                                        exports.insert(k, v);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.namespaces
            .insert(format!("{prefix}$exports"), exports.clone());
        self.module_exports.insert(module_id, exports);
    }

    fn register_builtin_errors(&mut self) {
        let mut fields = BTreeMap::new();
        fields.insert("message".to_owned(), 0usize);
        fields.insert("name".to_owned(), 1usize);
        fields.insert("cause".to_owned(), 2usize);
        fields.insert("stack".to_owned(), 3usize);
        let mut field_kinds = BTreeMap::new();
        field_kinds.insert("message".to_owned(), MirValueKind::String);
        field_kinds.insert("name".to_owned(), MirValueKind::String);
        field_kinds.insert("cause".to_owned(), MirValueKind::Unknown);
        field_kinds.insert("stack".to_owned(), MirValueKind::Unknown);

        let error_id = (self.class_order.len() + 1) as i64;
        self.class_order.push("Error".to_owned());
        self.classes.insert(
            "Error".to_owned(),
            ClassLayout {
                class_id: error_id,
                name: "Error".to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: fields.clone(),
                field_kinds: field_kinds.clone(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([(
                    "toString".to_owned(),
                    (0, "Error$toString".to_owned(), MirValueKind::String, None),
                )]),
                vtable_methods: vec!["Error$toString".to_owned()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: "Error$ctor".to_owned(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
            },
        );
        // Emit `Error$ctor($this, message, cause)` which stores `name`,
        // `message`, and `cause` into words 3, 2, and 4.
        let this_ref = self.expression_id(MirExpression::Local {
            name: "$this".to_owned(),
        });
        let msg_ref = self.expression_id(MirExpression::Local {
            name: "message".to_owned(),
        });
        let cause_ref = self.expression_id(MirExpression::Local {
            name: "cause".to_owned(),
        });
        let name_ref = self.expression_id(MirExpression::Literal(MirLiteral::String(
            "Error".to_owned(),
        )));
        let store = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 2,
            value: msg_ref,
        });
        let store_name = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 3,
            value: name_ref,
        });
        let store_cause = self.expression_id(MirExpression::HeapStore {
            object: this_ref,
            offset: 4,
            value: cause_ref,
        });
        self.function_param_counts
            .insert("Error$ctor".to_owned(), 3);
        self.function_has_rest
            .insert("Error$ctor".to_owned(), false);
        self.module
            .statements
            .push(MirStatement::FunctionDecl(MirFunctionDecl {
                name: "Error$ctor".to_owned(),
                parameters: vec!["$this".to_owned(), "message".to_owned(), "cause".to_owned()],
                type_parameters: Vec::new(),
                parameters_optional: vec![false, true, true],
                has_rest: false,
                is_async: false,
                captures: Vec::new(),
                boxed_locals: BTreeSet::new(),
                return_type: "void".to_owned(),
                body: vec![
                    MirStatement::Expression {
                        expression: store_name,
                    },
                    MirStatement::Expression { expression: store },
                    MirStatement::Expression {
                        expression: store_cause,
                    },
                ],
                span: None,
            }));
        self.register_builtin_method("Error$toString", "Error_toString", MirValueKind::String);
    }

    fn register_string_iterator(&mut self) {
        let name = "$StringIterator";
        self.class_order.push(name.to_owned());
        self.classes.insert(
            name.to_owned(),
            ClassLayout {
                class_id: self.class_order.len() as i64,
                name: name.to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: BTreeMap::from([("text".to_owned(), 0), ("byte".to_owned(), 1)]),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([(
                    "next".to_owned(),
                    (
                        0,
                        "$StringIterator$next".to_owned(),
                        MirValueKind::Unknown,
                        None,
                    ),
                )]),
                vtable_methods: vec!["$StringIterator$next".to_owned()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: String::new(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::String,
            },
        );
        self.register_builtin_method(
            "$StringIterator$next",
            "StringIterator_next",
            MirValueKind::Unknown,
        );
    }

    fn register_iterator_class(&mut self, name: &str, next_op: &str, dispose_op: &str) {
        self.class_order.push(name.to_owned());
        let next_fn = format!("{name}$next");
        let iter_fn = format!("{name}$iterator");
        let dispose_fn = format!("{name}$dispose");
        self.classes.insert(
            name.to_owned(),
            ClassLayout {
                class_id: self.class_order.len() as i64,
                name: name.to_owned(),
                parent_name: None,
                parent_id: 0,
                fields: BTreeMap::from([
                    ("source".to_owned(), 0),
                    ("index".to_owned(), 1),
                    ("mode".to_owned(), 2),
                    ("done".to_owned(), 3),
                ]),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods: BTreeMap::from([
                    (
                        "next".to_owned(),
                        (0, next_fn.clone(), MirValueKind::Unknown, None),
                    ),
                    (
                        "iterator".to_owned(),
                        (
                            1,
                            iter_fn.clone(),
                            MirValueKind::Unknown,
                            Some(name.to_owned()),
                        ),
                    ),
                    (
                        "dispose".to_owned(),
                        (2, dispose_fn.clone(), MirValueKind::Unknown, None),
                    ),
                ]),
                vtable_methods: vec![next_fn.clone(), iter_fn.clone(), dispose_fn.clone()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: String::new(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
            },
        );
        self.register_builtin_method(&next_fn, next_op, MirValueKind::Unknown);
        self.register_builtin_method(&iter_fn, "Iterator_self", MirValueKind::Unknown);
        self.register_builtin_method(&dispose_fn, dispose_op, MirValueKind::Unknown);
    }

    fn register_collection_iterators(&mut self) {
        self.register_iterator_class(
            "$ArrayIterator",
            "ArrayIterator_next",
            "ArrayIterator_dispose",
        );
        self.register_iterator_class("$MapIterator", "MapIterator_next", "MapIterator_dispose");
        self.register_iterator_class("$SetIterator", "SetIterator_next", "SetIterator_dispose");
    }

    fn register_builtin_method(&mut self, name: &str, op: &str, kind: MirValueKind) {
        let receiver = self.expression_id(MirExpression::Local {
            name: "$this".to_owned(),
        });
        let result = self.stdlib_make_call(op.to_owned(), vec![receiver], kind, None);
        self.function_param_counts.insert(name.to_owned(), 1);
        self.function_has_rest.insert(name.to_owned(), false);
        self.module
            .statements
            .push(MirStatement::FunctionDecl(MirFunctionDecl {
                name: name.to_owned(),
                parameters: vec!["$this".to_owned()],
                parameters_optional: vec![false],
                has_rest: false,
                is_async: false,
                type_parameters: Vec::new(),
                captures: Vec::new(),
                boxed_locals: BTreeSet::new(),
                return_type: String::new(),
                body: vec![MirStatement::Return {
                    value: Some(result),
                }],
                span: None,
            }));
    }

    fn preregister_declarations(&mut self, statements: &[ast::Statement], prefix: Option<&str>) {
        // Interfaces are registered first so classes implementing them can
        // inherit default method implementations regardless of source order.
        for statement in statements {
            match &statement.kind {
                ast::StatementKind::Interface(decl) => self.register_interface(decl, prefix),
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => {
                        if let ast::StatementKind::Interface(decl) = &inner.kind {
                            self.register_interface(decl, prefix);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for statement in statements {
            match &statement.kind {
                ast::StatementKind::Enum(decl) => {
                    self.register_enum(decl, prefix);
                }
                ast::StatementKind::Class(decl) => {
                    self.register_class_decl(decl, prefix);
                }
                ast::StatementKind::Namespace(ns) => {
                    self.preregister_namespace(ns, prefix);
                }
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => {
                        self.preregister_declarations(std::slice::from_ref(inner), prefix);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn register_interface(&mut self, decl: &ast::InterfaceDeclaration, prefix: Option<&str>) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let hashable = decl
            .extends
            .iter()
            .any(|ty| self.type_node_mentions_hashable(ty, prefix));
        let extends = decl
            .extends
            .iter()
            .filter_map(|ty| self.resolve_interface_key(ty, prefix))
            .collect();
        if !self.interfaces.contains_key(&key) {
            self.interface_order.push(key.clone());
        }
        if hashable {
            self.hashable_interfaces.insert(key.clone());
        }
        self.interfaces.insert(key, (extends, decl.members.clone()));
    }

    /// Assigns a unique id to an interface declaration key.
    fn interface_id(&self, key: &str) -> Option<i64> {
        self.interface_order
            .iter()
            .position(|name| name == key)
            .map(|i| i as i64 + 1)
    }

    /// Collects an interface plus all transitively extended interfaces.
    fn collect_interface_ids(&self, key: &str, visited: &mut BTreeSet<i64>, out: &mut Vec<i64>) {
        let Some(id) = self.interface_id(key) else {
            return;
        };
        if !visited.insert(id) {
            return;
        }
        if let Some((extends, _)) = self.interfaces.get(key) {
            for base in extends {
                self.collect_interface_ids(base, visited, out);
            }
        }
        out.push(id);
    }

    /// Resolves a type node directly to an interface id, if it names one.
    fn resolve_type_node_interface_id(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> Option<i64> {
        match &ty.kind {
            ast::TypeNodeKind::Named { .. } | ast::TypeNodeKind::Qualified { .. } => {
                let key = self.resolve_interface_key(ty, prefix)?;
                self.interface_id(&key)
            }
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.resolve_type_node_interface_id(inner, prefix)
            }
            _ => None,
        }
    }

    fn resolve_interface_key(&self, ty: &ast::TypeNode, prefix: Option<&str>) -> Option<String> {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(p) = prefix {
                    let cand = format!("{p}${}", name.name);
                    if self.interfaces.contains_key(&cand) {
                        return Some(cand);
                    }
                }
                if let Some(aliased) = self.import_aliases.get(&name.name) {
                    if self.interfaces.contains_key(aliased) {
                        return Some(aliased.clone());
                    }
                }
                self.interfaces
                    .contains_key(&name.name)
                    .then(|| name.name.clone())
            }
            _ => None,
        }
    }

    /// Whether a type node names the standard `Hashable` protocol (directly
    /// or through a user interface that extends it).
    fn type_node_mentions_hashable(&self, ty: &ast::TypeNode, prefix: Option<&str>) -> bool {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(key) = self.resolve_interface_key(ty, prefix) {
                    if self.interface_is_hashable(&key) {
                        return true;
                    }
                    // A locally declared interface that merely shares the name
                    // `Hashable` is not the standard protocol.
                    if key == name.name || key.ends_with(&format!("${}", name.name)) {
                        return false;
                    }
                }
                name.name == "Hashable"
            }
            ast::TypeNodeKind::Qualified { name, .. } => name
                .segments
                .last()
                .is_some_and(|segment| segment.name == "Hashable"),
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.type_node_mentions_hashable(inner, prefix)
            }
            _ => false,
        }
    }

    fn interface_is_hashable(&self, key: &str) -> bool {
        let mut visited = BTreeSet::new();
        self.interface_is_hashable_inner(key, &mut visited)
    }

    fn interface_is_hashable_inner(&self, key: &str, visited: &mut BTreeSet<String>) -> bool {
        if !visited.insert(key.to_owned()) {
            return false;
        }
        if self.hashable_interfaces.contains(key) {
            return true;
        }
        if let Some((extends, _)) = self.interfaces.get(key) {
            for base in extends {
                if self.interface_is_hashable_inner(base, visited) {
                    return true;
                }
            }
        }
        false
    }

    fn collect_interface_default_methods(
        &self,
        interface_key: &str,
        visited: &mut BTreeSet<String>,
        out: &mut Vec<ast::ClassMember>,
    ) {
        if !visited.insert(interface_key.to_owned()) {
            return;
        }
        let Some((extends, members)) = self.interfaces.get(interface_key) else {
            return;
        };
        for ext in extends {
            self.collect_interface_default_methods(ext, visited, out);
        }
        for member in members {
            let ast::InterfaceMemberKind::Method(method) = &member.kind else {
                continue;
            };
            let Some(body) = &method.body else {
                continue;
            };
            out.push(ast::ClassMember {
                span: member.span,
                annotations: Vec::new(),
                kind: ast::ClassMemberKind::Method(ast::ClassMethodDeclaration {
                    span: method.span,
                    modifiers: ast::MemberModifiers::default(),
                    name: method.name.clone(),
                    type_parameters: method.type_parameters.clone(),
                    parameters: method.parameters.clone(),
                    return_type: method.return_type.clone(),
                    body: body.clone(),
                    is_async: method.is_async,
                    is_generator: method.is_generator,
                }),
            });
        }
    }

    fn class_effective_members(
        &mut self,
        key: &str,
        parent_name: Option<&str>,
        members: &[ast::ClassMember],
        implements: &[ast::TypeNode],
        prefix: Option<&str>,
    ) -> Vec<ast::ClassMember> {
        let mut defaults: Vec<ast::ClassMember> = Vec::new();
        for ty in implements {
            let Some(iface_key) = self.resolve_interface_key(ty, prefix) else {
                continue;
            };
            let mut candidates = Vec::new();
            let mut visited = BTreeSet::new();
            self.collect_interface_default_methods(&iface_key, &mut visited, &mut candidates);
            for candidate in candidates {
                let ast::ClassMemberKind::Method(method) = &candidate.kind else {
                    continue;
                };
                let Some(mname) = member_name_str(&method.name) else {
                    continue;
                };
                let explicit = members.iter().any(|m| match &m.kind {
                    ast::ClassMemberKind::Method(method) => {
                        member_name_str(&method.name).as_deref() == Some(mname.as_str())
                    }
                    _ => false,
                });
                let parent_override = parent_name
                    .and_then(|p| self.classes.get(p))
                    .is_some_and(|layout| layout.methods.contains_key(&mname));
                let already = defaults.iter().any(|m| match &m.kind {
                    ast::ClassMemberKind::Method(method) => {
                        member_name_str(&method.name).as_deref() == Some(mname.as_str())
                    }
                    _ => false,
                });
                if !explicit && !parent_override && !already {
                    defaults.push(candidate);
                }
            }
        }
        let mut combined = members.to_vec();
        combined.extend(defaults);
        self.interface_defaults
            .insert(key.to_owned(), combined.clone());
        combined
    }

    fn preregister_namespace(&mut self, ns: &ast::NamespaceDeclaration, prefix: Option<&str>) {
        let mut current_key = prefix.map(str::to_owned);
        for segment in &ns.name.segments {
            let next_key = match &current_key {
                Some(p) => format!("{p}${}", segment.name),
                None => segment.name.clone(),
            };
            if let Some(parent_key) = &current_key {
                self.namespaces
                    .entry(parent_key.clone())
                    .or_default()
                    .insert(segment.name.clone(), next_key.clone());
            }
            self.namespaces.entry(next_key.clone()).or_default();
            current_key = Some(next_key);
        }
        let Some(ns_key) = current_key else {
            return;
        };
        for stmt in &ns.body {
            let inner = match &stmt.kind {
                ast::StatementKind::Export(exp) => match &exp.kind {
                    ast::ExportKind::Declaration(d) | ast::ExportKind::DefaultDeclaration(d) => {
                        Some(&**d)
                    }
                    _ => None,
                },
                _ => Some(stmt),
            };
            let Some(inner) = inner else { continue };
            match &inner.kind {
                ast::StatementKind::Function(func) => {
                    let qual = format!("{ns_key}${}", func.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(func.name.name.clone(), qual);
                }
                ast::StatementKind::Variable(var) => {
                    for decl in &var.declarations {
                        if let ast::BindingPattern::Identifier(id) = &decl.pattern {
                            let qual = format!("{ns_key}${}", id.name);
                            self.globals.insert(qual.clone());
                            self.namespaces
                                .entry(ns_key.clone())
                                .or_default()
                                .insert(id.name.clone(), qual);
                        }
                    }
                }
                ast::StatementKind::Enum(decl) => {
                    let qual = format!("{ns_key}${}", decl.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_enum(decl, Some(&ns_key));
                }
                ast::StatementKind::Class(decl) => {
                    let qual = format!("{ns_key}${}", decl.name.name);
                    self.namespaces
                        .entry(ns_key.clone())
                        .or_default()
                        .insert(decl.name.name.clone(), qual);
                    self.register_class_decl(decl, Some(&ns_key));
                }
                ast::StatementKind::Namespace(nested) => {
                    self.preregister_namespace(nested, Some(&ns_key));
                }
                _ => {}
            }
        }
    }

    fn register_class_decl(&mut self, decl: &ast::ClassDeclaration, prefix: Option<&str>) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let parent_name = decl
            .extends
            .as_ref()
            .and_then(|heritage| self.resolve_heritage_class_name(heritage, prefix));
        let members = self.class_effective_members(
            &key,
            parent_name.as_deref(),
            &decl.members,
            &decl.implements,
            prefix,
        );
        let mut iface_ids = Vec::new();
        for ty in &decl.implements {
            if let Some(iface_key) = self.resolve_interface_key(ty, prefix) {
                let mut visited = BTreeSet::new();
                self.collect_interface_ids(&iface_key, &mut visited, &mut iface_ids);
            }
        }
        let type_params = decl
            .type_parameters
            .iter()
            .map(|p| p.name.name.clone())
            .collect();
        let hashable = decl
            .implements
            .iter()
            .any(|ty| self.type_node_mentions_hashable(ty, prefix));
        let iterable_element_kind = self.class_declared_iterable_element_kind(decl);
        self.register_class_layout(
            &key,
            parent_name,
            &members,
            iface_ids,
            type_params,
            hashable,
            iterable_element_kind,
        );
    }

    /// Infers the element kind a class's iterator protocol yields from its
    /// `keys()`/`next()` return type annotations or implemented interfaces.
    fn class_declared_iterable_element_kind(&self, decl: &ast::ClassDeclaration) -> MirValueKind {
        Self::class_iterable_element_kind(&decl.members, &decl.implements)
    }

    fn class_iterable_element_kind(
        members: &[ast::ClassMember],
        implements: &[ast::TypeNode],
    ) -> MirValueKind {
        for member in members {
            let ast::ClassMemberKind::Method(method) = &member.kind else {
                continue;
            };
            let Some(name) = member_name_str(&method.name) else {
                continue;
            };
            if !matches!(name.as_str(), "keys" | "next" | "iterator" | "values") {
                continue;
            }
            if let Some(ty) = &method.return_type {
                let kind = iterator_result_element_kind(ty);
                if kind != MirValueKind::Unknown {
                    return kind;
                }
            }
        }
        for ty in implements {
            let kind = iterator_result_element_kind(ty);
            if kind != MirValueKind::Unknown {
                return kind;
            }
        }
        MirValueKind::Unknown
    }

    fn resolve_heritage_class_name(
        &self,
        heritage: &ast::ClassHeritage,
        prefix: Option<&str>,
    ) -> Option<String> {
        match heritage {
            ast::ClassHeritage::Type(ty) => self.resolve_type_node_class_name(ty, prefix),
            ast::ClassHeritage::Expression(expr) => {
                if let ast::ExpressionKind::Identifier(id) = &expr.kind {
                    if let Some(alias) = self.local_class_ctor_alias(&id.name) {
                        return Some(alias);
                    }
                    if let Some(p) = prefix {
                        let cand = format!("{p}${}", id.name);
                        if self.classes.contains_key(&cand) {
                            return Some(cand);
                        }
                    }
                    if let Some(aliased) = self.import_aliases.get(&id.name) {
                        if self.classes.contains_key(aliased) {
                            return Some(aliased.clone());
                        }
                    }
                    if self.classes.contains_key(&id.name) {
                        return Some(id.name.clone());
                    }
                }
                self.resolve_qualified_name(expr)
                    .filter(|q| self.classes.contains_key(q))
            }
        }
    }

    fn resolve_type_node_class_name(
        &self,
        ty: &ast::TypeNode,
        prefix: Option<&str>,
    ) -> Option<String> {
        match &ty.kind {
            ast::TypeNodeKind::Named { name, .. } => {
                if let Some(p) = prefix {
                    let cand = format!("{p}${}", name.name);
                    if self.classes.contains_key(&cand) {
                        return Some(cand);
                    }
                }
                if let Some(aliased) = self.import_aliases.get(&name.name) {
                    if self.classes.contains_key(aliased) {
                        return Some(aliased.clone());
                    }
                }
                if self.classes.contains_key(&name.name) {
                    return Some(name.name.clone());
                }
                None
            }
            ast::TypeNodeKind::Qualified { name, .. } => {
                let key = self.resolve_entity_name(name);
                if self.classes.contains_key(&key) {
                    Some(key)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn interface_method_names(
        &self,
        interface_key: &str,
        visited: &mut BTreeSet<String>,
        out: &mut Vec<String>,
    ) {
        if !visited.insert(interface_key.to_owned()) {
            return;
        }
        let Some((extends, members)) = self.interfaces.get(interface_key) else {
            return;
        };
        for ext in extends {
            self.interface_method_names(ext, visited, out);
        }
        for member in members {
            if let ast::InterfaceMemberKind::Method(method) = &member.kind {
                if let Some(name) = member_name_str(&method.name) {
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
            }
        }
    }

    fn interface_method_slot(
        &self,
        interface_key: &str,
        method: &str,
    ) -> Option<(usize, MirValueKind, Option<String>)> {
        let iface_id = self.interface_id(interface_key)?;
        for layout in self.classes.values() {
            if !layout.implemented_interfaces.contains(&iface_id) {
                continue;
            }
            if let Some(&(slot, _, ret_kind, ref ret_cls)) = layout.methods.get(method) {
                return Some((slot, ret_kind, ret_cls.clone()));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn register_class_layout(
        &mut self,
        class_key: &str,
        parent_name: Option<String>,
        members: &[ast::ClassMember],
        iface_ids: Vec<i64>,
        type_params: Vec<String>,
        hashable: bool,
        iterable_element_kind: MirValueKind,
    ) {
        if self.classes.contains_key(class_key) {
            return;
        }
        let class_id = (self.class_order.len() + 1) as i64;
        let parent_hashable = parent_name
            .as_deref()
            .and_then(|p| self.classes.get(p))
            .is_some_and(|layout| layout.hashable);
        let hashable = hashable || parent_hashable;
        let (
            parent_id,
            mut fields,
            mut field_kinds,
            mut field_classes,
            mut methods,
            mut vtable_methods,
            mut getters,
            mut setters,
            mut implemented_interfaces,
        ) = if let Some(parent_layout) = parent_name
            .as_deref()
            .and_then(|p| self.classes.get(p).cloned())
        {
            (
                parent_layout.class_id,
                parent_layout.fields,
                parent_layout.field_kinds,
                parent_layout.field_classes,
                parent_layout.methods,
                parent_layout.vtable_methods,
                parent_layout.getters,
                parent_layout.setters,
                parent_layout.implemented_interfaces,
            )
        } else {
            (
                0,
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                Vec::new(),
            )
        };
        for id in iface_ids {
            if !implemented_interfaces.contains(&id) {
                implemented_interfaces.push(id);
            }
        }

        // Reserve vtable slots for interface methods in a deterministic order
        // (sorted interface ids, base interfaces first) before laying out the
        // class's own members, so interface-typed dispatch lands on the same
        // slot for every implementing class.
        let declared_instance_methods: BTreeSet<String> = members
            .iter()
            .filter_map(|member| match &member.kind {
                ast::ClassMemberKind::Method(method) if !method.modifiers.is_static => {
                    member_name_str(&method.name)
                }
                _ => None,
            })
            .collect();
        let mut sorted_ifaces = implemented_interfaces.clone();
        sorted_ifaces.sort_unstable();
        for iface_id in sorted_ifaces {
            let Some(iface_key) = self
                .interface_order
                .get((iface_id - 1).max(0) as usize)
                .cloned()
            else {
                continue;
            };
            let mut names = Vec::new();
            let mut visited = BTreeSet::new();
            self.interface_method_names(&iface_key, &mut visited, &mut names);
            for mname in names {
                if methods.contains_key(&mname) || !declared_instance_methods.contains(&mname) {
                    continue;
                }
                let slot = vtable_methods.len();
                let placeholder = format!("{class_key}${mname}");
                vtable_methods.push(placeholder.clone());
                methods.insert(mname, (slot, placeholder, MirValueKind::Unknown, None));
            }
        }

        let mut static_fields = BTreeMap::new();
        let mut static_methods = BTreeMap::new();
        let mut static_getters = BTreeMap::new();
        let mut static_setters = BTreeMap::new();

        for member in members {
            match &member.kind {
                ast::ClassMemberKind::Field(field) => {
                    let Some(fname) = member_name_str(&field.name) else {
                        continue;
                    };
                    if field.modifiers.is_static {
                        let global_name = format!("{class_key}$static${fname}");
                        self.globals.insert(global_name.clone());
                        if let Some(ty) = &field.type_node {
                            let kind = value_kind_from_type_node(ty);
                            if kind != MirValueKind::Unknown {
                                self.local_value_kinds.insert(global_name.clone(), kind);
                            }
                        }
                        static_fields.insert(fname, global_name);
                    } else if !fields.contains_key(&fname) {
                        let slot = fields.len();
                        fields.insert(fname.clone(), slot);
                        if let Some(ty) = &field.type_node {
                            let kind = value_kind_from_type_node(ty);
                            if kind != MirValueKind::Unknown {
                                field_kinds.insert(fname.clone(), kind);
                            }
                            if let Some(cls) = self.resolve_type_node_class_name(ty, None) {
                                field_classes.insert(fname, cls);
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Constructor(ctor) => {
                    for param in &ctor.parameters {
                        if !param.modifiers.is_empty() {
                            if let ast::BindingPattern::Identifier(id) = &param.pattern {
                                if !fields.contains_key(&id.name) {
                                    let slot = fields.len();
                                    fields.insert(id.name.clone(), slot);
                                    if let Some(ty) = &param.type_node {
                                        let kind = value_kind_from_type_node(ty);
                                        if kind != MirValueKind::Unknown {
                                            field_kinds.insert(id.name.clone(), kind);
                                        }
                                        if let Some(cls) =
                                            self.resolve_type_node_class_name(ty, None)
                                        {
                                            field_classes.insert(id.name.clone(), cls);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Method(method) => {
                    let Some(mname) = member_name_str(&method.name) else {
                        continue;
                    };
                    let ret_kind = method
                        .return_type
                        .as_ref()
                        .map(value_kind_from_type_node)
                        .unwrap_or(MirValueKind::Unknown);
                    let ret_class = method
                        .return_type
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    if method.modifiers.is_static {
                        let fn_name = format!("{class_key}$static${mname}");
                        if ret_kind != MirValueKind::Unknown {
                            self.function_return_kinds.insert(fn_name.clone(), ret_kind);
                        }
                        if let Some(cls) = ret_class {
                            self.function_return_classes.insert(fn_name.clone(), cls);
                        }
                        static_methods.insert(mname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}${mname}");
                        if let Some(&(existing_slot, _, _, _)) = methods.get(&mname) {
                            vtable_methods[existing_slot] = fn_name.clone();
                            methods.insert(mname, (existing_slot, fn_name, ret_kind, ret_class));
                        } else {
                            let slot = vtable_methods.len();
                            vtable_methods.push(fn_name.clone());
                            methods.insert(mname, (slot, fn_name, ret_kind, ret_class));
                        }
                    }
                }
                ast::ClassMemberKind::Getter(getter) => {
                    let Some(gname) = member_name_str(&getter.name) else {
                        continue;
                    };
                    let ret_kind = getter
                        .return_type
                        .as_ref()
                        .map(value_kind_from_type_node)
                        .unwrap_or(MirValueKind::Unknown);
                    let ret_class = getter
                        .return_type
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    if getter.modifiers.is_static {
                        let fn_name = format!("{class_key}$static$get${gname}");
                        if ret_kind != MirValueKind::Unknown {
                            self.function_return_kinds.insert(fn_name.clone(), ret_kind);
                        }
                        if let Some(cls) = ret_class {
                            self.function_return_classes.insert(fn_name.clone(), cls);
                        }
                        static_getters.insert(gname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}$get${gname}");
                        if let Some(&(existing_slot, _, _)) = getters.get(&gname) {
                            vtable_methods[existing_slot] = fn_name;
                            getters.insert(gname, (existing_slot, ret_kind, ret_class));
                        } else {
                            let slot = vtable_methods.len();
                            vtable_methods.push(fn_name);
                            getters.insert(gname, (slot, ret_kind, ret_class));
                        }
                    }
                }
                ast::ClassMemberKind::Setter(setter) => {
                    let Some(sname) = member_name_str(&setter.name) else {
                        continue;
                    };
                    if setter.modifiers.is_static {
                        let fn_name = format!("{class_key}$static$set${sname}");
                        static_setters.insert(sname, fn_name);
                    } else {
                        let fn_name = format!("{class_key}$set${sname}");
                        if let Some(&existing_slot) = setters.get(&sname) {
                            vtable_methods[existing_slot] = fn_name;
                        } else {
                            let slot = vtable_methods.len();
                            vtable_methods.push(fn_name);
                            setters.insert(sname, slot);
                        }
                    }
                }
                ast::ClassMemberKind::IndexSignature(_) | ast::ClassMemberKind::StaticBlock(_) => {}
            }
        }

        let ctor_fn = format!("{class_key}$ctor");
        self.class_order.push(class_key.to_owned());
        self.classes.insert(
            class_key.to_owned(),
            ClassLayout {
                class_id,
                name: class_key.to_owned(),
                parent_name,
                parent_id,
                fields,
                field_kinds,
                field_classes,
                methods,
                vtable_methods,
                getters,
                setters,
                static_fields,
                static_methods,
                static_getters,
                static_setters,
                ctor_fn,
                implemented_interfaces,
                type_params,
                hashable,
                iterable_element_kind,
            },
        );
    }

    fn lower_class(
        &mut self,
        class_key: &str,
        members: &[ast::ClassMember],
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        let Some(layout) = self.classes.get(class_key).cloned() else {
            return;
        };

        // 1. Collect instance field initializers in declaration order.
        let instance_field_inits: Vec<(usize, &ast::Expression, String)> = members
            .iter()
            .filter_map(|m| {
                let ast::ClassMemberKind::Field(f) = &m.kind else {
                    return None;
                };
                if f.modifiers.is_static {
                    return None;
                }
                let fname = member_name_str(&f.name)?;
                let slot = *layout.fields.get(&fname)?;
                let init = f.initializer.as_ref()?;
                Some((slot, init, fname))
            })
            .collect();

        // 2. Lower constructor (explicit or default).
        let explicit_ctor = members.iter().find_map(|m| match &m.kind {
            ast::ClassMemberKind::Constructor(c) => Some(c),
            _ => None,
        });

        let saved_class = self.current_class.replace(class_key.to_owned());
        let saved_static = self.in_static_context;
        self.in_static_context = false;

        let mut fn_decls = Vec::new();
        {
            let expr_start = self.expressions.len();
            let scope_depth = self.locals.len();
            let saved_fn_using = self.fn_using_depth;
            self.fn_using_depth = self.using_scopes.len();

            let mut param_names = vec!["$this".to_owned()];
            let mut param_optional = vec![false];
            let mut param_defaults: Vec<Option<MirExprId>> = vec![None];
            let mut has_rest = false;
            let mut param_props: Vec<(usize, String, String)> = Vec::new();
            let mut destructurings = Vec::new();

            self.declare_local("$this".to_owned(), LocalKind::Mutable);
            self.update_local_class_name("$this", Some(class_key.to_owned()));

            if let Some(ctor) = explicit_ctor {
                for (idx, param) in ctor.parameters.iter().enumerate() {
                    if param.is_rest && idx + 1 == ctor.parameters.len() {
                        has_rest = true;
                    }
                    let pname = match &param.pattern {
                        ast::BindingPattern::Identifier(id) => id.name.clone(),
                        ast::BindingPattern::Array(arr) => {
                            let synth = format!("$param_{}", self.destructure_counter);
                            self.destructure_counter += 1;
                            destructurings.push((synth.clone(), arr.clone()));
                            synth
                        }
                    };
                    let default = param
                        .default_value
                        .as_ref()
                        .map(|d| self.lower_expression(d));
                    param_optional.push(param.optional || default.is_some());
                    param_defaults.push(default);
                    param_names.push(pname.clone());
                    self.declare_local(pname.clone(), LocalKind::Mutable);
                    if let Some(ty) = &param.type_node {
                        let kind = value_kind_from_type_node(ty);
                        self.update_local_value_kind(&pname, kind);
                        let cls = self.resolve_type_node_class_name(ty, None);
                        self.update_local_class_name(&pname, cls);
                    }
                    if !param.modifiers.is_empty() {
                        if let Some(&slot) = layout.fields.get(&pname) {
                            param_props.push((slot, pname.clone(), pname));
                        }
                    }
                }
            }

            let mut ctor_body = Vec::new();
            for (pname, arr_pat) in &destructurings {
                let init = self.expression_id(MirExpression::Local {
                    name: pname.clone(),
                });
                self.lower_array_destructuring(arr_pat, init, true, &mut ctor_body);
            }

            let emit_field_and_prop_inits = |builder: &mut Self, target: &mut Vec<MirStatement>| {
                for &(slot, init_expr, ref fname) in &instance_field_inits {
                    let this_ref = builder.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    let val = builder.lower_expression(init_expr);
                    let val_kind = builder.infer_expr_value_kind(val);
                    if val_kind != MirValueKind::Unknown {
                        if let Some(cls) = builder.classes.get_mut(class_key) {
                            cls.field_kinds.entry(fname.clone()).or_insert(val_kind);
                        }
                    }
                    let store = builder.expression_id(MirExpression::HeapStore {
                        object: this_ref,
                        offset: 2 + slot,
                        value: val,
                    });
                    target.push(MirStatement::Expression { expression: store });
                }
                for &(slot, ref pname, ref fname) in &param_props {
                    let this_ref = builder.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    let val = builder.expression_id(MirExpression::Local {
                        name: pname.clone(),
                    });
                    let val_kind = builder.infer_expr_value_kind(val);
                    if val_kind != MirValueKind::Unknown {
                        if let Some(cls) = builder.classes.get_mut(class_key) {
                            cls.field_kinds.entry(fname.clone()).or_insert(val_kind);
                        }
                    }
                    let store = builder.expression_id(MirExpression::HeapStore {
                        object: this_ref,
                        offset: 2 + slot,
                        value: val,
                    });
                    target.push(MirStatement::Expression { expression: store });
                }
            };

            let saved_in_generator = self.in_generator;
            self.in_generator = false;
            if let Some(ctor) = explicit_ctor {
                let super_pos = ctor.body.statements.iter().position(is_super_call_stmt);
                if let Some(pos) = super_pos {
                    ctor_body.extend(self.lower_statements(&ctor.body.statements[..=pos]));
                    emit_field_and_prop_inits(self, &mut ctor_body);
                    ctor_body.extend(self.lower_statements(&ctor.body.statements[pos + 1..]));
                } else {
                    if let Some(parent_name) = &layout.parent_name {
                        if let Some(parent_layout) = self.classes.get(parent_name).cloned() {
                            let callee = self.expression_id(MirExpression::Local {
                                name: parent_layout.ctor_fn,
                            });
                            let this_ref = self.expression_id(MirExpression::Local {
                                name: "$this".to_owned(),
                            });
                            let call = self.expression_id(MirExpression::Call {
                                callee,
                                args: vec![this_ref],
                            });
                            ctor_body.push(MirStatement::Expression { expression: call });
                        }
                    }
                    emit_field_and_prop_inits(self, &mut ctor_body);
                    ctor_body.extend(self.lower_statements(&ctor.body.statements));
                }
            } else {
                if let Some(parent_name) = &layout.parent_name {
                    if let Some(parent_layout) = self.classes.get(parent_name).cloned() {
                        let callee = self.expression_id(MirExpression::Local {
                            name: parent_layout.ctor_fn,
                        });
                        let this_ref = self.expression_id(MirExpression::Local {
                            name: "$this".to_owned(),
                        });
                        let call = self.expression_id(MirExpression::Call {
                            callee,
                            args: vec![this_ref],
                        });
                        ctor_body.push(MirStatement::Expression { expression: call });
                    }
                }
                emit_field_and_prop_inits(self, &mut ctor_body);
            }
            self.in_generator = saved_in_generator;

            let param_set: BTreeSet<String> = self.locals[scope_depth..]
                .iter()
                .map(|s| s.name.clone())
                .collect();
            let boxed_locals = explicit_ctor
                .map(|c| crate::capture::captured_in_statements(&c.body.statements, &param_set))
                .unwrap_or_default();

            self.lower_function_body(
                &layout.ctor_fn,
                param_names,
                &param_optional,
                param_defaults,
                has_rest,
                false,
                Vec::new(),
                Vec::new(),
                boxed_locals,
                ctor_body,
                span,
                expr_start,
                &mut fn_decls,
            );
            self.fn_using_depth = saved_fn_using;
            self.locals.truncate(scope_depth);
        }

        // 3. Lower instance & static methods, getters, setters, static field initializers, and static blocks.
        for member in members {
            match &member.kind {
                ast::ClassMemberKind::Method(method) => {
                    if method.modifiers.is_abstract {
                        continue;
                    }
                    let Some(mname) = member_name_str(&method.name) else {
                        continue;
                    };
                    let is_static = method.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static${mname}")
                    } else {
                        format!("{class_key}${mname}")
                    };
                    self.in_static_context = is_static;
                    if method.is_generator {
                        self.lower_generator_class_method(
                            &fn_name,
                            class_key,
                            is_static,
                            method.is_async,
                            &method.parameters,
                            &method.body.statements,
                            &method.span,
                            &mut fn_decls,
                        );
                    } else {
                        self.lower_class_method_like(
                            &fn_name,
                            class_key,
                            is_static,
                            method.is_async,
                            &method.parameters,
                            method.return_type.as_ref(),
                            &method.body.statements,
                            &method.span,
                            &mut fn_decls,
                        );
                    }
                    if !is_static {
                        let inferred_ret = self
                            .function_return_kinds
                            .get(&fn_name)
                            .copied()
                            .unwrap_or(MirValueKind::Unknown);
                        let inferred_cls = self.function_return_classes.get(&fn_name).cloned();
                        if let Some(cls) = self.classes.get_mut(class_key) {
                            if let Some(entry) = cls.methods.get_mut(&mname) {
                                if entry.2 == MirValueKind::Unknown
                                    && inferred_ret != MirValueKind::Unknown
                                {
                                    entry.2 = inferred_ret;
                                }
                                if entry.3.is_none() && inferred_cls.is_some() {
                                    entry.3 = inferred_cls;
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Getter(getter) => {
                    let Some(body) = &getter.body else { continue };
                    let Some(gname) = member_name_str(&getter.name) else {
                        continue;
                    };
                    let is_static = getter.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static$get${gname}")
                    } else {
                        format!("{class_key}$get${gname}")
                    };
                    self.in_static_context = is_static;
                    self.lower_class_method_like(
                        &fn_name,
                        class_key,
                        is_static,
                        getter.is_async,
                        &getter.parameters,
                        getter.return_type.as_ref(),
                        &body.statements,
                        &getter.span,
                        &mut fn_decls,
                    );
                    if !is_static {
                        let inferred_ret = self
                            .function_return_kinds
                            .get(&fn_name)
                            .copied()
                            .unwrap_or(MirValueKind::Unknown);
                        if let Some(cls) = self.classes.get_mut(class_key) {
                            if let Some(entry) = cls.getters.get_mut(&gname) {
                                if entry.1 == MirValueKind::Unknown
                                    && inferred_ret != MirValueKind::Unknown
                                {
                                    entry.1 = inferred_ret;
                                }
                            }
                        }
                    }
                }
                ast::ClassMemberKind::Setter(setter) => {
                    let Some(body) = &setter.body else { continue };
                    let Some(sname) = member_name_str(&setter.name) else {
                        continue;
                    };
                    let is_static = setter.modifiers.is_static;
                    let fn_name = if is_static {
                        format!("{class_key}$static$set${sname}")
                    } else {
                        format!("{class_key}$set${sname}")
                    };
                    self.in_static_context = is_static;
                    self.lower_class_method_like(
                        &fn_name,
                        class_key,
                        is_static,
                        setter.is_async,
                        &setter.parameters,
                        None,
                        &body.statements,
                        &setter.span,
                        &mut fn_decls,
                    );
                }
                ast::ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    let Some(fname) = member_name_str(&field.name) else {
                        continue;
                    };
                    if let Some(init) = &field.initializer {
                        let global_name = format!("{class_key}$static${fname}");
                        self.in_static_context = true;
                        let val = self.lower_expression(init);
                        let kind = self.infer_expr_value_kind(val);
                        if kind != MirValueKind::Unknown {
                            self.local_value_kinds.insert(global_name.clone(), kind);
                        }
                        out.push(MirStatement::Let {
                            name: global_name,
                            initializer: Some(val),
                            mutable: true,
                        });
                    }
                }
                ast::ClassMemberKind::StaticBlock(block) => {
                    self.in_static_context = true;
                    let stmts = self.lower_statements(&block.body.statements);
                    out.extend(stmts);
                }
                _ => {}
            }
        }

        self.in_static_context = saved_static;
        self.current_class = saved_class;
        self.module.statements.extend(fn_decls);
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_class_method_like(
        &mut self,
        fn_name: &str,
        class_key: &str,
        is_static: bool,
        is_async: bool,
        parameters: &[ast::Parameter],
        return_type: Option<&ast::TypeNode>,
        body_stmts: &[ast::Statement],
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        let lowered = self.lower_parameters(parameters);
        if lowered.names.len() != parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();

        let mut names = Vec::with_capacity(lowered.names.len() + usize::from(!is_static));
        let mut optional = Vec::with_capacity(lowered.optional.len() + usize::from(!is_static));
        let mut defaults: Vec<Option<MirExprId>> =
            Vec::with_capacity(lowered.defaults.len() + usize::from(!is_static));
        if !is_static {
            names.push("$this".to_owned());
            optional.push(false);
            defaults.push(None);
            self.declare_local("$this".to_owned(), LocalKind::Mutable);
            self.update_local_class_name("$this", Some(class_key.to_owned()));
        }
        for (idx, pname) in lowered.names.iter().enumerate() {
            names.push(pname.clone());
            optional.push(lowered.optional[idx]);
            defaults.push(lowered.defaults[idx]);
            self.declare_local(pname.clone(), LocalKind::Mutable);
            if let Some(ty) = &parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if lowered.has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut body = Vec::new();
        for (pname, pattern) in &lowered.destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: pname.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut body);
        }
        let param_set: BTreeSet<String> = self.locals[scope_depth..]
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let boxed_locals = crate::capture::captured_in_statements(body_stmts, &param_set);
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(body_stmts));
        self.in_generator = saved_in_generator;

        let ret_kind = {
            let inferred = self.infer_statements_return_kind(&body);
            if inferred != MirValueKind::Unknown {
                inferred
            } else {
                let target_ty = if is_async {
                    return_type.and_then(promise_inner_type_node)
                } else {
                    return_type
                };
                target_ty
                    .map(value_kind_from_type_node)
                    .unwrap_or(MirValueKind::Unknown)
            }
        };
        if ret_kind != MirValueKind::Unknown {
            if is_async {
                self.async_return_kinds.insert(fn_name.to_owned(), ret_kind);
            } else {
                self.function_return_kinds
                    .insert(fn_name.to_owned(), ret_kind);
            }
        }
        let target_cls_ty = if is_async {
            return_type.and_then(promise_inner_type_node)
        } else {
            return_type
        };
        if let Some(cls) = target_cls_ty.and_then(|ty| self.resolve_type_node_class_name(ty, None))
        {
            if is_async {
                self.async_return_classes.insert(fn_name.to_owned(), cls);
            } else {
                self.function_return_classes.insert(fn_name.to_owned(), cls);
            }
        } else if let Some(cls) = self.infer_statements_return_class(&body) {
            if is_async {
                self.async_return_classes.insert(fn_name.to_owned(), cls);
            } else {
                self.function_return_classes.insert(fn_name.to_owned(), cls);
            }
        }
        self.lower_function_body(
            fn_name,
            names,
            &optional,
            defaults,
            lowered.has_rest,
            is_async,
            Vec::new(),
            Vec::new(),
            boxed_locals,
            body,
            span,
            expr_start,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    fn emit_using_disposals_from(&mut self, from_depth: usize, out: &mut Vec<MirStatement>) {
        let scopes: Vec<Vec<(String, Option<String>, bool)>> =
            self.using_scopes[from_depth..].to_vec();
        for scope in scopes.into_iter().rev() {
            self.emit_using_disposals_entries(&scope, out);
        }
    }

    fn emit_using_disposals_entries(
        &mut self,
        entries: &[(String, Option<String>, bool)],
        out: &mut Vec<MirStatement>,
    ) {
        for (name, class_name, is_await) in entries.iter().rev() {
            let obj = self.expression_id(MirExpression::Local { name: name.clone() });
            let slot_opt = class_name
                .as_deref()
                .and_then(|cls| self.classes.get(cls))
                .and_then(|layout| layout.methods.get("dispose"))
                .map(|&(slot, _, _, _)| slot)
                .or_else(|| {
                    let mut candidates: Vec<usize> = self
                        .classes
                        .values()
                        .filter_map(|c| c.methods.get("dispose").map(|&(s, _, _, _)| s))
                        .collect();
                    candidates.dedup();
                    (candidates.len() == 1).then_some(candidates[0])
                });
            if let Some(vslot) = slot_opt {
                let call = self.expression_id(MirExpression::VirtualCall {
                    object: obj,
                    vtable_slot: vslot,
                    args: Vec::new(),
                });
                let expr = if *is_await {
                    self.expression_id(MirExpression::Await { operand: call })
                } else {
                    call
                };
                out.push(MirStatement::Expression { expression: expr });
            }
        }
    }

    fn lower_using_statement(
        &mut self,
        using_stmt: &ast::UsingStatement,
        out: &mut Vec<MirStatement>,
    ) {
        for decl in &using_stmt.declarations {
            let init = self.lower_expression(&decl.initializer);
            let cls = self.expr_class_name(init).or_else(|| {
                decl.type_node
                    .as_ref()
                    .and_then(|ty| self.resolve_type_node_class_name(ty, None))
            });
            out.push(MirStatement::Let {
                name: decl.name.name.clone(),
                initializer: Some(init),
                mutable: false,
            });
            self.declare_local_from_expression(decl.name.name.clone(), init, LocalKind::Mutable);
            if cls.is_some() {
                self.update_local_class_name(&decl.name.name, cls.clone());
            }
            if let Some(scope) = self.using_scopes.last_mut() {
                scope.push((decl.name.name.clone(), cls, using_stmt.is_await));
            }
        }
    }

    fn register_enum(&mut self, decl: &ast::EnumDeclaration, prefix: Option<&str>) {
        let key = match prefix {
            Some(p) => format!("{p}${}", decl.name.name),
            None => decl.name.name.clone(),
        };
        let is_tagged = decl.members.iter().any(|m| m.fields.is_some());
        if is_tagged {
            let mut variants = BTreeMap::new();
            for (tag, member) in decl.members.iter().enumerate() {
                let arity = member.fields.as_ref().map_or(0, Vec::len);
                variants.insert(member.name.name.clone(), (tag as i64, arity));
            }
            self.tagged_enums.insert(key, variants);
        } else {
            let mut values = BTreeMap::new();
            let mut next_int: i64 = 0;
            for member in &decl.members {
                let lit = match &member.initializer {
                    Some(expr) => match eval_const_enum_expr(expr) {
                        Some(MirLiteral::Int(n)) => {
                            next_int = n.saturating_add(1);
                            MirLiteral::Int(n)
                        }
                        Some(other) => other,
                        None => {
                            let v = next_int;
                            next_int = next_int.saturating_add(1);
                            MirLiteral::Int(v)
                        }
                    },
                    None => {
                        let v = next_int;
                        next_int = next_int.saturating_add(1);
                        MirLiteral::Int(v)
                    }
                };
                values.insert(member.name.name.clone(), lit);
            }
            self.const_enums.insert(key, values);
        }
    }

    fn lower_namespace(&mut self, ns: &ast::NamespaceDeclaration, out: &mut Vec<MirStatement>) {
        let mut full_prefix = self.namespace_prefix.clone();
        for segment in &ns.name.segments {
            full_prefix = Some(match full_prefix {
                Some(p) => format!("{p}${}", segment.name),
                None => segment.name.clone(),
            });
        }
        let saved_prefix = self
            .namespace_prefix
            .replace(full_prefix.unwrap_or_default());
        let lowered = self.lower_statements(&ns.body);
        self.namespace_prefix = saved_prefix;
        out.extend(lowered);
    }

    fn qual_name(&self, name: &str) -> String {
        match &self.namespace_prefix {
            Some(p) => format!("{p}${name}"),
            None => name.to_owned(),
        }
    }

    fn register_overloads(&mut self, statements: &[ast::Statement]) {
        let mut grouped: BTreeMap<String, Vec<ast::FunctionDeclaration>> = BTreeMap::new();
        for statement in statements {
            let function = match &statement.kind {
                ast::StatementKind::Function(function) => Some(function),
                ast::StatementKind::Export(export) => match &export.kind {
                    ast::ExportKind::Declaration(inner)
                    | ast::ExportKind::DefaultDeclaration(inner) => match &inner.kind {
                        ast::StatementKind::Function(function) => Some(function),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            if let Some(function) = function {
                grouped
                    .entry(self.qual_name(&function.name.name))
                    .or_default()
                    .push(function.clone());
            }
        }
        for (name, functions) in grouped {
            if functions.len() < 2 {
                continue;
            }
            let mut candidates = Vec::new();
            for (slot, function) in functions.iter().enumerate() {
                let symbol = format!("{name}__tsp_overload_{slot}");
                self.overload_symbols
                    .insert((name.clone(), function.span), symbol);
                candidates.push((
                    function.span,
                    function
                        .parameters
                        .iter()
                        .map(|parameter| {
                            parameter
                                .type_node
                                .as_ref()
                                .map(mir_kind_from_type_node)
                                .unwrap_or(MirValueKind::Unknown)
                        })
                        .collect(),
                ));
            }
            self.overload_candidates.insert(name, candidates);
        }
    }

    fn function_symbol(&self, function: &ast::FunctionDeclaration) -> String {
        let name = self.qual_name(&function.name.name);
        self.overload_symbols
            .get(&(name.clone(), function.span))
            .cloned()
            .unwrap_or(name)
    }

    fn select_overload_symbol(&self, name: &str, args: &[MirExprId]) -> Option<String> {
        let resolved = self
            .resolve_scoped_name(name)
            .unwrap_or_else(|| self.qual_name(name));
        let candidates = self.overload_candidates.get(&resolved)?;
        let mut matches = candidates.iter().filter(|(_, parameters)| {
            parameters.len() == args.len()
                && parameters.iter().zip(args).all(|(expected, actual)| {
                    *expected == MirValueKind::Unknown
                        || *expected == self.infer_expr_value_kind(*actual)
                })
        });
        let (span, _) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        self.overload_symbols.get(&(resolved, *span)).cloned()
    }

    fn resolve_scoped_name(&self, name: &str) -> Option<String> {
        if self.locals.iter().any(|s| s.name == name) {
            return None;
        }
        if let Some(mut prefix) = self.namespace_prefix.as_deref() {
            loop {
                if let Some(sym) = self.namespaces.get(prefix).and_then(|m| m.get(name)) {
                    return Some(sym.clone());
                }
                let cand = format!("{prefix}${name}");
                if self.globals.contains(&cand)
                    || self.function_param_counts.contains_key(&cand)
                    || self.namespaces.contains_key(&cand)
                    || self.const_enums.contains_key(&cand)
                    || self.tagged_enums.contains_key(&cand)
                    || self.classes.contains_key(&cand)
                {
                    return Some(cand);
                }
                match prefix.rsplit_once('$') {
                    Some((parent, _)) if !parent.is_empty() => prefix = parent,
                    _ => break,
                }
            }
        }
        if let Some(aliased) = self.import_aliases.get(name) {
            return Some(aliased.clone());
        }
        None
    }

    fn resolve_qualified_name(&self, expr: &ast::Expression) -> Option<String> {
        match &expr.kind {
            ast::ExpressionKind::This if self.in_static_context => self.current_class.clone(),
            ast::ExpressionKind::Identifier(id) => {
                if let Some(alias) = self.local_class_ctor_alias(&id.name) {
                    return Some(alias);
                }
                if let Some(resolved) = self.resolve_scoped_name(&id.name) {
                    if self.namespaces.contains_key(&resolved)
                        || self.const_enums.contains_key(&resolved)
                        || self.tagged_enums.contains_key(&resolved)
                        || self.classes.contains_key(&resolved)
                        || self.globals.contains(&resolved)
                    {
                        return Some(resolved);
                    }
                }
                if self.namespaces.contains_key(&id.name)
                    || self.const_enums.contains_key(&id.name)
                    || self.tagged_enums.contains_key(&id.name)
                    || self.classes.contains_key(&id.name)
                {
                    return Some(id.name.clone());
                }
                None
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                let parent = self.resolve_qualified_name(object)?;
                if let Some(cls) = self.classes.get(&parent) {
                    if let Some(global_sym) = cls.static_fields.get(&property.name) {
                        return Some(global_sym.clone());
                    }
                }
                self.namespaces
                    .get(&parent)
                    .and_then(|members| members.get(&property.name))
                    .cloned()
            }
            _ => None,
        }
    }

    fn resolve_entity_name(&self, entity: &ast::EntityName) -> String {
        let mut segments = entity.segments.iter();
        let Some(first) = segments.next() else {
            return String::new();
        };
        let mut current = if let Some(resolved) = self.resolve_scoped_name(&first.name) {
            if self.namespaces.contains_key(&resolved)
                || self.const_enums.contains_key(&resolved)
                || self.tagged_enums.contains_key(&resolved)
                || self.classes.contains_key(&resolved)
            {
                resolved
            } else {
                first.name.clone()
            }
        } else {
            first.name.clone()
        };
        for seg in segments {
            if let Some(next) = self
                .namespaces
                .get(&current)
                .and_then(|members| members.get(&seg.name))
            {
                current = next.clone();
            } else {
                current = format!("{current}${}", seg.name);
            }
        }
        current
    }

    fn lower_statements(&mut self, statements: &[ast::Statement]) -> Vec<MirStatement> {
        self.using_scopes.push(Vec::new());
        let mut out = self.lower_statement_sequence(statements);
        let depth = self.using_scopes.len() - 1;
        if !self.in_generator {
            self.emit_using_disposals_from(depth, &mut out);
        }
        self.using_scopes.pop();
        out
    }

    /// Lowers a statement sequence within the current block scope. Inside a
    /// generator body, a `using` declaration wraps the remainder of the block
    /// in a `try/finally` so that disposal also runs when the generator is
    /// suspended and externally disposed.
    fn lower_statement_sequence(&mut self, statements: &[ast::Statement]) -> Vec<MirStatement> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < statements.len() {
            let statement = &statements[index];
            index += 1;
            if is_compile_time_statement(statement) {
                continue;
            }
            if self.in_generator {
                if let ast::StatementKind::Using(using_stmt) = &statement.kind {
                    let scope_index = self.using_scopes.len() - 1;
                    let before = self.using_scopes[scope_index].len();
                    let mut nested = Vec::new();
                    self.lower_using_statement(using_stmt, &mut nested);
                    let entries: Vec<(String, Option<String>, bool)> =
                        self.using_scopes[scope_index][before..].to_vec();
                    let rest = self.lower_statement_sequence(&statements[index..]);
                    let mut finally_body = Vec::new();
                    self.emit_using_disposals_entries(&entries, &mut finally_body);
                    out.extend(nested);
                    out.push(MirStatement::Try {
                        body: rest,
                        catches: Vec::new(),
                        finally_body: Some(finally_body),
                    });
                    break;
                }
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
                    if self.in_generator
                        && variable.declarations.len() == 1
                        && matches!(
                            variable.declarations[0].pattern,
                            ast::BindingPattern::Identifier(_)
                        )
                        && matches!(
                            variable.declarations[0]
                                .initializer
                                .as_ref()
                                .map(|e| &e.kind),
                            Some(ast::ExpressionKind::Yield(_))
                        )
                    {
                        let declarator = &variable.declarations[0];
                        let ast::BindingPattern::Identifier(identifier) = &declarator.pattern
                        else {
                            unreachable!()
                        };
                        let Some(ast::ExpressionKind::Yield(yield_expr)) =
                            declarator.initializer.as_ref().map(|e| &e.kind)
                        else {
                            unreachable!()
                        };
                        nested.extend(self.lower_generator_yield(yield_expr));
                        let name = self.qual_name(&identifier.name);
                        let mutable = matches!(variable.kind, ast::VariableKind::Let);
                        let undef =
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                        nested.push(MirStatement::Let {
                            name: name.clone(),
                            initializer: Some(undef),
                            mutable,
                        });
                        self.declare_local(name, LocalKind::Mutable);
                    } else {
                        self.lower_variable_statement(variable, &statement.span, &mut nested)
                    }
                }
                ast::StatementKind::Using(using_stmt) => {
                    self.lower_using_statement(using_stmt, &mut nested);
                }
                ast::StatementKind::Function(function) => {
                    self.lower_function(function, &mut nested)
                }
                ast::StatementKind::Class(decl) => {
                    let key = self.qual_name(&decl.name.name);
                    let members = self
                        .interface_defaults
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| decl.members.clone());
                    self.lower_class(&key, &members, &decl.span, &mut nested);
                }
                ast::StatementKind::Enum(_) | ast::StatementKind::Interface(_) => {}
                ast::StatementKind::Namespace(ns) => {
                    self.lower_namespace(ns, &mut nested);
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
                    self.loop_using_depths.push(self.using_scopes.len());
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    self.loop_using_depths.pop();
                    nested.push(MirStatement::While { condition, body });
                }
                ast::StatementKind::DoWhile(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    self.loop_using_depths.push(self.using_scopes.len());
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    self.loop_using_depths.pop();
                    nested.push(MirStatement::DoWhile { condition, body });
                }
                ast::StatementKind::For(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::ForOf(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for_of(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::ForIn(statement) => {
                    self.loop_using_depths.push(self.using_scopes.len());
                    nested.extend(self.lower_for_in(statement));
                    self.loop_using_depths.pop();
                }
                ast::StatementKind::Break(_) => {
                    if !self.in_generator {
                        if let Some(&depth) = self.loop_using_depths.last() {
                            self.emit_using_disposals_from(depth, &mut nested);
                        }
                    }
                    nested.push(MirStatement::Break);
                }
                ast::StatementKind::Continue(_) => {
                    if !self.in_generator {
                        if let Some(&depth) = self.loop_using_depths.last() {
                            self.emit_using_disposals_from(depth, &mut nested);
                        }
                    }
                    nested.push(MirStatement::Continue);
                }
                ast::StatementKind::Expression(statement) => {
                    if self.options.omit_expression_statements {
                        continue;
                    }
                    if self.in_generator && self.match_block_depth == 0 {
                        if let ast::ExpressionKind::Yield(yield_expr) = &statement.expression.kind {
                            let stmts = self.lower_generator_yield(yield_expr);
                            nested.extend(stmts);
                            out.extend(nested);
                            continue;
                        }
                    }
                    if self.match_block_depth > 0 {
                        if let ast::ExpressionKind::Yield(yield_expr) = &statement.expression.kind {
                            if !yield_expr.delegate {
                                let value = match &yield_expr.argument {
                                    Some(arg) => self.lower_expression(arg),
                                    None => self.expression_id(MirExpression::Literal(
                                        MirLiteral::Undefined,
                                    )),
                                };
                                nested.push(MirStatement::MatchYield { value });
                                out.extend(nested);
                                continue;
                            }
                        }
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
                    let has_usings = !self.in_generator
                        && self.using_scopes[self.fn_using_depth..]
                            .iter()
                            .any(|s| !s.is_empty());
                    if has_usings {
                        let value = statement
                            .argument
                            .as_ref()
                            .map(|argument| self.lower_expression(argument));
                        let ret_val = value.map(|expr| {
                            let tmp = format!("$ret_{}", self.destructure_counter);
                            self.destructure_counter += 1;
                            self.declare_local_from_expression(
                                tmp.clone(),
                                expr,
                                LocalKind::Mutable,
                            );
                            nested.push(MirStatement::Let {
                                name: tmp.clone(),
                                initializer: Some(expr),
                                mutable: false,
                            });
                            self.expression_id(MirExpression::Local { name: tmp })
                        });
                        self.emit_using_disposals_from(self.fn_using_depth, &mut nested);
                        nested.push(MirStatement::Return { value: ret_val });
                    } else {
                        let value = statement
                            .argument
                            .as_ref()
                            .map(|argument| self.lower_expression(argument));
                        nested.push(MirStatement::Return { value });
                    }
                }
                ast::StatementKind::Try(try_stmt) => {
                    self.lower_try_statement(try_stmt, &mut nested);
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
            ast::ExportKind::Declaration(inner) | ast::ExportKind::DefaultDeclaration(inner) => {
                out.extend(self.lower_statements(std::slice::from_ref(inner)));
            }
            ast::ExportKind::DefaultExpression(expr) => {
                let value = self.lower_expression(expr);
                if let Some(prefix) = &self.namespace_prefix {
                    let default_global = format!("{prefix}$default");
                    if self.globals.contains(&default_global) {
                        let kind = self.infer_expr_value_kind(value);
                        if kind != MirValueKind::Unknown {
                            self.local_value_kinds.insert(default_global.clone(), kind);
                        }
                        if let Some(cls) = self.expr_class_name(value) {
                            self.global_class_names.insert(default_global.clone(), cls);
                        }
                        out.push(MirStatement::Let {
                            name: default_global,
                            initializer: Some(value),
                            mutable: false,
                        });
                        return;
                    }
                }
                out.push(MirStatement::Expression { expression: value });
            }
            ast::ExportKind::Named {
                is_type_only: true, ..
            }
            | ast::ExportKind::All {
                is_type_only: true, ..
            } => {}
            ast::ExportKind::Named {
                is_type_only: false,
                source: None,
                ..
            } => {}
            // Re-exports of compile-time-only modules are erased, and
            // re-exports from relative modules are resolved by the module
            // graph.
            ast::ExportKind::Named {
                is_type_only: false,
                source: Some(src),
                ..
            }
            | ast::ExportKind::All {
                is_type_only: false,
                source: src,
                ..
            } if is_compile_time_only_std_module(&src.value)
                || crate::modules::is_relative_specifier(&src.value) => {}
            ast::ExportKind::Named {
                is_type_only: false,
                source: Some(src),
                ..
            }
            | ast::ExportKind::All {
                is_type_only: false,
                source: src,
                ..
            } if self.current_module_imports.contains_key(&src.value) => {}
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
        if import.is_type_only {
            return;
        }
        // Ignore pure type-only specifier lists (`import { type Foo } from ...`).
        if import.default_import.is_none()
            && import.namespace_import.is_none()
            && !import.named_imports.is_empty()
            && import.named_imports.iter().all(|s| s.is_type_only)
        {
            return;
        }
        // `std/ast` and `std/types` are compile-time-only standard
        // library modules (spec 1.13.4 / 1.13.5): they expose the compiler
        // AST surface and pure type contracts, so importing them never
        // produces a runtime binding. The import is erased instead of being
        // reported as unsupported.
        if is_compile_time_only_std_module(&import.source.value) {
            return;
        }
        // Relative module imports are resolved during multi-module graph lowering.
        if self
            .current_module_imports
            .contains_key(&import.source.value)
        {
            return;
        }
        // A relative import that only binds compile-time declarations (macros,
        // annotations, interfaces or types) is erased: importing a macro must
        // not require the target module at runtime.
        if self
            .current_compile_time_imports
            .contains(&import.source.value)
        {
            return;
        }
        if let Some(ns) = &import.namespace_import {
            let module = import.source.value.clone();
            if module.starts_with("std") {
                self.stdlib_namespaces.insert(ns.name.clone(), module);
                return;
            }
            self.diagnose(span, "仅支持具名导入");
            return;
        }
        if import.source.value == "std/async" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                let local = specifier.local.as_ref().unwrap_or(imported);
                match imported.name.as_str() {
                    "Promise" => {
                        self.promise_aliases.insert(local.name.clone());
                    }
                    "AbortController" => {
                        self.abort_controller_aliases.insert(local.name.clone());
                    }
                    "AbortSignal" => {
                        self.abort_signal_aliases.insert(local.name.clone());
                    }
                    "setTimeout" => {
                        self.timeout_aliases.insert(local.name.clone());
                    }
                    "clearTimeout" => {
                        self.clear_timeout_aliases.insert(local.name.clone());
                    }
                    _ => {}
                }
            }
            return;
        }
        if import.source.value == "std/operator" {
            for specifier in &import.named_imports {
                if specifier.is_type_only {
                    continue;
                }
                let Some(imported) = specifier.imported.as_identifier() else {
                    continue;
                };
                if imported.name == "Ordering" {
                    let local = specifier.local.as_ref().unwrap_or(imported);
                    let mut values = BTreeMap::new();
                    values.insert("Less".to_owned(), MirLiteral::Int(0));
                    values.insert("Equal".to_owned(), MirLiteral::Int(1));
                    values.insert("Greater".to_owned(), MirLiteral::Int(2));
                    values.insert("Unordered".to_owned(), MirLiteral::Int(3));
                    self.const_enums.insert(local.name.clone(), values);
                }
            }
            return;
        }
        let module = import.source.value.clone();
        if !matches!(
            module.as_str(),
            "std"
                | "std/prelude"
                | "std/memory"
                | "std/collections"
                | "std/utils"
                | "std/binary"
                | "std/process"
        ) {
            self.diagnose(
                span,
                format!("仅支持从标准库模块导入（当前接收 `{}`）", module),
            );
            return;
        }
        if import.named_imports.is_empty() {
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
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.stdlib_aliases
                .insert(local.name.clone(), imported.name.clone());
            if imported.name == "Console" {
                self.declare_local(local.name.clone(), LocalKind::Mutable);
                out.push(MirStatement::Import {
                    module: "std/process".to_owned(),
                    alias: Some(local.name.clone()),
                });
            }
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
            let annotated_kind = declarator
                .type_node
                .as_ref()
                .map(value_kind_from_type_node)
                .filter(|kind| *kind != MirValueKind::Unknown);
            if let (Some(initializer), Some(target_kind)) = (lowered_initializer, annotated_kind) {
                self.adapt_numeric_literal(initializer, target_kind);
            }
            match &declarator.pattern {
                ast::BindingPattern::Identifier(identifier) => {
                    let bound_name = self.qual_name(&identifier.name);
                    let annotated_class = declarator
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.resolve_type_node_class_name(ty, None));
                    let annotated_interface = declarator
                        .type_node
                        .as_ref()
                        .and_then(|ty| self.resolve_interface_key(ty, None));
                    let ctor_alias = initializer.and_then(|init| match &init.kind {
                        ast::ExpressionKind::Class(cls_expr) => {
                            let cls_key = cls_expr
                                .name
                                .as_ref()
                                .map(|id| id.name.clone())
                                .unwrap_or_else(|| format!("$class_{}", self.class_order.len()));
                            Some(cls_key)
                        }
                        _ => None,
                    });
                    if let Some(initializer) = lowered_initializer {
                        out.push(MirStatement::Let {
                            name: bound_name.clone(),
                            initializer: Some(initializer),
                            mutable,
                        });
                        if let MirExpression::MakeClosure { function, captures } =
                            self.expression(initializer)
                        {
                            if captures.is_empty() {
                                self.function_aliases
                                    .insert(bound_name.clone(), function.clone());
                            }
                        }
                        if let Some(sk) = self.stdlib_expr_kinds.get(&initializer.0).copied() {
                            self.stdlib_var_kinds.insert(bound_name.clone(), sk);
                        }
                        self.declare_local_from_expression(
                            bound_name.clone(),
                            initializer,
                            LocalKind::Mutable,
                        );
                        if let Some(kind) = annotated_kind {
                            self.update_local_value_kind(&bound_name, kind);
                        }
                        if let Some(cls) = annotated_class {
                            self.update_local_class_name(&bound_name, Some(cls));
                        }
                        if let Some(iface) = annotated_interface {
                            self.update_local_interface_name(&bound_name, Some(iface));
                        }
                        if let Some(alias) = ctor_alias {
                            self.update_local_class_ctor_alias(&bound_name, Some(alias));
                        }
                    } else {
                        out.push(MirStatement::Let {
                            name: bound_name.clone(),
                            initializer: None,
                            mutable,
                        });
                        self.declare_local(bound_name.clone(), LocalKind::Mutable);
                        if let Some(cls) = annotated_class {
                            self.update_local_class_name(&bound_name, Some(cls));
                        }
                        if let Some(iface) = annotated_interface {
                            self.update_local_interface_name(&bound_name, Some(iface));
                        }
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

    fn adapt_numeric_literal(&mut self, id: MirExprId, target_kind: MirValueKind) {
        if target_kind != MirValueKind::Float {
            return;
        }
        let MirExpression::Literal(MirLiteral::Int(value)) = self.expression(id).clone() else {
            return;
        };
        self.expressions[id.0] = MirExpression::Literal(MirLiteral::Float(value as f64));
        self.expression_value_kinds[id.0] = MirValueKind::Float;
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
                    let index = self.expression_id(MirExpression::Literal(MirLiteral::Int(index)));
                    let len_object = self.expression_id(MirExpression::Local {
                        name: source.clone(),
                    });
                    let len = self.expression_id(MirExpression::Member {
                        object: len_object,
                        property: "length".to_owned(),
                    });
                    let in_bounds = self.expression_id(MirExpression::Binary {
                        op: "<".to_owned(),
                        left: index,
                        right: len,
                    });
                    let in_range_read = self.expression_id(MirExpression::Index { object, index });
                    let missing = self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                    let read = self.expression_id(MirExpression::Conditional {
                        condition: in_bounds,
                        when_true: in_range_read,
                        when_false: missing,
                    });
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
                    let start =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(next_index)));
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
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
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
                let qual = self.qual_name(&identifier.name);
                let bound_name = if self.globals.contains(&qual) {
                    qual
                } else {
                    identifier.name.clone()
                };
                out.push(MirStatement::Let {
                    name: bound_name.clone(),
                    initializer: Some(value),
                    mutable,
                });
                self.declare_local_from_expression(bound_name, value, LocalKind::Mutable);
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
        let class_name = self.expr_class_name(initializer);
        self.local_value_kinds.insert(name.clone(), value_kind);
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
            array_element_kinds: element_kinds,
            class_name,
            class_ctor_alias: None,
            interface_name: None,
        });
    }

    fn lower_try_statement(&mut self, try_stmt: &ast::TryStatement, out: &mut Vec<MirStatement>) {
        let body = self.lower_statements(&try_stmt.body.statements);
        let mut catches = Vec::with_capacity(try_stmt.catch_clauses.len());
        for clause in &try_stmt.catch_clauses {
            let scope_depth = self.locals.len();
            let mut binding = None;
            let mut test_class_ids = Vec::new();
            let mut guard = None;
            if let Some(param) = &clause.parameter {
                let name = param.name.name.clone();
                let mut class_names = Vec::new();
                if let Some(pat) = &param.pattern {
                    self.collect_catch_classes_from_pattern(pat, &mut class_names);
                } else if let Some(ty) = &param.type_node {
                    self.collect_catch_classes_from_type(ty, &mut class_names);
                }
                for cname in &class_names {
                    if let Some(layout) = self.classes.get(cname) {
                        if !test_class_ids.contains(&layout.class_id) {
                            test_class_ids.push(layout.class_id);
                        }
                    }
                }
                let binding_class = if class_names.len() == 1 {
                    Some(class_names[0].clone())
                } else if class_names.len() > 1 {
                    self.common_ancestor_class(&class_names)
                } else {
                    Some("Error".to_owned())
                };
                self.declare_local(name.clone(), LocalKind::Mutable);
                self.update_local_class_name(&name, binding_class);
                binding = Some(name);
                if let Some(g) = &param.guard {
                    guard = Some(self.lower_expression(g));
                }
            }
            let catch_body = self.lower_statements(&clause.body.statements);
            self.locals.truncate(scope_depth);
            catches.push(MirCatchClause {
                binding,
                test_class_ids,
                guard,
                body: catch_body,
            });
        }
        let finally_body = try_stmt
            .finally_body
            .as_ref()
            .map(|b| self.lower_statements(&b.statements));
        out.push(MirStatement::Try {
            body,
            catches,
            finally_body,
        });
    }

    fn collect_catch_classes_from_type(&self, ty: &ast::TypeNode, out: &mut Vec<String>) {
        match &ty.kind {
            ast::TypeNodeKind::Union(members) => {
                for t in members {
                    self.collect_catch_classes_from_type(t, out);
                }
            }
            ast::TypeNodeKind::Parenthesized(inner) => {
                self.collect_catch_classes_from_type(inner, out);
            }
            _ => {
                if let Some(cls) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    if !out.contains(&cls) {
                        out.push(cls);
                    }
                }
            }
        }
    }

    fn collect_catch_classes_from_pattern(&self, pat: &ast::Pattern, out: &mut Vec<String>) {
        match &pat.kind {
            ast::PatternKind::Type { type_node, .. } => {
                self.collect_catch_classes_from_type(type_node, out);
            }
            ast::PatternKind::Or(pats) => {
                for p in pats {
                    self.collect_catch_classes_from_pattern(p, out);
                }
            }
            _ => {}
        }
    }

    fn common_ancestor_class(&self, names: &[String]) -> Option<String> {
        let first = names.first()?;
        let mut chain = Vec::new();
        let mut cur = Some(first.as_str());
        while let Some(c) = cur {
            chain.push(c.to_owned());
            cur = self
                .classes
                .get(c)
                .and_then(|layout| layout.parent_name.as_deref());
        }
        chain.into_iter().find(|candidate| {
            names.iter().all(|name| {
                let mut cur = Some(name.as_str());
                while let Some(c) = cur {
                    if c == candidate {
                        return true;
                    }
                    cur = self
                        .classes
                        .get(c)
                        .and_then(|layout| layout.parent_name.as_deref());
                }
                false
            })
        })
    }

    fn lower_new_object_for_class(
        &mut self,
        class_key: &str,
        arguments: &[ast::CallArgument],
        trailing_closure: Option<&ast::ArrowFunctionExpression>,
        type_arguments: &[ast::TypeNode],
    ) -> MirExprId {
        let layout = self.classes[class_key].clone();
        let mut call_args =
            Vec::with_capacity(arguments.len() + usize::from(trailing_closure.is_some()));
        for arg in arguments {
            match arg {
                ast::CallArgument::Expression(e) => {
                    call_args.push(MirCallArg::Value(self.lower_expression(e)));
                }
                ast::CallArgument::Spread(s) => {
                    call_args.push(MirCallArg::Spread(self.lower_expression(&s.argument)));
                }
            }
        }
        if let Some(closure) = trailing_closure {
            let mut nested = Vec::new();
            let clos_expr = self.lower_arrow_function_inner(closure, true, &mut nested);
            self.module.statements.extend(nested);
            call_args.push(MirCallArg::Value(clos_expr));
        }
        let mut type_descs = Vec::new();
        if !layout.type_params.is_empty() {
            for ty in type_arguments {
                if let Some(expr) = self.type_desc_expr_for_node(ty) {
                    type_descs.push(expr);
                }
            }
            if type_descs.is_empty() && type_arguments.is_empty() {
                if let Some(MirCallArg::Value(first)) = call_args.first() {
                    for _ in 0..layout.type_params.len() {
                        let expr = self.infer_type_desc_expr(*first);
                        type_descs.push(expr);
                    }
                }
            }
        }
        self.expression_id_with_meta(
            MirExpression::NewObject {
                class_id: layout.class_id,
                class_name: layout.name.clone(),
                field_count: layout.fields.len(),
                ctor_fn: layout.ctor_fn,
                args: call_args,
                type_descs,
            },
            MirValueKind::Unknown,
            Some(layout.name),
        )
    }

    fn lower_generator_function(
        &mut self,
        function: &ast::FunctionDeclaration,
        out: &mut Vec<MirStatement>,
    ) {
        let fn_name = self.function_symbol(function);
        let lowered = self.lower_parameters(&function.parameters);
        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = lowered;
        if names.len() != function.parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();
        self.declare_locals(names.clone());
        for (idx, pname) in names.iter().enumerate() {
            if let Some(ty) = &function.parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut body = Vec::new();
        for (pname, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: pname.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut body);
        }
        let saved_in_generator = self.in_generator;
        self.in_generator = true;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        self.lower_generator_body(
            &fn_name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            body,
            &function.body.span,
            expr_start,
            scope_depth,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_generator_class_method(
        &mut self,
        fn_name: &str,
        class_key: &str,
        is_static: bool,
        is_async: bool,
        parameters: &[ast::Parameter],
        body_stmts: &[ast::Statement],
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
        let lowered = self.lower_parameters(parameters);
        if lowered.names.len() != parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();
        let mut names = Vec::with_capacity(lowered.names.len() + usize::from(!is_static));
        let mut optional = Vec::with_capacity(lowered.optional.len() + usize::from(!is_static));
        let mut defaults: Vec<Option<MirExprId>> =
            Vec::with_capacity(lowered.defaults.len() + usize::from(!is_static));
        if !is_static {
            names.push("$this".to_owned());
            optional.push(false);
            defaults.push(None);
            self.declare_local("$this".to_owned(), LocalKind::Mutable);
            self.update_local_class_name("$this", Some(class_key.to_owned()));
        }
        for (idx, pname) in lowered.names.iter().enumerate() {
            names.push(pname.clone());
            optional.push(lowered.optional[idx]);
            defaults.push(lowered.defaults[idx]);
            self.declare_local(pname.clone(), LocalKind::Mutable);
            if let Some(ty) = &parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if lowered.has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut body = Vec::new();
        for (pname, pattern) in &lowered.destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: pname.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut body);
        }
        let saved_in_generator = self.in_generator;
        self.in_generator = true;
        body.extend(self.lower_statements(body_stmts));
        self.in_generator = saved_in_generator;
        self.lower_generator_body(
            fn_name,
            names,
            &optional,
            defaults,
            lowered.has_rest,
            is_async,
            body,
            span,
            expr_start,
            scope_depth,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.locals.truncate(scope_depth);
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_generator_body(
        &mut self,
        name: &str,
        parameters: Vec<String>,
        optional: &[bool],
        defaults: Vec<Option<MirExprId>>,
        has_rest: bool,
        is_async: bool,
        body: Vec<MirStatement>,
        span: &Span,
        _expr_start: usize,
        scope_depth: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let mut body_with_defaults = Vec::new();
        for (index, default) in defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            let Some(param) = parameters.get(index) else {
                continue;
            };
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

        let mut field_names: Vec<String> = vec!["$gen_state".to_owned(), "$gen_ret".to_owned()];
        for param in &parameters {
            if !field_names.contains(param) {
                field_names.push(param.clone());
            }
        }
        for slot in self.locals[scope_depth..].iter() {
            if self.globals.contains(&slot.name) {
                continue;
            }
            if !field_names.contains(&slot.name) {
                field_names.push(slot.name.clone());
            }
        }
        let mut fields: BTreeMap<String, usize> = BTreeMap::new();
        let mut gen_fields: BTreeMap<String, usize> = BTreeMap::new();
        for (slot, fname) in field_names.iter().enumerate() {
            fields.insert(fname.clone(), slot);
            gen_fields.insert(fname.clone(), 2 + slot);
        }

        let gen_class = format!("$Generator${name}");
        let ctor_fn = format!("{gen_class}$ctor");
        let next_fn = format!("{gen_class}$next");
        let iter_fn = format!("{gen_class}$iterator");

        let mut cfg = GenCfg {
            blocks: Vec::new(),
            resume_finally: BTreeMap::new(),
        };
        let entry = cfg.new_block();
        let exit = flatten_gen_block(&body_with_defaults, &mut cfg, entry, None, None, &[], 0);
        if let Some(active) = exit {
            cfg.blocks[active as usize].push(MirStatement::GenReturn { value: None });
        }

        let state_ref = self.expression_id(MirExpression::Local {
            name: "$gen_state".to_owned(),
        });
        let neg_one = self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)));
        let neg_two = self.expression_id(MirExpression::Literal(MirLiteral::Int(-2)));
        let done_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_one,
        });
        let running_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_two,
        });
        let trap_call = self.stdlib_make_call(
            "Generator_trap_reentrant".to_owned(),
            Vec::new(),
            MirValueKind::Unknown,
            None,
        );
        let ret_ref = self.expression_id(MirExpression::Local {
            name: "$gen_ret".to_owned(),
        });
        let mut next_body = vec![
            MirStatement::If {
                condition: done_cond,
                then_branch: vec![MirStatement::GenReturn {
                    value: Some(ret_ref),
                }],
                else_branch: None,
            },
            MirStatement::If {
                condition: running_cond,
                then_branch: vec![MirStatement::Expression {
                    expression: trap_call,
                }],
                else_branch: None,
            },
            MirStatement::Let {
                name: "$gen_dispatch".to_owned(),
                initializer: Some(state_ref),
                mutable: false,
            },
            MirStatement::Assign {
                target: MirTarget::Local {
                    name: "$gen_state".to_owned(),
                },
                value: neg_two,
            },
        ];
        let block_count = cfg.blocks.len();
        for id in 0..block_count {
            let state = self.expression_id(MirExpression::Local {
                name: "$gen_dispatch".to_owned(),
            });
            let lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(id as i64)));
            let cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: state,
                right: lit,
            });
            next_body.push(MirStatement::If {
                condition: cond,
                then_branch: vec![MirStatement::GenGoto(id as u32)],
                else_branch: None,
            });
        }
        next_body.push(MirStatement::GenReturn { value: None });
        for (id, block) in cfg.blocks.iter().enumerate() {
            next_body.push(MirStatement::GenLabel(id as u32));
            next_body.extend(block.clone());
        }

        let class_id = (self.class_order.len() + 1) as i64;
        self.class_order.push(gen_class.clone());
        let mut methods = BTreeMap::new();
        methods.insert(
            "next".to_owned(),
            (0usize, next_fn.clone(), MirValueKind::Unknown, None),
        );
        methods.insert(
            "iterator".to_owned(),
            (
                1usize,
                iter_fn.clone(),
                MirValueKind::Unknown,
                Some(gen_class.clone()),
            ),
        );
        let dispose_fn = format!("{gen_class}$dispose");
        methods.insert(
            "dispose".to_owned(),
            (2usize, dispose_fn.clone(), MirValueKind::Unknown, None),
        );
        self.classes.insert(
            gen_class.clone(),
            ClassLayout {
                class_id,
                name: gen_class.clone(),
                parent_name: None,
                parent_id: 0,
                fields: fields.clone(),
                field_kinds: BTreeMap::new(),
                field_classes: BTreeMap::new(),
                methods,
                vtable_methods: vec![next_fn.clone(), iter_fn.clone(), dispose_fn.clone()],
                getters: BTreeMap::new(),
                setters: BTreeMap::new(),
                static_fields: BTreeMap::new(),
                static_methods: BTreeMap::new(),
                static_getters: BTreeMap::new(),
                static_setters: BTreeMap::new(),
                ctor_fn: ctor_fn.clone(),
                implemented_interfaces: Vec::new(),
                type_params: Vec::new(),
                hashable: false,
                iterable_element_kind: MirValueKind::Unknown,
            },
        );
        self.generator_field_maps
            .insert(next_fn.clone(), gen_fields.clone());
        if is_async {
            self.async_generator_classes.insert(gen_class.clone());
        }
        self.generator_classes
            .insert(name.to_owned(), gen_class.clone());

        let mut new_args = Vec::with_capacity(parameters.len());
        for param in &parameters {
            let p_ref = self.expression_id(MirExpression::Local {
                name: param.clone(),
            });
            new_args.push(MirCallArg::Value(p_ref));
        }
        let new_obj = self.expression_id_with_meta(
            MirExpression::NewObject {
                class_id,
                class_name: gen_class.clone(),
                field_count: fields.len(),
                ctor_fn: ctor_fn.clone(),
                args: new_args,
                type_descs: Vec::new(),
            },
            MirValueKind::Unknown,
            Some(gen_class.clone()),
        );
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: name.to_owned(),
            parameters: parameters.clone(),
            type_parameters: Vec::new(),
            parameters_optional: optional.to_vec(),
            has_rest,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: vec![MirStatement::Return {
                value: Some(new_obj),
            }],
            span: Some(*span),
        }));
        self.function_return_classes
            .insert(name.to_owned(), gen_class.clone());
        self.function_return_kinds
            .insert(name.to_owned(), MirValueKind::Unknown);
        self.function_param_counts
            .insert(name.to_owned(), parameters.len());
        self.function_has_rest.insert(name.to_owned(), has_rest);
        self.function_param_kinds.insert(
            name.to_owned(),
            vec![MirValueKind::Unknown; parameters.len()],
        );

        let mut ctor_params = vec!["$gen_self".to_owned()];
        ctor_params.extend(parameters.iter().cloned());
        let mut ctor_body = Vec::new();
        for param in &parameters {
            let Some(&offset) = gen_fields.get(param) else {
                continue;
            };
            let self_ref = self.expression_id(MirExpression::Local {
                name: "$gen_self".to_owned(),
            });
            let val = self.expression_id(MirExpression::Local {
                name: param.clone(),
            });
            let store = self.expression_id(MirExpression::HeapStore {
                object: self_ref,
                offset,
                value: val,
            });
            ctor_body.push(MirStatement::Expression { expression: store });
        }
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: ctor_fn,
            parameters: ctor_params,
            type_parameters: Vec::new(),
            parameters_optional: vec![false; parameters.len() + 1],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: ctor_body,
            span: Some(*span),
        }));

        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: next_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: next_body,
            span: Some(*span),
        }));

        let self_ref = self.expression_id(MirExpression::Local {
            name: "$gen_self".to_owned(),
        });
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: iter_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: vec![MirStatement::Return {
                value: Some(self_ref),
            }],
            span: Some(*span),
        }));

        // Per-generator `dispose()`: terminate the state machine and run the
        // active `finally` bodies (innermost first) for the suspended state.
        // A created generator (`$gen_state == 0`) has not entered its body, so
        // no cleanup runs; completed/disposed generators are unaffected.
        let mut dispose_cfg = GenCfg {
            blocks: vec![Vec::new()],
            resume_finally: BTreeMap::new(),
        };
        let gen_self_ref = self.expression_id(MirExpression::Local {
            name: "$gen_self".to_owned(),
        });
        let state_offset = gen_fields.get("$gen_state").copied().unwrap_or(2);
        let neg_one_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)));
        let zero_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let state_ref = self.expression_id(MirExpression::Local {
            name: "$gen_state".to_owned(),
        });
        let neg_two_lit = self.expression_id(MirExpression::Literal(MirLiteral::Int(-2)));
        let running_cond = self.expression_id(MirExpression::Binary {
            op: "==".to_owned(),
            left: state_ref,
            right: neg_two_lit,
        });
        let trap_call = self.stdlib_make_call(
            "Generator_trap_reentrant".to_owned(),
            Vec::new(),
            MirValueKind::Unknown,
            None,
        );
        let mut dispatch: Vec<MirStatement> = vec![MirStatement::If {
            condition: running_cond,
            then_branch: vec![MirStatement::Expression {
                expression: trap_call,
            }],
            else_branch: None,
        }];
        let states: Vec<(u32, Vec<Vec<MirStatement>>)> = cfg
            .resume_finally
            .iter()
            .map(|(&id, fins)| (id, fins.clone()))
            .collect();
        for (state_id, fins) in states {
            let state_lit =
                self.expression_id(MirExpression::Literal(MirLiteral::Int(state_id as i64)));
            let cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: state_ref,
                right: state_lit,
            });
            let cleanup_block = dispose_cfg.new_block();
            dispatch.push(MirStatement::If {
                condition: cond,
                then_branch: vec![MirStatement::GenGoto(cleanup_block)],
                else_branch: None,
            });
            let mut active = Some(cleanup_block);
            for fin in fins.iter().rev() {
                let Some(block) = active else { break };
                active = flatten_gen_block(fin, &mut dispose_cfg, block, None, None, &[], 0);
            }
            if let Some(block) = active {
                let store = self.expression_id(MirExpression::HeapStore {
                    object: gen_self_ref,
                    offset: state_offset,
                    value: neg_one_lit,
                });
                dispose_cfg.blocks[block as usize]
                    .push(MirStatement::Expression { expression: store });
                dispose_cfg.blocks[block as usize].push(MirStatement::Return {
                    value: Some(zero_lit),
                });
            }
        }
        {
            let store = self.expression_id(MirExpression::HeapStore {
                object: gen_self_ref,
                offset: state_offset,
                value: neg_one_lit,
            });
            dispatch.push(MirStatement::Expression { expression: store });
            dispatch.push(MirStatement::Return {
                value: Some(zero_lit),
            });
            dispose_cfg.blocks[0].extend(dispatch);
        }
        let mut dispose_body = Vec::new();
        for (id, block) in dispose_cfg.blocks.iter().enumerate() {
            dispose_body.push(MirStatement::GenLabel(id as u32));
            dispose_body.extend(block.clone());
        }
        self.generator_field_maps
            .insert(dispose_fn.clone(), gen_fields.clone());
        self.function_param_counts.insert(dispose_fn.clone(), 1);
        self.function_has_rest.insert(dispose_fn.clone(), false);
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: dispose_fn,
            parameters: vec!["$gen_self".to_owned()],
            type_parameters: Vec::new(),
            parameters_optional: vec![false],
            has_rest: false,
            is_async: false,
            captures: Vec::new(),
            boxed_locals: BTreeSet::new(),
            return_type: "void".to_owned(),
            body: dispose_body,
            span: Some(*span),
        }));
    }

    fn lower_generator_yield(&mut self, yield_expr: &ast::YieldExpression) -> Vec<MirStatement> {
        let value = match &yield_expr.argument {
            Some(arg) => self.lower_expression(arg),
            None => self.expression_id(MirExpression::Literal(MirLiteral::Undefined)),
        };
        if !yield_expr.delegate {
            return vec![MirStatement::GenYield { value, resume: 0 }];
        }
        let iterable = value;
        let iterable_class = self.expr_class_name(iterable);
        let mut iterator_expr = None;
        let mut iterator_class = None;
        let mut next_slot = None;
        let mut async_iterator = false;
        if let Some(cls_name) = iterable_class {
            if let Some(layout) = self.classes.get(&cls_name).cloned() {
                if let Some(&(islot, _, ret_kind, ref ret_cls)) = layout.methods.get("iterator") {
                    let ret_cls = ret_cls.clone().or_else(|| {
                        layout
                            .methods
                            .contains_key("next")
                            .then(|| cls_name.clone())
                    });
                    if let Some(icls) = ret_cls {
                        if let Some(ilayout) = self.classes.get(&icls).cloned() {
                            if let Some(&(nslot, _, _, _)) = ilayout.methods.get("next") {
                                let call = self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: iterable,
                                        vtable_slot: islot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    Some(icls.clone()),
                                );
                                iterator_expr = Some(call);
                                async_iterator = self.async_generator_classes.contains(&icls);
                                iterator_class = Some(icls);
                                next_slot = Some(nslot);
                            }
                        }
                    }
                } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                    iterator_expr = Some(iterable);
                    iterator_class = Some(cls_name.clone());
                    async_iterator = self.async_generator_classes.contains(&cls_name);
                    next_slot = Some(nslot);
                }
            }
        }
        let suffix = self.destructure_counter;
        self.destructure_counter += 1;
        if let (Some(next_slot), Some(iterator_expr)) = (next_slot, iterator_expr) {
            let it_temp = format!("$yieldstar_it_{suffix}");
            let done_temp = format!("$yieldstar_done_{suffix}");
            let res_temp = format!("$yieldstar_res_{suffix}");
            let ret_temp = format!("$yieldstar_ret_{suffix}");
            self.declare_local(it_temp.clone(), LocalKind::Mutable);
            if let Some(icls) = iterator_class {
                self.update_local_class_name(&it_temp, Some(icls));
            }
            self.declare_local_with_kind(done_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
            self.declare_local(res_temp.clone(), LocalKind::Mutable);
            self.declare_local(ret_temp.clone(), LocalKind::Mutable);
            let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let zero2 = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let mut out = vec![
                MirStatement::Let {
                    name: it_temp.clone(),
                    initializer: Some(iterator_expr),
                    mutable: true,
                },
                MirStatement::Let {
                    name: done_temp.clone(),
                    initializer: Some(zero),
                    mutable: true,
                },
                MirStatement::Let {
                    name: ret_temp.clone(),
                    initializer: Some(zero2),
                    mutable: true,
                },
            ];
            let done_ref = self.expression_id(MirExpression::Local {
                name: done_temp.clone(),
            });
            let zero_cmp = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let loop_cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: done_ref,
                right: zero_cmp,
            });
            let it_ref = self.expression_id(MirExpression::Local {
                name: it_temp.clone(),
            });
            let next_call = self.expression_id(MirExpression::VirtualCall {
                object: it_ref,
                vtable_slot: next_slot,
                args: Vec::new(),
            });
            let next_expr = if async_iterator {
                self.expression_id(MirExpression::Await { operand: next_call })
            } else {
                next_call
            };
            let res_ref = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let tag_load = self.expression_id(MirExpression::HeapLoad {
                object: res_ref,
                offset: 0,
            });
            let zero_tag = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let is_yield = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: tag_load,
                right: zero_tag,
            });
            let res_ref_val = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let yielded = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_val,
                offset: 1,
            });
            let res_ref_done = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let done_value = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_done,
                offset: 1,
            });
            let ret_assign = MirStatement::Assign {
                target: MirTarget::Local {
                    name: ret_temp.clone(),
                },
                value: done_value,
            };
            let one = self.expression_id(MirExpression::Literal(MirLiteral::Int(1)));
            let done_set = MirStatement::Assign {
                target: MirTarget::Local {
                    name: done_temp.clone(),
                },
                value: one,
            };
            let loop_body = vec![
                MirStatement::Let {
                    name: res_temp,
                    initializer: Some(next_expr),
                    mutable: true,
                },
                MirStatement::If {
                    condition: is_yield,
                    then_branch: vec![MirStatement::GenYield {
                        value: yielded,
                        resume: 0,
                    }],
                    else_branch: Some(vec![ret_assign, done_set]),
                },
            ];
            out.push(MirStatement::While {
                condition: loop_cond,
                body: loop_body,
            });
            let _ = ret_temp;
            return out;
        }
        let arr_temp = format!("$yieldstar_arr_{suffix}");
        let idx_temp = format!("$yieldstar_idx_{suffix}");
        let element_kinds = self.local_array_element_kinds(iterable).cloned();
        self.declare_local_with_kind(arr_temp.clone(), LocalKind::Mutable, MirValueKind::Array);
        self.update_local_array_element_kinds(&arr_temp, element_kinds);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let arr_ref_cond = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref_cond,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let arr_ref_body = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let elem = self.expression_id(MirExpression::Index {
            object: arr_ref_body,
            index: idx_ref_body,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = self.expression_id(MirExpression::Update {
            op: "++".to_owned(),
            prefix: true,
            operand: idx_ref_upd,
        });
        vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::For {
                initializer: Some(Box::new(MirForInitializer::Variable(MirStatement::Let {
                    name: idx_temp,
                    initializer: Some(zero),
                    mutable: true,
                }))),
                condition: Some(cond),
                update: Some(update),
                body: vec![MirStatement::GenYield {
                    value: elem,
                    resume: 0,
                }],
            },
        ]
    }

    fn lower_function(&mut self, function: &ast::FunctionDeclaration, out: &mut Vec<MirStatement>) {
        if function.is_generator {
            self.lower_generator_function(function, out);
            return;
        }
        let fn_name = self.function_symbol(function);
        let lowered = self.lower_parameters(&function.parameters);
        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = lowered;
        if names.len() != function.parameters.len() {
            return;
        }
        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let saved_fn_using = self.fn_using_depth;
        self.fn_using_depth = self.using_scopes.len();
        let saved_type_params = std::mem::take(&mut self.current_type_params);
        let type_parameters: Vec<String> = function
            .type_parameters
            .iter()
            .map(|p| p.name.name.clone())
            .collect();
        self.current_type_params = type_parameters.clone();
        if !type_parameters.is_empty() {
            for tp in &type_parameters {
                self.declare_local(format!("$type${tp}"), LocalKind::Mutable);
            }
        }
        self.function_param_types.insert(
            fn_name.clone(),
            function
                .parameters
                .iter()
                .map(|p| p.type_node.clone())
                .collect(),
        );
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        self.declare_locals(names.clone());
        for (idx, pname) in names.iter().enumerate() {
            if let Some(ty) = &function.parameters[idx].type_node {
                let kind = value_kind_from_type_node(ty);
                self.update_local_value_kind(pname, kind);
                let cls = self.resolve_type_node_class_name(ty, None);
                self.update_local_class_name(pname, cls);
            }
        }
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals =
            crate::capture::captured_in_statements(&function.body.statements, &param_set);
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        let return_kind = {
            let inferred = self.infer_statements_return_kind(&body);
            if inferred != MirValueKind::Unknown {
                inferred
            } else {
                let target_ty = if function.is_async {
                    function
                        .return_type
                        .as_ref()
                        .and_then(promise_inner_type_node)
                } else {
                    function.return_type.as_ref()
                };
                target_ty
                    .map(value_kind_from_type_node)
                    .unwrap_or(MirValueKind::Unknown)
            }
        };
        if return_kind != MirValueKind::Unknown {
            if function.is_async {
                self.async_return_kinds.insert(fn_name.clone(), return_kind);
            } else {
                self.function_return_kinds
                    .insert(fn_name.clone(), return_kind);
            }
        }
        let target_cls_ty = if function.is_async {
            function
                .return_type
                .as_ref()
                .and_then(promise_inner_type_node)
        } else {
            function.return_type.as_ref()
        };
        if let Some(cls) = target_cls_ty.and_then(|ty| self.resolve_type_node_class_name(ty, None))
        {
            if function.is_async {
                self.async_return_classes.insert(fn_name.clone(), cls);
            } else {
                self.function_return_classes.insert(fn_name.clone(), cls);
            }
        }
        self.lower_function_body(
            &fn_name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            Vec::new(),
            type_parameters.clone(),
            boxed_locals,
            body,
            &function.body.span,
            expr_start,
            out,
        );
        self.fn_using_depth = saved_fn_using;
        self.current_type_params = saved_type_params;
        self.locals.truncate(scope_depth);
    }

    /// Records the statically declared kind of each annotated parameter so
    /// later inference (for example, `Map.groupBy` callback result kinds) can
    /// see through `return param` bodies.
    fn record_parameter_type_kinds(&mut self, parameters: &[ast::Parameter], names: &[String]) {
        for (parameter, name) in parameters.iter().zip(names.iter()) {
            if let Some(type_node) = &parameter.type_node {
                if let Some(kind) = primitive_kind_from_type_node(type_node) {
                    self.update_local_value_kind(name, kind);
                }
            }
        }
    }

    fn lower_parameters(&mut self, parameters: &[ast::Parameter]) -> MirParameterList {
        let mut names = Vec::with_capacity(parameters.len());
        let mut optional = Vec::with_capacity(parameters.len());
        let mut defaults = Vec::with_capacity(parameters.len());
        let mut destructurings = Vec::new();
        let mut has_rest = false;
        for (index, parameter) in parameters.iter().enumerate() {
            if !parameter.modifiers.is_empty() {
                self.diagnose(&parameter.span, "参数可见性修饰符");
                return MirParameterList {
                    names: Vec::new(),
                    optional: Vec::new(),
                    defaults: Vec::new(),
                    has_rest: false,
                    destructurings: Vec::new(),
                };
            }
            if parameter.is_rest {
                if index + 1 != parameters.len() {
                    self.diagnose(&parameter.span, "非末尾的剩余参数");
                    return MirParameterList {
                        names: Vec::new(),
                        optional: Vec::new(),
                        defaults: Vec::new(),
                        has_rest: false,
                        destructurings: Vec::new(),
                    };
                }
                has_rest = true;
            }
            let name = match &parameter.pattern {
                ast::BindingPattern::Identifier(identifier) => identifier.name.clone(),
                ast::BindingPattern::Array(array_pattern) => {
                    let synth = format!("$param_{}", self.destructure_counter);
                    self.destructure_counter += 1;
                    destructurings.push((synth.clone(), array_pattern.clone()));
                    synth
                }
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
            has_rest,
            destructurings,
        }
    }

    /// Shared body lowering for `function` declarations, arrow functions, and
    /// function expressions.
    #[allow(clippy::too_many_arguments)]
    fn lower_function_body(
        &mut self,
        name: &str,
        parameters: Vec<String>,
        optional: &[bool],
        defaults: Vec<Option<MirExprId>>,
        has_rest: bool,
        is_async: bool,
        captures: Vec<String>,
        type_parameters: Vec<String>,
        boxed_locals: BTreeSet<String>,
        body: Vec<MirStatement>,
        span: &Span,
        expr_start: usize,
        out: &mut Vec<MirStatement>,
    ) {
        let return_kind = self.infer_statements_return_kind(&body);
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
            if is_async {
                self.async_return_kinds.insert(name.to_owned(), return_kind);
            } else {
                self.function_return_kinds
                    .insert(name.to_owned(), return_kind);
            }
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
        self.function_has_rest.insert(name.to_owned(), has_rest);
        if !type_parameters.is_empty() {
            self.function_type_params
                .insert(name.to_owned(), type_parameters.clone());
        }
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: name.to_owned(),
            parameters,
            type_parameters,
            parameters_optional: optional.to_vec(),
            has_rest,
            is_async,
            captures,
            boxed_locals,
            return_type: "void".to_owned(),
            body: body_with_defaults,
            span: Some(*span),
        }));
    }

    fn current_captureable_locals(&self) -> BTreeSet<String> {
        self.locals
            .iter()
            .filter(|slot| !self.globals.contains(&slot.name))
            .map(|slot| slot.name.clone())
            .collect()
    }

    /// Lowers an arrow function into a module-level declaration plus a
    /// [`MirExpression::MakeClosure`] expression capturing any referenced outer
    /// locals.
    fn lower_arrow_function(
        &mut self,
        arrow: &ast::ArrowFunctionExpression,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.lower_arrow_function_inner(arrow, true, out)
    }

    fn lower_arrow_function_inner(
        &mut self,
        arrow: &ast::ArrowFunctionExpression,
        implicit_tail_return: bool,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.arrow_counter += 1;
        let name = format!("$arrow_{}", self.arrow_counter);
        let available_outer = self.current_captureable_locals();
        let captures = crate::capture::free_vars_in_arrow(arrow, &available_outer);

        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = self.lower_parameters(&arrow.parameters);
        if names.len() != arrow.parameters.len() {
            return self.expression_id(MirExpression::Missing);
        }

        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        for cap in &captures {
            param_set.insert(cap.clone());
        }
        self.declare_locals(names.clone());
        self.record_parameter_type_kinds(&arrow.parameters, &names);
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals = match &arrow.body {
            ast::ArrowFunctionBody::Block(block) => {
                crate::capture::captured_in_statements(&block.statements, &param_set)
            }
            ast::ArrowFunctionBody::Expression(expr) => {
                let mut tmp = BTreeSet::new();
                // Check if the expression body itself contains nested closures capturing locals.
                if let ast::ExpressionKind::Arrow(inner) = &expr.kind {
                    for v in crate::capture::free_vars_in_arrow(inner, &param_set) {
                        tmp.insert(v);
                    }
                }
                tmp
            }
        };
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        match &arrow.body {
            ast::ArrowFunctionBody::Block(block) => {
                if implicit_tail_return {
                    if let Some((last, prefix)) = block.statements.split_last() {
                        if let ast::StatementKind::Expression(expr_stmt) = &last.kind {
                            if !expr_stmt.has_semicolon {
                                body.extend(self.lower_statements(prefix));
                                let value = self.lower_expression(&expr_stmt.expression);
                                body.push(MirStatement::Return { value: Some(value) });
                            } else {
                                body.extend(self.lower_statements(&block.statements));
                            }
                        } else {
                            body.extend(self.lower_statements(&block.statements));
                        }
                    }
                } else {
                    body.extend(self.lower_statements(&block.statements));
                }
            }
            ast::ArrowFunctionBody::Expression(expression) => {
                let value = self.lower_expression(expression);
                body.push(MirStatement::Return { value: Some(value) });
            }
        }
        self.in_generator = saved_in_generator;
        self.lower_function_body(
            &name,
            names,
            &optional,
            defaults,
            has_rest,
            arrow.is_async,
            captures.clone(),
            Vec::new(),
            boxed_locals,
            body,
            &arrow.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
        self.expression_id(MirExpression::MakeClosure {
            function: name,
            captures,
        })
    }

    fn lower_function_expression(
        &mut self,
        function: &ast::FunctionExpression,
        out: &mut Vec<MirStatement>,
    ) -> MirExprId {
        self.arrow_counter += 1;
        let name = format!("$fnexpr_{}", self.arrow_counter);
        let available_outer = self.current_captureable_locals();
        let captures = crate::capture::free_vars_in_function_expr(function, &available_outer);

        let MirParameterList {
            names,
            optional,
            defaults,
            has_rest,
            destructurings,
        } = self.lower_parameters(&function.parameters);
        if names.len() != function.parameters.len() {
            return self.expression_id(MirExpression::Missing);
        }

        let expr_start = self.expressions.len();
        let scope_depth = self.locals.len();
        let mut param_set: BTreeSet<String> = names.iter().cloned().collect();
        for cap in &captures {
            param_set.insert(cap.clone());
        }
        self.declare_locals(names.clone());
        self.record_parameter_type_kinds(&function.parameters, &names);
        if has_rest {
            if let Some(rest_name) = names.last() {
                self.update_local_value_kind(rest_name, MirValueKind::Array);
            }
        }
        let mut prologue = Vec::new();
        for (param_name, pattern) in &destructurings {
            let init = self.expression_id(MirExpression::Local {
                name: param_name.clone(),
            });
            self.lower_array_destructuring(pattern, init, true, &mut prologue);
        }
        for slot in &self.locals[scope_depth..] {
            param_set.insert(slot.name.clone());
        }
        let boxed_locals =
            crate::capture::captured_in_statements(&function.body.statements, &param_set);
        let mut body = prologue;
        let saved_in_generator = self.in_generator;
        self.in_generator = false;
        body.extend(self.lower_statements(&function.body.statements));
        self.in_generator = saved_in_generator;
        self.lower_function_body(
            &name,
            names,
            &optional,
            defaults,
            has_rest,
            function.is_async,
            captures.clone(),
            Vec::new(),
            boxed_locals,
            body,
            &function.span,
            expr_start,
            out,
        );
        self.locals.truncate(scope_depth);
        self.expression_id(MirExpression::MakeClosure {
            function: name,
            captures,
        })
    }

    fn infer_match_block_yield_kind(&self, statements: &[MirStatement]) -> MirValueKind {
        let mut inferred = MirValueKind::Unknown;
        for stmt in statements {
            let kind = match stmt {
                MirStatement::MatchYield { value } => self.infer_expr_value_kind(*value),
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let a = self.infer_match_block_yield_kind(then_branch);
                    let b = else_branch
                        .as_deref()
                        .map(|s| self.infer_match_block_yield_kind(s))
                        .unwrap_or(MirValueKind::Unknown);
                    if a != MirValueKind::Unknown {
                        a
                    } else {
                        b
                    }
                }
                _ => MirValueKind::Unknown,
            };
            if kind != MirValueKind::Unknown {
                inferred = kind;
            }
        }
        inferred
    }

    fn infer_statements_return_class(&self, statements: &[MirStatement]) -> Option<String> {
        for stmt in statements {
            match stmt {
                MirStatement::Return { value: Some(expr) } => {
                    if let Some(cls) = self.expr_class_name(*expr) {
                        return Some(cls);
                    }
                }
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    if let Some(cls) = self.infer_statements_return_class(then_branch) {
                        return Some(cls);
                    }
                    if let Some(branch) = else_branch {
                        if let Some(cls) = self.infer_statements_return_class(branch) {
                            return Some(cls);
                        }
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => {
                    if let Some(cls) = self.infer_statements_return_class(body) {
                        return Some(cls);
                    }
                }
                _ => {}
            }
        }
        None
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
                MirStatement::Try {
                    body,
                    catches,
                    finally_body,
                } => {
                    let mut best = self.infer_statements_return_kind(body);
                    for c in catches {
                        let k = self.infer_statements_return_kind(&c.body);
                        if best == MirValueKind::Unknown && k != MirValueKind::Unknown {
                            best = k;
                        }
                    }
                    if let Some(fin) = finally_body {
                        let k = self.infer_statements_return_kind(fin);
                        if best == MirValueKind::Unknown && k != MirValueKind::Unknown {
                            best = k;
                        }
                    }
                    best
                }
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
                if statements.len() == 1 {
                    Some(Box::new(MirForInitializer::Variable(statements.remove(0))))
                } else {
                    Some(Box::new(MirForInitializer::Multiple(statements)))
                }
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

    fn lower_for_of(&mut self, statement: &ast::ForOfStatement) -> Vec<MirStatement> {
        let mut destructure_pattern: Option<ast::ArrayBindingPattern> = None;
        let item = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-of 的多变量声明");
                    return Vec::new();
                }
                let declarator = &variable.declarations[0];
                match &declarator.pattern {
                    ast::BindingPattern::Identifier(identifier) => identifier.name.clone(),
                    ast::BindingPattern::Array(arr_pat) => {
                        let synth = format!("$forof_item_{}", self.destructure_counter);
                        self.destructure_counter += 1;
                        destructure_pattern = Some(arr_pat.clone());
                        synth
                    }
                }
            }
            ast::ForEachBinding::Expression(expression) => match &expression.kind {
                ast::ExpressionKind::Identifier(identifier) => identifier.name.clone(),
                _ => {
                    self.diagnose(&statement.span, "for-of 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let mut iterable = self.lower_expression(&statement.expression);
        if self.expr_class_name(iterable).is_none() {
            let iterator_op = match self.stdlib_expr_kinds.get(&iterable.0).copied() {
                Some(StdKind::Map) => Some(("Map_iterator", "$MapIterator")),
                Some(StdKind::Set) => Some(("Set_iterator", "$SetIterator")),
                _ => None,
            };
            if let Some((op, class_name)) = iterator_op {
                let call = self.stdlib_make_call(
                    op.to_owned(),
                    vec![iterable],
                    MirValueKind::Unknown,
                    None,
                );
                self.expression_class_names[call.0] = Some(class_name.to_owned());
                iterable = call;
            }
        }
        let iterable_class = self.expr_class_name(iterable);
        let mut iterator_expr: Option<MirExprId> = None;
        let mut iterator_class: Option<String> = None;
        let mut next_slot: Option<usize> = None;
        let mut async_iterator = false;
        if let Some(cls_name) = iterable_class {
            if let Some(layout) = self.classes.get(&cls_name).cloned() {
                if let Some(&(islot, _, ret_kind, ref ret_cls)) = layout.methods.get("iterator") {
                    let ret_cls = ret_cls.clone().or_else(|| {
                        layout
                            .methods
                            .contains_key("next")
                            .then(|| cls_name.clone())
                    });
                    if let Some(icls) = ret_cls {
                        if let Some(ilayout) = self.classes.get(&icls).cloned() {
                            if let Some(&(nslot, _, _, _)) = ilayout.methods.get("next") {
                                let call = self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: iterable,
                                        vtable_slot: islot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    Some(icls.clone()),
                                );
                                iterator_expr = Some(call);
                                async_iterator = self.async_generator_classes.contains(&icls);
                                iterator_class = Some(icls);
                                next_slot = Some(nslot);
                            }
                        }
                    }
                } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                    iterator_expr = Some(iterable);
                    iterator_class = Some(cls_name.clone());
                    async_iterator = self.async_generator_classes.contains(&cls_name);
                    next_slot = Some(nslot);
                }
            }
        }

        let item_kind = if self.infer_expr_value_kind(iterable) == MirValueKind::String
            || iterator_class.as_deref() == Some("$StringIterator")
        {
            MirValueKind::String
        } else {
            MirValueKind::Unknown
        };
        self.declare_local_with_kind(item.clone(), LocalKind::Mutable, item_kind);
        let mut tail_body = Vec::new();
        if let Some(arr_pat) = destructure_pattern {
            let item_ref = self.expression_id(MirExpression::Local { name: item.clone() });
            self.lower_array_destructuring(&arr_pat, item_ref, true, &mut tail_body);
        }
        tail_body.extend(self.lower_statements(std::slice::from_ref(&statement.body)));

        if let (Some(next_slot), Some(iterator_expr)) = (next_slot, iterator_expr) {
            let suffix = self.destructure_counter;
            self.destructure_counter += 1;
            let it_temp = format!("$forof_it_{suffix}");
            let done_temp = format!("$forof_done_{suffix}");
            let res_temp = format!("$forof_res_{suffix}");
            self.declare_local(it_temp.clone(), LocalKind::Mutable);
            if let Some(icls) = iterator_class {
                self.update_local_class_name(&it_temp, Some(icls));
            }
            self.declare_local_with_kind(done_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
            self.declare_local(res_temp.clone(), LocalKind::Mutable);
            let mut out = vec![
                MirStatement::Let {
                    name: it_temp.clone(),
                    initializer: Some(iterator_expr),
                    mutable: true,
                },
                MirStatement::Let {
                    name: done_temp.clone(),
                    initializer: Some(
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(0))),
                    ),
                    mutable: true,
                },
            ];
            let done_ref = self.expression_id(MirExpression::Local {
                name: done_temp.clone(),
            });
            let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let loop_cond = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: done_ref,
                right: zero,
            });
            let it_ref = self.expression_id(MirExpression::Local {
                name: it_temp.clone(),
            });
            let next_call = self.expression_id(MirExpression::VirtualCall {
                object: it_ref,
                vtable_slot: next_slot,
                args: Vec::new(),
            });
            let next_expr = if async_iterator {
                self.expression_id(MirExpression::Await { operand: next_call })
            } else {
                next_call
            };
            let res_ref = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let tag_load = self.expression_id(MirExpression::HeapLoad {
                object: res_ref,
                offset: 0,
            });
            let zero_tag = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
            let is_yield = self.expression_id(MirExpression::Binary {
                op: "==".to_owned(),
                left: tag_load,
                right: zero_tag,
            });
            let res_ref_val = self.expression_id(MirExpression::Local {
                name: res_temp.clone(),
            });
            let mut value_expr = self.expression_id(MirExpression::HeapLoad {
                object: res_ref_val,
                offset: 1,
            });
            if statement.is_await && !async_iterator {
                // Synchronous custom iterator under `for await`: await the yielded value.
                value_expr = self.expression_id(MirExpression::Await {
                    operand: value_expr,
                });
            }
            let item_assign = MirStatement::Assign {
                target: MirTarget::Local { name: item.clone() },
                value: value_expr,
            };
            let mut then_branch = vec![item_assign];
            then_branch.extend(tail_body);
            let done_assign = MirStatement::Assign {
                target: MirTarget::Local {
                    name: done_temp.clone(),
                },
                value: self.expression_id(MirExpression::Literal(MirLiteral::Int(1))),
            };
            let loop_body = vec![
                MirStatement::Let {
                    name: res_temp,
                    initializer: Some(next_expr),
                    mutable: true,
                },
                MirStatement::If {
                    condition: is_yield,
                    then_branch,
                    else_branch: Some(vec![done_assign]),
                },
            ];
            out.push(MirStatement::While {
                condition: loop_cond,
                body: loop_body,
            });
            return out;
        }

        // Array (or unknown iterable) path: guarded index loop.
        let suffix = self.destructure_counter;
        self.destructure_counter += 1;
        let arr_temp = format!("$forof_arr_{suffix}");
        let idx_temp = format!("$forof_idx_{suffix}");
        let element_kinds = self.local_array_element_kinds(iterable).cloned();
        let iter_kind = self.infer_expr_value_kind(iterable);
        self.declare_local_with_kind(
            arr_temp.clone(),
            LocalKind::Mutable,
            if iter_kind == MirValueKind::Unknown {
                MirValueKind::Array
            } else {
                iter_kind
            },
        );
        self.update_local_array_element_kinds(&arr_temp, element_kinds);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        let arr_ref_cond = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref_cond,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = if iter_kind == MirValueKind::String {
            let arr_ref_update = self.expression_id(MirExpression::Local {
                name: arr_temp.clone(),
            });
            let step = self.expression_id(MirExpression::StringCodePointStep {
                object: arr_ref_update,
                index: idx_ref_upd,
            });
            self.expression_id(MirExpression::Assign {
                target: idx_temp.clone(),
                op: Some("+".to_owned()),
                value: step,
            })
        } else {
            self.expression_id(MirExpression::Update {
                op: "++".to_owned(),
                prefix: true,
                operand: idx_ref_upd,
            })
        };
        let arr_ref_body = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let read = if iter_kind == MirValueKind::String {
            self.expression_id(MirExpression::StringCodePointAt {
                object: arr_ref_body,
                index: idx_ref_body,
            })
        } else {
            self.expression_id(MirExpression::Index {
                object: arr_ref_body,
                index: idx_ref_body,
            })
        };
        let read_kind = self.infer_expr_value_kind(read);
        let value_expr = if statement.is_await
            && !matches!(
                read_kind,
                MirValueKind::Int
                    | MirValueKind::Float
                    | MirValueKind::String
                    | MirValueKind::Boolean
                    | MirValueKind::Array
            ) {
            self.expression_id(MirExpression::Await { operand: read })
        } else {
            read
        };
        let mut loop_body = vec![MirStatement::Assign {
            target: MirTarget::Local { name: item },
            value: value_expr,
        }];
        loop_body.extend(tail_body);
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        let init = vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::Let {
                name: idx_temp,
                initializer: Some(zero),
                mutable: true,
            },
        ];
        vec![MirStatement::For {
            initializer: Some(Box::new(MirForInitializer::Multiple(init))),
            condition: Some(cond),
            update: Some(update),
            body: loop_body,
        }]
    }

    fn iterable_plan(&self, iterable: MirExprId) -> Option<MirIterablePlan> {
        let class_name = self.expr_class_name(iterable)?;
        let layout = self.classes.get(&class_name)?;

        if let Some(&(iterator_slot, _, _, ref return_class)) = layout.methods.get("iterator") {
            let iterator_class = return_class.clone().or_else(|| {
                layout
                    .methods
                    .contains_key("next")
                    .then(|| class_name.clone())
            })?;
            let iterator_layout = self.classes.get(&iterator_class)?;
            let &(next_slot, _, _, _) = iterator_layout.methods.get("next")?;
            return Some(MirIterablePlan {
                iterator_slot: Some(iterator_slot),
                next_slot,
            });
        }

        let &(next_slot, _, _, _) = layout.methods.get("next")?;
        Some(MirIterablePlan {
            iterator_slot: None,
            next_slot,
        })
    }

    /// Lowers `for (let k in arr)` by walking indices `0..arr.length` as strings
    /// (matching JS/TSP `for...in` key semantics over arrays).
    fn lower_for_in(&mut self, statement: &ast::ForInStatement) -> Vec<MirStatement> {
        let key_name = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-in 的多变量声明");
                    return Vec::new();
                }
                match &variable.declarations[0].pattern {
                    ast::BindingPattern::Identifier(id) => id.name.clone(),
                    _ => {
                        self.diagnose(&statement.span, "for-in 的解构绑定");
                        return Vec::new();
                    }
                }
            }
            ast::ForEachBinding::Expression(expr) => match &expr.kind {
                ast::ExpressionKind::Identifier(id) => id.name.clone(),
                _ => {
                    self.diagnose(&statement.span, "for-in 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let arr_temp = format!("$forin_arr_{}", self.destructure_counter);
        let idx_temp = format!("$forin_idx_{}", self.destructure_counter);
        self.destructure_counter += 1;

        let iterable = self.lower_expression(&statement.expression);
        self.declare_local_with_kind(arr_temp.clone(), LocalKind::Mutable, MirValueKind::Array);
        self.declare_local_with_kind(idx_temp.clone(), LocalKind::Mutable, MirValueKind::Int);
        self.declare_local_with_kind(key_name.clone(), LocalKind::Mutable, MirValueKind::String);

        let arr_ref = self.expression_id(MirExpression::Local {
            name: arr_temp.clone(),
        });
        let len_expr = self.expression_id(MirExpression::Member {
            object: arr_ref,
            property: "length".to_owned(),
        });
        let idx_ref_cond = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let cond = self.expression_id(MirExpression::Binary {
            op: "<".to_owned(),
            left: idx_ref_cond,
            right: len_expr,
        });
        let idx_ref_upd = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let update = self.expression_id(MirExpression::Update {
            op: "++".to_owned(),
            prefix: true,
            operand: idx_ref_upd,
        });
        let idx_ref_body = self.expression_id(MirExpression::Local {
            name: idx_temp.clone(),
        });
        let to_str_callee = self.expression_id(MirExpression::Member {
            object: idx_ref_body,
            property: "toString".to_owned(),
        });
        let key_str = self.expression_id(MirExpression::Call {
            callee: to_str_callee,
            args: Vec::new(),
        });
        let mut body = vec![MirStatement::Let {
            name: key_name,
            initializer: Some(key_str),
            mutable: true,
        }];
        body.extend(self.lower_statements(std::slice::from_ref(&statement.body)));
        let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
        vec![
            MirStatement::Let {
                name: arr_temp,
                initializer: Some(iterable),
                mutable: false,
            },
            MirStatement::For {
                initializer: Some(Box::new(MirForInitializer::Variable(MirStatement::Let {
                    name: idx_temp,
                    initializer: Some(zero),
                    mutable: true,
                }))),
                condition: Some(cond),
                update: Some(update),
                body,
            },
        ]
    }

    fn lower_assignment_target(&mut self, target: &ast::Expression) -> Option<MirTarget> {
        match &target.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                if let Some(resolved) = self.resolve_scoped_name(&identifier.name) {
                    if self.globals.contains(&resolved) {
                        return Some(MirTarget::Local { name: resolved });
                    }
                }
                Some(MirTarget::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::Member {
                optional: false, ..
            } => {
                if let Some(qual) = self.resolve_qualified_name(target) {
                    if self.globals.contains(&qual) {
                        return Some(MirTarget::Local { name: qual });
                    }
                }
                // Instance field/setter assignments are handled in `lower_expression`.
                None
            }
            ast::ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                if let ast::ExpressionKind::Identifier(identifier) = &object.kind {
                    let qualified = self.qual_name(&identifier.name);
                    if matches!(
                        self.stdlib_var_kinds.get(&identifier.name).copied(),
                        Some(StdKind::TypedArray(_))
                    ) || matches!(
                        self.stdlib_var_kinds.get(&qualified).copied(),
                        Some(StdKind::TypedArray(_))
                    ) {
                        return None;
                    }
                    // Class instances implementing `IndexWritable.set` are handled in `lower_expression`.
                    if self
                        .local_class_name(&identifier.name)
                        .and_then(|cls| self.classes.get(&cls))
                        .is_some_and(|layout| layout.methods.contains_key("set"))
                    {
                        return None;
                    }
                    let index = self.lower_expression(index);
                    Some(MirTarget::Index {
                        object: identifier.name.clone(),
                        index,
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Maps a primitive type name to its runtime RTTI primitive code.
    fn primitive_desc_code(name: &str) -> Option<i64> {
        match name {
            "Int" | "number" => Some(1),
            "Float" | "float" => Some(3),
            "string" | "String" => Some(2),
            "boolean" | "Boolean" => Some(4),
            "Array" | "array" => Some(5),
            "null" | "Null" => Some(6),
            "undefined" | "Undefined" | "void" => Some(7),
            "symbol" | "Symbol" => Some(8),
            "unknown" | "Unknown" | "any" => Some(9),
            "never" | "Never" => Some(10),
            "object" | "Object" => Some(11),
            _ => None,
        }
    }

    fn push_type_desc(&mut self, desc: MirTypeDesc) -> usize {
        self.type_descs.push(desc);
        self.type_descs.len() - 1
    }

    /// Registers a fully concrete static type descriptor, returning `None` if
    /// the type contains a generic type parameter or is not resolvable.
    fn register_ast_type_desc(&mut self, ty: &ast::TypeNode) -> Option<usize> {
        match &ty.kind {
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.register_ast_type_desc(inner)
            }
            ast::TypeNodeKind::Optional(inner) => self.register_ast_type_desc(inner),
            ast::TypeNodeKind::Named { name, arguments } => {
                if self.current_type_params.iter().any(|p| p == &name.name)
                    || self
                        .current_class
                        .as_deref()
                        .and_then(|c| self.classes.get(c))
                        .is_some_and(|l| l.type_params.iter().any(|p| p == &name.name))
                {
                    return None;
                }
                if let Some(code) = Self::primitive_desc_code(&name.name) {
                    if code == 5 && !arguments.is_empty() {
                        let arg = self.register_ast_type_desc(&arguments[0])?;
                        return Some(self.push_type_desc(MirTypeDesc::Array(arg)));
                    }
                    if arguments.is_empty() {
                        return Some(self.push_type_desc(MirTypeDesc::Primitive(code)));
                    }
                }
                if name.name == "Array" && arguments.len() == 1 {
                    let arg = self.register_ast_type_desc(&arguments[0])?;
                    return Some(self.push_type_desc(MirTypeDesc::Array(arg)));
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    let mut args = Vec::new();
                    for arg in arguments {
                        args.push(self.register_ast_type_desc(arg)?);
                    }
                    let id = self.classes.get(&class_key)?.class_id;
                    return Some(self.push_type_desc(MirTypeDesc::Class { id, args }));
                }
                if let Some(id) =
                    self.resolve_type_node_interface_id(ty, self.namespace_prefix.as_deref())
                {
                    let mut args = Vec::new();
                    for arg in arguments {
                        args.push(self.register_ast_type_desc(arg)?);
                    }
                    return Some(self.push_type_desc(MirTypeDesc::Interface { id, args }));
                }
                None
            }
            ast::TypeNodeKind::Array(inner) => {
                let arg = self.register_ast_type_desc(inner)?;
                Some(self.push_type_desc(MirTypeDesc::Array(arg)))
            }
            ast::TypeNodeKind::Tuple(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Tuple(args)))
            }
            ast::TypeNodeKind::Union(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Union(args)))
            }
            ast::TypeNodeKind::Intersection(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Intersection(args)))
            }
            _ => None,
        }
    }

    /// Produces a MIR expression evaluating to a runtime descriptor word for a
    /// type node. Supports concrete types, generic type parameters, and
    /// dynamically composed unions/intersections/generic types.
    fn type_desc_expr_for_node(&mut self, ty: &ast::TypeNode) -> Option<MirExprId> {
        if let Some(index) = self.register_ast_type_desc(ty) {
            return Some(self.expression_id(MirExpression::TypeDesc(index)));
        }
        match &ty.kind {
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.type_desc_expr_for_node(inner)
            }
            ast::TypeNodeKind::Named { name, arguments } => {
                if self.current_type_params.iter().any(|p| p == &name.name) {
                    return Some(self.expression_id(MirExpression::Local {
                        name: format!("$type${}", name.name),
                    }));
                }
                if let Some(index) = self
                    .current_class
                    .as_deref()
                    .and_then(|c| self.classes.get(c))
                    .and_then(|l| l.type_params.iter().position(|p| p == &name.name))
                {
                    let this_ref = self.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    return Some(self.expression_id(MirExpression::ClassTypeArg {
                        object: this_ref,
                        index,
                    }));
                }
                let mut args = Vec::new();
                for arg in arguments {
                    args.push(self.type_desc_expr_for_node(arg)?);
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    let id = self.classes.get(&class_key)?.class_id;
                    return Some(self.expression_id(MirExpression::TypeDescBuild {
                        kind: 1,
                        id,
                        args,
                    }));
                }
                if let Some(id) =
                    self.resolve_type_node_interface_id(ty, self.namespace_prefix.as_deref())
                {
                    return Some(self.expression_id(MirExpression::TypeDescBuild {
                        kind: 2,
                        id,
                        args,
                    }));
                }
                None
            }
            ast::TypeNodeKind::Union(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.type_desc_expr_for_node(item)?);
                }
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 3,
                    id: 0,
                    args,
                }))
            }
            ast::TypeNodeKind::Intersection(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.type_desc_expr_for_node(item)?);
                }
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 4,
                    id: 0,
                    args,
                }))
            }
            ast::TypeNodeKind::Array(inner) => {
                let arg = self.type_desc_expr_for_node(inner)?;
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 5,
                    id: 0,
                    args: vec![arg],
                }))
            }
            _ => None,
        }
    }

    /// Infers a descriptor expression for a generic argument from an actual
    /// value expression's static class or primitive kind.
    fn infer_type_desc_expr(&mut self, arg: MirExprId) -> MirExprId {
        if let Some(cls_name) = self.expr_class_name(arg) {
            if let Some(id) = self.classes.get(&cls_name).map(|l| l.class_id) {
                let index = self.push_type_desc(MirTypeDesc::Class {
                    id,
                    args: Vec::new(),
                });
                return self.expression_id(MirExpression::TypeDesc(index));
            }
        }
        let code = match self.infer_expr_value_kind(arg) {
            MirValueKind::Int => 1,
            MirValueKind::Float => 3,
            MirValueKind::String => 2,
            MirValueKind::Boolean => 4,
            MirValueKind::Array => 5,
            MirValueKind::Null => 6,
            MirValueKind::Undefined => 7,
            MirValueKind::Unknown => 9,
        };
        let index = self.push_type_desc(MirTypeDesc::Primitive(code));
        self.expression_id(MirExpression::TypeDesc(index))
    }

    fn lower_expression(&mut self, expression: &ast::Expression) -> MirExprId {
        match &expression.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                if identifier.name == "NaN" {
                    return self.expression_id(MirExpression::Literal(MirLiteral::Float(f64::NAN)));
                }
                if identifier.name == "Infinity" {
                    return self
                        .expression_id(MirExpression::Literal(MirLiteral::Float(f64::INFINITY)));
                }
                if let Some(resolved) = self.resolve_scoped_name(&identifier.name) {
                    return self.expression_id(MirExpression::Local { name: resolved });
                }
                self.expression_id(MirExpression::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::IntLiteral(text) => {
                let cleaned = text.replace('_', "");
                let literal = parse_int_literal(&cleaned)
                    .map(MirLiteral::Int)
                    .unwrap_or_else(|| MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0)));
                self.expression_id(MirExpression::Literal(literal))
            }
            ast::ExpressionKind::FloatLiteral(text) => self.expression_id(MirExpression::Literal(
                MirLiteral::Float(text.replace('_', "").parse::<f64>().unwrap_or(0.0)),
            )),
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
            ast::ExpressionKind::This => {
                if self.current_class.is_some() && !self.in_static_context {
                    self.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    })
                } else {
                    self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                }
            }
            ast::ExpressionKind::Class(cls_expr) => {
                let class_key = cls_expr
                    .name
                    .as_ref()
                    .map(|id| id.name.clone())
                    .unwrap_or_else(|| format!("$class_{}", self.class_order.len() + 1));
                let parent_name = cls_expr.extends.as_ref().and_then(|h| {
                    self.resolve_heritage_class_name(h, self.namespace_prefix.as_deref())
                });
                let mut iface_ids = Vec::new();
                for ty in &cls_expr.implements {
                    if let Some(iface_key) =
                        self.resolve_interface_key(ty, self.namespace_prefix.as_deref())
                    {
                        let mut visited = BTreeSet::new();
                        self.collect_interface_ids(&iface_key, &mut visited, &mut iface_ids);
                    }
                }
                let type_params = cls_expr
                    .type_parameters
                    .iter()
                    .map(|p| p.name.name.clone())
                    .collect();
                let hashable = cls_expr.implements.iter().any(|ty| {
                    self.type_node_mentions_hashable(ty, self.namespace_prefix.as_deref())
                });
                let iterable_element_kind =
                    Self::class_iterable_element_kind(&cls_expr.members, &cls_expr.implements);
                self.register_class_layout(
                    &class_key,
                    parent_name,
                    &cls_expr.members,
                    iface_ids,
                    type_params,
                    hashable,
                    iterable_element_kind,
                );
                let mut static_inits = Vec::new();
                self.lower_class(
                    &class_key,
                    &cls_expr.members,
                    &cls_expr.span,
                    &mut static_inits,
                );
                self.module.statements.extend(static_inits);
                let class_id = self
                    .classes
                    .get(&class_key)
                    .map_or(0, |layout| layout.class_id);
                self.expression_id(MirExpression::Literal(MirLiteral::Int(class_id)))
            }
            ast::ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                type_arguments,
            } => {
                if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                    if self.abort_controller_aliases.contains(&id.name) {
                        return self.expression_id(MirExpression::AbortControllerNew);
                    }
                    if self.promise_aliases.contains(&id.name) {
                        let executor = if let Some(ast::CallArgument::Expression(arg)) =
                            arguments.first()
                        {
                            self.lower_expression(arg)
                        } else if let Some(closure) = trailing_closure {
                            let mut nested = Vec::new();
                            let clos = self.lower_arrow_function_inner(closure, true, &mut nested);
                            self.module.statements.extend(nested);
                            clos
                        } else {
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                        };
                        return self.expression_id(MirExpression::PromiseNew { executor });
                    }
                    let canonical = self
                        .stdlib_aliases
                        .get(&id.name)
                        .cloned()
                        .unwrap_or_else(|| id.name.clone());
                    if Self::stdlib_constructor_kind(&canonical).is_some() {
                        if let Some(mut args) = self.lower_stdlib_args(arguments) {
                            let sk = Self::stdlib_constructor_kind(&canonical);
                            let mut op = canonical.clone();
                            if let Some(StdKind::TypedArray(code)) = sk {
                                if let Some(first) = args.first().copied() {
                                    if matches!(
                                        self.stdlib_expr_kinds.get(&first.0).copied(),
                                        Some(StdKind::ArrayBuffer)
                                    ) {
                                        op.push_str("_frombuf");
                                    } else if self.infer_expr_value_kind(first)
                                        == MirValueKind::Array
                                    {
                                        if code >= 7
                                            && self.array_element_kind_of(first)
                                                == MirValueKind::Float
                                        {
                                            op.push_str("_fromarrf");
                                        } else {
                                            op.push_str("_fromarr");
                                        }
                                    } else {
                                        op.push_str("_len");
                                    }
                                } else {
                                    op.push_str("_len");
                                }
                            }
                            if op == "Map" || op == "Set" {
                                let shape = self.iterable_shape_words(args.first().copied());
                                for word in shape {
                                    let literal = self.expression_id(MirExpression::Literal(
                                        MirLiteral::Int(word),
                                    ));
                                    args.push(literal);
                                }
                            }
                            return self.stdlib_make_call(op, args, MirValueKind::Unknown, sk);
                        }
                    }
                }
                let class_key = self
                    .resolve_qualified_name(callee)
                    .filter(|k| self.classes.contains_key(k));
                let Some(class_key) = class_key else {
                    self.diagnose(&expression.span, "`new` 未知类构造");
                    return self.expression_id(MirExpression::Missing);
                };
                self.lower_new_object_for_class(
                    &class_key,
                    arguments,
                    trailing_closure.as_deref(),
                    type_arguments,
                )
            }
            ast::ExpressionKind::InstanceOf { value, type_node } => {
                let val = self.lower_expression(value);
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let layout = self.classes[&class_key].clone();
                    let needs_desc = !layout.type_params.is_empty()
                        || matches!(&type_node.kind, ast::TypeNodeKind::Named { arguments, .. } if !arguments.is_empty());
                    if !needs_desc {
                        self.expression_id(MirExpression::InstanceOf {
                            value: val,
                            target_class_id: layout.class_id,
                        })
                    } else if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                    } else {
                        self.expression_id(MirExpression::InstanceOf {
                            value: val,
                            target_class_id: layout.class_id,
                        })
                    }
                } else if self
                    .resolve_type_node_interface_id(type_node, self.namespace_prefix.as_deref())
                    .is_some()
                    || matches!(
                        &type_node.kind,
                        ast::TypeNodeKind::Union(_) | ast::TypeNodeKind::Intersection(_)
                    )
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                    } else {
                        self.diagnose(&expression.span, "`instanceof` 未知目标类型");
                        self.expression_id(MirExpression::Literal(MirLiteral::Boolean(false)))
                    }
                } else if let Some(target) = self.type_desc_expr_for_node(type_node) {
                    self.expression_id(MirExpression::InstanceOfDesc { value: val, target })
                } else {
                    self.diagnose(&expression.span, "`instanceof` 未知目标类型");
                    self.expression_id(MirExpression::Literal(MirLiteral::Boolean(false)))
                }
            }
            ast::ExpressionKind::Parenthesized(inner) => self.lower_expression(inner),
            ast::ExpressionKind::As {
                expression,
                type_node,
            } => {
                let value = self.lower_expression(expression);
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let layout = self.classes[&class_key].clone();
                    let has_generic_args = matches!(&type_node.kind, ast::TypeNodeKind::Named { arguments, .. } if !arguments.is_empty());
                    if layout.type_params.is_empty() && !has_generic_args {
                        return self.expression_id(MirExpression::AsCast {
                            value,
                            target_class_id: Some(layout.class_id),
                            target_kind: None,
                            known_kind: MirValueKind::Unknown,
                        });
                    }
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                if self
                    .resolve_type_node_interface_id(type_node, self.namespace_prefix.as_deref())
                    .is_some()
                    || matches!(
                        &type_node.kind,
                        ast::TypeNodeKind::Union(_) | ast::TypeNodeKind::Intersection(_)
                    )
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                if primitive_kind_from_type_node(type_node) != Some(MirValueKind::Unknown)
                    && primitive_kind_from_type_node(type_node).is_none()
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        return self.expression_id(MirExpression::AsCastDesc { value, target });
                    }
                }
                let target_kind = primitive_kind_from_type_node(type_node);
                let known_kind = self.infer_expr_value_kind(value);
                self.expression_id(MirExpression::AsCast {
                    value,
                    target_class_id: None,
                    target_kind,
                    known_kind,
                })
            }
            ast::ExpressionKind::Arrow(arrow) => {
                let mut nested = Vec::new();
                let reference = self.lower_arrow_function(arrow, &mut nested);
                self.module.statements.extend(nested);
                reference
            }
            ast::ExpressionKind::Function(function) => {
                let mut nested = Vec::new();
                let reference = self.lower_function_expression(function, &mut nested);
                self.module.statements.extend(nested);
                reference
            }
            ast::ExpressionKind::Unary { operator, operand } => {
                let lowered_operand = self.lower_expression(operand);
                if let Some(cls_name) = self.expr_class_name(lowered_operand) {
                    let proto_method = match operator {
                        UnaryOperator::Negate => "negate",
                        UnaryOperator::Positive => "positive",
                        UnaryOperator::Not => "not",
                        UnaryOperator::BitwiseNot => "bitwiseNot",
                    };
                    if let Some(&(vslot, _, ret_kind, ref ret_cls)) = self
                        .classes
                        .get(&cls_name)
                        .and_then(|c| c.methods.get(proto_method))
                    {
                        let ret_cls = ret_cls.clone();
                        return self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: lowered_operand,
                                vtable_slot: vslot,
                                args: Vec::new(),
                            },
                            ret_kind,
                            ret_cls,
                        );
                    }
                }
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand: lowered_operand,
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
                if !matches!(op, "&&" | "||" | "??") {
                    if let Some(cls_name) = self.expr_class_name(left) {
                        if let Some(proto_expr) =
                            self.try_lower_operator_overload(&cls_name, op, left, right)
                        {
                            return proto_expr;
                        }
                    }
                }
                if matches!(op, "&&" | "||" | "??") {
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
                let op = match operator {
                    ast::UpdateOperator::Increment => "++",
                    ast::UpdateOperator::Decrement => "--",
                };
                if let ast::ExpressionKind::Member {
                    object,
                    property,
                    optional: false,
                } = &operand.kind
                {
                    if let Some(qual) = self.resolve_qualified_name(operand) {
                        if self.globals.contains(&qual) {
                            let local_ref = self.expression_id(MirExpression::Local { name: qual });
                            return self.expression_id(MirExpression::Update {
                                op: op.to_owned(),
                                prefix: *prefix,
                                operand: local_ref,
                            });
                        }
                    }
                    let obj = self.lower_expression(object);
                    if let Some(cls_name) = self.expr_class_name(obj) {
                        if let Some(&slot) = self
                            .classes
                            .get(&cls_name)
                            .and_then(|c| c.fields.get(&property.name))
                        {
                            return self.expression_id(MirExpression::UpdateField {
                                object: obj,
                                offset: 2 + slot,
                                op: op.to_owned(),
                                prefix: *prefix,
                            });
                        }
                    }
                }
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &operand.kind
                {
                    let obj = self.lower_expression(object);
                    let idx = self.lower_expression(index);
                    let kind = self.index_element_kind(obj);
                    return self.expression_id(MirExpression::UpdateIndex {
                        object: obj,
                        index: idx,
                        op: op.to_owned(),
                        prefix: *prefix,
                        kind,
                    });
                }
                if !matches!(operand.kind, ast::ExpressionKind::Identifier(_)) {
                    self.diagnose(&operand.span, "自增/自减的非标识符操作数");
                    return self.expression_id(MirExpression::Missing);
                }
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
                // Static setter / instance field / instance setter assignment
                if let ast::ExpressionKind::Member {
                    object,
                    property,
                    optional: false,
                } = &target.kind
                {
                    if let Some(cls_key) = self
                        .resolve_qualified_name(object)
                        .filter(|k| self.classes.contains_key(k))
                    {
                        if let Some(setter_fn) = self.classes[&cls_key]
                            .static_setters
                            .get(&property.name)
                            .cloned()
                        {
                            let rhs = self.lower_expression(value);
                            let callee =
                                self.expression_id(MirExpression::Local { name: setter_fn });
                            return self.expression_id(MirExpression::Call {
                                callee,
                                args: vec![rhs],
                            });
                        }
                        if let Some(global_sym) = self.classes[&cls_key]
                            .static_fields
                            .get(&property.name)
                            .cloned()
                        {
                            let op = match operator {
                                AssignmentOperator::Assign => None,
                                other => Some(compound_assignment_operator_text(*other).to_owned()),
                            };
                            let rhs = self.lower_expression(value);
                            return self.expression_id(MirExpression::Assign {
                                target: global_sym,
                                op,
                                value: rhs,
                            });
                        }
                    }
                    if self.resolve_qualified_name(target).is_none() {
                        let obj = self.lower_expression(object);
                        if matches!(
                            self.stdlib_expr_kinds.get(&obj.0).copied(),
                            Some(StdKind::Error)
                        ) {
                            let offset = match property.name.as_str() {
                                "message" => Some(2usize),
                                "name" => Some(3usize),
                                "cause" => Some(4usize),
                                "stack" => Some(5usize),
                                _ => None,
                            };
                            if let Some(offset) = offset {
                                let rhs = match operator {
                                    AssignmentOperator::Assign => self.lower_expression(value),
                                    other => {
                                        let cur = self.expression_id(MirExpression::HeapLoad {
                                            object: obj,
                                            offset,
                                        });
                                        let r = self.lower_expression(value);
                                        let bin_op = compound_assignment_operator_text(*other);
                                        self.expression_id(MirExpression::Binary {
                                            op: bin_op.to_owned(),
                                            left: cur,
                                            right: r,
                                        })
                                    }
                                };
                                return self.expression_id(MirExpression::HeapStore {
                                    object: obj,
                                    offset,
                                    value: rhs,
                                });
                            }
                        }
                        if let Some(cls_name) = self.expr_class_name(obj) {
                            let layout = self.classes.get(&cls_name).cloned();
                            if let Some(layout) = layout {
                                if let Some(&set_slot) = layout.setters.get(&property.name) {
                                    let rhs = match operator {
                                        AssignmentOperator::Assign => self.lower_expression(value),
                                        other => {
                                            let cur = self.lower_expression(target);
                                            let r = self.lower_expression(value);
                                            let bin_op = compound_assignment_operator_text(*other);
                                            self.expression_id(MirExpression::Binary {
                                                op: bin_op.to_owned(),
                                                left: cur,
                                                right: r,
                                            })
                                        }
                                    };
                                    return self.expression_id(MirExpression::VirtualCall {
                                        object: obj,
                                        vtable_slot: set_slot,
                                        args: vec![MirCallArg::Value(rhs)],
                                    });
                                }
                                if let Some(&slot) = layout.fields.get(&property.name) {
                                    let rhs = match operator {
                                        AssignmentOperator::Assign => self.lower_expression(value),
                                        other => {
                                            let fkind = layout
                                                .field_kinds
                                                .get(&property.name)
                                                .copied()
                                                .unwrap_or(MirValueKind::Unknown);
                                            let cur = self.expression_id_with_meta(
                                                MirExpression::HeapLoad {
                                                    object: obj,
                                                    offset: 2 + slot,
                                                },
                                                fkind,
                                                layout.field_classes.get(&property.name).cloned(),
                                            );
                                            let r = self.lower_expression(value);
                                            let bin_op = compound_assignment_operator_text(*other);
                                            self.expression_id(MirExpression::Binary {
                                                op: bin_op.to_owned(),
                                                left: cur,
                                                right: r,
                                            })
                                        }
                                    };
                                    return self.expression_id(MirExpression::HeapStore {
                                        object: obj,
                                        offset: 2 + slot,
                                        value: rhs,
                                    });
                                }
                            }
                        }
                    }
                }
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &target.kind
                {
                    if matches!(operator, AssignmentOperator::Assign) {
                        let lowered_obj = self.lower_expression(object);
                        let lowered_idx = self.lower_expression(index);
                        let lowered_val = self.lower_expression(value);
                        if let Some(StdKind::TypedArray(_)) =
                            self.stdlib_expr_kinds.get(&lowered_obj.0).copied()
                        {
                            let vk = self.infer_expr_value_kind(lowered_val);
                            return self.stdlib_make_call(
                                "ta_set".to_owned(),
                                vec![lowered_obj, lowered_idx, lowered_val],
                                vk,
                                None,
                            );
                        }
                        if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                            if let Some(&(vslot, _, _, _)) = self
                                .classes
                                .get(&cls_name)
                                .and_then(|c| c.methods.get("set"))
                            {
                                return self.expression_id(MirExpression::VirtualCall {
                                    object: lowered_obj,
                                    vtable_slot: vslot,
                                    args: vec![
                                        MirCallArg::Value(lowered_idx),
                                        MirCallArg::Value(lowered_val),
                                    ],
                                });
                            }
                        }
                        let tuple = self.expression_id(MirExpression::ArrayLiteral {
                            element_kinds: vec![
                                self.infer_expr_value_kind(lowered_obj),
                                self.infer_expr_value_kind(lowered_idx),
                                self.infer_expr_value_kind(lowered_val),
                            ],
                            elements: vec![lowered_obj, lowered_idx, lowered_val],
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
                    _ => {
                        self.diagnose(&target.span, "该赋值目标");
                        return self.expression_id(MirExpression::Missing);
                    }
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
                if !*optional {
                    if let Some(std_id) = self.lower_stdlib_call(
                        callee,
                        arguments,
                        trailing_closure.is_some(),
                        *optional,
                    ) {
                        return std_id;
                    }
                }
                // `setTimeout` / `clearTimeout` runtime intrinsics.
                if !*optional {
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        if self.timeout_aliases.contains(&id.name) {
                            let mut exprs = Vec::new();
                            for argument in arguments {
                                if let ast::CallArgument::Expression(arg) = argument {
                                    exprs.push(self.lower_expression(arg));
                                }
                            }
                            let callback = exprs.first().copied().unwrap_or_else(|| {
                                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                            });
                            let delay = exprs.get(1).copied();
                            let extra = if exprs.len() > 2 {
                                exprs[2..].to_vec()
                            } else {
                                Vec::new()
                            };
                            return self.expression_id_with_meta(
                                MirExpression::SetTimeout {
                                    callback,
                                    delay,
                                    args: extra,
                                },
                                MirValueKind::Int,
                                None,
                            );
                        }
                        if self.clear_timeout_aliases.contains(&id.name) {
                            let handle = arguments.first().and_then(|arg| match arg {
                                ast::CallArgument::Expression(e) => Some(self.lower_expression(e)),
                                _ => None,
                            });
                            return self.expression_id(MirExpression::ClearTimeout { handle });
                        }
                    }
                    if let ast::ExpressionKind::Member {
                        object, property, ..
                    } = &callee.kind
                    {
                        if let ast::ExpressionKind::Identifier(id) = &object.kind {
                            if self.abort_signal_aliases.contains(&id.name)
                                && property.name == "abort"
                            {
                                let reason = arguments.first().and_then(|arg| match arg {
                                    ast::CallArgument::Expression(e) => {
                                        Some(self.lower_expression(e))
                                    }
                                    _ => None,
                                });
                                return self
                                    .expression_id(MirExpression::AbortSignalAbort { reason });
                            }
                        }
                    }
                }
                // `super(args...)` constructor call inside derived class constructor.
                if !*optional && matches!(callee.kind, ast::ExpressionKind::Super) {
                    if let Some(parent_ctor) = self
                        .current_class
                        .as_deref()
                        .and_then(|c| self.classes.get(c))
                        .and_then(|l| l.parent_name.as_deref())
                        .and_then(|p| self.classes.get(p))
                        .map(|p| p.ctor_fn.clone())
                    {
                        let this_ref = self.expression_id(MirExpression::Local {
                            name: "$this".to_owned(),
                        });
                        let mut args = vec![MirCallArg::Value(this_ref)];
                        let mut has_spread = false;
                        for argument in arguments {
                            match argument {
                                ast::CallArgument::Expression(arg) => {
                                    args.push(MirCallArg::Value(self.lower_expression(arg)));
                                }
                                ast::CallArgument::Spread(spread) => {
                                    has_spread = true;
                                    args.push(MirCallArg::Spread(
                                        self.lower_expression(&spread.argument),
                                    ));
                                }
                            }
                        }
                        let ctor_callee =
                            self.expression_id(MirExpression::Local { name: parent_ctor });
                        if has_spread {
                            return self.expression_id(MirExpression::SpreadCall {
                                callee: ctor_callee,
                                args,
                            });
                        }
                        let args = args
                            .into_iter()
                            .map(|a| match a {
                                MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                            })
                            .collect();
                        return self.expression_id(MirExpression::Call {
                            callee: ctor_callee,
                            args,
                        });
                    }
                }

                if !*optional {
                    if let Some(class_key) = self
                        .resolve_qualified_name(callee)
                        .filter(|k| self.classes.contains_key(k))
                    {
                        return self.lower_new_object_for_class(
                            &class_key,
                            arguments,
                            trailing_closure.as_deref(),
                            type_arguments,
                        );
                    }
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let gen_key = self.qual_name(&id.name);
                        if let Some(gen_class) = self.generator_classes.get(&gen_key).cloned() {
                            let mut call_args = Vec::with_capacity(arguments.len());
                            for arg in arguments {
                                match arg {
                                    ast::CallArgument::Expression(e) => {
                                        call_args.push(MirCallArg::Value(self.lower_expression(e)));
                                    }
                                    ast::CallArgument::Spread(s) => {
                                        call_args.push(MirCallArg::Spread(
                                            self.lower_expression(&s.argument),
                                        ));
                                    }
                                }
                            }
                            if let Some(layout) = self.classes.get(&gen_class).cloned() {
                                return self.expression_id_with_meta(
                                    MirExpression::NewObject {
                                        class_id: layout.class_id,
                                        class_name: layout.name.clone(),
                                        field_count: layout.fields.len(),
                                        ctor_fn: layout.ctor_fn,
                                        args: call_args,
                                        type_descs: Vec::new(),
                                    },
                                    MirValueKind::Unknown,
                                    Some(layout.name),
                                );
                            }
                        }
                    }
                }

                // `super.method(args...)` static dispatch to parent class method.
                if !*optional {
                    if let ast::ExpressionKind::Member {
                        object,
                        property,
                        optional: false,
                    } = &callee.kind
                    {
                        if let ast::ExpressionKind::Identifier(id) = &object.kind {
                            if self.promise_aliases.contains(&id.name) {
                                if property.name == "resolve" {
                                    let val = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    return self.expression_id(MirExpression::PromiseResolve {
                                        value: val,
                                    });
                                }
                                if property.name == "reject" {
                                    let reason = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    return self
                                        .expression_id(MirExpression::PromiseReject { reason });
                                }
                                if property.name == "withResolvers" {
                                    return self.expression_id(MirExpression::PromiseWithResolvers);
                                }
                                if property.name == "try" {
                                    let mut call_args = Vec::new();
                                    let mut has_spread = false;
                                    for argument in arguments {
                                        match argument {
                                            ast::CallArgument::Expression(arg) => {
                                                call_args.push(self.lower_expression(arg));
                                            }
                                            ast::CallArgument::Spread(_) => {
                                                has_spread = true;
                                                break;
                                            }
                                        }
                                    }
                                    if !has_spread {
                                        if call_args.is_empty() {
                                            call_args.push(self.expression_id(
                                                MirExpression::Literal(MirLiteral::Undefined),
                                            ));
                                        }
                                        return self.stdlib_make_call(
                                            "Promise_try".to_owned(),
                                            call_args,
                                            MirValueKind::Unknown,
                                            None,
                                        );
                                    }
                                }
                                if matches!(
                                    property.name.as_str(),
                                    "all" | "race" | "allSettled" | "any"
                                ) {
                                    let values = match arguments.first() {
                                        Some(ast::CallArgument::Expression(e)) => {
                                            self.lower_expression(e)
                                        }
                                        _ => self.expression_id(MirExpression::Literal(
                                            MirLiteral::Undefined,
                                        )),
                                    };
                                    let iterable_plan = self.iterable_plan(values);
                                    let kind = match property.name.as_str() {
                                        "all" => MirPromiseCombinator::All,
                                        "race" => MirPromiseCombinator::Race,
                                        "allSettled" => MirPromiseCombinator::AllSettled,
                                        _ => MirPromiseCombinator::Any,
                                    };
                                    return self.expression_id(MirExpression::PromiseCombinator {
                                        kind,
                                        values,
                                        iterable_plan,
                                    });
                                }
                            }
                        }
                        if matches!(object.kind, ast::ExpressionKind::Super) {
                            if let Some((_, parent_fn, ret_kind, ret_cls)) = self
                                .current_class
                                .as_deref()
                                .and_then(|c| self.classes.get(c))
                                .and_then(|l| l.parent_name.as_deref())
                                .and_then(|p| self.classes.get(p))
                                .and_then(|p| p.methods.get(&property.name))
                                .cloned()
                            {
                                let this_ref = self.expression_id(MirExpression::Local {
                                    name: "$this".to_owned(),
                                });
                                let mut args = vec![this_ref];
                                for argument in arguments {
                                    if let ast::CallArgument::Expression(arg) = argument {
                                        args.push(self.lower_expression(arg));
                                    }
                                }
                                let fn_callee =
                                    self.expression_id(MirExpression::Local { name: parent_fn });
                                return self.expression_id_with_meta(
                                    MirExpression::Call {
                                        callee: fn_callee,
                                        args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                        }

                        // Tagged enum variant construction: `EnumName.Variant(args...)`.
                        if trailing_closure.is_none() {
                            if let Some(enum_key) = self.resolve_qualified_name(object) {
                                if let Some(&(tag, _arity)) = self
                                    .tagged_enums
                                    .get(&enum_key)
                                    .and_then(|variants| variants.get(&property.name))
                                {
                                    let mut fields = Vec::with_capacity(arguments.len());
                                    let mut segments = Vec::with_capacity(arguments.len());
                                    let mut has_spread = false;
                                    for argument in arguments {
                                        match argument {
                                            ast::CallArgument::Expression(arg) => {
                                                let id = self.lower_expression(arg);
                                                fields.push(id);
                                                segments.push(MirArraySegment::Value(id));
                                            }
                                            ast::CallArgument::Spread(spread) => {
                                                has_spread = true;
                                                let id = self.lower_expression(&spread.argument);
                                                segments.push(MirArraySegment::Spread(id));
                                            }
                                        }
                                    }
                                    if has_spread {
                                        return self.expression_id(
                                            MirExpression::TaggedEnumSpread { tag, segments },
                                        );
                                    }
                                    return self
                                        .expression_id(MirExpression::TaggedEnum { tag, fields });
                                }
                                // Static class method call: `ClassName.staticMethod(args...)`.
                                if let Some(static_fn) = self
                                    .classes
                                    .get(&enum_key)
                                    .and_then(|c| c.static_methods.get(&property.name))
                                    .cloned()
                                {
                                    let ret_kind = self
                                        .function_return_kinds
                                        .get(&static_fn)
                                        .copied()
                                        .unwrap_or(MirValueKind::Unknown);
                                    let ret_cls =
                                        self.function_return_classes.get(&static_fn).cloned();
                                    let mut call_args = Vec::new();
                                    let mut has_spread = false;
                                    for arg in arguments {
                                        match arg {
                                            ast::CallArgument::Expression(e) => {
                                                call_args.push(MirCallArg::Value(
                                                    self.lower_expression(e),
                                                ));
                                            }
                                            ast::CallArgument::Spread(s) => {
                                                has_spread = true;
                                                call_args.push(MirCallArg::Spread(
                                                    self.lower_expression(&s.argument),
                                                ));
                                            }
                                        }
                                    }
                                    let fn_callee = self
                                        .expression_id(MirExpression::Local { name: static_fn });
                                    if has_spread {
                                        return self.expression_id_with_meta(
                                            MirExpression::SpreadCall {
                                                callee: fn_callee,
                                                args: call_args,
                                            },
                                            ret_kind,
                                            ret_cls,
                                        );
                                    }
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    return self.expression_id_with_meta(
                                        MirExpression::Call {
                                            callee: fn_callee,
                                            args,
                                        },
                                        ret_kind,
                                        ret_cls,
                                    );
                                }
                            }
                        }

                        // Instance virtual method call: `obj.method(args...)`.
                        if self.resolve_qualified_name(object).is_none() {
                            let obj_expr = self.lower_expression(object);
                            let cls_name = self.expr_class_name(obj_expr);
                            let method_dispatch = if let Some(ref cls_name) = cls_name {
                                self.classes
                                    .get(cls_name)
                                    .and_then(|c| c.methods.get(&property.name))
                                    .map(|&(vslot, _, ret_kind, ref ret_cls)| {
                                        (vslot, ret_kind, ret_cls.clone())
                                    })
                            } else if let Some(iface_key) = self.expr_interface_name(obj_expr) {
                                self.interface_method_slot(&iface_key, &property.name)
                            } else {
                                None
                            };
                            if let Some((vslot, ret_kind, ret_cls)) = method_dispatch {
                                let mut call_args = Vec::with_capacity(
                                    arguments.len() + usize::from(trailing_closure.is_some()),
                                );
                                for argument in arguments {
                                    match argument {
                                        ast::CallArgument::Expression(arg) => {
                                            call_args.push(MirCallArg::Value(
                                                self.lower_expression(arg),
                                            ));
                                        }
                                        ast::CallArgument::Spread(spread) => {
                                            call_args.push(MirCallArg::Spread(
                                                self.lower_expression(&spread.argument),
                                            ));
                                        }
                                    }
                                }
                                if let Some(closure) = trailing_closure {
                                    let mut nested = Vec::new();
                                    let clos_expr =
                                        self.lower_arrow_function_inner(closure, true, &mut nested);
                                    self.module.statements.extend(nested);
                                    call_args.push(MirCallArg::Value(clos_expr));
                                }
                                return self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: obj_expr,
                                        vtable_slot: vslot,
                                        args: call_args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                            if let Some(cls_name) = cls_name {
                                // If the member is a field holding a closure, load it and call it.
                                if let Some(&slot) = self
                                    .classes
                                    .get(&cls_name)
                                    .and_then(|c| c.fields.get(&property.name))
                                {
                                    let clos_expr = self.expression_id(MirExpression::HeapLoad {
                                        object: obj_expr,
                                        offset: 2 + slot,
                                    });
                                    let mut call_args = Vec::new();
                                    let mut has_spread = false;
                                    for argument in arguments {
                                        match argument {
                                            ast::CallArgument::Expression(arg) => {
                                                call_args.push(MirCallArg::Value(
                                                    self.lower_expression(arg),
                                                ));
                                            }
                                            ast::CallArgument::Spread(spread) => {
                                                has_spread = true;
                                                call_args.push(MirCallArg::Spread(
                                                    self.lower_expression(&spread.argument),
                                                ));
                                            }
                                        }
                                    }
                                    if has_spread {
                                        return self.expression_id(MirExpression::SpreadCall {
                                            callee: clos_expr,
                                            args: call_args,
                                        });
                                    }
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    return self.expression_id(MirExpression::Call {
                                        callee: clos_expr,
                                        args,
                                    });
                                }
                            }
                            if matches!(
                                property.name.as_str(),
                                "then"
                                    | "catch"
                                    | "finally"
                                    | "abort"
                                    | "dispose"
                                    | "throwIfAborted"
                                    | "resolve"
                                    | "reject"
                            ) {
                                let mut call_args = Vec::new();
                                let mut has_spread = false;
                                for argument in arguments {
                                    match argument {
                                        ast::CallArgument::Expression(arg) => {
                                            call_args.push(MirCallArg::Value(
                                                self.lower_expression(arg),
                                            ));
                                        }
                                        ast::CallArgument::Spread(spread) => {
                                            has_spread = true;
                                            call_args.push(MirCallArg::Spread(
                                                self.lower_expression(&spread.argument),
                                            ));
                                        }
                                    }
                                }
                                if let Some(closure) = trailing_closure {
                                    let mut nested = Vec::new();
                                    let clos_expr =
                                        self.lower_arrow_function_inner(closure, true, &mut nested);
                                    self.module.statements.extend(nested);
                                    call_args.push(MirCallArg::Value(clos_expr));
                                }
                                if !has_spread {
                                    let args = call_args
                                        .into_iter()
                                        .map(|a| match a {
                                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                                        })
                                        .collect();
                                    let member = self.expression_id(MirExpression::Member {
                                        object: obj_expr,
                                        property: property.name.clone(),
                                    });
                                    return self.expression_id_with_meta(
                                        MirExpression::Call {
                                            callee: member,
                                            args,
                                        },
                                        MirValueKind::Unknown,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                }

                // Generic function call: pass hidden type descriptor arguments.
                if !*optional && trailing_closure.is_none() {
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let fn_key = self.qual_name(&id.name);
                        if self
                            .function_type_params
                            .get(&fn_key)
                            .is_some_and(|tps| !tps.is_empty())
                        {
                            let mut args = Vec::new();
                            let mut has_spread = false;
                            for argument in arguments {
                                match argument {
                                    ast::CallArgument::Expression(arg) => {
                                        args.push(self.lower_expression(arg));
                                    }
                                    ast::CallArgument::Spread(spread) => {
                                        has_spread = true;
                                        args.push(self.lower_expression(&spread.argument));
                                    }
                                }
                            }
                            if !has_spread {
                                let type_params = self
                                    .function_type_params
                                    .get(&fn_key)
                                    .cloned()
                                    .unwrap_or_default();
                                let param_types = self
                                    .function_param_types
                                    .get(&fn_key)
                                    .cloned()
                                    .unwrap_or_default();
                                let mut type_args = Vec::new();
                                for (idx, tp) in type_params.iter().enumerate() {
                                    if let Some(ty) = type_arguments.get(idx) {
                                        if let Some(expr) = self.type_desc_expr_for_node(ty) {
                                            type_args.push(expr);
                                            continue;
                                        }
                                    }
                                    let inferred = param_types
                                        .iter()
                                        .position(|pty| {
                                            pty.as_ref().is_some_and(|t| type_node_is_named(t, tp))
                                        })
                                        .and_then(|pos| args.get(pos).copied())
                                        .or_else(|| args.first().copied())
                                        .map(|arg| self.infer_type_desc_expr(arg));
                                    let expr = inferred.unwrap_or_else(|| {
                                        let index = self.push_type_desc(MirTypeDesc::Primitive(9));
                                        self.expression_id(MirExpression::TypeDesc(index))
                                    });
                                    type_args.push(expr);
                                }
                                let callee_expr = self.expression_id(MirExpression::Local {
                                    name: fn_key.clone(),
                                });
                                let ret_kind = self
                                    .function_return_kinds
                                    .get(&fn_key)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let ret_cls = self.function_return_classes.get(&fn_key).cloned();
                                return self.expression_id_with_meta(
                                    MirExpression::GenericCall {
                                        callee: callee_expr,
                                        args,
                                        type_args,
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                        }
                    }
                }

                let mut lowered_callee = self.lower_expression(callee);
                let mut has_spread = false;
                let mut call_args =
                    Vec::with_capacity(arguments.len() + usize::from(trailing_closure.is_some()));
                for argument in arguments {
                    match argument {
                        ast::CallArgument::Expression(arg) => {
                            call_args.push(MirCallArg::Value(self.lower_expression(arg)));
                        }
                        ast::CallArgument::Spread(spread) => {
                            has_spread = true;
                            call_args
                                .push(MirCallArg::Spread(self.lower_expression(&spread.argument)));
                        }
                    }
                }
                if let Some(closure) = trailing_closure {
                    let mut nested = Vec::new();
                    let clos_expr = self.lower_arrow_function_inner(closure, true, &mut nested);
                    self.module.statements.extend(nested);
                    call_args.push(MirCallArg::Value(clos_expr));
                }
                if !*optional && !has_spread {
                    if let ast::ExpressionKind::Identifier(id) = &callee.kind {
                        let args = call_args
                            .iter()
                            .map(|arg| match arg {
                                MirCallArg::Value(id) | MirCallArg::Spread(id) => *id,
                            })
                            .collect::<Vec<_>>();
                        if let Some(symbol) = self.select_overload_symbol(&id.name, &args) {
                            lowered_callee =
                                self.expression_id(MirExpression::Local { name: symbol });
                        }
                    }
                }

                if *optional {
                    self.expression_id(MirExpression::OptionalCall {
                        callee: lowered_callee,
                        args: call_args,
                    })
                } else if has_spread {
                    self.expression_id(MirExpression::SpreadCall {
                        callee: lowered_callee,
                        args: call_args,
                    })
                } else {
                    let args = call_args
                        .into_iter()
                        .map(|arg| match arg {
                            MirCallArg::Value(id) | MirCallArg::Spread(id) => id,
                        })
                        .collect();
                    self.expression_id(MirExpression::Call {
                        callee: lowered_callee,
                        args,
                    })
                }
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if !*optional {
                    if let Some(parent_key) = self.resolve_qualified_name(object) {
                        if let Some(lit) = self
                            .const_enums
                            .get(&parent_key)
                            .and_then(|members| members.get(&property.name))
                            .cloned()
                        {
                            return self.expression_id(MirExpression::Literal(lit));
                        }
                        if let Some(cls) = self.classes.get(&parent_key).cloned() {
                            if let Some(getter_fn) = cls.static_getters.get(&property.name) {
                                let ret_kind = self
                                    .function_return_kinds
                                    .get(getter_fn)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let ret_cls = self.function_return_classes.get(getter_fn).cloned();
                                let callee = self.expression_id(MirExpression::Local {
                                    name: getter_fn.clone(),
                                });
                                return self.expression_id_with_meta(
                                    MirExpression::Call {
                                        callee,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    ret_cls,
                                );
                            }
                            if let Some(global_sym) = cls.static_fields.get(&property.name) {
                                let kind = self
                                    .local_value_kinds
                                    .get(global_sym)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                return self.expression_id_with_meta(
                                    MirExpression::Local {
                                        name: global_sym.clone(),
                                    },
                                    kind,
                                    None,
                                );
                            }
                        }
                        if let Some(qual_sym) = self
                            .namespaces
                            .get(&parent_key)
                            .and_then(|members| members.get(&property.name))
                            .cloned()
                        {
                            return self.expression_id(MirExpression::Local { name: qual_sym });
                        }
                    }
                }
                if !*optional {
                    if let Some(std_member) =
                        self.lower_stdlib_member(expression, object, &property.name)
                    {
                        return std_member;
                    }
                }
                let lowered_obj = self.lower_expression(object);
                if *optional {
                    if let Some(sk) = self.stdlib_expr_kinds.get(&lowered_obj.0).copied() {
                        if let Some((op, kind, res_std)) =
                            Self::std_member_op(sk, property.name.as_str())
                        {
                            let undefined =
                                self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                            let condition = self.expression_id(MirExpression::Binary {
                                op: "!=".to_owned(),
                                left: lowered_obj,
                                right: undefined,
                            });
                            let when_true = self.stdlib_make_call(
                                op.to_owned(),
                                vec![lowered_obj],
                                kind,
                                res_std,
                            );
                            return self.expression_id_with_meta(
                                MirExpression::Conditional {
                                    condition,
                                    when_true,
                                    when_false: undefined,
                                },
                                kind,
                                None,
                            );
                        }
                    }
                }
                if !*optional {
                    if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                        if let Some(layout) = self.classes.get(&cls_name).cloned() {
                            if let Some(&(get_slot, ret_kind, ref ret_cls)) =
                                layout.getters.get(&property.name)
                            {
                                return self.expression_id_with_meta(
                                    MirExpression::VirtualCall {
                                        object: lowered_obj,
                                        vtable_slot: get_slot,
                                        args: Vec::new(),
                                    },
                                    ret_kind,
                                    ret_cls.clone(),
                                );
                            }
                            if let Some(&slot) = layout.fields.get(&property.name) {
                                let fkind = layout
                                    .field_kinds
                                    .get(&property.name)
                                    .copied()
                                    .unwrap_or(MirValueKind::Unknown);
                                let fcls = layout.field_classes.get(&property.name).cloned();
                                return self.expression_id_with_meta(
                                    MirExpression::HeapLoad {
                                        object: lowered_obj,
                                        offset: 2 + slot,
                                    },
                                    fkind,
                                    fcls,
                                );
                            }
                        }
                    }
                }
                let property = property.name.clone();
                if *optional {
                    self.expression_id(MirExpression::OptionalMember {
                        object: lowered_obj,
                        property,
                    })
                } else {
                    self.expression_id(MirExpression::Member {
                        object: lowered_obj,
                        property,
                    })
                }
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
                let lowered_obj = self.lower_expression(object);
                let lowered_idx = self.lower_expression(index);
                if !*optional {
                    if let Some(StdKind::TypedArray(code)) =
                        self.stdlib_expr_kinds.get(&lowered_obj.0).copied()
                    {
                        let kind = if code >= 7 {
                            MirValueKind::Float
                        } else {
                            MirValueKind::Int
                        };
                        return self.stdlib_make_call(
                            "ta_get".to_owned(),
                            vec![lowered_obj, lowered_idx],
                            kind,
                            None,
                        );
                    }
                    if let Some(cls_name) = self.expr_class_name(lowered_obj) {
                        if let Some(&(vslot, _, ret_kind, ref ret_cls)) = self
                            .classes
                            .get(&cls_name)
                            .and_then(|c| c.methods.get("get"))
                        {
                            return self.expression_id_with_meta(
                                MirExpression::VirtualCall {
                                    object: lowered_obj,
                                    vtable_slot: vslot,
                                    args: vec![MirCallArg::Value(lowered_idx)],
                                },
                                ret_kind,
                                ret_cls.clone(),
                            );
                        }
                    }
                }
                if *optional {
                    self.expression_id(MirExpression::OptionalIndex {
                        object: lowered_obj,
                        index: lowered_idx,
                    })
                } else {
                    self.expression_id(MirExpression::Index {
                        object: lowered_obj,
                        index: lowered_idx,
                    })
                }
            }
            ast::ExpressionKind::ArrayLiteral(elements) => {
                let has_spread = elements
                    .iter()
                    .any(|e| matches!(e, ast::ArrayElement::Spread(_)));
                if has_spread {
                    let mut segments = Vec::with_capacity(elements.len());
                    for element in elements {
                        match element {
                            ast::ArrayElement::Expression(expr) => {
                                segments.push(MirArraySegment::Value(self.lower_expression(expr)));
                            }
                            ast::ArrayElement::Spread(spread) => {
                                segments.push(MirArraySegment::Spread(
                                    self.lower_expression(&spread.argument),
                                ));
                            }
                            ast::ArrayElement::Hole => {
                                let undef = self
                                    .expression_id(MirExpression::Literal(MirLiteral::Undefined));
                                segments.push(MirArraySegment::Value(undef));
                            }
                        }
                    }
                    self.expression_id(MirExpression::ArrayConcat { elements: segments })
                } else {
                    let mut lowered = Vec::with_capacity(elements.len());
                    let mut lowered_kinds = Vec::with_capacity(elements.len());
                    for element in elements {
                        match element {
                            ast::ArrayElement::Expression(expression) => {
                                let lowered_element = self.lower_expression(expression);
                                lowered_kinds.push(self.infer_expr_value_kind(lowered_element));
                                lowered.push(lowered_element);
                            }
                            ast::ArrayElement::Hole => {
                                let undef = self
                                    .expression_id(MirExpression::Literal(MirLiteral::Undefined));
                                lowered_kinds.push(MirValueKind::Undefined);
                                lowered.push(undef);
                            }
                            ast::ArrayElement::Spread(_) => unreachable!(),
                        }
                    }
                    self.expression_id(MirExpression::ArrayLiteral {
                        element_kinds: lowered_kinds,
                        elements: lowered,
                    })
                }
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
            ast::ExpressionKind::Await(inner) => {
                let lowered = self.lower_expression(inner);
                let awaited = self.expression_id(MirExpression::Await { operand: lowered });
                let kind = self.infer_expr_value_kind(awaited);
                self.expression_value_kinds[awaited.0] = kind;
                if let Some(std_kind) = self.stdlib_expr_kinds.get(&lowered.0).copied() {
                    self.stdlib_expr_kinds.insert(awaited.0, std_kind);
                }
                awaited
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
            let subject_ref = self.expression_id(MirExpression::Local {
                name: subject_name.clone(),
            });
            let (test, bindings) = self.lower_match_pattern(&arm.pattern, subject_ref);
            let arm_scope = self.locals.len();
            for (name, expr, iface) in &bindings {
                let kind = self.infer_expr_value_kind(*expr);
                let cls = self.expr_class_name(*expr);
                self.declare_local_with_kind(name.clone(), LocalKind::Mutable, kind);
                if cls.is_some() {
                    self.update_local_class_name(name, cls);
                }
                if let Some(iface_key) = iface {
                    self.update_local_interface_name(name, Some(iface_key.clone()));
                }
            }
            let guard = arm.guard.as_ref().map(|guard| self.lower_expression(guard));
            let body = self.lower_match_body(&arm.body);
            self.locals.truncate(arm_scope);
            arms.push(MirMatchArm {
                test,
                guard,
                bindings: bindings
                    .into_iter()
                    .map(|(name, expr, _)| (name, expr))
                    .collect(),
                body,
            });
        }
        self.expression_id(MirExpression::Match {
            subject,
            subject_name,
            arms,
        })
    }

    fn lower_match_body(&mut self, body: &ast::MatchArmBody) -> MirMatchBody {
        match body {
            ast::MatchArmBody::Expression(expression) => {
                if let ast::ExpressionKind::Yield(yield_expr) = &expression.kind {
                    if !yield_expr.delegate {
                        let value = match &yield_expr.argument {
                            Some(arg) => self.lower_expression(arg),
                            None => {
                                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
                            }
                        };
                        return MirMatchBody::Expr(value);
                    }
                }
                MirMatchBody::Expr(self.lower_expression(expression))
            }
            ast::MatchArmBody::Block(block) => {
                self.match_block_depth += 1;
                let stmts = self.lower_statements(&block.statements);
                self.match_block_depth -= 1;
                MirMatchBody::Block(stmts)
            }
        }
    }

    fn lower_match_pattern(
        &mut self,
        pattern: &ast::Pattern,
        subject: MirExprId,
    ) -> MatchPatternResult {
        match &pattern.kind {
            ast::PatternKind::Wildcard | ast::PatternKind::Hole => (None, Vec::new()),
            ast::PatternKind::Binding(identifier) => {
                (None, vec![(identifier.name.clone(), subject, None)])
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
            ast::PatternKind::FloatConstant(identifier) => match identifier.name.as_str() {
                "null" | "undefined" => {
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                    let test = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: subject,
                        right: zero,
                    });
                    (Some(test), Vec::new())
                }
                "NaN" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsNaN,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                "Infinity" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsPositiveInfinity,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                "-Infinity" => {
                    let test = self.expression_id(MirExpression::SpecialTest {
                        kind: MirSpecialTest::IsNegativeInfinity,
                        operand: subject,
                    });
                    (Some(test), Vec::new())
                }
                other => {
                    self.diagnose(&pattern.span, format!("特殊常量 `{other}` 模式"));
                    (None, Vec::new())
                }
            },
            ast::PatternKind::Or(alternatives) => {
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
            ast::PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                let enum_key = self.resolve_entity_name(name);
                if let Some(lit) = self
                    .const_enums
                    .get(&enum_key)
                    .and_then(|members| members.get(&member.name))
                    .cloned()
                {
                    let val = self.expression_id(MirExpression::Literal(lit));
                    let test = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: subject,
                        right: val,
                    });
                    return (Some(test), Vec::new());
                }
                if let Some(&(tag, _arity)) = self
                    .tagged_enums
                    .get(&enum_key)
                    .and_then(|variants| variants.get(&member.name))
                {
                    let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                    let non_null = self.expression_id(MirExpression::Binary {
                        op: "!=".to_owned(),
                        left: subject,
                        right: zero,
                    });
                    let tag_load = self.expression_id(MirExpression::HeapLoad {
                        object: subject,
                        offset: 0,
                    });
                    let expected_tag =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(tag)));
                    let tag_eq = self.expression_id(MirExpression::Binary {
                        op: "==".to_owned(),
                        left: tag_load,
                        right: expected_tag,
                    });
                    let mut combined = self.expression_id(MirExpression::ShortCircuit {
                        op: "&&".to_owned(),
                        left: non_null,
                        right: tag_eq,
                    });
                    let mut bindings = Vec::new();
                    if let Some(payload_pats) = payload {
                        for (idx, sub_pat) in payload_pats.iter().enumerate() {
                            let field_expr = self.expression_id(MirExpression::HeapLoad {
                                object: subject,
                                offset: 1 + idx,
                            });
                            let (sub_test, sub_bindings) =
                                self.lower_match_pattern(sub_pat, field_expr);
                            if let Some(sub_test) = sub_test {
                                combined = self.expression_id(MirExpression::ShortCircuit {
                                    op: "&&".to_owned(),
                                    left: combined,
                                    right: sub_test,
                                });
                            }
                            bindings.extend(sub_bindings);
                        }
                    }
                    return (Some(combined), bindings);
                }
                self.diagnose(
                    &pattern.span,
                    format!("未知枚举 `{enum_key}.{}` 模式", member.name),
                );
                (None, Vec::new())
            }
            ast::PatternKind::Array(array_pattern) => {
                let mut rest_pat: Option<&ast::Pattern> = None;
                let mut fixed_pats: Vec<&ast::Pattern> = Vec::new();
                for elem in &array_pattern.elements {
                    if let ast::PatternKind::Rest(inner) = &elem.kind {
                        rest_pat = Some(inner);
                    } else {
                        fixed_pats.push(elem);
                    }
                }
                let zero = self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                let non_null = self.expression_id(MirExpression::Binary {
                    op: "!=".to_owned(),
                    left: subject,
                    right: zero,
                });
                let len_expr = self.expression_id(MirExpression::Member {
                    object: subject,
                    property: "length".to_owned(),
                });
                let expected_len = self.expression_id(MirExpression::Literal(MirLiteral::Int(
                    fixed_pats.len() as i64,
                )));
                let len_op = if rest_pat.is_some() { ">=" } else { "==" };
                let len_check = self.expression_id(MirExpression::Binary {
                    op: len_op.to_owned(),
                    left: len_expr,
                    right: expected_len,
                });
                let mut combined = self.expression_id(MirExpression::ShortCircuit {
                    op: "&&".to_owned(),
                    left: non_null,
                    right: len_check,
                });
                let mut bindings = Vec::new();
                for (idx, sub_pat) in fixed_pats.iter().enumerate() {
                    let idx_expr =
                        self.expression_id(MirExpression::Literal(MirLiteral::Int(idx as i64)));
                    let elem_expr = self.expression_id(MirExpression::Index {
                        object: subject,
                        index: idx_expr,
                    });
                    let (sub_test, sub_bindings) = self.lower_match_pattern(sub_pat, elem_expr);
                    if let Some(sub_test) = sub_test {
                        combined = self.expression_id(MirExpression::ShortCircuit {
                            op: "&&".to_owned(),
                            left: combined,
                            right: sub_test,
                        });
                    }
                    bindings.extend(sub_bindings);
                }
                if let Some(rest_inner) = rest_pat {
                    let start = self.expression_id(MirExpression::Literal(MirLiteral::Int(
                        fixed_pats.len() as i64,
                    )));
                    let len_for_slice = self.expression_id(MirExpression::Member {
                        object: subject,
                        property: "length".to_owned(),
                    });
                    let count = self.expression_id(MirExpression::Binary {
                        op: "-".to_owned(),
                        left: len_for_slice,
                        right: start,
                    });
                    let callee = self.expression_id(MirExpression::Member {
                        object: subject,
                        property: "__slice__".to_owned(),
                    });
                    let slice = self.expression_id(MirExpression::Call {
                        callee,
                        args: vec![start, count],
                    });
                    let (rest_test, rest_bindings) = self.lower_match_pattern(rest_inner, slice);
                    if let Some(rest_test) = rest_test {
                        combined = self.expression_id(MirExpression::ShortCircuit {
                            op: "&&".to_owned(),
                            left: combined,
                            right: rest_test,
                        });
                    }
                    bindings.extend(rest_bindings);
                }
                (Some(combined), bindings)
            }
            ast::PatternKind::Type { binding, type_node } => {
                if let Some(target_kind) = primitive_type_pattern_kind(type_node) {
                    let subject_kind = self.infer_expr_value_kind(subject);
                    let test =
                        if matches!(target_kind, MirValueKind::Null | MirValueKind::Undefined) {
                            let zero =
                                self.expression_id(MirExpression::Literal(MirLiteral::Int(0)));
                            Some(self.expression_id(MirExpression::Binary {
                                op: "==".to_owned(),
                                left: subject,
                                right: zero,
                            }))
                        } else if subject_kind != MirValueKind::Unknown {
                            let matches = kind_matches_pattern(subject_kind, target_kind);
                            if matches {
                                None
                            } else {
                                Some(self.expression_id(MirExpression::Literal(
                                    MirLiteral::Boolean(false),
                                )))
                            }
                        } else {
                            None
                        };
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        bindings.push((id.name.clone(), subject, None));
                    }
                    return (test, bindings);
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(type_node, self.namespace_prefix.as_deref())
                {
                    let target_class_id = self.classes[&class_key].class_id;
                    let test = self.expression_id(MirExpression::InstanceOf {
                        value: subject,
                        target_class_id,
                    });
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        // Record the narrowed class name on the bound expression so
                        // arm bodies can dispatch virtual methods on `id`.
                        let narrowed = self.expression_id_with_meta(
                            self.expression(subject).clone(),
                            MirValueKind::Unknown,
                            Some(class_key),
                        );
                        bindings.push((id.name.clone(), narrowed, None));
                    }
                    return (Some(test), bindings);
                }
                if let Some(iface_key) =
                    self.resolve_interface_key(type_node, self.namespace_prefix.as_deref())
                {
                    if let Some(target) = self.type_desc_expr_for_node(type_node) {
                        let test = self.expression_id(MirExpression::InstanceOfDesc {
                            value: subject,
                            target,
                        });
                        let mut bindings = Vec::new();
                        if let Some(id) = binding {
                            bindings.push((id.name.clone(), subject, Some(iface_key)));
                        }
                        return (Some(test), bindings);
                    }
                }
                if let Some(target) = self.type_desc_expr_for_node(type_node) {
                    let test = self.expression_id(MirExpression::InstanceOfDesc {
                        value: subject,
                        target,
                    });
                    let mut bindings = Vec::new();
                    if let Some(id) = binding {
                        bindings.push((id.name.clone(), subject, None));
                    }
                    return (Some(test), bindings);
                }
                self.diagnose(&pattern.span, "非类目标的类型模式");
                (None, Vec::new())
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
            ast::PatternLiteral::Int(text) => {
                let cleaned = text.replace('_', "");
                let value = parse_int_literal(&cleaned).unwrap_or(0);
                self.expression_id(MirExpression::Literal(MirLiteral::Int(value)))
            }
            ast::PatternLiteral::Float(text) => self.expression_id(MirExpression::Literal(
                MirLiteral::Float(text.replace('_', "").parse::<f64>().unwrap_or(0.0)),
            )),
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
    fn mark_stdlib(&mut self, id: MirExprId, kind: StdKind) {
        self.stdlib_expr_kinds.insert(id.0, kind);
    }

    fn stdlib_path(&self, expr: &ast::Expression) -> Option<String> {
        match &expr.kind {
            ast::ExpressionKind::Identifier(id) => {
                if self.stdlib_namespaces.contains_key(&id.name) {
                    return Some("ns".to_owned());
                }
                if let Some(alias) = self.stdlib_aliases.get(&id.name) {
                    return Some(alias.clone());
                }
                if is_stdlib_ambient(&id.name) {
                    return Some(id.name.clone());
                }
                None
            }
            ast::ExpressionKind::Member {
                object,
                property,
                optional: false,
            } => {
                let base = self.stdlib_path(object)?;
                if base == "ns" {
                    Some(property.name.clone())
                } else {
                    Some(format!("{base}.{}", property.name))
                }
            }
            _ => None,
        }
    }

    fn lower_stdlib_args(&mut self, arguments: &[ast::CallArgument]) -> Option<Vec<MirExprId>> {
        let mut out = Vec::with_capacity(arguments.len());
        for arg in arguments {
            match arg {
                ast::CallArgument::Expression(e) => out.push(self.lower_expression(e)),
                ast::CallArgument::Spread(_) => return None,
            }
        }
        Some(out)
    }

    fn stdlib_constructor_kind(name: &str) -> Option<StdKind> {
        match name {
            "Map" => Some(StdKind::Map),
            "Set" => Some(StdKind::Set),
            "ArrayBuffer" => Some(StdKind::ArrayBuffer),
            "DataView" => Some(StdKind::DataView),
            "Error" => Some(StdKind::Error),
            "Symbol" => Some(StdKind::Symbol),
            "Int8Array" => Some(StdKind::TypedArray(0)),
            "Uint8Array" => Some(StdKind::TypedArray(1)),
            "Uint8ClampedArray" => Some(StdKind::TypedArray(2)),
            "Int16Array" => Some(StdKind::TypedArray(3)),
            "Uint16Array" => Some(StdKind::TypedArray(4)),
            "Int32Array" => Some(StdKind::TypedArray(5)),
            "Uint32Array" => Some(StdKind::TypedArray(6)),
            "Float32Array" => Some(StdKind::TypedArray(7)),
            "Float64Array" => Some(StdKind::TypedArray(8)),
            _ => None,
        }
    }

    fn stdlib_make_call(
        &mut self,
        op: String,
        args: Vec<MirExprId>,
        kind: MirValueKind,
        stdkind: Option<StdKind>,
    ) -> MirExprId {
        let callee = self.expression_id(MirExpression::Local {
            name: format!("$std:{op}"),
        });
        let id = self.expression_id_with_meta(MirExpression::Call { callee, args }, kind, None);
        if let Some(sk) = stdkind {
            self.mark_stdlib(id, sk);
        }
        id
    }

    fn lower_stdlib_member(
        &mut self,
        expression: &ast::Expression,
        object: &ast::Expression,
        property: &str,
    ) -> Option<MirExprId> {
        if matches!(object.kind, ast::ExpressionKind::Super) {
            return None;
        }
        if let Some(path) = self.stdlib_path(expression) {
            let op = match path.as_str() {
                "Math.PI" | "Math.E" | "Math.LN2" | "Math.LN10" | "Math.SQRT2" => {
                    Some((path.replace('.', "_"), MirValueKind::Float, None))
                }
                "Float.getEpsilon"
                | "Float.getMinValue"
                | "Float.getMaxValue"
                | "Float.getNaN"
                | "Float.getPositiveInfinity"
                | "Float.getNegativeInfinity" => {
                    Some((path.replace('.', "_"), MirValueKind::Float, None))
                }
                _ => None,
            };
            if let Some((op, kind, sk)) = op {
                return Some(self.stdlib_make_call(op, Vec::new(), kind, sk));
            }
            if path.starts_with("Symbol.") {
                let op = format!("Symbol_{}", property);
                return Some(self.stdlib_make_call(
                    op,
                    Vec::new(),
                    MirValueKind::Unknown,
                    Some(StdKind::Symbol),
                ));
            }
        }
        let obj = self.lower_expression(object);
        if self.expr_class_name(obj).is_some() {
            return None;
        }
        if let Some(sk) = self.stdlib_expr_kinds.get(&obj.0).copied() {
            if let Some((op, kind, res_std)) = Self::std_member_op(sk, property) {
                return Some(self.stdlib_make_call(op.to_owned(), vec![obj], kind, res_std));
            }
        }
        None
    }

    fn std_member_op(
        sk: StdKind,
        property: &str,
    ) -> Option<(&'static str, MirValueKind, Option<StdKind>)> {
        let op = match (sk, property) {
            (StdKind::Map, "size") => ("Map_size", MirValueKind::Int, None),
            (StdKind::Set, "size") => ("Set_size", MirValueKind::Int, None),
            (StdKind::TypedArray(_), "length") => ("TypedArray_length", MirValueKind::Int, None),
            (StdKind::TypedArray(_), "byteLength") => {
                ("TypedArray_byteLength", MirValueKind::Int, None)
            }
            (StdKind::TypedArray(_), "byteOffset") => {
                ("TypedArray_byteOffset", MirValueKind::Int, None)
            }
            (StdKind::TypedArray(_), "buffer") => (
                "TypedArray_buffer",
                MirValueKind::Unknown,
                Some(StdKind::ArrayBuffer),
            ),
            (StdKind::ArrayBuffer, "byteLength") => {
                ("ArrayBuffer_byteLength", MirValueKind::Int, None)
            }
            (StdKind::DataView, "byteLength") => ("DataView_byteLength", MirValueKind::Int, None),
            (StdKind::DataView, "byteOffset") => ("DataView_byteOffset", MirValueKind::Int, None),
            (StdKind::DataView, "buffer") => (
                "DataView_buffer",
                MirValueKind::Unknown,
                Some(StdKind::ArrayBuffer),
            ),
            (StdKind::Error, "message") => ("Error_message", MirValueKind::String, None),
            (StdKind::Error, "name") => ("Error_name", MirValueKind::String, None),
            (StdKind::Error, "cause") => {
                ("Error_cause", MirValueKind::Unknown, Some(StdKind::Error))
            }
            (StdKind::Error, "stack") => ("Error_stack", MirValueKind::Unknown, None),
            (StdKind::Symbol, "description") => ("Symbol_description", MirValueKind::String, None),
            _ => return None,
        };
        Some(op)
    }

    fn lower_stdlib_call(
        &mut self,
        callee: &ast::Expression,
        arguments: &[ast::CallArgument],
        trailing_present: bool,
        optional: bool,
    ) -> Option<MirExprId> {
        if optional || trailing_present {
            return None;
        }
        let path = self.stdlib_path(callee).unwrap_or_default();
        if path == "ns" {
            return None;
        }
        // Constructors and global conversions.
        if matches!(
            path.as_str(),
            "String"
                | "Int"
                | "Float"
                | "Boolean"
                | "Symbol"
                | "Error"
                | "Map"
                | "Set"
                | "ArrayBuffer"
                | "DataView"
        ) || Self::stdlib_constructor_kind(&path).is_some()
        {
            let args = self.lower_stdlib_args(arguments)?;
            let kind = match path.as_str() {
                "String" => MirValueKind::String,
                "Boolean" => MirValueKind::Boolean,
                _ => MirValueKind::Unknown,
            };
            let kind = if path.ends_with("Array") && Self::stdlib_constructor_kind(&path).is_some()
            {
                MirValueKind::Unknown
            } else {
                kind
            };
            let stdkind = Self::stdlib_constructor_kind(&path);
            let mut op = path.clone();
            if let Some(StdKind::TypedArray(code)) = stdkind {
                if let Some(first) = args.first().copied() {
                    if matches!(
                        self.stdlib_expr_kinds.get(&first.0).copied(),
                        Some(StdKind::ArrayBuffer)
                    ) {
                        op.push_str("_frombuf");
                    } else if self.infer_expr_value_kind(first) == MirValueKind::Array {
                        if code >= 7 && self.array_element_kind_of(first) == MirValueKind::Float {
                            op.push_str("_fromarrf");
                        } else {
                            op.push_str("_fromarr");
                        }
                    } else {
                        op.push_str("_len");
                    }
                } else {
                    op.push_str("_len");
                }
            }
            return Some(self.stdlib_make_call(op, args, kind, stdkind));
        }
        // Static namespace calls.
        if let Some((root, _rest)) = path.split_once('.') {
            let is_static = matches!(
                root,
                "Math"
                    | "JSON"
                    | "Console"
                    | "Int"
                    | "Float"
                    | "RegExp"
                    | "Object"
                    | "Array"
                    | "Map"
                    | "String"
                    | "Symbol"
                    | "Boolean"
            );
            if is_static {
                let mut args = self.lower_stdlib_args(arguments)?;
                let op = path.replace('.', "_");
                if op == "Array_fromAsync" {
                    // Normalize to `[items, mapper]` so the shape words always
                    // start at index two for emission.
                    if args.len() < 2 {
                        let undefined =
                            self.expression_id(MirExpression::Literal(MirLiteral::Undefined));
                        args.push(undefined);
                    }
                    let shape = self.iterable_shape_words(args.first().copied());
                    for word in shape {
                        let literal =
                            self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                        args.push(literal);
                    }
                }
                if op == "Map_groupBy" {
                    let shape = self.iterable_shape_words(args.first().copied());
                    for word in shape {
                        let literal =
                            self.expression_id(MirExpression::Literal(MirLiteral::Int(word)));
                        args.push(literal);
                    }
                    // The group keys are produced by the callback, so the
                    // stored key kind is inferred from the callback result
                    // when it is statically known.
                    let key_kind = args
                        .get(1)
                        .copied()
                        .map(|callback| self.closure_return_kind(callback))
                        .unwrap_or(MirValueKind::Unknown);
                    let code = match key_kind {
                        MirValueKind::String => 2,
                        MirValueKind::Float => 3,
                        _ => 1,
                    };
                    let literal = self.expression_id(MirExpression::Literal(MirLiteral::Int(code)));
                    args.push(literal);
                }
                let (kind, stdkind) = match op.as_str() {
                    "Math_clz32" | "Math_imul" => (MirValueKind::Int, None),
                    "Math_abs" | "Math_floor" | "Math_ceil" | "Math_round" | "Math_trunc"
                    | "Math_sign" | "Math_min" | "Math_max" | "Math_pow" | "Math_sqrt"
                    | "Math_cbrt" | "Math_sin" | "Math_cos" | "Math_tan" | "Math_asin"
                    | "Math_acos" | "Math_atan" | "Math_atan2" | "Math_log" | "Math_log2"
                    | "Math_log10" | "Math_exp" | "Math_hypot" | "Math_random" => {
                        (MirValueKind::Float, None)
                    }
                    "Object_is" | "Array_isArray" => (MirValueKind::Boolean, None),
                    "String_fromCharCode" | "String_fromCodePoint" | "String_raw" => {
                        (MirValueKind::String, None)
                    }
                    "JSON_stringify" => (MirValueKind::String, None),
                    "Array_from" | "Array_of" => (MirValueKind::Array, None),
                    "Array_fromAsync" => (MirValueKind::Unknown, None),
                    "Map_groupBy" => (MirValueKind::Unknown, Some(StdKind::Map)),
                    "Int_getMinValue" | "Int_getMaxValue" => (MirValueKind::Int, None),
                    "Int_Int8_getMinValue"
                    | "Int_Int8_getMaxValue"
                    | "Int_Int16_getMinValue"
                    | "Int_Int16_getMaxValue"
                    | "Int_Int32_getMinValue"
                    | "Int_Int32_getMaxValue"
                    | "Int_UInt8_getMinValue"
                    | "Int_UInt8_getMaxValue"
                    | "Int_UInt16_getMinValue"
                    | "Int_UInt16_getMaxValue"
                    | "Int_UInt32_getMinValue"
                    | "Int_UInt32_getMaxValue"
                    | "Int_UInt64_getMinValue"
                    | "Int_UInt64_getMaxValue" => (MirValueKind::Int, None),
                    "Int_parse" => (MirValueKind::Unknown, None),
                    "Int_Int8_parse" | "Int_Int16_parse" | "Int_Int32_parse"
                    | "Int_UInt8_parse" | "Int_UInt16_parse" | "Int_UInt32_parse"
                    | "Int_UInt64_parse" => (MirValueKind::Unknown, None),
                    "Float_getEpsilon"
                    | "Float_getMinValue"
                    | "Float_getMaxValue"
                    | "Float_getNaN"
                    | "Float_getPositiveInfinity"
                    | "Float_getNegativeInfinity" => (MirValueKind::Float, None),
                    "Float_parse" => (MirValueKind::Unknown, None),
                    "Float_Float32_parse" => (MirValueKind::Unknown, None),
                    "RegExp_parse" => (MirValueKind::Unknown, Some(StdKind::RegExp)),
                    "RegExp_escape" => (MirValueKind::String, None),
                    _ => (MirValueKind::Unknown, None),
                };
                let kind = if op == "String_fromCharCode" || op == "String_fromCodePoint" {
                    MirValueKind::String
                } else {
                    kind
                };
                return Some(self.stdlib_make_call(op, args, kind, stdkind));
            }
        }
        // Instance method on a standard-library / primitive receiver.
        let ast::ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return None;
        };
        if matches!(object.kind, ast::ExpressionKind::Super)
            || self.resolve_qualified_name(object).is_some()
        {
            return None;
        }
        let obj = self.lower_expression(object);
        if self.expr_class_name(obj).is_some() {
            return None;
        }
        let (receiver_name, _result_kind) =
            if let Some(sk) = self.stdlib_expr_kinds.get(&obj.0).copied() {
                let rn = match sk {
                    StdKind::Map => "Map",
                    StdKind::Set => "Set",
                    StdKind::ArrayBuffer => "ArrayBuffer",
                    StdKind::TypedArray(_) => "TypedArray",
                    StdKind::DataView => "DataView",
                    StdKind::Error => "Error",
                    StdKind::Symbol => "Symbol",
                    StdKind::RegExp => "RegExp",
                };
                (rn, MirValueKind::Unknown)
            } else {
                match self.infer_expr_value_kind(obj) {
                    MirValueKind::String => ("String", MirValueKind::Unknown),
                    MirValueKind::Array => ("Array", MirValueKind::Unknown),
                    MirValueKind::Int => ("Int", MirValueKind::Unknown),
                    MirValueKind::Float => ("Float", MirValueKind::Unknown),
                    MirValueKind::Boolean => ("Boolean", MirValueKind::Unknown),
                    _ => return None,
                }
            };
        let method = property.name.as_str();
        let receiver_kind = self.infer_expr_value_kind(obj);
        if let Some(op) = primitive_binary_protocol_operator(receiver_kind, method) {
            let [ast::CallArgument::Expression(operand)] = arguments else {
                return None;
            };
            let right = self.lower_expression(operand);
            self.adapt_numeric_literal(right, receiver_kind);
            return Some(self.expression_id(MirExpression::Binary {
                op: op.to_owned(),
                left: obj,
                right,
            }));
        }
        if let Some(op) = primitive_unary_protocol_operator(receiver_kind, method) {
            if arguments.is_empty() {
                return Some(self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand: obj,
                }));
            }
            return None;
        }
        let result_kind = match receiver_name {
            "String" => match method {
                "length" | "indexOf" | "lastIndexOf" | "compareTo" | "hashCode" => {
                    MirValueKind::Int
                }
                "iterator" => MirValueKind::Unknown,
                "charCodeAt" | "codePointAt" => MirValueKind::Unknown,
                "includes" | "startsWith" | "endsWith" => MirValueKind::Boolean,
                "isWellFormed" | "equals" => MirValueKind::Boolean,
                "get" | "charAt" | "at" | "slice" | "substring" | "toLowerCase" | "toUpperCase"
                | "trim" | "trimStart" | "trimEnd" | "repeat" | "padStart" | "padEnd"
                | "replace" | "replaceAll" | "concat" | "toString" | "toWellFormed"
                | "normalize" => MirValueKind::String,
                "split" => MirValueKind::Array,
                _ => return None,
            },
            "Array" => match method {
                "push" | "unshift" | "indexOf" | "lastIndexOf" | "findIndex" | "findLastIndex" => {
                    MirValueKind::Int
                }
                "includes" | "some" | "every" => MirValueKind::Boolean,
                "join" | "toString" => MirValueKind::String,
                "slice" | "concat" | "map" | "filter" | "reverse" | "fill" | "splice" | "flat"
                | "flatMap" | "sort" | "toReversed" | "toSorted" | "toSpliced" | "copyWithin"
                | "with" => MirValueKind::Array,
                "pop" | "shift" | "at" | "reduce" | "reduceRight" | "find" | "findLast"
                | "forEach" | "get" | "set" | "keys" | "values" | "entries" | "iterator" => {
                    MirValueKind::Unknown
                }
                _ => return None,
            },
            "Int" => match method {
                "toString" => MirValueKind::String,
                "toInt" | "compareTo" | "hashCode" => MirValueKind::Int,
                "toFloat" => MirValueKind::Float,
                "toInt8" | "toInt16" | "toInt32" | "toUInt8" | "toUInt16" | "toUInt32"
                | "toUInt64" => MirValueKind::Int,
                _ => return None,
            },
            "Float" => match method {
                "isFinite" | "isNaN" | "isInteger" => MirValueKind::Boolean,
                "compareTo" | "hashCode" => MirValueKind::Int,
                "toExponential" | "toFixed" | "toPrecision" | "toString" => MirValueKind::String,
                "toInt" => MirValueKind::Int,
                "toFloat" | "toFloat32" => MirValueKind::Float,
                _ => return None,
            },
            "Boolean" => match method {
                "hashCode" => MirValueKind::Int,
                "toString" => MirValueKind::String,
                _ => return None,
            },
            "Symbol" => match method {
                "toString" => MirValueKind::String,
                "description" => MirValueKind::Unknown,
                _ => return None,
            },
            "Error" => match method {
                "toString" => MirValueKind::String,
                _ => return None,
            },
            "Map" => match method {
                "set" => MirValueKind::Unknown,
                "get" => MirValueKind::Unknown,
                "has" | "delete" => MirValueKind::Boolean,
                "clear" | "forEach" => MirValueKind::Unknown,
                "keys" | "values" | "entries" | "iterator" => MirValueKind::Unknown,
                "getOrInsert" | "getOrInsertComputed" => MirValueKind::Unknown,
                _ => return None,
            },
            "Set" => match method {
                "add" => MirValueKind::Unknown,
                "has" | "delete" => MirValueKind::Boolean,
                "clear" | "forEach" => MirValueKind::Unknown,
                "values" | "keys" | "entries" | "iterator" => MirValueKind::Unknown,
                "difference" | "intersection" | "symmetricDifference" | "union" => {
                    MirValueKind::Unknown
                }
                "isDisjointFrom" | "isSubsetOf" | "isSupersetOf" => MirValueKind::Boolean,
                _ => return None,
            },
            "ArrayBuffer" => match method {
                "slice" => MirValueKind::Unknown,
                _ => return None,
            },
            "DataView" => match method {
                "getInt8" | "getUint8" | "getInt16" | "getUint16" | "getInt32" | "getUint32" => {
                    MirValueKind::Int
                }
                "getFloat32" | "getFloat64" => MirValueKind::Float,
                "setInt8" | "setUint8" | "setInt16" | "setUint16" | "setInt32" | "setUint32"
                | "setFloat32" | "setFloat64" => MirValueKind::Unknown,
                _ => return None,
            },
            _ => return None,
        };
        let mut args = vec![obj];
        args.extend(self.lower_stdlib_args(arguments)?);
        let op = format!("{receiver_name}_{method}");
        let result_kind = if result_kind == MirValueKind::Unknown {
            match receiver_name {
                "Map" if method == "set" => MirValueKind::Unknown,
                "Set" if method == "add" => MirValueKind::Unknown,
                _ => result_kind,
            }
        } else {
            result_kind
        };
        let stdkind = match (receiver_name, method) {
            ("Map", "set" | "getOrInsert" | "getOrInsertComputed") => Some(StdKind::Map),
            ("Set", "add" | "difference" | "intersection" | "symmetricDifference" | "union") => {
                Some(StdKind::Set)
            }
            _ => None,
        };
        let is_set_algebra = receiver_name == "Set"
            && matches!(
                method,
                "difference"
                    | "intersection"
                    | "isDisjointFrom"
                    | "isSubsetOf"
                    | "isSupersetOf"
                    | "symmetricDifference"
                    | "union"
            );
        if is_set_algebra {
            let operand = args.get(1).copied();
            let code = self.set_like_operand_kind(operand);
            let literal = self.expression_id(MirExpression::Literal(MirLiteral::Int(code)));
            args.push(literal);
            if code == 5 {
                let operand = operand.expect("set-like operand");
                let cls = self.expr_class_name(operand).unwrap_or_default();
                let layout = self.classes.get(&cls).cloned();
                let mut has_slot = -1i64;
                let mut size_expr = None;
                let mut keys_call = None;
                let mut next_slot = -1i64;
                let mut elem_kind = 1i64;
                if let Some(layout) = layout {
                    has_slot = layout
                        .methods
                        .get("has")
                        .map(|method| method.0 as i64)
                        .unwrap_or(-1);
                    if let Some(&(getter_slot, _, _)) = layout.getters.get("size") {
                        size_expr = Some(self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: operand,
                                vtable_slot: getter_slot,
                                args: Vec::new(),
                            },
                            MirValueKind::Int,
                            None,
                        ));
                    } else if let Some(&field_slot) = layout.fields.get("size") {
                        size_expr = Some(self.expression_id_with_meta(
                            MirExpression::HeapLoad {
                                object: operand,
                                offset: 2 + field_slot,
                            },
                            MirValueKind::Int,
                            None,
                        ));
                    }
                    let keys_method = layout
                        .methods
                        .get("keys")
                        .or_else(|| layout.methods.get("iterator"));
                    if let Some(&(slot, _, ret_kind, ref ret_cls)) = keys_method {
                        let ret_cls = ret_cls
                            .clone()
                            .or_else(|| layout.methods.contains_key("next").then(|| cls.clone()));
                        if let Some(rc) = ret_cls.as_ref() {
                            if let Some(next) = self
                                .classes
                                .get(rc)
                                .and_then(|l| l.methods.get("next"))
                                .map(|m| m.0 as i64)
                            {
                                next_slot = next;
                            }
                        }
                        let call = self.expression_id_with_meta(
                            MirExpression::VirtualCall {
                                object: operand,
                                vtable_slot: slot,
                                args: Vec::new(),
                            },
                            ret_kind,
                            ret_cls.clone(),
                        );
                        if let Some(rc) = ret_cls {
                            self.expression_class_names[call.0] = Some(rc);
                        }
                        keys_call = Some(call);
                    }
                    elem_kind = match layout.iterable_element_kind {
                        MirValueKind::String => 2,
                        MirValueKind::Float => 3,
                        _ => 1,
                    };
                }
                let has_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(has_slot)));
                args.push(has_literal);
                let size_id = size_expr.unwrap_or_else(|| {
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(-1)))
                });
                args.push(size_id);
                let keys_id = keys_call.unwrap_or_else(|| {
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(0)))
                });
                args.push(keys_id);
                let slot_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(next_slot)));
                args.push(slot_literal);
                let elem_literal =
                    self.expression_id(MirExpression::Literal(MirLiteral::Int(elem_kind)));
                args.push(elem_literal);
            }
        }
        let call = self.stdlib_make_call(op, args, result_kind, stdkind);
        match (receiver_name, method) {
            ("String", "iterator") => {
                self.expression_class_names[call.0] = Some("$StringIterator".to_owned());
            }
            ("Array", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$ArrayIterator".to_owned());
            }
            ("Map", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$MapIterator".to_owned());
            }
            ("Set", "keys" | "values" | "entries" | "iterator") => {
                self.expression_class_names[call.0] = Some("$SetIterator".to_owned());
            }
            _ => {}
        }
        Some(call)
    }

    /// Best-effort static result kind of a callback closure argument.
    fn closure_return_kind(&self, callback: MirExprId) -> MirValueKind {
        let fn_name = match self.expression(callback) {
            MirExpression::MakeClosure { function, .. } => function.clone(),
            MirExpression::Local { name }
                if name.starts_with("$arrow_") || name.starts_with("$fnexpr_") =>
            {
                name.clone()
            }
            _ => return MirValueKind::Unknown,
        };
        for statement in self.module.statements.iter().rev() {
            if let MirStatement::FunctionDecl(function) = statement {
                if function.name == fn_name {
                    for stmt in function.body.iter().rev() {
                        if let MirStatement::Return { value: Some(value) } = stmt {
                            return self.infer_expr_value_kind(*value);
                        }
                    }
                }
            }
        }
        MirValueKind::Unknown
    }

    /// Classifies a `ReadonlySetLike<T>` operand for the dedicated set
    /// algebra runtime helpers. `0` marks an operand whose runtime shape is
    /// not statically known (reported as unsupported by emission).
    fn set_like_operand_kind(&self, operand: Option<MirExprId>) -> i64 {
        let Some(operand) = operand else {
            return 0;
        };
        if let Some(sk) = self.stdlib_expr_kinds.get(&operand.0).copied() {
            return match sk {
                StdKind::Set => 1,
                StdKind::Map => 2,
                _ => 0,
            };
        }
        match self.infer_expr_value_kind(operand) {
            MirValueKind::Array => {
                let element = match self.array_element_kind_of(operand) {
                    MirValueKind::String => 2,
                    MirValueKind::Float => 3,
                    _ => 1,
                };
                30 + element
            }
            MirValueKind::String => 4,
            _ => {
                if let Some(cls) = self.expr_class_name(operand) {
                    if self.classes.get(&cls).is_some_and(|layout| {
                        layout.methods.contains_key("keys")
                            || layout.methods.contains_key("iterator")
                    }) {
                        return 5;
                    }
                }
                0
            }
        }
    }

    /// Static kind code of the key inside an array-of-tuples literal.
    fn map_entry_key_kind(&self, operand: MirExprId) -> i64 {
        if let MirExpression::ArrayLiteral { elements, .. } = self.expression(operand) {
            if let Some(&first) = elements.first() {
                if let MirExpression::ArrayLiteral {
                    elements: inner, ..
                } = self.expression(first)
                {
                    if let Some(&key) = inner.first() {
                        return match self.infer_expr_value_kind(key) {
                            MirValueKind::String => 2,
                            MirValueKind::Float => 3,
                            _ => 1,
                        };
                    }
                }
            }
        }
        1
    }

    /// Encodes the runtime shape of an iterable source for collection
    /// constructors and `Map.groupBy`. Shape words are appended after the
    /// call's ordinary arguments:
    /// `0` none, `1 elem key` array, `2` string, `3` map, `4` set,
    /// `5 iterator next elem` class iterable, `6` unknown (treated as array).
    fn iterable_shape_words(&self, operand: Option<MirExprId>) -> Vec<i64> {
        let Some(operand) = operand else {
            return vec![0];
        };
        match self.infer_expr_value_kind(operand) {
            MirValueKind::Undefined | MirValueKind::Null => return vec![0],
            MirValueKind::String => return vec![2],
            MirValueKind::Array => {
                let element = match self.array_element_kind_of(operand) {
                    MirValueKind::String => 2,
                    MirValueKind::Float => 3,
                    _ => 1,
                };
                return vec![1, element, self.map_entry_key_kind(operand)];
            }
            _ => {}
        }
        if let Some(sk) = self.stdlib_expr_kinds.get(&operand.0).copied() {
            match sk {
                StdKind::Map => return vec![3],
                StdKind::Set => return vec![4],
                _ => {}
            }
        }
        if let Some(cls) = self.expr_class_name(operand) {
            if let Some(layout) = self.classes.get(&cls).cloned() {
                let slots =
                    if let Some(&(islot, _, _, ref ret_cls)) = layout.methods.get("iterator") {
                        let ret_cls = ret_cls
                            .clone()
                            .or_else(|| layout.methods.contains_key("next").then(|| cls.clone()));
                        let next = ret_cls
                            .as_ref()
                            .and_then(|rc| self.classes.get(rc))
                            .and_then(|l| l.methods.get("next"))
                            .map(|m| m.0 as i64);
                        next.map(|n| (islot as i64, n))
                    } else if let Some(&(nslot, _, _, _)) = layout.methods.get("next") {
                        Some((-1, nslot as i64))
                    } else {
                        None
                    };
                if let Some((islot, nslot)) = slots {
                    let element = if cls == "$StringIterator" { 2 } else { 1 };
                    return vec![5, islot, nslot, element];
                }
            }
        }
        vec![6]
    }

    fn try_lower_operator_overload(
        &mut self,
        cls_name: &str,
        op: &str,
        left: MirExprId,
        right: MirExprId,
    ) -> Option<MirExprId> {
        let layout = self.classes.get(cls_name).cloned()?;
        match op {
            "==" | "===" | "!=" | "!==" => {
                let &(vslot, _, _, _) = layout.methods.get("equals")?;
                let eq_call = self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
                    MirValueKind::Boolean,
                    None,
                );
                if matches!(op, "!=" | "!==") {
                    Some(self.expression_id(MirExpression::Unary {
                        op: "!".to_owned(),
                        operand: eq_call,
                    }))
                } else {
                    Some(eq_call)
                }
            }
            "<" | "<=" | ">" | ">=" => {
                let &(vslot, _, _, _) = layout.methods.get("compareTo")?;
                let ord = self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
                    MirValueKind::Int,
                    None,
                );
                // Ordering: Less = 0, Equal = 1, Greater = 2, Unordered = 3.
                let lit = |builder: &mut Self, n: i64| {
                    builder.expression_id(MirExpression::Literal(MirLiteral::Int(n)))
                };
                match op {
                    "<" => {
                        let z = lit(self, 0);
                        Some(self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: z,
                        }))
                    }
                    ">" => {
                        let two = lit(self, 2);
                        Some(self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: two,
                        }))
                    }
                    "<=" => {
                        let z = lit(self, 0);
                        let one = lit(self, 1);
                        let is_lt = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: z,
                        });
                        let is_eq = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: one,
                        });
                        Some(self.expression_id(MirExpression::ShortCircuit {
                            op: "||".to_owned(),
                            left: is_lt,
                            right: is_eq,
                        }))
                    }
                    ">=" => {
                        let one = lit(self, 1);
                        let two = lit(self, 2);
                        let is_eq = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: one,
                        });
                        let is_gt = self.expression_id(MirExpression::Binary {
                            op: "==".to_owned(),
                            left: ord,
                            right: two,
                        });
                        Some(self.expression_id(MirExpression::ShortCircuit {
                            op: "||".to_owned(),
                            left: is_eq,
                            right: is_gt,
                        }))
                    }
                    _ => None,
                }
            }
            _ => {
                let method_name = match op {
                    "+" => "add",
                    "-" => "subtract",
                    "*" => "multiply",
                    "/" => "divide",
                    "%" => "remainder",
                    "**" => "exponentiate",
                    "&" => "bitwiseAnd",
                    "|" => "bitwiseOr",
                    "^" => "bitwiseXor",
                    "<<" => "leftShift",
                    ">>" => "rightShift",
                    ">>>" => "unsignedRightShift",
                    _ => return None,
                };
                let found = layout.methods.get(method_name).or_else(|| {
                    if op == "+" {
                        layout.methods.get("concat")
                    } else {
                        None
                    }
                });
                let &(vslot, _, ret_kind, ref ret_cls) = found?;
                Some(self.expression_id_with_meta(
                    MirExpression::VirtualCall {
                        object: left,
                        vtable_slot: vslot,
                        args: vec![MirCallArg::Value(right)],
                    },
                    ret_kind,
                    ret_cls.clone(),
                ))
            }
        }
    }

    fn fresh_match_subject(&mut self) -> String {
        let index = self.destructure_counter;
        self.destructure_counter += 1;
        format!("$match_subject_{index}")
    }
}

fn primitive_binary_protocol_operator(kind: MirValueKind, method: &str) -> Option<&'static str> {
    use MirValueKind::{Boolean, Float, Int, String};
    match (kind, method) {
        (Int | Float | Boolean, "equals") => Some("=="),
        (Int | Float | String, "add") => Some("+"),
        (Int | Float, "subtract") => Some("-"),
        (Int | Float, "multiply") => Some("*"),
        (Int | Float, "divide") => Some("/"),
        (Int | Float, "remainder") => Some("%"),
        (Int | Float, "exponentiate") => Some("**"),
        (Int, "bitwiseAnd") => Some("&"),
        (Int, "bitwiseOr") => Some("|"),
        (Int, "bitwiseXor") => Some("^"),
        (Int, "leftShift") => Some("<<"),
        (Int, "rightShift") => Some(">>"),
        (Int, "unsignedRightShift") => Some(">>>"),
        _ => None,
    }
}

fn primitive_unary_protocol_operator(kind: MirValueKind, method: &str) -> Option<&'static str> {
    match (kind, method) {
        (MirValueKind::Int | MirValueKind::Float, "positive") => Some("+"),
        (MirValueKind::Int | MirValueKind::Float, "negate") => Some("-"),
        (MirValueKind::Int, "bitwiseNot") => Some("~"),
        (MirValueKind::Boolean, "not") => Some("!"),
        _ => None,
    }
}

fn is_stdlib_ambient(name: &str) -> bool {
    matches!(
        name,
        "String"
            | "Int"
            | "Float"
            | "RegExp"
            | "Boolean"
            | "Symbol"
            | "Error"
            | "Map"
            | "Set"
            | "ArrayBuffer"
            | "DataView"
            | "Int8Array"
            | "Uint8Array"
            | "Uint8ClampedArray"
            | "Int16Array"
            | "Uint16Array"
            | "Int32Array"
            | "Uint32Array"
            | "Float32Array"
            | "Float64Array"
            | "Math"
            | "JSON"
            | "Object"
            | "Array"
            | "Console"
    )
}

fn member_name_str(name: &ast::MemberName) -> Option<String> {
    match name {
        ast::MemberName::Identifier(id) => Some(id.name.clone()),
        ast::MemberName::String(s) => Some(s.value.clone()),
        ast::MemberName::Number { text, .. } => Some(text.clone()),
        ast::MemberName::Computed(_) => None,
    }
}

fn is_super_call_stmt(statement: &ast::Statement) -> bool {
    let ast::StatementKind::Expression(expr_stmt) = &statement.kind else {
        return false;
    };
    matches!(
        &expr_stmt.expression.kind,
        ast::ExpressionKind::Call { callee, .. }
            if matches!(callee.kind, ast::ExpressionKind::Super)
    )
}

fn type_node_is_named(ty: &ast::TypeNode, expected: &str) -> bool {
    match &ty.kind {
        ast::TypeNodeKind::Named { name, .. } => name.name == expected,
        ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
            type_node_is_named(inner, expected)
        }
        _ => false,
    }
}

fn primitive_kind_from_type_node(type_node: &ast::TypeNode) -> Option<MirValueKind> {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, .. } => match name.name.as_str() {
            "Int" | "number" => Some(MirValueKind::Int),
            "Float" | "float" => Some(MirValueKind::Float),
            "string" | "String" => Some(MirValueKind::String),
            "boolean" | "Boolean" => Some(MirValueKind::Boolean),
            "null" | "Null" => Some(MirValueKind::Null),
            "undefined" | "Undefined" | "void" | "Void" => Some(MirValueKind::Undefined),
            "Array" | "ReadonlyArray" => Some(MirValueKind::Array),
            _ => None,
        },
        ast::TypeNodeKind::Qualified { name, .. } => {
            let qualified = name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            match qualified.as_str() {
                "Int.Int8" | "Int.Int16" | "Int.Int32" | "Int.UInt8" | "Int.UInt16"
                | "Int.UInt32" | "Int.UInt64" => Some(MirValueKind::Int),
                "Float.Float32" => Some(MirValueKind::Float),
                _ => None,
            }
        }
        _ => None,
    }
}

fn primitive_type_pattern_kind(type_node: &ast::TypeNode) -> Option<MirValueKind> {
    match primitive_kind_from_type_node(type_node) {
        Some(MirValueKind::Array) => None,
        other => other,
    }
}

fn kind_matches_pattern(actual: MirValueKind, target: MirValueKind) -> bool {
    match target {
        MirValueKind::Int => matches!(actual, MirValueKind::Int | MirValueKind::Unknown),
        _ => actual == target,
    }
}

struct GenCfg {
    blocks: Vec<Vec<MirStatement>>,
    /// Active `finally` bodies for every suspension point (keyed by the
    /// resume block id stored in `$gen_state`). `dispose()` walks these
    /// inner-to-outer when it terminates a suspended generator.
    resume_finally: BTreeMap<u32, Vec<Vec<MirStatement>>>,
}

impl GenCfg {
    fn new_block(&mut self) -> u32 {
        self.blocks.push(Vec::new());
        (self.blocks.len() - 1) as u32
    }
}

fn flatten_gen_block(
    stmts: &[MirStatement],
    cfg: &mut GenCfg,
    start: u32,
    break_target: Option<u32>,
    continue_target: Option<u32>,
    finally_stack: &[Vec<MirStatement>],
    loop_depth: usize,
) -> Option<u32> {
    let mut cur = start;
    for stmt in stmts {
        match stmt {
            MirStatement::Return { value } => {
                let fins: Vec<Vec<MirStatement>> = finally_stack.iter().rev().cloned().collect();
                let mut active = Some(cur);
                for (idx, fin) in fins.iter().enumerate() {
                    let Some(a) = active else { break };
                    let rest: Vec<Vec<MirStatement>> = fins[idx + 1..].to_vec();
                    active = flatten_gen_block(
                        fin,
                        cfg,
                        a,
                        break_target,
                        continue_target,
                        &rest,
                        loop_depth,
                    );
                }
                if let Some(a) = active {
                    cfg.blocks[a as usize].push(MirStatement::GenReturn { value: *value });
                }
                return None;
            }
            MirStatement::Break => {
                let target = break_target?;
                let depth = loop_depth.min(finally_stack.len());
                let fins: Vec<Vec<MirStatement>> =
                    finally_stack[depth..].iter().rev().cloned().collect();
                let mut active = Some(cur);
                for (idx, fin) in fins.iter().enumerate() {
                    let Some(a) = active else { break };
                    let rest: Vec<Vec<MirStatement>> = fins[idx + 1..].to_vec();
                    active = flatten_gen_block(
                        fin,
                        cfg,
                        a,
                        break_target,
                        continue_target,
                        &rest,
                        loop_depth,
                    );
                }
                if let Some(a) = active {
                    cfg.blocks[a as usize].push(MirStatement::GenGoto(target));
                }
                return None;
            }
            MirStatement::Continue => {
                let target = continue_target?;
                let depth = loop_depth.min(finally_stack.len());
                let fins: Vec<Vec<MirStatement>> =
                    finally_stack[depth..].iter().rev().cloned().collect();
                let mut active = Some(cur);
                for (idx, fin) in fins.iter().enumerate() {
                    let Some(a) = active else { break };
                    let rest: Vec<Vec<MirStatement>> = fins[idx + 1..].to_vec();
                    active = flatten_gen_block(
                        fin,
                        cfg,
                        a,
                        break_target,
                        continue_target,
                        &rest,
                        loop_depth,
                    );
                }
                if let Some(a) = active {
                    cfg.blocks[a as usize].push(MirStatement::GenGoto(target));
                }
                return None;
            }
            MirStatement::GenYield { value, .. } => {
                let resume = cfg.new_block();
                if !finally_stack.is_empty() {
                    cfg.resume_finally.insert(resume, finally_stack.to_vec());
                }
                cfg.blocks[cur as usize].push(MirStatement::GenYield {
                    value: *value,
                    resume,
                });
                cur = resume;
            }
            MirStatement::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let then_id = cfg.new_block();
                let else_id = else_branch.as_ref().map(|_| cfg.new_block());
                let join_id = cfg.new_block();
                cfg.blocks[cur as usize].push(MirStatement::GenBranch {
                    condition: *condition,
                    when_true: then_id,
                    when_false: else_id.unwrap_or(join_id),
                });
                if let Some(exit) = flatten_gen_block(
                    then_branch,
                    cfg,
                    then_id,
                    break_target,
                    continue_target,
                    finally_stack,
                    loop_depth,
                ) {
                    cfg.blocks[exit as usize].push(MirStatement::GenGoto(join_id));
                }
                if let (Some(branch), Some(eid)) = (else_branch, else_id) {
                    if let Some(exit) = flatten_gen_block(
                        branch,
                        cfg,
                        eid,
                        break_target,
                        continue_target,
                        finally_stack,
                        loop_depth,
                    ) {
                        cfg.blocks[exit as usize].push(MirStatement::GenGoto(join_id));
                    }
                }
                cur = join_id;
            }
            MirStatement::While { condition, body } => {
                let cond_id = cfg.new_block();
                let body_id = cfg.new_block();
                let end_id = cfg.new_block();
                cfg.blocks[cur as usize].push(MirStatement::GenGoto(cond_id));
                cfg.blocks[cond_id as usize].push(MirStatement::GenBranch {
                    condition: *condition,
                    when_true: body_id,
                    when_false: end_id,
                });
                if let Some(exit) = flatten_gen_block(
                    body,
                    cfg,
                    body_id,
                    Some(end_id),
                    Some(cond_id),
                    finally_stack,
                    finally_stack.len(),
                ) {
                    cfg.blocks[exit as usize].push(MirStatement::GenGoto(cond_id));
                }
                cur = end_id;
            }
            MirStatement::DoWhile { condition, body } => {
                let body_id = cfg.new_block();
                let cond_id = cfg.new_block();
                let end_id = cfg.new_block();
                cfg.blocks[cur as usize].push(MirStatement::GenGoto(body_id));
                if let Some(exit) = flatten_gen_block(
                    body,
                    cfg,
                    body_id,
                    Some(end_id),
                    Some(cond_id),
                    finally_stack,
                    finally_stack.len(),
                ) {
                    cfg.blocks[exit as usize].push(MirStatement::GenGoto(cond_id));
                }
                cfg.blocks[cond_id as usize].push(MirStatement::GenBranch {
                    condition: *condition,
                    when_true: body_id,
                    when_false: end_id,
                });
                cur = end_id;
            }
            MirStatement::For {
                initializer,
                condition,
                update,
                body,
            } => {
                if let Some(initializer) = initializer {
                    match &**initializer {
                        MirForInitializer::Variable(statement) => {
                            cfg.blocks[cur as usize].push(statement.clone());
                        }
                        MirForInitializer::Expression(expression) => {
                            cfg.blocks[cur as usize].push(MirStatement::Expression {
                                expression: *expression,
                            });
                        }
                        MirForInitializer::Multiple(statements) => {
                            cfg.blocks[cur as usize].extend(statements.clone());
                        }
                    }
                }
                let cond_id = cfg.new_block();
                let body_id = cfg.new_block();
                let update_id = cfg.new_block();
                let end_id = cfg.new_block();
                cfg.blocks[cur as usize].push(MirStatement::GenGoto(cond_id));
                if let Some(condition) = condition {
                    cfg.blocks[cond_id as usize].push(MirStatement::GenBranch {
                        condition: *condition,
                        when_true: body_id,
                        when_false: end_id,
                    });
                } else {
                    cfg.blocks[cond_id as usize].push(MirStatement::GenGoto(body_id));
                }
                if let Some(exit) = flatten_gen_block(
                    body,
                    cfg,
                    body_id,
                    Some(end_id),
                    Some(update_id),
                    finally_stack,
                    finally_stack.len(),
                ) {
                    cfg.blocks[exit as usize].push(MirStatement::GenGoto(update_id));
                }
                if let Some(update) = update {
                    cfg.blocks[update_id as usize].push(MirStatement::Expression {
                        expression: *update,
                    });
                }
                cfg.blocks[update_id as usize].push(MirStatement::GenGoto(cond_id));
                cur = end_id;
            }
            MirStatement::Try {
                body,
                catches: _,
                finally_body,
            } => {
                let mut stack = finally_stack.to_vec();
                if let Some(fin) = finally_body {
                    stack.push(fin.clone());
                }
                let exit = flatten_gen_block(
                    body,
                    cfg,
                    cur,
                    break_target,
                    continue_target,
                    &stack,
                    loop_depth,
                )?;
                if let Some(fin) = finally_body {
                    let after = flatten_gen_block(
                        fin,
                        cfg,
                        exit,
                        break_target,
                        continue_target,
                        finally_stack,
                        loop_depth,
                    )?;
                    cur = after;
                } else {
                    cur = exit;
                }
            }
            MirStatement::ForOf { .. } | MirStatement::MatchYield { .. } => {}
            other => cfg.blocks[cur as usize].push(other.clone()),
        }
    }
    Some(cur)
}

fn promise_inner_type_node(type_node: &ast::TypeNode) -> Option<&ast::TypeNode> {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, arguments } if name.name == "Promise" => arguments.first(),
        _ => None,
    }
}

fn parse_int_literal(text: &str) -> Option<i64> {
    let cleaned = text.trim().replace('_', "");
    let (negative, digits) = if let Some(rest) = cleaned.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = cleaned.strip_prefix('+') {
        (false, rest)
    } else {
        (false, cleaned.as_str())
    };
    let (radix, digits) = if let Some(rest) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = digits
        .strip_prefix("0b")
        .or_else(|| digits.strip_prefix("0B"))
    {
        (2, rest)
    } else if let Some(rest) = digits
        .strip_prefix("0o")
        .or_else(|| digits.strip_prefix("0O"))
    {
        (8, rest)
    } else {
        (10, digits)
    };
    let magnitude = u64::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else {
            i64::try_from(magnitude).ok()?.checked_neg()
        }
    } else {
        i64::try_from(magnitude).ok()
    }
}

fn value_kind_from_type_node(type_node: &ast::TypeNode) -> MirValueKind {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, .. } => match name.name.as_str() {
            "Int" | "number" => MirValueKind::Int,
            "Float" | "float" => MirValueKind::Float,
            "string" | "String" => MirValueKind::String,
            "boolean" | "Boolean" => MirValueKind::Boolean,
            "Int8" | "Int16" | "Int32" | "Int.UInt8" | "Int.UInt16" | "Int.UInt32"
            | "Int.UInt64" => MirValueKind::Int,
            "Array" | "ReadonlyArray" => MirValueKind::Array,
            _ => MirValueKind::Unknown,
        },
        ast::TypeNodeKind::Qualified { name, .. } => {
            let qualified = name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            match qualified.as_str() {
                "Int.Int8" | "Int.Int16" | "Int.Int32" | "Int.UInt8" | "Int.UInt16"
                | "Int.UInt32" | "Int.UInt64" => MirValueKind::Int,
                "Float.Float32" => MirValueKind::Float,
                _ => MirValueKind::Unknown,
            }
        }
        ast::TypeNodeKind::Array(_) | ast::TypeNodeKind::Tuple(_) => MirValueKind::Array,
        _ => MirValueKind::Unknown,
    }
}

/// Extracts the element kind from container-like type annotations such as
/// `IteratorResult<T>`, `Iterator<T>`, `IteratorObject<T>`, `Iterable<T>`,
/// `ReadonlySetLike<T>`, `Set<T>`, `Array<T>` and `ReadonlyArray<T>`.
fn iterator_result_element_kind(type_node: &ast::TypeNode) -> MirValueKind {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, arguments } => {
            let container = matches!(
                name.name.as_str(),
                "IteratorResult"
                    | "Iterator"
                    | "IteratorObject"
                    | "Iterable"
                    | "ReadonlySetLike"
                    | "ReadonlySet"
                    | "Set"
                    | "ReadonlyMap"
                    | "Map"
                    | "Array"
                    | "ReadonlyArray"
            );
            if container {
                if let Some(first) = arguments.first() {
                    return value_kind_from_type_node(first);
                }
            }
            MirValueKind::Unknown
        }
        ast::TypeNodeKind::Qualified { arguments, .. } => {
            if let Some(first) = arguments.first() {
                value_kind_from_type_node(first)
            } else {
                MirValueKind::Unknown
            }
        }
        ast::TypeNodeKind::Array(inner) => value_kind_from_type_node(inner),
        ast::TypeNodeKind::Readonly(inner) | ast::TypeNodeKind::Parenthesized(inner) => {
            iterator_result_element_kind(inner)
        }
        _ => MirValueKind::Unknown,
    }
}

fn eval_const_enum_expr(expr: &ast::Expression) -> Option<MirLiteral> {
    match &expr.kind {
        ast::ExpressionKind::Parenthesized(inner) => eval_const_enum_expr(inner),
        ast::ExpressionKind::IntLiteral(text) => {
            let cleaned = text.replace('_', "");
            let v = if let Some(hex) = cleaned
                .strip_prefix("0x")
                .or_else(|| cleaned.strip_prefix("0X"))
            {
                i64::from_str_radix(hex, 16).ok()?
            } else if let Some(bin) = cleaned
                .strip_prefix("0b")
                .or_else(|| cleaned.strip_prefix("0B"))
            {
                i64::from_str_radix(bin, 2).ok()?
            } else if let Some(oct) = cleaned
                .strip_prefix("0o")
                .or_else(|| cleaned.strip_prefix("0O"))
            {
                i64::from_str_radix(oct, 8).ok()?
            } else {
                parse_int_literal(&cleaned)?
            };
            Some(MirLiteral::Int(v))
        }
        ast::ExpressionKind::StringLiteral(s) => Some(MirLiteral::String(s.value.clone())),
        ast::ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => match eval_const_enum_expr(operand)? {
            MirLiteral::Int(n) => Some(MirLiteral::Int(n.checked_neg()?)),
            _ => None,
        },
        ast::ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => eval_const_enum_expr(operand),
        _ => None,
    }
}

fn collect_binding_names(pattern: &ast::BindingPattern, out: &mut Vec<String>) {
    match pattern {
        ast::BindingPattern::Identifier(id) => out.push(id.name.clone()),
        ast::BindingPattern::Array(arr) => {
            for elem in &arr.elements {
                match elem {
                    ast::ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_names(pattern, out);
                    }
                    ast::ArrayBindingElement::Rest(rest) => {
                        collect_binding_names(&rest.pattern, out);
                    }
                    ast::ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

pub fn lower(source_file: &ast::SourceFile, options: &LowerOptions) -> LowerResult {
    let shaken = tsp::tree_shake_file(source_file, tsp::TreeShakeRoots::EntrySideEffectsOnly);
    lower_unshaken(&shaken, options)
}

/// Lowers an AST that has already passed through the tree shaking pass.
pub(crate) fn lower_unshaken(source_file: &ast::SourceFile, options: &LowerOptions) -> LowerResult {
    MirBuilder::new(options).lower(source_file)
}

pub fn lower_modules(
    modules: &[crate::modules::LoadedModule],
    options: &LowerOptions,
) -> LowerResult {
    let shaken = crate::modules::tree_shake_loaded_modules(modules);
    lower_modules_unshaken(&shaken, options)
}

/// Lowers a module graph that has already passed through the tree shaking pass.
pub(crate) fn lower_modules_unshaken(
    modules: &[crate::modules::LoadedModule],
    options: &LowerOptions,
) -> LowerResult {
    MirBuilder::new(options).lower_loaded_modules(modules)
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

/// Returns true for standard library modules that only exist at compile
/// time.
///
/// `std/ast` exposes the compiler AST surface used by macros and `std/types`
/// exposes pure type contracts. Neither module has a runtime representation,
/// so importing them must not trigger a runtime module initialisation and must
/// not demand a runtime binding (spec 1.13.4 / 1.13.5).
fn is_compile_time_only_std_module(module: &str) -> bool {
    matches!(module, "std/ast" | "std/types")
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
        ast::ExpressionKind::IntLiteral(_) => "integer",
        ast::ExpressionKind::FloatLiteral(_) => "float",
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
        ast::PatternKind::FloatConstant(_) => "special-constant",
        ast::PatternKind::Type { .. } => "type",
        ast::PatternKind::Or(_) => "or",
        ast::PatternKind::Array(_) => "array",
        ast::PatternKind::Enum { .. } => "enum",
        ast::PatternKind::Rest(_) => "rest",
    }
}
