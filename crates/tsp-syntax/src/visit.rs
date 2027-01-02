//! Read-only visitors for the syntax AST.
//!
//! The default methods on [`Visitor`] delegate to the free `walk_*` functions.
//! Override a `visit_*` method to observe or customize a node, and call the
//! corresponding `walk_*` function to continue the default traversal.

use crate::ast::*;

/// A read-only, exhaustive visitor over the syntax AST.
pub trait Visitor<'a>: Sized {
    fn visit_source_file(&mut self, node: &'a SourceFile) {
        walk_source_file(self, node);
    }
    fn visit_module_item(&mut self, node: &'a ModuleItem) {
        walk_module_item(self, node);
    }
    fn visit_statement(&mut self, node: &'a Statement) {
        walk_statement(self, node);
    }
    fn visit_block(&mut self, node: &'a BlockStmt) {
        walk_block(self, node);
    }
    fn visit_declaration(&mut self, node: &'a Declaration) {
        walk_declaration(self, node);
    }
    fn visit_class_member(&mut self, node: &'a ClassMember) {
        walk_class_member(self, node);
    }
    fn visit_interface_member(&mut self, node: &'a InterfaceMember) {
        walk_interface_member(self, node);
    }
    fn visit_enum_member(&mut self, node: &'a TaggedEnumMember) {
        walk_enum_member(self, node);
    }
    fn visit_namespace_item(&mut self, node: &'a NamespaceItem) {
        walk_namespace_item(self, node);
    }
    fn visit_expr(&mut self, node: &'a Expr) {
        walk_expr(self, node);
    }
    fn visit_pattern(&mut self, node: &'a Pattern) {
        walk_pattern(self, node);
    }
    fn visit_binding_pattern(&mut self, node: &'a BindingPattern) {
        walk_binding_pattern(self, node);
    }
    fn visit_type_node(&mut self, node: &'a TypeNode) {
        walk_type_node(self, node);
    }
    fn visit_type_block_member(&mut self, node: &'a TypeBlockItem) {
        walk_type_block_member(self, node);
    }
    fn visit_param(&mut self, node: &'a Parameter) {
        walk_param(self, node);
    }
    fn visit_decorator(&mut self, node: &'a Annotation) {
        walk_decorator(self, node);
    }
    fn visit_quote_expr(&mut self, node: &'a QuoteExpr) {
        walk_quote_expr(self, node);
    }
    fn visit_ident(&mut self, _node: &'a Ident) {}
}

pub fn walk_source_file<'a, V: Visitor<'a>>(v: &mut V, node: &'a SourceFile) {
    for item in &node.items {
        v.visit_module_item(item);
    }
}

pub fn walk_module_item<'a, V: Visitor<'a>>(v: &mut V, node: &'a ModuleItem) {
    match node {
        ModuleItem::Import(item) => {
            for decorator in &item.annotations {
                v.visit_decorator(decorator);
            }
            if let Some(clause) = &item.clause {
                walk_import_clause(v, clause);
            }
        }
        ModuleItem::Export(item) => {
            for decorator in &item.annotations {
                v.visit_decorator(decorator);
            }
            walk_export_kind(v, &item.kind);
        }
        ModuleItem::ExportDefault(item) => {
            for decorator in &item.annotations {
                v.visit_decorator(decorator);
            }
            v.visit_expr(&item.expr);
        }
        ModuleItem::Statement(item) => v.visit_statement(item),
    }
}

fn walk_import_clause<'a, V: Visitor<'a>>(v: &mut V, clause: &'a ImportClause) {
    if let Some(ident) = &clause.default {
        v.visit_ident(ident);
    }
    if let Some(ident) = &clause.namespace {
        v.visit_ident(ident);
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            if let Some(alias) = &specifier.alias {
                v.visit_ident(alias);
            }
            v.visit_ident(&specifier.name);
        }
    }
}

