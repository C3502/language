//! Syntax walker that records declarations, member sites, and call sites.

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    AssignOp, BindingPattern, ExportKind, Expr, ExprKind, Ident, ImportDeclaration, ModuleItem,
    Pattern, PatternKind, QuoteExpr, SourceFile, Statement, StmtKind, TypeNode, VariableKind,
};
use tsp_syntax::visit::{self, Visitor};

use super::{
    binding_idents, CallSite, DeclEntry, DeclKind, ImportSite, MemberSite, ModuleIndex, OwnerInfo,
    PatternMemberSite, RefSite, TypeParameterScope,
};

/// One variable binding site, grouped to keep the walker signature compact.
struct VariableSite<'a> {
    kind: VariableKind,
    pattern: &'a BindingPattern,
    ty: Option<&'a TypeNode>,
    default: Option<&'a Expr>,
    span: Span,
    top_level: bool,
}

#[derive(Default)]
pub(super) struct Walker<'a> {
    pub(super) decls: Vec<DeclEntry<'a>>,
    pub(super) type_parameter_scopes: Vec<TypeParameterScope<'a>>,
    pub(super) members: Vec<MemberSite<'a>>,
    pub(super) pattern_members: Vec<PatternMemberSite<'a>>,
    pub(super) calls: Vec<CallSite<'a>>,
    pub(super) imports: Vec<ImportSite<'a>>,
    pub(super) module_specifiers: Vec<(&'a str, Span)>,
    pub(super) ref_sites: Vec<RefSite>,
    pub(super) this_spans: Vec<Span>,
    pub(super) super_spans: Vec<Span>,
    pub(super) write_spans: Vec<Span>,
    pub(super) macro_bodies: Vec<Span>,
    pub(super) quotes: Vec<&'a QuoteExpr>,
    pub(super) namespace_path: Vec<String>,
    pub(super) in_catch_pattern: bool,
    pub(super) in_match_pattern: bool,
}

impl<'a> Walker<'a> {
    pub(super) fn record_type_parameter_scope(
        &mut self,
        span: Span,
        params: &'a [tsp_syntax::ast::TypeParameter],
    ) {
        if !params.is_empty() {
            self.type_parameter_scopes
                .push(TypeParameterScope { span, params });
        }
    }

    pub(super) fn module_item(&mut self, item: &'a ModuleItem, owner: &OwnerInfo, top_level: bool) {
        match item {
            ModuleItem::Import(declaration) => self.import_declaration(declaration),
            ModuleItem::Export(declaration) => match &declaration.kind {
                ExportKind::Named(specifiers, Some(source)) => {
                    self.push_module_specifier(declaration.source_span, source);
                    for specifier in specifiers {
                        self.imports.push(ImportSite {
                            source,
                            decl_span: declaration.span,
                            specifier,
                        });
                    }
                }
                ExportKind::Named(_, None) => {}
                ExportKind::All(_, source) => {
                    self.push_module_specifier(declaration.source_span, source);
                }
            },
            ModuleItem::ExportDefault(declaration) => self.expr(&declaration.expr),
            ModuleItem::Statement(statement) => self.statement(statement, owner, top_level),
        }
    }

    pub(super) fn push_module_specifier(&mut self, source_span: Option<Span>, source: &'a str) {
        if let Some(span) = source_span {
            self.module_specifiers.push((source, span));
        }
    }

    pub(super) fn import_declaration(&mut self, declaration: &'a ImportDeclaration) {
        self.push_module_specifier(declaration.source_span, &declaration.source);
        let Some(clause) = &declaration.clause else {
            return;
        };
        if let Some(named) = &clause.named {
            for specifier in named {
                self.imports.push(ImportSite {
                    source: &declaration.source,
                    decl_span: declaration.span,
                    specifier,
                });
            }
        }
    }

