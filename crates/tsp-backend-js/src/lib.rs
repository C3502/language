//! Minimal JavaScript backend for TSP.
//!
//! The backend consumes the macro-expanded AST produced by the frontend and
//! emits a standalone ES module for a deliberately small language subset.
//! Anything outside that subset produces a `backend-unsupported` diagnostic
//! instead of being dropped or misinterpreted.

mod names;

use std::collections::BTreeSet;
use std::path::Path;
use tsp::ast::{
    BinaryOperator, BindingPattern, BlockStatement, ExportDeclaration, ExportKind, Expression,
    ExpressionKind, FunctionDeclaration, IfStatement, ImportDeclaration, Parameter,
    ReturnStatement, SourceFile, Statement, StatementKind, UnaryOperator, VariableKind,
    VariableStatement,
};
use tsp::{Diagnostic, Span};

const PROCESS_MODULE: &str = "std/process";

/// Base name for the generated `node:process` stdout alias.
///
/// The final name is always suffixed until it does not occur anywhere in the
/// syntax tree, so no user binding can shadow or redeclare it.
const INTERNAL_STDOUT: &str = "__tsp_stdout";

/// Identifiers that JavaScript rejects wherever an identifier is expected.
///
/// This covers ECMAScript reserved words, the strict-mode reserved words and
/// `await`, which is reserved in module goal.
const JS_RESERVED_WORDS: &[&str] = &[
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Identifiers that are only rejected when they are *bound*.
///
/// `eval` and `arguments` may still be referenced, but strict mode forbids
/// declaring them.
const JS_UNBINDABLE_NAMES: &[&str] = &["arguments", "eval"];

/// Options for JavaScript emission.
///
/// Reserved for future toggles such as source maps or module formats.
#[derive(Debug, Clone, Default)]
pub struct EmitOptions {}

/// Emits a JavaScript module for an in-memory source file.
///
/// When `path` exists on disk and its content matches `source`, the file-backed
/// expansion path is used so relative macro imports resolve normally. Otherwise
/// the source is expanded in memory when the file does not exist, which supports
/// standard library imports but not relative module loading. Any other I/O
/// failure, or a mismatch between the on-disk content and `source`, is reported
/// as a `project-load` diagnostic so relative module loading is never silently
/// lost.
pub fn emit_module(source: &str, path: &Path) -> Result<String, Vec<Diagnostic>> {
    emit_module_with_options(source, path, &EmitOptions::default())
}

/// Emits a JavaScript module for an in-memory source file with options.
pub fn emit_module_with_options(
    source: &str,
    path: &Path,
    _options: &EmitOptions,
) -> Result<String, Vec<Diagnostic>> {
    let source_file = match std::fs::read_to_string(path) {
        Ok(on_disk) => {
            if on_disk != source {
                return Err(vec![Diagnostic::error_with_code(
                    Span::empty(0),
                    "project-load",
                    format!(
                        "`{}` 的磁盘内容与传入的源码不一致；为避免静默丢失相对模块导入，后端拒绝继续",
                        path.display()
                    ),
                )]);
            }
            tsp::expand_path(path)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => tsp::expand(source)?,
        Err(error) => {
            return Err(vec![Diagnostic::error_with_code(
                Span::empty(0),
                "project-load",
                format!("failed to read `{}`: {error}", path.display()),
            )]);
        }
    };
    emit_source_file(&source_file)
}

/// Emits a JavaScript module for a file-backed project entry.
pub fn emit_project(
    root: impl AsRef<Path>,
    entry: impl AsRef<Path>,
) -> Result<String, Vec<Diagnostic>> {
    let source_file = tsp::expand_project(root, entry)?;
    emit_source_file(&source_file)
}

fn emit_source_file(source_file: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    let used_names = names::NameCollector::collect(source_file);
    let mut emitter = Emitter::default();
    if source_file.statements.iter().any(imports_process_console) {
        let stdout = unique_internal_name(INTERNAL_STDOUT, &used_names);
        emitter.out.push_str(&prelude(&stdout));
        emitter.out.push_str("\n\n");
    }

    for statement in &source_file.statements {
        emitter.emit_statement(statement);
    }

    if emitter.diagnostics.is_empty() {
        Ok(emitter.out)
    } else {
        Err(emitter.diagnostics)
    }
}

/// Builds the generated `std/process` `Console` prelude.
///
/// The prelude never mentions `Object`, `String`, `process` or any other
/// shadowable global: the only names it introduces are `Console`, which the
/// erased `std/process` import already bound, and a stdout alias that is
/// guaranteed not to occur anywhere in the syntax tree. It ends with `;` so the
/// first user statement can never be glued onto it by automatic semicolon
/// insertion.
fn prelude(stdout: &str) -> String {
    format!(
        "import {{ stdout as {stdout} }} from \"node:process\";\n\
         const Console = {{ log(message) {{ {stdout}.write(message + \"\\n\") }} }};"
    )
}

fn unique_internal_name(base: &str, used: &BTreeSet<String>) -> String {
    let mut candidate = base.to_owned();
    let mut suffix = 1usize;
    while used.contains(&candidate) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

fn imports_process_console(statement: &Statement) -> bool {
    let StatementKind::Import(declaration) = &statement.kind else {
        return false;
    };
    !declaration.is_type_only
        && declaration.source.value == PROCESS_MODULE
        && declaration.named_imports.iter().any(|specifier| {
            !specifier.is_type_only
                && specifier
                    .imported
                    .as_identifier()
                    .is_some_and(|imported| imported.name == "Console")
        })
}

/// Whether a statement only exists at compile time and emits no runtime code.
fn is_compile_time_statement(statement: &Statement) -> bool {
    matches!(
        statement.kind,
        StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
    )
}

fn reserved_word(name: &str) -> bool {
    JS_RESERVED_WORDS.contains(&name)
}

fn unbindable_name(name: &str) -> bool {
    reserved_word(name) || JS_UNBINDABLE_NAMES.contains(&name)
}

#[derive(Debug, Default)]
struct Emitter {
    out: String,
    indent: usize,
    diagnostics: Vec<Diagnostic>,
}

impl Emitter {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        // A statement that starts with one of these characters continues the
        // previous expression instead of starting a new statement, so an
        // explicit leading `;` is emitted to keep the statement boundary safe.
        if text.starts_with(['(', '[', '+', '-', '!', '/', '`']) {
            self.out.push(';');
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn unsupported(&mut self, span: Span, feature: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-unsupported",
            format!("JS 后端暂不支持{}", feature.into()),
        ));
    }

    fn reserved_binding(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!("JS 后端无法生成绑定名 `{name}`：它是 JavaScript 严格模式或模块的保留字"),
        ));
    }

    fn reserved_reference(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "backend-reserved-js-binding",
            format!("JS 后端无法生成标识符 `{name}`：它是 JavaScript 严格模式或模块的保留字"),
        ));
    }

    fn emit_statement(&mut self, statement: &Statement) {
        if is_compile_time_statement(statement) {
            return;
        }
        match &statement.kind {
            StatementKind::Import(declaration) => self.emit_import(declaration),
            StatementKind::Export(declaration) => self.emit_export(declaration),
            StatementKind::Function(declaration) => self.emit_function(declaration, false),
            StatementKind::Variable(declaration) => self.emit_variable(declaration, false),
            StatementKind::Return(statement) => self.emit_return(statement),
            StatementKind::If(statement) => self.emit_if(statement),
            StatementKind::Expression(statement) => {
                let expression = self.emit_expression(&statement.expression);
                self.line(&format!("{expression};"));
            }
            StatementKind::Block(block) => self.emit_block(block),
            StatementKind::Empty => {}
            other => self.unsupported(
                statement.span,
                format!("该语句（`{}`）", statement_kind_name(other)),
            ),
        }
    }

    fn emit_import(&mut self, declaration: &ImportDeclaration) {
        if declaration.is_type_only {
            return;
        }
        if declaration.default_import.is_some() {
            self.unsupported(declaration.span, "默认导入");
            return;
        }
        if declaration.namespace_import.is_some() {
            self.unsupported(declaration.span, "命名空间导入");
            return;
        }
        if declaration.source.value != PROCESS_MODULE {
            self.unsupported(
                declaration.span,
                format!(
                    "从 `{}` 导入模块（目前只支持 `{PROCESS_MODULE}`）",
                    declaration.source.value
                ),
            );
            return;
        }
        if declaration.named_imports.is_empty() {
            self.unsupported(declaration.span, "空的具名导入列表");
            return;
        }

        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            if imported.name != "Console" {
                self.unsupported(
                    specifier.span,
                    format!(
                        "从 `{PROCESS_MODULE}` 导入 `{}`（目前只支持 `Console`）",
                        imported.name
                    ),
                );
                continue;
            }
            if let Some(local) = &specifier.local {
                if local.name != "Console" {
                    self.unsupported(specifier.span, "重命名 `Console` 导入");
                }
            }
        }
    }

    fn emit_export(&mut self, declaration: &ExportDeclaration) {
        match &declaration.kind {
            ExportKind::Declaration(inner) => {
                if is_compile_time_statement(inner) {
                    return;
                }
                match &inner.kind {
                    StatementKind::Function(function) => self.emit_function(function, true),
                    StatementKind::Variable(variable) => self.emit_variable(variable, true),
                    other => self.unsupported(
                        declaration.span,
                        format!("导出该声明（`{}`）", statement_kind_name(other)),
                    ),
                }
            }
            ExportKind::Named {
                is_type_only: true, ..
            }
            | ExportKind::All {
                is_type_only: true, ..
            } => {}
            ExportKind::Named { .. } => self.unsupported(declaration.span, "具名重导出"),
            ExportKind::All { .. } => self.unsupported(declaration.span, "`export *`"),
            ExportKind::DefaultDeclaration(_) | ExportKind::DefaultExpression(_) => {
                self.unsupported(declaration.span, "默认导出");
            }
        }
    }

    fn emit_function(&mut self, declaration: &FunctionDeclaration, exported: bool) {
        if declaration.is_async {
            self.unsupported(declaration.span, "`async` 函数");
            return;
        }
        if declaration.is_generator {
            self.unsupported(declaration.span, "生成器函数");
            return;
        }
        if !declaration.annotations.is_empty() {
            // Annotations are consumed by macro expansion and carry no runtime
            // code, so they are erased rather than rejected.
        }
        if unbindable_name(&declaration.name.name) {
            self.reserved_binding(declaration.name.span, &declaration.name.name);
        }

        let mut parameters = Vec::with_capacity(declaration.parameters.len());
        for parameter in &declaration.parameters {
            match self.parameter_name(parameter) {
                Some(name) => parameters.push(name),
                None => return,
            }
        }

        let prefix = if exported { "export " } else { "" };
        self.line(&format!(
            "{prefix}function {}({}) {{",
            declaration.name.name,
            parameters.join(", ")
        ));
        self.indent += 1;
        for statement in &declaration.body.statements {
            self.emit_statement(statement);
        }
        self.indent -= 1;
        self.line("}");
    }

    fn parameter_name(&mut self, parameter: &Parameter) -> Option<String> {
        if parameter.is_rest {
            self.unsupported(parameter.span, "剩余参数");
            return None;
        }
        if parameter.optional {
            self.unsupported(parameter.span, "可选参数");
            return None;
        }
        if parameter.default_value.is_some() {
            self.unsupported(parameter.span, "带默认值的参数");
            return None;
        }
        if !parameter.modifiers.is_empty() {
            self.unsupported(parameter.span, "参数可见性修饰符");
            return None;
        }
        match &parameter.pattern {
            BindingPattern::Identifier(identifier) => {
                if unbindable_name(&identifier.name) {
                    self.reserved_binding(identifier.span, &identifier.name);
                }
                Some(identifier.name.clone())
            }
            BindingPattern::Array(_) => {
                self.unsupported(parameter.span, "解构参数");
                None
            }
        }
    }

    fn emit_variable(&mut self, declaration: &VariableStatement, exported: bool) {
        let keyword = match declaration.kind {
            VariableKind::Let => "let",
            VariableKind::Const => "const",
        };
        let prefix = if exported { "export " } else { "" };

        for declarator in &declaration.declarations {
            let BindingPattern::Identifier(identifier) = &declarator.pattern else {
                self.unsupported(declarator.span, "解构声明");
                continue;
            };
            if unbindable_name(&identifier.name) {
                self.reserved_binding(identifier.span, &identifier.name);
            }

            let Some(initializer) = &declarator.initializer else {
                if declaration.kind == VariableKind::Const {
                    self.unsupported(declarator.span, "没有初始化器的 `const` 声明");
                } else {
                    self.line(&format!("{prefix}{keyword} {};", identifier.name));
                }
                continue;
            };

            let value = self.emit_expression(initializer);
            self.line(&format!("{prefix}{keyword} {} = {value};", identifier.name));
        }
    }

    fn emit_return(&mut self, statement: &ReturnStatement) {
        match &statement.argument {
            Some(argument) => {
                let value = self.emit_expression(argument);
                self.line(&format!("return {value};"));
            }
            None => self.line("return;"),
        }
    }

    fn emit_if(&mut self, statement: &IfStatement) {
        let condition = self.emit_expression(&statement.condition);
        self.line(&format!("if ({condition}) {{"));
        self.indent += 1;
        self.emit_statement_in_block(&statement.then_branch);
        self.indent -= 1;

        match &statement.else_branch {
            Some(else_branch) => {
                self.line("} else {");
                self.indent += 1;
                self.emit_statement_in_block(else_branch);
                self.indent -= 1;
                self.line("}");
            }
            None => self.line("}"),
        }
    }

    fn emit_statement_in_block(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Block(block) => {
                for nested in &block.statements {
                    self.emit_statement(nested);
                }
            }
            _ => self.emit_statement(statement),
        }
    }

    fn emit_block(&mut self, block: &BlockStatement) {
        self.line("{");
        self.indent += 1;
        for statement in &block.statements {
            self.emit_statement(statement);
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_expression(&mut self, expression: &Expression) -> String {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if reserved_word(&identifier.name) {
                    self.reserved_reference(identifier.span, &identifier.name);
                }
                identifier.name.clone()
            }
            ExpressionKind::NumberLiteral(text) => text.clone(),
            ExpressionKind::StringLiteral(literal) => js_string(&literal.value),
            ExpressionKind::BooleanLiteral(value) => value.to_string(),
            ExpressionKind::NullLiteral => "null".to_owned(),
            // A legal TSP binding can shadow the global `undefined`, so the
            // literal is emitted as `void 0` instead of the global name.
            ExpressionKind::UndefinedLiteral => "void 0".to_owned(),
            ExpressionKind::Parenthesized(inner) => format!("({})", self.emit_expression(inner)),
            ExpressionKind::Unary { operator, operand } => {
                let operand = self.emit_expression(operand);
                match operator {
                    UnaryOperator::Negate => format!("(-{operand})"),
                    UnaryOperator::Positive => format!("(+{operand})"),
                    UnaryOperator::Not => format!("(!{operand})"),
                    UnaryOperator::BitwiseNot => {
                        self.unsupported(expression.span, "按位取反运算符 `~`");
                        "void 0".to_owned()
                    }
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.emit_expression(left);
                let right = self.emit_expression(right);
                match binary_operator_text(*operator) {
                    Some(operator) => format!("({left} {operator} {right})"),
                    None => {
                        self.unsupported(
                            expression.span,
                            format!("二元运算符 `{}`", binary_operator_name(*operator)),
                        );
                        "void 0".to_owned()
                    }
                }
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                if *optional {
                    self.unsupported(expression.span, "可选调用 `?.()`");
                    return "void 0".to_owned();
                }
                if trailing_closure.is_some() {
                    self.unsupported(expression.span, "尾随闭包调用");
                    return "void 0".to_owned();
                }
                if !type_arguments.is_empty() {
                    self.unsupported(expression.span, "显式泛型实参调用");
                    return "void 0".to_owned();
                }

                let callee = self.emit_expression(callee);
                let mut rendered = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    match argument {
                        tsp::ast::CallArgument::Expression(argument) => {
                            rendered.push(self.emit_expression(argument));
                        }
                        tsp::ast::CallArgument::Spread(spread) => {
                            self.unsupported(spread.span, "展开实参 `...`");
                            return "void 0".to_owned();
                        }
                    }
                }
                format!("{callee}({})", rendered.join(", "))
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if *optional {
                    self.unsupported(expression.span, "可选成员访问 `?.`");
                    return "void 0".to_owned();
                }
                let object = self.emit_expression(object);
                format!("{object}.{}", property.name)
            }
            other => {
                self.unsupported(
                    expression.span,
                    format!("该表达式（`{}`）", expression_kind_name(other)),
                );
                "void 0".to_owned()
            }
        }
    }
}

