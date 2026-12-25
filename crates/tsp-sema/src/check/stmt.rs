//! Statement and declaration-body checking.
//!
//! This module walks statement forms and the bodies of functions, methods,
//! constructors, getters, setters, and interface default implementations. It
//! binds parameters and locals into the checker's lexical environment, records
//! `binding_types`, requires `Boolean` conditions, validates `return`
//! statements and return paths, and computes `for..of` element types from
//! arrays, tuples, strings, and the `Iterable` protocol.
//!
//! Inputs are immutable AST nodes plus the shared [`TypeChecker`] state;
//! outputs are diagnostics, binding records, and expression types recorded
//! through the shared checker helpers.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BindingPattern, BlockStmt, ClassDeclaration, ClassMember, Declaration, Expr, ExprKind,
    ForInStmt, ForOfStmt, ForStmt, ForTarget, FunctionDeclaration, Ident, IfStmt,
    InterfaceDeclaration, InterfaceMember, NamespaceItem, Parameter, Pattern, PatternKind,
    QualifiedName, ReturnStmt, ReturnValue, Statement, StmtKind, TryStmt, TypeNode, TypeParameter,
    VariableDeclaration, VariableKind, VariableStmt,
};

use super::{ClassContext, GeneratorContext, LocalBinding, ReturnContext, TypeChecker};
use crate::symbol::ScopeId;
use crate::ty::arena::{Type, TypeId};
use crate::ty::lower::TypeEnv;

/// The body of a function-like declaration together with the context needed
/// to lower its signature and check its statements.
struct BodySpec<'a> {
    type_params: &'a [TypeParameter],
    params: &'a [Parameter],
    return_type: Option<&'a TypeNode>,
    body: &'a BlockStmt,
    is_async: bool,
    is_constructor: bool,
    /// Overrides return inference for constructors and setters.
    fixed_body_return: Option<TypeId>,
    base_scope: ScopeId,
    class_context: Option<ClassContext>,
    is_generator: bool,
    declared_span: Option<Span>,
}

impl<'a> TypeChecker<'a> {
    // ------------------------------------------------------------------
    // Blocks and statements
    // ------------------------------------------------------------------

    /// Checks a block in a fresh local-variable frame.
    pub(crate) fn check_block(&mut self, block: &BlockStmt) {
        self.push_locals();
        for statement in &block.statements {
            self.check_statement(statement);
        }
        self.pop_locals();
    }

    /// Checks every statement in `block`, treating a trailing expression
    /// statement as an implicit return value for arrow bodies and trailing
    /// closures.
    pub(crate) fn check_block_with_tail(
        &mut self,
        block: &BlockStmt,
        expected_tail: Option<TypeId>,
    ) -> Option<TypeId> {
        self.push_locals();
        let Some((last, rest)) = block.statements.split_last() else {
            self.pop_locals();
            return None;
        };
        for statement in rest {
            self.check_statement(statement);
        }
        let tail = if let StmtKind::Expr {
            expr,
            has_semicolon: false,
        } = &last.kind
        {
            Some(self.check_expr(expr, expected_tail))
        } else {
            self.check_statement(last);
            None
        };
        self.pop_locals();
        tail
    }