    pub(super) fn statement(
        &mut self,
        statement: &'a Statement,
        owner: &OwnerInfo,
        top_level: bool,
    ) {
        match &statement.kind {
            StmtKind::Block(block) => self.block(block),
            StmtKind::Variable(variable) => {
                self.variable(
                    VariableSite {
                        kind: variable.kind,
                        pattern: &variable.pattern,
                        ty: variable.ty.as_deref(),
                        default: variable.default.as_deref(),
                        span: variable.span,
                        top_level,
                    },
                    owner,
                );
            }
            StmtKind::TypeAlias(alias) => self.type_alias(alias, owner),
            StmtKind::If(if_stmt) => {
                self.expr(&if_stmt.condition);
                self.statement(&if_stmt.then_branch, owner, false);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.statement(else_branch, owner, false);
                }
            }
            StmtKind::While(while_stmt) => {
                self.expr(&while_stmt.condition);
                self.statement(&while_stmt.body, owner, false);
            }
            StmtKind::DoWhile(do_while) => {
                self.statement(&do_while.body, owner, false);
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
                self.statement(&for_stmt.body, owner, false);
            }
            StmtKind::ForIn(for_in) => {
                self.for_target(&for_in.target);
                self.expr(&for_in.iterable);
                self.statement(&for_in.body, owner, false);
            }
            StmtKind::ForOf(for_of) => {
                self.for_target(&for_of.target);
                self.expr(&for_of.iterable);
                self.statement(&for_of.body, owner, false);
            }
            StmtKind::Return(return_stmt) => {
                if let Some(value) = &return_stmt.value {
                    match value {
                        tsp_syntax::ast::ReturnValue::Expr(expr) => self.expr(expr),
                        tsp_syntax::ast::ReturnValue::Type(ty) => self.ty(ty),
                    }
                }
            }
            StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::Throw(throw_stmt) => self.expr(&throw_stmt.value),
            StmtKind::Try(try_stmt) => {
                self.block(&try_stmt.body);
                for catch in &try_stmt.catches {
                    self.catch_clause(catch);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.block(finally);
                }
            }
            StmtKind::Expr { expr, .. } => self.expr(expr),
            StmtKind::Decl(declaration) => {
                self.declaration(declaration, Some(statement.id), owner);
            }
        }
    }

    pub(super) fn block(&mut self, block: &'a tsp_syntax::ast::BlockStmt) {
        for statement in &block.statements {
            self.statement(statement, &OwnerInfo::none(), false);
        }
    }

    pub(super) fn for_target(&mut self, target: &'a tsp_syntax::ast::ForTarget) {
        match target {
            tsp_syntax::ast::ForTarget::Variable(variable) => {
                self.variable(
                    VariableSite {
                        kind: variable.kind,
                        pattern: &variable.pattern,
                        ty: variable.ty.as_deref(),
                        default: variable.default.as_deref(),
                        span: variable.span,
                        top_level: false,
                    },
                    &OwnerInfo::none(),
                );
            }
            tsp_syntax::ast::ForTarget::Expr(expr) => self.expr(expr),
        }
    }

    fn variable(&mut self, site: VariableSite<'a>, owner: &OwnerInfo) {
        for name in binding_idents(site.pattern) {
            self.decls.push(DeclEntry {
                name: name.name.clone(),
                name_span: name.span,
                full_span: site.span,
                node: None,
                owner: owner.clone(),
                kind: DeclKind::Variable {
                    kind: site.kind,
                    is_top_level: site.top_level,
                    pattern: site.pattern,
                    ty: site.ty,
                },
            });
        }
        if let Some(ty) = site.ty {
            self.ty(ty);
        }
        if let Some(default) = site.default {
            self.expr(default);
        }
    }

    pub(super) fn expr(&mut self, expr: &'a Expr) {
        self.visit_expr(expr);
    }

    fn record_write_target(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::Ident(ident) => self.write_spans.push(ident.span),
            ExprKind::Paren(inner) => self.record_write_target(inner),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.record_write_target(&element.expr);
                }
            }
            ExprKind::Member { property, .. } => self.write_spans.push(property.span),
            _ => {}
        }
    }

    pub(super) fn catch_clause(&mut self, catch: &'a tsp_syntax::ast::CatchClause) {
        let saved_in_catch = self.in_catch_pattern;
        self.in_catch_pattern = true;
        match &catch.binding {
            Some(tsp_syntax::ast::CatchBinding::Pattern(pattern)) => self.pattern(pattern),
            Some(tsp_syntax::ast::CatchBinding::Effect(effect)) => {
                for arg in &effect.effect_type.type_args {
                    self.ty(arg);
                }
                for arg in &effect.args {
                    self.pattern(arg);
                }
                self.decls.push(DeclEntry {
                    name: effect.resume.name.clone(),
                    name_span: effect.resume.span,
                    full_span: effect.resume.span,
                    node: None,
                    owner: OwnerInfo::none(),
                    kind: DeclKind::ResumeBinding,
                });
            }
            None => {}
        }
        self.in_catch_pattern = saved_in_catch;
        if let Some(guard) = &catch.guard {
            self.expr(guard);
        }
        self.block(&catch.body);
    }

    pub(super) fn pattern(&mut self, pattern: &'a Pattern) {
        match &pattern.kind {
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern);
                }
            }
            PatternKind::Type {
                is_mutable,
                name,
                ty,
            } => {
                self.record_ref(pattern.id, name.span);
                self.push_pattern_binding(pattern, name, *is_mutable, Some(ty));
                self.ty(ty);
            }
            PatternKind::Array { elements, rest } => {
                for element in elements.iter().flatten() {
                    self.pattern(element);
                }
                if let Some(rest) = rest {
                    self.pattern(rest);
                }
            }
            PatternKind::Enum { path, args, .. } => {
                if path.parts.len() >= 2 {
                    let split = path.parts.len() - 1;
                    let receiver_end = path.parts[split - 1].span.end;
                    let member = &path.parts[split];
                    self.pattern_members.push(PatternMemberSite {
                        receiver: path,
                        dot_span: Span::new(path.span.source, receiver_end, member.span.start),
                        member,
                    });
                }
                self.record_qualified_ref(pattern.id, path);
                if let Some(args) = args {
                    for arg in args {
                        self.pattern(arg);
                    }
                }
            }
            PatternKind::Ident { is_mutable, name } => {
                self.record_ref(pattern.id, name.span);
                self.push_pattern_binding(pattern, name, *is_mutable, None);
            }
            PatternKind::Wildcard | PatternKind::Literal(_) => {}
            PatternKind::FloatConstant(_) => {}
        }
    }

    fn push_pattern_binding(
        &mut self,
        pattern: &'a Pattern,
        name: &'a Ident,
        is_mutable: bool,
        ty: Option<&'a TypeNode>,
    ) {
        self.decls.push(DeclEntry {
            name: name.name.clone(),
            name_span: name.span,
            full_span: pattern.span,
            node: None,
            owner: OwnerInfo::none(),
            kind: DeclKind::PatternBinding {
                is_mutable,
                is_catch_param: self.in_catch_pattern,
                is_match_param: self.in_match_pattern && !self.in_catch_pattern,
                ty,
            },
        });
    }
}

