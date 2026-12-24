//! Macros: semantic.

use super::*;

pub(super) fn parameter_accepts_node_syntax(
    world: &World,
    module: usize,
    type_node: &TypeNode,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_accepts_node_syntax(world, module, inner)
        }
        TypeNodeKind::Array(element) => parameter_accepts_node_syntax(world, module, element),
        TypeNodeKind::Named { name, .. } => {
            if let Some(canonical) = world.modules[module].types.resolve(type_node) {
                return crate::ast::is_ast_node_type_name(canonical)
                    || canonical == "Node"
                    || canonical == "ReadonlyNode";
            }
            crate::ast::is_ast_node_type_name(&name.name)
                || name.name == "Node"
                || name.name == "ReadonlyNode"
        }
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .last()
            .is_some_and(|segment| crate::ast::is_ast_node_type_name(&segment.name)),
        _ => false,
    }
}

pub(super) fn parameter_accepts_node_array_syntax(
    world: &World,
    module: usize,
    type_node: &TypeNode,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_accepts_node_array_syntax(world, module, inner)
        }
        TypeNodeKind::Array(element) => parameter_accepts_node_syntax(world, module, element),
        TypeNodeKind::Named { name, arguments } => {
            if matches!(name.name.as_str(), "Array" | "ReadonlyArray") {
                return arguments
                    .first()
                    .is_some_and(|element| parameter_accepts_node_syntax(world, module, element));
            }
            false
        }
        _ => false,
    }
}

pub(super) fn semantic_std_canonical(name: &str) -> SemanticCanonical {
    match name {
        "never" => SemanticCanonical::Never,
        "unknown" => SemanticCanonical::Unknown,
        "void" => SemanticCanonical::Void,
        "null" => SemanticCanonical::Null,
        "undefined" => SemanticCanonical::Undefined,
        "Int" => SemanticCanonical::Int,
        "String" => SemanticCanonical::String,
        "Boolean" => SemanticCanonical::Boolean,
        "Float" => SemanticCanonical::Float,
        "Symbol" => SemanticCanonical::Symbol,
        "Object" => SemanticCanonical::Object,
        other => SemanticCanonical::Named(other.to_owned(), Vec::new()),
    }
}

pub(super) fn semantic_hierarchy(
    world: &World,
    module: usize,
) -> std::rc::Rc<HashMap<String, Vec<String>>> {
    let mut map = HashMap::new();
    if let Some(module_info) = world.modules.get(module) {
        semantic_collect_hierarchy(&module_info.source_file.statements, &mut map);
    }
    std::rc::Rc::new(map)
}

pub(super) fn semantic_collect_hierarchy(
    statements: &[Statement],
    map: &mut HashMap<String, Vec<String>>,
) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    semantic_collect_hierarchy(std::slice::from_ref(inner), map)
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => semantic_collect_hierarchy(&namespace.body, map),
            StatementKind::Class(class) => {
                let mut bases = Vec::new();
                if let Some(ClassHeritage::Type(ty)) = &class.extends {
                    if let Some(name) = semantic_type_node_name(ty) {
                        bases.push(name);
                    }
                }
                for ty in &class.implements {
                    if let Some(name) = semantic_type_node_name(ty) {
                        bases.push(name);
                    }
                }
                map.insert(class.name.name.clone(), bases);
            }
            StatementKind::Interface(interface) => {
                let bases = interface
                    .extends
                    .iter()
                    .filter_map(semantic_type_node_name)
                    .collect();
                map.insert(interface.name.name.clone(), bases);
            }
            _ => {}
        }
    }
}

pub(super) fn semantic_type_node_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => {
            name.segments.last().map(|segment| segment.name.clone())
        }
        TypeNodeKind::Parenthesized(inner) => semantic_type_node_name(inner),
        _ => None,
    }
}

pub(super) fn semantic_hierarchy_contains(
    hierarchy: &HashMap<String, Vec<String>>,
    source: &str,
    target: &str,
) -> bool {
    let mut stack = vec![source.to_owned()];
    let mut seen = HashSet::new();
    while let Some(name) = stack.pop() {
        if name == target {
            return true;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(bases) = hierarchy.get(&name) {
            stack.extend(bases.iter().cloned());
        }
    }
    false
}

pub(super) fn semantic_type_alias_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a TypeAliasDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_alias_in(&module_info.source_file.statements, name)
}