    /// Checks one statement.
    pub(crate) fn check_statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StmtKind::Block(block) => self.check_block(block),
            StmtKind::Variable(variable) => self.check_variable_statement(variable),
            StmtKind::TypeAlias(_) => {}
            StmtKind::If(if_stmt) => self.check_if_statement(if_stmt),
            StmtKind::While(while_stmt) => {
                self.check_condition(&while_stmt.condition);
                self.check_scoped_statement(&while_stmt.body);
            }
            StmtKind::DoWhile(do_while) => {
                self.check_scoped_statement(&do_while.body);
                self.check_condition(&do_while.condition);
            }
            StmtKind::For(for_stmt) => self.check_for_statement(for_stmt),
            StmtKind::ForIn(for_in) => self.check_for_in_statement(for_in),
            StmtKind::ForOf(for_of) => self.check_for_of_statement(for_of),
            StmtKind::Return(return_stmt) => self.check_return_statement(return_stmt),
            StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::Try(try_stmt) => self.check_try_statement(try_stmt),
            StmtKind::Expr { expr, .. } => {
                self.synth_expr(expr);
            }
            StmtKind::Decl(declaration) => self.check_declaration(declaration),
        }
    }

    /// Checks a branch or loop body in its own local frame so declarations
    /// inside a non-block body do not leak into the enclosing scope.
    fn check_scoped_statement(&mut self, statement: &Statement) {
        self.push_locals();
        self.check_statement(statement);
        self.pop_locals();
    }

    // ------------------------------------------------------------------
    // Conditions and loops
    // ------------------------------------------------------------------

    /// Checks that a condition expression is `Boolean`.
    fn check_condition(&mut self, condition: &Expr) {
        let ty = self.check_expr(condition, None);
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN || ty == TypeId::NEVER {
            return;
        }
        let boolean = self.boolean_type();
        if !self.is_assignable(ty, boolean) {
            let found = self.display(ty);
            self.error(
                "E3060",
                format!("condition must be `Boolean`, found `{found}`"),
                condition.span,
            );
        }
    }

    fn check_if_statement(&mut self, if_stmt: &IfStmt) {
        self.check_condition(&if_stmt.condition);
        self.check_scoped_statement(&if_stmt.then_branch);
        if let Some(else_branch) = &if_stmt.else_branch {
            self.check_scoped_statement(else_branch);
        }
    }

    fn check_for_statement(&mut self, for_stmt: &ForStmt) {
        self.push_locals();
        if let Some(init) = &for_stmt.init {
            self.check_for_target(init);
        }
        if let Some(condition) = &for_stmt.condition {
            self.check_condition(condition);
        }
        if let Some(update) = &for_stmt.update {
            self.synth_expr(update);
        }
        self.check_scoped_statement(&for_stmt.body);
        self.pop_locals();
    }

    fn check_for_in_statement(&mut self, for_in: &ForInStmt) {
        self.synth_expr(&for_in.iterable);
        let key_ty = self.string_type();
        self.push_locals();
        self.bind_loop_target(&for_in.target, key_ty, for_in.span);
        self.check_scoped_statement(&for_in.body);
        self.pop_locals();
    }

    fn check_for_of_statement(&mut self, for_of: &ForOfStmt) {
        let iterable_ty = self.synth_expr(&for_of.iterable);
        let element_ty = self.for_of_element_type(iterable_ty, for_of.is_await, for_of.span);
        self.push_locals();
        self.bind_loop_target(&for_of.target, element_ty, for_of.span);
        self.check_scoped_statement(&for_of.body);
        self.pop_locals();
    }

    /// Computes the element type produced by a `for..of` iteration.
    pub(crate) fn for_of_element_type(
        &mut self,
        iterable_ty: TypeId,
        is_await: bool,
        span: tsp_diagnostics::Span,
    ) -> TypeId {
        if iterable_ty == TypeId::ERROR || iterable_ty == TypeId::UNKNOWN {
            return iterable_ty;
        }
        let base = if is_await && self.is_promise_type(iterable_ty) {
            self.unwrap_promise(iterable_ty)
        } else {
            iterable_ty
        };
        let element = if let Some(element) = self.array_element_of(base) {
            element
        } else if self.is_string_like(base) {
            self.string_type()
        } else if let Some((yielded, _)) = self.generator_parts(base) {
            yielded
        } else if let Type::Tuple { elements, .. } = self.arena().get(base).clone() {
            let mut members = Vec::new();
            for element in &elements {
                if element.is_rest {
                    members.push(
                        self.arena()
                            .array_element(element.ty)
                            .unwrap_or(TypeId::UNKNOWN),
                    );
                } else {
                    members.push(element.ty);
                }
            }
            if members.is_empty() {
                TypeId::UNDEFINED
            } else {
                self.arena_mut().union(&members)
            }
        } else if let Some(protocol) = self.protocols.iterable {
            if let Some(args) = self.find_protocol_implementation(base, protocol) {
                args.first().copied().unwrap_or(TypeId::UNKNOWN)
            } else {
                let display = self.display(base);
                self.error("E3061", format!("type `{display}` is not iterable"), span)
            }
        } else {
            let display = self.display(base);
            self.error("E3061", format!("type `{display}` is not iterable"), span)
        };
        if is_await {
            self.unwrap_promise(element)
        } else {
            element
        }
    }

    fn check_for_target(&mut self, target: &ForTarget) {
        match target {
            ForTarget::Variable(declaration) => self.check_variable_declaration(declaration),
            ForTarget::Expr(expr) => {
                if is_lvalue_shaped(expr) {
                    let lvalue = self.check_lvalue(expr);
                    if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
                        let display = self.display(lvalue.ty);
                        self.error(
                            "E3046",
                            format!("cannot assign to immutable value of type `{display}`"),
                            expr.span,
                        );
                    }
                } else {
                    self.synth_expr(expr);
                }
            }
        }
    }

    /// Binds or assigns the target of a `for..in` / `for..of` loop.
    fn bind_loop_target(
        &mut self,
        target: &ForTarget,
        element_ty: TypeId,
        _span: tsp_diagnostics::Span,
    ) {
        match target {
            ForTarget::Variable(declaration) => {
                let mutable = matches!(declaration.kind, VariableKind::Let);
                let element_ty =
                    if declaration.is_await && matches!(declaration.kind, VariableKind::Using) {
                        self.unwrap_promise(element_ty)
                    } else {
                        element_ty
                    };
                let declared = declaration.ty.as_ref().map(|ty| self.lower_type(ty));
                let ty = if let Some(declared) = declared {
                    self.check_loop_assignable(element_ty, declared, declaration.span);
                    declared
                } else if mutable {
                    self.widen_literal(element_ty)
                } else {
                    element_ty
                };
                self.bind_binding_pattern(&declaration.pattern, ty, mutable);
            }
            ForTarget::Expr(expr) => {
                let lvalue = self.check_lvalue(expr);
                if !lvalue.mutable && lvalue.ty != TypeId::ERROR {
                    let display = self.display(lvalue.ty);
                    self.error(
                        "E3046",
                        format!("cannot assign to immutable value of type `{display}`"),
                        expr.span,
                    );
                }
                self.check_loop_assignable(element_ty, lvalue.ty, expr.span);
            }
        }
    }

    fn check_loop_assignable(
        &mut self,
        source: TypeId,
        target: TypeId,
        span: tsp_diagnostics::Span,
    ) {
        if matches!(source, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            || matches!(target, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
        {
            return;
        }
        if !self.is_assignable(source, target) {
            let found = self.display(source);
            let wanted = self.display(target);
            self.error(
                "E3055",
                format!("type mismatch: expected `{wanted}`, found `{found}`"),
                span,
            );
        }
    }

    // ------------------------------------------------------------------
    // Variables and returns
    // ------------------------------------------------------------------

    fn check_variable_statement(&mut self, variable: &VariableStmt) {
        let mutable = matches!(variable.kind, VariableKind::Let);
        let declared = variable.ty.as_ref().map(|ty| self.lower_type(ty));
        let ty = self.check_initializer(
            declared,
            variable.default.as_deref(),
            mutable,
            variable.is_await,
        );
        self.bind_binding_pattern(&variable.pattern, ty, mutable);
    }

    fn check_variable_declaration(&mut self, declaration: &VariableDeclaration) {
        let mutable = matches!(declaration.kind, VariableKind::Let);
        let declared = declaration.ty.as_ref().map(|ty| self.lower_type(ty));
        let ty = self.check_initializer(
            declared,
            declaration.default.as_deref(),
            mutable,
            declaration.is_await,
        );
        self.bind_binding_pattern(&declaration.pattern, ty, mutable);
    }

    /// Computes the type bound by a variable declaration from an annotation,
    /// an initializer, or both.
    fn check_initializer(
        &mut self,
        declared: Option<TypeId>,
        default: Option<&Expr>,
        mutable: bool,
        is_await: bool,
    ) -> TypeId {
        if let Some(declared) = declared {
            if let Some(default) = default {
                if is_await {
                    // `await using` awaits a Promise initializer before it is
                    // bound to the annotated resource type.
                    let ty = self.synth_expr(default);
                    let awaited = self.unwrap_promise(ty);
                    if !matches!(awaited, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                        && !matches!(declared, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
                        && !self.is_assignable(awaited, declared)
                    {
                        let found = self.display(awaited);
                        let wanted = self.display(declared);
                        self.error(
                            "E3055",
                            format!("type mismatch: expected `{wanted}`, found `{found}`"),
                            default.span,
                        );
                    }
                } else {
                    self.check_expr(default, Some(declared));
                }
            }
            return declared;
        }
        let Some(default) = default else {
            return TypeId::UNKNOWN;
        };
        let mut ty = self.synth_expr(default);
        if is_await {
            ty = self.unwrap_promise(ty);
        }
        if mutable {
            self.widen_literal(ty)
        } else {
            ty
        }
    }

    fn check_return_statement(&mut self, return_stmt: &ReturnStmt) {
        let Some(context) = self.returns.last().cloned() else {
            self.error(
                "E3062",
                "`return` is only allowed inside a function body",
                return_stmt.span,
            );
            if let Some(ReturnValue::Expr(expr)) = &return_stmt.value {
                self.synth_expr(expr);
            }
            return;
        };
        if context.is_constructor {
            if let Some(ReturnValue::Expr(expr)) = &return_stmt.value {
                self.synth_expr(expr);
            }
            if return_stmt.value.is_some() {
                self.error(
                    "E3062",
                    "a constructor cannot return a value",
                    return_stmt.span,
                );
            }
            return;
        }
        match &return_stmt.value {
            None => {
                if !self.accepts_no_return(context.body_return) {
                    let wanted = self.display(context.body_return);
                    self.error(
                        "E3063",
                        format!("function must return a value of type `{wanted}`"),
                        return_stmt.span,
                    );
                }
            }
            Some(ReturnValue::Expr(expr)) => {
                if context.body_return == TypeId::UNKNOWN {
                    let ty = self.synth_expr(expr);
                    let widened = self.widen_literal(ty);
                    if let Some(active) = self.returns.last_mut() {
                        active.inferred_returns.push(widened);
                    }
                } else {
                    let expected = context.body_return;
                    self.check_expr(expr, Some(expected));
                }
            }
            Some(ReturnValue::Type(ty)) => {
                let lowered = self.lower_type(ty);
                if !matches!(lowered, TypeId::ERROR | TypeId::UNKNOWN)
                    && !matches!(context.body_return, TypeId::ERROR | TypeId::UNKNOWN)
                    && !self.is_assignable(lowered, context.body_return)
                {
                    let found = self.display(lowered);
                    let wanted = self.display(context.body_return);
                    self.error(
                        "E3055",
                        format!("type mismatch: expected `{wanted}`, found `{found}`"),
                        return_stmt.span,
                    );
                }
            }
        }
    }

    fn check_try_statement(&mut self, try_stmt: &TryStmt) {
        self.check_block(&try_stmt.body);
        for catch in &try_stmt.catches {
            self.push_locals();
            if let Some(pattern) = &catch.pattern {
                let error_ty = self.catch_error_type();
                self.bind_pattern(pattern, error_ty);
            }
            if let Some(guard) = &catch.guard {
                self.check_condition(guard);
            }
            self.check_block(&catch.body);
            self.pop_locals();
        }
        if let Some(finally) = &try_stmt.finally {
            self.check_block(finally);
        }
    }

    fn catch_error_type(&mut self) -> TypeId {
        match self.well_known().error {
            Some(symbol) => self.arena_mut().nominal(symbol, Vec::new()),
            None => TypeId::UNKNOWN,
        }
    }

    // ------------------------------------------------------------------
    // Patterns
    // ------------------------------------------------------------------

    /// Binds the identifiers introduced by a `BindingPattern` to `ty`.
    pub(crate) fn bind_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        ty: TypeId,
        mutable: bool,
    ) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let symbol = self.symbol_at(name.span);
                self.record_binding(symbol, ty);
                self.bind_local(
                    &name.name,
                    LocalBinding {
                        symbol,
                        ty,
                        mutable,
                    },
                );
            }
            BindingPattern::Array { elements, rest, .. } => {
                let (fixed, rest_ty) = self.destructure_types(ty, elements.len());
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        let element_ty = fixed.get(index).copied().unwrap_or(TypeId::UNKNOWN);
                        self.bind_binding_pattern(element, element_ty, mutable);
                    }
                }
                if let Some(rest) = rest {
                    let rest_ty = rest_ty.unwrap_or(TypeId::UNKNOWN);
                    self.bind_binding_pattern(rest, rest_ty, mutable);
                }
            }
        }
    }

    /// Binds the variables introduced by a match or catch `Pattern`.
    pub(crate) fn bind_pattern(&mut self, pattern: &Pattern, ty: TypeId) {
        match &pattern.kind {
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.bind_pattern(alternative, ty);
                }
            }
            PatternKind::Ident { is_mutable, name } => {
                let symbol = self.symbol_at(name.span);
                self.record_binding(symbol, ty);
                self.bind_local(
                    &name.name,
                    LocalBinding {
                        symbol,
                        ty,
                        mutable: *is_mutable,
                    },
                );
            }
            PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::FloatConstant(_) => {}
            PatternKind::Type {
                is_mutable,
                name,
                ty: type_node,
            } => {
                let bound = self.lower_type(type_node);
                let symbol = self.symbol_at(name.span);
                self.record_binding(symbol, bound);
                self.bind_local(
                    &name.name,
                    LocalBinding {
                        symbol,
                        ty: bound,
                        mutable: *is_mutable,
                    },
                );
            }
            PatternKind::Array { elements, rest } => {
                let (fixed, rest_ty) = self.destructure_types(ty, elements.len());
                for (index, element) in elements.iter().enumerate() {
                    if let Some(element) = element {
                        let element_ty = fixed.get(index).copied().unwrap_or(TypeId::UNKNOWN);
                        self.bind_pattern(element, element_ty);
                    }
                }
                if let Some(rest) = rest {
                    let rest_ty = rest_ty.unwrap_or(TypeId::UNKNOWN);
                    self.bind_pattern(rest, rest_ty);
                }
            }
            PatternKind::Enum { path, args } => {
                let Some(args) = args else {
                    return;
                };
                let Some(payloads) = self.enum_variant_payloads(path, ty) else {
                    return;
                };
                for (arg, payload) in args.iter().zip(payloads) {
                    self.bind_pattern(arg, payload);
                }
            }
        }
    }

    /// Computes the fixed element types and optional rest type for an array
    /// destructuring of `ty` with `count` fixed positions.
    fn destructure_types(&mut self, ty: TypeId, count: usize) -> (Vec<TypeId>, Option<TypeId>) {
        match self.arena().get(ty).clone() {
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let rest_index = elements.iter().position(|element| element.is_rest);
                let mut fixed = Vec::with_capacity(count);
                for index in 0..count {
                    let element_ty = match elements.get(index) {
                        Some(element) if !element.is_rest => element.ty,
                        Some(element) => self
                            .arena()
                            .array_element(element.ty)
                            .unwrap_or(TypeId::UNKNOWN),
                        None => rest_index
                            .and_then(|rest_index| elements.get(rest_index))
                            .map(|element| {
                                self.arena()
                                    .array_element(element.ty)
                                    .unwrap_or(TypeId::UNKNOWN)
                            })
                            .unwrap_or(TypeId::UNKNOWN),
                    };
                    fixed.push(element_ty);
                }
                let mut remaining = Vec::new();
                for element in elements.iter().skip(count) {
                    if element.is_rest {
                        remaining.push(
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN),
                        );
                    } else {
                        remaining.push(element.ty);
                    }
                }
                let rest_ty = if remaining.is_empty() {
                    self.arena_mut().array(TypeId::UNKNOWN, is_readonly)
                } else {
                    let element = self.arena_mut().union(&remaining);
                    self.arena_mut().array(element, is_readonly)
                };
                (fixed, Some(rest_ty))
            }
            Type::Nominal { .. } if self.array_element_of(ty).is_some() => {
                let element = self.array_element_of(ty).unwrap_or(TypeId::UNKNOWN);
                (vec![element; count], Some(ty))
            }
            _ if self.is_string_like(ty) => {
                let string = self.string_type();
                (vec![string; count], Some(string))
            }
            _ if ty == TypeId::UNKNOWN || ty == TypeId::ERROR => (vec![ty; count], Some(ty)),
            _ => (vec![TypeId::UNKNOWN; count], Some(TypeId::UNKNOWN)),
        }
    }

    /// Looks up the payload types of an enum variant named by `path`,
    /// substituted with the type arguments of `scrutinee_ty`.
    fn enum_variant_payloads(
        &mut self,
        path: &QualifiedName,
        scrutinee_ty: TypeId,
    ) -> Option<Vec<TypeId>> {
        let first = path.parts.first()?;
        let enum_symbol = self
            .analysis
            .symbols
            .lookup_type(self.module_scope, &first.name)?;
        let mut member = enum_symbol;
        for part in path.parts.iter().skip(1) {
            member = self
                .analysis
                .symbols
                .lookup_member_in_namespace(member, &part.name)?;
        }
        let info = self.world.registry.enumeration(enum_symbol)?.clone();
        let variant_name = path.parts.last().map(|part| part.name.as_str())?;
        let variant = info
            .variants
            .iter()
            .find(|variant| variant.name == variant_name)?;
        let type_args = self
            .nominal_parts(scrutinee_ty)
            .map(|(_, args)| args)
            .unwrap_or_default();
        let subst = self.nominal_subst(enum_symbol, &type_args);
        let payloads = variant
            .payload
            .iter()
            .map(|payload| self.substitute_type(*payload, &subst))
            .collect();
        Some(payloads)
    }

    // ------------------------------------------------------------------
    // Declarations and bodies
    // ------------------------------------------------------------------

    fn check_declaration(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => self.check_function_declaration(function),
            Declaration::Class(class) => self.check_class_declaration(class),
            Declaration::Interface(interface) => self.check_interface_declaration(interface),
            Declaration::Namespace(namespace) => {
                let Some(symbol) = self.namespace_symbol(&namespace.name) else {
                    return;
                };
                let Some(namespace_scope) = self.analysis.symbols.symbol(symbol).namespace_scope
                else {
                    return;
                };
                let saved_scope = self.module_scope;
                self.module_scope = namespace_scope;
                self.push_env(TypeEnv::new(namespace_scope));
                self.push_locals();
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.check_statement(statement);
                    }
                }
                self.pop_locals();
                self.pop_env();
                self.module_scope = saved_scope;
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.check_statement(statement);
                }
            }
            Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_)
            | Declaration::Macro(_) => {}
        }
    }

    fn check_function_declaration(&mut self, function: &FunctionDeclaration) {
        let Some(body) = &function.body else {
            return;
        };
        let symbol = function
            .name
            .as_ref()
            .and_then(|name| self.declaration_symbol(name));
        let base_scope = symbol
            .map(|symbol| self.symbol_binding_scope(symbol))
            .unwrap_or_else(|| self.current_env().scope);
        self.check_body(BodySpec {
            type_params: &function.type_params,
            params: &function.params,
            return_type: function.return_type.as_ref(),
            body,
            is_async: function.is_async,
            is_constructor: false,
            fixed_body_return: None,
            base_scope,
            class_context: None,
            is_generator: function.is_generator,
            declared_span: Some(function.span),
        });
        if let Some(symbol) = symbol {
            let callable = self.function_value_type(symbol);
            self.record_binding(Some(symbol), callable);
        }
    }

    fn check_class_declaration(&mut self, class: &ClassDeclaration) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.declaration_symbol(name) else {
            return;
        };
        let Some(info) = self.world.registry.class(symbol).cloned() else {
            return;
        };
        let type_scope = self.symbol_type_scope(symbol);
        let instance_type = self.declared_nominal(symbol);
        let static_type = self.arena_mut().intern(Type::ConstructorOf(symbol));
        let super_type = info.base_class;
        let static_super_type = super_type.and_then(|base| {
            let (base_symbol, _) = self.nominal_parts(base)?;
            Some(self.arena_mut().intern(Type::ConstructorOf(base_symbol)))
        });

        for member in &class.members {
            match member {
                ClassMember::Field {
                    is_static,
                    is_readonly,
                    name,
                    is_optional,
                    ty,
                    default,
                    ..
                } => {
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.push_env(TypeEnv::new(type_scope));
                    self.push_locals();
                    self.classes.push(context);
                    let annotation = ty.as_ref().map(|ty| {
                        let lowered = self.lower_type_in(ty, &TypeEnv::new(type_scope));
                        self.replace_this(lowered, this_type)
                    });
                    let field_ty = if let Some(annotation) = annotation {
                        if let Some(default) = default {
                            self.check_expr(default, Some(annotation));
                        }
                        if *is_optional {
                            self.arena_mut().optional(annotation)
                        } else {
                            annotation
                        }
                    } else if let Some(default) = default {
                        let inferred = self.synth_expr(default);
                        let inferred = if *is_readonly {
                            inferred
                        } else {
                            self.widen_literal(inferred)
                        };
                        if *is_optional {
                            self.arena_mut().optional(inferred)
                        } else {
                            inferred
                        }
                    } else {
                        TypeId::UNKNOWN
                    };
                    let field_symbol = self.symbol_at(name.span);
                    self.record_binding(field_symbol, field_ty);
                    self.classes.pop();
                    self.pop_locals();
                    self.pop_env();
                }
                ClassMember::Method {
                    is_static,
                    is_async,
                    is_generator,
                    type_params,
                    params,
                    return_type,
                    body,
                    span,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params,
                        params,
                        return_type: return_type.as_ref(),
                        body,
                        is_async: *is_async,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: *is_generator,
                        declared_span: Some(*span),
                    });
                }
                ClassMember::Getter {
                    is_static,
                    return_type,
                    body,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: &[],
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::Setter {
                    is_static,
                    param,
                    body,
                    ..
                } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let this_type = if *is_static {
                        static_type
                    } else {
                        instance_type
                    };
                    let context = ClassContext {
                        symbol,
                        this_type,
                        super_type: if *is_static {
                            static_super_type
                        } else {
                            super_type
                        },
                    };
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: std::slice::from_ref(param.as_ref()),
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::Constructor { params, body, .. } => {
                    let Some(body) = body else {
                        continue;
                    };
                    let context = ClassContext {
                        symbol,
                        this_type: instance_type,
                        super_type,
                    };
                    self.check_body(BodySpec {
                        type_params: &[],
                        params,
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: true,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                ClassMember::StaticBlock { body, .. } => {
                    let context = ClassContext {
                        symbol,
                        this_type: static_type,
                        super_type: static_super_type,
                    };
                    let saved_classes = std::mem::replace(&mut self.classes, vec![context]);
                    let saved_trailing = self.in_trailing_closure;
                    self.in_trailing_closure = false;
                    self.push_env(TypeEnv::new(type_scope));
                    self.check_block(body);
                    self.pop_env();
                    self.in_trailing_closure = saved_trailing;
                    self.classes = saved_classes;
                }
            }
        }
    }

    fn check_interface_declaration(&mut self, interface: &InterfaceDeclaration) {
        let Some(symbol) = self.declaration_symbol(&interface.name) else {
            return;
        };
        let type_scope = self.symbol_type_scope(symbol);
        let instance_type = self.declared_nominal(symbol);
        let context = ClassContext {
            symbol,
            this_type: instance_type,
            super_type: None,
        };
        for member in &interface.members {
            match member {
                InterfaceMember::Method {
                    type_params,
                    params,
                    return_type,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params,
                        params,
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                InterfaceMember::Getter {
                    return_type,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: &[],
                        return_type: return_type.as_ref(),
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: None,
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                InterfaceMember::Setter {
                    param,
                    body: Some(body),
                    ..
                } => {
                    self.check_body(BodySpec {
                        type_params: &[],
                        params: std::slice::from_ref(param.as_ref()),
                        return_type: None,
                        body,
                        is_async: false,
                        is_constructor: false,
                        fixed_body_return: Some(TypeId::VOID),
                        base_scope: type_scope,
                        class_context: Some(context.clone()),
                        is_generator: false,
                        declared_span: None,
                    });
                }
                _ => {}
            }
        }
    }

    /// Checks a function-like body: lowers and binds parameters, checks the
    /// block, infers or validates the return type, and restores checker state.
    fn check_body(&mut self, spec: BodySpec<'_>) -> TypeId {
        let saved_classes = match spec.class_context.clone() {
            Some(context) => std::mem::replace(&mut self.classes, vec![context]),
            None => std::mem::take(&mut self.classes),
        };
        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = false;

        let scope = if spec.type_params.is_empty() {
            spec.base_scope
        } else {
            self.type_scope_for_params(spec.type_params, spec.base_scope)
        };
        let env = TypeEnv::new(scope);
        self.push_env(env.clone());
        self.push_locals();

        let this_type = spec.class_context.as_ref().map(|context| context.this_type);
        for param in spec.params {
            let mut base = param
                .ty
                .as_ref()
                .map(|ty| self.lower_type_in(ty, &env))
                .unwrap_or(TypeId::UNKNOWN);
            if let Some(this_type) = this_type {
                base = self.replace_this(base, this_type);
            }
            let declared = if param.is_rest {
                base
            } else if param.is_optional {
                self.arena_mut().optional(base)
            } else {
                base
            };
            if let Some(default) = &param.default {
                self.check_expr(default, Some(declared));
            }
            self.bind_binding_pattern(&param.pattern, declared, !param.is_readonly);
        }

        let annotation = spec.return_type.map(|ty| {
            let lowered = self.lower_type_in(ty, &env);
            match this_type {
                Some(this_type) => self.replace_this(lowered, this_type),
                None => lowered,
            }
        });

        let (declared_return, body_return, generator_context) =
            if let Some(fixed) = spec.fixed_body_return {
                (fixed, fixed, None)
            } else if spec.is_generator {
                match annotation.and_then(|ty| self.generator_parts(ty)) {
                    Some((yield_type, return_type)) => (
                        annotation.unwrap_or(TypeId::UNKNOWN),
                        return_type,
                        Some(GeneratorContext {
                            yield_type,
                            infer_yield: false,
                            inferred_yields: Vec::new(),
                        }),
                    ),
                    None => (
                        annotation.unwrap_or(TypeId::UNKNOWN),
                        TypeId::UNKNOWN,
                        Some(GeneratorContext {
                            yield_type: TypeId::UNKNOWN,
                            infer_yield: true,
                            inferred_yields: Vec::new(),
                        }),
                    ),
                }
            } else {
                match (spec.is_async, annotation) {
                    (false, Some(annotation)) => (annotation, annotation, None),
                    (false, None) => (TypeId::UNKNOWN, TypeId::UNKNOWN, None),
                    (true, Some(annotation)) if self.is_promise_type(annotation) => {
                        (annotation, self.unwrap_promise(annotation), None)
                    }
                    (true, Some(annotation)) => {
                        let declared = self.wrap_promise(annotation);
                        (declared, annotation, None)
                    }
                    (true, None) => (TypeId::UNKNOWN, TypeId::UNKNOWN, None),
                }
            };

        self.returns.push(ReturnContext {
            body_return,
            is_constructor: spec.is_constructor,
            inferred_returns: Vec::new(),
            generator: generator_context,
        });

        self.check_block(spec.body);
        let context = self.returns.pop().expect("return context");
        let final_return = if let Some(generator) = context.generator.as_ref() {
            let yielded = if generator.inferred_yields.is_empty() {
                generator.yield_type
            } else {
                self.arena_mut().union(&generator.inferred_yields)
            };
            let returned = if context.inferred_returns.is_empty() {
                if body_return == TypeId::UNKNOWN {
                    TypeId::VOID
                } else {
                    body_return
                }
            } else {
                self.arena_mut().union(&context.inferred_returns)
            };
            self.generator_type(yielded, returned)
        } else if body_return == TypeId::UNKNOWN {
            let result = if context.inferred_returns.is_empty() {
                TypeId::VOID
            } else {
                self.arena_mut().union(&context.inferred_returns)
            };
            if spec.is_async {
                self.wrap_promise(result)
            } else {
                result
            }
        } else {
            if !spec.is_constructor
                && body_return != TypeId::VOID
                && !self.accepts_no_return(body_return)
                && !block_returns(spec.body)
            {
                let wanted = self.display(body_return);
                self.error(
                    "E3063",
                    format!("not all code paths return a value of type `{wanted}`"),
                    spec.body.span,
                );
            }
            declared_return
        };

        self.pop_locals();
        self.pop_env();
        self.classes = saved_classes;
        self.in_trailing_closure = saved_trailing;
        if spec.is_generator {
            if let Some(span) = spec.declared_span {
                self.generator_return_types
                    .insert((self.module, span), final_return);
            }
        }
        final_return
    }

    /// Resolves a declaration name to its symbol, falling back to scope lookup
    /// for later overloads whose name span is not the symbol's declaration span.
    fn declaration_symbol(&self, name: &Ident) -> Option<crate::symbol::SymbolId> {
        self.symbol_at(name.span)
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_value(self.module_scope, &name.name)
            })
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_type(self.module_scope, &name.name)
            })
    }

    fn namespace_symbol(&self, name: &QualifiedName) -> Option<crate::symbol::SymbolId> {
        let first = name.parts.first()?;
        let mut symbol = self
            .symbol_at(first.span)
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_value(self.module_scope, &first.name)
            })
            .or_else(|| {
                self.analysis
                    .symbols
                    .lookup_type(self.module_scope, &first.name)
            })?;
        for part in name.parts.iter().skip(1) {
            symbol = self
                .analysis
                .symbols
                .lookup_member_in_namespace(symbol, &part.name)?;
        }
        Some(symbol)
    }
}