impl<'a> Visitor<'a> for Walker<'a> {
    fn visit_expr(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::This => self.this_spans.push(expr.span),
            ExprKind::Super => self.super_spans.push(expr.span),
            ExprKind::Ident(ident) => self.record_ref(expr.id, ident.span),
            ExprKind::Update { operand, .. } => self.record_write_target(operand),
            ExprKind::Assign { op, left, .. } if is_write_assignment(*op) => {
                self.record_write_target(left);
            }
            ExprKind::Member {
                object, property, ..
            } => {
                self.record_ref(expr.id, property.span);
                self.members.push(MemberSite { object, property });
            }
            ExprKind::Call { callee, .. } => self.calls.push(CallSite { call: expr, callee }),
            ExprKind::ArrowFunction(arrow) => {
                if let tsp_syntax::ast::ArrowFnParams::List { type_params, .. } = &arrow.params {
                    self.record_type_parameter_scope(arrow.span, type_params);
                    for param in type_params {
                        self.record_type_parameter(param, "<arrow>");
                    }
                }
            }
            ExprKind::GeneratorFunction(generator) => {
                self.record_type_parameter_scope(generator.span, &generator.type_params);
                for param in &generator.type_params {
                    self.record_type_parameter(param, "<generator>");
                }
            }
            ExprKind::Quote(quote) => self.quotes.push(quote),
            ExprKind::Match(match_expr) => {
                self.expr(&match_expr.scrutinee);
                for arm in &match_expr.arms {
                    let saved = self.in_match_pattern;
                    self.in_match_pattern = true;
                    self.visit_pattern(&arm.pattern);
                    self.in_match_pattern = saved;
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    match &arm.body {
                        tsp_syntax::ast::MatchArmBody::Block(block) => self.block(block),
                        tsp_syntax::ast::MatchArmBody::Expr(body) => self.expr(body),
                    }
                }
                return;
            }
            ExprKind::Try(try_expr) => {
                // `TryExpression` shares the `try`/`catch` shape with the
                // statement form; index it the same way (including the
                // `resume` binding of an effect handler).
                self.block(&try_expr.body);
                for catch in &try_expr.catches {
                    self.catch_clause(catch);
                }
                if let Some(finally) = &try_expr.finally {
                    self.block(finally);
                }
                // The children were indexed above; walking them again through
                // the generic visitor would duplicate declarations.
                return;
            }
            _ => {}
        }
        visit::walk_expr(self, expr);
    }

    fn visit_pattern(&mut self, pattern: &'a Pattern) {
        match &pattern.kind {
            PatternKind::Type {
                is_mutable,
                name,
                ty,
            } => {
                self.record_ref(pattern.id, name.span);
                self.push_pattern_binding(pattern, name, *is_mutable, Some(ty));
            }
            PatternKind::Enum { path, .. } => {
                if path.parts.len() >= 2 {
                    let split = path.parts.len() - 1;
                    let receiver_end = path.parts[split - 1].span.end;
                    let member = &path.parts[split];
                    self.pattern_members.push(PatternMemberSite {
                        receiver: path,
                        dot_span: Span::new(path.span.source, receiver_end, member.span.start),
                        member,
                    });
                }
                self.record_qualified_ref(pattern.id, path);
            }
            PatternKind::Ident { is_mutable, name } => {
                self.record_ref(pattern.id, name.span);
                self.push_pattern_binding(pattern, name, *is_mutable, None);
            }
            PatternKind::Or(_)
            | PatternKind::Wildcard
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_)
            | PatternKind::Array { .. } => {}
        }
        visit::walk_pattern(self, pattern);
    }

    fn visit_type_node(&mut self, ty: &'a TypeNode) {
        match &ty.kind {
            tsp_syntax::ast::TypeKind::Reference(reference) => {
                self.record_qualified_ref(ty.id, &reference.name)
            }
            tsp_syntax::ast::TypeKind::TypeQuery(tsp_syntax::ast::TypeQuery::QualifiedName(
                name,
            )) => self.record_qualified_ref(ty.id, name),
            tsp_syntax::ast::TypeKind::Keyword(tsp_syntax::ast::KeywordType::This) => {
                self.this_spans.push(ty.span)
            }
            tsp_syntax::ast::TypeKind::Infer { name, .. } => self.record_ref(ty.id, name.span),
            _ => {}
        }
        visit::walk_type_node(self, ty);
    }

    fn visit_block(&mut self, block: &'a tsp_syntax::ast::BlockStmt) {
        self.block(block);
    }

    fn visit_statement(&mut self, statement: &'a Statement) {
        self.statement(statement, &OwnerInfo::none(), false);
    }

    fn visit_param(&mut self, param: &'a tsp_syntax::ast::Parameter) {
        self.parameter(param);
    }
}

