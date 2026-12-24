//! Tree shaking: activity.

use super::*;

pub(super) fn declare_global_has_kept_method(info: &ModuleInfo, state: &ShakeState) -> bool {
    for statement in &info.file.statements {
        let StatementKind::DeclareGlobal(declare_global) = &statement.kind else {
            continue;
        };
        for inner in &declare_global.body {
            let StatementKind::Interface(interface) = &inner.kind else {
                continue;
            };
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if method.body.is_none() {
                        continue;
                    }
                    let name = interface_member_name(&member.kind).unwrap_or_default();
                    if state.member_names.contains(&name) || is_protocol_method(&name) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub(super) fn variable_statement_active(
    info: &ModuleInfo,
    index: usize,
    variable: &VariableStatement,
    state: &ShakeState,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    if state.active_extra.contains(&(info.path.clone(), index)) {
        return true;
    }
    for declarator in &variable.declarations {
        if variable_declarator_impure(info, purity, declarator) {
            return true;
        }
        if binding_pattern_names(&declarator.pattern)
            .iter()
            .any(|name| {
                state
                    .referenced_names
                    .contains(&(info.path.clone(), name.clone()))
            })
        {
            return true;
        }
    }
    false
}

pub(super) fn variable_declarator_impure(
    info: &ModuleInfo,
    purity: &BTreeMap<(PathBuf, String), bool>,
    declarator: &VariableDeclarator,
) -> bool {
    let mut env = PurityEnv::new(info, purity);
    match &declarator.pattern {
        BindingPattern::Identifier(_) => declarator
            .initializer
            .as_ref()
            .map(|initializer| !env.expr_pure(initializer))
            .unwrap_or(false),
        BindingPattern::Array(array) => {
            !env.array_pattern_pure(array, declarator.initializer.as_ref())
        }
    }
}

pub(super) fn declaration_active(
    info: &ModuleInfo,
    index: usize,
    statement: &Statement,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    let path = &info.path;
    let impure = info.stmt_impure.get(index).copied().unwrap_or(false);
    if impure {
        return true;
    }
    if state.active_extra.contains(&(path.clone(), index)) {
        return true;
    }
    match &statement.kind {
        StatementKind::Function(function) => {
            if function.name.name.is_empty() {
                return false;
            }
            selected_function_overloads(info, &function.name.name, state, all_infos)
                .contains(&index)
        }
        StatementKind::Class(class) => {
            class.name.name.is_empty()
                || state
                    .referenced_names
                    .contains(&(path.clone(), class.name.name.clone()))
        }
        StatementKind::Enum(enum_declaration) => state
            .referenced_names
            .contains(&(path.clone(), enum_declaration.name.name.clone())),
        StatementKind::Interface(interface) => state
            .referenced_names
            .contains(&(path.clone(), interface.name.name.clone())),
        StatementKind::TypeAlias(alias) => state
            .referenced_names
            .contains(&(path.clone(), alias.name.name.clone())),
        StatementKind::Annotation(annotation) => state
            .referenced_names
            .contains(&(path.clone(), annotation.name.name.clone())),
        StatementKind::Macro(macro_declaration) => state
            .referenced_names
            .contains(&(path.clone(), macro_declaration.name.name.clone())),
        StatementKind::Namespace(namespace) => entity_name_first(&namespace.name)
            .map(|name| state.referenced_names.contains(&(path.clone(), name)))
            .unwrap_or(false),
        StatementKind::DeclareGlobal(_) => declare_global_has_kept_method(info, state),
        StatementKind::Variable(variable) => {
            variable_statement_active(info, index, variable, state, purity)
        }
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) => {
                declaration_active(info, index, inner, state, all_infos, purity)
            }
            ExportKind::DefaultDeclaration(inner) => {
                state.all_exports.contains(path)
                    || state
                        .requested_exports
                        .contains(&(path.clone(), "default".to_owned()))
                    || declaration_active(info, index, inner, state, all_infos, purity)
            }
            ExportKind::DefaultExpression(expression) => {
                !PurityEnv::new(info, purity).expr_pure(expression)
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => false,
        },
        StatementKind::Block(_)
        | StatementKind::Expression(_)
        | StatementKind::If(_)
        | StatementKind::While(_)
        | StatementKind::DoWhile(_)
        | StatementKind::For(_)
        | StatementKind::ForIn(_)
        | StatementKind::ForOf(_)
        | StatementKind::Try(_)
        | StatementKind::Using(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_) => false,
        StatementKind::Import(_) | StatementKind::Empty => false,
    }
}

pub(super) fn top_statement_active(
    info: &ModuleInfo,
    index: usize,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) -> bool {
    let statement = &info.file.statements[index];
    if matches!(
        statement.kind,
        StatementKind::Import(_) | StatementKind::Empty
    ) {
        return false;
    }
    if let StatementKind::Export(export) = &statement.kind {
        match &export.kind {
            ExportKind::Named { .. } | ExportKind::All { .. } => return false,
            ExportKind::DefaultExpression(expression) => {
                return info.stmt_impure[index]
                    || state.active_extra.contains(&(info.path.clone(), index))
                    || state.all_exports.contains(&info.path)
                    || state
                        .requested_exports
                        .contains(&(info.path.clone(), "default".to_owned()))
                    || !PurityEnv::new(info, purity).expr_pure(expression);
            }
            ExportKind::Declaration(inner) => {
                return declaration_active(info, index, inner, state, all_infos, purity)
                    || state.all_exports.contains(&info.path);
            }
            ExportKind::DefaultDeclaration(inner) => {
                return declaration_active(info, index, inner, state, all_infos, purity)
                    || state.all_exports.contains(&info.path)
                    || state
                        .requested_exports
                        .contains(&(info.path.clone(), "default".to_owned()));
            }
        }
    }
    declaration_active(info, index, statement, state, all_infos, purity)
}
