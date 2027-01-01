//! Parameter-level effect inference and non-escaping validation.
//!
//! `@Inject(fn)` forwards a callback's capability requirement to callers of the
//! enclosing callable. The callback itself is only borrowed for the duration of
//! that call, so it may be invoked or forwarded to another `@Inject` slot but
//! may not escape. Implementation bodies in `.tsp` files infer this contract
//! when the declaration head does not spell out an `@Inject(...)` contract.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    Annotation, ArrowBody, ArrowFnExpr, ArrowFnParams, BlockStmt, ClassMember, Declaration, Expr,
    ExprKind, ForTarget, GeneratorFnExpr, InterfaceMember, MatchArmBody, ModuleItem, NamespaceItem,
    Parameter, Statement, StmtKind, VariableStmt,
};

use super::{CallArgument, ResolvedCall, TypeCheckResult, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::{CallableType, Type, TypeArena, TypeId, TypeWorld};
use crate::NameAnalysis;

type ModuleId = crate::ModuleId;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Function {
        symbol: SymbolId,
        overload_index: usize,
    },
    Method {
        owner: SymbolId,
        name: String,
        overload_index: usize,
    },
    Constructor {
        owner: SymbolId,
        overload_index: usize,
    },
}

struct DeclarationInfo<'a> {
    module: ModuleId,
    annotations: &'a [Annotation],
    params: &'a [Parameter],
    body: &'a BlockStmt,
    target: Target,
}

#[derive(Clone)]
struct ParamInfo {
    index: usize,
    symbol: SymbolId,
    name: String,
    callable: bool,
    explicit: bool,
}

#[derive(Default)]
struct Usage {
    allowed: bool,
    escape: Option<Span>,
}

struct UsageScanner<'a> {
    analysis: &'a NameAnalysis,
    world: &'a TypeWorld,
    checked: &'a TypeCheckResult,
    module: ModuleId,
    by_symbol: HashMap<SymbolId, usize>,
    usage: Vec<Usage>,
}

impl<'a> UsageScanner<'a> {
    fn new(
        analysis: &'a NameAnalysis,
        world: &'a TypeWorld,
        checked: &'a TypeCheckResult,
        module: ModuleId,
        params: &'a [ParamInfo],
    ) -> Self {
        let by_symbol = params
            .iter()
            .enumerate()
            .map(|(slot, param)| (param.symbol, slot))
            .collect();
        Self {
            analysis,
            world,
            checked,
            module,
            by_symbol,
            usage: params.iter().map(|_| Usage::default()).collect(),
        }
    }

    fn scan_block(&mut self, block: &BlockStmt, nested: bool) {
        for statement in &block.statements {
            self.scan_statement(statement, nested);
        }
    }

