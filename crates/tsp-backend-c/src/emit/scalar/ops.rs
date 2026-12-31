//! C expression generation for scalar operators.
//!
//! Literals, truthiness, equality, unary operators, and the non-short-circuit
//! binary operators are lowered here so the standalone and fast emitters share
//! one definition of the arithmetic and trap semantics.

use tsp_ir::{CoreBinaryOp, CoreUnaryOp};

use super::{ScalarBackend, ScalarKind};

/// A lowered scalar expression and whether it references `libm`.
pub(crate) struct ScalarBinary {
    pub(crate) code: String,
    pub(crate) needs_math: bool,
}

/// Returns a C expression that tests `expression` for truthiness.
pub(crate) fn truthy_c(
    kind: ScalarKind,
    expression: &str,
    backend: ScalarBackend,
) -> Option<String> {
    match kind {
        ScalarKind::Int => Some(format!("({expression} != INT64_C(0))")),
        ScalarKind::Float => Some(format!(
            "({expression} != 0.0 && {expression} == {expression})"
        )),
        ScalarKind::Bool => Some(format!("({expression})")),
        ScalarKind::String if backend.supports_strings() => {
            Some(format!("tsp_sa_truthy_string({expression})"))
        }
        ScalarKind::Undefined => Some("false".to_string()),
        ScalarKind::String | ScalarKind::Void => None,
    }
}

/// Returns a C expression that compares two values of the same scalar kind.
pub(crate) fn equality_c(
    left_kind: ScalarKind,
    right_kind: ScalarKind,
    left: &str,
    right: &str,
    backend: ScalarBackend,
) -> Option<String> {
    if left_kind != right_kind {
        return None;
    }
    match left_kind {
        ScalarKind::Int | ScalarKind::Float | ScalarKind::Bool | ScalarKind::Undefined => {
            Some(format!("({left} == {right})"))
        }
        ScalarKind::String if backend.supports_strings() => {
            Some(format!("(tsp_sa_strcmp_utf16({left}, {right}) == 0)"))
        }
        ScalarKind::String | ScalarKind::Void => None,
    }
}

/// Lowers the value-producing unary operators.  `BoolNot` depends on the
/// caller's extended truthiness for class and array holders, so it is handled
/// by the emitters.
pub(crate) fn unary_c(
    op: CoreUnaryOp,
    kind: ScalarKind,
    operand: &str,
    backend: ScalarBackend,
) -> Option<String> {
    match op {
        CoreUnaryOp::IntNeg => (kind == ScalarKind::Int).then(|| backend.helper("ineg", operand)),
        CoreUnaryOp::FloatNeg => (kind == ScalarKind::Float).then(|| format!("(-{operand})")),
        CoreUnaryOp::IntBitNot => (kind == ScalarKind::Int).then(|| int_bit_not(operand, backend)),
        CoreUnaryOp::BoolNot => None,
    }
}

fn int_bit_not(operand: &str, backend: ScalarBackend) -> String {
    match backend {
        ScalarBackend::Standalone => format!("tsp_sa_i64(~tsp_sa_u64({operand}))"),
        ScalarBackend::Fast => format!("(int64_t)~(uint64_t)({operand})"),
    }
}

fn int_bit_binary(operator: &str, left: &str, right: &str, backend: ScalarBackend) -> String {
    match backend {
        ScalarBackend::Standalone => {
            format!("tsp_sa_i64(tsp_sa_u64({left}) {operator} tsp_sa_u64({right}))")
        }
        ScalarBackend::Fast => {
            format!("(int64_t)((uint64_t)({left}) {operator} (uint64_t)({right}))")
        }
    }
}

