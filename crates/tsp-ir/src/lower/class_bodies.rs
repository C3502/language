//! Class body lowering: fields, constructors, methods, and static blocks.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::{FnCtx, Lowerer, TailMode};

impl Lowerer<'_> {
    pub(crate) fn lower_class_bodies(&mut self, module: &LoadedModule) {
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                self.lower_class_statement(module.id, statement);
            }
        }
    }

    pub(crate) fn lower_class_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            match declaration.as_ref() {
                AstDeclaration::Class(class) => self.lower_class(module, class),
                AstDeclaration::Namespace(namespace) => {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.lower_class_statement(module, inner);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn lower_class(&mut self, module: ModuleId, class: &ClassDeclaration) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.symbol_at_span(module, name.span) else {
            return;
        };
        let Some(class_id) = self.class_ids.get(&symbol).copied() else {
            return;
        };
        let mut method_ordinals: HashMap<(String, bool), usize> = HashMap::new();
        let mut ctor_ordinal = 0usize;
        let mut static_block_index = 0usize;
        let mut default_field_map: HashMap<String, bool> = HashMap::new();

        for member in &class.members {
            match member {
                ClassMember::Field {
                    is_static,
                    name: field_name,
                    default,
                    span,
                    ..
                } => {
                    if let Some(expr) = default {
                        let mut ctx = FnCtx::new(module, Some(class_id));
                        ctx.is_static = *is_static;
                        let lowered = self.lower_expr(&mut ctx, expr);
                        if let Some(core) = self.program.classes.get_mut(class_id.0 as usize) {
                            if let Some(field) = core.fields.iter_mut().find(|field| {
                                field.name == field_name.name && field.is_static == *is_static
                            }) {
                                field.default = Some(lowered);
                            }
                        }
                        default_field_map.insert(field_name.name.clone(), true);
                    }
                    let _ = span;
                }
                ClassMember::Method {
                    is_static,
                    name: member_name,
                    params,
                    body,
                    is_async,
                    is_generator,
                    span,
                    ..
                } => {
                    let key = (member_name.name.clone(), *is_static);
                    let ordinal = *method_ordinals.get(&key).unwrap_or(&0);
                    method_ordinals.insert(key.clone(), ordinal + 1);
                    let Some(func_id) = self
                        .method_funcs
                        .get(&MethodKey {
                            owner: symbol,
                            name: member_name.name.clone(),
                            is_static: *is_static,
                            overload_index: ordinal,
                        })
                        .copied()
                    else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, Some(class_id));
                    ctx.is_static = *is_static;
                    ctx.func = Some(func_id);
                    let (core_params, mut prologue) = self.lower_params(&mut ctx, params);
                    let mut capability_prologue = self.install_capability_slots(&mut ctx, func_id);
                    capability_prologue.append(&mut prologue);
                    let mut prologue = capability_prologue;
                    let dispatch = core_params
                        .iter()
                        .map(|param| self.param_dispatch(param))
                        .collect();
                    if let Some(class) = self.program.classes.get_mut(class_id.0 as usize) {
                        if let Some(method) = class
                            .methods
                            .iter_mut()
                            .find(|method| method.func == func_id)
                        {
                            method.dispatch = dispatch;
                        }
                    }
                    if let Some(body) = body {
                        let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                        prologue.append(&mut body_stmts);
                    } else {
                        prologue.push(CoreStmt::Trap {
                            message: "abstract method has no body".to_string(),
                            span: *span,
                        });
                    }
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.params = core_params;
                    core.captures = ctx.captures;
                    core.body = prologue;
                    core.is_async = *is_async;
                    core.is_generator = *is_generator;
                }
                ClassMember::Getter {
                    is_static,
                    name: getter_name,
                    body,
                    span,
                    ..
                } => {
                    let mangled = format!("{}.get_{}", name.name, getter_name.name);
                    let Some(func_id) = self
                        .program
                        .functions
                        .iter()
                        .find(|func| func.mangled_name == mangled)
                        .map(|func| func.id)
                    else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, Some(class_id));
                    ctx.is_static = *is_static;
                    ctx.func = Some(func_id);
                    let mut prologue = self.install_capability_slots(&mut ctx, func_id);
                    if let Some(body) = body {
                        let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                        prologue.append(&mut body_stmts);
                        let core = &mut self.program.functions[func_id.0 as usize];
                        core.body = prologue;
                    }
                    let _ = (is_static, span);
                }
                ClassMember::Setter {
                    is_static,
                    name: setter_name,
                    body,
                    param,
                    span,
                    ..
                } => {
                    let mangled = format!("{}.set_{}", name.name, setter_name.name);
                    let Some(func_id) = self
                        .program
                        .functions
                        .iter()
                        .find(|func| func.mangled_name == mangled)
                        .map(|func| func.id)
                    else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, Some(class_id));
                    ctx.is_static = *is_static;
                    ctx.func = Some(func_id);
                    let (core_params, mut prologue) =
                        self.lower_params(&mut ctx, std::slice::from_ref(param.as_ref()));
                    let mut capability_prologue = self.install_capability_slots(&mut ctx, func_id);
                    capability_prologue.append(&mut prologue);
                    let mut prologue = capability_prologue;
                    if let Some(body) = body {
                        let mut body_stmts = self.lower_block(&mut ctx, body, TailMode::Discard);
                        prologue.append(&mut body_stmts);
                    }
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.params = core_params;
                    core.body = prologue;
                    core.span = *span;
                }
                ClassMember::Constructor {
                    params, body, span, ..
                } => {
                    let ordinal = ctor_ordinal;
                    ctor_ordinal += 1;
                    let Some(func_id) = self.ctor_funcs.get(&(symbol, ordinal)).copied() else {
                        continue;
                    };
                    let mut ctx = FnCtx::new(module, Some(class_id));
                    ctx.func = Some(func_id);
                    let (core_params, mut prologue) = self.lower_params(&mut ctx, params);
                    let mut capability_prologue = self.install_capability_slots(&mut ctx, func_id);
                    capability_prologue.append(&mut prologue);
                    let mut prologue = capability_prologue;
                    prologue.extend(self.injected_field_assignments(class_id, &ctx, *span));
                    let assignments =
                        self.constructor_parameter_assignments(&ctx, params, &core_params);
                    ctx.calls_super = false;
                    let mut body_stmts = match body {
                        Some(body) => self.lower_block(&mut ctx, body, TailMode::Discard),
                        None => Vec::new(),
                    };
                    if !assignments.is_empty() {
                        let insert_at = super_call_insert_index(&body_stmts);
                        let tail = body_stmts.split_off(insert_at);
                        body_stmts.extend(assignments);
                        body_stmts.extend(tail);
                    }
                    prologue.extend(body_stmts);
                    let core = &mut self.program.functions[func_id.0 as usize];
                    core.calls_super = ctx.calls_super;
                    core.params = core_params;
                    core.body = prologue;
                    core.span = *span;
                }
                ClassMember::StaticBlock { body, span } => {
                    let mut ctx = FnCtx::new(module, Some(class_id));
                    ctx.is_static = true;
                    let block = self.lower_block(&mut ctx, body, TailMode::Discard);
                    if let Some(core) = self.program.classes.get_mut(class_id.0 as usize) {
                        if static_block_index < core.static_blocks.len() {
                            core.static_blocks[static_block_index] = block;
                        } else {
                            core.static_blocks.push(block);
                        }
                    }
                    static_block_index += 1;
                    let _ = span;
                }
            }
        }
        let _ = default_field_map;
    }

    /// Builds the `this.x = x` statements for constructor parameter
    /// properties (`constructor(public x: Int)` and `readonly` variants).
    fn constructor_parameter_assignments(
        &self,
        ctx: &FnCtx,
        params: &[Parameter],
        core_params: &[CoreParam],
    ) -> Vec<CoreStmt> {
        let mut assignments = Vec::new();
        for param in params {
            if param.access.is_none() && !param.is_readonly {
                continue;
            }
            let BindingPattern::Ident {
                name: param_name, ..
            } = &param.pattern
            else {
                continue;
            };
            let Some(symbol) = self.symbol_at_span(ctx.module, param_name.span) else {
                continue;
            };
            let Some(local) = ctx.locals.get(&symbol).copied() else {
                continue;
            };
            let ty = core_params
                .iter()
                .find(|core| core.local == local)
                .map(|core| core.ty)
                .unwrap_or(TypeId::UNKNOWN);
            assignments.push(CoreStmt::Assign {
                target: CoreTarget::Member {
                    object: CoreExpr {
                        kind: CoreExprKind::This,
                        ty: TypeId::UNKNOWN,
                        span: param.span,
                    },
                    member: param_name.name.clone(),
                },
                value: CoreExpr {
                    kind: CoreExprKind::Local(local),
                    ty,
                    span: param_name.span,
                },
            });
        }
        assignments
    }

    fn injected_field_assignments(&self, class: ClassId, ctx: &FnCtx, span: Span) -> Vec<CoreStmt> {
        let Some(core) = self.program.classes.get(class.0 as usize) else {
            return Vec::new();
        };
        core.fields
            .iter()
            .filter_map(|field| {
                let key = field.injected.as_ref()?;
                Some(CoreStmt::Assign {
                    target: CoreTarget::Member {
                        object: CoreExpr {
                            kind: CoreExprKind::This,
                            ty: TypeId::UNKNOWN,
                            span,
                        },
                        member: field.name.clone(),
                    },
                    value: self.capability_expr(ctx, key, span),
                })
            })
            .collect()
    }

    pub(crate) fn param_dispatch(&self, param: &CoreParam) -> DispatchType {
        let ty = if param.is_rest {
            self.model
                .types()
                .array_element(param.ty)
                .unwrap_or(param.ty)
        } else {
            param.ty
        };
        self.dispatch_type(ty)
    }

    fn dispatch_type(&self, ty: TypeId) -> DispatchType {
        match self.model.world().arena.get(ty) {
            Type::Nominal { symbol, .. } => {
                let known = self.model.world().arena.well_known();
                if [
                    known.int,
                    known.int8,
                    known.int16,
                    known.int32,
                    known.uint8,
                    known.uint16,
                    known.uint32,
                    known.uint64,
                ]
                .into_iter()
                .flatten()
                .any(|known| known == *symbol)
                {
                    DispatchType::Int
                } else if known.float == Some(*symbol) || known.float32 == Some(*symbol) {
                    DispatchType::Float
                } else if known.string == Some(*symbol) {
                    DispatchType::String
                } else if known.boolean == Some(*symbol) {
                    DispatchType::Boolean
                } else if let Some(class) = self.class_ids.get(symbol) {
                    DispatchType::Class(*class)
                } else if let Some(enumeration) = self.enum_ids.get(symbol) {
                    if let Some(core) = self.program.enumeration(*enumeration) {
                        if core.is_tagged {
                            return DispatchType::Enum(*enumeration);
                        }
                        return DispatchType::Union(
                            core.variants
                                .iter()
                                .filter_map(|variant| match variant.const_value.as_ref()? {
                                    CoreConst::Int(_) => Some(DispatchType::Int),
                                    CoreConst::String(_) => Some(DispatchType::String),
                                    _ => None,
                                })
                                .collect(),
                        );
                    }
                    DispatchType::Any
                } else if self.model.registry().interface(*symbol).is_some()
                    && !self
                        .model
                        .modules()
                        .module(self.model.symbols().symbol(*symbol).module)
                        .is_stdlib
                {
                    DispatchType::Interface(*symbol)
                } else {
                    DispatchType::Any
                }
            }
            Type::Union(members) => {
                DispatchType::Union(members.iter().map(|ty| self.dispatch_type(*ty)).collect())
            }
            Type::Intersection(members) => DispatchType::Intersection(
                members.iter().map(|ty| self.dispatch_type(*ty)).collect(),
            ),
            Type::Literal(LiteralTypeValue::Int(_)) => DispatchType::Int,
            Type::Literal(LiteralTypeValue::FloatBits(_)) => DispatchType::Float,
            Type::Literal(LiteralTypeValue::String(_)) => DispatchType::String,
            Type::Literal(LiteralTypeValue::Bool(_)) => DispatchType::Boolean,
            Type::Null | Type::Undefined => DispatchType::Nullish,
            _ => DispatchType::Any,
        }
    }
}

/// Parameter properties are initialized after the explicit base constructor call.
fn super_call_insert_index(stmts: &[CoreStmt]) -> usize {
    stmts.iter().position(|stmt| {
        matches!(stmt, CoreStmt::Expr(expr) if matches!(expr.kind, CoreExprKind::New { is_super: true, .. }))
    }).map_or(0, |index| index + 1)
}