/// Returns whether `expr` syntactically names an assignable location.
///
/// Non-lvalue expressions (calls, literals, operator results) are allowed as
/// `for` initializers for their side effects and must not be flagged as
/// immutable assignments.
fn is_lvalue_shaped(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => is_lvalue_shaped(inner),
        ExprKind::Ident(_) | ExprKind::Member { .. } | ExprKind::Index { .. } => true,
        _ => false,
    }
}

/// Returns whether `block` guarantees that control leaves through `return`.
pub(crate) fn block_returns(block: &BlockStmt) -> bool {
    block.statements.iter().any(statement_returns)
}

fn statement_returns(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Return(_) => true,
        StmtKind::Block(block) => block_returns(block),
        StmtKind::If(if_stmt) => {
            statement_returns(&if_stmt.then_branch)
                && if_stmt
                    .else_branch
                    .as_ref()
                    .is_some_and(|branch| statement_returns(branch))
        }
        StmtKind::Try(try_stmt) => {
            if try_stmt.finally.as_ref().is_some_and(block_returns) {
                true
            } else {
                block_returns(&try_stmt.body)
                    && !try_stmt.catches.is_empty()
                    && try_stmt
                        .catches
                        .iter()
                        .all(|catch| block_returns(&catch.body))
            }
        }
        _ => false,
    }
}
