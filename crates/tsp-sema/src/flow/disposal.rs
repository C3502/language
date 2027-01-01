//! `using` / `await using` disposal checks.
//!
//! Every resource initializer must implement the standard-library
//! `Disposable` protocol (`dispose()` method). Synchronous `using` rejects
//! resources whose `dispose()` returns a `Promise` (including unions that
//! mention one), and `await using` is only permitted inside an `async`
//! function or at module top level.

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, BlockStmt, ClassDeclaration, ClassMember, Declaration,
    Expr, ExprKind, ForTarget, FunctionDeclaration, GeneratorFnExpr, InterfaceDeclaration,
    InterfaceMember, MatchArmBody, ModuleItem, NamespaceItem, SourceFile, Statement, StmtKind,
    VariableDeclaration, VariableKind, VariableStmt,
};

use super::FlowContext;

mod resource;

/// Runs `using` / `await using` checks over one user module.
pub(crate) fn check_module(
    context: &FlowContext<'_>,
    file: &SourceFile,
    diagnostics: &mut DiagnosticBag,
) {
    let mut checker = DisposalChecker {
        context,
        diagnostics,
        async_allowed: true,
        in_trailing: false,
    };
    checker.module_items(&file.items);
}

struct DisposalChecker<'a, 'c> {
    context: &'a FlowContext<'c>,
    diagnostics: &'a mut DiagnosticBag,
    async_allowed: bool,
    in_trailing: bool,
}

impl<'a, 'c> DisposalChecker<'a, 'c> {
    fn module_items(&mut self, items: &[ModuleItem]) {
        for item in items {
            match item {
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
                ModuleItem::ExportDefault(default) => self.expr(&default.expr),
                ModuleItem::Statement(statement) => self.statement(statement),
            }
        }
    }

    fn enter_function(&mut self, is_async: bool, run: impl FnOnce(&mut Self)) {
        let saved_async = self.async_allowed;
        let saved_trailing = self.in_trailing;
        self.async_allowed = is_async;
        self.in_trailing = false;
        run(self);
        self.async_allowed = saved_async;
        self.in_trailing = saved_trailing;
    }

    fn enter_trailing(&mut self, block: &BlockStmt) {
        let saved_trailing = self.in_trailing;
        self.in_trailing = true;
        for statement in &block.statements {
            self.statement(statement);
        }
        self.in_trailing = saved_trailing;
    }