fn binary_operator_text(operator: BinaryOperator) -> Option<&'static str> {
    Some(match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Equal => "===",
        BinaryOperator::StrictEqual => "===",
        BinaryOperator::NotEqual => "!==",
        BinaryOperator::StrictNotEqual => "!==",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        _ => return None,
    })
}

fn binary_operator_name(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Exponent => "**",
        BinaryOperator::Equal => "==",
        BinaryOperator::StrictEqual => "===",
        BinaryOperator::NotEqual => "!=",
        BinaryOperator::StrictNotEqual => "!==",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::NullishCoalescing => "??",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
    }
}

fn statement_kind_name(kind: &StatementKind) -> &'static str {
    match kind {
        StatementKind::Import(_) => "import",
        StatementKind::Export(_) => "export",
        StatementKind::Function(_) => "function",
        StatementKind::Class(_) => "class",
        StatementKind::Enum(_) => "enum",
        StatementKind::Interface(_) => "interface",
        StatementKind::TypeAlias(_) => "type",
        StatementKind::Namespace(_) => "namespace",
        StatementKind::Annotation(_) => "annotation",
        StatementKind::Macro(_) => "macro",
        StatementKind::DeclareGlobal(_) => "declare global",
        StatementKind::Variable(_) => "let/const",
        StatementKind::Return(_) => "return",
        StatementKind::If(_) => "if",
        StatementKind::While(_) => "while",
        StatementKind::DoWhile(_) => "do-while",
        StatementKind::For(_) => "for",
        StatementKind::ForIn(_) => "for-in",
        StatementKind::ForOf(_) => "for-of",
        StatementKind::Break(_) => "break",
        StatementKind::Continue(_) => "continue",
        StatementKind::Try(_) => "try",
        StatementKind::Using(_) => "using",
        StatementKind::Block(_) => "block",
        StatementKind::Expression(_) => "expression",
        StatementKind::Empty => "empty",
    }
}