    fn scan_statement(&mut self, statement: &Statement, nested: bool) {
        match &statement.kind {
            StmtKind::Block(block) => self.scan_block(block, nested),
            StmtKind::Variable(variable) => self.scan_variable(variable, nested),
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::If(if_stmt) => {
                self.scan_expr(&if_stmt.condition, nested);
                self.scan_statement(&if_stmt.then_branch, nested);
                if let Some(branch) = &if_stmt.else_branch {
                    self.scan_statement(branch, nested);
                }
            }
            StmtKind::While(while_stmt) => {
                self.scan_expr(&while_stmt.condition, nested);
                self.scan_statement(&while_stmt.body, nested);
            }
            StmtKind::DoWhile(do_while) => {
                self.scan_statement(&do_while.body, nested);
                self.scan_expr(&do_while.condition, nested);
            }
            StmtKind::For(for_stmt) => {
                if let Some(init) = &for_stmt.init {
                    match init.as_ref() {
                        ForTarget::Variable(variable) => {
                            if let Some(default) = &variable.default {
                                self.scan_expr(default, nested);
                            }
                        }
                        ForTarget::Expr(expr) => self.scan_expr(expr, nested),
                    }
                }
                if let Some(condition) = &for_stmt.condition {
                    self.scan_expr(condition, nested);
                }
                if let Some(update) = &for_stmt.update {
                    self.scan_expr(update, nested);
                }
                self.scan_statement(&for_stmt.body, nested);
            }
            StmtKind::ForIn(for_in) => {
                self.scan_for_target(&for_in.target, nested);
                self.scan_expr(&for_in.iterable, nested);
                self.scan_statement(&for_in.body, nested);
            }
            StmtKind::ForOf(for_of) => {
                self.scan_for_target(&for_of.target, nested);
                self.scan_expr(&for_of.iterable, nested);
                self.scan_statement(&for_of.body, nested);
            }
            StmtKind::Return(return_stmt) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &return_stmt.value {
                    self.scan_expr(expr, nested);
                }
            }
            StmtKind::Throw(throw_stmt) => self.scan_expr(&throw_stmt.value, nested),
            StmtKind::Try(try_stmt) => {
                self.scan_block(&try_stmt.body, nested);
                for catch in &try_stmt.catches {
                    if let Some(guard) = &catch.guard {
                        self.scan_expr(guard, nested);
                    }
                    self.scan_block(&catch.body, nested);
                }
                if let Some(finally) = &try_stmt.finally {
                    self.scan_block(finally, nested);
                }
            }
            StmtKind::Expr { expr, .. } => self.scan_expr(expr, nested),
            StmtKind::Decl(declaration) => self.scan_declaration_capture(declaration),
        }
    }

    fn scan_variable(&mut self, variable: &VariableStmt, nested: bool) {
        if let Some(default) = &variable.default {
            self.scan_expr(default, nested);
        }
    }

    fn scan_for_target(&mut self, target: &ForTarget, nested: bool) {
        match target {
            ForTarget::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.scan_expr(default, nested);
                }
            }
            ForTarget::Expr(expr) => self.scan_expr(expr, nested),
        }
    }

    fn scan_expr(&mut self, expr: &Expr, nested: bool) {
        match &expr.kind {
            ExprKind::Literal(_) | ExprKind::This | ExprKind::Super | ExprKind::Import(_) => {}
            ExprKind::Ident(ident) => self.reference(expr.id, ident, nested),
            ExprKind::Paren(inner)
            | ExprKind::Unary { operand: inner, .. }
            | ExprKind::Update { operand: inner, .. }
            | ExprKind::Await(inner)
            | ExprKind::As { expr: inner, .. }
            | ExprKind::InstanceOf { expr: inner, .. } => self.scan_expr(inner, nested),
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.scan_expr(&element.expr, nested);
                }
            }
            ExprKind::Template(template) => {
                if let Some(tag) = &template.tag {
                    self.scan_expr(tag, nested);
                }
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(interpolation) = part {
                        self.scan_expr(&interpolation.expr, nested);
                    }
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.scan_expr(left, nested);
                self.scan_expr(right, nested);
            }
            ExprKind::Assign { left, right, .. } => {
                self.scan_expr(left, nested);
                self.scan_expr(right, nested);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.scan_expr(condition, nested);
                self.scan_expr(then_branch, nested);
                self.scan_expr(else_branch, nested);
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(inner)) = value {
                    self.scan_expr(inner, nested);
                }
            }
            ExprKind::Member { object, .. } => self.scan_expr(object, nested),
            ExprKind::Index { object, index, .. } => {
                self.scan_expr(object, nested);
                self.scan_expr(index, nested);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                if !nested {
                    if let Some((_, node)) = direct_ident(callee) {
                        if let Some(slot) = self.reference_slot(node) {
                            self.usage[slot].allowed = true;
                        } else {
                            self.scan_expr(callee, nested);
                        }
                    } else {
                        self.scan_expr(callee, nested);
                    }
                } else {
                    self.scan_expr(callee, nested);
                }

                for argument in args {
                    let direct = direct_ident(&argument.expr);
                    if !nested
                        && !argument.is_spread
                        && direct.is_some_and(|(_, node)| {
                            self.reference_slot(node).is_some_and(|slot| {
                                self.is_inject_argument(expr, &argument.expr, slot)
                            })
                        })
                    {
                        let (_, node) = direct.expect("checked above");
                        let slot = self.reference_slot(node).expect("checked above");
                        self.usage[slot].allowed = true;
                    } else {
                        self.scan_expr(&argument.expr, nested);
                    }
                }
                if let Some(body) = trailing_closure {
                    self.scan_block(body, true);
                }
            }
            ExprKind::ArrowFunction(arrow) => self.scan_arrow(arrow),
            ExprKind::GeneratorFunction(generator) => self.scan_generator(generator),
            ExprKind::Match(matched) => {
                self.scan_expr(&matched.scrutinee, nested);
                for arm in &matched.arms {
                    if let Some(guard) = &arm.guard {
                        self.scan_expr(guard, nested);
                    }
                    match &arm.body {
                        MatchArmBody::Block(block) => self.scan_block(block, nested),
                        MatchArmBody::Expr(body) => self.scan_expr(body, nested),
                    }
                }
            }
            ExprKind::Quote(quote) => {
                for part in &quote.parts {
                    if let tsp_syntax::ast::QuotePart::Interpolation(interpolation) = part {
                        self.scan_expr(&interpolation.expr, nested);
                    }
                }
            }
            ExprKind::Try(try_expr) => {
                self.scan_block(&try_expr.body, nested);
                for catch in &try_expr.catches {
                    if let Some(guard) = &catch.guard {
                        self.scan_expr(guard, nested);
                    }
                    self.scan_block(&catch.body, nested);
                }
                if let Some(finally) = &try_expr.finally {
                    self.scan_block(finally, nested);
                }
            }
        }
    }

    fn scan_arrow(&mut self, arrow: &ArrowFnExpr) {
        if let ArrowFnParams::List { params, .. } = &arrow.params {
            for param in params {
                if let Some(default) = &param.default {
                    self.scan_expr(default, true);
                }
            }
        }
        match &arrow.body {
            ArrowBody::Block(block) => self.scan_block(block, true),
            ArrowBody::Expr(expr) => self.scan_expr(expr, true),
        }
    }

    fn scan_generator(&mut self, generator: &GeneratorFnExpr) {
        for param in &generator.params {
            if let Some(default) = &param.default {
                self.scan_expr(default, true);
            }
        }
        self.scan_block(&generator.body, true);
    }

    fn scan_declaration_capture(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => {
                for param in &function.params {
                    if let Some(default) = &param.default {
                        self.scan_expr(default, true);
                    }
                }
                if let Some(body) = &function.body {
                    self.scan_block(body, true);
                }
            }
            Declaration::Class(class) => {
                for member in &class.members {
                    match member {
                        ClassMember::Field {
                            default: Some(expr),
                            ..
                        } => self.scan_expr(expr, true),
                        ClassMember::Method {
                            params,
                            body: Some(body),
                            ..
                        }
                        | ClassMember::Constructor {
                            params,
                            body: Some(body),
                            ..
                        } => {
                            for param in params {
                                if let Some(default) = &param.default {
                                    self.scan_expr(default, true);
                                }
                            }
                            self.scan_block(body, true);
                        }
                        ClassMember::Setter {
                            param,
                            body: Some(body),
                            ..
                        } => {
                            if let Some(default) = &param.default {
                                self.scan_expr(default, true);
                            }
                            self.scan_block(body, true);
                        }
                        ClassMember::Getter {
                            body: Some(body), ..
                        } => self.scan_block(body, true),
                        _ => {}
                    }
                }
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method {
                            params,
                            body: Some(body),
                            ..
                        } => {
                            for param in params {
                                if let Some(default) = &param.default {
                                    self.scan_expr(default, true);
                                }
                            }
                            self.scan_block(body, true);
                        }
                        InterfaceMember::Setter {
                            param,
                            body: Some(body),
                            ..
                        } => {
                            if let Some(default) = &param.default {
                                self.scan_expr(default, true);
                            }
                            self.scan_block(body, true);
                        }
                        InterfaceMember::Getter {
                            body: Some(body), ..
                        } => self.scan_block(body, true),
                        _ => {}
                    }
                }
            }
            Declaration::Macro(macro_decl) => {
                for param in &macro_decl.params {
                    if let Some(default) = &param.default {
                        self.scan_expr(default, true);
                    }
                }
                if let Some(body) = &macro_decl.body {
                    self.scan_block(body, true);
                }
            }
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.scan_statement(statement, true);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.scan_statement(statement, true);
                }
            }
            Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_)
            | Declaration::Effect(_) => {}
        }
    }

    fn reference_slot(&self, node: tsp_syntax::ast::NodeId) -> Option<usize> {
        let symbol = self
            .analysis
            .value_refs
            .get(&(self.module, node))
            .copied()?;
        self.by_symbol.get(&symbol).copied()
    }

    fn reference(
        &mut self,
        node: tsp_syntax::ast::NodeId,
        ident: &tsp_syntax::ast::Ident,
        nested: bool,
    ) {
        if let Some(slot) = self.reference_slot(node) {
            if nested {
                self.escape(slot, ident.span);
            } else if self.usage[slot].escape.is_none() {
                // A bare reference is an escape. Allowed direct calls and
                // forwarding sites are consumed by their parent Call node.
                self.usage[slot].escape = Some(ident.span);
            }
        }
    }

    fn escape(&mut self, slot: usize, span: Span) {
        if self.usage[slot].escape.is_none() {
            self.usage[slot].escape = Some(span);
        }
    }

    fn is_inject_argument(&self, call: &Expr, argument: &Expr, _slot: usize) -> bool {
        let key = (self.module, call.id);
        let Some(slots) = self.checked.call_argument_slots.get(&key) else {
            return false;
        };
        let Some(call_slot) = slots
            .iter()
            .find(|slot| matches!(slot.argument, CallArgument::Expr(node) if node == argument.id))
        else {
            return false;
        };
        let ExprKind::Call { callee, .. } = &call.kind else {
            return false;
        };
        let inject_params =
            selected_inject_params(self.world, self.checked, self.module, call, callee);
        inject_params.contains(&call_slot.param_index)
    }
}

