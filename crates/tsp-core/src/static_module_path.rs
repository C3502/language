use crate::ast::Expression;
use crate::span::Span;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct ModuleExpressionStrings {
    pub(crate) computed_imports: Vec<Span>,
    by_span: HashMap<Span, Vec<(*const Expression, Option<String>)>>,
}

impl ModuleExpressionStrings {
    pub(crate) fn record(&mut self, expr: &Expression, value: Option<String>) {
        self.by_span
            .entry(expr.span)
            .or_default()
            .push((std::ptr::from_ref(expr), value));
    }

    pub(crate) fn get(&self, expr: &Expression) -> Option<&str> {
        let entries = self.by_span.get(&expr.span)?;
        let ((_, first_specifier), remaining) = entries.split_first()?;
        if remaining
            .iter()
            .all(|(_, specifier)| specifier == first_specifier)
        {
            return first_specifier.as_deref();
        }
        entries
            .iter()
            .find(|(candidate, _)| std::ptr::eq(*candidate, expr))
            .and_then(|(_, specifier)| specifier.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use crate::annotations::ConstantStrings;
    use crate::ast::{Expression, ExpressionKind, StatementKind};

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
        let mut resolver = ConstantStrings::default();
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