fn expression_kind_name(kind: &ExpressionKind) -> &'static str {
    match kind {
        ExpressionKind::Identifier(_) => "identifier",
        ExpressionKind::NumberLiteral(_) => "number",
        ExpressionKind::BigIntLiteral(_) => "bigint",
        ExpressionKind::StringLiteral(_) => "string",
        ExpressionKind::BooleanLiteral(_) => "boolean",
        ExpressionKind::NullLiteral => "null",
        ExpressionKind::UndefinedLiteral => "undefined",
        ExpressionKind::This => "this",
        ExpressionKind::Super => "super",
        ExpressionKind::ArrayLiteral(_) => "array",
        ExpressionKind::Parenthesized(_) => "parenthesized",
        ExpressionKind::Unary { .. } => "unary",
        ExpressionKind::Update { .. } => "update",
        ExpressionKind::Binary { .. } => "binary",
        ExpressionKind::InstanceOf { .. } => "instanceof",
        ExpressionKind::Conditional { .. } => "conditional",
        ExpressionKind::Assignment { .. } => "assignment",
        ExpressionKind::Call { .. } => "call",
        ExpressionKind::Member { .. } => "member",
        ExpressionKind::Index { .. } => "index",
        ExpressionKind::New { .. } => "new",
        ExpressionKind::Await(_) => "await",
        ExpressionKind::Yield(_) => "yield",
        ExpressionKind::Arrow(_) => "arrow function",
        ExpressionKind::Function(_) => "function expression",
        ExpressionKind::Class(_) => "class expression",
        ExpressionKind::Import(_) => "dynamic import",
        ExpressionKind::As { .. } => "as",
        ExpressionKind::Match(_) => "match",
        ExpressionKind::Template(_) => "template literal",
        ExpressionKind::Quote(_) => "quote",
        ExpressionKind::Annotation(_) => "annotation",
    }
}

fn js_string(value: &str) -> String {
    let mut rendered = String::with_capacity(value.len() + 2);
    rendered.push('"');
    for character in value.chars() {
        match character {
            '"' => rendered.push_str("\\\""),
            '\\' => rendered.push_str("\\\\"),
            '\n' => rendered.push_str("\\n"),
            '\r' => rendered.push_str("\\r"),
            '\t' => rendered.push_str("\\t"),
            '\u{08}' => rendered.push_str("\\b"),
            '\u{0c}' => rendered.push_str("\\f"),
            '\u{2028}' => rendered.push_str("\\u2028"),
            '\u{2029}' => rendered.push_str("\\u2029"),
            character if (character as u32) < 0x20 => {
                rendered.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => rendered.push(character),
        }
    }
    rendered.push('"');
    rendered
}
