//! AST traversal for capability scope and call-graph collection.

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    Annotation, Argument, ArrowBody, ArrowFnExpr, BlockStmt, ClassDeclaration, ClassMember,
    Declaration, Expr, ExprKind, ForTarget, FunctionDeclaration, GeneratorFnExpr,
    InterfaceDeclaration, InterfaceMember, ModuleItem, NamespaceItem, Statement, StmtKind,
    VariableKind, VariableStmt,
};

use super::{callable_injects_in, Analyzer, EffectNode, LexicalEnv, Offer};
use crate::check::{CapabilityAnnotation, ResolvedCall};
use crate::symbol::SymbolId;
use crate::ty::{CapabilityKey, TypeId};

pub(super) fn analyze(
    analysis: &crate::NameAnalysis,
    world: &crate::ty::TypeWorld,
    checked: &crate::check::TypeCheckResult,
) -> super::EffectsResult {
    let mut analyzer = Analyzer::new(analysis, world, checked);
    for module in analysis.modules.iter() {
        let env = LexicalEnv::default();
        let mut locals = HashSet::new();
        analyzer.walk_module_items(&module.ast.items, module.id, &env, &mut locals);
        let _ = module;
    }
    analyzer.finish()
}

impl Analyzer<'_> {
    fn walk_module_items(
        &mut self,
        items: &[ModuleItem],
        module: crate::ModuleId,
        env: &LexicalEnv,
        top_locals: &mut HashSet<SymbolId>,
    ) {
        let mut env = env.clone();
        let owner = EffectNode::Module(module);
        for item in items {
            match item {
                ModuleItem::Statement(statement) => {
                    self.walk_statement(
                        statement,
                        module,
                        &mut env,
                        top_locals,
                        Some(&owner),
                        false,
                        0,
                    );
                }
                ModuleItem::ExportDefault(default) => {
                    self.walk_expr(&default.expr, module, &env, Some(&owner), false, 0);
                }
                ModuleItem::Import(_) | ModuleItem::Export(_) => {}
            }
        }
    }

    fn walk_block(
        &mut self,
        block: &BlockStmt,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let mut env = env.clone();
        let mut locals = HashSet::new();
        for statement in &block.statements {
            self.walk_statement(
                statement,
                module,
                &mut env,
                &mut locals,
                owner,
                closure,
                depth,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_statement(
        &mut self,
        statement: &Statement,
        module: crate::ModuleId,
        env: &mut LexicalEnv,
        locals: &mut HashSet<SymbolId>,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match &statement.kind {
            StmtKind::Block(block) => {
                self.walk_block(block, module, env, owner, closure, depth + 1);
            }
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    self.walk_expr(default, module, env, owner, closure, depth);
                }
                let symbol = binding_symbol(self.analysis, &variable.pattern);
                if let Some(symbol) = symbol {
                    locals.insert(symbol);
                    self.decl_depths.insert(symbol, depth);
                    self.record_scoped_declaration(statement, variable, symbol, depth);
                }
                self.install_provides(statement, variable, symbol, env, locals, depth);
                if let Some(owner) = owner {
                    if let Some(symbol) = symbol {
                        if let Some(key) = self.injected_binding_key(statement, symbol) {
                            self.add_requirement(
                                owner,
                                key,
                                env,
                                module,
                                statement.id,
                                statement.span,
                                closure,
                                true,
                            );
                        }
                    }
                }
            }
            StmtKind::If(item) => {
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
                self.walk_nested_statement(
                    &item.then_branch,
                    module,
                    env,
                    owner,
                    closure,
                    depth + 1,
                );
                if let Some(branch) = &item.else_branch {
                    self.walk_nested_statement(branch, module, env, owner, closure, depth + 1);
                }
            }
            StmtKind::While(item) => {
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::DoWhile(item) => {
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
                self.walk_expr(&item.condition, module, env, owner, closure, depth);
            }
            StmtKind::For(item) => {
                if let Some(target) = &item.init {
                    self.walk_for_target(target, module, env, owner, closure, depth);
                }
                if let Some(condition) = &item.condition {
                    self.walk_expr(condition, module, env, owner, closure, depth);
                }
                if let Some(update) = &item.update {
                    self.walk_expr(update, module, env, owner, closure, depth);
                }
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::ForIn(item) => {
                self.walk_for_target(&item.target, module, env, owner, closure, depth);
                self.walk_expr(&item.iterable, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::ForOf(item) => {
                self.walk_for_target(&item.target, module, env, owner, closure, depth);
                self.walk_expr(&item.iterable, module, env, owner, closure, depth);
                self.walk_nested_statement(&item.body, module, env, owner, closure, depth + 1);
            }
            StmtKind::Return(item) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                    self.walk_expr(expr, module, env, owner, closure, depth);
                    self.check_scoped_return(expr, env, module, depth, item.span);
                }
            }
            StmtKind::Throw(item) => {
                self.walk_expr(&item.value, module, env, owner, closure, depth);
            }
            StmtKind::Try(item) => {
                self.walk_block(&item.body, module, env, owner, closure, depth + 1);
                for catch in &item.catches {
                    if let Some(guard) = &catch.guard {
                        self.walk_expr(guard, module, env, owner, closure, depth);
                    }
                    self.walk_block(&catch.body, module, env, owner, closure, depth + 1);
                }
                if let Some(finally) = &item.finally {
                    self.walk_block(finally, module, env, owner, closure, depth + 1);
                }
            }
            StmtKind::Expr { expr, .. } => {
                self.walk_expr(expr, module, env, owner, closure, depth);
            }
            StmtKind::Decl(declaration) => {
                self.walk_declaration(declaration, module, env, owner, closure, depth);
            }
            StmtKind::TypeAlias(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        }
    }

    fn walk_nested_statement(
        &mut self,
        statement: &Statement,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let mut nested = env.clone();
        let mut locals = HashSet::new();
        self.walk_statement(
            statement,
            module,
            &mut nested,
            &mut locals,
            owner,
            closure,
            depth,
        );
    }

    fn walk_for_target(
        &mut self,
        target: &ForTarget,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match target {
            ForTarget::Variable(_) => {}
            ForTarget::Expr(expr) => {
                self.walk_expr(expr, module, env, owner, closure, depth);
            }
        }
    }

    fn walk_declaration(
        &mut self,
        declaration: &Declaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        _owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match declaration {
            Declaration::Function(function) => {
                self.analyze_function(function, module, env, depth);
            }
            Declaration::Class(class) => self.analyze_class(class, module, env, depth),
            Declaration::Interface(interface) => self.analyze_interface(interface, module),
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    match item {
                        NamespaceItem::Statement(statement) => {
                            let mut env = env.clone();
                            let mut locals = HashSet::new();
                            self.walk_statement(
                                statement,
                                module,
                                &mut env,
                                &mut locals,
                                None,
                                closure,
                                depth,
                            );
                        }
                        NamespaceItem::Import(_) | NamespaceItem::Export(_) => {}
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                let mut env = env.clone();
                let mut locals = HashSet::new();
                for statement in &global.statements {
                    self.walk_statement(
                        statement,
                        module,
                        &mut env,
                        &mut locals,
                        None,
                        closure,
                        depth,
                    );
                }
            }
            _ => {}
        }
    }

    fn analyze_function(
        &mut self,
        function: &FunctionDeclaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let Some(name) = &function.name else {
            return;
        };
        let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() else {
            return;
        };
        let explicit = self.declared_injects(symbol);
        let contract_only = self.is_declaration_file(module) || function.body.is_none();
        let node = EffectNode::Symbol(symbol);
        self.register_callable(node.clone(), Some(symbol), explicit, contract_only);
        if let Some(body) = &function.body {
            self.walk_block(body, module, env, Some(&node), false, depth + 1);
        }
    }

    fn analyze_class(
        &mut self,
        class: &ClassDeclaration,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.analysis.span_refs.get(&name.span).copied() else {
            return;
        };
        let declaration_file = self.is_declaration_file(module);
        // Whether the class or one of its constructors spells out an explicit
        // `@Inject(...)` contract at the declaration head.
        let explicit_head = class
            .annotations
            .iter()
            .any(|annotation| self.capability_macro_name(annotation) == Some("Inject"))
            || class.members.iter().any(|member| match member {
                ClassMember::Constructor { annotations, .. } => annotations
                    .iter()
                    .any(|annotation| self.capability_macro_name(annotation) == Some("Inject")),
                _ => false,
            });
        let mut declared = std::collections::BTreeSet::new();
        if let Some(info) = self.world.registry.class(symbol) {
            for constructor in &info.constructors {
                declared.extend(constructor.injects.iter().cloned());
            }
        }
        let mut constructor_index = 0usize;
        for member in &class.members {
            match member {
                ClassMember::Field {
                    name, annotations, ..
                } => {
                    let Some(field_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    if let Some(key) = self.injected_field_key(annotations, field_symbol) {
                        declared.insert(key);
                    }
                }
                ClassMember::Method { name, body, .. } => {
                    let Some(method_symbol) = self.analysis.span_refs.get(&name.span).copied()
                    else {
                        continue;
                    };
                    // Class member symbols do not carry recorded binding
                    // types; their eagerly-lowered registry signature is the
                    // authoritative source for declaration-head `@Inject`.
                    let explicit = self
                        .world
                        .registry
                        .class(symbol)
                        .and_then(|info| info.members.get(&name.name))
                        .map(|member| self.member_injects(member.ty))
                        .unwrap_or_else(|| self.declared_injects(method_symbol));
                    let contract_only = declaration_file || body.is_none();
                    let node = EffectNode::Symbol(method_symbol);
                    self.register_callable(
                        node.clone(),
                        Some(method_symbol),
                        explicit,
                        contract_only,
                    );
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::Constructor { span, body, .. } => {
                    let contract_only = declaration_file || body.is_none();
                    let explicit = if contract_only || explicit_head {
                        self.world
                            .registry
                            .class(symbol)
                            .and_then(|info| info.constructors.get(constructor_index))
                            .map_or_else(Vec::new, |ctor| ctor.injects.clone())
                    } else {
                        // A `.tsp` class without a declaration-head contract
                        // auto-aggregates its fields and constructor body.
                        Vec::new()
                    };
                    constructor_index += 1;
                    let node = EffectNode::Span(*span);
                    self.register_callable(node.clone(), None, explicit, contract_only);
                    self.class_constructors
                        .entry(symbol)
                        .or_default()
                        .push(node.clone());
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::Getter { span, body, .. } | ClassMember::Setter { span, body, .. } => {
                    let node = EffectNode::Span(*span);
                    let contract_only = declaration_file || body.is_none();
                    self.register_callable(node.clone(), None, Vec::new(), contract_only);
                    if let Some(body) = body {
                        self.walk_block(body, module, env, Some(&node), false, depth + 1);
                    }
                }
                ClassMember::StaticBlock { body, .. } => {
                    if let Some(owner) = self
                        .infos
                        .keys()
                        .find(|node| matches!(node, EffectNode::Symbol(s) if *s == symbol))
                        .cloned()
                    {
                        self.walk_block(body, module, env, Some(&owner), false, depth + 1);
                    }
                }
            }
        }
        self.class_declared
            .entry(symbol)
            .or_default()
            .extend(declared.iter().cloned());
        self.class_requirements
            .entry(symbol)
            .or_default()
            .extend(declared);
    }

    fn analyze_interface(&mut self, interface: &InterfaceDeclaration, _module: crate::ModuleId) {
        let Some(symbol) = self.analysis.span_refs.get(&interface.name.span).copied() else {
            return;
        };
        for member in &interface.members {
            let (name, span) = match member {
                InterfaceMember::Method { name, span, .. }
                | InterfaceMember::Getter { name, span, .. }
                | InterfaceMember::Setter { name, span, .. } => (Some(name), *span),
                InterfaceMember::Field { name, span, .. } => (Some(name), *span),
                InterfaceMember::CallSignature { span, .. }
                | InterfaceMember::ConstructSignature { span, .. } => (None, *span),
            };
            let member_symbol =
                name.and_then(|name| self.analysis.span_refs.get(&name.span).copied());
            let node = if let Some(symbol) = member_symbol {
                EffectNode::Symbol(symbol)
            } else {
                EffectNode::Span(span)
            };
            let explicit = self
                .world
                .registry
                .interface(symbol)
                .and_then(|info| {
                    name.and_then(|name| info.members.get(&name.name))
                        .map(|member| self.member_injects(member.ty))
                        .or_else(|| {
                            info.call_signatures
                                .first()
                                .map(|callable| callable.injects.clone())
                        })
                })
                .unwrap_or_default();
            self.register_callable(node, member_symbol, explicit, true);
        }
    }

    fn walk_expr(
        &mut self,
        expr: &Expr,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        match &expr.kind {
            ExprKind::ArrowFunction(arrow) => {
                self.analyze_arrow(arrow, expr.id, module, env, depth);
            }
            ExprKind::GeneratorFunction(generator) => {
                self.analyze_generator(generator, expr.id, module, env, depth);
            }
            ExprKind::Call {
                callee,
                args,
                trailing_closure,
                ..
            } => {
                self.analyze_call(
                    expr,
                    callee,
                    args,
                    trailing_closure.as_ref(),
                    module,
                    env,
                    owner,
                    closure,
                    depth,
                );
                self.walk_expr(callee, module, env, owner, closure, depth);
                for argument in args {
                    self.walk_expr(&argument.expr, module, env, owner, closure, depth);
                }
                if let Some(body) = trailing_closure {
                    let node = EffectNode::Span(body.span);
                    self.register_callable(node.clone(), None, Vec::new(), false);
                    self.walk_block(body, module, env, Some(&node), true, depth + 1);
                }
            }
            ExprKind::Paren(inner)
            | ExprKind::Await(inner)
            | ExprKind::Unary { operand: inner, .. }
            | ExprKind::Update { operand: inner, .. }
            | ExprKind::As { expr: inner, .. }
            | ExprKind::InstanceOf { expr: inner, .. } => {
                self.walk_expr(inner, module, env, owner, closure, depth);
            }
            ExprKind::Binary { left, right, .. } => {
                self.walk_expr(left, module, env, owner, closure, depth);
                self.walk_expr(right, module, env, owner, closure, depth);
            }
            ExprKind::Assign { left, right, .. } => {
                self.check_scoped_assignment(left, right, env, module, depth);
                self.walk_expr(left, module, env, owner, closure, depth);
                self.walk_expr(right, module, env, owner, closure, depth);
            }
            ExprKind::Conditional {
                condition,
                then_branch,
                else_branch,
            } => {
                self.walk_expr(condition, module, env, owner, closure, depth);
                self.walk_expr(then_branch, module, env, owner, closure, depth);
                self.walk_expr(else_branch, module, env, owner, closure, depth);
            }
            ExprKind::Member { object, .. } => {
                self.walk_expr(object, module, env, owner, closure, depth);
            }
            ExprKind::Index { object, index, .. } => {
                self.walk_expr(object, module, env, owner, closure, depth);
                self.walk_expr(index, module, env, owner, closure, depth);
            }
            ExprKind::Array(elements) => {
                for element in elements.iter().flatten() {
                    self.walk_expr(&element.expr, module, env, owner, closure, depth);
                }
            }
            ExprKind::Match(matched) => {
                self.walk_expr(&matched.scrutinee, module, env, owner, closure, depth);
                for arm in &matched.arms {
                    match &arm.body {
                        tsp_syntax::ast::MatchArmBody::Expr(expr) => {
                            self.walk_expr(expr, module, env, owner, closure, depth);
                        }
                        tsp_syntax::ast::MatchArmBody::Block(block) => {
                            self.walk_block(block, module, env, owner, closure, depth + 1);
                        }
                    }
                }
            }
            ExprKind::Yield { value, .. } => {
                if let Some(tsp_syntax::ast::YieldValue::Expr(value)) = value {
                    self.walk_expr(value, module, env, owner, closure, depth);
                }
            }
            ExprKind::Template(template) => {
                for part in &template.parts {
                    if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                        self.walk_expr(&part.expr, module, env, owner, closure, depth);
                    }
                }
            }
            ExprKind::Literal(_)
            | ExprKind::Ident(_)
            | ExprKind::This
            | ExprKind::Super
            | ExprKind::Import(_)
            | ExprKind::Quote(_) => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn analyze_call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        depth: usize,
    ) {
        let key = (module, expr.id);
        let callee_ty = self
            .checked
            .expr_types
            .get(&(module, callee.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let resolved = self.checked.resolved_calls.get(&key).cloned();
        let mut overload = None;
        let mut target_symbol = None;
        match resolved {
            Some(ResolvedCall::Function {
                symbol,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = Some(symbol);
            }
            Some(ResolvedCall::Method {
                owner: class,
                name,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = self
                    .analysis
                    .symbols
                    .lookup_member_in_namespace(class, &name);
            }
            Some(ResolvedCall::Constructor {
                class_symbol,
                overload_index,
            }) => {
                overload = Some(overload_index);
                target_symbol = Some(class_symbol);
            }
            Some(ResolvedCall::ConstructValue { targets }) => {
                if let Some(owner) = owner {
                    for (class, index) in targets {
                        if let Some(ctor) = self
                            .world
                            .registry
                            .class(class)
                            .and_then(|info| info.constructors.get(index))
                        {
                            for capability in &ctor.injects {
                                self.add_requirement(
                                    owner,
                                    capability.clone(),
                                    env,
                                    module,
                                    expr.id,
                                    expr.span,
                                    closure,
                                    true,
                                );
                            }
                        }
                        self.add_edge(
                            owner,
                            EffectNode::Symbol(class),
                            env,
                            module,
                            expr.id,
                            expr.span,
                            closure,
                        );
                    }
                }
            }
            Some(ResolvedCall::OverloadValue { index }) => overload = Some(index),
            Some(ResolvedCall::OperatorProtocol { .. })
            | Some(ResolvedCall::CallableValue)
            | None => {}
        }

        if let Some(owner) = owner {
            if let Some(symbol) = target_symbol {
                self.add_edge(
                    owner,
                    EffectNode::Symbol(symbol),
                    env,
                    module,
                    expr.id,
                    expr.span,
                    closure,
                );
            }
            for capability in callable_injects_in(self.arena(), callee_ty, overload) {
                self.add_requirement(
                    owner, capability, env, module, expr.id, expr.span, closure, true,
                );
            }
        }

        // Array higher-order methods do not have user bodies. Their callback
        // capability slots are therefore forwarded directly to the current
        // call site. The callback closure's own `needs` are joined through an
        // edge so lexical captures computed while walking the closure remain
        // respected by fixed-point propagation.
        if let ExprKind::Member { property, .. } = &callee.kind {
            if matches!(
                property.name.as_str(),
                "map"
                    | "filter"
                    | "forEach"
                    | "reduce"
                    | "some"
                    | "every"
                    | "find"
                    | "findIndex"
                    | "flatMap"
            ) {
                for argument in args {
                    self.propagate_callback_requirement(
                        &argument.expr,
                        module,
                        env,
                        owner,
                        closure,
                        expr.id,
                        expr.span,
                    );
                }
                if let Some(body) = trailing_closure {
                    if let Some(owner) = owner {
                        self.add_edge(
                            owner,
                            EffectNode::Span(body.span),
                            env,
                            module,
                            expr.id,
                            expr.span,
                            closure,
                        );
                    }
                }
            }
        }
        let _ = depth;
    }

    #[allow(clippy::too_many_arguments)]
    fn propagate_callback_requirement(
        &mut self,
        callback: &Expr,
        module: crate::ModuleId,
        env: &LexicalEnv,
        owner: Option<&EffectNode>,
        closure: bool,
        call_node: tsp_syntax::ast::NodeId,
        call_span: tsp_diagnostics::Span,
    ) {
        let Some(owner) = owner else {
            return;
        };
        if matches!(
            callback.kind,
            ExprKind::ArrowFunction(_) | ExprKind::GeneratorFunction(_)
        ) {
            self.add_edge(
                owner,
                EffectNode::Span(callback.span),
                env,
                module,
                call_node,
                call_span,
                closure,
            );
        }
        let ty = self
            .checked
            .expr_types
            .get(&(module, callback.id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        for capability in callable_injects_in(self.arena(), ty, None) {
            self.add_requirement(
                owner, capability, env, module, call_node, call_span, closure, true,
            );
        }
    }

    fn analyze_arrow(
        &mut self,
        arrow: &ArrowFnExpr,
        node_id: tsp_syntax::ast::NodeId,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let ty = self
            .checked
            .expr_types
            .get(&(module, node_id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let explicit = callable_injects_in(self.arena(), ty, None);
        let node = EffectNode::Span(arrow.span);
        self.register_callable(node.clone(), None, explicit, false);
        match &arrow.body {
            ArrowBody::Block(block) => {
                self.walk_block(block, module, env, Some(&node), true, depth + 1);
            }
            ArrowBody::Expr(expr) => {
                self.walk_expr(expr, module, env, Some(&node), true, depth);
            }
        }
    }

    fn analyze_generator(
        &mut self,
        generator: &GeneratorFnExpr,
        node_id: tsp_syntax::ast::NodeId,
        module: crate::ModuleId,
        env: &LexicalEnv,
        depth: usize,
    ) {
        let ty = self
            .checked
            .expr_types
            .get(&(module, node_id))
            .copied()
            .unwrap_or(TypeId::UNKNOWN);
        let explicit = callable_injects_in(self.arena(), ty, None);
        let node = EffectNode::Span(generator.span);
        self.register_callable(node.clone(), None, explicit, false);
        self.walk_block(&generator.body, module, env, Some(&node), true, depth + 1);
    }

    fn capability_macro_name(&self, annotation: &Annotation) -> Option<&'static str> {
        let symbol = self
            .analysis
            .span_refs
            .get(&annotation.name.span)
            .copied()?;
        let symbol = self.analysis.symbols.symbol(symbol);
        if symbol.kind != crate::SymbolKind::Macro || symbol.module != self.analysis.modules.std {
            return None;
        }
        match symbol.name.as_str() {
            "Inject" => Some("Inject"),
            "Provide" => Some("Provide"),
            _ => None,
        }
    }

    fn annotation_tag(&self, annotation: &Annotation) -> Option<Option<String>> {
        match self.checked.capability_annotations.get(&annotation.span) {
            Some(CapabilityAnnotation::InjectBinding { tag }) => Some(tag.clone()),
            _ => {
                if self.capability_macro_name(annotation) == Some("Inject") {
                    Some(None)
                } else {
                    None
                }
            }
        }
    }

    fn record_scoped_declaration(
        &mut self,
        statement: &Statement,
        variable: &VariableStmt,
        symbol: SymbolId,
        depth: usize,
    ) {
        if variable.kind != VariableKind::Using {
            return;
        }
        if statement
            .annotations
            .iter()
            .any(|annotation| self.capability_macro_name(annotation) == Some("Provide"))
        {
            self.scoped.record(symbol, variable.span, depth);
        }
    }

    fn install_provides(
        &mut self,
        statement: &Statement,
        variable: &VariableStmt,
        symbol: Option<SymbolId>,
        env: &mut LexicalEnv,
        locals: &HashSet<SymbolId>,
        depth: usize,
    ) {
        let Some(symbol) = symbol else {
            return;
        };
        for annotation in &statement.annotations {
            if self.capability_macro_name(annotation) != Some("Provide") {
                continue;
            }
            if variable.kind == VariableKind::Using {
                self.scoped.record(symbol, statement.span, depth);
            }
            let Some(CapabilityAnnotation::Provide { keys }) =
                self.checked.capability_annotations.get(&annotation.span)
            else {
                continue;
            };
            for key in keys {
                if let Some(previous) = env.offers.get(key) {
                    if locals.contains(&previous.symbol) && previous.symbol != symbol {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "duplicate `@Provide` for capability {} in the same lexical block",
                                self.display_key(key.clone())
                            ))
                            .with_code("E4074")
                            .with_primary(annotation.span, "capability is already provided here")
                            .with_secondary(
                                self.analysis.symbols.symbol(previous.symbol).decl_span,
                                "previous provider",
                            ),
                        );
                    }
                }
                env.offers.insert(key.clone(), Offer { symbol });
            }
        }
    }

    fn injected_binding_key(
        &mut self,
        statement: &Statement,
        symbol: SymbolId,
    ) -> Option<CapabilityKey> {
        let annotation = statement
            .annotations
            .iter()
            .find(|annotation| self.capability_macro_name(annotation) == Some("Inject"))?;
        let tag = self.annotation_tag(annotation).flatten();
        let ty = self.binding_type(symbol)?;
        Some(CapabilityKey { ty, tag })
    }

    fn injected_field_key(
        &mut self,
        annotations: &[Annotation],
        symbol: SymbolId,
    ) -> Option<CapabilityKey> {
        let annotation = annotations
            .iter()
            .find(|annotation| self.capability_macro_name(annotation) == Some("Inject"))?;
        let tag = self.annotation_tag(annotation).flatten();
        let ty = self.binding_type(symbol)?;
        Some(CapabilityKey { ty, tag })
    }

    fn binding_type(&self, symbol: SymbolId) -> Option<TypeId> {
        self.checked
            .binding_types
            .get(&symbol)
            .copied()
            .or_else(|| self.world.value_types.get(&symbol).copied())
            .filter(|ty| !matches!(*ty, TypeId::UNKNOWN | TypeId::ERROR))
    }

    /// Capability keys declared on the callee of one call expression.
    fn call_inject_keys(
        &self,
        module: crate::ModuleId,
        node: tsp_syntax::ast::NodeId,
    ) -> Vec<CapabilityKey> {
        let (symbol, overload) = match self.checked.resolved_calls.get(&(module, node)) {
            Some(ResolvedCall::Function {
                symbol,
                overload_index,
            }) => (Some(*symbol), Some(*overload_index)),
            Some(ResolvedCall::Method {
                owner,
                name,
                overload_index,
            }) => (
                self.analysis
                    .symbols
                    .lookup_member_in_namespace(*owner, name),
                Some(*overload_index),
            ),
            _ => (None, None),
        };
        let Some(symbol) = symbol else {
            return Vec::new();
        };
        let Some(ty) = self.binding_type(symbol) else {
            return Vec::new();
        };
        callable_injects_in(self.arena(), ty, overload)
    }

    fn declared_injects(&self, symbol: SymbolId) -> Vec<CapabilityKey> {
        let Some(ty) = self.binding_type(symbol).or_else(|| {
            self.world
                .value_types
                .get(&symbol)
                .copied()
                .filter(|ty| !matches!(*ty, TypeId::UNKNOWN | TypeId::ERROR))
        }) else {
            return Vec::new();
        };
        callable_injects_in(self.arena(), ty, None)
    }

    fn member_injects(&self, ty: TypeId) -> Vec<CapabilityKey> {
        callable_injects_in(self.arena(), ty, None)
    }

    fn check_scoped_return(
        &mut self,
        expr: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        depth: usize,
        span: Span,
    ) {
        let _ = depth;
        self.report_scoped_escape(expr, env, module, span);
    }

    fn check_scoped_assignment(
        &mut self,
        left: &Expr,
        right: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        depth: usize,
    ) {
        if !matches!(left.kind, ExprKind::Ident(_)) {
            return;
        }
        // Only assignments that write to a binding declared outside the
        // current lexical block can let a scoped value escape. A local
        // variable of the same block stays inside the block.
        let lhs = self.analysis.value_refs.get(&(module, left.id)).copied();
        let outer = match lhs {
            Some(symbol) => self.decl_depths.get(&symbol).copied().unwrap_or(0) < depth,
            None => true,
        };
        if outer {
            self.report_scoped_escape(right, env, module, left.span);
        }
    }

    /// Reports every way `expr` can let a `@Provide using` / `@Provide await
    /// using` binding outlive its lexical block:
    /// 1. the binding value itself is returned or stored;
    /// 2. a closure that captures the binding leaves the block;
    /// 3. a class instance whose injected field or constructor received the
    ///    scoped binding is returned or stored;
    /// 4. a call that consumed the scoped binding is returned as an unawaited
    ///    `Promise` (the fix is `return await call()`).
    fn report_scoped_escape(
        &mut self,
        expr: &Expr,
        env: &LexicalEnv,
        module: crate::ModuleId,
        span: Span,
    ) {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Reason {
            Direct,
            Closure,
            Instance,
            Promise,
        }

        let mut found: Vec<(SymbolId, Reason)> = Vec::new();

        // 1. The expression is the scoped binding itself.
        if let ExprKind::Ident(_) = &expr.kind {
            if let Some(symbol) = self.analysis.value_refs.get(&(module, expr.id)).copied() {
                if self.scoped.get(symbol).is_some() {
                    found.push((symbol, Reason::Direct));
                }
            }
        }

        // 2. Closures nested in the expression that reference a scoped binding.
        let mut closure_symbols = Vec::new();
        collect_closure_symbols(self.analysis, module, expr, &mut closure_symbols);
        for symbol in closure_symbols {
            if self.scoped.get(symbol).is_some() {
                found.push((symbol, Reason::Closure));
            }
        }

        // 3 & 4. Calls resolved against a scoped provider.
        let mut call_nodes = Vec::new();
        collect_call_nodes(expr, false, &mut call_nodes);
        for &(node, awaited) in &call_nodes {
            let constructed = matches!(
                self.checked.resolved_calls.get(&(module, node)),
                Some(ResolvedCall::Constructor { .. }) | Some(ResolvedCall::ConstructValue { .. })
            );
            if let Some(resolutions) = self.resolutions.get(&(module, node)) {
                for resolution in resolutions {
                    let crate::effects::CapabilitySource::LocalProvide { symbol } =
                        &resolution.source
                    else {
                        continue;
                    };
                    if self.scoped.get(*symbol).is_none() {
                        continue;
                    }
                    if constructed {
                        found.push((*symbol, Reason::Instance));
                    } else if !awaited {
                        found.push((*symbol, Reason::Promise));
                    }
                }
            }
            // The call graph has not been propagated yet while walking, so
            // derive the callee's contract directly from its declaration.
            if !constructed && !awaited {
                for key in self.call_inject_keys(module, node) {
                    if let Some(offer) = env.offers.get(&key) {
                        if self.scoped.get(offer.symbol).is_some() {
                            found.push((offer.symbol, Reason::Promise));
                        }
                    }
                }
            }
        }

        // 3b. Constructed class instances whose constructor requirements are
        // satisfied by a scoped provider in the current environment.
        for &(node, _) in &call_nodes {
            let constructed: Vec<SymbolId> = match self.checked.resolved_calls.get(&(module, node))
            {
                Some(ResolvedCall::Constructor { class_symbol, .. }) => vec![*class_symbol],
                Some(ResolvedCall::ConstructValue { targets }) => {
                    targets.iter().map(|(class, _)| *class).collect()
                }
                _ => Vec::new(),
            };
            for class in constructed {
                let mut seen = HashSet::new();
                let requirements = self.collect_class_requirements(class, &mut seen);
                for key in requirements {
                    if let Some(offer) = env.offers.get(&key) {
                        if self.scoped.get(offer.symbol).is_some() {
                            found.push((offer.symbol, Reason::Instance));
                        }
                    }
                }
            }
        }

        for (symbol, reason) in found {
            let Some(binding) = self.scoped.get(symbol).cloned() else {
                continue;
            };
            let (message, hint) = match reason {
                Reason::Direct | Reason::Closure => (
                    "`@Provide using` binding escapes its lexical block through a returned or captured value",
                    "this `@Provide using` binding is scoped to its lexical block",
                ),
                Reason::Instance => (
                    "class instance holding a `@Provide using` binding escapes its lexical block",
                    "this `@Provide using` binding is scoped to its lexical block",
                ),
                Reason::Promise => (
                    "Promise derived from a `@Provide using` binding escapes its lexical block without `await`",
                    "await the asynchronous call before leaving this scoped block",
                ),
            };
            self.scoped.escape(&binding, span, message, Some(hint));
        }
    }
}

fn binding_symbol(
    analysis: &crate::NameAnalysis,
    pattern: &tsp_syntax::ast::BindingPattern,
) -> Option<SymbolId> {
    match pattern {
        tsp_syntax::ast::BindingPattern::Ident { name, .. } => {
            analysis.span_refs.get(&name.span).copied()
        }
        tsp_syntax::ast::BindingPattern::Array { .. } => None,
    }
}

/// Collects every call expression nested in `expr` together with whether the
/// call is directly awaited (`await call(...)`).
fn collect_call_nodes(expr: &Expr, awaited: bool, out: &mut Vec<(tsp_syntax::ast::NodeId, bool)>) {
    match &expr.kind {
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            out.push((expr.id, awaited));
            collect_call_nodes(callee, false, out);
            for argument in args {
                collect_call_nodes(&argument.expr, false, out);
            }
            if let Some(block) = trailing_closure {
                for statement in &block.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
        }
        ExprKind::Await(inner) => collect_call_nodes(inner, true, out),
        ExprKind::Paren(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. } => collect_call_nodes(inner, awaited, out),
        ExprKind::Member { object: inner, .. } => collect_call_nodes(inner, awaited, out),
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_call_nodes(left, awaited, out);
            collect_call_nodes(right, awaited, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_call_nodes(condition, awaited, out);
            collect_call_nodes(then_branch, awaited, out);
            collect_call_nodes(else_branch, awaited, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_call_nodes(object, awaited, out);
            collect_call_nodes(index, awaited, out);
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_call_nodes(&element.expr, awaited, out);
            }
        }
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_call_nodes(body, awaited, out),
            ArrowBody::Block(block) => {
                for statement in &block.statements {
                    collect_statement_call_nodes(statement, out);
                }
            }
        },
        ExprKind::Template(template) => {
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                    collect_call_nodes(&part.expr, awaited, out);
                }
            }
        }
        ExprKind::Literal(_)
        | ExprKind::Ident(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::GeneratorFunction(_)
        | ExprKind::Match(_)
        | ExprKind::Yield { .. }
        | ExprKind::Import(_)
        | ExprKind::Quote(_) => {}
    }
}

fn collect_statement_call_nodes(
    statement: &Statement,
    out: &mut Vec<(tsp_syntax::ast::NodeId, bool)>,
) {
    match &statement.kind {
        StmtKind::Block(block) => {
            for statement in &block.statements {
                collect_statement_call_nodes(statement, out);
            }
        }
        StmtKind::Variable(variable) => {
            if let Some(default) = &variable.default {
                collect_call_nodes(default, false, out);
            }
        }
        StmtKind::Expr { expr, .. } => collect_call_nodes(expr, false, out),
        StmtKind::Return(item) => {
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                collect_call_nodes(expr, false, out);
            }
        }
        StmtKind::If(item) => {
            collect_call_nodes(&item.condition, false, out);
            collect_statement_call_nodes(&item.then_branch, out);
            if let Some(branch) = &item.else_branch {
                collect_statement_call_nodes(branch, out);
            }
        }
        _ => {}
    }
}

/// Collects every symbol referenced inside a closure nested in `expr`.
fn collect_closure_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    expr: &Expr,
    out: &mut Vec<SymbolId>,
) {
    match &expr.kind {
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_expr_symbols(analysis, module, body, out),
            ArrowBody::Block(block) => collect_block_symbols(analysis, module, block, out),
        },
        ExprKind::GeneratorFunction(generator) => {
            collect_block_symbols(analysis, module, &generator.body, out);
        }
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            collect_closure_symbols(analysis, module, callee, out);
            for argument in args {
                collect_closure_symbols(analysis, module, &argument.expr, out);
            }
            if let Some(block) = trailing_closure {
                collect_block_symbols(analysis, module, block, out);
            }
        }
        ExprKind::Paren(inner)
        | ExprKind::Await(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. }
        | ExprKind::Member { object: inner, .. } => {
            collect_closure_symbols(analysis, module, inner, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_closure_symbols(analysis, module, left, out);
            collect_closure_symbols(analysis, module, right, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_closure_symbols(analysis, module, condition, out);
            collect_closure_symbols(analysis, module, then_branch, out);
            collect_closure_symbols(analysis, module, else_branch, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_closure_symbols(analysis, module, object, out);
            collect_closure_symbols(analysis, module, index, out);
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_closure_symbols(analysis, module, &element.expr, out);
            }
        }
        _ => {}
    }
}

fn collect_expr_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    expr: &Expr,
    out: &mut Vec<SymbolId>,
) {
    match &expr.kind {
        ExprKind::Ident(ident) => {
            if let Some(symbol) = analysis.value_refs.get(&(module, expr.id)) {
                out.push(*symbol);
            } else if let Some(symbol) = analysis.span_refs.get(&ident.span) {
                out.push(*symbol);
            }
        }
        ExprKind::Paren(inner)
        | ExprKind::Await(inner)
        | ExprKind::Unary { operand: inner, .. }
        | ExprKind::Update { operand: inner, .. }
        | ExprKind::As { expr: inner, .. }
        | ExprKind::InstanceOf { expr: inner, .. }
        | ExprKind::Member { object: inner, .. } => {
            collect_expr_symbols(analysis, module, inner, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            collect_expr_symbols(analysis, module, left, out);
            collect_expr_symbols(analysis, module, right, out);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_expr_symbols(analysis, module, condition, out);
            collect_expr_symbols(analysis, module, then_branch, out);
            collect_expr_symbols(analysis, module, else_branch, out);
        }
        ExprKind::Index { object, index, .. } => {
            collect_expr_symbols(analysis, module, object, out);
            collect_expr_symbols(analysis, module, index, out);
        }
        ExprKind::Call {
            callee,
            args,
            trailing_closure,
            ..
        } => {
            collect_expr_symbols(analysis, module, callee, out);
            for argument in args {
                collect_expr_symbols(analysis, module, &argument.expr, out);
            }
            if let Some(block) = trailing_closure {
                collect_block_symbols(analysis, module, block, out);
            }
        }
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                collect_expr_symbols(analysis, module, &element.expr, out);
            }
        }
        ExprKind::ArrowFunction(arrow) => match &arrow.body {
            ArrowBody::Expr(body) => collect_expr_symbols(analysis, module, body, out),
            ArrowBody::Block(block) => collect_block_symbols(analysis, module, block, out),
        },
        ExprKind::GeneratorFunction(generator) => {
            collect_block_symbols(analysis, module, &generator.body, out);
        }
        ExprKind::Match(matched) => {
            collect_expr_symbols(analysis, module, &matched.scrutinee, out);
            for arm in &matched.arms {
                match &arm.body {
                    tsp_syntax::ast::MatchArmBody::Expr(expr) => {
                        collect_expr_symbols(analysis, module, expr, out);
                    }
                    tsp_syntax::ast::MatchArmBody::Block(block) => {
                        collect_block_symbols(analysis, module, block, out);
                    }
                }
            }
        }
        ExprKind::Yield { value, .. } => {
            if let Some(tsp_syntax::ast::YieldValue::Expr(expr)) = value {
                collect_expr_symbols(analysis, module, expr, out);
            }
        }
        ExprKind::Template(template) => {
            if let Some(tag) = &template.tag {
                collect_expr_symbols(analysis, module, tag, out);
            }
            for part in &template.parts {
                if let tsp_syntax::ast::TemplatePart::Interpolation(part) = part {
                    collect_expr_symbols(analysis, module, &part.expr, out);
                }
            }
        }
        ExprKind::Literal(_)
        | ExprKind::This
        | ExprKind::Super
        | ExprKind::Import(_)
        | ExprKind::Quote(_) => {}
    }
}

fn collect_block_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    block: &BlockStmt,
    out: &mut Vec<SymbolId>,
) {
    for statement in &block.statements {
        match &statement.kind {
            StmtKind::Block(block) => collect_block_symbols(analysis, module, block, out),
            StmtKind::Variable(variable) => {
                if let Some(default) = &variable.default {
                    collect_expr_symbols(analysis, module, default, out);
                }
            }
            StmtKind::If(item) => {
                collect_expr_symbols(analysis, module, &item.condition, out);
                collect_statement_symbols(analysis, module, &item.then_branch, out);
                if let Some(branch) = &item.else_branch {
                    collect_statement_symbols(analysis, module, branch, out);
                }
            }
            StmtKind::While(item) => {
                collect_expr_symbols(analysis, module, &item.condition, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::DoWhile(item) => {
                collect_statement_symbols(analysis, module, &item.body, out);
                collect_expr_symbols(analysis, module, &item.condition, out);
            }
            StmtKind::For(item) => {
                if let Some(condition) = &item.condition {
                    collect_expr_symbols(analysis, module, condition, out);
                }
                if let Some(update) = &item.update {
                    collect_expr_symbols(analysis, module, update, out);
                }
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::ForIn(item) => {
                collect_expr_symbols(analysis, module, &item.iterable, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::ForOf(item) => {
                collect_expr_symbols(analysis, module, &item.iterable, out);
                collect_statement_symbols(analysis, module, &item.body, out);
            }
            StmtKind::Return(item) => {
                if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                    collect_expr_symbols(analysis, module, expr, out);
                }
            }
            StmtKind::Throw(item) => collect_expr_symbols(analysis, module, &item.value, out),
            StmtKind::Try(item) => {
                collect_block_symbols(analysis, module, &item.body, out);
                for catch in &item.catches {
                    collect_block_symbols(analysis, module, &catch.body, out);
                }
                if let Some(finally) = &item.finally {
                    collect_block_symbols(analysis, module, finally, out);
                }
            }
            StmtKind::Expr { expr, .. } => collect_expr_symbols(analysis, module, expr, out),
            _ => {}
        }
    }
}

fn collect_statement_symbols(
    analysis: &crate::NameAnalysis,
    module: crate::ModuleId,
    statement: &Statement,
    out: &mut Vec<SymbolId>,
) {
    match &statement.kind {
        StmtKind::Block(block) => collect_block_symbols(analysis, module, block, out),
        StmtKind::Expr { expr, .. } => collect_expr_symbols(analysis, module, expr, out),
        StmtKind::Return(item) => {
            if let Some(tsp_syntax::ast::ReturnValue::Expr(expr)) = &item.value {
                collect_expr_symbols(analysis, module, expr, out);
            }
        }
        _ => {}
    }
}
