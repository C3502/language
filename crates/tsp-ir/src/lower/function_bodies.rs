//! Function and interface-default body lowering.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::{FnCtx, Lowerer, TailMode};

impl Lowerer<'_> {
    pub(crate) fn lower_function_bodies(&mut self, module: &LoadedModule) {
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                self.lower_function_statement(module.id, statement);
            }
        }
    }

    pub(crate) fn lower_function_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            match declaration.as_ref() {
                AstDeclaration::Function(function) => {
                    self.lower_free_function(module, statement.id, function);
                }
                AstDeclaration::Namespace(namespace) => {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.lower_function_statement(module, inner);
                        }
                    }
                }
                AstDeclaration::Macro(macro_declaration) => {
                    if let Some(body) = &macro_declaration.body {
                        let Some(symbol) = self.symbol_at_span(module, macro_declaration.name.span)
                        else {
                            return;
                        };
                        let Some(func) = self.program.functions.iter().find(|func| {
                            func.symbol == Some(symbol) && func.name == macro_declaration.name.name
                        }) else {
                            return;
                        };
                        let func_id = func.id;
                        let first_helper = self.program.functions.len();
                        let mut ctx = FnCtx::new(module, None);
                        ctx.func = Some(func_id);
                        let (params, prologue) =
                            self.lower_params(&mut ctx, &macro_declaration.params);
                        let body = self.lower_block(&mut ctx, body, TailMode::Discard);
                        let core = &mut self.program.functions[func_id.0 as usize];
                        core.params = params;
                        let mut prologue = prologue;
                        prologue.extend(body);
                        core.body = prologue;
                        // Closures and other functions synthesized while lowering
                        // a macro are compile-time-only just like their parent.
                        for helper in &mut self.program.functions[first_helper..] {
                            helper.is_macro = true;
                        }
                    }
                }
                AstDeclaration::Interface(interface) => {
                    self.lower_interface_defaults(module, interface);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn lower_free_function(
        &mut self,
        module: ModuleId,
        node: NodeId,
        function: &FunctionDeclaration,
    ) {
        let Some(func_id) = self.node_funcs.get(&(module, node)).copied() else {
            return;
        };
        let mut ctx = FnCtx::new(module, None);
        ctx.func = Some(func_id);
        let (params, mut prologue) = self.lower_params(&mut ctx, &function.params);
        let mut capability_prologue = self.install_capability_slots(&mut ctx, func_id);
        capability_prologue.append(&mut prologue);
        let mut prologue = capability_prologue;
        if let Some(body) = &function.body {
            let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
            prologue.append(&mut body_stmts);
        } else {
            prologue.push(CoreStmt::Trap {
                message: "function has no implementation".to_string(),
                span: function.span,
            });
        }
        let return_type = self
            .model
            .type_of_symbol(
                self.program.functions[func_id.0 as usize]
                    .symbol
                    .unwrap_or(SymbolId(0)),
            )
            .and_then(|ty| match self.model.types().get(ty) {
                Type::Callable(callable) => Some(callable.return_type),
                _ => None,
            })
            .unwrap_or(TypeId::UNKNOWN);
        let core = &mut self.program.functions[func_id.0 as usize];
        core.params = params;
        core.captures = ctx.captures;
        core.body = prologue;
        core.return_type = return_type;
    }

    pub(crate) fn lower_interface_defaults(
        &mut self,
        module: ModuleId,
        interface: &InterfaceDeclaration,
    ) {
        let Some(symbol) = self.symbol_at_span(module, interface.name.span) else {
            return;
        };
        let mut ordinals: HashMap<String, usize> = HashMap::new();
        for member in &interface.members {
            match member {
                InterfaceMember::Method {
                    is_default,
                    name,
                    body,
                    params,
                    span,
                    ..
                } => {
                    let ordinal = *ordinals.get(&name.name).unwrap_or(&0);
                    ordinals.insert(name.name.clone(), ordinal + 1);
                    let Some(body) = body.as_ref().filter(|_| *is_default) else {
                        continue;
                    };
                    let Some(func_id) = self
                        .default_methods
                        .get(&(symbol, name.name.clone(), ordinal))
                        .copied()
                    else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, None);
                    ctx.func = Some(func_id);
                    let (core_params, mut prologue) = self.lower_params(&mut ctx, params);
                    let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                    prologue.append(&mut body_stmts);
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.params = core_params;
                    core.body = prologue;
                    core.span = *span;
                }
                InterfaceMember::Getter {
                    is_default: true,
                    name,
                    body: Some(body),
                    span,
                    ..
                } => {
                    let key = format!("get_{}", name.name);
                    let Some(func_id) = self.default_methods.get(&(symbol, key, 0)).copied() else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, None);
                    ctx.func = Some(func_id);
                    let body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.body = body_stmts;
                    core.span = *span;
                }
                InterfaceMember::Setter {
                    is_default: true,
                    name,
                    body: Some(body),
                    param,
                    span,
                    ..
                } => {
                    let key = format!("set_{}", name.name);
                    let Some(func_id) = self.default_methods.get(&(symbol, key, 0)).copied() else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, None);
                    ctx.func = Some(func_id);
                    let (core_params, mut prologue) =
                        self.lower_params(&mut ctx, std::slice::from_ref(param.as_ref()));
                    let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                    prologue.append(&mut body_stmts);
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.params = core_params;
                    core.body = prologue;
                    core.span = *span;
                }
                _ => {}
            }
        }
    }
}
