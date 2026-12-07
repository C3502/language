//! Target-independent mid-level representation consumed by native emitters.
//!
//! The lowering step translates the macro-expanded AST into a flat command
//! list with structured control flow. The first native milestone only covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.

use tsp::ast::{self, AssignmentOperator, BinaryOperator, UnaryOperator};
use tsp::{Diagnostic, Span};

/// A lowered module: ordered statements plus the expression arena.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MirModule {
    pub statements: Vec<MirStatement>,
    pub expressions: Vec<MirExpression>,
}

impl MirModule {
    /// Resolves an expression id to its interned expression.
    pub fn expression(&self, id: MirExprId) -> &MirExpression {
        &self.expressions[id.index()]
    }
}

/// A lowered statement. Control flow stays structured so the emitter can pick
/// labels without a full CFG.
#[derive(Debug, Clone, PartialEq)]
pub enum MirStatement {
    Import {
        module: String,
        alias: Option<String>,
    },
    FunctionDecl(MirFunctionDecl),
    Let {
        name: String,
        initializer: Option<MirExprId>,
        mutable: bool,
    },
    Assign {
        target: MirTarget,
        value: MirExprId,
    },
    If {
        condition: MirExprId,
        then_branch: Vec<MirStatement>,
        else_branch: Option<Vec<MirStatement>>,
    },
    While {
        condition: MirExprId,
        body: Vec<MirStatement>,
    },
    Expression {
        expression: MirExprId,
    },
    Return {
        value: Option<MirExprId>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirFunctionDecl {
    pub name: String,
    pub parameters: Vec<String>,
    pub return_type: String,
    pub body: Vec<MirStatement>,
    pub span: Option<Span>,
}

/// Assignment targets accepted by the lowering step.
#[derive(Debug, Clone, PartialEq)]
pub enum MirTarget {
    Local { name: String },
    Index { object: String, index: MirExprId },
}

/// Expressions are interned into a single arena, and referenced by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MirExprId(usize);

impl MirExprId {
    /// The index of this id in the expression arena.
    pub const fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirExpression {
    Missing,
    Literal(MirLiteral),
    Local { name: String },
    Binary { op: String, left: MirExprId, right: MirExprId },
    Unary { op: String, operand: MirExprId },
    Update { op: String, prefix: bool, operand: MirExprId },
    Call { callee: MirExprId, args: Vec<MirExprId> },
    Member { object: MirExprId, property: String },
    Index { object: MirExprId, index: MirExprId },
    Conditional { condition: MirExprId, when_true: MirExprId, when_false: MirExprId },
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirLiteral {
    Number(f64),
    BigInt(String),
    String(String),
    Boolean(bool),
    Null,
    Undefined,
}

/// Options for the lowering step.
#[derive(Debug, Clone, Default)]
pub struct LowerOptions {
    pub omit_expression_statements: bool,
}

/// The outcome of lowering a source module into the MIR.
#[derive(Debug, Clone, PartialEq)]
pub struct LowerResult {
    pub module: MirModule,
    pub diagnostics: Vec<Diagnostic>,
}


/// Whether a local can be reassigned after its declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalKind {
    Mutable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalSlot {
    name: String,
    kind: LocalKind,
}

#[derive(Debug)]
pub struct MirBuilder {
    module: MirModule,
    expressions: Vec<MirExpression>,
    diagnostics: Vec<Diagnostic>,
    locals: Vec<LocalSlot>,
    options: LowerOptions,
}

impl MirBuilder {
    pub fn new(options: &LowerOptions) -> Self {
        Self {
            module: MirModule::default(),
            expressions: Vec::new(),
            diagnostics: Vec::new(),
            locals: Vec::new(),
            options: options.clone(),
        }
    }

    pub fn options(&self) -> &LowerOptions {
        &self.options
    }

    pub fn push(&mut self, statement: MirStatement) {
        self.module.statements.push(statement);
    }

    /// Finalises the module, moving the expression arena into it.
    pub fn finish(&mut self) {
        self.module.expressions = std::mem::take(&mut self.expressions);
    }

    pub fn statements(&self) -> &[MirStatement] {
        &self.module.statements
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Builds an expression id from a fresh [`MirExpression`].
    pub fn expression_id(&mut self, expression: MirExpression) -> MirExprId {
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        id
    }

    pub fn expression(&self, id: MirExprId) -> &MirExpression {
        &self.expressions[id.0]
    }

    fn diagnose(&mut self, span: &Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error_with_code(
            *span,
            "backend-unsupported",
            format!("原生后端暂不支持{}", message.into()),
        ));
    }

    fn declare_local(&mut self, name: String, kind: LocalKind) {
        self.locals.push(LocalSlot { name, kind });
    }

    fn declare_locals(&mut self, names: Vec<String>) {
        for name in names {
            self.locals.push(LocalSlot { name, kind: LocalKind::Mutable });
        }
    }

    fn lower(&mut self, source_file: &ast::SourceFile) -> LowerResult {
        let statements = self.lower_statements(&source_file.statements);
        self.module.statements = statements;
        self.finish();
        LowerResult { module: std::mem::take(&mut self.module), diagnostics: std::mem::take(&mut self.diagnostics) }
    }

    fn lower_statements(&mut self, statements: &[ast::Statement]) -> Vec<MirStatement> {
        let mut out = Vec::new();
        for statement in statements {
            if is_compile_time_statement(statement) {
                continue;
            }
            let mut nested = Vec::new();
            match &statement.kind {
                ast::StatementKind::Import(import) => {
                    self.lower_import(import, &statement.span, &mut nested)
                }
                ast::StatementKind::Export(export) => {
                    self.lower_export(export, &mut nested);
                }
                ast::StatementKind::Variable(variable) => {
                    self.lower_variable_statement(variable, &statement.span, &mut nested)
                }
                ast::StatementKind::Function(function) => {
                    self.lower_function(function, &statement.span, &mut nested)
                }
                ast::StatementKind::If(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let then_branch = self.lower_statements(std::slice::from_ref(&statement.then_branch));
                    let else_branch = statement
                        .else_branch
                        .as_ref()
                        .map(|branch| self.lower_statements(std::slice::from_ref(branch)));
                    nested.push(MirStatement::If {
                        condition,
                        then_branch,
                        else_branch,
                    });
                }
                ast::StatementKind::While(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    nested.push(MirStatement::While { condition, body });
                }
                ast::StatementKind::Expression(statement) => {
                    if self.options.omit_expression_statements {
                        continue;
                    }
                    let mut lowered = false;
                    if let ast::ExpressionKind::Assignment {
                        target,
                        operator: AssignmentOperator::Assign,
                        value,
                    } = &statement.expression.kind
                    {
                        if let Some(target_statement) = self.lower_assignment_target(target) {
                            let value = self.lower_expression(value);
                            nested.push(MirStatement::Assign {
                                target: target_statement,
                                value,
                            });
                            lowered = true;
                        }
                    }
                    if !lowered {
                        let expression = self.lower_expression(&statement.expression);
                        nested.push(MirStatement::Expression { expression });
                    }
                }
                ast::StatementKind::Return(statement) => {
                    let value = statement
                        .argument
                        .as_ref()
                        .map(|argument| self.lower_expression(argument));
                    nested.push(MirStatement::Return { value });
                }
                ast::StatementKind::Block(block) => {
                    let lowered = self.lower_statements(&block.statements);
                    nested.extend(lowered);
                }
                ast::StatementKind::Empty => {}
                other => {
                    let _ = other;
                    self.diagnose(&statement.span, format!("该语句（`{}`）", statement_kind_name(other)));
                }
            }
            out.extend(nested);
        }
        out
    }

    /// Lowers an export declaration. Only a plain exported declaration
    /// (function or variable) is representable in the native subset; anything
    /// else produces a diagnostic.
    fn lower_export(&mut self, export: &ast::ExportDeclaration, out: &mut Vec<MirStatement>) {
        match &export.kind {
            ast::ExportKind::Declaration(inner) => {
                out.extend(self.lower_statements(std::slice::from_ref(inner)));
            }
            other => {
                let _ = other;
                self.diagnose(&export.span, "该导出声明");
            }
        }
    }

    fn lower_import(&mut self, import: &ast::ImportDeclaration, span: &Span, out: &mut Vec<MirStatement>) {
        if import.default_import.is_some() || import.namespace_import.is_some() {
            self.diagnose(span, "仅支持具名导入");
            return;
        }
        if import.source.value != "std/process" {
            self.diagnose(
                span,
                format!(
                    "仅支持从 `std/process` 导入模块（当前接收 `{}`）",
                    import.source.value
                ),
            );
            return;
        }
        if import.named_imports.is_empty() {
            self.diagnose(span, "空的具名导入列表");
            return;
        }
        for specifier in &import.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let imported = match specifier.imported.as_identifier() {
                Some(identifier) => identifier,
                None => {
                    self.diagnose(&specifier.span, "仅支持简单名称导入");
                    continue;
                }
            };
            if imported.name != "Console" {
                self.diagnose(
                    &specifier.span,
                    format!(
                        "从 `std/process` 导入 `{}`（目前只支持 `Console`）",
                        imported.name
                    ),
                );
                continue;
            }
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.declare_local(local.name.clone(), LocalKind::Mutable);
            out.push(MirStatement::Import {
                module: "std/process".to_owned(),
                alias: Some(local.name.clone()),
            });
        }
    }

    fn lower_variable_statement(&mut self, variable: &ast::VariableStatement, span: &Span, out: &mut Vec<MirStatement>) {
        for declarator in &variable.declarations {
            let identifier = match &declarator.pattern {
                ast::BindingPattern::Identifier(identifier) => identifier,
                _ => {
                    self.diagnose(&declarator.span, "解构声明");
                    return;
                }
            };
            let mutable = matches!(variable.kind, ast::VariableKind::Let);
            let initializer: Option<&ast::Expression> = declarator.initializer.as_ref();
            let initializer = match initializer {
                Some(initializer) => self.lower_expression(initializer),
                None => {
                    if matches!(variable.kind, ast::VariableKind::Const) {
                        self.diagnose(span, "没有初始化器的 `const` 声明");
                    }
                    continue;
                }
            };
            out.push(MirStatement::Let {
                name: identifier.name.clone(),
                initializer: Some(initializer),
                mutable,
            });
            self.declare_local(identifier.name.clone(), LocalKind::Mutable);
        }
    }

    fn lower_function(&mut self, function: &ast::FunctionDeclaration, span: &Span, out: &mut Vec<MirStatement>) {
        if function.is_async {
            self.diagnose(&function.name.span, "`async` 函数");
            return;
        }
        if function.is_generator {
            self.diagnose(&function.name.span, "生成器函数");
            return;
        }
        let mut parameters = Vec::with_capacity(function.parameters.len());
        for parameter in &function.parameters {
            match self.parameter_name(parameter) {
                Some(name) => parameters.push(name),
                None => return,
            }
        }
        self.declare_locals(parameters.clone());
        let body = self.lower_statements(&function.body.statements);
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: function.name.name.clone(),
            parameters,
            return_type: "void".to_owned(),
            body,
            span: Some(*span),
        }));
    }