    fn block(&mut self, block: &BlockStmt) {
        for statement in &block.statements {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StmtKind::Block(block) => self.block(block),
            StmtKind::Throw(throw_stmt) => self.expr(&throw_stmt.value),
            StmtKind::Variable(variable) => self.variable_statement(variable),
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::If(if_stmt) => {
                self.expr(&if_stmt.condition);
                self.statement(&if_stmt.then_branch);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.statement(else_branch);
                }
            }
            StmtKind::While(while_stmt) => {
                self.expr(&while_stmt.condition);
                self.statement(&while_stmt.body);
            }
            StmtKind::DoWhile(do_while) => {
                self.statement(&do_while.body);
                self.expr(&do_while.condition);
            }
            StmtKind::For(for_stmt) => {
                if let Some(init) = &for_stmt.init {
                    self.for_target(init);
                }
                if let Some(condition) = &for_stmt.condition {
                    self.expr(condition);
                }
                if let Some(update) = &for_stmt.update {
                    self.expr(update);
                }
                self.statement(&for_stmt.body);
            }
            StmtKind::ForIn(for_in) => {
                self.loop_binding(&for_in.target);
                self.expr(&for_in.iterable);
                self.statement(&for_in.body);
            }
            StmtKind::ForOf(for_of) => {
                self.loop_binding(&for_of.target);
                self.expr(&for_of.iterable);
                self.statement(&for_of.body);
            }
            StmtKind::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(inner)) = &return_stmt.value {
                    self.expr(inner);
                }
            }
            StmtKind::Try(try_stmt) => {
                self.block(&try_stmt.body);
                for catch in &try_stmt.catches {
                    if let Some(guard) = &catch.guard {
                        self.expr(guard);
                    }
                    self.block(&catch.body);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.block(finally);
                }
            }
            StmtKind::Expr { expr, .. } => self.expr(expr),
            StmtKind::Decl(declaration) => self.declaration(declaration),
        }
    }

    fn variable_statement(&mut self, variable: &VariableStmt) {
        if variable.kind == VariableKind::Using {
            self.check_using(
                variable.is_await,
                variable.default.as_deref(),
                variable.span,
            );
        }
        if let Some(default) = &variable.default {
            self.expr(default);
        }
    }

    fn for_target(&mut self, target: &ForTarget) {
        match target {
            ForTarget::Variable(declaration) => self.variable_declaration(declaration),
            ForTarget::Expr(expr) => self.expr(expr),
        }
    }

    /// Checks a `for..in` / `for..of` binding target. A `using` binding has no
    /// initializer; its resource type is the type of the loop binding itself.
    fn loop_binding(&mut self, target: &ForTarget) {
        match target {
            ForTarget::Variable(declaration) => {
                if declaration.kind == VariableKind::Using {
                    self.check_await_context(declaration.is_await, declaration.span);
                    if let tsp_syntax::ast::BindingPattern::Ident { name, .. } =
                        &declaration.pattern
                    {
                        if let Some(symbol) = self.context.symbol_at_span(name.span) {
                            if let Some(ty) = self.context.binding_type(symbol) {
                                self.check_resource_type(
                                    ty,
                                    declaration.is_await,
                                    declaration.span,
                                );
                            }
                        }
                    }
                }
                if let Some(default) = &declaration.default {
                    self.expr(default);
                }
            }
            ForTarget::Expr(expr) => self.expr(expr),
        }
    }

    fn variable_declaration(&mut self, declaration: &VariableDeclaration) {
        if declaration.kind == VariableKind::Using {
            self.check_using(
                declaration.is_await,
                declaration.default.as_deref(),
                declaration.span,
            );
        }
        if let Some(default) = &declaration.default {
            self.expr(default);
        }
    }

    fn declaration(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => self.function_declaration(function),
            Declaration::Class(class) => self.class_declaration(class),
            Declaration::Interface(interface) => self.interface_declaration(interface),
            Declaration::Macro(macro_decl) => {
                if let Some(body) = &macro_decl.body {
                    self.enter_function(macro_decl.is_async, |checker| checker.block(body));
                }
            }
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.statement(statement);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.statement(statement);
                }
            }
            Declaration::Effect(_)
            | Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_) => {}
        }
    }

    fn function_declaration(&mut self, function: &FunctionDeclaration) {
        if let Some(body) = &function.body {
            self.enter_function(function.is_async, |checker| checker.block(body));
        }
    }

    fn class_declaration(&mut self, class: &ClassDeclaration) {
        for member in &class.members {
            match member {
                ClassMember::Field {
                    default: Some(default),
                    ..
                } => {
                    self.enter_function(false, |checker| checker.expr(default));
                }
                ClassMember::Method {
                    is_async,
                    body: Some(body),
                    ..
                } => {
                    self.enter_function(*is_async, |checker| checker.block(body));
                }
                ClassMember::Getter {
                    body: Some(body), ..
                }
                | ClassMember::Setter {
                    body: Some(body), ..
                }
                | ClassMember::Constructor {
                    body: Some(body), ..
                }
                | ClassMember::StaticBlock { body, .. } => {
                    self.enter_function(false, |checker| checker.block(body));
                }
                _ => {}
            }
        }
    }

    fn interface_declaration(&mut self, interface: &InterfaceDeclaration) {
        for member in &interface.members {
            match member {
                InterfaceMember::Method {
                    body: Some(body), ..
                }
                | InterfaceMember::Getter {
                    body: Some(body), ..
                }
                | InterfaceMember::Setter {
                    body: Some(body), ..
                } => {
                    self.enter_function(false, |checker| checker.block(body));
                }
                _ => {}
            }
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Literal(_) | ExprKind::Ident(_) | ExprKind::This | ExprKind::Super => {}
            ExprKind::Paren(inner) => self.expr(inner),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.expr(&element.expr);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    self.expr(tag);
                }
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                        self.expr(&interpolation.expr);
                    }
                }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
                self.expr(operand)
            }
            ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expr(condition);
                self.expr(then_branch);
                self.expr(else_branch);
            }
            ExprKind::InstanceOf { expr: inner, .. } | ExprKind::As { expr: inner, .. } => {
                self.expr(inner)
            }
            ExprKind::Await(inner) => self.expr(inner),
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(inner)) = value {
                    self.expr(inner);
                }
            }
            ExprKind::Member { object, .. } => self.expr(object),
            ExprKind::Index { object, index, .. } => {
                self.expr(object);
                self.expr(index);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.expr(callee);
                for argument in args {
                    self.expr(&argument.expr);
                }
                if let Some(closure) = trailing_closure {
                    self.enter_trailing(closure);
                }
            }
            ExprKind::ArrowFunction(arrow) => self.arrow_function(arrow),
            ExprKind::GeneratorFunction(generator) => self.generator_function(generator),
            ExprKind::Match(match_expr) => {
                self.expr(&match_expr.scrutinee);
                for arm in &match_expr.arms {
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    match &arm.body {
                        MatchArmBody::Block(block) => self.block(block),
                        MatchArmBody::Expr(body) => self.expr(body),
                    }
                }
            }
            ExprKind::Import(_) => {}
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.expr(&interpolation.expr);
                    }
                }
            }
            ExprKind::Try(try_expr) => {
                self.block(&try_expr.body);
                for catch in &try_expr.catches {
                    if let Some(guard) = &catch.guard {
                        self.expr(guard);
                    }
                    self.block(&catch.body);
                }
                if let Some(finally) = &try_expr.finally {
                    self.block(finally);
                }
            }
        }
    }

    fn arrow_function(&mut self, arrow: &ArrowFnExpr) {
        self.enter_function(arrow.is_async, |checker| {
            if let ArrowFnParams::List { params, .. } = &arrow.params {
                for param in params {
                    if let Some(default) = &param.default {
                        checker.expr(default);
                    }
                }
            }
            match &arrow.body {
                ArrowBody::Block(block) => checker.block(block),
                ArrowBody::Expr(expr) => checker.expr(expr),
            }
        });
    }

    fn generator_function(&mut self, generator: &GeneratorFnExpr) {
        self.enter_function(generator.is_async, |checker| {
            checker.block(&generator.body);
        });
    }
}
