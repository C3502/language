//! Built-in and protocol-based operator checking.
//!
//! Implements unary, update, binary, and compound-assignment operators.
//! Primitive numeric operations obey strict `Int` / `Float` separation (with
//! integer literals adapting only inside explicit numeric contexts), bitwise
//! operations require integers, logical operators require `Boolean`, and
//! custom classes/interfaces dispatch through fixed `std/operator` protocols.

use tsp_syntax::ast::{AssignOp, BinaryOp, Expr, InterfaceMember, UnaryOp, UpdateOp};

use super::{DeclRef, ResolvedCall, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{LiteralTypeValue, Type, TypeId};

/// Numeric family of a built-in numeric type.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum NumericKind {
    Int,
    Float,
}

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Primitive type helpers shared with expression checking
    // ------------------------------------------------------------------

    pub(crate) fn nominal_primitive(&mut self, symbol: Option<SymbolId>) -> TypeId {
        symbol
            .map(|symbol| self.arena_mut().nominal(symbol, Vec::new()))
            .unwrap_or(TypeId::UNKNOWN)
    }

    pub(crate) fn boolean_type(&mut self) -> TypeId {
        self.nominal_primitive(self.well_known().boolean)
    }

    pub(crate) fn int_type(&mut self) -> TypeId {
        self.nominal_primitive(self.well_known().int)
    }

    pub(crate) fn float_type(&mut self) -> TypeId {
        self.nominal_primitive(self.well_known().float)
    }

    pub(crate) fn string_type(&mut self) -> TypeId {
        self.nominal_primitive(self.well_known().string)
    }

    pub(crate) fn is_integer_nominal(&self, symbol: SymbolId) -> bool {
        let wk = self.well_known();
        wk.is_int(symbol) || wk.int_range(symbol).is_some()
    }

    pub(crate) fn is_float_nominal(&self, symbol: SymbolId) -> bool {
        let wk = self.well_known();
        wk.is_float(symbol) || wk.float32 == Some(symbol)
    }

    pub(crate) fn is_integer_like(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Literal(LiteralTypeValue::Int(_)) => true,
            Type::Nominal { symbol, .. } => self.is_integer_nominal(*symbol),
            _ => false,
        }
    }

    pub(crate) fn is_float_like(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Literal(LiteralTypeValue::FloatBits(_)) => true,
            Type::Nominal { symbol, .. } => self.is_float_nominal(*symbol),
            _ => false,
        }
    }

    pub(crate) fn is_numeric_like(&self, ty: TypeId) -> bool {
        self.is_integer_like(ty) || self.is_float_like(ty)
    }

    pub(crate) fn is_string_like(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Literal(LiteralTypeValue::String(_)) => true,
            Type::Nominal { symbol, .. } => self.well_known().is_string(*symbol),
            _ => false,
        }
    }

    pub(crate) fn is_boolean_like(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Literal(LiteralTypeValue::Bool(_)) => true,
            Type::Nominal { symbol, .. } => self.well_known().is_boolean(*symbol),
            _ => false,
        }
    }

    fn numeric_kind(&self, ty: TypeId) -> Option<(NumericKind, Option<SymbolId>, bool)> {
        match self.arena().get(ty) {
            Type::Literal(LiteralTypeValue::Int(_)) => Some((NumericKind::Int, None, true)),
            Type::Literal(LiteralTypeValue::FloatBits(_)) => Some((NumericKind::Float, None, true)),
            Type::Nominal { symbol, .. } => {
                if self.is_integer_nominal(*symbol) {
                    Some((NumericKind::Int, Some(*symbol), false))
                } else if self.is_float_nominal(*symbol) {
                    Some((NumericKind::Float, Some(*symbol), false))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_custom_nominal(&self, ty: TypeId) -> bool {
        match self.arena().get(ty) {
            Type::Nominal { .. } => !self.is_builtin_value(ty),
            Type::Intersection(_) | Type::TypeParam { .. } => true,
            _ => false,
        }
    }

    fn is_builtin_value(&self, ty: TypeId) -> bool {
        if self.is_numeric_like(ty) || self.is_string_like(ty) || self.is_boolean_like(ty) {
            return true;
        }
        matches!(
            self.arena().get(ty),
            Type::Literal(_)
                | Type::Unknown
                | Type::Error
                | Type::Never
                | Type::Void
                | Type::Null
                | Type::Undefined
        )
    }

    // ------------------------------------------------------------------
    // Unary, update, binary, and compound assignment entry points
    // ------------------------------------------------------------------

    /// Checks a prefix unary operator expression.
    pub(crate) fn check_unary_op(&mut self, expr: &Expr, op: UnaryOp, operand: &Expr) -> TypeId {
        let operand_ty = self.synth_expr(operand);
        if operand_ty == TypeId::ERROR {
            return TypeId::ERROR;
        }
        if operand_ty == TypeId::UNKNOWN {
            return TypeId::UNKNOWN;
        }
        match op {
            UnaryOp::Plus => {
                if self.is_numeric_like(operand_ty) {
                    operand_ty
                } else {
                    self.dispatch_unary_protocol(expr, operand_ty, "Positive", "positive")
                }
            }
            UnaryOp::Minus => match self.arena().get(operand_ty).clone() {
                Type::Literal(LiteralTypeValue::Int(value)) => match value.checked_neg() {
                    Some(negative) => self
                        .arena_mut()
                        .intern(Type::Literal(LiteralTypeValue::Int(negative))),
                    None => self.int_type(),
                },
                Type::Literal(LiteralTypeValue::FloatBits(bits)) => {
                    let value = -f64::from_bits(bits);
                    self.arena_mut()
                        .intern(Type::Literal(LiteralTypeValue::float(value)))
                }
                _ if self.is_numeric_like(operand_ty) => operand_ty,
                _ => self.dispatch_unary_protocol(expr, operand_ty, "Negation", "negate"),
            },
            UnaryOp::Not => {
                if self.is_boolean_like(operand_ty) {
                    self.boolean_type()
                } else {
                    self.dispatch_unary_protocol(expr, operand_ty, "LogicalNot", "not")
                }
            }
            UnaryOp::BitwiseNot => {
                if self.is_integer_like(operand_ty) {
                    match self.arena().get(operand_ty) {
                        Type::Literal(LiteralTypeValue::Int(_)) => self.int_type(),
                        _ => operand_ty,
                    }
                } else if self.is_float_like(operand_ty) {
                    self.error(
                        "E3020",
                        "bitwise complement `~` is only defined for integer types",
                        operand.span,
                    );
                    TypeId::ERROR
                } else {
                    self.dispatch_unary_protocol(expr, operand_ty, "BitwiseNot", "bitwiseNot")
                }
            }
        }
    }

    /// Checks `++` / `--`; `operand_ty` has already been synthesized and
    /// checked for writability by the expression checker.
    pub(crate) fn check_update_op(
        &mut self,
        expr: &Expr,
        op: UpdateOp,
        operand_ty: TypeId,
    ) -> TypeId {
        if operand_ty == TypeId::ERROR || operand_ty == TypeId::UNKNOWN {
            return operand_ty;
        }
        if self.is_numeric_like(operand_ty) {
            return operand_ty;
        }
        let (protocol_name, method) = match op {
            UpdateOp::Increment => ("Addition", "add"),
            UpdateOp::Decrement => ("Subtraction", "subtract"),
        };
        if let Some((protocol, args)) = self.named_protocol(operand_ty, protocol_name) {
            let one = self
                .arena_mut()
                .intern(Type::Literal(LiteralTypeValue::Int(1)));
            return self.dispatch_protocol(expr, protocol, method, operand_ty, args, &[one]);
        }
        self.error(
            "E3021",
            format!(
                "update operator is not defined for type `{}`",
                self.display(operand_ty)
            ),
            expr.span,
        )
    }

    /// Checks one binary operator expression.
    pub(crate) fn check_binary_op(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let expected_numeric = expected.filter(|ty| {
            matches!(self.arena().get(*ty), Type::Nominal { symbol, .. } if self.is_float_nominal(*symbol))
        });
        let left_expected = if matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Divide
                | BinaryOp::Remainder
                | BinaryOp::Exponent
        ) {
            expected_numeric
        } else {
            None
        };
        let right_expected = if matches!(op, BinaryOp::NullishCoalescing) {
            expected
        } else {
            left_expected
        };
        let left_ty = self.check_expr(left, left_expected);
        let right_ty = self.check_expr(right, right_expected);
        self.eval_binary(expr, op, left_ty, right_ty, expected)
    }

    /// Checks a compound assignment such as `+=` or `??=` and validates that
    /// the operation result is assignable back to `left_ty`.
    pub(crate) fn check_compound_assign(
        &mut self,
        expr: &Expr,
        op: AssignOp,
        read_ty: TypeId,
        write_ty: TypeId,
        right: &Expr,
    ) -> TypeId {
        if read_ty == TypeId::ERROR || write_ty == TypeId::ERROR {
            self.synth_expr(right);
            return TypeId::ERROR;
        }
        let binary = match op {
            AssignOp::Assign => return write_ty,
            AssignOp::AddAssign => BinaryOp::Add,
            AssignOp::SubtractAssign => BinaryOp::Subtract,
            AssignOp::MultiplyAssign => BinaryOp::Multiply,
            AssignOp::DivideAssign => BinaryOp::Divide,
            AssignOp::RemainderAssign => BinaryOp::Remainder,
            AssignOp::ExponentAssign => BinaryOp::Exponent,
            AssignOp::ShiftLeftAssign => BinaryOp::ShiftLeft,
            AssignOp::ShiftRightAssign => BinaryOp::ShiftRight,
            AssignOp::ShiftRightUnsignedAssign => BinaryOp::ShiftRightUnsigned,
            AssignOp::BitwiseAndAssign => BinaryOp::BitwiseAnd,
            AssignOp::BitwiseOrAssign => BinaryOp::BitwiseOr,
            AssignOp::BitwiseXorAssign => BinaryOp::BitwiseXor,
            AssignOp::LogicalAndAssign => BinaryOp::LogicalAnd,
            AssignOp::LogicalOrAssign => BinaryOp::LogicalOr,
            AssignOp::NullishAssign => BinaryOp::NullishCoalescing,
        };
        let right_expected = if matches!(binary, BinaryOp::LogicalAnd | BinaryOp::LogicalOr) {
            Some(self.boolean_type())
        } else if matches!(binary, BinaryOp::NullishCoalescing) {
            Some(self.strip_nullish(read_ty))
        } else {
            Some(read_ty)
        };
        let right_ty = self.check_expr(right, right_expected);
        let result = self.eval_binary(expr, binary, read_ty, right_ty, Some(write_ty));
        if result != TypeId::ERROR
            && result != TypeId::UNKNOWN
            && !self.is_assignable(result, write_ty)
        {
            let result_display = self.display(result);
            let left_display = self.display(write_ty);
            self.error(
                "E3022",
                format!(
                    "result type `{result_display}` of compound assignment is not assignable to `{left_display}`"
                ),
                expr.span,
            );
            return TypeId::ERROR;
        }
        write_ty
    }

    fn eval_binary(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        left_ty: TypeId,
        right_ty: TypeId,
        expected: Option<TypeId>,
    ) -> TypeId {
        if left_ty == TypeId::ERROR || right_ty == TypeId::ERROR {
            return TypeId::ERROR;
        }
        match op {
            BinaryOp::LogicalAnd | BinaryOp::LogicalOr => {
                return self.eval_logical(expr, op, left_ty, right_ty);
            }
            BinaryOp::NullishCoalescing => {
                return self.eval_nullish(expr, left_ty, right_ty, expected);
            }
            _ => {}
        }
        if left_ty == TypeId::UNKNOWN || right_ty == TypeId::UNKNOWN {
            return TypeId::UNKNOWN;
        }
        match op {
            BinaryOp::Equal
            | BinaryOp::NotEqual
            | BinaryOp::StrictEqual
            | BinaryOp::StrictNotEqual => {
                return self.eval_equality(expr, left_ty, right_ty);
            }
            BinaryOp::LessThan
            | BinaryOp::LessThanOrEqual
            | BinaryOp::GreaterThan
            | BinaryOp::GreaterThanOrEqual => {
                return self.eval_relational(expr, op, left_ty, right_ty);
            }
            _ => {}
        }
        if op == BinaryOp::Add && (self.is_string_like(left_ty) || self.is_string_like(right_ty)) {
            let string_ty = self.string_type();
            if !self.is_assignable(left_ty, string_ty) || !self.is_assignable(right_ty, string_ty) {
                let left_display = self.display(left_ty);
                let right_display = self.display(right_ty);
                self.error(
                    "E3023",
                    format!(
                        "string concatenation requires two strings, found `{left_display}` and `{right_display}`"
                    ),
                    expr.span,
                );
                return TypeId::ERROR;
            }
            return string_ty;
        }
        if self.is_numeric_like(left_ty) || self.is_numeric_like(right_ty) {
            return self.eval_numeric(expr, op, left_ty, right_ty);
        }
        if let Some((protocol_name, method)) = binary_protocol(op) {
            if self.is_custom_nominal(left_ty)
                || matches!(self.arena().get(left_ty), Type::TypeParam { .. })
            {
                if let Some((protocol, args)) = self.named_protocol(left_ty, protocol_name) {
                    return self.dispatch_protocol(
                        expr,
                        protocol,
                        method,
                        left_ty,
                        args,
                        &[right_ty],
                    );
                }
            }
        }
        let left_display = self.display(left_ty);
        let right_display = self.display(right_ty);
        self.error(
            "E3024",
            format!(
                "operator `{op:?}` is not defined for types `{left_display}` and `{right_display}`"
            ),
            expr.span,
        )
    }

    fn eval_logical(
        &mut self,
        expr: &Expr,
        _op: BinaryOp,
        left_ty: TypeId,
        right_ty: TypeId,
    ) -> TypeId {
        let boolean = self.boolean_type();
        let mut failed = false;
        for (ty, span) in [(left_ty, expr.span), (right_ty, expr.span)] {
            if ty != TypeId::ERROR && !self.is_assignable(ty, boolean) {
                let display = self.display(ty);
                self.error(
                    "E3025",
                    format!("logical operator requires `Boolean` operands, found `{display}`"),
                    span,
                );
                failed = true;
            }
        }
        if failed {
            TypeId::ERROR
        } else {
            boolean
        }
    }

    pub(crate) fn strip_nullish(&mut self, ty: TypeId) -> TypeId {
        match self.arena().get(ty).clone() {
            Type::Null | Type::Undefined => TypeId::NEVER,
            Type::Union(members) => {
                let kept: Vec<_> = members
                    .into_iter()
                    .filter(|member| {
                        !matches!(self.arena().get(*member), Type::Null | Type::Undefined)
                    })
                    .collect();
                self.arena_mut().union(&kept)
            }
            _ => ty,
        }
    }

    fn eval_nullish(
        &mut self,
        _expr: &Expr,
        left_ty: TypeId,
        right_ty: TypeId,
        _expected: Option<TypeId>,
    ) -> TypeId {
        let stripped = self.strip_nullish(left_ty);
        let result = self.arena_mut().union(&[stripped, right_ty]);
        if matches!(self.arena().get(result), Type::Union(_)) {
            self.widen_literal(result)
        } else {
            result
        }
    }

    fn eval_equality(&mut self, expr: &Expr, left_ty: TypeId, right_ty: TypeId) -> TypeId {
        if self.is_numeric_like(left_ty)
            && self.is_numeric_like(right_ty)
            && self.combine_numeric(left_ty, right_ty).is_err()
        {
            let left = self.display(left_ty);
            let right = self.display(right_ty);
            self.error(
                "E3031",
                format!(
                    "cannot mix numeric types `{left}` and `{right}` without an explicit conversion"
                ),
                expr.span,
            );
            return TypeId::ERROR;
        }
        if self.is_custom_nominal(left_ty) {
            if let Some((protocol, args)) = self.named_protocol(left_ty, "Equatable") {
                let _ =
                    self.dispatch_protocol(expr, protocol, "equals", left_ty, args, &[right_ty]);
            }
        }
        self.boolean_type()
    }

    fn eval_relational(
        &mut self,
        expr: &Expr,
        _op: BinaryOp,
        left_ty: TypeId,
        right_ty: TypeId,
    ) -> TypeId {
        if self.is_numeric_like(left_ty) || self.is_numeric_like(right_ty) {
            return match self.combine_numeric(left_ty, right_ty) {
                Ok(_) => self.boolean_type(),
                Err(()) => {
                    let left = self.display(left_ty);
                    let right = self.display(right_ty);
                    self.error(
                        "E3026",
                        format!(
                            "cannot compare numeric types `{left}` and `{right}` without an explicit conversion"
                        ),
                        expr.span,
                    );
                    TypeId::ERROR
                }
            };
        }
        if self.is_string_like(left_ty) && self.is_string_like(right_ty) {
            return self.boolean_type();
        }
        if self.is_custom_nominal(left_ty) {
            if let Some((protocol, args)) = self.named_protocol(left_ty, "Comparable") {
                let _ =
                    self.dispatch_protocol(expr, protocol, "compareTo", left_ty, args, &[right_ty]);
                return self.boolean_type();
            }
        }
        let left = self.display(left_ty);
        let right = self.display(right_ty);
        self.error(
            "E3027",
            format!("relational operator is not defined for `{left}` and `{right}`"),
            expr.span,
        )
    }

    fn eval_numeric(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        left_ty: TypeId,
        right_ty: TypeId,
    ) -> TypeId {
        let bitwise = matches!(
            op,
            BinaryOp::BitwiseAnd
                | BinaryOp::BitwiseOr
                | BinaryOp::BitwiseXor
                | BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
                | BinaryOp::ShiftRightUnsigned
        );
        if bitwise {
            let left_int = self
                .numeric_kind(left_ty)
                .is_some_and(|(kind, _, _)| kind == NumericKind::Int);
            let right_int = self
                .numeric_kind(right_ty)
                .is_some_and(|(kind, _, _)| kind == NumericKind::Int);
            if !left_int || !right_int {
                let left = self.display(left_ty);
                let right = self.display(right_ty);
                self.error(
                    "E3028",
                    format!(
                        "bitwise operator requires integer operands, found `{left}` and `{right}`"
                    ),
                    expr.span,
                );
                return TypeId::ERROR;
            }
            if matches!(
                op,
                BinaryOp::ShiftLeft | BinaryOp::ShiftRight | BinaryOp::ShiftRightUnsigned
            ) {
                return match self.numeric_kind(left_ty) {
                    Some((NumericKind::Int, Some(_), false)) => left_ty,
                    _ => self.int_type(),
                };
            }
            return match self.combine_numeric(left_ty, right_ty) {
                Ok(result) => result,
                Err(()) => {
                    let left = self.display(left_ty);
                    let right = self.display(right_ty);
                    self.error(
                        "E3029",
                        format!(
                            "cannot mix integer types `{left}` and `{right}` in bitwise operation"
                        ),
                        expr.span,
                    );
                    TypeId::ERROR
                }
            };
        }
        if !self.is_numeric_like(left_ty) || !self.is_numeric_like(right_ty) {
            let left = self.display(left_ty);
            let right = self.display(right_ty);
            self.error(
                "E3030",
                format!("numeric operator requires numeric operands, found `{left}` and `{right}`"),
                expr.span,
            );
            return TypeId::ERROR;
        }
        match self.combine_numeric(left_ty, right_ty) {
            Ok(result) => result,
            Err(()) => {
                let left = self.display(left_ty);
                let right = self.display(right_ty);
                self.error(
                    "E3031",
                    format!(
                        "cannot mix numeric types `{left}` and `{right}` without an explicit conversion"
                    ),
                    expr.span,
                );
                TypeId::ERROR
            }
        }
    }

    fn combine_numeric(&mut self, left: TypeId, right: TypeId) -> Result<TypeId, ()> {
        let Some((left_kind, left_symbol, _)) = self.numeric_kind(left) else {
            return Err(());
        };
        let Some((right_kind, right_symbol, _)) = self.numeric_kind(right) else {
            return Err(());
        };
        if left_kind != right_kind {
            return Err(());
        }
        match (left_symbol, right_symbol) {
            (Some(left_symbol), Some(right_symbol)) => {
                if left_symbol == right_symbol {
                    Ok(left)
                } else {
                    Err(())
                }
            }
            (Some(_), None) => Ok(left),
            (None, Some(_)) => Ok(right),
            (None, None) => Ok(match left_kind {
                NumericKind::Int => self.int_type(),
                NumericKind::Float => self.float_type(),
            }),
        }
    }

    // ------------------------------------------------------------------
    // Fixed protocol dispatch
    // ------------------------------------------------------------------

    pub(crate) fn named_protocol(
        &mut self,
        receiver_ty: TypeId,
        protocol_name: &str,
    ) -> Option<(SymbolId, Vec<TypeId>)> {
        let protocol = self.protocols.get(protocol_name)?;
        let args = self.find_protocol_implementation(receiver_ty, protocol)?;
        Some((protocol, args))
    }

    fn dispatch_unary_protocol(
        &mut self,
        expr: &Expr,
        receiver_ty: TypeId,
        protocol_name: &str,
        method: &str,
    ) -> TypeId {
        if let Some((protocol, args)) = self.named_protocol(receiver_ty, protocol_name) {
            return self.dispatch_protocol(expr, protocol, method, receiver_ty, args, &[]);
        }
        let display = self.display(receiver_ty);
        self.error(
            "E3032",
            format!("unary operator `{method}` is not defined for type `{display}`"),
            expr.span,
        )
    }

    /// Dispatches to one method of a `std/operator` protocol implementation.
    ///
    /// The protocol's method signature is lowered from its interface
    /// declaration, substituted with `protocol_args`, and specialized so
    /// `this` denotes `receiver_ty`.
    pub(crate) fn dispatch_protocol(
        &mut self,
        expr: &Expr,
        protocol: SymbolId,
        method: &str,
        receiver_ty: TypeId,
        protocol_args: Vec<TypeId>,
        operands: &[TypeId],
    ) -> TypeId {
        let info = self.analysis.symbols.symbol(protocol);
        let Some(decl_node) = info.decl_node else {
            return TypeId::UNKNOWN;
        };
        let Some(DeclRef::Interface(interface)) =
            self.decls.get(&(info.module, decl_node)).copied()
        else {
            return TypeId::UNKNOWN;
        };
        let interface = interface.clone();
        let base_scope = self.symbol_binding_scope(protocol);
        let scope = self.type_scope_for_params(&interface.type_params, base_scope);
        let mut env = crate::ty::TypeEnv::new(scope);
        for (param, arg) in interface.type_params.iter().zip(protocol_args) {
            let Some(symbol) = self.world.span_symbols.get(&param.name.span).copied() else {
                continue;
            };
            env.subst.insert(symbol, arg);
        }
        let mut found = None;
        for member in &interface.members {
            if let InterfaceMember::Method {
                name,
                params,
                return_type,
                ..
            } = member
            {
                if name.name == method {
                    found = Some((params.clone(), return_type.clone()));
                    break;
                }
            }
        }
        let Some((params, return_type)) = found else {
            return TypeId::UNKNOWN;
        };
        let mut parameter_types = Vec::new();
        for param in &params {
            let lowered = param
                .ty
                .as_ref()
                .map(|ty| self.lower_type_in(ty, &env))
                .unwrap_or(TypeId::UNKNOWN);
            let specialized = self.replace_this(lowered, receiver_ty);
            parameter_types.push((specialized, param.span));
        }
        let result_type = return_type
            .as_ref()
            .map(|ty| self.lower_type_in(ty, &env))
            .unwrap_or(TypeId::UNKNOWN);
        let result_type = self.replace_this(result_type, receiver_ty);

        let mut valid = true;
        for (index, operand) in operands.iter().enumerate() {
            let Some((param_ty, _)) = parameter_types.get(index) else {
                break;
            };
            if *operand != TypeId::ERROR
                && *operand != TypeId::UNKNOWN
                && !self.is_assignable(*operand, *param_ty)
            {
                let operand_display = self.display(*operand);
                let param_display = self.display(*param_ty);
                self.error(
                    "E3033",
                    format!(
                        "operator `{method}` expects `{param_display}`, found `{operand_display}`"
                    ),
                    expr.span,
                );
                valid = false;
            }
        }
        if !valid {
            return TypeId::ERROR;
        }
        self.record_call(
            expr,
            ResolvedCall::OperatorProtocol {
                protocol,
                method: method.to_string(),
            },
        );
        result_type
    }
}

/// Maps a binary operator to its protocol interface and method name.
fn binary_protocol(op: BinaryOp) -> Option<(&'static str, &'static str)> {
    match op {
        BinaryOp::Add => Some(("Addition", "add")),
        BinaryOp::Subtract => Some(("Subtraction", "subtract")),
        BinaryOp::Multiply => Some(("Multiplication", "multiply")),
        BinaryOp::Divide => Some(("Division", "divide")),
        BinaryOp::Remainder => Some(("Remainder", "remainder")),
        BinaryOp::Exponent => Some(("Exponentiation", "exponentiate")),
        BinaryOp::BitwiseAnd => Some(("BitwiseAnd", "bitwiseAnd")),
        BinaryOp::BitwiseOr => Some(("BitwiseOr", "bitwiseOr")),
        BinaryOp::BitwiseXor => Some(("BitwiseXor", "bitwiseXor")),
        BinaryOp::ShiftLeft => Some(("LeftShift", "leftShift")),
        BinaryOp::ShiftRight => Some(("RightShift", "rightShift")),
        BinaryOp::ShiftRightUnsigned => Some(("UnsignedRightShift", "unsignedRightShift")),
        _ => None,
    }
}
