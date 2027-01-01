//! Core expression shapes of the desugared IR.
//!
//! Input: typed expressions produced by `crate::lower`.
//! Output: explicit constants, operators, calls, closures, enum operations,
//! runtime type checks, and block expressions consumed by backends and the
//! evaluator.

use super::*;

/// One exact capability key carried by the separate capability channel.
///
/// `TypeId` is program-local and therefore remains stable across every backend
/// for the same lowering. Tags are part of the key; no subtype matching is
/// performed at runtime.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CoreCapability {
    /// Capability type identity in the semantic arena.
    pub ty: TypeId,
    /// Optional compile-time tag.
    pub tag: Option<String>,
}

impl CoreCapability {
    /// Stable textual key used by the JavaScript capability bags.
    pub fn runtime_key(&self) -> String {
        let tag = self.tag.as_deref().unwrap_or("");
        format!("{}:{tag}", self.ty.0)
    }
}

/// One capability value supplied alongside, and independently from, call
/// arguments. The key records what slot the value fills; `value` evaluates to
/// the provider instance.
#[derive(Clone, Debug)]
pub struct CoreCapabilityArgument {
    /// Exact capability slot key.
    pub key: CoreCapability,
    /// Provider expression evaluated before the call.
    pub value: Box<CoreExpr>,
}

/// One typed Core IR expression.
#[derive(Clone, Debug)]
pub struct CoreExpr {
    /// Expression shape.
    pub kind: CoreExprKind,
    /// Static type of the expression.
    pub ty: TypeId,
    /// Source location.
    pub span: Span,
}

/// Compile-time constant value.
#[derive(Clone, Debug, PartialEq)]
pub enum CoreConst {
    /// Signed 64-bit integer.
    Int(i64),
    /// IEEE-754 double stored as raw bits for exact equality.
    Float(u64),
    /// UTF-8 string.
    String(String),
    /// Boolean value.
    Bool(bool),
    /// Null literal.
    Null,
    /// Undefined literal.
    Undefined,
    /// RegExp literal pattern and flags.
    RegExp {
        /// Regular expression source.
        pattern: String,
        /// Regular expression flags.
        flags: String,
    },
}

impl CoreConst {
    /// Builds a float constant from an `f64`.
    pub fn float(value: f64) -> Self {
        Self::Float(value.to_bits())
    }

    /// Decodes a float constant.
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Self::Float(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }
}

/// Unary operators with explicit numeric types.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CoreUnaryOp {
    /// Checked 64-bit integer negation.
    IntNeg,
    /// IEEE-754 float negation.
    FloatNeg,
    /// Boolean logical negation.
    BoolNot,
    /// Bitwise complement of a 64-bit integer.
    IntBitNot,
}

/// Binary operators with explicit numeric types.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CoreBinaryOp {
    /// Checked integer addition.
    IntAdd,
    /// Checked integer subtraction.
    IntSub,
    /// Checked integer multiplication.
    IntMul,
    /// Truncating integer division.
    IntDiv,
    /// Integer remainder.
    IntRem,
    /// Checked integer exponentiation.
    IntPow,
    /// Float addition.
    FloatAdd,
    /// Float subtraction.
    FloatSub,
    /// Float multiplication.
    FloatMul,
    /// Float division.
    FloatDiv,
    /// Float remainder.
    FloatRem,
    /// Float exponentiation.
    FloatPow,
    /// Bitwise AND.
    IntBitAnd,
    /// Bitwise OR.
    IntBitOr,
    /// Bitwise XOR.
    IntBitXor,
    /// Left shift.
    IntShl,
    /// Arithmetic right shift.
    IntShr,
    /// Unsigned right shift.
    IntUshr,
    /// String concatenation.
    StringConcat,
    /// Structural/value equality.
    Eq,
    /// Structural/value inequality.
    Ne,
    /// Less-than comparison.
    Lt,
    /// Less-than-or-equal comparison.
    Le,
    /// Greater-than comparison.
    Gt,
    /// Greater-than-or-equal comparison.
    Ge,
    /// Short-circuiting logical AND.
    LogicalAnd,
    /// Short-circuiting logical OR.
    LogicalOr,
    /// Short-circuiting nullish coalescing.
    NullishCoalesce,
}

/// Compact runtime type description used by `instanceof` and checked casts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeTypeDesc {
    /// Primitive `Int`.
    Int,
    /// Primitive `Float`.
    Float,
    /// Primitive `String`.
    String,
    /// Primitive `Boolean`.
    Bool,
    /// `null`.
    Null,
    /// `undefined`.
    Undefined,
    /// Class instance type identified by handle and display name.
    Class(ClassId, String),
    /// Interface instance type identified by symbol and display name.
    Interface(SymbolId, String),
    /// Enum value type identified by handle and display name.
    Enum(EnumId, String),
    /// Union of alternatives.
    Union(Vec<RuntimeTypeDesc>),
    /// Intersection of requirements.
    Intersection(Vec<RuntimeTypeDesc>),
    /// `unknown` / unsupported dynamic check (matches any value).
    Unknown,
}