    /// Lowers an assignment target into a [`MirTarget`], returning `None` and
    /// diagnosing when the target is not a plain local identifier.
    fn lower_assignment_target(&mut self, target: &ast::Expression) -> Option<MirTarget> {
        match &target.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                Some(MirTarget::Local { name: identifier.name.clone() })
            }
            other => {
                self.diagnose(&target.span, format!("该赋值目标（`{}`）", expression_kind_name(other)));
                None
            }
        }
    }

    fn lower_expression(&mut self, expression: &ast::Expression) -> MirExprId {
        match &expression.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                self.expression_id(MirExpression::Local { name: identifier.name.clone() })
            }
            ast::ExpressionKind::NumberLiteral(text) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Number(
                    text.parse().unwrap_or(0.0),
                )))
            }
            ast::ExpressionKind::BigIntLiteral(text) => {
                self.expression_id(MirExpression::Literal(MirLiteral::BigInt(text.clone())))
            }
            ast::ExpressionKind::StringLiteral(literal) => {
                self.expression_id(MirExpression::Literal(MirLiteral::String(literal.value.clone())))
            }
            ast::ExpressionKind::BooleanLiteral(value) => {
                self.expression_id(MirExpression::Literal(MirLiteral::Boolean(*value)))
            }
            ast::ExpressionKind::NullLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Null))
            }
            ast::ExpressionKind::UndefinedLiteral => {
                self.expression_id(MirExpression::Literal(MirLiteral::Undefined))
            }
            ast::ExpressionKind::Parenthesized(inner) => self.lower_expression(inner),
            ast::ExpressionKind::Unary { operator, operand } => {
                let operand = self.lower_expression(operand);
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                self.expression_id(MirExpression::Unary { op: op.to_owned(), operand })
            }
            ast::ExpressionKind::Binary { left, operator, right } => {
                let op = binary_operator_text(*operator);
                let left = self.lower_expression(left);
                let right = self.lower_expression(right);
                self.expression_id(MirExpression::Binary { op: op.to_owned(), left, right })
            }
            ast::ExpressionKind::Call {
                callee,
                arguments,
                optional,
                trailing_closure,
                type_arguments,
            } => {
                if *optional {
                    self.diagnose(&callee.span, "可选调用 `?.()`");
                    return self.expression_id(MirExpression::Missing);
                }
                if trailing_closure.is_some() {
                    self.diagnose(&callee.span, "尾随闭包调用");
                    return self.expression_id(MirExpression::Missing);
                }
                if !type_arguments.is_empty() {
                    self.diagnose(&callee.span, "显式泛型实参调用");
                    return self.expression_id(MirExpression::Missing);
                }
                let callee = self.lower_expression(callee);
                let mut args = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    match argument {
                        ast::CallArgument::Expression(argument) => {
                            args.push(self.lower_expression(argument));
                        }
                        ast::CallArgument::Spread(spread) => {
                            self.diagnose(&spread.span, "展开实参 `...`");
                            args.push(self.expression_id(MirExpression::Missing));
                        }
                    }
                }
                self.expression_id(MirExpression::Call { callee, args })
            }
            ast::ExpressionKind::Member { object, property, optional } => {
                if *optional {
                    self.diagnose(&object.span, "可选成员访问 `?.`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let property = property.name.clone();
                self.expression_id(MirExpression::Member { object, property })
            }
            ast::ExpressionKind::Index { object, index, optional } => {
                if *optional {
                    self.diagnose(&object.span, "可选索引访问 `?.[]`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let index = self.lower_expression(index);
                self.expression_id(MirExpression::Index { object, index })
            }
            other => {
                let _ = other;
                self.diagnose(&expression.span, format!("该表达式（`{}`）", expression_kind_name(other)));
                self.expression_id(MirExpression::Missing)
            }
        }
    }

    fn parameter_name(&mut self, parameter: &ast::Parameter) -> Option<String> {
        if parameter.is_rest {
            self.diagnose(&parameter.span, "剩余参数");
            return None;
        }
        if parameter.optional {
            self.diagnose(&parameter.span, "可选参数");
            return None;
        }
        if parameter.default_value.is_some() {
            self.diagnose(&parameter.span, "带默认值的参数");
            return None;
        }
        if !parameter.modifiers.is_empty() {
            self.diagnose(&parameter.span, "参数可见性修饰符");
            return None;
        }
        match &parameter.pattern {
            ast::BindingPattern::Identifier(identifier) => {
                Some(identifier.name.clone())
            }
            ast::BindingPattern::Array(_) => {
                self.diagnose(&parameter.span, "解构参数");
                None
            }
        }
    }
}

pub fn lower(source_file: &ast::SourceFile, options: &LowerOptions) -> LowerResult {
    MirBuilder::new(options).lower(source_file)
}

fn binary_operator_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Exponent => "**",
        BinaryOperator::Equal => "==",
        BinaryOperator::NotEqual => "!=",
        BinaryOperator::StrictEqual => "===",
        BinaryOperator::StrictNotEqual => "!==",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::NullishCoalescing => "??",
        _ => "?",
    }
}