fn direct_ident(expr: &Expr) -> Option<(&tsp_syntax::ast::Ident, tsp_syntax::ast::NodeId)> {
    let mut expr = expr;
    loop {
        match &expr.kind {
            ExprKind::Paren(inner) | ExprKind::As { expr: inner, .. } => expr = inner,
            ExprKind::Ident(ident) => return Some((ident, expr.id)),
            _ => return None,
        }
    }
}

/// Infer `@Inject(fn)` metadata in `.tsp` implementation bodies. Calls are
/// rechecked after each fixed-point round so forwarding through another
/// inferred higher-order function becomes visible.
pub(crate) fn infer(analysis: &NameAnalysis, world: &mut TypeWorld) -> Option<TypeCheckResult> {
    let declarations = collect_declarations(analysis);
    if !declarations
        .iter()
        .any(|d| !d.params.is_empty() && !has_inject_annotation(analysis, d.annotations))
    {
        return None;
    }

    let base_world_diagnostics = world.diagnostics.len();
    let mut checked = TypeChecker::new(analysis, world).check_modules();
    let mut any_changed = false;
    for _ in 0..32 {
        let mut inferred = Vec::<(Target, Vec<usize>)>::new();
        for declaration in &declarations {
            let Some(infos) = parameter_infos(analysis, world, &checked, declaration) else {
                continue;
            };
            if has_inject_annotation(analysis, declaration.annotations) {
                continue;
            }
            let mut scanner =
                UsageScanner::new(analysis, world, &checked, declaration.module, &infos);
            scan_parameters(&mut scanner, declaration);
            let indices: Vec<usize> = infos
                .iter()
                .enumerate()
                .filter_map(|(slot, param)| {
                    let usage = &scanner.usage[slot];
                    (param.callable && usage.allowed && usage.escape.is_none())
                        .then_some(param.index)
                })
                .collect();
            if !indices.is_empty() {
                inferred.push((declaration.target.clone(), indices));
            }
        }

        let mut changed = false;
        for (target, indices) in inferred {
            changed |= add_inject_params(world, &mut checked, target, &indices);
        }
        if !changed {
            break;
        }
        any_changed = true;
    }
    let needs_recheck = any_changed
        && checked.diagnostics.iter().any(|diagnostic| {
            matches!(
                diagnostic.code.as_deref(),
                Some("E3014" | "E3018" | "E3019" | "E3024" | "E3055")
            )
        });
    if needs_recheck {
        world.diagnostics.truncate(base_world_diagnostics);
        return Some(TypeChecker::new(analysis, world).check_modules());
    }
    Some(checked)
}

