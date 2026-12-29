//! Semantic `Type` values and their closed `Type.*` subtype projections.

use std::sync::Arc;

use tsp_diagnostics::Span;
use tsp_sema::model::{SemanticMember, SemanticTypeShape};
use tsp_sema::ty::{is_assignable, is_equivalent, LiteralTypeValue, TypeId};
use tsp_syntax::ast as syntax;

use super::super::core::{HostState, NodeState};
use super::super::{
    check_arity, AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::source_file;
use crate::eval::host::{SourceFileSnapshot, TypeCheckerSnapshot};
use tsp_ir::ir::ORDERING_ENUM;

#[derive(Clone, Debug)]
enum SemanticView {
    Generic,
    Shape(SemanticTypeShape),
    Member(SemanticMember),
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct SemanticTypeData {
    snapshot: Arc<TypeCheckerSnapshot>,
    ty: TypeId,
    view: SemanticView,
}

impl SemanticTypeData {
    pub(in crate::macro_ast) fn display(&self) -> String {
        self.snapshot.model().display_type(self.ty)
    }

    fn shape(&self) -> Option<&SemanticTypeShape> {
        match &self.view {
            SemanticView::Shape(shape) => Some(shape),
            _ => None,
        }
    }

    fn member(&self) -> Option<&SemanticMember> {
        match &self.view {
            SemanticView::Member(member) => Some(member),
            _ => None,
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) const SUBTYPE_OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke_subtype),
    ..NodeOperations::UNSUPPORTED
};

pub(in crate::macro_ast) fn value(snapshot: Arc<TypeCheckerSnapshot>, ty: TypeId) -> RuntimeValue {
    let shape = snapshot.model().semantic_type_shape(ty);
    let (kind, view) = match shape {
        Some(shape) => (shape_kind(&shape), SemanticView::Shape(shape)),
        None => (AstNodeKind::Type, SemanticView::Generic),
    };
    semantic_value(snapshot, ty, kind, view)
}

fn member_value(snapshot: Arc<TypeCheckerSnapshot>, member: SemanticMember) -> RuntimeValue {
    semantic_value(
        Arc::clone(&snapshot),
        member.ty,
        AstNodeKind::TypeMember,
        SemanticView::Member(member),
    )
}

fn semantic_value(
    snapshot: Arc<TypeCheckerSnapshot>,
    ty: TypeId,
    kind: AstNodeKind,
    view: SemanticView,
) -> RuntimeValue {
    RuntimeValue::ast(AstNode::new(
        kind,
        NodeState::Host(HostState::SemanticType(SemanticTypeData {
            snapshot,
            ty,
            view,
        })),
    ))
}

fn shape_kind(shape: &SemanticTypeShape) -> AstNodeKind {
    match shape {
        SemanticTypeShape::Keyword { .. } => AstNodeKind::TypeKeyword,
        SemanticTypeShape::Literal { .. } => AstNodeKind::TypeLiteral,
        SemanticTypeShape::Class { .. } => AstNodeKind::TypeClass,
        SemanticTypeShape::Interface { .. } => AstNodeKind::TypeInterface,
        SemanticTypeShape::Enum { .. } => AstNodeKind::TypeEnum,
        SemanticTypeShape::Function { .. } => AstNodeKind::TypeFunction,
        SemanticTypeShape::Union(_) => AstNodeKind::TypeUnion,
        SemanticTypeShape::Intersection(_) => AstNodeKind::TypeIntersection,
        SemanticTypeShape::Tuple { .. } => AstNodeKind::TypeTuple,
        SemanticTypeShape::TypeParameter { .. } => AstNodeKind::TypeTypeParameter,
    }
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Host(HostState::SemanticType(data)) = &node.state else {
        return Err(node.invalid(member, "not a semantic type"));
    };
    if let Some(described) = data.member() {
        let value = match member {
            "isStatic" => RuntimeValue::Bool(described.is_static),
            "isReadonly" => RuntimeValue::Bool(described.is_readonly),
            "isOptional" => RuntimeValue::Bool(described.is_optional),
            "isMethod" => RuntimeValue::Bool(described.is_method),
            _ => return Err(node.unsupported(member)),
        };
        return Ok(value);
    }
    let shape = data
        .shape()
        .ok_or_else(|| node.invalid(member, "member has no subtype property"))?;
    let result = match (shape, member) {
        (SemanticTypeShape::Class { arguments, .. }, "typeArguments")
        | (SemanticTypeShape::Interface { arguments, .. }, "typeArguments")
        | (SemanticTypeShape::Enum { arguments, .. }, "typeArguments") => {
            type_array(&data.snapshot, arguments)
        }
        (SemanticTypeShape::Function { parameters, .. }, "parameters") => {
            type_array(&data.snapshot, parameters)
        }
        (SemanticTypeShape::Function { is_async, .. }, "isAsync") => RuntimeValue::Bool(*is_async),
        (SemanticTypeShape::Enum { is_tagged, .. }, "isTagged") => RuntimeValue::Bool(*is_tagged),
        (SemanticTypeShape::Union(members), "members")
        | (SemanticTypeShape::Intersection(members), "members") => {
            type_array(&data.snapshot, members)
        }
        (SemanticTypeShape::Tuple { is_readonly, .. }, "isReadonly") => {
            RuntimeValue::Bool(*is_readonly)
        }
        (SemanticTypeShape::Tuple { elements, .. }, "elements") => {
            type_array(&data.snapshot, elements)
        }
        _ => return Err(node.unsupported(member)),
    };
    Ok(result)
}

fn invoke_subtype(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    if matches!(member, "toString" | "equals" | "compareTo") {
        return invoke(node, receiver, member, args);
    }
    let operation = node.operation(member);
    let arity = match member {
        "getName" | "getValue" | "getDeclaration" | "getBaseType" | "getInterfaces"
        | "getMembers" | "getBaseInterfaces" | "getReturnType" | "getConstraint"
        | "getAccessModifier" | "getType" => 0,
        "getMember" => 1,
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, arity, arity)?;
    let NodeState::Host(HostState::SemanticType(data)) = &node.state else {
        return Err(node.invalid(member, "not a semantic type"));
    };
    let snapshot = &data.snapshot;
    if let Some(described) = data.member() {
        let result = match member {
            "getName" => RuntimeValue::String(described.name.clone()),
            "getType" => value(Arc::clone(snapshot), described.ty),
            "getAccessModifier" => RuntimeValue::Int(access_modifier(described.access)),
            "getDeclaration" => member_declaration_value(snapshot, described),
            _ => return Err(node.unsupported(member)),
        };
        return Ok(result);
    }
    let result = match (data.shape(), member) {
        (Some(SemanticTypeShape::Keyword { name }), "getName") => {
            RuntimeValue::String(name.clone())
        }
        (Some(SemanticTypeShape::Literal { value }), "getValue") => literal_value(value),
        (Some(SemanticTypeShape::TypeParameter { name, .. }), "getName") => {
            RuntimeValue::String(name.clone())
        }
        (Some(SemanticTypeShape::TypeParameter { constraint, .. }), "getConstraint") => constraint
            .map_or(RuntimeValue::Undefined, |ty| {
                value(Arc::clone(snapshot), ty)
            }),
        (Some(shape @ SemanticTypeShape::Class { symbol, .. }), "getDeclaration")
        | (Some(shape @ SemanticTypeShape::Interface { symbol, .. }), "getDeclaration")
        | (Some(shape @ SemanticTypeShape::Enum { symbol, .. }), "getDeclaration") => {
            declaration_value(snapshot, shape_kind(shape), *symbol)
        }
        (Some(SemanticTypeShape::Class { base, .. }), "getBaseType") => base
            .map_or(RuntimeValue::Undefined, |ty| {
                value(Arc::clone(snapshot), ty)
            }),
        (Some(SemanticTypeShape::Class { interfaces, .. }), "getInterfaces") => {
            type_array(snapshot, interfaces)
        }
        (Some(SemanticTypeShape::Interface { bases, .. }), "getBaseInterfaces") => {
            type_array(snapshot, bases)
        }
        (
            Some(SemanticTypeShape::Class { .. } | SemanticTypeShape::Interface { .. }),
            "getMembers",
        ) => member_array(snapshot, data.ty),
        (
            Some(SemanticTypeShape::Class { .. } | SemanticTypeShape::Interface { .. }),
            "getMember",
        ) => {
            let RuntimeValue::String(name) = &args[0] else {
                return Err(AstError::invalid(&operation, "expected String"));
            };
            snapshot
                .model()
                .semantic_member_of_type(data.ty, name)
                .map_or(RuntimeValue::Undefined, |member| {
                    member_value(Arc::clone(snapshot), member)
                })
        }
        (Some(SemanticTypeShape::Function { return_type, .. }), "getReturnType") => {
            value(Arc::clone(snapshot), *return_type)
        }
        _ => return Err(node.unsupported(member)),
    };
    Ok(result)
}

fn access_modifier(access: syntax::AccessModifier) -> i64 {
    match access {
        syntax::AccessModifier::Public => 0,
        syntax::AccessModifier::Protected => 1,
        syntax::AccessModifier::Private => 2,
    }
}

fn literal_value(value: &LiteralTypeValue) -> RuntimeValue {
    match value {
        LiteralTypeValue::Int(value) => RuntimeValue::Int(*value),
        LiteralTypeValue::FloatBits(bits) => RuntimeValue::Float(f64::from_bits(*bits)),
        LiteralTypeValue::String(value) => RuntimeValue::String(value.clone()),
        LiteralTypeValue::Bool(value) => RuntimeValue::Bool(*value),
    }
}

fn type_array(snapshot: &Arc<TypeCheckerSnapshot>, types: &[TypeId]) -> RuntimeValue {
    RuntimeValue::array(
        types
            .iter()
            .map(|ty| value(Arc::clone(snapshot), *ty))
            .collect(),
    )
}

fn member_array(snapshot: &Arc<TypeCheckerSnapshot>, ty: TypeId) -> RuntimeValue {
    RuntimeValue::array(
        snapshot
            .model()
            .semantic_members_of_type(ty)
            .into_iter()
            .map(|member| member_value(Arc::clone(snapshot), member))
            .collect(),
    )
}

fn declaration_value(
    snapshot: &TypeCheckerSnapshot,
    _kind: AstNodeKind,
    symbol: tsp_sema::SymbolId,
) -> RuntimeValue {
    let span = snapshot.model().symbols().symbol(symbol).decl_span;
    let Some(module) = snapshot.model().analysis().module_for_source(span.source) else {
        return RuntimeValue::Undefined;
    };
    let loaded = snapshot.model().modules().module(module);
    let source = SourceFileSnapshot::new(
        snapshot.model().sources().get(loaded.source_id).clone(),
        loaded.ast.clone(),
    )
    .with_module(module);
    source_file::item_value_for_span(&source, span).unwrap_or(RuntimeValue::Undefined)
}

fn member_declaration_value(
    snapshot: &TypeCheckerSnapshot,
    member: &SemanticMember,
) -> RuntimeValue {
    let Some(symbol) = member.symbol else {
        return RuntimeValue::Undefined;
    };
    let span = snapshot.model().symbols().symbol(symbol).decl_span;
    let Some(module) = snapshot.model().analysis().module_for_source(span.source) else {
        return RuntimeValue::Undefined;
    };
    let loaded = snapshot.model().modules().module(module);
    let source = snapshot.model().sources().get(loaded.source_id);
    let kind = loaded.ast.items.iter().find_map(|item| {
        let syntax::ModuleItem::Statement(statement) = item else {
            return None;
        };
        let syntax::StmtKind::Decl(declaration) = &statement.kind else {
            return None;
        };
        match declaration.as_ref() {
            syntax::Declaration::Class(class) => class.members.iter().find_map(|member| {
                let declaration = class_member_span(member);
                span_contains(declaration, span).then(|| (class_member_kind(member), declaration))
            }),
            syntax::Declaration::Interface(interface) => {
                interface.members.iter().find_map(|member| {
                    let declaration = interface_member_span(member);
                    span_contains(declaration, span)
                        .then(|| (interface_member_kind(member), declaration))
                })
            }
            syntax::Declaration::Enum(enumeration) => match &enumeration.body {
                syntax::EnumBody::Constant(members) => members
                    .iter()
                    .find(|member| span_contains(member.span, span))
                    .map(|member| (AstNodeKind::EnumMember, member.span)),
                syntax::EnumBody::Tagged(members) => members
                    .iter()
                    .find(|member| span_contains(member.span, span))
                    .map(|member| (AstNodeKind::EnumMember, member.span)),
            },
            _ => None,
        }
    });
    let Some((kind, declaration)) = kind else {
        return RuntimeValue::Undefined;
    };
    RuntimeValue::ast(AstNode::bridged_in_module(
        kind,
        source.slice(declaration).to_owned(),
        declaration,
        source,
        Some(module),
    ))
}

fn span_contains(outer: Span, inner: Span) -> bool {
    outer.source == inner.source && outer.start <= inner.start && inner.end <= outer.end
}

fn class_member_span(member: &syntax::ClassMember) -> Span {
    match member {
        syntax::ClassMember::Field { span, .. }
        | syntax::ClassMember::Method { span, .. }
        | syntax::ClassMember::Getter { span, .. }
        | syntax::ClassMember::Setter { span, .. }
        | syntax::ClassMember::Constructor { span, .. }
        | syntax::ClassMember::StaticBlock { span, .. } => *span,
    }
}

fn class_member_kind(member: &syntax::ClassMember) -> AstNodeKind {
    match member {
        syntax::ClassMember::Field { .. } => AstNodeKind::ClassFieldDeclaration,
        syntax::ClassMember::Method { .. } => AstNodeKind::ClassMethodDeclaration,
        syntax::ClassMember::Getter { .. } => AstNodeKind::ClassGetterDeclaration,
        syntax::ClassMember::Setter { .. } => AstNodeKind::ClassSetterDeclaration,
        syntax::ClassMember::Constructor { .. } => AstNodeKind::ClassConstructorDeclaration,
        syntax::ClassMember::StaticBlock { .. } => AstNodeKind::StaticBlockDeclaration,
    }
}

fn interface_member_span(member: &syntax::InterfaceMember) -> Span {
    match member {
        syntax::InterfaceMember::Field { span, .. }
        | syntax::InterfaceMember::Method { span, .. }
        | syntax::InterfaceMember::Getter { span, .. }
        | syntax::InterfaceMember::Setter { span, .. }
        | syntax::InterfaceMember::CallSignature { span, .. }
        | syntax::InterfaceMember::ConstructSignature { span, .. } => *span,
    }
}

fn interface_member_kind(member: &syntax::InterfaceMember) -> AstNodeKind {
    match member {
        syntax::InterfaceMember::Field { .. } => AstNodeKind::InterfaceFieldDeclaration,
        syntax::InterfaceMember::Method { .. } => AstNodeKind::InterfaceMethodDeclaration,
        syntax::InterfaceMember::Getter { .. } => AstNodeKind::InterfaceGetterDeclaration,
        syntax::InterfaceMember::Setter { .. } => AstNodeKind::InterfaceSetterDeclaration,
        syntax::InterfaceMember::CallSignature { .. } => AstNodeKind::InterfaceCallSignature,
        syntax::InterfaceMember::ConstructSignature { .. } => {
            AstNodeKind::InterfaceConstructSignature
        }
    }
}

fn invoke(
    node: &mut AstNode,
    runtime_receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    if !matches!(member, "toString" | "equals" | "compareTo") {
        return Err(AstError::unsupported(operation));
    }
    let expected = usize::from(member != "toString");
    check_arity(&operation, args, expected, expected)?;
    let NodeState::Host(HostState::SemanticType(receiver)) = &node.state else {
        return Err(node.invalid(member, "not a semantic type"));
    };
    if member == "toString" {
        return Ok(RuntimeValue::String(receiver.display()));
    }
    let same_node = runtime_receiver
        .ast_handle()
        .zip(args[0].ast_handle())
        .is_some_and(|(receiver, operand)| std::rc::Rc::ptr_eq(&receiver, &operand));
    let operand_node = if same_node {
        node.clone()
    } else {
        match args[0].ast_node() {
            Some(operand) => operand,
            None => return Err(AstError::invalid(&operation, "expected Type")),
        }
    };
    let NodeState::Host(HostState::SemanticType(operand)) = &operand_node.state else {
        return Err(AstError::invalid(&operation, "expected Type"));
    };
    if operand_node.kind() == AstNodeKind::TypeMember
        || receiver
            .snapshot
            .model()
            .semantic_type_shape(receiver.ty)
            .is_none()
            && node.kind() != AstNodeKind::Type
    {
        return Err(AstError::invalid(&operation, "expected Type"));
    }
    if !receiver.snapshot.same_model(&operand.snapshot) {
        return Err(AstError::invalid(
            operation,
            "types belong to different semantic snapshots",
        ));
    }
    let model = receiver.snapshot.model();
    if member == "equals" {
        return Ok(RuntimeValue::Bool(is_equivalent(
            model.types(),
            receiver.ty,
            operand.ty,
        )));
    }
    let variant = match (
        is_assignable(model.world(), receiver.ty, operand.ty),
        is_assignable(model.world(), operand.ty, receiver.ty),
    ) {
        (true, true) => 1,
        (true, false) => 0,
        (false, true) => 2,
        (false, false) => 3,
    };
    Ok(RuntimeValue::Enum {
        enum_id: ORDERING_ENUM,
        variant,
        payload: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsp_ir::ir::ORDERING_ENUM;
    use tsp_sema::SemanticModel;

    fn variant(left: &RuntimeValue, member: &str, right: &RuntimeValue) -> RuntimeValue {
        let handle = left.ast_handle().unwrap();
        let result = handle
            .borrow_mut()
            .call(left, member, std::slice::from_ref(right))
            .unwrap();
        result
    }

    #[test]
    fn equality_and_ordering_use_type_equivalence_and_subtyping() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/semantic-type-unit.tsp",
            "function narrow(): Int { return 0 }\nfunction wide(): Int | String { return 0 }\nfunction text(): String { return \"\" }\n",
        ));
        let entry = model.modules().entry;
        let narrow_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "narrow")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("narrow function type");
        let wide_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "wide")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("wide function type");
        let different_type = model
            .symbols()
            .iter_symbols()
            .find(|symbol| symbol.name == "text")
            .and_then(|symbol| model.type_of_symbol(symbol.id))
            .expect("text function type");
        let snapshot = Arc::new(TypeCheckerSnapshot::new(model, entry));
        let narrow = value(Arc::clone(&snapshot), narrow_type);
        let narrow_again = value(Arc::clone(&snapshot), narrow_type);
        let wide = value(Arc::clone(&snapshot), wide_type);
        let different = value(snapshot, different_type);

        assert_eq!(
            variant(&narrow, "equals", &narrow_again),
            RuntimeValue::Bool(true)
        );
        assert_eq!(variant(&narrow, "equals", &wide), RuntimeValue::Bool(false));
        for (left, right, expected) in [
            (&narrow, &wide, 0),
            (&wide, &narrow, 2),
            (&narrow, &different, 3),
        ] {
            assert_eq!(
                variant(left, "compareTo", right),
                RuntimeValue::Enum {
                    enum_id: ORDERING_ENUM,
                    variant: expected,
                    payload: Vec::new(),
                }
            );
        }
    }

    #[test]
    fn synthesized_member_declarations_are_absent_optionals() {
        let model = Arc::new(SemanticModel::analyze_file(
            "/semantic-member-unit.tsp",
            "class Box {}",
        ));
        let snapshot = Arc::new(TypeCheckerSnapshot::new(
            Arc::clone(&model),
            model.modules().entry,
        ));
        let member = member_value(
            snapshot.clone(),
            SemanticMember {
                symbol: None,
                name: "synthetic".into(),
                ty: TypeId::UNKNOWN,
                access: syntax::AccessModifier::Public,
                is_static: false,
                is_readonly: false,
                is_optional: false,
                is_method: false,
            },
        );
        let declaration = member
            .ast_handle()
            .unwrap()
            .borrow_mut()
            .call(&member, "getDeclaration", &[])
            .unwrap();
        assert_eq!(declaration, RuntimeValue::Undefined);
    }
}