fn walk_export_kind<'a, V: Visitor<'a>>(v: &mut V, kind: &'a ExportKind) {
    match kind {
        ExportKind::Named(specifiers, _) => {
            for specifier in specifiers {
                if let Some(alias) = &specifier.alias {
                    v.visit_ident(alias);
                }
                v.visit_ident(&specifier.name);
            }
        }
        ExportKind::All(alias, _) => {
            if let Some(alias) = alias {
                v.visit_ident(alias);
            }
        }
    }
}

pub fn walk_statement<'a, V: Visitor<'a>>(v: &mut V, node: &'a Statement) {
    for decorator in &node.annotations {
        v.visit_decorator(decorator);
    }
    match &node.kind {
        StmtKind::Block(block) => v.visit_block(block),
        StmtKind::Variable(item) => {
            v.visit_binding_pattern(&item.pattern);
            if let Some(ty) = &item.ty {
                v.visit_type_node(ty);
            }
            if let Some(expr) = &item.default {
                v.visit_expr(expr);
            }
        }
        StmtKind::TypeAlias(item) => walk_type_alias(v, item),
        StmtKind::If(item) => {
            v.visit_expr(&item.condition);
            v.visit_statement(&item.then_branch);
            if let Some(branch) = &item.else_branch {
                v.visit_statement(branch);
            }
        }
        StmtKind::While(item) => {
            v.visit_expr(&item.condition);
            v.visit_statement(&item.body);
        }
        StmtKind::DoWhile(item) => {
            v.visit_statement(&item.body);
            v.visit_expr(&item.condition);
        }
        StmtKind::For(item) => {
            if let Some(init) = &item.init {
                walk_for_target(v, init);
            }
            if let Some(condition) = &item.condition {
                v.visit_expr(condition);
            }
            if let Some(update) = &item.update {
                v.visit_expr(update);
            }
            v.visit_statement(&item.body);
        }
        StmtKind::ForIn(item) => {
            walk_for_target(v, &item.target);
            v.visit_expr(&item.iterable);
            v.visit_statement(&item.body);
        }
        StmtKind::ForOf(item) => {
            walk_for_target(v, &item.target);
            v.visit_expr(&item.iterable);
            v.visit_statement(&item.body);
        }
        StmtKind::Return(item) => match &item.value {
            None => {}
            Some(ReturnValue::Expr(expr)) => v.visit_expr(expr),
            Some(ReturnValue::Type(ty)) => v.visit_type_node(ty),
        },
        StmtKind::Throw(item) => v.visit_expr(&item.value),
        StmtKind::Break(item) => {
            if let Some(label) = &item.label {
                v.visit_ident(label);
            }
        }
        StmtKind::Continue(item) => {
            if let Some(label) = &item.label {
                v.visit_ident(label);
            }
        }
        StmtKind::Try(item) => {
            v.visit_block(&item.body);
            for catch in &item.catches {
                walk_catch_clause(v, catch);
            }
            if let Some(finally) = &item.finally {
                v.visit_block(finally);
            }
        }
        StmtKind::Expr { expr, .. } => v.visit_expr(expr),
        StmtKind::Decl(declaration) => v.visit_declaration(declaration),
    }
}

fn walk_catch_clause<'a, V: Visitor<'a>>(v: &mut V, catch: &'a crate::ast::CatchClause) {
    match &catch.binding {
        Some(crate::ast::CatchBinding::Pattern(pattern)) => v.visit_pattern(pattern),
        Some(crate::ast::CatchBinding::Effect(effect)) => {
            walk_type_reference(v, &effect.effect_type);
            v.visit_ident(&effect.operation);
            for arg in &effect.args {
                v.visit_pattern(arg);
            }
            v.visit_ident(&effect.resume);
        }
        None => {}
    }
    if let Some(guard) = &catch.guard {
        v.visit_expr(guard);
    }
    v.visit_block(&catch.body);
}