/// Validate explicit `@Inject(fn)` parameters after the final type-check.
pub(crate) fn check_non_escaping(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
) -> DiagnosticBag {
    let mut diagnostics = DiagnosticBag::new();
    for declaration in collect_declarations(analysis) {
        let Some(infos) = parameter_infos(analysis, world, checked, &declaration) else {
            continue;
        };
        if !infos.iter().any(|param| param.explicit) {
            continue;
        }
        let mut scanner = UsageScanner::new(analysis, world, checked, declaration.module, &infos);
        scan_parameters(&mut scanner, &declaration);
        for (slot, param) in infos.iter().enumerate() {
            if !param.explicit {
                continue;
            }
            let Some(span) = scanner.usage[slot].escape else {
                continue;
            };
            diagnostics.push(
                Diagnostic::error(format!(
                    "`@Inject({name})` parameter `{name}` escapes this call",
                    name = param.name
                ))
                .with_code("E4075")
                .with_primary(span, "callback escapes here")
                .with_secondary(
                    parameter_span(&declaration, param.index),
                    "declared non-escaping by this `@Inject` annotation",
                ),
            );
        }
    }
    diagnostics
}

fn scan_parameters(scanner: &mut UsageScanner<'_>, declaration: &DeclarationInfo<'_>) {
    for param in declaration.params {
        if let Some(default) = &param.default {
            scanner.scan_expr(default, false);
        }
    }
    scanner.scan_block(declaration.body, false);
}