/// Core expression shapes.
#[derive(Clone, Debug)]
pub enum CoreExprKind {
    /// Compile-time constant.
    Const(CoreConst),
    /// Local variable read.
    Local(LocalId),
    /// Module global read.
    Global(GlobalId),
    /// Reference to a lowered function.
    FuncRef(FuncId),
    /// Reference to a lowered class constructor object.
    ClassRef(ClassId),
    /// Current method/constructor receiver.
    This,
    /// Base-class receiver (used by `super` calls).
    Super,
    /// Reference to a standard-library entity.
    StdBuiltin {
        /// Standard-library module specifier.
        module: String,
        /// Exported entity name.
        name: String,
    },
    /// Typed unary operation.
    Unary {
        /// Operator.
        op: CoreUnaryOp,
        /// Operand.
        operand: Box<CoreExpr>,
    },
    /// Typed binary operation.
    Binary {
        /// Operator.
        op: CoreBinaryOp,
        /// Left operand.
        left: Box<CoreExpr>,
        /// Right operand.
        right: Box<CoreExpr>,
    },
    /// Direct call through a callee expression.
    Call {
        /// Function value or builtin callee.
        callee: Box<CoreExpr>,
        /// Evaluated arguments.
        args: Vec<CoreExpr>,
    },
    /// Invokes a value that is statically known to use the effect stepper
    /// protocol (for example the callback in an inlined `Array.map` loop),
    /// driving it through the enclosing effectful state machine.
    CallEffect {
        callee: Box<CoreExpr>,
        args: Vec<CoreExpr>,
        capabilities: Vec<CoreCapabilityArgument>,
    },
    /// Performs an algebraic-effect operation. The expression suspends the
    /// enclosing stepper and evaluates to the value supplied to `resume`.
    PerformEffect {
        effect_id: TypeId,
        operation: String,
        args: Vec<CoreExpr>,
    },
    /// Resumes the body of the innermost enclosing effect handler. The emitter
    /// turns this into a recursive step of that try's deep-handler driver.
    /// `is_throw` selects `ctx.throw(error)` (inject the error at the
    /// suspended `PerformEffect` site) instead of `ctx.resume(value)`.
    ResumeEffect {
        value: Box<CoreExpr>,
        is_throw: bool,
        is_async: bool,
    },
    /// Value payload of a non-local `return` originating in a synthetic
    /// try-body stepper. Such a return is carried as a control completion
    /// through `resume(...)` and converted back to a normal return at the real
    /// function boundary; it is never evaluated as an ordinary expression.
    EffectControlValue { value: Option<Box<CoreExpr>> },
    /// Runtime check that a value is an array. Used by the inlined effectful
    /// `flatMap` loop to decide whether a callback result must be flattened.
    IsArray(Box<CoreExpr>),
    /// Call carrying a dedicated capability bag. `args` contains only source
    /// arguments, so optional/default/rest parameter positions are untouched.
    CallCap {
        /// Function value or builtin callee.
        callee: Box<CoreExpr>,
        /// Evaluated source arguments.
        args: Vec<CoreExpr>,
        /// Independent capability channel.
        capabilities: Vec<CoreCapabilityArgument>,
    },
    /// Argument expansion. `length` is present for fixed tuples.
    Spread {
        value: Box<CoreExpr>,
        length: Option<usize>,
    },
    /// Construct a class held in a first-class value using sema's per-class slots.
    NewValue {
        callee: Box<CoreExpr>,
        args: Vec<CoreExpr>,
        targets: Vec<(ClassId, Option<FuncId>)>,
    },
    /// Construct through a widened class value with a capability bag.
    NewValueCap {
        callee: Box<CoreExpr>,
        args: Vec<CoreExpr>,
        targets: Vec<(ClassId, Option<FuncId>)>,
        capabilities: Vec<CoreCapabilityArgument>,
    },
    /// Dynamic method or static method call.
    CallMethod {
        /// Receiver expression.
        object: Box<CoreExpr>,
        /// Runtime method key: a plain name or a statically selected overload slot.
        method: String,
        /// Whether the receiver is optional (`?.`).
        optional: bool,
        /// Evaluated arguments.
        args: Vec<CoreExpr>,
    },
    /// Method call carrying capabilities independently from source arguments.
    CallMethodCap {
        object: Box<CoreExpr>,
        method: String,
        optional: bool,
        args: Vec<CoreExpr>,
        capabilities: Vec<CoreCapabilityArgument>,
    },
    /// Class instantiation or a base constructor call on the current receiver.
    New {
        /// Instantiated class.
        class: ClassId,
        /// Selected constructor, when explicit.
        ctor: Option<FuncId>,
        /// Reuse the current receiver for `super(...)`.
        is_super: bool,
        /// Evaluated arguments.
        args: Vec<CoreExpr>,
    },
    /// Class instantiation whose constructor receives a capability bag.
    NewCap {
        class: ClassId,
        ctor: Option<FuncId>,
        is_super: bool,
        args: Vec<CoreExpr>,
        capabilities: Vec<CoreCapabilityArgument>,
    },
    /// Reads one exact slot from the enclosing function's capability channel.
    Capability {
        /// Exact capability key.
        key: CoreCapability,
    },
    /// Named member read.
    MemberGet {
        /// Receiver expression.
        object: Box<CoreExpr>,
        /// Member name.
        member: String,
        /// Whether the receiver is optional (`?.`).
        optional: bool,
    },
    /// Bound overload set. Calling this internal selector with an Int index
    /// returns the exact virtual method value in that slot.
    MethodGroup {
        /// Receiver evaluated once when the set is bound.
        object: Box<CoreExpr>,
        /// Ordered runtime dispatch slots, never source-name overload aliases.
        slots: Vec<String>,
        /// Whether the receiver is optional (`?.`).
        optional: bool,
    },
    /// Indexed read.
    IndexGet {
        /// Container expression.
        object: Box<CoreExpr>,
        /// Index expression.
        index: Box<CoreExpr>,
        /// Whether the receiver is optional.
        optional: bool,
    },
    /// Array literal.
    MakeArray(Vec<CoreExpr>),
    /// Tuple literal.
    MakeTuple {
        /// Whether the tuple is `readonly`.
        is_readonly: bool,
        /// Element expressions.
        elements: Vec<CoreExpr>,
    },
    /// Closure construction capturing outer locals.
    MakeClosure {
        /// Function body handle.
        func: FuncId,
        /// Outer local slots captured in declaration order.
        captures: Vec<LocalId>,
    },
    /// Tagged enum construction.
    MakeEnum {
        /// Enum handle.
        enum_id: EnumId,
        /// Variant index.
        variant: usize,
        /// Evaluated payload values.
        payload: Vec<CoreExpr>,
    },
    /// Reads the numeric variant tag of an enum value.
    EnumTag(Box<CoreExpr>),
    /// Reads one payload field of an enum value.
    EnumField {
        /// Enum value expression.
        value: Box<CoreExpr>,
        /// Payload index.
        index: usize,
    },
    /// Runtime `instanceof` check.
    InstanceOf {
        /// Checked value.
        value: Box<CoreExpr>,
        /// Target runtime type description.
        target: RuntimeTypeDesc,
    },
    /// Checked cast that traps when the runtime type does not match.
    CheckedCast {
        /// Cast value.
        value: Box<CoreExpr>,
        /// Target runtime type description.
        target: RuntimeTypeDesc,
    },
    /// Awaits a promise-like value.
    Await(Box<CoreExpr>),
    /// Produces one generator value.
    Yield {
        /// Whether this is `yield*`.
        delegate: bool,
        /// Optional yielded value.
        value: Option<Box<CoreExpr>>,
    },
    /// Ternary conditional.
    Conditional {
        /// Condition.
        cond: Box<CoreExpr>,
        /// Result when truthy.
        then_expr: Box<CoreExpr>,
        /// Result when falsy.
        else_expr: Box<CoreExpr>,
    },
    /// Statement block used as an expression.
    BlockExpr {
        /// Executed statements.
        stmts: Vec<CoreStmt>,
        /// Final value expression.
        tail: Box<CoreExpr>,
    },
}

impl CoreExpr {
    /// Convenience constructor for an integer constant expression.
    pub fn int(value: i64, ty: TypeId, span: Span) -> Self {
        Self {
            kind: CoreExprKind::Const(CoreConst::Int(value)),
            ty,
            span,
        }
    }

    /// Convenience constructor for a boolean constant expression.
    pub fn boolean(value: bool, ty: TypeId, span: Span) -> Self {
        Self {
            kind: CoreExprKind::Const(CoreConst::Bool(value)),
            ty,
            span,
        }
    }

    /// Convenience constructor for an undefined constant expression.
    pub fn undefined(ty: TypeId, span: Span) -> Self {
        Self {
            kind: CoreExprKind::Const(CoreConst::Undefined),
            ty,
            span,
        }
    }
}
