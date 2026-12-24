//! Target-independent MIR data model and lowering implementation.

use super::*;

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
    /// Vtable slot of `compareTo` when the class implements `Comparable`, else `-1`.
    pub comparable_cmp_slot: i64,
    /// Vtable slot of `equals` when the class implements `Equatable`, else `-1`.
    pub equatable_eq_slot: i64,
    /// Vtable slot of `hashCode` when the class implements `Hashable`, else `-1`.
    pub hashable_hash_slot: i64,
    /// True when the class's vtable carries the default `Iterator.Object`
    /// helper slots (`3..=13`).
    pub has_iterator_helpers: bool,
    /// Vtable slot of `iterator`, or `-1` when the class has no such method.
    pub iter_iterator_slot: i64,
    /// Vtable slot of `next`, or `-1` when the class has no such method.
    pub iter_next_slot: i64,
    /// Vtable slot of `dispose`, or `-1` when the class has no such method.
    pub iter_dispose_slot: i64,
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
    /// Promise combinator (`all`, `race`, `any`).
    PromiseCombinator {
        kind: MirPromiseCombinator,
        values: MirExprId,
        iterable_plan: Option<MirIterablePlan>,
        mode: Option<MirExprId>,
    },
    /// `Promise.withResolvers()`.
    PromiseWithResolvers,
    /// `new AbortController()`.
    AbortControllerNew,
    /// `AbortSignal.abort(reason?)`.
    AbortSignalAbort {
        reason: Option<MirExprId>,
    },
    /// `AbortSignal.timeout(milliseconds)`.
    AbortSignalTimeout {
        milliseconds: MirExprId,
    },
    /// `AbortSignal.any(signals)`.
    AbortSignalAny {
        values: MirExprId,
        iterable_plan: Option<MirIterablePlan>,
    },
    /// Runtime resource disposal for abort controllers and signal registrations.
    Dispose {
        value: MirExprId,
    },
}

/// Promise combinator identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirPromiseCombinator {
    All,
    Race,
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
    /// True when the class's vtable carries the default `Iterator.Object`
    /// helper slots (`3..=13`), so it can be used directly as a helper cursor.
    has_iterator_helpers: bool,
}

/// Payload value kinds for each variant of a tagged enum, keyed by
/// `enum key -> variant name -> positional payload kinds`.
type TaggedEnumPayloadKinds =
    BTreeMap<String, BTreeMap<String, Vec<(MirValueKind, Option<StdKind>)>>>;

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
    /// Standard-library receiver kind produced by a declared function.
    function_return_stdkinds: BTreeMap<String, StdKind>,
    function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
    function_param_counts: BTreeMap<String, usize>,
    function_has_rest: BTreeMap<String, bool>,
    function_aliases: BTreeMap<String, String>,
    destructure_counter: u32,
    arrow_counter: usize,
    globals: BTreeSet<String>,
    const_enums: BTreeMap<String, BTreeMap<String, MirLiteral>>,
    tagged_enums: BTreeMap<String, BTreeMap<String, (i64, usize)>>,
    /// Payload value kinds for each variant of a tagged enum, keyed by
    /// `enum key -> variant name -> positional payload kinds`.
    tagged_enum_payloads: TaggedEnumPayloadKinds,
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
    timer_aliases: BTreeSet<String>,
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
    IteratorObject,
    Error,
    Symbol,
    RegExp,
    Process,
    Date,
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

/// Infers the runtime value kind and standard-library receiver kind of a
/// tagged-enum payload declared with `type_node`.
fn payload_kind_from_type_node(type_node: &ast::TypeNode) -> (MirValueKind, Option<StdKind>) {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, .. } => match name.name.as_str() {
            "Map" | "ReadonlyMap" => (MirValueKind::Unknown, Some(StdKind::Map)),
            _ => (mir_kind_from_type_node(type_node), None),
        },
        ast::TypeNodeKind::Array(_) | ast::TypeNodeKind::Tuple(_) => (MirValueKind::Array, None),
        ast::TypeNodeKind::Optional(inner)
        | ast::TypeNodeKind::Parenthesized(inner)
        | ast::TypeNodeKind::Readonly(inner)
        | ast::TypeNodeKind::Rest(inner) => payload_kind_from_type_node(inner),
        _ => (mir_kind_from_type_node(type_node), None),
    }
}

mod lowering;