fn parameter_span(declaration: &DeclarationInfo<'_>, index: usize) -> Span {
    declaration
        .params
        .get(index)
        .map_or(declaration.body.span, |param| param.span)
}

fn parameter_infos(
    analysis: &NameAnalysis,
    world: &TypeWorld,
    checked: &TypeCheckResult,
    declaration: &DeclarationInfo<'_>,
) -> Option<Vec<ParamInfo>> {
    let explicit = explicit_inject_params(analysis, declaration.annotations, declaration.params);
    let mut infos = Vec::new();
    for (index, param) in declaration.params.iter().enumerate() {
        let tsp_syntax::ast::BindingPattern::Ident { name, .. } = &param.pattern else {
            continue;
        };
        let Some(symbol) = analysis.span_refs.get(&name.span).copied() else {
            continue;
        };
        let ty = checked
            .binding_types
            .get(&symbol)
            .copied()
            .or_else(|| world.value_types.get(&symbol).copied())
            .unwrap_or(TypeId::UNKNOWN);
        let callable = type_is_callable(&world.arena, &world.registry, ty, 0);
        infos.push(ParamInfo {
            index,
            symbol,
            name: name.name.clone(),
            callable,
            explicit: callable && explicit.contains(&index),
        });
    }
    (!infos.is_empty()).then_some(infos)
}

fn type_is_callable(
    arena: &TypeArena,
    registry: &crate::ty::NominalRegistry,
    ty: TypeId,
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match arena.get(ty) {
        Type::Callable(_) => true,
        Type::OverloadSet(items) => items
            .iter()
            .any(|item| type_is_callable(arena, registry, *item, depth + 1)),
        Type::Nominal { symbol, .. } => registry.interface(*symbol).is_some_and(|info| {
            !info.call_signatures.is_empty() || !info.construct_signatures.is_empty()
        }),
        Type::Union(items) => {
            !items.is_empty()
                && items.iter().all(|item| {
                    matches!(arena.get(*item), Type::Null | Type::Undefined)
                        || type_is_callable(arena, registry, *item, depth + 1)
                })
        }
        Type::Intersection(items) => items
            .iter()
            .any(|item| type_is_callable(arena, registry, *item, depth + 1)),
        _ => false,
    }
}

fn explicit_inject_params(
    analysis: &NameAnalysis,
    annotations: &[Annotation],
    params: &[Parameter],
) -> HashSet<usize> {
    let mut out = HashSet::new();
    for annotation in annotations {
        if !is_inject_annotation(analysis, annotation) {
            continue;
        }
        for argument in annotation.arguments.iter().flatten() {
            let Some((name, _)) = crate::ty::lower::annotation_param_name(argument) else {
                continue;
            };
            if let Some(index) = params.iter().position(|param| {
                matches!(&param.pattern, tsp_syntax::ast::BindingPattern::Ident { name: ident, .. } if ident.name == name)
            }) {
                out.insert(index);
            }
        }
    }
    out
}

fn has_inject_annotation(analysis: &NameAnalysis, annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| is_inject_annotation(analysis, annotation))
}

fn is_inject_annotation(analysis: &NameAnalysis, annotation: &Annotation) -> bool {
    let Some(symbol) = analysis.span_refs.get(&annotation.name.span).copied() else {
        return false;
    };
    let symbol = analysis.symbols.symbol(symbol);
    symbol.kind == crate::SymbolKind::Macro
        && symbol.module == analysis.modules.std
        && symbol.name == "Inject"
}