pub(super) fn semantic_find_alias_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a TypeAliasDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::TypeAlias(alias) if alias.name.name == name => return Some(alias),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_alias_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_alias_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_canonical_from_type_node(
    world: &World,
    module: usize,
    type_node: &TypeNode,
    visiting: &mut HashSet<String>,
) -> SemanticCanonical {
    match &type_node.kind {
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            semantic_canonical_from_type_node(world, module, inner, visiting)
        }
        TypeNodeKind::Optional(inner) => {
            let inner = semantic_canonical_from_type_node(world, module, inner, visiting);
            normalize_semantic_union(vec![inner, SemanticCanonical::Undefined])
        }
        TypeNodeKind::Array(element) => SemanticCanonical::Named(
            "Array".to_owned(),
            vec![semantic_canonical_from_type_node(
                world, module, element, visiting,
            )],
        ),
        TypeNodeKind::Tuple(elements) => SemanticCanonical::Tuple(
            elements
                .iter()
                .map(|element| semantic_canonical_from_type_node(world, module, element, visiting))
                .collect(),
        ),
        TypeNodeKind::Union(members) => normalize_semantic_union(
            members
                .iter()
                .map(|member| semantic_canonical_from_type_node(world, module, member, visiting))
                .collect(),
        ),
        TypeNodeKind::Intersection(members) => normalize_semantic_intersection(
            members
                .iter()
                .map(|member| semantic_canonical_from_type_node(world, module, member, visiting))
                .collect(),
        ),
        TypeNodeKind::Literal(_) => SemanticCanonical::Literal(type_node_display_name(type_node)),
        TypeNodeKind::TypeQuery(_) | TypeNodeKind::Infer { .. } | TypeNodeKind::Wildcard => {
            SemanticCanonical::Unknown
        }
        TypeNodeKind::Function(function) => {
            let parameters = function
                .parameters
                .iter()
                .map(|parameter| {
                    semantic_canonical_from_type_node(world, module, &parameter.type_node, visiting)
                })
                .collect();
            let return_type =
                semantic_canonical_from_type_node(world, module, &function.type_node, visiting);
            SemanticCanonical::Function(parameters, Box::new(return_type))
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            let name = semantic_type_node_name(type_node).unwrap_or_else(|| "unknown".to_owned());
            let resolved = world
                .modules
                .get(module)
                .and_then(|module_info| module_info.types.resolve(type_node))
                .map(str::to_owned);
            let canonical_name = resolved.clone().unwrap_or_else(|| name.clone());
            if let Some(alias) = semantic_type_alias_declaration(world, module, &name) {
                if visiting.insert(name.clone()) {
                    let expanded = alias
                        .alias_type()
                        .map_or(SemanticCanonical::Unknown, |body| {
                            semantic_canonical_from_type_node(world, module, body, visiting)
                        });
                    visiting.remove(&name);
                    return expanded;
                }
            }
            if resolved.is_none() {
                if let Some(alias) = semantic_type_alias_declaration(world, module, &name) {
                    if visiting.insert(name.clone()) {
                        let expanded = alias
                            .alias_type()
                            .map_or(SemanticCanonical::Unknown, |body| {
                                semantic_canonical_from_type_node(world, module, body, visiting)
                            });
                        visiting.remove(&name);
                        return expanded;
                    }
                }
            }
            let args = arguments
                .iter()
                .map(|argument| {
                    semantic_canonical_from_type_node(world, module, argument, visiting)
                })
                .collect::<Vec<_>>();
            match canonical_name.as_str() {
                "Int" | "String" | "Boolean" | "Float" | "Symbol" | "Object" | "unknown"
                | "never" | "void" | "null" | "undefined"
                    if args.is_empty() =>
                {
                    semantic_std_canonical(&canonical_name)
                }
                "Array" | "ReadonlyArray" if args.len() == 1 => {
                    SemanticCanonical::Named("Array".to_owned(), args)
                }
                other => SemanticCanonical::Named(other.to_owned(), args),
            }
        }
        _ => SemanticCanonical::Other(type_node_display_name(type_node)),
    }
}

pub(super) fn normalize_semantic_union(mut members: Vec<SemanticCanonical>) -> SemanticCanonical {
    if members
        .iter()
        .any(|member| matches!(member, SemanticCanonical::Unknown))
    {
        return SemanticCanonical::Unknown;
    }
    members.retain(|member| !matches!(member, SemanticCanonical::Never));
    members.sort();
    members.dedup();
    if members.is_empty() {
        return SemanticCanonical::Never;
    }
    if members.len() == 1 {
        return members.remove(0);
    }
    SemanticCanonical::Union(members)
}

pub(super) fn normalize_semantic_intersection(
    mut members: Vec<SemanticCanonical>,
) -> SemanticCanonical {
    if members
        .iter()
        .any(|member| matches!(member, SemanticCanonical::Never))
    {
        return SemanticCanonical::Never;
    }
    members.retain(|member| !matches!(member, SemanticCanonical::Unknown));
    members.sort();
    members.dedup();
    if members.is_empty() {
        return SemanticCanonical::Unknown;
    }
    if members.len() == 1 {
        return members.remove(0);
    }
    SemanticCanonical::Intersection(members)
}

pub(super) fn semantic_canonical_is_subtype(
    source: &SemanticCanonical,
    target: &SemanticCanonical,
    hierarchy: &HashMap<String, Vec<String>>,
) -> bool {
    if source == target {
        return true;
    }
    if matches!(source, SemanticCanonical::Never) || matches!(target, SemanticCanonical::Unknown) {
        return true;
    }
    match target {
        SemanticCanonical::Union(members) => {
            return members
                .iter()
                .any(|member| semantic_canonical_is_subtype(source, member, hierarchy));
        }
        SemanticCanonical::Intersection(members) => {
            return members
                .iter()
                .all(|member| semantic_canonical_is_subtype(source, member, hierarchy));
        }
        _ => {}
    }
    match source {
        SemanticCanonical::Union(members) => {
            return members
                .iter()
                .all(|member| semantic_canonical_is_subtype(member, target, hierarchy));
        }
        SemanticCanonical::Intersection(members)
            if members
                .iter()
                .any(|member| semantic_canonical_is_subtype(member, target, hierarchy)) =>
        {
            return true;
        }
        _ => {}
    }
    match (source, target) {
        (SemanticCanonical::Literal(display), SemanticCanonical::String)
            if display.starts_with('"') || display.starts_with('\'') =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Int)
            if display
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '-') =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Boolean)
            if display == "true" || display == "false" =>
        {
            true
        }
        (SemanticCanonical::Literal(display), SemanticCanonical::Float)
            if display.ends_with('n') =>
        {
            true
        }
        (
            SemanticCanonical::Named(source_name, source_args),
            SemanticCanonical::Named(target_name, target_args),
        ) => {
            semantic_hierarchy_contains(hierarchy, source_name, target_name)
                || (source_name == target_name
                    && source_args.len() == target_args.len()
                    && source_args
                        .iter()
                        .zip(target_args.iter())
                        .all(|(source, target)| {
                            semantic_canonical_is_subtype(source, target, hierarchy)
                        }))
        }
        (SemanticCanonical::Named(_, _), SemanticCanonical::Object)
        | (SemanticCanonical::Tuple(_), SemanticCanonical::Object) => true,
        _ => false,
    }
}