/// Lowers a non-short-circuiting scalar binary operator.
///
/// `LogicalAnd` and `LogicalOr` steer control flow in the emitters and
/// `StringConcat`/`NullishCoalesce` are outside every native scalar subset;
/// all of those return `None` here.
pub(crate) fn binary_c(
    op: CoreBinaryOp,
    left_kind: ScalarKind,
    right_kind: ScalarKind,
    left: &str,
    right: &str,
    backend: ScalarBackend,
) -> Option<ScalarBinary> {
    let same = |expected: ScalarKind| left_kind == expected && right_kind == expected;
    let helper = |name: &str| {
        Some(ScalarBinary {
            code: backend.helper(name, &format!("{left}, {right}")),
            needs_math: false,
        })
    };
    let plain = |code: String| {
        Some(ScalarBinary {
            code,
            needs_math: false,
        })
    };
    match op {
        CoreBinaryOp::IntAdd if same(ScalarKind::Int) => helper("iadd"),
        CoreBinaryOp::IntSub if same(ScalarKind::Int) => helper("isub"),
        CoreBinaryOp::IntMul if same(ScalarKind::Int) => helper("imul"),
        CoreBinaryOp::IntDiv if same(ScalarKind::Int) => helper("idiv"),
        CoreBinaryOp::IntRem if same(ScalarKind::Int) => helper("irem"),
        CoreBinaryOp::IntPow if same(ScalarKind::Int) => helper("ipow"),
        CoreBinaryOp::IntBitAnd if same(ScalarKind::Int) => {
            plain(int_bit_binary("&", left, right, backend))
        }
        CoreBinaryOp::IntBitOr if same(ScalarKind::Int) => {
            plain(int_bit_binary("|", left, right, backend))
        }
        CoreBinaryOp::IntBitXor if same(ScalarKind::Int) => {
            plain(int_bit_binary("^", left, right, backend))
        }
        CoreBinaryOp::IntShl if same(ScalarKind::Int) => helper("shl"),
        CoreBinaryOp::IntShr if same(ScalarKind::Int) => helper("shr"),
        CoreBinaryOp::IntUshr if same(ScalarKind::Int) => helper("ushr"),
        CoreBinaryOp::FloatAdd if same(ScalarKind::Float) => plain(format!("({left} + {right})")),
        CoreBinaryOp::FloatSub if same(ScalarKind::Float) => plain(format!("({left} - {right})")),
        CoreBinaryOp::FloatMul if same(ScalarKind::Float) => plain(format!("({left} * {right})")),
        CoreBinaryOp::FloatDiv if same(ScalarKind::Float) => plain(format!("({left} / {right})")),
        CoreBinaryOp::FloatRem if same(ScalarKind::Float) => Some(ScalarBinary {
            code: backend.helper("frem", &format!("{left}, {right}")),
            needs_math: matches!(backend, ScalarBackend::Standalone),
        }),
        CoreBinaryOp::FloatPow if same(ScalarKind::Float) => Some(ScalarBinary {
            code: backend.helper("fpow", &format!("{left}, {right}")),
            needs_math: matches!(backend, ScalarBackend::Standalone),
        }),
        CoreBinaryOp::Eq | CoreBinaryOp::Ne => {
            let equal = equality_c(left_kind, right_kind, left, right, backend)?;
            plain(if op == CoreBinaryOp::Eq {
                format!("({equal})")
            } else {
                format!("(!({equal}))")
            })
        }
        CoreBinaryOp::Lt | CoreBinaryOp::Le | CoreBinaryOp::Gt | CoreBinaryOp::Ge => {
            let operator = match op {
                CoreBinaryOp::Lt => "<",
                CoreBinaryOp::Le => "<=",
                CoreBinaryOp::Gt => ">",
                CoreBinaryOp::Ge => ">=",
                _ => return None,
            };
            if left_kind != right_kind {
                return None;
            }
            match left_kind {
                ScalarKind::Int | ScalarKind::Float => plain(match backend {
                    ScalarBackend::Standalone => format!("{left} {operator} {right}"),
                    ScalarBackend::Fast => format!("({left} {operator} {right})"),
                }),
                ScalarKind::String if backend.supports_strings() => {
                    let comparison = format!("tsp_sa_strcmp_utf16({left}, {right})");
                    plain(format!("({comparison} {operator} 0)"))
                }
                _ => None,
            }
        }
        CoreBinaryOp::LogicalAnd
        | CoreBinaryOp::LogicalOr
        | CoreBinaryOp::StringConcat
        | CoreBinaryOp::NullishCoalesce => None,
        _ => None,
    }
}