fn is_compile_time_statement(statement: &ast::Statement) -> bool {
    matches!(
        statement.kind,
        ast::StatementKind::Interface(_)
            | ast::StatementKind::TypeAlias(_)
            | ast::StatementKind::Annotation(_)
            | ast::StatementKind::Macro(_)
            | ast::StatementKind::DeclareGlobal(_)
    )
}

fn statement_kind_name(kind: &ast::StatementKind) -> &'static str {
    match kind {
        ast::StatementKind::Import(_) => "import",
        ast::StatementKind::Export(_) => "export",
        ast::StatementKind::Function(_) => "function",
        ast::StatementKind::Class(_) => "class",
        ast::StatementKind::Enum(_) => "enum",
        ast::StatementKind::Interface(_) => "interface",
        ast::StatementKind::TypeAlias(_) => "type",
        ast::StatementKind::Namespace(_) => "namespace",
        ast::StatementKind::Annotation(_) => "annotation",
        ast::StatementKind::Macro(_) => "macro",
        ast::StatementKind::DeclareGlobal(_) => "declare global",
        ast::StatementKind::Variable(_) => "let/const",
        ast::StatementKind::Return(_) => "return",
        ast::StatementKind::If(_) => "if",
        ast::StatementKind::While(_) => "while",
        ast::StatementKind::DoWhile(_) => "do-while",
        ast::StatementKind::For(_) => "for",
        ast::StatementKind::ForIn(_) => "for-in",
        ast::StatementKind::ForOf(_) => "for-of",
        ast::StatementKind::Break(_) => "break",
        ast::StatementKind::Continue(_) => "continue",
        ast::StatementKind::Try(_) => "try",
        ast::StatementKind::Using(_) => "using",
        ast::StatementKind::Block(_) => "block",
        ast::StatementKind::Expression(_) => "expression",
        ast::StatementKind::Empty => "empty",
    }
}