pub fn walk_block<'a, V: Visitor<'a>>(v: &mut V, node: &'a BlockStmt) {
    for statement in &node.statements {
        v.visit_statement(statement);
    }
}

fn walk_for_target<'a, V: Visitor<'a>>(v: &mut V, node: &'a ForTarget) {
    match node {
        ForTarget::Variable(item) => {
            v.visit_binding_pattern(&item.pattern);
            if let Some(ty) = &item.ty {
                v.visit_type_node(ty);
            }
            if let Some(expr) = &item.default {
                v.visit_expr(expr);
            }
        }
        ForTarget::Expr(expr) => v.visit_expr(expr),
    }
}

fn walk_type_alias<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeAliasStmt) {
    for param in &node.type_params {
        walk_type_parameter(v, param);
    }
    v.visit_type_node(&node.ty);
}
fn walk_type_parameter<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeParameter) {
    v.visit_ident(&node.name);
    if let Some(ty) = &node.constraint {
        v.visit_type_node(ty);
    }
    if let Some(ty) = &node.default {
        v.visit_type_node(ty);
    }
}

pub fn walk_declaration<'a, V: Visitor<'a>>(v: &mut V, node: &'a Declaration) {
    match node {
        Declaration::Class(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            if let Some(name) = &item.name {
                v.visit_ident(name);
            }
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            if let Some(ty) = &item.extends {
                walk_type_reference(v, ty);
            }
            for ty in &item.implements {
                v.visit_type_node(ty);
            }
            for member in &item.members {
                v.visit_class_member(member);
            }
        }
        Declaration::Interface(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            for ty in &item.extends {
                v.visit_type_node(ty);
            }
            for member in &item.members {
                v.visit_interface_member(member);
            }
        }
        Declaration::Effect(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            for ty in &item.extends {
                walk_type_reference(v, ty);
            }
            for operation in &item.operations {
                for d in &operation.annotations {
                    v.visit_decorator(d);
                }
                v.visit_ident(&operation.name);
                for p in &operation.type_params {
                    walk_type_parameter(v, p);
                }
                for param in &operation.params {
                    v.visit_param(param);
                }
                v.visit_type_node(&operation.return_type);
            }
        }
        Declaration::Enum(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            match &item.body {
                EnumBody::Constant(members) => {
                    for member in members {
                        v.visit_ident(&member.name);
                    }
                }
                EnumBody::Tagged(members) => {
                    for member in members {
                        v.visit_enum_member(member);
                    }
                }
            }
        }
        Declaration::TypeBlock(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            if let Some(ty) = &item.ty {
                v.visit_type_node(ty);
            }
            for member in &item.block.items {
                v.visit_type_block_member(member);
            }
        }
        Declaration::Function(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            if let Some(name) = &item.name {
                v.visit_ident(name);
            }
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            for param in &item.params {
                v.visit_param(param);
            }
            if let Some(ty) = &item.return_type {
                v.visit_type_node(ty);
            }
            for ty in &item.with_effects {
                v.visit_type_node(ty);
            }
            if let Some(body) = &item.body {
                v.visit_block(body);
            }
        }
        Declaration::Namespace(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            walk_qualified_name(v, &item.name);
            for child in &item.items {
                v.visit_namespace_item(child);
            }
        }
        Declaration::Annotation(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            if let Some(params) = &item.constructor_params {
                for param in params {
                    v.visit_param(param);
                }
            }
        }
        Declaration::Macro(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(&item.name);
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            for param in &item.params {
                v.visit_param(param);
            }
            if let Some(ty) = &item.return_type {
                v.visit_type_node(ty);
            }
            if let Some(body) = &item.body {
                v.visit_block(body);
            }
        }
        Declaration::DeclareGlobal(item) => {
            for statement in &item.statements {
                v.visit_statement(statement);
            }
        }
    }
}

