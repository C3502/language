//! Shared type, symbol, and expression-type helpers for lowering.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::support::OrUnknown;
use super::Lowerer;

impl Lowerer<'_> {
    pub(crate) fn value_symbol_named(&self, module: ModuleId, name: &str) -> Option<SymbolId> {
        let scope = self.model.analysis().module_scopes.get(&module).copied()?;
        self.model.symbols().lookup_value(scope, name)
    }

    // ------------------------------------------------------------------
    // Shared helpers used by child modules
    // ------------------------------------------------------------------

    pub(crate) fn new_loop_id(&mut self) -> LoopId {
        let id = LoopId(self.next_loop);
        self.next_loop += 1;
        id
    }

    pub(crate) fn new_lambda_id(&mut self) -> u32 {
        let id = self.next_lambda;
        self.next_lambda += 1;
        id
    }

    pub(crate) fn nominal_symbol(&self, ty: TypeId) -> Option<SymbolId> {
        match self.model.types().get(ty) {
            Type::Nominal { symbol, .. } => Some(*symbol),
            Type::ConstructorOf(symbol) | Type::Namespace(symbol) => Some(*symbol),
            _ => None,
        }
    }

    pub(crate) fn is_float_type(&self, ty: TypeId) -> bool {
        let well = self.model.world().well_known();
        let symbol = match self.model.types().get(ty) {
            Type::Nominal { symbol, .. } => Some(*symbol),
            Type::Literal(LiteralTypeValue::FloatBits(_)) => return true,
            _ => None,
        };
        matches!(
            symbol,
            Some(symbol) if Some(symbol) == well.float || Some(symbol) == well.float32
        )
    }

    pub(crate) fn is_string_type(&self, ty: TypeId) -> bool {
        let well = self.model.world().well_known();
        matches!(
            self.model.types().get(ty),
            Type::Literal(LiteralTypeValue::String(_))
        ) || matches!(
            self.nominal_symbol(ty),
            Some(symbol) if Some(symbol) == well.string
        )
    }

    pub(crate) fn nominal_id(&self, symbol: SymbolId) -> Option<TypeId> {
        self.model
            .types()
            .find(&Type::Nominal {
                symbol,
                args: Vec::new(),
            })
            .or_else(|| self.model.types().find(&Type::ConstructorOf(symbol)))
    }

    pub(crate) fn int_type(&self) -> TypeId {
        self.model
            .world()
            .well_known()
            .int
            .and_then(|symbol| self.nominal_id(symbol))
            .unwrap_or(TypeId::UNKNOWN)
    }

    pub(crate) fn float_type(&self) -> TypeId {
        self.model
            .world()
            .well_known()
            .float
            .and_then(|symbol| self.nominal_id(symbol))
            .unwrap_or(TypeId::UNKNOWN)
    }

    pub(crate) fn string_type(&self) -> TypeId {
        self.model
            .world()
            .well_known()
            .string
            .and_then(|symbol| self.nominal_id(symbol))
            .unwrap_or(TypeId::UNKNOWN)
    }

    pub(crate) fn bool_type(&self) -> TypeId {
        self.model
            .world()
            .well_known()
            .boolean
            .and_then(|symbol| self.nominal_id(symbol))
            .unwrap_or(TypeId::UNKNOWN)
    }

    pub(crate) fn expr_type(&self, module: ModuleId, expr: &tsp_syntax::ast::Expr) -> TypeId {
        if module == self.entry {
            if let Some(ty) = self.model.type_of_expr(expr.id) {
                if ty != TypeId::ERROR {
                    return ty;
                }
            }
        }
        self.infer_expr_type(module, expr)
    }

    pub(crate) fn infer_expr_type(&self, module: ModuleId, expr: &tsp_syntax::ast::Expr) -> TypeId {
        use tsp_syntax::ast::{ExprKind, LiteralKind};
        match &expr.kind {
            ExprKind::Literal(literal) => match &literal.kind {
                LiteralKind::Int(_) => self.int_type(),
                LiteralKind::Float(_) => self.float_type(),
                LiteralKind::String(_) => self.string_type(),
                LiteralKind::Boolean(_) => self.bool_type(),
                LiteralKind::Null => TypeId::NULL,
                LiteralKind::Undefined => TypeId::UNDEFINED,
                LiteralKind::RegExp { .. } => TypeId::UNKNOWN,
            },
            ExprKind::Paren(inner) => self.infer_expr_type(module, inner),
            ExprKind::Array(_) | ExprKind::Template(_) => TypeId::UNKNOWN,
            ExprKind::Unary { operand, .. } => self.infer_expr_type(module, operand),
            ExprKind::Binary { op, left, right } => {
                use tsp_syntax::ast::BinaryOp;
                let left_ty = self.infer_expr_type(module, left);
                let right_ty = self.infer_expr_type(module, right);
                match op {
                    BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::StrictEqual
                    | BinaryOp::StrictNotEqual
                    | BinaryOp::LessThan
                    | BinaryOp::LessThanOrEqual
                    | BinaryOp::GreaterThan
                    | BinaryOp::GreaterThanOrEqual => self.bool_type(),
                    BinaryOp::Add => {
                        if self.is_string_type(left_ty) || self.is_string_type(right_ty) {
                            self.string_type()
                        } else if self.is_float_type(left_ty) || self.is_float_type(right_ty) {
                            self.float_type()
                        } else {
                            self.int_type()
                        }
                    }
                    _ => {
                        if self.is_float_type(left_ty) || self.is_float_type(right_ty) {
                            self.float_type()
                        } else {
                            self.int_type()
                        }
                    }
                }
            }
            ExprKind::Assign { left, .. } => self.infer_expr_type(module, left),
            ExprKind::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                let then_ty = self.infer_expr_type(module, then_branch);
                if then_ty != TypeId::UNKNOWN {
                    then_ty
                } else {
                    self.infer_expr_type(module, else_branch)
                }
            }
            ExprKind::InstanceOf { .. } => self.bool_type(),
            ExprKind::Await(inner) => self.infer_expr_type(module, inner),
            ExprKind::Member { .. } | ExprKind::Index { .. } => TypeId::UNKNOWN,
            ExprKind::Ident(ident) => {
                let symbol = self.lookup_ident_symbol(module, expr.id, &ident.name);
                symbol
                    .and_then(|symbol| self.model.type_of_symbol(symbol))
                    .unwrap_or(TypeId::UNKNOWN)
            }
            _ => TypeId::UNKNOWN,
        }
    }

    pub(crate) fn lookup_ident_symbol(
        &self,
        module: ModuleId,
        node: NodeId,
        name: &str,
    ) -> Option<SymbolId> {
        if module == self.entry {
            if let Some(symbol) = self.model.analysis().value_refs.get(&node) {
                return Some(*symbol);
            }
        }
        let scope = self.model.analysis().module_scopes.get(&module).copied()?;
        self.model.symbols().lookup_value(scope, name)
    }

    pub(crate) fn type_ref_symbol(&self, module: ModuleId, ty: &TypeNode) -> Option<SymbolId> {
        match &ty.kind {
            TypeKind::Reference(reference) => {
                if module == self.entry {
                    if let Some(symbol) = self.model.analysis().type_refs.get(&ty.id) {
                        return Some(*symbol);
                    }
                }
                let first = reference.name.parts.first()?;
                let scope = self.model.analysis().module_scopes.get(&module).copied()?;
                let mut symbol = self.model.symbols().lookup_type(scope, &first.name)?;
                for part in &reference.name.parts[1..] {
                    symbol = self
                        .model
                        .symbols()
                        .lookup_member_in_namespace(symbol, &part.name)?;
                }
                Some(symbol)
            }
            TypeKind::Paren(inner) => self.type_ref_symbol(module, inner),
            _ => None,
        }
    }

    pub(crate) fn runtime_type_desc(&self, module: ModuleId, ty: &TypeNode) -> RuntimeTypeDesc {
        match &ty.kind {
            TypeKind::Paren(inner) | TypeKind::Readonly(inner) => {
                self.runtime_type_desc(module, inner)
            }
            TypeKind::Union(members) => RuntimeTypeDesc::Union(
                members
                    .iter()
                    .map(|member| self.runtime_type_desc(module, member))
                    .collect(),
            ),
            TypeKind::Intersection(members) => RuntimeTypeDesc::Intersection(
                members
                    .iter()
                    .map(|member| self.runtime_type_desc(module, member))
                    .collect(),
            ),
            TypeKind::Literal(literal) => match literal {
                tsp_syntax::ast::LiteralType::Int { .. } => RuntimeTypeDesc::Int,
                tsp_syntax::ast::LiteralType::Float { .. } => RuntimeTypeDesc::Float,
                tsp_syntax::ast::LiteralType::String { .. } => RuntimeTypeDesc::String,
                tsp_syntax::ast::LiteralType::Boolean { .. } => RuntimeTypeDesc::Bool,
                tsp_syntax::ast::LiteralType::Null(_) => RuntimeTypeDesc::Null,
                tsp_syntax::ast::LiteralType::Undefined(_) => RuntimeTypeDesc::Undefined,
            },
            TypeKind::Keyword(tsp_syntax::ast::KeywordType::Unknown) => RuntimeTypeDesc::Unknown,
            TypeKind::Reference(reference) => {
                let symbol = self.type_ref_symbol(module, ty);
                let Some(symbol) = symbol else {
                    return RuntimeTypeDesc::Unknown;
                };
                let well = self.model.world().well_known();
                if Some(symbol) == well.int
                    || Some(symbol) == well.int8
                    || Some(symbol) == well.int16
                    || Some(symbol) == well.int32
                    || Some(symbol) == well.uint8
                    || Some(symbol) == well.uint16
                    || Some(symbol) == well.uint32
                    || Some(symbol) == well.uint64
                {
                    return RuntimeTypeDesc::Int;
                }
                if Some(symbol) == well.float || Some(symbol) == well.float32 {
                    return RuntimeTypeDesc::Float;
                }
                if Some(symbol) == well.string {
                    return RuntimeTypeDesc::String;
                }
                if Some(symbol) == well.boolean {
                    return RuntimeTypeDesc::Bool;
                }
                let name = self.model.symbols().symbol(symbol).name.clone();
                match self.model.symbols().symbol(symbol).kind {
                    SymbolKind::Class => {
                        if let Some(class) = self.class_ids.get(&symbol) {
                            RuntimeTypeDesc::Class(*class, name)
                        } else {
                            RuntimeTypeDesc::Class(ClassId(u32::MAX), name)
                        }
                    }
                    SymbolKind::Interface => RuntimeTypeDesc::Interface(symbol, name),
                    SymbolKind::Enum => {
                        if let Some(enum_id) = self.enum_ids.get(&symbol) {
                            RuntimeTypeDesc::Enum(*enum_id, name)
                        } else {
                            RuntimeTypeDesc::Enum(EnumId(u32::MAX), name)
                        }
                    }
                    _ => RuntimeTypeDesc::Unknown,
                }
                .or_unknown(reference.name.parts.len())
            }
            TypeKind::Array(_) | TypeKind::Tuple(_) | TypeKind::IndexedAccess { .. } => {
                RuntimeTypeDesc::Unknown
            }
            _ => RuntimeTypeDesc::Unknown,
        }
    }

    pub(crate) fn std_builtin_for(&self, symbol: SymbolId) -> Option<CoreExprKind> {
        let info = self.model.symbols().symbol(symbol);
        let loaded = self.model.modules().module(info.module);
        if !loaded.is_stdlib {
            return None;
        }
        Some(CoreExprKind::StdBuiltin {
            module: loaded.specifier.clone(),
            name: info.name.clone(),
        })
    }

    pub(crate) fn source_text(&self, span: &Span) -> &str {
        self.model
            .sources()
            .get(span.source)
            .text()
            .get(span.start as usize..span.end as usize)
            .unwrap_or("")
    }

    /// Returns whether a block's last expression statement ended with an
    /// explicit semicolon, which discards its value.
    pub(crate) fn has_semicolon_after(&self, statement_span: &Span, block_span: &Span) -> bool {
        let text = self.model.sources().get(block_span.source).text();
        let start = statement_span.end as usize;
        let end = block_span.end as usize;
        let Some(slice) = text.get(start.min(end)..end) else {
            return false;
        };
        let bytes = slice.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            match bytes[index] {
                b' ' | b'\t' | b'\r' | b'\n' => index += 1,
                b'/' if bytes.get(index + 1) == Some(&b'/') => {
                    while index < bytes.len() && bytes[index] != b'\n' {
                        index += 1;
                    }
                }
                b'/' if bytes.get(index + 1) == Some(&b'*') => {
                    index += 2;
                    while index + 1 < bytes.len()
                        && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                    {
                        index += 1;
                    }
                    index = (index + 2).min(bytes.len());
                }
                b';' => return true,
                b'}' => return false,
                _ => return false,
            }
        }
        false
    }
}