fn is_write_assignment(op: AssignOp) -> bool {
    matches!(
        op,
        AssignOp::Assign
            | AssignOp::AddAssign
            | AssignOp::SubtractAssign
            | AssignOp::MultiplyAssign
            | AssignOp::DivideAssign
            | AssignOp::RemainderAssign
            | AssignOp::ExponentAssign
            | AssignOp::ShiftLeftAssign
            | AssignOp::ShiftRightAssign
            | AssignOp::ShiftRightUnsignedAssign
            | AssignOp::BitwiseAndAssign
            | AssignOp::BitwiseOrAssign
            | AssignOp::BitwiseXorAssign
            | AssignOp::LogicalAndAssign
            | AssignOp::LogicalOrAssign
            | AssignOp::NullishAssign
    )
}

/// Walks `ast` and returns the completed syntax index.
pub(super) fn walk_module<'a>(ast: &'a SourceFile) -> ModuleIndex<'a> {
    let mut walker = Walker::default();
    for item in &ast.items {
        walker.module_item(item, &OwnerInfo::none(), true);
    }
    ModuleIndex {
        decls: walker.decls,
        type_parameter_scopes: walker.type_parameter_scopes,
        members: walker.members,
        pattern_members: walker.pattern_members,
        calls: walker.calls,
        imports: walker.imports,
        module_specifiers: walker.module_specifiers,
        ref_sites: walker.ref_sites,
        this_spans: walker.this_spans,
        super_spans: walker.super_spans,
        write_spans: walker.write_spans,
        macro_bodies: walker.macro_bodies,
        quotes: walker.quotes,
        quote_parts: Vec::new(),
        member_receivers: Vec::new(),
        pattern_member_ends: Vec::new(),
        decl_ends: Vec::new(),
        member_ends: Vec::new(),
        call_ends: Vec::new(),
        macro_body_ends: Vec::new(),
        quote_part_ends: Vec::new(),
    }
}