pub(super) fn semantic_ordering(
    left: &SemanticTypeValue,
    right: &SemanticTypeValue,
) -> &'static str {
    let left_data = left.data.borrow();
    let right_data = right.data.borrow();
    let left_canonical = left_data
        .canonical
        .clone()
        .unwrap_or_else(|| SemanticCanonical::Named(left.display.clone(), Vec::new()));
    let right_canonical = right_data
        .canonical
        .clone()
        .unwrap_or_else(|| SemanticCanonical::Named(right.display.clone(), Vec::new()));
    if left_canonical == right_canonical {
        return "Ordering.Equal";
    }
    let hierarchy = if left_data.hierarchy.is_empty() {
        &right_data.hierarchy
    } else {
        &left_data.hierarchy
    };
    if semantic_canonical_is_subtype(&left_canonical, &right_canonical, hierarchy) {
        "Ordering.Less"
    } else if semantic_canonical_is_subtype(&right_canonical, &left_canonical, hierarchy) {
        "Ordering.Greater"
    } else {
        "Ordering.Unordered"
    }
}

pub(super) fn semantic_values_equal_values(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::SemanticObject(a), MacroValue::SemanticObject(b)) => {
            let left_data = a.data.borrow();
            let right_data = b.data.borrow();
            let left_canonical = left_data
                .canonical
                .clone()
                .unwrap_or_else(|| SemanticCanonical::Named(a.display.clone(), Vec::new()));
            let right_canonical = right_data
                .canonical
                .clone()
                .unwrap_or_else(|| SemanticCanonical::Named(b.display.clone(), Vec::new()));
            left_canonical == right_canonical
        }
        _ => false,
    }
}

pub(super) fn semantic_value_canonical(value: &MacroValue) -> Option<SemanticCanonical> {
    match value {
        MacroValue::SemanticObject(object) => {
            Some(
                object.data.borrow().canonical.clone().unwrap_or_else(|| {
                    SemanticCanonical::Named(object.display.clone(), Vec::new())
                }),
            )
        }
        _ => None,
    }
}

pub(super) fn semantic_type_values_compare(
    left: &MacroValue,
    right: &MacroValue,
) -> Option<&'static str> {
    match (left, right) {
        (MacroValue::SemanticObject(a), MacroValue::SemanticObject(b)) => {
            Some(semantic_ordering(a, b))
        }
        _ => None,
    }
}

pub(super) fn semantic_hierarchy_for(
    world: &World,
    module: usize,
) -> std::rc::Rc<HashMap<String, Vec<String>>> {
    semantic_hierarchy(world, module)
}

pub(super) fn make_semantic_type(
    kind: &'static str,
    display: String,
    canonical: SemanticCanonical,
    module: usize,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
    data: SemanticTypeData,
) -> MacroValue {
    let mut data = data;
    data.canonical = Some(canonical);
    data.hierarchy = hierarchy.clone();
    let _ = module;
    MacroValue::SemanticObject(std::rc::Rc::new(SemanticTypeValue {
        kind,
        display,
        data: std::rc::Rc::new(std::cell::RefCell::new(data)),
    }))
}

pub(super) fn semantic_type_for_type_node(
    world: &World,
    module: usize,
    type_node: &TypeNode,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let canonical =
        semantic_canonical_from_type_node(world, module, type_node, &mut HashSet::new());
    let display = type_node_display_name(type_node);
    let kind = match &canonical {
        SemanticCanonical::Never
        | SemanticCanonical::Unknown
        | SemanticCanonical::Void
        | SemanticCanonical::Null
        | SemanticCanonical::Undefined => "Keyword",
        SemanticCanonical::Literal(_) => "Literal",
        SemanticCanonical::Union(_) => "Union",
        SemanticCanonical::Intersection(_) => "Intersection",
        SemanticCanonical::Tuple(_) => "Tuple",
        SemanticCanonical::Function(_, _) => "Function",
        SemanticCanonical::Int
        | SemanticCanonical::String
        | SemanticCanonical::Boolean
        | SemanticCanonical::Float
        | SemanticCanonical::Object => "Class",
        SemanticCanonical::Named(name, _) => {
            if semantic_class_declaration(world, module, name).is_some() {
                "Class"
            } else if semantic_interface_declaration(world, module, name).is_some() {
                "Interface"
            } else if semantic_enum_declaration(world, module, name).is_some() {
                "Enum"
            } else {
                "Class"
            }
        }
        _ => "Class",
    };
    make_semantic_type(
        kind,
        display,
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: semantic_type_node_name(type_node),
            ..Default::default()
        },
    )
}

