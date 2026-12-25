//! AST filtering and conditional-implementation selection.
//!
//! This module implements the early, syntax-only phase of conditional
//! compilation. It walks a parsed [`SourceFile`], removes every import,
//! declaration, member, and statement whose `@Platform`, `@Architecture`, or
//! `@Evaluation` condition does not match the active [`CompilationTarget`], and
//! resolves competing implementations of the same signature by strict
//! condition-set containment.

use std::collections::{BTreeMap, HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    AccessModifier, Annotation, BindingPattern, BlockStmt, ClassDeclaration, ClassMember,
    Declaration, DeclareGlobalDeclaration, EnumDeclaration, ExportDefaultDeclaration, Expr,
    ExprKind, FunctionDeclaration, IfStmt, ImportDeclaration, InterfaceDeclaration,
    InterfaceMember, KeywordType, LiteralKind, LiteralType, MacroDeclaration, MatchArmBody,
    ModuleItem, NamespaceDeclaration, NamespaceItem, Parameter, ReturnValue, SourceFile, Statement,
    StmtKind, TemplatePart, TryStmt, TupleElement, TypeDeclaration, TypeKind, TypeMatch,
    TypeMatchArmBody, TypeMatchBlock, TypeMatchBlockItem, TypeMatchPattern, TypeNode,
    TypeParameter, TypeQuery, TypeReference, YieldValue,
};