fn expression_kind_name(kind: &ast::ExpressionKind) -> &'static str {
    match kind {
        ast::ExpressionKind::Identifier(_) => "identifier",
        ast::ExpressionKind::NumberLiteral(_) => "number",
        ast::ExpressionKind::BigIntLiteral(_) => "bigint",
        ast::ExpressionKind::StringLiteral(_) => "string",
        ast::ExpressionKind::BooleanLiteral(_) => "boolean",
        ast::ExpressionKind::NullLiteral => "null",
        ast::ExpressionKind::UndefinedLiteral => "undefined",
        ast::ExpressionKind::This => "this",
        ast::ExpressionKind::Super => "super",
        ast::ExpressionKind::ArrayLiteral(_) => "array",
        ast::ExpressionKind::Parenthesized(_) => "parenthesized",
        ast::ExpressionKind::Unary { .. } => "unary",
        ast::ExpressionKind::Update { .. } => "update",
        ast::ExpressionKind::Binary { .. } => "binary",
        ast::ExpressionKind::InstanceOf { .. } => "instanceof",
        ast::ExpressionKind::Conditional { .. } => "conditional",
        ast::ExpressionKind::Assignment { .. } => "assignment",
        ast::ExpressionKind::Call { .. } => "call",
        ast::ExpressionKind::Member { .. } => "member",
        ast::ExpressionKind::Index { .. } => "index",
        ast::ExpressionKind::New { .. } => "new",
        ast::ExpressionKind::Await(_) => "await",
        ast::ExpressionKind::Yield(_) => "yield",
        ast::ExpressionKind::Arrow(_) => "arrow function",
        ast::ExpressionKind::Function(_) => "function expression",
        ast::ExpressionKind::Class(_) => "class expression",
        ast::ExpressionKind::Import(_) => "dynamic import",
        ast::ExpressionKind::As { .. } => "as",
        ast::ExpressionKind::Match(_) => "match",
        ast::ExpressionKind::Template(_) => "template literal",
        ast::ExpressionKind::Quote(_) => "quote",
        ast::ExpressionKind::Annotation(_) => "annotation",
    }
}