pub fn walk_class_member<'a, V: Visitor<'a>>(v: &mut V, node: &'a ClassMember) {
    match node {
        ClassMember::Field {
            annotations,
            name,
            ty,
            default,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            if let Some(ty) = ty {
                v.visit_type_node(ty);
            }
            if let Some(expr) = default {
                v.visit_expr(expr);
            }
        }
        ClassMember::Method {
            annotations,
            name,
            type_params,
            params,
            return_type,
            with_effects,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            for p in type_params {
                walk_type_parameter(v, p);
            }
            for param in params {
                v.visit_param(param);
            }
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
            for ty in with_effects {
                v.visit_type_node(ty);
            }
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        ClassMember::Getter {
            annotations,
            name,
            return_type,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        ClassMember::Setter {
            annotations,
            name,
            param,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            v.visit_param(param);
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        ClassMember::Constructor {
            annotations,
            type_params,
            params,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            for p in type_params {
                walk_type_parameter(v, p);
            }
            for param in params {
                v.visit_param(param);
            }
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        ClassMember::StaticBlock { body, .. } => v.visit_block(body),
    }
}

pub fn walk_interface_member<'a, V: Visitor<'a>>(v: &mut V, node: &'a InterfaceMember) {
    match node {
        InterfaceMember::Field {
            annotations,
            name,
            ty,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            v.visit_type_node(ty);
        }
        InterfaceMember::Method {
            annotations,
            name,
            type_params,
            params,
            return_type,
            with_effects,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            for p in type_params {
                walk_type_parameter(v, p);
            }
            for param in params {
                v.visit_param(param);
            }
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
            for ty in with_effects {
                v.visit_type_node(ty);
            }
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        InterfaceMember::Getter {
            annotations,
            name,
            return_type,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        InterfaceMember::Setter {
            annotations,
            name,
            param,
            body,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            v.visit_ident(name);
            v.visit_param(param);
            if let Some(body) = body {
                v.visit_block(body);
            }
        }
        InterfaceMember::CallSignature {
            annotations,
            type_params,
            params,
            return_type,
            with_effects,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            for p in type_params {
                walk_type_parameter(v, p);
            }
            for param in params {
                v.visit_param(param);
            }
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
            for ty in with_effects {
                v.visit_type_node(ty);
            }
        }
        InterfaceMember::ConstructSignature {
            annotations,
            type_params,
            params,
            return_type,
            ..
        } => {
            for d in annotations {
                v.visit_decorator(d);
            }
            for p in type_params {
                walk_type_parameter(v, p);
            }
            for param in params {
                v.visit_param(param);
            }
            if let Some(ty) = return_type {
                v.visit_type_node(ty);
            }
        }
    }
}

pub fn walk_enum_member<'a, V: Visitor<'a>>(v: &mut V, node: &'a TaggedEnumMember) {
    v.visit_ident(&node.name);
    for param in &node.params {
        v.visit_param(param);
    }
}
pub fn walk_namespace_item<'a, V: Visitor<'a>>(v: &mut V, node: &'a NamespaceItem) {
    match node {
        NamespaceItem::Import(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            if let Some(clause) = &item.clause {
                walk_import_clause(v, clause);
            }
        }
        NamespaceItem::Export(item) => {
            for d in &item.annotations {
                v.visit_decorator(d);
            }
            walk_export_kind(v, &item.kind);
        }
        NamespaceItem::Statement(item) => v.visit_statement(item),
    }
}

pub fn walk_expr<'a, V: Visitor<'a>>(v: &mut V, node: &'a Expr) {
    match &node.kind {
        ExprKind::Literal(_) | ExprKind::This | ExprKind::Super | ExprKind::Import(_) => {}
        ExprKind::Ident(ident) => v.visit_ident(ident),
        ExprKind::Paren(expr) | ExprKind::Await(expr) => v.visit_expr(expr),
        ExprKind::Array(elements) => {
            for element in elements.iter().flatten() {
                v.visit_expr(&element.expr);
            }
        }
        ExprKind::Template(item) => {
            if let Some(tag) = &item.tag {
                v.visit_expr(tag);
            }
            for ty in &item.type_args {
                v.visit_type_node(ty);
            }
            for part in &item.parts {
                match part {
                    TemplatePart::Raw(_) => {}
                    TemplatePart::Interpolation(item) => v.visit_expr(&item.expr),
                }
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Update { operand, .. } => v.visit_expr(operand),
        ExprKind::Binary { left, right, .. } | ExprKind::Assign { left, right, .. } => {
            v.visit_expr(left);
            v.visit_expr(right);
        }
        ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => {
            v.visit_expr(condition);
            v.visit_expr(then_branch);
            v.visit_expr(else_branch);
        }
        ExprKind::InstanceOf { expr, ty } | ExprKind::As { expr, ty } => {
            v.visit_expr(expr);
            v.visit_type_node(ty);
        }
        ExprKind::Yield { value, .. } => match value {
            None => {}
            Some(YieldValue::Expr(expr)) => v.visit_expr(expr),
            Some(YieldValue::Type(ty)) => v.visit_type_node(ty),
        },
        ExprKind::Member {
            object, property, ..
        } => {
            v.visit_expr(object);
            v.visit_ident(property);
        }
        ExprKind::Index { object, index, .. } => {
            v.visit_expr(object);
            v.visit_expr(index);
        }
        ExprKind::Call {
            callee,
            type_args,
            effect_args,
            args,
            trailing_closure,
            ..
        } => {
            v.visit_expr(callee);
            for ty in type_args {
                v.visit_type_node(ty);
            }
            for ty in effect_args {
                v.visit_type_node(ty);
            }
            for arg in args {
                v.visit_expr(&arg.expr);
            }
            if let Some(block) = trailing_closure {
                v.visit_block(block);
            }
        }
        ExprKind::ArrowFunction(item) => {
            match &item.params {
                ArrowFnParams::Ident(ident) => v.visit_ident(ident),
                ArrowFnParams::List {
                    type_params,
                    params,
                } => {
                    for p in type_params {
                        walk_type_parameter(v, p);
                    }
                    for param in params {
                        v.visit_param(param);
                    }
                }
            }
            if let Some(ty) = &item.return_type {
                v.visit_type_node(ty);
            }
            for ty in &item.with_effects {
                v.visit_type_node(ty);
            }
            match &item.body {
                ArrowBody::Block(block) => v.visit_block(block),
                ArrowBody::Expr(expr) => v.visit_expr(expr),
            }
        }
        ExprKind::GeneratorFunction(item) => {
            for p in &item.type_params {
                walk_type_parameter(v, p);
            }
            for param in &item.params {
                v.visit_param(param);
            }
            if let Some(ty) = &item.return_type {
                v.visit_type_node(ty);
            }
            v.visit_block(&item.body);
        }
        ExprKind::Match(item) => {
            v.visit_expr(&item.scrutinee);
            for arm in &item.arms {
                v.visit_pattern(&arm.pattern);
                if let Some(guard) = &arm.guard {
                    v.visit_expr(guard);
                }
                match &arm.body {
                    MatchArmBody::Block(block) => v.visit_block(block),
                    MatchArmBody::Expr(expr) => v.visit_expr(expr),
                }
            }
        }
        ExprKind::Try(item) => {
            v.visit_block(&item.body);
            for catch in &item.catches {
                walk_catch_clause(v, catch);
            }
            if let Some(finally) = &item.finally {
                v.visit_block(finally);
            }
        }
        ExprKind::Quote(item) => v.visit_quote_expr(item),
    }
}

pub fn walk_pattern<'a, V: Visitor<'a>>(v: &mut V, node: &'a Pattern) {
    match &node.kind {
        PatternKind::Or(items) => {
            for item in items {
                v.visit_pattern(item);
            }
        }
        PatternKind::Ident { name, .. } => v.visit_ident(name),
        PatternKind::Wildcard => {}
        PatternKind::Literal(_) | PatternKind::FloatConstant(_) => {}
        PatternKind::Type { name, ty, .. } => {
            v.visit_ident(name);
            v.visit_type_node(ty);
        }
        PatternKind::Array { elements, rest } => {
            for item in elements.iter().flatten() {
                v.visit_pattern(item);
            }
            if let Some(item) = rest {
                v.visit_pattern(item);
            }
        }
        PatternKind::Enum { path, args } => {
            walk_qualified_name(v, path);
            if let Some(args) = args {
                for arg in args {
                    v.visit_pattern(arg);
                }
            }
        }
    }
}

pub fn walk_binding_pattern<'a, V: Visitor<'a>>(v: &mut V, node: &'a BindingPattern) {
    match node {
        BindingPattern::Ident { name, .. } => v.visit_ident(name),
        BindingPattern::Array { elements, rest, .. } => {
            for item in elements.iter().flatten() {
                v.visit_binding_pattern(item);
            }
            if let Some(item) = rest {
                v.visit_binding_pattern(item);
            }
        }
    }
}

pub fn walk_type_node<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeNode) {
    match &node.kind {
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            v.visit_type_node(check);
            v.visit_type_node(extends);
            v.visit_type_node(true_type);
            v.visit_type_node(false_type);
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for item in items {
                v.visit_type_node(item);
            }
        }
        TypeKind::Readonly(item) | TypeKind::Array(item) | TypeKind::Paren(item) => {
            v.visit_type_node(item)
        }
        TypeKind::IndexedAccess { object, index } => {
            v.visit_type_node(object);
            v.visit_type_node(index);
        }
        TypeKind::Reference(item) => walk_type_reference(v, item),
        TypeKind::Tuple(items) => {
            for item in items {
                if let Some(label) = &item.label {
                    v.visit_ident(label);
                }
                v.visit_type_node(&item.ty);
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) => {}
        TypeKind::TypeQuery(item) => match item {
            TypeQuery::QualifiedName(name) => walk_qualified_name(v, name),
            TypeQuery::Import(_) => {}
        },
        TypeKind::Infer { name, constraint } => {
            v.visit_ident(name);
            if let Some(ty) = constraint {
                v.visit_type_node(ty);
            }
        }
        TypeKind::Match(item) => walk_type_match(v, item),
    }
}

fn walk_type_reference<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeReference) {
    walk_qualified_name(v, &node.name);
    for ty in &node.type_args {
        v.visit_type_node(ty);
    }
    for ty in &node.effect_args {
        v.visit_type_node(ty);
    }
}
fn walk_qualified_name<'a, V: Visitor<'a>>(v: &mut V, node: &'a QualifiedName) {
    for part in &node.parts {
        v.visit_ident(part);
    }
}
fn walk_type_match<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeMatch) {
    v.visit_type_node(&node.scrutinee);
    for arm in &node.arms {
        match &arm.pattern {
            TypeMatchPattern::Wildcard(_) => {}
            TypeMatchPattern::Type(ty) => v.visit_type_node(ty),
        }
        match &arm.body {
            TypeMatchArmBody::Type(ty) => v.visit_type_node(ty),
            TypeMatchArmBody::Block(block) => {
                for item in &block.items {
                    walk_type_match_block_item(v, item);
                }
                if let Some(ty) = &block.tail {
                    v.visit_type_node(ty);
                }
            }
        }
    }
}
fn walk_type_match_block_item<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeMatchBlockItem) {
    match node {
        TypeMatchBlockItem::TypeAlias(item) => walk_type_alias(v, item),
        TypeMatchBlockItem::Return(item) => match &item.value {
            None => {}
            Some(ReturnValue::Expr(expr)) => v.visit_expr(expr),
            Some(ReturnValue::Type(ty)) => v.visit_type_node(ty),
        },
        TypeMatchBlockItem::Match(item) => walk_type_match(v, item),
        TypeMatchBlockItem::Yield { ty, .. } => v.visit_type_node(ty),
    }
}

pub fn walk_type_block_member<'a, V: Visitor<'a>>(v: &mut V, node: &'a TypeBlockItem) {
    match node {
        TypeBlockItem::TypeAlias(item) => walk_type_alias(v, item),
        TypeBlockItem::Return(item) => match &item.value {
            None => {}
            Some(ReturnValue::Expr(expr)) => v.visit_expr(expr),
            Some(ReturnValue::Type(ty)) => v.visit_type_node(ty),
        },
        TypeBlockItem::Match(item) => walk_type_match(v, item),
    }
}

pub fn walk_param<'a, V: Visitor<'a>>(v: &mut V, node: &'a Parameter) {
    for d in &node.annotations {
        v.visit_decorator(d);
    }
    v.visit_binding_pattern(&node.pattern);
    if let Some(ty) = &node.ty {
        v.visit_type_node(ty);
    }
    if let Some(expr) = &node.default {
        v.visit_expr(expr);
    }
}
pub fn walk_decorator<'a, V: Visitor<'a>>(v: &mut V, node: &'a Annotation) {
    walk_qualified_name(v, &node.name);
    if let Some(args) = &node.arguments {
        for arg in args {
            match arg {
                AnnotationArg::Expr(expr) | AnnotationArg::Spread(expr) => v.visit_expr(expr),
                AnnotationArg::Type(ty) => v.visit_type_node(ty),
            }
        }
    }
}
pub fn walk_quote_expr<'a, V: Visitor<'a>>(v: &mut V, node: &'a QuoteExpr) {
    for part in &node.parts {
        match part {
            QuotePart::Raw(_) => {}
            QuotePart::Interpolation(item) => v.visit_expr(&item.expr),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use tsp_diagnostics::SourceId;

    fn parse_source(text: &str) -> SourceFile {
        parse(SourceId(0), text).file
    }

    #[derive(Default)]
    struct Events(Vec<&'static str>);
    impl<'a> Visitor<'a> for Events {
        fn visit_declaration(&mut self, node: &'a Declaration) {
            self.0.push(match node {
                Declaration::Function(_) => "decl",
                _ => "other-decl",
            });
            walk_declaration(self, node);
        }
        fn visit_expr(&mut self, node: &'a Expr) {
            self.0.push(match node.kind {
                ExprKind::Literal(_) => "literal",
                _ => "expr",
            });
            walk_expr(self, node);
        }
        fn visit_pattern(&mut self, node: &'a Pattern) {
            self.0.push("pattern");
            walk_pattern(self, node);
        }
        fn visit_type_node(&mut self, node: &'a TypeNode) {
            self.0.push("type");
            walk_type_node(self, node);
        }
        fn visit_decorator(&mut self, node: &'a Annotation) {
            self.0.push("decorator");
            walk_decorator(self, node);
        }
        fn visit_quote_expr(&mut self, node: &'a QuoteExpr) {
            self.0.push("quote");
            walk_quote_expr(self, node);
        }
    }

    #[test]
    fn visits_nested_nodes_in_source_order() {
        let source = parse_source("@outer(arg) function f(x: T = quote { ${value} }) { const y: U = match (x) { p if guard => inner }; }");
        let mut events = Events::default();
        events.visit_source_file(&source);
        assert!(
            events.0.iter().position(|event| *event == "decl")
                < events.0.iter().position(|event| *event == "decorator")
        );
        assert!(events.0.contains(&"type"));
        assert!(events.0.contains(&"pattern"));
        assert!(events.0.contains(&"quote"));
        assert!(events.0.iter().filter(|event| **event == "expr").count() >= 3);
    }
}
