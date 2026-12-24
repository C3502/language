//! MIR expression lowering: types.

use super::*;

impl MirBuilder {
    pub(in crate::mir::model::lowering) fn lower_assignment_target(
        &mut self,
        target: &ast::Expression,
    ) -> Option<MirTarget> {
        match &target.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                if let Some(resolved) = self.resolve_scoped_name(&identifier.name) {
                    if self.globals.contains(&resolved) {
                        return Some(MirTarget::Local { name: resolved });
                    }
                }
                Some(MirTarget::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::Member {
                optional: false, ..
            } => {
                if let Some(qual) = self.resolve_qualified_name(target) {
                    if self.globals.contains(&qual) {
                        return Some(MirTarget::Local { name: qual });
                    }
                }
                // Instance field/setter assignments are handled in `lower_expression`.
                None
            }
            ast::ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                if let ast::ExpressionKind::Identifier(identifier) = &object.kind {
                    // Class instances implementing `IndexWritable.set` are handled in `lower_expression`.
                    if self
                        .local_class_name(&identifier.name)
                        .and_then(|cls| self.classes.get(&cls))
                        .is_some_and(|layout| layout.methods.contains_key("set"))
                    {
                        return None;
                    }
                    let index = self.lower_expression(index);
                    Some(MirTarget::Index {
                        object: identifier.name.clone(),
                        index,
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Maps a primitive type name to its runtime RTTI primitive code.
    pub(in crate::mir::model::lowering) fn primitive_desc_code(name: &str) -> Option<i64> {
        match name {
            "Int" | "number" => Some(1),
            "Float" | "float" => Some(3),
            "string" | "String" => Some(2),
            "boolean" | "Boolean" => Some(4),
            "Array" | "array" => Some(5),
            "null" | "Null" => Some(6),
            "undefined" | "Undefined" | "void" => Some(7),
            "symbol" | "Symbol" => Some(8),
            "unknown" | "Unknown" | "any" => Some(9),
            "never" | "Never" => Some(10),
            "object" | "Object" => Some(11),
            _ => None,
        }
    }

    pub(in crate::mir::model::lowering) fn push_type_desc(&mut self, desc: MirTypeDesc) -> usize {
        self.type_descs.push(desc);
        self.type_descs.len() - 1
    }

    /// Registers a fully concrete static type descriptor, returning `None` if
    /// the type contains a generic type parameter or is not resolvable.
    pub(in crate::mir::model::lowering) fn register_ast_type_desc(
        &mut self,
        ty: &ast::TypeNode,
    ) -> Option<usize> {
        match &ty.kind {
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.register_ast_type_desc(inner)
            }
            ast::TypeNodeKind::Optional(inner) => self.register_ast_type_desc(inner),
            ast::TypeNodeKind::Named { name, arguments } => {
                if self.current_type_params.iter().any(|p| p == &name.name)
                    || self
                        .current_class
                        .as_deref()
                        .and_then(|c| self.classes.get(c))
                        .is_some_and(|l| l.type_params.iter().any(|p| p == &name.name))
                {
                    return None;
                }
                if let Some(code) = Self::primitive_desc_code(&name.name) {
                    if code == 5 && !arguments.is_empty() {
                        let arg = self.register_ast_type_desc(&arguments[0])?;
                        return Some(self.push_type_desc(MirTypeDesc::Array(arg)));
                    }
                    if arguments.is_empty() {
                        return Some(self.push_type_desc(MirTypeDesc::Primitive(code)));
                    }
                }
                if name.name == "Array" && arguments.len() == 1 {
                    let arg = self.register_ast_type_desc(&arguments[0])?;
                    return Some(self.push_type_desc(MirTypeDesc::Array(arg)));
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    let mut args = Vec::new();
                    for arg in arguments {
                        args.push(self.register_ast_type_desc(arg)?);
                    }
                    let id = self.classes.get(&class_key)?.class_id;
                    return Some(self.push_type_desc(MirTypeDesc::Class { id, args }));
                }
                if let Some(id) =
                    self.resolve_type_node_interface_id(ty, self.namespace_prefix.as_deref())
                {
                    let mut args = Vec::new();
                    for arg in arguments {
                        args.push(self.register_ast_type_desc(arg)?);
                    }
                    return Some(self.push_type_desc(MirTypeDesc::Interface { id, args }));
                }
                None
            }
            ast::TypeNodeKind::Array(inner) => {
                let arg = self.register_ast_type_desc(inner)?;
                Some(self.push_type_desc(MirTypeDesc::Array(arg)))
            }
            ast::TypeNodeKind::Tuple(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Tuple(args)))
            }
            ast::TypeNodeKind::Union(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Union(args)))
            }
            ast::TypeNodeKind::Intersection(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.register_ast_type_desc(item)?);
                }
                Some(self.push_type_desc(MirTypeDesc::Intersection(args)))
            }
            _ => None,
        }
    }

    /// Produces a MIR expression evaluating to a runtime descriptor word for a
    /// type node. Supports concrete types, generic type parameters, and
    /// dynamically composed unions/intersections/generic types.
    pub(in crate::mir::model::lowering) fn type_desc_expr_for_node(
        &mut self,
        ty: &ast::TypeNode,
    ) -> Option<MirExprId> {
        if let Some(index) = self.register_ast_type_desc(ty) {
            return Some(self.expression_id(MirExpression::TypeDesc(index)));
        }
        match &ty.kind {
            ast::TypeNodeKind::Parenthesized(inner) | ast::TypeNodeKind::Readonly(inner) => {
                self.type_desc_expr_for_node(inner)
            }
            ast::TypeNodeKind::Named { name, arguments } => {
                if self.current_type_params.iter().any(|p| p == &name.name) {
                    return Some(self.expression_id(MirExpression::Local {
                        name: format!("$type${}", name.name),
                    }));
                }
                if let Some(index) = self
                    .current_class
                    .as_deref()
                    .and_then(|c| self.classes.get(c))
                    .and_then(|l| l.type_params.iter().position(|p| p == &name.name))
                {
                    let this_ref = self.expression_id(MirExpression::Local {
                        name: "$this".to_owned(),
                    });
                    return Some(self.expression_id(MirExpression::ClassTypeArg {
                        object: this_ref,
                        index,
                    }));
                }
                let mut args = Vec::new();
                for arg in arguments {
                    args.push(self.type_desc_expr_for_node(arg)?);
                }
                if let Some(class_key) =
                    self.resolve_type_node_class_name(ty, self.namespace_prefix.as_deref())
                {
                    let id = self.classes.get(&class_key)?.class_id;
                    return Some(self.expression_id(MirExpression::TypeDescBuild {
                        kind: 1,
                        id,
                        args,
                    }));
                }
                if let Some(id) =
                    self.resolve_type_node_interface_id(ty, self.namespace_prefix.as_deref())
                {
                    return Some(self.expression_id(MirExpression::TypeDescBuild {
                        kind: 2,
                        id,
                        args,
                    }));
                }
                None
            }
            ast::TypeNodeKind::Union(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.type_desc_expr_for_node(item)?);
                }
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 3,
                    id: 0,
                    args,
                }))
            }
            ast::TypeNodeKind::Intersection(items) => {
                let mut args = Vec::new();
                for item in items {
                    args.push(self.type_desc_expr_for_node(item)?);
                }
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 4,
                    id: 0,
                    args,
                }))
            }
            ast::TypeNodeKind::Array(inner) => {
                let arg = self.type_desc_expr_for_node(inner)?;
                Some(self.expression_id(MirExpression::TypeDescBuild {
                    kind: 5,
                    id: 0,
                    args: vec![arg],
                }))
            }
            _ => None,
        }
    }

    /// Infers a descriptor expression for a generic argument from an actual
    /// value expression's static class or primitive kind.
    pub(in crate::mir::model::lowering) fn infer_type_desc_expr(
        &mut self,
        arg: MirExprId,
    ) -> MirExprId {
        if let Some(cls_name) = self.expr_class_name(arg) {
            if let Some(id) = self.classes.get(&cls_name).map(|l| l.class_id) {
                let index = self.push_type_desc(MirTypeDesc::Class {
                    id,
                    args: Vec::new(),
                });
                return self.expression_id(MirExpression::TypeDesc(index));
            }
        }
        let code = match self.infer_expr_value_kind(arg) {
            MirValueKind::Int => 1,
            MirValueKind::Float => 3,
            MirValueKind::String => 2,
            MirValueKind::Boolean => 4,
            MirValueKind::Array => 5,
            MirValueKind::Null => 6,
            MirValueKind::Undefined => 7,
            MirValueKind::Unknown => 9,
        };
        let index = self.push_type_desc(MirTypeDesc::Primitive(code));
        self.expression_id(MirExpression::TypeDesc(index))
    }
}
