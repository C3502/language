//! Target-independent mid-level representation consumed by native emitters.
//!
//! The lowering step translates the macro-expanded AST into a flat command
//! list with structured control flow. The first native milestone only covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.

use tsp::ast::{self, AssignmentOperator, BinaryOperator, UnaryOperator};
use tsp::ast_helpers::{collect_binding_names, statement_kind_label as statement_kind_name};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use tsp::{Diagnostic, Span};

mod model;

use model::MirBuilder;
pub use model::{
    LowerOptions, LowerResult, MirArraySegment, MirCallArg, MirCatchClause, MirClassInfo,
    MirExprId, MirExpression, MirForInitializer, MirFunctionDecl, MirInterfaceInfo,
    MirIterablePlan, MirLiteral, MirMatchArm, MirMatchBody, MirModule, MirPromiseCombinator,
    MirSpecialTest, MirStatement, MirTarget, MirTypeDesc, MirValueKind,
};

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
            | "Object"
            | "Array"
            | "Iterator"
            | "Console"
            | "Process"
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
/// `IteratorResult<T>`, `Iterator<T>`, `Iterator.Object<T>`, `Iterable<T>`,
/// `ReadonlySetLike<T>`, `Set<T>`, `Array<T>` and `ReadonlyArray<T>`.
fn iterator_result_element_kind(type_node: &ast::TypeNode) -> MirValueKind {
    match &type_node.kind {
        ast::TypeNodeKind::Named { name, arguments } => {
            let container = matches!(
                name.name.as_str(),
                "IteratorResult"
                    | "Iterator"
                    | "Iterator.Object"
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