fn selected_inject_params(
    world: &TypeWorld,
    checked: &TypeCheckResult,
    module: ModuleId,
    call: &Expr,
    callee: &Expr,
) -> Vec<usize> {
    let resolved = checked.resolved_calls.get(&(module, call.id));
    let callee_ty = checked
        .expr_types
        .get(&(module, callee.id))
        .copied()
        .unwrap_or(TypeId::UNKNOWN);
    let mut params = match resolved {
        Some(ResolvedCall::Function {
            symbol,
            overload_index,
        }) => checked
            .binding_types
            .get(symbol)
            .copied()
            .or_else(|| world.value_types.get(symbol).copied())
            .map(|ty| {
                crate::effects::callable_inject_params_in(&world.arena, ty, Some(*overload_index))
            })
            .unwrap_or_default(),
        Some(ResolvedCall::Method {
            owner,
            name,
            overload_index,
        }) => world
            .registry
            .member(*owner, name)
            .and_then(|member| member.overloads.get(*overload_index))
            .map(|signature| {
                crate::effects::callable_inject_params_in(&world.arena, signature.ty, None)
            })
            .unwrap_or_default(),
        Some(ResolvedCall::Constructor {
            class_symbol,
            overload_index,
        }) => world
            .registry
            .class(*class_symbol)
            .and_then(|class| class.constructors.get(*overload_index))
            .map(|constructor| constructor.inject_params.clone())
            .unwrap_or_default(),
        Some(ResolvedCall::ConstructValue { targets }) => {
            let mut out = Vec::new();
            for (class, index) in targets {
                if let Some(constructor) = world
                    .registry
                    .class(*class)
                    .and_then(|class| class.constructors.get(*index))
                {
                    out.extend(constructor.inject_params.iter().copied());
                }
            }
            out
        }
        Some(ResolvedCall::OverloadValue { index }) => {
            crate::effects::callable_inject_params_in(&world.arena, callee_ty, Some(*index))
        }
        _ => crate::effects::callable_inject_params_in(&world.arena, callee_ty, None),
    };
    params.sort_unstable();
    params.dedup();
    params
}

fn collect_declarations(analysis: &NameAnalysis) -> Vec<DeclarationInfo<'_>> {
    let mut out = Vec::new();
    for module in analysis.modules.iter() {
        if module.is_declaration_file {
            continue;
        }
        for item in &module.ast.items {
            match item {
                ModuleItem::Statement(statement) => {
                    collect_statement(analysis, module.id, statement, &mut out)
                }
                ModuleItem::Import(_) | ModuleItem::Export(_) | ModuleItem::ExportDefault(_) => {}
            }
        }
    }
    out
}

fn collect_statement<'a>(
    analysis: &'a NameAnalysis,
    module: ModuleId,
    statement: &'a Statement,
    out: &mut Vec<DeclarationInfo<'a>>,
) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    collect_declaration(analysis, module, statement.id, declaration, out);
}

