use crate::ast::{
    BinaryOperator, BindingPattern, ExportKind, Expression, ExpressionKind, Statement,
    StatementKind, VariableKind,
};
use std::collections::HashMap;

const MAX_CONSTANT_DEPTH: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct StaticModulePathResolver {
    scopes: Vec<StaticScope>,
}

#[derive(Debug, Default)]
struct StaticScope {
    bindings: HashMap<String, StaticBinding>,
}

#[derive(Debug)]
enum StaticBinding {
    Constant(Expression),
    Runtime,
}

impl StaticModulePathResolver {
    pub(crate) fn clear(&mut self) {
        self.scopes.clear();
    }

    pub(crate) fn push_scope(&mut self, statements: &[Statement]) {
        let mut scope = StaticScope::default();
        for statement in statements {
            collect_statement_bindings(statement, &mut scope.bindings);
        }
        self.scopes.push(scope);
    }

    pub(crate) fn push_shadow_scope<I, S>(&mut self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let bindings = names
            .into_iter()
            .map(|name| (name.into(), StaticBinding::Runtime))
            .collect();
        self.scopes.push(StaticScope { bindings });
    }

    pub(crate) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    pub(crate) fn resolve(&self, expression: &Expression) -> Option<String> {
        self.evaluate(expression, &mut Vec::new(), 0)
    }

    fn evaluate(
        &self,
        expression: &Expression,
        initializers: &mut Vec<usize>,
        depth: usize,
    ) -> Option<String> {
        if depth >= MAX_CONSTANT_DEPTH {
            return None;
        }
        match &expression.kind {
            ExpressionKind::StringLiteral(string) => Some(string.value.clone()),
            ExpressionKind::Template(template) if template.expressions.is_empty() => {
                let [quasi] = template.quasis.as_slice() else {
                    return None;
                };
                Some(crate::annotations::cook_template_quasi(&quasi.raw))
            }
            ExpressionKind::Parenthesized(inner) => self.evaluate(inner, initializers, depth + 1),
            ExpressionKind::Identifier(identifier) => match self.lookup(&identifier.name)? {
                StaticBinding::Runtime => None,
                StaticBinding::Constant(initializer) => {
                    let key = initializer.span.start;
                    if initializers.contains(&key) {
                        return None;
                    }
                    initializers.push(key);
                    let value = self.evaluate(initializer, initializers, depth + 1);
                    initializers.pop();
                    value
                }
            },
            ExpressionKind::Binary {
                left,
                operator: BinaryOperator::Add,
                right,
            } => {
                let left = self.evaluate(left, initializers, depth + 1)?;
                let right = self.evaluate(right, initializers, depth + 1)?;
                Some(left + &right)
            }
            _ => None,
        }
    }

    fn lookup(&self, name: &str) -> Option<&StaticBinding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.bindings.get(name))
    }
}

fn collect_statement_bindings(
    statement: &Statement,
    bindings: &mut HashMap<String, StaticBinding>,
) {
    match &statement.kind {
        StatementKind::Export(export) => {
            if let ExportKind::Declaration(declaration)
            | ExportKind::DefaultDeclaration(declaration) = &export.kind
            {
                collect_statement_bindings(declaration, bindings);
            }
        }
        StatementKind::Variable(variable) => {
            for declaration in &variable.declarations {
                let mut names = Vec::new();
                collect_binding_pattern_names(&declaration.pattern, &mut names);
                if variable.kind == VariableKind::Const
                    && matches!(declaration.pattern, BindingPattern::Identifier(_))
                {
                    if let (Some(name), Some(initializer)) =
                        (names.first(), declaration.initializer.as_ref())
                    {
                        bindings.insert(name.clone(), StaticBinding::Constant(initializer.clone()));
                        continue;
                    }
                }
                for name in names {
                    bindings.insert(name, StaticBinding::Runtime);
                }
            }
        }
        StatementKind::Function(function) if !function.name.name.is_empty() => {
            bindings.insert(function.name.name.clone(), StaticBinding::Runtime);
        }
        StatementKind::Class(class) if !class.name.name.is_empty() => {
            bindings.insert(class.name.name.clone(), StaticBinding::Runtime);
        }
        StatementKind::Enum(enum_declaration) => {
            bindings.insert(enum_declaration.name.name.clone(), StaticBinding::Runtime);
        }
        StatementKind::Namespace(namespace) => {
            if let Some(name) = namespace.name.segments.first() {
                bindings.insert(name.name.clone(), StaticBinding::Runtime);
            }
        }
        StatementKind::Annotation(annotation) => {
            bindings.insert(annotation.name.name.clone(), StaticBinding::Runtime);
        }
        StatementKind::Macro(macro_declaration) => {
            bindings.insert(macro_declaration.name.name.clone(), StaticBinding::Runtime);
        }
        StatementKind::Import(import) => {
            if let Some(default) = &import.default_import {
                bindings.insert(default.name.clone(), StaticBinding::Runtime);
            }
            if let Some(namespace) = &import.namespace_import {
                bindings.insert(namespace.name.clone(), StaticBinding::Runtime);
            }
            for specifier in &import.named_imports {
                let name = specifier.local.as_ref().map_or_else(
                    || match &specifier.imported {
                        crate::ast::ModuleExportName::Identifier(name) => Some(&name.name),
                        crate::ast::ModuleExportName::String(_) => None,
                    },
                    |local| Some(&local.name),
                );
                if let Some(name) = name {
                    bindings.insert(name.clone(), StaticBinding::Runtime);
                }
            }
        }
        StatementKind::Using(using) => {
            for declaration in &using.declarations {
                bindings.insert(declaration.name.name.clone(), StaticBinding::Runtime);
            }
        }
        _ => {}
    }
}

fn collect_binding_pattern_names(pattern: &BindingPattern, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::Identifier(identifier) => names.push(identifier.name.clone()),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    crate::ast::ArrayBindingElement::Binding { pattern, .. } => {
                        collect_binding_pattern_names(pattern, names);
                    }
                    crate::ast::ArrayBindingElement::Rest(rest) => {
                        collect_binding_pattern_names(&rest.pattern, names);
                    }
                    crate::ast::ArrayBindingElement::Hole(_) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import_argument(file: &crate::ast::SourceFile, index: usize) -> &Expression {
        let StatementKind::Variable(variable) = &file.statements[index].kind else {
            panic!("expected a variable statement at index {index}");
        };
        let Some(Expression {
            kind: ExpressionKind::Import(import),
            ..
        }) = variable.declarations[0].initializer.as_ref()
        else {
            panic!("expected a dynamic import at index {index}");
        };
        &import.argument
    }

    #[test]
    fn resolves_supported_compile_time_paths() {
        let file = crate::parser::parse_syntax(
            r#"
const modulePath = "./dep"
const joined = "./de" + "p"
const parenthesized = import((("./dep")))
const template = import(`./dep`)
const constant = import(modulePath)
const concatenated = import("./de" + "p")
const throughConstant = import(joined)
"#,
        )
        .expect("source should parse");
        let mut resolver = StaticModulePathResolver::default();
        resolver.push_scope(&file.statements);

        for index in 2..=6 {
            assert_eq!(
                resolver.resolve(import_argument(&file, index)),
                Some("./dep".to_owned()),
                "statement index {index}"
            );
        }
    }
}