pub(super) fn semantic_class_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a ClassDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_class_in(&module_info.source_file.statements, name)
}

pub(super) fn semantic_find_class_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a ClassDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => return Some(class),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_class_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_class_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_interface_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a InterfaceDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_interface_in(&module_info.source_file.statements, name)
}

pub(super) fn semantic_find_interface_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a InterfaceDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Interface(interface) if interface.name.name == name => {
                return Some(interface)
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_interface_in(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_interface_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_enum_declaration<'a>(
    world: &'a World,
    module: usize,
    name: &str,
) -> Option<&'a EnumDeclaration> {
    let module_info = world.modules.get(module)?;
    semantic_find_enum_in(&module_info.source_file.statements, name)
}

pub(super) fn semantic_find_enum_in<'a>(
    statements: &'a [Statement],
    name: &str,
) -> Option<&'a EnumDeclaration> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Enum(declaration) if declaration.name.name == name => {
                return Some(declaration)
            }
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) = semantic_find_enum_in(std::slice::from_ref(inner), name) {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_enum_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_member_type_from_class(
    world: &World,
    module: usize,
    member: &ClassMember,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> Option<(String, MacroValue, bool, bool, bool, bool, u8)> {
    let access = |modifiers: &MemberModifiers| match modifiers.access {
        Some(AccessModifier::Private) => 3,
        Some(AccessModifier::Protected) => 2,
        Some(AccessModifier::Public) => 1,
        None => 1,
    };
    match &member.kind {
        ClassMemberKind::Field(field) => {
            let name = field.name.as_identifier().map(|id| id.name.clone())?;
            let ty = if let Some(type_node) = &field.type_node {
                semantic_type_for_type_node(world, module, type_node, hierarchy)
            } else if let Some(initializer) = &field.initializer {
                semantic_type_for_expression(world, module, initializer, hierarchy)
            } else {
                semantic_unknown_type(module, hierarchy)
            };
            Some((
                name,
                ty,
                field.modifiers.is_static,
                field.modifiers.is_readonly,
                field.optional,
                false,
                access(&field.modifiers),
            ))
        }
        ClassMemberKind::Method(method) => {
            let name = method.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_function_type(
                world,
                module,
                &method.parameters,
                method.return_type.as_ref(),
                method.is_async,
                hierarchy,
            );
            Some((
                name,
                ty,
                method.modifiers.is_static,
                false,
                false,
                true,
                access(&method.modifiers),
            ))
        }
        ClassMemberKind::Getter(getter) => {
            let name = getter.name.as_identifier().map(|id| id.name.clone())?;
            let ty = getter.return_type.as_ref().map_or_else(
                || semantic_unknown_type(module, hierarchy),
                |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
            );
            Some((
                name,
                ty,
                getter.modifiers.is_static,
                false,
                false,
                false,
                access(&getter.modifiers),
            ))
        }
        ClassMemberKind::Setter(setter) => {
            let name = setter.name.as_identifier().map(|id| id.name.clone())?;
            let ty = setter
                .parameters
                .first()
                .and_then(|p| p.type_node.as_ref())
                .map_or_else(
                    || semantic_unknown_type(module, hierarchy),
                    |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
                );
            Some((
                name,
                ty,
                setter.modifiers.is_static,
                false,
                false,
                false,
                access(&setter.modifiers),
            ))
        }
        _ => None,
    }
}

pub(super) fn semantic_member_type_from_interface(
    world: &World,
    module: usize,
    member: &InterfaceMember,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> Option<(String, MacroValue, bool, bool, bool, bool, u8)> {
    match &member.kind {
        InterfaceMemberKind::Field(field) => {
            let name = field.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_type_for_type_node(world, module, &field.type_node, hierarchy);
            Some((
                name,
                ty,
                field.modifiers.is_static,
                field.modifiers.is_readonly,
                field.optional,
                false,
                1,
            ))
        }
        InterfaceMemberKind::Method(method) => {
            let name = method.name.as_identifier().map(|id| id.name.clone())?;
            let ty = semantic_function_type(
                world,
                module,
                &method.parameters,
                method.return_type.as_ref(),
                method.is_async,
                hierarchy,
            );
            Some((name, ty, false, false, method.optional, true, 1))
        }
        _ => None,
    }
}

pub(super) fn semantic_function_type(
    world: &World,
    module: usize,
    parameters: &[Parameter],
    return_type: Option<&TypeNode>,
    is_async: bool,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let parameter_values = parameters
        .iter()
        .map(|parameter| {
            parameter.type_node.as_ref().map_or_else(
                || semantic_unknown_type(module, hierarchy),
                |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
            )
        })
        .collect::<Vec<_>>();
    let return_value = return_type.map_or_else(
        || semantic_unknown_type(module, hierarchy),
        |ty| semantic_type_for_type_node(world, module, ty, hierarchy),
    );
    let parameter_canonicals = parameter_values
        .iter()
        .filter_map(semantic_value_canonical)
        .collect::<Vec<_>>();
    let return_canonical =
        semantic_value_canonical(&return_value).unwrap_or(SemanticCanonical::Unknown);
    let canonical = SemanticCanonical::Function(parameter_canonicals, Box::new(return_canonical));
    let parameters = parameter_values
        .iter()
        .filter_map(|value| match value {
            MacroValue::SemanticObject(object) => Some(object.clone()),
            _ => None,
        })
        .collect();
    let return_ty = match return_value {
        MacroValue::SemanticObject(object) => Some(object),
        _ => None,
    };
    make_semantic_type(
        "Function",
        "Function".to_owned(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            is_async,
            parameters,
            return_type: return_ty,
            ..Default::default()
        },
    )
}

pub(super) fn semantic_unknown_type(
    module: usize,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    make_semantic_type(
        "Keyword",
        "unknown".to_owned(),
        SemanticCanonical::Unknown,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some("unknown".to_owned()),
            ..Default::default()
        },
    )
}

pub(super) fn semantic_type_for_class(
    world: &World,
    module: usize,
    class: &ClassDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let members = class
        .members
        .iter()
        .filter_map(|member| {
            let (name, ty, is_static, is_readonly, is_optional, is_method, access) =
                semantic_member_type_from_class(world, module, member, hierarchy)?;
            let canonical = semantic_value_canonical(&ty).unwrap_or(SemanticCanonical::Unknown);
            Some(SemanticMember {
                name,
                ty: std::rc::Rc::new(SemanticTypeValue {
                    kind: "Type",
                    display: "Type".to_owned(),
                    data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData {
                        canonical: Some(canonical),
                        hierarchy: hierarchy.clone(),
                        ..Default::default()
                    })),
                }),
                is_static,
                is_readonly,
                is_optional,
                is_method,
                access,
                declaration: Some(MacroNode::ClassMember(member.clone())),
            })
        })
        .collect::<Vec<_>>();
    let _ = members;
    let canonical = SemanticCanonical::Named(class.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: class.span,
        kind: StatementKind::Class(class.clone()),
    }));
    make_semantic_type(
        "Class",
        class.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(class.name.name.clone()),
            declaration: Some(node),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

pub(super) fn semantic_type_for_interface(
    world: &World,
    module: usize,
    interface: &InterfaceDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let _ = (world, interface, hierarchy);
    let canonical = SemanticCanonical::Named(interface.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: interface.span,
        kind: StatementKind::Interface(interface.clone()),
    }));
    make_semantic_type(
        "Interface",
        interface.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(interface.name.name.clone()),
            declaration: Some(node),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

pub(super) fn semantic_type_for_enum(
    module: usize,
    declaration: &EnumDeclaration,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let canonical = SemanticCanonical::Named(declaration.name.name.clone(), Vec::new());
    let node = MacroNode::Statement(Box::new(Statement {
        span: declaration.span,
        kind: StatementKind::Enum(declaration.clone()),
    }));
    make_semantic_type(
        "Enum",
        declaration.name.name.clone(),
        canonical,
        module,
        hierarchy,
        SemanticTypeData {
            name: Some(declaration.name.name.clone()),
            declaration: Some(node),
            is_tagged: declaration
                .members
                .iter()
                .any(|member| member.fields.is_some()),
            hierarchy: hierarchy.clone(),
            ..Default::default()
        },
    )
}

pub(super) fn semantic_type_for_expression(
    world: &World,
    module: usize,
    expression: &Expression,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    let simple = |canonical: SemanticCanonical, display: &str, kind: &'static str| {
        make_semantic_type(
            kind,
            display.to_owned(),
            canonical,
            module,
            hierarchy,
            SemanticTypeData::default(),
        )
    };
    match &expression.kind {
        ExpressionKind::IntLiteral(_) => simple(SemanticCanonical::Int, "Int", "Class"),
        ExpressionKind::FloatLiteral(_) => simple(SemanticCanonical::Float, "Float", "Class"),
        ExpressionKind::StringLiteral(_) | ExpressionKind::Template(_) => {
            simple(SemanticCanonical::String, "String", "Class")
        }
        ExpressionKind::BooleanLiteral(_) => simple(SemanticCanonical::Boolean, "Boolean", "Class"),
        ExpressionKind::NullLiteral => simple(SemanticCanonical::Null, "null", "Keyword"),
        ExpressionKind::UndefinedLiteral => {
            simple(SemanticCanonical::Undefined, "undefined", "Keyword")
        }
        ExpressionKind::Parenthesized(inner) => {
            semantic_type_for_expression(world, module, inner, hierarchy)
        }
        ExpressionKind::Await(inner) => {
            let inner_type = semantic_type_for_expression(world, module, inner, hierarchy);
            if let MacroValue::SemanticObject(object) = inner_type {
                let canonical = object.data.borrow().canonical.clone();
                if let Some(SemanticCanonical::Named(name, args)) = canonical {
                    if name == "Promise" && args.len() == 1 {
                        return make_semantic_type(
                            "Type",
                            args[0].clone_display(),
                            args[0].clone(),
                            module,
                            hierarchy,
                            SemanticTypeData::default(),
                        );
                    }
                }
                return MacroValue::SemanticObject(object);
            }
            semantic_unknown_type(module, hierarchy)
        }
        ExpressionKind::ArrayLiteral(elements) => {
            let mut member_types = Vec::new();
            for element in elements {
                if let ArrayElement::Expression(element) = element {
                    let element_type =
                        semantic_type_for_expression(world, module, element, hierarchy);
                    if let Some(canonical) = semantic_value_canonical(&element_type) {
                        member_types.push(canonical);
                    }
                }
            }
            let element = normalize_semantic_union(member_types);
            simple(
                SemanticCanonical::Named("Array".to_owned(), vec![element]),
                "Array",
                "Class",
            )
        }
        ExpressionKind::Identifier(identifier) => {
            if let Some((target_module, statement)) =
                semantic_resolve_declaration(world, module, &identifier.name)
            {
                return semantic_type_for_statement(world, target_module, &statement, hierarchy);
            }
            semantic_unknown_type(module, hierarchy)
        }
        ExpressionKind::As { type_node, .. } => {
            semantic_type_for_type_node(world, module, type_node, hierarchy)
        }
        ExpressionKind::Conditional {
            when_true,
            when_false,
            ..
        } => {
            let left = semantic_type_for_expression(world, module, when_true, hierarchy);
            let right = semantic_type_for_expression(world, module, when_false, hierarchy);
            if let (Some(a), Some(b)) = (
                semantic_value_canonical(&left),
                semantic_value_canonical(&right),
            ) {
                let canonical = normalize_semantic_union(vec![a, b]);
                let display = match &canonical {
                    SemanticCanonical::Union(_) => "Union".to_owned(),
                    other => format!("{other:?}"),
                };
                return make_semantic_type(
                    "Union",
                    display,
                    canonical,
                    module,
                    hierarchy,
                    SemanticTypeData::default(),
                );
            }
            left
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => {
            use BinaryOperator::*;
            match operator {
                Equal | StrictEqual | NotEqual | StrictNotEqual | Less | LessEqual | Greater
                | GreaterEqual => simple(SemanticCanonical::Boolean, "Boolean", "Class"),
                Add => {
                    let left_type = semantic_type_for_expression(world, module, left, hierarchy);
                    let right_type = semantic_type_for_expression(world, module, right, hierarchy);
                    if matches!(
                        semantic_value_canonical(&left_type),
                        Some(SemanticCanonical::String)
                    ) || matches!(
                        semantic_value_canonical(&right_type),
                        Some(SemanticCanonical::String)
                    ) {
                        simple(SemanticCanonical::String, "String", "Class")
                    } else {
                        simple(SemanticCanonical::Int, "Int", "Class")
                    }
                }
                _ => simple(SemanticCanonical::Int, "Int", "Class"),
            }
        }
        _ => semantic_unknown_type(module, hierarchy),
    }
}

impl SemanticCanonical {
    pub(super) fn clone_display(&self) -> String {
        format!("{self:?}")
    }
}

pub(super) fn semantic_type_for_statement(
    world: &World,
    module: usize,
    statement: &Statement,
    hierarchy: &std::rc::Rc<HashMap<String, Vec<String>>>,
) -> MacroValue {
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                semantic_type_for_statement(world, module, inner, hierarchy)
            }
            _ => semantic_unknown_type(module, hierarchy),
        },
        StatementKind::Class(class) => semantic_type_for_class(world, module, class, hierarchy),
        StatementKind::Interface(interface) => {
            semantic_type_for_interface(world, module, interface, hierarchy)
        }
        StatementKind::Enum(declaration) => semantic_type_for_enum(module, declaration, hierarchy),
        StatementKind::Function(function) => semantic_function_type(
            world,
            module,
            &function.parameters,
            function.return_type.as_ref(),
            function.is_async,
            hierarchy,
        ),
        StatementKind::TypeAlias(alias) => match alias.body {
            TypeAliasBody::Alias(ref type_node) => {
                semantic_type_for_type_node(world, module, type_node, hierarchy)
            }
            TypeAliasBody::Computation(_) => semantic_unknown_type(module, hierarchy),
        },
        StatementKind::Variable(variable) => {
            if let Some(declaration) = variable.declarations.first() {
                if let Some(type_node) = &declaration.type_node {
                    return semantic_type_for_type_node(world, module, type_node, hierarchy);
                }
                if let Some(initializer) = &declaration.initializer {
                    return semantic_type_for_expression(world, module, initializer, hierarchy);
                }
            }
            semantic_unknown_type(module, hierarchy)
        }
        StatementKind::Namespace(_)
        | StatementKind::Macro(_)
        | StatementKind::Annotation(_)
        | StatementKind::DeclareGlobal(_) => MacroValue::Undefined,
        StatementKind::Expression(expression) => {
            semantic_type_for_expression(world, module, &expression.expression, hierarchy)
        }
        _ => MacroValue::Undefined,
    }
}

