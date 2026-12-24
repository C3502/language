//! Compile-time evaluation: 模块声明索引和函数注册。

use super::*;
use model::ModuleState;

pub(super) fn index_statements<'a>(statements: &'a [Statement], state: &mut ModuleState<'a>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    index_statements(std::slice::from_ref(inner.as_ref()), state);
                }
                _ => {}
            },
            StatementKind::Function(function) => {
                index_function(function, state);
            }
            StatementKind::Variable(variable) if variable.kind == VariableKind::Const => {
                for declaration in &variable.declarations {
                    if let (Some(name), Some(initializer)) = (
                        declaration.pattern.as_identifier(),
                        &declaration.initializer,
                    ) {
                        state.constants.insert(name.name.clone(), initializer);
                    }
                }
            }
            StatementKind::Variable(_) => {}
            StatementKind::Enum(enum_declaration) => {
                state
                    .enums
                    .insert(enum_declaration.name.name.clone(), enum_declaration);
            }
            StatementKind::Namespace(namespace) => {
                index_statements(&namespace.body, state);
            }
            _ => {}
        }
    }
}

pub(super) fn index_function<'a>(function: &'a FunctionDeclaration, state: &mut ModuleState<'a>) {
    let is_compile_time = function.annotations.iter().any(|annotation| {
        state.semantics.builtin_macro_for_annotation(annotation)
            == Some(crate::annotations::BuiltinMacro::Evaluation)
            && annotation.arguments.iter().any(|argument| {
                let AnnotationArgument::Expression(expression) = argument else {
                    return false;
                };
                state
                    .semantics
                    .std_enum_member(expression, crate::annotations::StdEnum::EvaluationTarget)
                    == Some("CompileTime")
            })
    });
    if !is_compile_time {
        return;
    }
    state
        .functions
        .insert(function.name.name.clone(), function.clone());
}