use super::{
    ArchitectureTarget, CompilationTarget, ConditionSet, EvaluationPhase, InactiveRegion,
    PlatformTarget,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Dimension {
    Platform,
    Architecture,
    Evaluation,
}

#[derive(Default)]
struct AliasMap {
    macros: HashMap<String, Dimension>,
    enums: HashMap<String, Dimension>,
    namespace: Option<String>,
    /// Local declaration names that shadow built-in conditional macro or
    /// target-enum names. Built-ins are matched by declaration identity, so a
    /// user `function Platform` or `enum PlatformTarget` must never be
    /// mistaken for the standard library conditional macros.
    shadowed: HashSet<String>,
}

/// Removes conditionally inactive items and resolves conditional
/// implementations for `target`.
pub fn filter_source_file(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag) {
    let (ast, diagnostics, _) = filter_source_file_with_inactive(ast, target);
    (ast, diagnostics)
}

/// Filters `ast` for `target` and also returns every excluded source region
/// together with a representative target where that region is active.
pub fn filter_source_file_with_inactive(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    filter_source_file_inner(ast, target, false)
}

/// Filters an ambient declaration file (`.d.tsp`).
///
/// Declaration files describe APIs rather than executable code, so their
/// unannotated declarations are available in every evaluation phase.
pub fn filter_declaration_file_with_inactive(
    ast: &SourceFile,
    target: CompilationTarget,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    filter_source_file_inner(ast, target, true)
}

fn filter_source_file_inner(
    ast: &SourceFile,
    target: CompilationTarget,
    declaration_file: bool,
) -> (SourceFile, DiagnosticBag, Vec<InactiveRegion>) {
    let aliases = collect_aliases(ast);
    let mut context = FilterContext {
        target,
        aliases,
        declaration_file,
        diagnostics: DiagnosticBag::new(),
        inactive: Vec::new(),
    };
    let items = context.filter_module_items(&ast.items);
    let filtered = SourceFile {
        source: ast.source,
        items,
        span: ast.span,
    };
    (filtered, context.diagnostics, context.inactive)
}

struct FilterContext {
    target: CompilationTarget,
    aliases: AliasMap,
    declaration_file: bool,
    diagnostics: DiagnosticBag,
    inactive: Vec<InactiveRegion>,
}

/// Information used to group conditional implementations in one scope.
struct GroupInfo {
    name: String,
    /// Normalized full signature: generic parameters and bounds, parameter
    /// types, return type, async/generator nature, and access/static/optional
    /// modifiers. Implementations only compete when their full signatures
    /// agree.
    signature: String,
    condition: ConditionSet,
    conditional: bool,
    span: Span,
}

/// Outcome of specificity selection for one item or member.
#[derive(Copy, Clone, Debug)]
enum KeepDecision {
    /// The item stays in the filtered scope.
    Keep,
    /// The item is excluded; `Some(condition)` is the unique more specific
    /// winner's condition, `None` means the group was ambiguous.
    Inactive(Option<ConditionSet>),
}

impl FilterContext {
    fn evaluate_annotations(
        &mut self,
        annotations: &[Annotation],
        all_phases: bool,
    ) -> (ConditionSet, bool) {
        evaluate_annotations(
            annotations,
            &self.aliases,
            all_phases,
            &mut self.diagnostics,
        )
    }

    fn record_inactive(
        &mut self,
        span: Span,
        annotations: &[Annotation],
        active_target: Option<CompilationTarget>,
    ) {
        self.inactive.push(InactiveRegion {
            span: span_with_annotations(span, annotations),
            active_target,
        });
    }

    fn record_shadowed(
        &mut self,
        span: Span,
        annotations: &[Annotation],
        condition: Option<ConditionSet>,
        winner: Option<ConditionSet>,
    ) {
        let active_target =
            condition.and_then(|condition| shadowed_active_target(condition, winner, self.target));
        self.record_inactive(span, annotations, active_target);
    }

    fn filter_module_items(&mut self, items: &[ModuleItem]) -> Vec<ModuleItem> {
        let mut survivors: Vec<&ModuleItem> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for item in items {
            let (condition, conditional) = self.evaluate_annotations(
                module_item_annotations(item),
                module_item_all_phases(item, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    module_item_span(item),
                    module_item_annotations(item),
                    condition.sample_target(self.target),
                );
                continue;
            }
            infos.push(function_info_from_module_item(item, condition, conditional));
            survivors.push(item);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((item, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_module_item_children(item)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    module_item_span(item),
                    module_item_annotations(item),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    fn filter_module_item_children(&mut self, item: &ModuleItem) -> ModuleItem {
        match item {
            ModuleItem::Import(_) => item.clone(),
            ModuleItem::Export(_) => item.clone(),
            ModuleItem::ExportDefault(declaration) => {
                ModuleItem::ExportDefault(ExportDefaultDeclaration {
                    expr: self.filter_expr(&declaration.expr),
                    ..declaration.clone()
                })
            }
            ModuleItem::Statement(statement) => {
                ModuleItem::Statement(self.filter_statement_children(statement))
            }
        }
    }

    fn filter_namespace_items(&mut self, items: &[NamespaceItem]) -> Vec<NamespaceItem> {
        let mut survivors: Vec<&NamespaceItem> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for item in items {
            let (condition, conditional) = self.evaluate_annotations(
                namespace_item_annotations(item),
                namespace_item_all_phases(item, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    namespace_item_span(item),
                    namespace_item_annotations(item),
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match item {
                NamespaceItem::Statement(statement) => {
                    function_info_from_statement(statement, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(item);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((item, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => match item {
                    NamespaceItem::Import(_) | NamespaceItem::Export(_) => {
                        result.push(item.clone())
                    }
                    NamespaceItem::Statement(statement) => {
                        result.push(NamespaceItem::Statement(
                            self.filter_statement_children(statement),
                        ));
                    }
                },
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    namespace_item_span(item),
                    namespace_item_annotations(item),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    fn filter_statement_list(&mut self, statements: &[Statement]) -> Vec<Statement> {
        let mut survivors: Vec<&Statement> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for statement in statements {
            let annotations = statement_annotations(statement);
            let (condition, conditional) = self.evaluate_annotations(
                annotations,
                statement_all_phases(statement, self.declaration_file),
            );
            if !condition.matches(self.target) {
                self.record_inactive(
                    statement.span,
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            infos.push(function_info_from_statement(
                statement,
                condition,
                conditional,
            ));
            survivors.push(statement);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((statement, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_statement_children(statement)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    statement.span,
                    statement_annotations(statement),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    fn filter_statement(&mut self, statement: &Statement) -> Option<Statement> {
        let annotations = statement_annotations(statement);
        let (condition, _) = self.evaluate_annotations(
            annotations,
            statement_all_phases(statement, self.declaration_file),
        );
        if !condition.matches(self.target) {
            self.record_inactive(
                statement.span,
                annotations,
                condition.sample_target(self.target),
            );
            return None;
        }
        Some(self.filter_statement_children(statement))
    }

    fn filter_statement_or_empty(&mut self, statement: &Statement) -> Statement {
        self.filter_statement(statement)
            .unwrap_or_else(|| empty_statement_from(statement))
    }

    fn filter_statement_children(&mut self, statement: &Statement) -> Statement {
        let kind = match &statement.kind {
            StmtKind::Block(block) => StmtKind::Block(self.filter_block(block)),
            StmtKind::Variable(variable) => {
                let mut variable = variable.clone();
                if let Some(default) = &mut variable.default {
                    **default = self.filter_expr(default);
                }
                StmtKind::Variable(variable)
            }
            StmtKind::TypeAlias(alias) => StmtKind::TypeAlias(alias.clone()),
            StmtKind::If(branch) => StmtKind::If(self.filter_if(branch)),
            StmtKind::While(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                loop_stmt.condition = self.filter_expr(&loop_stmt.condition);
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::While(loop_stmt)
            }
            StmtKind::DoWhile(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                loop_stmt.condition = self.filter_expr(&loop_stmt.condition);
                StmtKind::DoWhile(loop_stmt)
            }
            StmtKind::For(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                if let Some(init) = &mut loop_stmt.init {
                    **init = self.filter_for_target(init);
                }
                if let Some(condition) = &mut loop_stmt.condition {
                    **condition = self.filter_expr(condition);
                }
                if let Some(update) = &mut loop_stmt.update {
                    **update = self.filter_expr(update);
                }
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::For(loop_stmt)
            }
            StmtKind::ForIn(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.target = self.filter_for_target(&loop_stmt.target);
                loop_stmt.iterable = Box::new(self.filter_expr(&loop_stmt.iterable));
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::ForIn(loop_stmt)
            }
            StmtKind::ForOf(loop_stmt) => {
                let mut loop_stmt = loop_stmt.clone();
                *loop_stmt.target = self.filter_for_target(&loop_stmt.target);
                loop_stmt.iterable = Box::new(self.filter_expr(&loop_stmt.iterable));
                *loop_stmt.body = self.filter_statement_or_empty(&loop_stmt.body);
                StmtKind::ForOf(loop_stmt)
            }
            StmtKind::Return(return_stmt) => {
                let mut return_stmt = return_stmt.clone();
                if let Some(ReturnValue::Expr(expr)) = &mut return_stmt.value {
                    *expr = self.filter_expr(expr);
                }
                StmtKind::Return(return_stmt)
            }
            StmtKind::Break(break_stmt) => StmtKind::Break(break_stmt.clone()),
            StmtKind::Continue(continue_stmt) => StmtKind::Continue(continue_stmt.clone()),
            StmtKind::Try(try_stmt) => StmtKind::Try(self.filter_try(try_stmt)),
            StmtKind::Expr {
                expr,
                has_semicolon,
            } => StmtKind::Expr {
                expr: self.filter_expr(expr),
                has_semicolon: *has_semicolon,
            },
            StmtKind::Decl(declaration) => {
                StmtKind::Decl(Box::new(self.filter_declaration_children(declaration)))
            }
        };
        Statement {
            id: statement.id,
            annotations: statement.annotations.clone(),
            kind,
            span: statement.span,
        }
    }

    fn filter_if(&mut self, branch: &IfStmt) -> IfStmt {
        IfStmt {
            condition: self.filter_expr(&branch.condition),
            then_branch: Box::new(self.filter_statement_or_empty(&branch.then_branch)),
            else_branch: branch
                .else_branch
                .as_ref()
                .map(|else_branch| Box::new(self.filter_statement_or_empty(else_branch))),
            span: branch.span,
        }
    }

    fn filter_for_target(
        &mut self,
        target: &tsp_syntax::ast::ForTarget,
    ) -> tsp_syntax::ast::ForTarget {
        match target {
            tsp_syntax::ast::ForTarget::Variable(variable) => {
                let mut variable = variable.clone();
                if let Some(default) = &mut variable.default {
                    **default = self.filter_expr(default);
                }
                tsp_syntax::ast::ForTarget::Variable(variable)
            }
            tsp_syntax::ast::ForTarget::Expr(expr) => {
                tsp_syntax::ast::ForTarget::Expr(self.filter_expr(expr))
            }
        }
    }

    fn filter_try(&mut self, try_stmt: &TryStmt) -> TryStmt {
        TryStmt {
            body: self.filter_block(&try_stmt.body),
            catches: try_stmt
                .catches
                .iter()
                .map(|catch| tsp_syntax::ast::CatchClause {
                    pattern: catch.pattern.clone(),
                    guard: catch.guard.as_ref().map(|guard| self.filter_expr(guard)),
                    body: self.filter_block(&catch.body),
                    span: catch.span,
                })
                .collect(),
            finally: try_stmt
                .finally
                .as_ref()
                .map(|block| self.filter_block(block)),
            span: try_stmt.span,
        }
    }

    fn filter_block(&mut self, block: &BlockStmt) -> BlockStmt {
        BlockStmt {
            statements: self.filter_statement_list(&block.statements),
            span: block.span,
        }
    }

    fn filter_declaration_children(&mut self, declaration: &Declaration) -> Declaration {
        match declaration {
            Declaration::Class(class) => Declaration::Class(ClassDeclaration {
                members: self.filter_class_members(&class.members),
                ..class.clone()
            }),
            Declaration::Interface(interface) => Declaration::Interface(InterfaceDeclaration {
                members: self.filter_interface_members(&interface.members),
                ..interface.clone()
            }),
            Declaration::Enum(enum_decl) => Declaration::Enum(EnumDeclaration {
                ..enum_decl.clone()
            }),
            Declaration::TypeBlock(type_decl) => Declaration::TypeBlock(TypeDeclaration {
                ..type_decl.clone()
            }),
            Declaration::Function(function) => Declaration::Function(FunctionDeclaration {
                body: function.body.as_ref().map(|body| self.filter_block(body)),
                ..function.clone()
            }),
            Declaration::Namespace(namespace) => Declaration::Namespace(NamespaceDeclaration {
                items: self.filter_namespace_items(&namespace.items),
                ..namespace.clone()
            }),
            Declaration::Annotation(annotation) => Declaration::Annotation(annotation.clone()),
            Declaration::Macro(macro_decl) => Declaration::Macro(MacroDeclaration {
                body: macro_decl.body.as_ref().map(|body| self.filter_block(body)),
                ..macro_decl.clone()
            }),
            Declaration::DeclareGlobal(global) => {
                Declaration::DeclareGlobal(DeclareGlobalDeclaration {
                    statements: self.filter_statement_list(&global.statements),
                    span: global.span,
                })
            }
        }
    }

    fn filter_class_members(&mut self, members: &[ClassMember]) -> Vec<ClassMember> {
        let mut survivors: Vec<&ClassMember> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for member in members {
            let annotations = class_member_annotations(member).unwrap_or(&[]);
            let (condition, conditional) =
                self.evaluate_annotations(annotations, self.declaration_file);
            if !condition.matches(self.target) {
                self.record_inactive(
                    class_member_span(member),
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match member {
                ClassMember::Method { .. } => {
                    class_method_group_info(member, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(member);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((member, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_class_member_children(member)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    class_member_span(member),
                    class_member_annotations(member).unwrap_or(&[]),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    fn filter_class_member_children(&mut self, member: &ClassMember) -> ClassMember {
        let mut member = member.clone();
        match &mut member {
            ClassMember::Field { default, .. } => {
                if let Some(default) = default {
                    *default = self.filter_expr(default);
                }
            }
            ClassMember::Method { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Getter { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Setter { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Constructor { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::StaticBlock { body, .. } => {
                *body = self.filter_block(body);
            }
        }
        member
    }

    fn filter_interface_members(&mut self, members: &[InterfaceMember]) -> Vec<InterfaceMember> {
        let mut survivors: Vec<&InterfaceMember> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for member in members {
            let annotations = interface_member_annotations(member);
            let (condition, conditional) =
                self.evaluate_annotations(annotations, self.declaration_file);
            if !condition.matches(self.target) {
                self.record_inactive(
                    interface_member_span(member),
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match member {
                InterfaceMember::Method { .. } => {
                    interface_method_group_info(member, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(member);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((member, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_interface_member_children(member)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    interface_member_span(member),
                    interface_member_annotations(member),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    fn filter_interface_member_children(&mut self, member: &InterfaceMember) -> InterfaceMember {
        let mut member = member.clone();
        match &mut member {
            InterfaceMember::Method {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            InterfaceMember::Getter {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            InterfaceMember::Setter {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            _ => {}
        }
        member
    }

    fn filter_expr(&mut self, expr: &Expr) -> Expr {
        let mut expr = expr.clone();
        self.filter_expr_in_place(&mut expr);
        expr
    }

    fn filter_expr_in_place(&mut self, expr: &mut Expr) {
        match &mut expr.kind {
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_) => {}
            ExprKind::Paren(inner) => self.filter_expr_in_place(inner),
            ExprKind::Array(elements) => {
                for element in elements.iter_mut().flatten() {
                    self.filter_expr_in_place(&mut element.expr);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &mut template.tag {
                    self.filter_expr_in_place(tag);
                }
                for part in &mut template.parts {
                    if let TemplatePart::Interpolation(interpolation) = part {
                        self.filter_expr_in_place(&mut interpolation.expr);
                    }
                }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => {
                self.filter_expr_in_place(operand);
            }
            ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
                self.filter_expr_in_place(left);
                self.filter_expr_in_place(right);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.filter_expr_in_place(condition);
                self.filter_expr_in_place(then_branch);
                self.filter_expr_in_place(else_branch);
            }
            ExprKind::InstanceOf { expr, .. } | ExprKind::As { expr, .. } => {
                self.filter_expr_in_place(expr);
            }
            ExprKind::Await(inner) => self.filter_expr_in_place(inner),
            ExprKind::Yield { value, .. } => {
                if let Some(YieldValue::Expr(value)) = value {
                    self.filter_expr_in_place(value);
                }
            }
            ExprKind::Member { object, .. } => self.filter_expr_in_place(object),
            ExprKind::Index { object, index, .. } => {
                self.filter_expr_in_place(object);
                self.filter_expr_in_place(index);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.filter_expr_in_place(callee);
                for argument in args {
                    self.filter_expr_in_place(&mut argument.expr);
                }
                if let Some(closure) = trailing_closure {
                    *closure = self.filter_block(closure);
                }
            }
            ExprKind::ArrowFunction(arrow) => {
                self.filter_arrow_body(&mut arrow.body);
            }
            ExprKind::GeneratorFunction(generator) => {
                generator.body = self.filter_block(&generator.body);
            }
            ExprKind::Match(match_expr) => {
                self.filter_expr_in_place(&mut match_expr.scrutinee);
                for arm in &mut match_expr.arms {
                    if let Some(guard) = &mut arm.guard {
                        self.filter_expr_in_place(guard);
                    }
                    match &mut arm.body {
                        MatchArmBody::Block(block) => *block = self.filter_block(block),
                        MatchArmBody::Expr(expr) => self.filter_expr_in_place(expr),
                    }
                }
            }
            ExprKind::Quote(quote) => {
                for part in &mut quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.filter_expr_in_place(&mut interpolation.expr);
                    }
                }
            }
        }
    }

    fn filter_arrow_body(&mut self, body: &mut tsp_syntax::ast::ArrowBody) {
        match body {
            tsp_syntax::ast::ArrowBody::Block(block) => *block = self.filter_block(block),
            tsp_syntax::ast::ArrowBody::Expr(expr) => self.filter_expr_in_place(expr),
        }
    }
}

fn empty_statement_from(statement: &Statement) -> Statement {
    Statement {
        id: statement.id,
        annotations: Vec::new(),
        kind: StmtKind::Block(BlockStmt {
            statements: Vec::new(),
            span: statement.span,
        }),
        span: statement.span,
    }
}

fn module_item_annotations(item: &ModuleItem) -> &[Annotation] {
    match item {
        ModuleItem::Import(declaration) => &declaration.annotations,
        ModuleItem::Export(declaration) => &declaration.annotations,
        ModuleItem::ExportDefault(declaration) => &declaration.annotations,
        ModuleItem::Statement(statement) => statement_annotations(statement),
    }
}

fn namespace_item_annotations(item: &NamespaceItem) -> &[Annotation] {
    match item {
        NamespaceItem::Import(declaration) => &declaration.annotations,
        NamespaceItem::Export(declaration) => &declaration.annotations,
        NamespaceItem::Statement(statement) => statement_annotations(statement),
    }
}

fn statement_annotations(statement: &Statement) -> &[Annotation] {
    match &statement.kind {
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::DeclareGlobal(_) => &statement.annotations,
            other => declaration_annotations(other),
        },
        _ => &statement.annotations,
    }
}

fn declaration_annotations(declaration: &Declaration) -> &[Annotation] {
    match declaration {
        Declaration::Class(declaration) => &declaration.annotations,
        Declaration::Interface(declaration) => &declaration.annotations,
        Declaration::Enum(declaration) => &declaration.annotations,
        Declaration::TypeBlock(declaration) => &declaration.annotations,
        Declaration::Function(declaration) => &declaration.annotations,
        Declaration::Namespace(declaration) => &declaration.annotations,
        Declaration::Annotation(declaration) => &declaration.annotations,
        Declaration::Macro(declaration) => &declaration.annotations,
        Declaration::DeclareGlobal(_) => &[],
    }
}

fn class_member_annotations(member: &ClassMember) -> Option<&[Annotation]> {
    match member {
        ClassMember::Field { annotations, .. }
        | ClassMember::Method { annotations, .. }
        | ClassMember::Getter { annotations, .. }
        | ClassMember::Setter { annotations, .. }
        | ClassMember::Constructor { annotations, .. } => Some(annotations),
        ClassMember::StaticBlock { .. } => None,
    }
}

fn interface_member_annotations(member: &InterfaceMember) -> &[Annotation] {
    match member {
        InterfaceMember::Field { annotations, .. }
        | InterfaceMember::Method { annotations, .. }
        | InterfaceMember::Getter { annotations, .. }
        | InterfaceMember::Setter { annotations, .. }
        | InterfaceMember::CallSignature { annotations, .. }
        | InterfaceMember::ConstructSignature { annotations, .. } => annotations,
    }
}

fn is_function_declaration(statement: &Statement) -> bool {
    matches!(
        &statement.kind,
        StmtKind::Decl(declaration) if matches!(declaration.as_ref(), Declaration::Function(_))
    )
}

fn function_info_from_statement(
    statement: &Statement,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return None;
    };
    let Declaration::Function(function) = declaration.as_ref() else {
        return None;
    };
    function_group_info(function, condition, conditional)
}

fn function_group_info(
    function: &FunctionDeclaration,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let name = function.name.as_ref()?.name.clone();
    Some(GroupInfo {
        name,
        signature: CallableSignature {
            type_params: &function.type_params,
            params: &function.params,
            return_type: function.return_type.as_ref(),
            is_async: function.is_async,
            is_generator: function.is_generator,
            access: None,
            is_static: false,
            is_optional: false,
        }
        .normalize(),
        condition,
        conditional,
        span: function.span,
    })
}

fn function_info_from_module_item(
    item: &ModuleItem,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    match item {
        ModuleItem::Statement(statement) => {
            function_info_from_statement(statement, condition, conditional)
        }
        _ => None,
    }
}

fn class_method_group_info(
    member: &ClassMember,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let ClassMember::Method {
        access,
        is_static,
        is_async,
        is_generator,
        name,
        is_optional,
        type_params,
        params,
        return_type,
        span,
        ..
    } = member
    else {
        return None;
    };
    Some(GroupInfo {
        name: name.name.clone(),
        signature: CallableSignature {
            type_params,
            params,
            return_type: return_type.as_ref(),
            is_async: *is_async,
            is_generator: *is_generator,
            access: *access,
            is_static: *is_static,
            is_optional: *is_optional,
        }
        .normalize(),
        condition,
        conditional,
        span: *span,
    })
}

fn interface_method_group_info(
    member: &InterfaceMember,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let InterfaceMember::Method {
        name,
        is_optional,
        type_params,
        params,
        return_type,
        span,
        ..
    } = member
    else {
        return None;
    };
    Some(GroupInfo {
        name: name.name.clone(),
        signature: CallableSignature {
            type_params,
            params,
            return_type: return_type.as_ref(),
            is_async: false,
            is_generator: false,
            access: None,
            is_static: false,
            is_optional: *is_optional,
        }
        .normalize(),
        condition,
        conditional,
        span: *span,
    })
}

/// Selects the unique strict-subset winner of every group that contains at
/// least one conditional implementation.
fn specificity_decisions(
    infos: &[Option<GroupInfo>],
    diagnostics: &mut DiagnosticBag,
) -> Vec<KeepDecision> {
    // `BTreeMap` keeps diagnostic order deterministic across runs while
    // grouping by the full normalized signature (not just name and arity).
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (index, info) in infos.iter().enumerate() {
        if let Some(info) = info {
            groups
                .entry((info.name.clone(), info.signature.clone()))
                .or_default()
                .push(index);
        }
    }

    let mut decisions = vec![KeepDecision::Keep; infos.len()];
    for ((name, _signature), indices) in &groups {
        if indices.len() < 2 {
            continue;
        }
        let has_conditional = indices
            .iter()
            .any(|&index| infos[index].as_ref().is_some_and(|info| info.conditional));
        if !has_conditional {
            continue;
        }
        let winners: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&candidate| {
                let candidate_condition = infos[candidate]
                    .as_ref()
                    .expect("group index has info")
                    .condition;
                indices.iter().all(|&other| {
                    if other == candidate {
                        true
                    } else {
                        let other_condition = infos[other]
                            .as_ref()
                            .expect("group index has info")
                            .condition;
                        candidate_condition.is_strict_subset_of(&other_condition)
                    }
                })
            })
            .collect();
        if winners.len() == 1 {
            let winner_condition = infos[winners[0]]
                .as_ref()
                .expect("group index has info")
                .condition;
            for &index in indices {
                if index != winners[0] {
                    decisions[index] = KeepDecision::Inactive(Some(winner_condition));
                }
            }
        } else {
            let mut diagnostic = Diagnostic::error(format!(
                "ambiguous conditional implementation of `{name}`: {} matching implementations are not comparable by specificity",
                indices.len()
            ))
            .with_code("E1001")
            .with_primary(
                infos[indices[0]].as_ref().expect("group index has info").span,
                "competing implementation",
            );
            for &index in indices.iter().skip(1) {
                diagnostic = diagnostic.with_secondary(
                    infos[index].as_ref().expect("group index has info").span,
                    "competing implementation",
                );
            }
            diagnostics.push(diagnostic);
            for &index in indices {
                decisions[index] = KeepDecision::Inactive(None);
            }
        }
    }
    decisions
}

/// Finds a representative target where a shadowed implementation would be
/// active, avoiding the more specific winner's condition when possible.
fn shadowed_active_target(
    condition: ConditionSet,
    winner: Option<ConditionSet>,
    base: CompilationTarget,
) -> Option<CompilationTarget> {
    let sample = condition.sample_target(base)?;
    let Some(winner) = winner else {
        return Some(sample);
    };
    if !winner.matches(sample) {
        return Some(sample);
    }
    for platform in PlatformTarget::ALL {
        for architecture in ArchitectureTarget::ALL {
            for evaluation in [EvaluationPhase::Runtime, EvaluationPhase::CompileTime] {
                let target = CompilationTarget {
                    platform,
                    architecture,
                    evaluation,
                };
                if condition.matches(target) && !winner.matches(target) {
                    return Some(target);
                }
            }
        }
    }
    None
}

/// Expands `span` to cover any leading annotations that start before it.
fn span_with_annotations(span: Span, annotations: &[Annotation]) -> Span {
    let start = annotations
        .iter()
        .map(|annotation| annotation.span.start)
        .fold(span.start, u32::min);
    let end = annotations
        .iter()
        .map(|annotation| annotation.span.end)
        .fold(span.end, u32::max);
    Span::new(span.source, start, end)
}

fn module_item_span(item: &ModuleItem) -> Span {
    match item {
        ModuleItem::Import(declaration) => declaration.span,
        ModuleItem::Export(declaration) => declaration.span,
        ModuleItem::ExportDefault(declaration) => declaration.span,
        ModuleItem::Statement(statement) => statement.span,
    }
}

fn module_item_all_phases(item: &ModuleItem, declaration_file: bool) -> bool {
    match item {
        // Imports and exports are structural: they participate in every phase.
        ModuleItem::Import(_) | ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => true,
        // Unannotated declarations default to runtime-only execution.
        ModuleItem::Statement(_) => declaration_file,
    }
}

fn namespace_item_span(item: &NamespaceItem) -> Span {
    match item {
        NamespaceItem::Import(declaration) => declaration.span,
        NamespaceItem::Export(declaration) => declaration.span,
        NamespaceItem::Statement(statement) => statement.span,
    }
}

fn namespace_item_all_phases(item: &NamespaceItem, declaration_file: bool) -> bool {
    match item {
        NamespaceItem::Import(_) | NamespaceItem::Export(_) => true,
        NamespaceItem::Statement(_) => declaration_file,
    }
}

fn statement_all_phases(statement: &Statement, declaration_file: bool) -> bool {
    declaration_file || !is_function_declaration(statement)
}

fn class_member_span(member: &ClassMember) -> Span {
    match member {
        ClassMember::Field { span, .. }
        | ClassMember::Method { span, .. }
        | ClassMember::Getter { span, .. }
        | ClassMember::Setter { span, .. }
        | ClassMember::Constructor { span, .. }
        | ClassMember::StaticBlock { span, .. } => *span,
    }
}

fn interface_member_span(member: &InterfaceMember) -> Span {
    match member {
        InterfaceMember::Field { span, .. }
        | InterfaceMember::Method { span, .. }
        | InterfaceMember::Getter { span, .. }
        | InterfaceMember::Setter { span, .. }
        | InterfaceMember::CallSignature { span, .. }
        | InterfaceMember::ConstructSignature { span, .. } => *span,
    }
}

fn collect_aliases(ast: &SourceFile) -> AliasMap {
    let mut aliases = AliasMap::default();
    // Local declarations take precedence over imported built-in names:
    // built-ins are matched by declaration identity, so a same-named user
    // `function Platform` or `enum PlatformTarget` must never be mistaken for
    // the standard library conditional macros.
    for item in &ast.items {
        if let ModuleItem::Statement(statement) = item {
            collect_shadowed_names(statement, &mut aliases.shadowed);
        }
    }
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) => record_import_aliases(declaration, &mut aliases),
            ModuleItem::Statement(statement) => collect_statement_aliases(statement, &mut aliases),
            _ => {}
        }
    }
    aliases
}

fn collect_shadowed_names(statement: &Statement, shadowed: &mut HashSet<String>) {
    match &statement.kind {
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::Class(class) => {
                if let Some(name) = &class.name {
                    shadowed.insert(name.name.clone());
                }
            }
            Declaration::Interface(interface) => {
                shadowed.insert(interface.name.name.clone());
            }
            Declaration::Enum(enum_decl) => {
                shadowed.insert(enum_decl.name.name.clone());
            }
            Declaration::TypeBlock(type_decl) => {
                shadowed.insert(type_decl.name.name.clone());
            }
            Declaration::Function(function) => {
                if let Some(name) = &function.name {
                    shadowed.insert(name.name.clone());
                }
            }
            Declaration::Namespace(namespace) => {
                if let Some(first) = namespace.name.parts.first() {
                    shadowed.insert(first.name.clone());
                }
            }
            Declaration::Annotation(annotation) => {
                shadowed.insert(annotation.name.name.clone());
            }
            Declaration::Macro(macro_decl) => {
                shadowed.insert(macro_decl.name.name.clone());
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    collect_shadowed_names(statement, shadowed);
                }
            }
        },
        StmtKind::TypeAlias(alias) => {
            shadowed.insert(alias.name.name.clone());
        }
        StmtKind::Variable(variable) => collect_shadowed_binding(&variable.pattern, shadowed),
        _ => {}
    }
}

fn collect_shadowed_binding(pattern: &BindingPattern, shadowed: &mut HashSet<String>) {
    match pattern {
        BindingPattern::Ident { name, .. } => {
            shadowed.insert(name.name.clone());
        }
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                collect_shadowed_binding(element, shadowed);
            }
            if let Some(rest) = rest {
                collect_shadowed_binding(rest, shadowed);
            }
        }
    }
}

fn collect_statement_aliases(statement: &Statement, aliases: &mut AliasMap) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    match declaration.as_ref() {
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                match item {
                    NamespaceItem::Import(declaration) => {
                        record_import_aliases(declaration, aliases)
                    }
                    NamespaceItem::Statement(statement) => {
                        collect_statement_aliases(statement, aliases)
                    }
                    NamespaceItem::Export(_) => {}
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement_aliases(statement, aliases);
            }
        }
        _ => {}
    }
}

fn record_import_aliases(declaration: &ImportDeclaration, aliases: &mut AliasMap) {
    if crate::module_graph::specifier_text(&declaration.source) != "std" {
        // Imports from user modules are ordinary local bindings; they must not
        // be mistaken for the standard library conditional macros.
        record_non_std_import_shadowed(declaration, &mut aliases.shadowed);
        return;
    }
    let Some(clause) = &declaration.clause else {
        return;
    };
    if let Some(namespace) = &clause.namespace {
        if !aliases.shadowed.contains(&namespace.name) {
            aliases
                .namespace
                .get_or_insert_with(|| namespace.name.clone());
        }
    }
    let Some(named) = &clause.named else {
        return;
    };
    for specifier in named {
        let local = specifier
            .alias
            .as_ref()
            .map_or_else(|| specifier.name.name.clone(), |alias| alias.name.clone());
        if aliases.shadowed.contains(&local) {
            continue;
        }
        match specifier.name.name.as_str() {
            "Platform" => {
                aliases.macros.insert(local, Dimension::Platform);
            }
            "Architecture" => {
                aliases.macros.insert(local, Dimension::Architecture);
            }
            "Evaluation" => {
                aliases.macros.insert(local, Dimension::Evaluation);
            }
            "PlatformTarget" => {
                aliases.enums.insert(local, Dimension::Platform);
            }
            "ArchitectureTarget" => {
                aliases.enums.insert(local, Dimension::Architecture);
            }
            "EvaluationTarget" => {
                aliases.enums.insert(local, Dimension::Evaluation);
            }
            _ => {}
        }
    }
}

fn record_non_std_import_shadowed(declaration: &ImportDeclaration, shadowed: &mut HashSet<String>) {
    let Some(clause) = &declaration.clause else {
        return;
    };
    if let Some(default) = &clause.default {
        shadowed.insert(default.name.clone());
    }
    if let Some(namespace) = &clause.namespace {
        shadowed.insert(namespace.name.clone());
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            let local = specifier
                .alias
                .as_ref()
                .map_or_else(|| specifier.name.name.clone(), |alias| alias.name.clone());
            shadowed.insert(local);
        }
    }
}

fn annotation_dimension(annotation: &Annotation, aliases: &AliasMap) -> Option<Dimension> {
    match annotation.name.parts.as_slice() {
        [single] if !aliases.shadowed.contains(&single.name) => {
            aliases.macros.get(&single.name).copied()
        }
        [first, second]
            if !aliases.shadowed.contains(&first.name)
                && aliases.namespace.as_deref() == Some(first.name.as_str()) =>
        {
            dimension_from_macro_name(&second.name)
        }
        _ => None,
    }
}

fn dimension_from_macro_name(name: &str) -> Option<Dimension> {
    match name {
        "Platform" => Some(Dimension::Platform),
        "Architecture" => Some(Dimension::Architecture),
        "Evaluation" => Some(Dimension::Evaluation),
        _ => None,
    }
}

fn dimension_name(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Platform => "Platform",
        Dimension::Architecture => "Architecture",
        Dimension::Evaluation => "Evaluation",
    }
}

fn enum_name(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Platform => "PlatformTarget",
        Dimension::Architecture => "ArchitectureTarget",
        Dimension::Evaluation => "EvaluationTarget",
    }
}

fn evaluate_annotations(
    annotations: &[Annotation],
    aliases: &AliasMap,
    all_phases: bool,
    diagnostics: &mut DiagnosticBag,
) -> (ConditionSet, bool) {
    let mut platforms: Option<u32> = None;
    let mut architectures: Option<u32> = None;
    let mut evaluations: Option<u32> = None;
    let mut conditional = false;

    for annotation in annotations {
        let Some(dimension) = annotation_dimension(annotation, aliases) else {
            continue;
        };
        conditional = true;
        let macro_name = dimension_name(dimension);
        let Some(arguments) = annotation
            .arguments
            .as_ref()
            .filter(|arguments| !arguments.is_empty())
        else {
            diagnostics.push(
                Diagnostic::error(format!("`@{macro_name}` requires at least one argument"))
                    .with_code("E1002")
                    .with_primary(annotation.span, "missing conditional target"),
            );
            continue;
        };
        let mut mask = 0u32;
        for argument in arguments {
            let bit = if argument.is_spread {
                None
            } else {
                argument_value_bit(&argument.expr, dimension, aliases)
            };
            match bit {
                Some(bit) => mask |= bit,
                None => diagnostics.push(
                    Diagnostic::error(format!(
                        "unrecognized argument to `@{macro_name}`: expected a member of `{}`",
                        enum_name(dimension)
                    ))
                    .with_code("E1002")
                    .with_primary(argument.span, "not a valid conditional target"),
                ),
            }
        }
        if mask == 0 {
            // Invalid arguments never constrain the condition: silently
            // treating them as an empty mask would prune the declaration with
            // no further explanation. The E1002 diagnostics above already make
            // the error explicit.
            continue;
        }
        match dimension {
            Dimension::Platform => {
                platforms = Some(platforms.unwrap_or(0) | mask);
            }
            Dimension::Architecture => {
                architectures = Some(architectures.unwrap_or(0) | mask);
            }
            Dimension::Evaluation => {
                evaluations = Some(evaluations.unwrap_or(0) | mask);
            }
        }
    }

    let default_evaluation = if all_phases {
        3
    } else {
        ConditionSet::EVALUATION_RUNTIME
    };
    let condition = ConditionSet {
        platforms: platforms.unwrap_or(ConditionSet::PLATFORM_ALL),
        architectures: architectures.unwrap_or(ConditionSet::ARCHITECTURE_ALL),
        evaluations: evaluations.unwrap_or(default_evaluation),
    };
    (condition, conditional)
}

fn argument_value_bit(expr: &Expr, dimension: Dimension, aliases: &AliasMap) -> Option<u32> {
    let expr = strip_parens(expr);
    if let ExprKind::Literal(literal) = &expr.kind {
        let LiteralKind::String(raw) = &literal.kind else {
            return None;
        };
        let text = raw
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .or_else(|| {
                raw.strip_prefix('\'')
                    .and_then(|text| text.strip_suffix('\''))
            })
            .unwrap_or(raw);
        return member_bit(dimension, text);
    }

    let path = expr_path(expr)?;
    if path.is_empty() {
        return None;
    }
    if path.len() == 1 {
        if aliases.shadowed.contains(path[0]) {
            return None;
        }
        return member_bit(dimension, path[0]);
    }
    let qualifier = path[path.len() - 2];
    let qualifier_matches = !aliases.shadowed.contains(qualifier)
        && (aliases
            .enums
            .get(qualifier)
            .is_some_and(|enum_dimension| *enum_dimension == dimension)
            || canonical_enum_matches(dimension, qualifier));
    if !qualifier_matches {
        return None;
    }
    member_bit(dimension, path[path.len() - 1])
}

fn strip_parens(mut expr: &Expr) -> &Expr {
    while let ExprKind::Paren(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

fn expr_path(expr: &Expr) -> Option<Vec<&str>> {
    match &expr.kind {
        ExprKind::Ident(identifier) => Some(vec![identifier.name.as_str()]),
        ExprKind::Member {
            object, property, ..
        } => {
            let mut path = expr_path(object)?;
            path.push(property.name.as_str());
            Some(path)
        }
        _ => None,
    }
}

fn canonical_enum_matches(dimension: Dimension, qualifier: &str) -> bool {
    match dimension {
        Dimension::Platform => qualifier == "PlatformTarget",
        Dimension::Architecture => qualifier == "ArchitectureTarget",
        Dimension::Evaluation => qualifier == "EvaluationTarget",
    }
}

fn member_bit(dimension: Dimension, name: &str) -> Option<u32> {
    match dimension {
        Dimension::Platform => PlatformTarget::parse(name).map(|value| 1 << (value as u32)),
        Dimension::Architecture => ArchitectureTarget::parse(name).map(|value| 1 << (value as u32)),
        Dimension::Evaluation => EvaluationPhase::parse(name).map(|value| match value {
            EvaluationPhase::CompileTime => 1,
            EvaluationPhase::Runtime => 2,
        }),
    }
}

/// The normalized parts of a callable signature that decide whether two
/// conditional implementations belong to the same implementation group.
struct CallableSignature<'a> {
    type_params: &'a [TypeParameter],
    params: &'a [Parameter],
    return_type: Option<&'a TypeNode>,
    is_async: bool,
    is_generator: bool,
    access: Option<AccessModifier>,
    is_static: bool,
    is_optional: bool,
}

impl CallableSignature<'_> {
    fn normalize(&self) -> String {
        let mut signature = String::new();
        if self.is_async {
            signature.push_str("async ");
        }
        if self.is_static {
            signature.push_str("static ");
        }
        if let Some(access) = self.access {
            signature.push_str(match access {
                AccessModifier::Public => "public ",
                AccessModifier::Protected => "protected ",
                AccessModifier::Private => "private ",
            });
        }
        signature.push_str(if self.is_generator {
            "generator"
        } else {
            "function"
        });
        if self.is_optional {
            signature.push('?');
        }
        signature.push_str(&type_parameters_signature(self.type_params));
        signature.push('(');
        for (index, parameter) in self.params.iter().enumerate() {
            if index > 0 {
                signature.push_str(", ");
            }
            if parameter.is_rest {
                signature.push_str("...");
            }
            match parameter.ty.as_ref() {
                Some(ty) => signature.push_str(&type_signature(ty)),
                None => signature.push_str("<untyped>"),
            }
            if parameter.is_optional {
                signature.push('?');
            }
        }
        signature.push_str(") -> ");
        match self.return_type {
            Some(return_type) => signature.push_str(&type_signature(return_type)),
            None => signature.push_str("<inferred>"),
        }
        signature
    }
}

fn type_parameters_signature(type_params: &[TypeParameter]) -> String {
    if type_params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = type_params
        .iter()
        .map(|parameter| {
            let mut text = parameter.name.name.clone();
            if let Some(constraint) = &parameter.constraint {
                text.push_str(" extends ");
                text.push_str(&type_signature(constraint));
            }
            if let Some(default) = &parameter.default {
                text.push_str(" = ");
                text.push_str(&type_signature(default));
            }
            text
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

fn type_signature(ty: &TypeNode) -> String {
    match &ty.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => format!(
            "({} extends {} ? {} : {})",
            type_signature(check),
            type_signature(extends),
            type_signature(true_type),
            type_signature(false_type)
        ),
        TypeKind::Union(types) => normalized_type_list(types, " | "),
        TypeKind::Intersection(types) => normalized_type_list(types, " & "),
        TypeKind::Readonly(inner) => format!("readonly {}", type_signature(inner)),
        TypeKind::Array(inner) => format!("{}[]", type_signature(inner)),
        TypeKind::IndexedAccess { object, index } => {
            format!("{}[{}]", type_signature(object), type_signature(index))
        }
        TypeKind::Reference(reference) => reference_signature(reference),
        TypeKind::Tuple(elements) => tuple_signature(elements),
        TypeKind::Literal(literal) => literal_type_signature(literal),
        TypeKind::Keyword(keyword) => match keyword {
            KeywordType::Unknown => "unknown",
            KeywordType::Never => "never",
            KeywordType::Void => "void",
            KeywordType::This => "this",
        }
        .to_string(),
        TypeKind::TypeQuery(query) => match query {
            TypeQuery::QualifiedName(name) => format!("typeof {}", qualified_name_signature(name)),
            TypeQuery::Import(source) => format!("typeof import({source})"),
        },
        TypeKind::Infer { constraint, .. } => match constraint {
            Some(constraint) => format!("infer extends {}", type_signature(constraint)),
            None => "infer".to_string(),
        },
        TypeKind::Match(type_match) => type_match_signature(type_match),
        TypeKind::Paren(inner) => type_signature(inner),
    }
}

fn normalized_type_list(types: &[TypeNode], separator: &str) -> String {
    let mut parts: Vec<String> = types.iter().map(type_signature).collect();
    parts.sort();
    parts.dedup();
    parts.join(separator)
}

fn reference_signature(reference: &TypeReference) -> String {
    let mut text = qualified_name_signature(&reference.name);
    if !reference.type_args.is_empty() {
        let arguments: Vec<String> = reference.type_args.iter().map(type_signature).collect();
        text.push('<');
        text.push_str(&arguments.join(", "));
        text.push('>');
    }
    text
}

fn qualified_name_signature(name: &tsp_syntax::ast::QualifiedName) -> String {
    name.parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn tuple_signature(elements: &[TupleElement]) -> String {
    let parts: Vec<String> = elements
        .iter()
        .map(|element| {
            let mut text = String::new();
            if element.is_rest {
                text.push_str("...");
            }
            // Tuple labels are documentation only; normalize them away so two
            // structurally identical tuples share a signature.
            text.push_str(&type_signature(&element.ty));
            text
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

fn literal_type_signature(literal: &LiteralType) -> String {
    match literal {
        LiteralType::Int { negative, raw, .. } => {
            format!(
                "{}{}",
                if *negative { "-" } else { "" },
                raw.replace('_', "")
            )
        }
        LiteralType::Float { negative, raw, .. } => {
            format!(
                "{}{}",
                if *negative { "-" } else { "" },
                raw.replace('_', "")
            )
        }
        LiteralType::String { raw, .. } => raw.clone(),
        LiteralType::Boolean { value, .. } => value.to_string(),
        LiteralType::Null(_) => "null".to_string(),
        LiteralType::Undefined(_) => "undefined".to_string(),
    }
}

fn type_match_signature(type_match: &TypeMatch) -> String {
    let arms: Vec<String> = type_match
        .arms
        .iter()
        .map(|arm| {
            let pattern = match &arm.pattern {
                TypeMatchPattern::Wildcard(_) => "_".to_string(),
                TypeMatchPattern::Type(ty) => type_signature(ty),
            };
            let body = match &arm.body {
                TypeMatchArmBody::Type(ty) => type_signature(ty),
                TypeMatchArmBody::Block(block) => type_match_block_signature(block),
            };
            format!("{pattern} => {body}")
        })
        .collect();
    format!(
        "match ({}) {{ {} }}",
        type_signature(&type_match.scrutinee),
        arms.join(", ")
    )
}

fn type_match_block_signature(block: &TypeMatchBlock) -> String {
    let mut items: Vec<String> = block
        .items
        .iter()
        .map(|item| match item {
            TypeMatchBlockItem::TypeAlias(alias) => {
                format!("type {} = {}", alias.name.name, type_signature(&alias.ty))
            }
            TypeMatchBlockItem::Return(return_stmt) => match &return_stmt.value {
                Some(ReturnValue::Type(ty)) => format!("return {}", type_signature(ty)),
                Some(ReturnValue::Expr(_)) => "return <expr>".to_string(),
                None => "return".to_string(),
            },
            TypeMatchBlockItem::Match(inner) => type_match_signature(inner),
            TypeMatchBlockItem::Yield { ty, .. } => format!("yield {}", type_signature(ty)),
        })
        .collect();
    if let Some(tail) = &block.tail {
        items.push(type_signature(tail));
    }
    format!("{{ {} }}", items.join("; "))
}