pub(super) fn semantic_find_declaration_in(
    statements: &[Statement],
    name: &str,
) -> Option<Statement> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_declaration_in(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if namespace
                    .name
                    .segments
                    .last()
                    .is_some_and(|segment| segment.name == name)
                {
                    return Some(statement.clone());
                }
                if let Some(found) = semantic_find_declaration_in(&namespace.body, name) {
                    return Some(found);
                }
            }
            StatementKind::DeclareGlobal(global) => {
                if let Some(found) = semantic_find_declaration_in(&global.body, name) {
                    return Some(found);
                }
            }
            StatementKind::Class(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Interface(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Enum(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Function(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::TypeAlias(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Macro(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Annotation(declaration) if declaration.name.name == name => {
                return Some(statement.clone())
            }
            StatementKind::Variable(variable)
                if variable.declarations.iter().any(|declaration| {
                    declaration
                        .pattern
                        .as_identifier()
                        .is_some_and(|identifier| identifier.name == name)
                }) =>
            {
                return Some(statement.clone());
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_import_specifier_for(
    world: &World,
    module: usize,
    name: &str,
) -> Option<String> {
    let module_info = world.modules.get(module)?;
    semantic_find_import_specifier(&module_info.source_file.statements, name)
}

pub(super) fn semantic_find_import_specifier(
    statements: &[Statement],
    name: &str,
) -> Option<String> {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    if let Some(found) =
                        semantic_find_import_specifier(std::slice::from_ref(inner), name)
                    {
                        return Some(found);
                    }
                }
                ExportKind::Named {
                    source: Some(source),
                    ..
                }
                | ExportKind::All { source, .. } => {
                    let _ = source;
                }
                _ => {}
            },
            StatementKind::Namespace(namespace) => {
                if let Some(found) = semantic_find_import_specifier(&namespace.body, name) {
                    return Some(found);
                }
            }
            StatementKind::Import(import) => {
                if import
                    .default_import
                    .as_ref()
                    .is_some_and(|id| id.name == name)
                    || import
                        .namespace_import
                        .as_ref()
                        .is_some_and(|id| id.name == name)
                {
                    return Some(import.source.value.clone());
                }
                for specifier in &import.named_imports {
                    let local = specifier
                        .local
                        .as_ref()
                        .map(|id| id.name.as_str())
                        .unwrap_or_else(|| match &specifier.imported {
                            ModuleExportName::Identifier(identifier) => identifier.name.as_str(),
                            ModuleExportName::String(literal) => literal.value.as_str(),
                        });
                    if local == name {
                        return Some(import.source.value.clone());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn semantic_module_index(
    world: &World,
    from_module: usize,
    specifier: &str,
) -> Option<usize> {
    if let Some(module) = world
        .modules
        .iter()
        .enumerate()
        .find(|(_, module)| module.specifier == specifier)
    {
        return Some(module.0);
    }
    let base = world
        .modules
        .get(from_module)
        .and_then(|module| module.path.as_deref());
    let resolved = base.and_then(|base| resolve_relative_module_path(base, specifier));
    resolved.and_then(|path| {
        world
            .modules
            .iter()
            .enumerate()
            .find(|(_, module)| module.path.as_ref() == Some(&path))
            .map(|(index, _)| index)
    })
}

pub(super) fn semantic_resolve_declaration(
    world: &World,
    module: usize,
    name: &str,
) -> Option<(usize, Statement)> {
    semantic_resolve_declaration_inner(world, module, name, &mut HashSet::new())
}

pub(super) fn semantic_resolve_declaration_inner(
    world: &World,
    module: usize,
    name: &str,
    visiting: &mut HashSet<(usize, String)>,
) -> Option<(usize, Statement)> {
    if !visiting.insert((module, name.to_owned())) {
        return None;
    }
    let module_info = world.modules.get(module)?;
    if let Some(statement) = semantic_find_declaration_in(&module_info.source_file.statements, name)
    {
        return Some((module, statement));
    }
    // Follow export specifiers / re-exports that locally define a name.
    for statement in &module_info.source_file.statements {
        if let StatementKind::Export(export) = &statement.kind {
            match &export.kind {
                ExportKind::Named {
                    specifiers, source, ..
                } => {
                    for specifier in specifiers {
                        let local_name = module_export_name(&specifier.local);
                        if local_name == name {
                            let exported = specifier
                                .exported
                                .as_ref()
                                .map(module_export_name)
                                .unwrap_or_else(|| local_name.clone());
                            if let Some(source) = source {
                                if let Some(target) =
                                    semantic_module_index(world, module, &source.value)
                                {
                                    if let Some(found) = semantic_resolve_declaration_inner(
                                        world, target, &exported, visiting,
                                    ) {
                                        return Some(found);
                                    }
                                }
                            } else if let Some(local) = semantic_resolve_declaration_inner(
                                world,
                                module,
                                &local_name,
                                visiting,
                            ) {
                                return Some(local);
                            }
                        }
                    }
                }
                ExportKind::All { source, .. } => {
                    if let Some(target) = semantic_module_index(world, module, &source.value) {
                        if let Some(found) =
                            semantic_resolve_declaration_inner(world, target, name, visiting)
                        {
                            return Some(found);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(specifier) = semantic_import_specifier_for(world, module, name) {
        if let Some(target) = semantic_module_index(world, module, &specifier) {
            return semantic_resolve_declaration_inner(world, target, name, visiting);
        }
    }
    None
}

pub(super) fn semantic_annotation_is_inherited(
    annotation: &Annotation,
    world: &World,
    module: usize,
) -> bool {
    let name = annotation
        .name
        .segments
        .last()
        .map(|segment| segment.name.as_str())
        .unwrap_or_default();
    if name == "Inherited" {
        return true;
    }
    let Some((target_module, statement)) = semantic_resolve_declaration(world, module, name) else {
        return false;
    };
    let StatementKind::Annotation(declaration) = &statement.kind else {
        return false;
    };
    let _ = target_module;
    declaration.annotations.iter().any(|item| {
        item.name
            .segments
            .last()
            .is_some_and(|segment| segment.name == "Inherited")
    })
}

pub(super) fn semantic_filter_annotations(
    annotations: &[Annotation],
    world: &World,
    module: usize,
    inherited_only: bool,
) -> Vec<Annotation> {
    annotations
        .iter()
        .filter(|annotation| resolve_annotation_macro(world, module, annotation).is_none())
        .filter(|annotation| {
            !inherited_only || semantic_annotation_is_inherited(annotation, world, module)
        })
        .cloned()
        .collect()
}

pub(super) fn semantic_collect_annotations(
    world: &World,
    module: usize,
    node: &MacroNode,
    current_module: usize,
    inherited_only: bool,
) -> Vec<Annotation> {
    let _ = (module, current_module);
    let mut result = Vec::new();
    match node {
        MacroNode::Statement(statement) => match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    return semantic_collect_annotations(
                        world,
                        module,
                        &MacroNode::Statement(inner.clone()),
                        current_module,
                        inherited_only,
                    );
                }
                _ => {}
            },
            StatementKind::Class(class) => {
                result.extend(semantic_filter_annotations(
                    &class.annotations,
                    world,
                    module,
                    inherited_only,
                ));
                if !inherited_only {
                    // Inherited class annotations are propagated from base classes.
                    let mut base_names = Vec::new();
                    if let Some(ClassHeritage::Type(ty)) = &class.extends {
                        if let Some(name) = semantic_type_node_name(ty) {
                            base_names.push(name);
                        }
                    }
                    for base in base_names {
                        if let Some((base_module, statement)) =
                            semantic_resolve_declaration(world, module, &base)
                        {
                            let inherited = semantic_collect_annotations(
                                world,
                                base_module,
                                &MacroNode::Statement(Box::new(statement)),
                                base_module,
                                true,
                            );
                            for annotation in inherited {
                                if !result.contains(&annotation) {
                                    result.push(annotation);
                                }
                            }
                        }
                    }
                }
            }
            StatementKind::Interface(interface) => {
                result.extend(semantic_filter_annotations(
                    &interface.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Enum(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Function(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::TypeAlias(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Namespace(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Import(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Annotation(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            StatementKind::Macro(declaration) => {
                result.extend(semantic_filter_annotations(
                    &declaration.annotations,
                    world,
                    module,
                    inherited_only,
                ));
            }
            _ => {}
        },
        MacroNode::ClassMember(member) => {
            result.extend(semantic_filter_annotations(
                &member.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        MacroNode::InterfaceMember(member) => {
            result.extend(semantic_filter_annotations(
                &member.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        MacroNode::Parameter(parameter) => {
            result.extend(semantic_filter_annotations(
                &parameter.annotations,
                world,
                module,
                inherited_only,
            ));
        }
        _ => {}
    }
    result
}

pub(super) fn semantic_static_import_exists(world: &World, module: usize, specifier: &str) -> bool {
    let Some(module_info) = world.modules.get(module) else {
        return false;
    };
    semantic_statements_import(&module_info.source_file.statements, specifier)
}

pub(super) fn semantic_statements_import(statements: &[Statement], specifier: &str) -> bool {
    for statement in statements {
        match &statement.kind {
            StatementKind::Import(import) if import.source.value == specifier => return true,
            StatementKind::Export(export) => {
                if let ExportKind::Named {
                    source: Some(source),
                    ..
                } = &export.kind
                {
                    if source.value == specifier {
                        return true;
                    }
                }
                if let ExportKind::All { source, .. } = &export.kind {
                    if source.value == specifier {
                        return true;
                    }
                }
                match &export.kind {
                    ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner)
                        if semantic_statements_import(std::slice::from_ref(inner), specifier) =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
            StatementKind::Namespace(namespace)
                if semantic_statements_import(&namespace.body, specifier) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub(super) fn validate_macro_target(
    world: &World,
    module: usize,
    declaration: &MacroDeclaration,
    target: &MacroValue,
    invocation_span: Span,
) -> MacroResult<()> {
    let Some(parameter) = declaration.parameters.first() else {
        return Err(MacroError::new(
            declaration.span,
            "macro-target-mismatch",
            "macro declarations require a target parameter",
        ));
    };
    let Some(type_node) = &parameter.type_node else {
        return Err(MacroError::new(
            parameter.span,
            "macro-target-mismatch",
            "the first macro parameter must declare an AST node type",
        ));
    };
    let types = MacroParameterTypes {
        allow_unconstrained: false,
        ..MacroParameterTypes::new(&world.modules[module].types, &declaration.type_parameters)
    };
    if types.matches(target, type_node) {
        Ok(())
    } else {
        Err(MacroError::new(
            invocation_span,
            "macro-target-mismatch",
            format!(
                "macro `{}` expects a {} target, but `{}` was provided",
                declaration.name.name,
                type_node_display_name(type_node),
                target.type_description()
            ),
        ))
    }
}

pub(super) fn validate_macro_return(
    world: &World,
    module: usize,
    declaration: &MacroDeclaration,
    value: &MacroValue,
) -> MacroResult<()> {
    let Some(return_type) = &declaration.return_type else {
        return Ok(());
    };
    let types =
        MacroParameterTypes::new(&world.modules[module].types, &declaration.type_parameters);
    let expected_type = if declaration.is_async {
        match &return_type.kind {
            TypeNodeKind::Named { name, arguments } if name.name == "Promise" => arguments.first(),
            TypeNodeKind::Qualified { name, arguments }
                if name
                    .segments
                    .last()
                    .is_some_and(|segment| segment.name == "Promise") =>
            {
                arguments.first()
            }
            _ => None,
        }
    } else {
        Some(return_type)
    };
    if expected_type.is_some_and(|expected| types.matches(value, expected)) {
        Ok(())
    } else {
        Err(MacroError::new(
            return_type.span,
            "macro-return-type",
            format!(
                "macro `{}` returned {}, which does not match its declared {} return type",
                declaration.name.name,
                value.type_description(),
                type_node_display_name(return_type)
            ),
        ))
    }
}