fn collect_declaration<'a>(
    analysis: &'a NameAnalysis,
    module: ModuleId,
    node: tsp_syntax::ast::NodeId,
    declaration: &'a Declaration,
    out: &mut Vec<DeclarationInfo<'a>>,
) {
    match declaration {
        Declaration::Function(function) => {
            if let Some(body) = &function.body {
                let symbol = function
                    .name
                    .as_ref()
                    .and_then(|name| analysis.span_refs.get(&name.span).copied());
                if let Some(symbol) = symbol {
                    let overload_index = analysis
                        .symbols
                        .symbol(symbol)
                        .overloads
                        .iter()
                        .position(|candidate| *candidate == node)
                        .unwrap_or(0);
                    out.push(DeclarationInfo {
                        module,
                        annotations: &function.annotations,
                        params: &function.params,
                        body,
                        target: Target::Function {
                            symbol,
                            overload_index,
                        },
                    });
                }
            }
        }
        Declaration::Class(class) => {
            let Some(owner) = class
                .name
                .as_ref()
                .and_then(|name| analysis.span_refs.get(&name.span).copied())
            else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            let mut constructors = 0usize;
            for member in &class.members {
                match member {
                    ClassMember::Method {
                        name,
                        params,
                        body,
                        annotations,
                        ..
                    } => {
                        let index = methods.entry(name.name.clone()).or_default();
                        if let Some(body) = body {
                            out.push(DeclarationInfo {
                                module,
                                annotations,
                                params,
                                body,
                                target: Target::Method {
                                    owner,
                                    name: name.name.clone(),
                                    overload_index: *index,
                                },
                            });
                        }
                        *index += 1;
                    }
                    ClassMember::Constructor {
                        params,
                        body,
                        annotations,
                        ..
                    } => {
                        if let Some(body) = body {
                            out.push(DeclarationInfo {
                                module,
                                annotations,
                                params,
                                body,
                                target: Target::Constructor {
                                    owner,
                                    overload_index: constructors,
                                },
                            });
                        }
                        constructors += 1;
                    }
                    _ => {}
                }
            }
        }
        Declaration::Interface(interface) => {
            let owner = analysis.span_refs.get(&interface.name.span).copied();
            let Some(owner) = owner else {
                return;
            };
            let mut methods = HashMap::<String, usize>::new();
            for member in &interface.members {
                if let InterfaceMember::Method {
                    name,
                    params,
                    body,
                    annotations,
                    ..
                } = member
                {
                    let index = methods.entry(name.name.clone()).or_default();
                    if let Some(body) = body {
                        out.push(DeclarationInfo {
                            module,
                            annotations,
                            params,
                            body,
                            target: Target::Method {
                                owner,
                                name: name.name.clone(),
                                overload_index: *index,
                            },
                        });
                    }
                    *index += 1;
                }
            }
        }
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    collect_statement(analysis, module, statement, out);
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement(analysis, module, statement, out);
            }
        }
        Declaration::Effect(_)
        | Declaration::Enum(_)
        | Declaration::TypeBlock(_)
        | Declaration::Annotation(_)
        | Declaration::Macro(_) => {}
    }
}

fn add_inject_params(
    world: &mut TypeWorld,
    checked: &mut TypeCheckResult,
    target: Target,
    indices: &[usize],
) -> bool {
    match target {
        Target::Function {
            symbol,
            overload_index,
        } => {
            let Some(old) = world.value_types.get(&symbol).copied() else {
                return false;
            };
            let Some(new) = add_indices_to_overload(&mut world.arena, old, overload_index, indices)
            else {
                return false;
            };
            if new == old {
                return false;
            }
            world.value_types.insert(symbol, new);
            if checked.binding_types.contains_key(&symbol) {
                checked.binding_types.insert(symbol, new);
            }
            true
        }
        Target::Method {
            owner,
            name,
            overload_index,
        } => {
            let Some(old) = world
                .registry
                .member(owner, &name)
                .and_then(|member| member.overloads.get(overload_index))
                .map(|signature| signature.ty)
            else {
                return false;
            };
            let Some(new) = add_indices_to_callable(&mut world.arena, old, indices) else {
                return false;
            };
            world.registry.replace_method_overload(
                &mut world.arena,
                owner,
                &name,
                overload_index,
                new,
            )
        }
        Target::Constructor {
            owner,
            overload_index,
        } => world
            .registry
            .add_constructor_inject_params(owner, overload_index, indices),
    }
}

fn add_indices_to_overload(
    arena: &mut TypeArena,
    ty: TypeId,
    overload_index: usize,
    indices: &[usize],
) -> Option<TypeId> {
    match arena.get(ty).clone() {
        Type::Callable(callable) if overload_index == 0 => {
            Some(add_indices_to_callable_type(arena, callable, indices))
        }
        Type::OverloadSet(mut signatures) => {
            let signature = signatures.get(overload_index).copied()?;
            let replacement = add_indices_to_callable(arena, signature, indices)?;
            if replacement == signature {
                return Some(ty);
            }
            signatures[overload_index] = replacement;
            Some(arena.intern(Type::OverloadSet(signatures)))
        }
        _ => None,
    }
}

fn add_indices_to_callable(arena: &mut TypeArena, ty: TypeId, indices: &[usize]) -> Option<TypeId> {
    let Type::Callable(callable) = arena.get(ty).clone() else {
        return None;
    };
    Some(add_indices_to_callable_type(arena, callable, indices))
}

fn add_indices_to_callable_type(
    arena: &mut TypeArena,
    mut callable: CallableType,
    indices: &[usize],
) -> TypeId {
    callable.inject_params.extend(indices.iter().copied());
    callable.inject_params.sort_unstable();
    callable.inject_params.dedup();
    arena.intern(Type::Callable(callable))
}
