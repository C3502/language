//! Target-independent mid-level representation consumed by native emitters.
//!
//! The lowering step translates the macro-expanded AST into a flat command
//! list with structured control flow. The first native milestone only covers
//! the same deliberately small subset as the JavaScript backend; anything
//! outside it produces a `backend-unsupported` diagnostic instead of being
//! silently dropped.

use tsp::ast::{self, AssignmentOperator, BinaryOperator, UnaryOperator};

use std::collections::BTreeMap;
use tsp::{Diagnostic, Span};

/// A lowered module: ordered statements plus the expression arena.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MirModule {
    pub statements: Vec<MirStatement>,
    pub expressions: Vec<MirExpression>,
    /// The static value kind of every expression, indexed by [`MirExprId`].
    /// The emitter consults this to pick number vs string vs array code paths
    /// for operands and results of operators, calls and index reads.
    pub expression_value_kinds: Vec<MirValueKind>,
    /// Value kinds of locals, keyed by name. Names are unique per function
    /// scope because the lowering step resolves identifiers within one
    /// function; the emitter uses this to pick number vs string vs array code
    /// paths when a local feeds an operator.
    pub value_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred return value kind of each declared function.
    pub function_return_kinds: BTreeMap<String, MirValueKind>,
    /// Inferred parameter value kinds of each declared function.
    pub function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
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
    DoWhile {
        condition: MirExprId,
        body: Vec<MirStatement>,
    },
    For {
        initializer: Option<Box<MirForInitializer>>,
        condition: Option<MirExprId>,
        update: Option<MirExprId>,
        body: Vec<MirStatement>,
    },
    ForOf {
        item: String,
        iterable: MirExprId,
        body: Vec<MirStatement>,
    },
    Break,
    Continue,
    Expression {
        expression: MirExprId,
    },
    Return {
        value: Option<MirExprId>,
    },
}

/// The initializer of a classic `for` loop: either a `let`/`const` declaration
/// or a bare expression (typically an assignment to an already-declared local).
#[derive(Debug, Clone, PartialEq)]
pub enum MirForInitializer {
    Variable(MirStatement),
    Expression(MirExprId),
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
    Local {
        name: String,
    },
    Binary {
        op: String,
        left: MirExprId,
        right: MirExprId,
    },
    Unary {
        op: String,
        operand: MirExprId,
    },
    Update {
        op: String,
        prefix: bool,
        operand: MirExprId,
    },
    /// A plain assignment. `target` is a local name, or the empty string for
    /// the index form where `value` is a three-element tuple of the object
    /// array, the index and the assigned value.
    Assign {
        target: String,
        op: Option<String>,
        value: MirExprId,
    },
    Call {
        callee: MirExprId,
        args: Vec<MirExprId>,
    },
    Member {
        object: MirExprId,
        property: String,
    },
    Index {
        object: MirExprId,
        index: MirExprId,
    },
    Conditional {
        condition: MirExprId,
        when_true: MirExprId,
        when_false: MirExprId,
    },
    /// A short-circuiting logical operator (`&&`, `||`, `??`). The emitter
    /// evaluates `left` first and jumps straight to the result when the left
    /// operand already decides the outcome, so `right` is only evaluated when
    /// control flow actually reaches it. This is what makes a side effect in
    /// the right operand unobservable when the left operand wins.
    ShortCircuit {
        op: String,
        left: MirExprId,
        right: MirExprId,
    },
    ArrayLiteral {
        elements: Vec<MirExprId>,
    },
    /// A template literal: `chunks` are the literal chunks and the rendered
    /// interpolated expressions interleaved between them, so
    /// `chunks.len() == parts.len() + 1`. The emitter concatenates every
    /// chunk left to right; the lowering step decides each part's kind so
    /// numbers format as decimals and everything else uses its string value.
    TemplateConcat {
        quasis: Vec<String>,
        parts: Vec<MirExprId>,
    },
}

/// The static value kind of a local or expression, used to pick the right
/// code generation strategy (number vs string vs array vs boolean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MirValueKind {
    #[default]
    Unknown,
    Number,
    Float,
    String,
    Boolean,
    Array,
    BigInt,
    Null,
    Undefined,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirLiteral {
    Number(f64),
    Float(f64),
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
    value_kind: MirValueKind,
}

#[derive(Debug)]
pub struct MirBuilder {
    module: MirModule,
    expressions: Vec<MirExpression>,
    diagnostics: Vec<Diagnostic>,
    locals: Vec<LocalSlot>,
    options: LowerOptions,
    /// Per-expression value kinds, indexed by the expression arena position.
    expression_value_kinds: Vec<MirValueKind>,
    function_return_kinds: BTreeMap<String, MirValueKind>,
    function_param_kinds: BTreeMap<String, Vec<MirValueKind>>,
}

impl MirBuilder {
    pub fn new(options: &LowerOptions) -> Self {
        Self {
            module: MirModule::default(),
            expressions: Vec::new(),
            diagnostics: Vec::new(),
            locals: Vec::new(),
            options: options.clone(),
            expression_value_kinds: Vec::new(),
            function_return_kinds: BTreeMap::new(),
            function_param_kinds: BTreeMap::new(),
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
        self.module.expression_value_kinds = std::mem::take(&mut self.expression_value_kinds);
        self.module.value_kinds = self
            .locals
            .iter()
            .map(|slot| (slot.name.clone(), slot.value_kind))
            .collect();
        self.module.function_return_kinds = std::mem::take(&mut self.function_return_kinds);
        self.module.function_param_kinds = std::mem::take(&mut self.function_param_kinds);
    }

    pub fn statements(&self) -> &[MirStatement] {
        &self.module.statements
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Builds an expression id from a fresh [`MirExpression`].
    pub fn expression_id(&mut self, expression: MirExpression) -> MirExprId {
        if let MirExpression::Local { name } = &expression {
            let kind = self.local_value_kind(name);
            self.expressions.push(expression);
            self.expression_value_kinds.push(kind);
            return MirExprId(self.expressions.len() - 1);
        }
        let id = MirExprId(self.expressions.len());
        self.expressions.push(expression);
        let kind = self.infer_expr_value_kind(id);
        self.expression_value_kinds.push(kind);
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
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind: MirValueKind::Unknown,
        });
    }

    fn declare_local_with_kind(&mut self, name: String, kind: LocalKind, value_kind: MirValueKind) {
        self.locals.push(LocalSlot {
            name,
            kind,
            value_kind,
        });
    }

    fn declare_locals(&mut self, names: Vec<String>) {
        for name in names {
            self.locals.push(LocalSlot {
                name,
                kind: LocalKind::Mutable,
                value_kind: MirValueKind::Unknown,
            });
        }
    }

    fn local_value_kind(&self, name: &str) -> MirValueKind {
        self.locals
            .iter()
            .rev()
            .find(|slot| slot.name == name)
            .map(|slot| slot.value_kind)
            .unwrap_or(MirValueKind::Unknown)
    }

    /// Records the value kind a local acquires when a new expression is
    /// assigned to it. An existing kind is never weakened back to `Unknown`.
    fn update_local_value_kind(&mut self, name: &str, value_kind: MirValueKind) {
        if value_kind == MirValueKind::Unknown {
            return;
        }
        for slot in self.locals.iter_mut().rev() {
            if slot.name == name {
                if slot.value_kind == MirValueKind::Unknown
                    || (slot.value_kind == MirValueKind::Number
                        && value_kind == MirValueKind::Float)
                {
                    slot.value_kind = value_kind;
                }
                return;
            }
        }
    }

    /// Infers the value kind of a lowered expression from its literal or
    /// structural shape. This is a best-effort heuristic used to pick the
    /// right code generation strategy; anything ambiguous stays `Unknown`.
    fn infer_value_kind(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Literal(MirLiteral::Number(_)) => MirValueKind::Number,
            MirExpression::Literal(MirLiteral::Float(_)) => MirValueKind::Float,
            MirExpression::Literal(MirLiteral::String(_)) => MirValueKind::String,
            MirExpression::Literal(MirLiteral::Boolean(_)) => MirValueKind::Boolean,
            MirExpression::Literal(MirLiteral::BigInt(_)) => MirValueKind::BigInt,
            MirExpression::Literal(MirLiteral::Null) => MirValueKind::Null,
            MirExpression::Literal(MirLiteral::Undefined) => MirValueKind::Undefined,
            MirExpression::ArrayLiteral { .. } => MirValueKind::Array,
            MirExpression::Local { name } => self.local_value_kind(name),
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "==" | "!=" | "===" | "!==") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Binary { op, .. }
                if matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "&&" | "||" | "??") =>
            {
                MirValueKind::Boolean
            }
            MirExpression::Unary { op, .. } if op == "!" => MirValueKind::Boolean,
            MirExpression::Index { object, .. } => self.local_value_kind_of_expr(*object),
            MirExpression::Member { object, property }
                if property == "length"
                    && self.local_value_kind_of_expr(*object) == MirValueKind::Array =>
            {
                MirValueKind::Number
            }
            _ => MirValueKind::Unknown,
        }
    }

    fn local_value_kind_of_expr(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Local { name } => self.local_value_kind(name),
            _ => MirValueKind::Unknown,
        }
    }

    /// Infers the value kind of an expression, recursing through the arena so
    /// derived shapes (`number.toString()`, `template`, arithmetic, member
    /// reads) get the kind their runtime representation actually has.
    fn infer_expr_value_kind(&self, id: MirExprId) -> MirValueKind {
        match self.expression(id) {
            MirExpression::Binary { op, left, right } if op == "+" => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::String || right_kind == MirValueKind::String {
                    MirValueKind::String
                } else if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "-" | "*" | "/" | "%" | "**") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::Float || right_kind == MirValueKind::Float {
                    MirValueKind::Float
                } else if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            // Binary bitwise ops preserve BigInt
            MirExpression::Binary {
                op, left, right, ..
            } if matches!(op.as_str(), "&" | "|" | "^" | "<<" | ">>" | ">>>") => {
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == MirValueKind::BigInt || right_kind == MirValueKind::BigInt {
                    MirValueKind::BigInt
                } else {
                    MirValueKind::Number
                }
            }
            MirExpression::Unary { op, operand } if matches!(op.as_str(), "-" | "+" | "~") => {
                self.infer_expr_value_kind(*operand)
            }
            MirExpression::Member { object, property }
                if property == "length"
                    && matches!(
                        self.infer_expr_value_kind(*object),
                        MirValueKind::Array | MirValueKind::String
                    ) =>
            {
                MirValueKind::Number
            }
            MirExpression::Call { callee, .. } => match self.expression(*callee) {
                MirExpression::Member { property, .. } if property == "toString" => {
                    MirValueKind::String
                }
                MirExpression::Member { property, .. } if property == "charAt" => {
                    MirValueKind::String
                }
                MirExpression::Local { name } => self
                    .function_return_kinds
                    .get(name)
                    .copied()
                    .unwrap_or(MirValueKind::Unknown),
                _ => MirValueKind::Unknown,
            },
            MirExpression::TemplateConcat { .. } => MirValueKind::String,
            MirExpression::Update { operand, .. } => self.infer_expr_value_kind(*operand),
            MirExpression::Assign { target, .. } => self.local_value_kind(target),
            // A short-circuit expression yields one of its operands, so its
            // kind is whatever the two branches can produce; `&&` and `||`
            // additionally decide the result from the left operand alone.
            MirExpression::ShortCircuit { op, left, right } => {
                if matches!(op.as_str(), "&&" | "||") {
                    return MirValueKind::Boolean;
                }
                let left_kind = self.infer_expr_value_kind(*left);
                let right_kind = self.infer_expr_value_kind(*right);
                if left_kind == right_kind && left_kind != MirValueKind::Unknown {
                    left_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            MirExpression::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let true_kind = self.infer_expr_value_kind(*when_true);
                let false_kind = self.infer_expr_value_kind(*when_false);
                if true_kind == false_kind && true_kind != MirValueKind::Unknown {
                    true_kind
                } else {
                    MirValueKind::Unknown
                }
            }
            _ => self.infer_value_kind(id),
        }
    }

    fn lower(&mut self, source_file: &ast::SourceFile) -> LowerResult {
        let statements = self.lower_statements(&source_file.statements);
        self.module.statements = statements;
        self.finish();
        LowerResult {
            module: std::mem::take(&mut self.module),
            diagnostics: std::mem::take(&mut self.diagnostics),
        }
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
                    let then_branch =
                        self.lower_statements(std::slice::from_ref(&statement.then_branch));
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
                ast::StatementKind::DoWhile(statement) => {
                    let condition = self.lower_expression(&statement.condition);
                    let body = self.lower_statements(std::slice::from_ref(&statement.body));
                    nested.push(MirStatement::DoWhile { condition, body });
                }
                ast::StatementKind::For(statement) => {
                    nested.extend(self.lower_for(statement));
                }
                ast::StatementKind::ForOf(statement) => {
                    nested.extend(self.lower_for_of(statement));
                }
                ast::StatementKind::Break(_) => {
                    nested.push(MirStatement::Break);
                }
                ast::StatementKind::Continue(_) => {
                    nested.push(MirStatement::Continue);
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
                            let value_kind = self.infer_expr_value_kind(value);
                            if let MirTarget::Local { name } = &target_statement {
                                self.update_local_value_kind(name, value_kind);
                            }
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
                    self.diagnose(
                        &statement.span,
                        format!("该语句（`{}`）", statement_kind_name(other)),
                    );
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

    fn lower_import(
        &mut self,
        import: &ast::ImportDeclaration,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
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

    fn lower_variable_statement(
        &mut self,
        variable: &ast::VariableStatement,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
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
            let value_kind = self.infer_expr_value_kind(initializer);
            self.declare_local_with_kind(identifier.name.clone(), LocalKind::Mutable, value_kind);
        }
    }

    fn lower_function(
        &mut self,
        function: &ast::FunctionDeclaration,
        span: &Span,
        out: &mut Vec<MirStatement>,
    ) {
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
        let expr_start = self.expressions.len();
        self.declare_locals(parameters.clone());
        let body = self.lower_statements(&function.body.statements);
        let return_kind = self.infer_statements_return_kind(&body);
        if return_kind != MirValueKind::Unknown {
            self.function_return_kinds
                .insert(function.name.name.clone(), return_kind);
        }
        let mut param_kinds = Vec::with_capacity(parameters.len());
        for param in &parameters {
            let mut kind = self.local_value_kind(param);
            if kind != MirValueKind::Float && self.param_used_in_float_expr(param, expr_start) {
                kind = MirValueKind::Float;
                self.update_local_value_kind(param, MirValueKind::Float);
                for idx in expr_start..self.expressions.len() {
                    if matches!(&self.expressions[idx], MirExpression::Local { name } if name == param)
                    {
                        self.expression_value_kinds[idx] = MirValueKind::Float;
                    }
                }
            }
            param_kinds.push(kind);
        }
        self.function_param_kinds
            .insert(function.name.name.clone(), param_kinds);
        out.push(MirStatement::FunctionDecl(MirFunctionDecl {
            name: function.name.name.clone(),
            parameters,
            return_type: "void".to_owned(),
            body,
            span: Some(*span),
        }));
    }

    fn infer_statements_return_kind(&self, statements: &[MirStatement]) -> MirValueKind {
        let mut inferred = MirValueKind::Unknown;
        for stmt in statements {
            let kind = match stmt {
                MirStatement::Return { value: Some(expr) } => self.infer_expr_value_kind(*expr),
                MirStatement::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    let a = self.infer_statements_return_kind(then_branch);
                    let b = else_branch
                        .as_deref()
                        .map(|stmts| self.infer_statements_return_kind(stmts))
                        .unwrap_or(MirValueKind::Unknown);
                    if a == MirValueKind::Float || b == MirValueKind::Float {
                        MirValueKind::Float
                    } else if a != MirValueKind::Unknown {
                        a
                    } else {
                        b
                    }
                }
                MirStatement::While { body, .. }
                | MirStatement::DoWhile { body, .. }
                | MirStatement::For { body, .. }
                | MirStatement::ForOf { body, .. } => self.infer_statements_return_kind(body),
                _ => MirValueKind::Unknown,
            };
            if kind == MirValueKind::Float {
                return MirValueKind::Float;
            }
            if inferred == MirValueKind::Unknown && kind != MirValueKind::Unknown {
                inferred = kind;
            }
        }
        inferred
    }

    fn param_used_in_float_expr(&self, param: &str, expr_start: usize) -> bool {
        for idx in expr_start..self.expressions.len() {
            if let MirExpression::Binary { left, right, .. } = &self.expressions[idx] {
                let left_is_param = matches!(self.expression(*left), MirExpression::Local { name } if name == param);
                let right_is_param = matches!(self.expression(*right), MirExpression::Local { name } if name == param);
                let left_kind = self.expression_value_kinds[left.index()];
                let right_kind = self.expression_value_kinds[right.index()];
                if (left_is_param && right_kind == MirValueKind::Float)
                    || (right_is_param && left_kind == MirValueKind::Float)
                {
                    return true;
                }
            }
        }
        false
    }

    /// Lowers a classic `for` loop. The initializer may be a `let`/`const`
    /// declaration or a bare expression; the condition and update are optional.
    /// `break` and `continue` inside the body are lowered as [`MirStatement::Break`]
    /// and [`MirStatement::Continue`], which the emitter resolves against the
    /// innermost enclosing loop.
    fn lower_for(&mut self, statement: &ast::ForStatement) -> Vec<MirStatement> {
        let initializer = match &statement.initializer {
            Some(ast::ForInitializer::Variable(variable)) => {
                let mut statements = Vec::new();
                self.lower_variable_statement(variable, &statement.span, &mut statements);
                if statements.len() != 1 {
                    self.diagnose(&statement.span, "for 初始化器中的多变量声明");
                    return Vec::new();
                }
                Some(Box::new(MirForInitializer::Variable(statements.remove(0))))
            }
            Some(ast::ForInitializer::Expression(expression)) => Some(Box::new(
                MirForInitializer::Expression(self.lower_expression(expression)),
            )),
            None => None,
        };
        let condition = statement
            .condition
            .as_ref()
            .map(|condition| self.lower_expression(condition));
        let update = statement
            .update
            .as_ref()
            .map(|update| self.lower_expression(update));
        let body = self.lower_statements(std::slice::from_ref(&statement.body));
        vec![MirStatement::For {
            initializer,
            condition,
            update,
            body,
        }]
    }

    /// Lowers a `for (item of iterable)` loop. Only the array form is
    /// representable natively; the emitter walks the array's length header
    /// and loads each element into the item local.
    fn lower_for_of(&mut self, statement: &ast::ForOfStatement) -> Vec<MirStatement> {
        if statement.is_await {
            self.diagnose(&statement.span, "`await` 的 `for-of` 循环");
            return Vec::new();
        }
        let (item, mutable) = match &statement.binding {
            ast::ForEachBinding::Variable(variable) => {
                if variable.declarations.len() != 1 {
                    self.diagnose(&statement.span, "for-of 的多变量声明");
                    return Vec::new();
                }
                let declarator = &variable.declarations[0];
                match &declarator.pattern {
                    ast::BindingPattern::Identifier(identifier) => (identifier.name.clone(), true),
                    _ => {
                        self.diagnose(&declarator.span, "for-of 的解构绑定");
                        return Vec::new();
                    }
                }
            }
            ast::ForEachBinding::Expression(expression) => match &expression.kind {
                ast::ExpressionKind::Identifier(identifier) => (identifier.name.clone(), true),
                _ => {
                    self.diagnose(&statement.span, "for-of 的非标识符绑定");
                    return Vec::new();
                }
            },
        };
        let iterable = self.lower_expression(&statement.expression);
        self.declare_local(item.clone(), LocalKind::Mutable);
        let body = self.lower_statements(std::slice::from_ref(&statement.body));
        let _ = mutable;
        vec![MirStatement::ForOf {
            item,
            iterable,
            body,
        }]
    }

    /// Lowers an assignment target into a [`MirTarget`], returning `None` and
    /// diagnosing when the target is not a plain local identifier.
    fn lower_assignment_target(&mut self, target: &ast::Expression) -> Option<MirTarget> {
        match &target.kind {
            ast::ExpressionKind::Identifier(identifier) => Some(MirTarget::Local {
                name: identifier.name.clone(),
            }),
            ast::ExpressionKind::Index {
                object,
                index,
                optional: false,
            } => {
                if let ast::ExpressionKind::Identifier(identifier) = &object.kind {
                    let index = self.lower_expression(index);
                    Some(MirTarget::Index {
                        object: identifier.name.clone(),
                        index,
                    })
                } else {
                    self.diagnose(&target.span, "下标赋值目标不是局部变量");
                    None
                }
            }
            other => {
                self.diagnose(
                    &target.span,
                    format!("该赋值目标（`{}`）", expression_kind_name(other)),
                );
                None
            }
        }
    }

    fn lower_expression(&mut self, expression: &ast::Expression) -> MirExprId {
        match &expression.kind {
            ast::ExpressionKind::Identifier(identifier) => {
                self.expression_id(MirExpression::Local {
                    name: identifier.name.clone(),
                })
            }
            ast::ExpressionKind::NumberLiteral(text) => {
                let cleaned = text.replace('_', "");
                let literal = if let Some(hex) = cleaned
                    .strip_prefix("0x")
                    .or_else(|| cleaned.strip_prefix("0X"))
                {
                    let v = i64::from_str_radix(hex, 16)
                        .or_else(|_| u64::from_str_radix(hex, 16).map(|u| u as i64))
                        .unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if let Some(bin) = cleaned
                    .strip_prefix("0b")
                    .or_else(|| cleaned.strip_prefix("0B"))
                {
                    let v = i64::from_str_radix(bin, 2).unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if let Some(oct) = cleaned
                    .strip_prefix("0o")
                    .or_else(|| cleaned.strip_prefix("0O"))
                {
                    let v = i64::from_str_radix(oct, 8).unwrap_or(0);
                    MirLiteral::Number(v as f64)
                } else if cleaned.contains('.') || cleaned.contains('e') || cleaned.contains('E') {
                    MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0))
                } else if cleaned.parse::<i64>().is_ok() {
                    MirLiteral::Number(cleaned.parse::<f64>().unwrap_or(0.0))
                } else {
                    MirLiteral::Float(cleaned.parse::<f64>().unwrap_or(0.0))
                };
                self.expression_id(MirExpression::Literal(literal))
            }
            ast::ExpressionKind::BigIntLiteral(text) => {
                self.expression_id(MirExpression::Literal(MirLiteral::BigInt(text.clone())))
            }
            ast::ExpressionKind::StringLiteral(literal) => self.expression_id(
                MirExpression::Literal(MirLiteral::String(literal.value.clone())),
            ),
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
            ast::ExpressionKind::As { expression, .. } => self.lower_expression(expression),
            ast::ExpressionKind::Unary { operator, operand } => {
                let operand = self.lower_expression(operand);
                let op = match operator {
                    UnaryOperator::Negate => "-",
                    UnaryOperator::Positive => "+",
                    UnaryOperator::Not => "!",
                    UnaryOperator::BitwiseNot => "~",
                };
                self.expression_id(MirExpression::Unary {
                    op: op.to_owned(),
                    operand,
                })
            }
            ast::ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let op = binary_operator_text(*operator);
                let left = self.lower_expression(left);
                let right = self.lower_expression(right);
                if matches!(op, "&&" | "||" | "??") {
                    // Short-circuit operators become a dedicated node so the
                    // emitter can branch on the left operand and skip the
                    // right one entirely; a plain `Binary` would evaluate both.
                    self.expression_id(MirExpression::ShortCircuit {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                } else {
                    self.expression_id(MirExpression::Binary {
                        op: op.to_owned(),
                        left,
                        right,
                    })
                }
            }
            ast::ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                if !matches!(operand.kind, ast::ExpressionKind::Identifier(_)) {
                    self.diagnose(&operand.span, "自增/自减的非标识符操作数");
                    return self.expression_id(MirExpression::Missing);
                }
                let op = match operator {
                    ast::UpdateOperator::Increment => "++",
                    ast::UpdateOperator::Decrement => "--",
                };
                let operand = self.lower_expression(operand);
                self.expression_id(MirExpression::Update {
                    op: op.to_owned(),
                    prefix: *prefix,
                    operand,
                })
            }
            ast::ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                if let ast::ExpressionKind::Index {
                    object,
                    index,
                    optional: false,
                } = &target.kind
                {
                    if matches!(operator, AssignmentOperator::Assign) {
                        let object = self.lower_expression(object);
                        let index = self.lower_expression(index);
                        let value = self.lower_expression(value);
                        let tuple = self.expression_id(MirExpression::ArrayLiteral {
                            elements: vec![object, index, value],
                        });
                        return self.expression_id(MirExpression::Assign {
                            target: String::new(),
                            op: None,
                            value: tuple,
                        });
                    }
                }
                let name = match self.lower_assignment_target(target) {
                    Some(MirTarget::Local { name }) => name,
                    _ => return self.expression_id(MirExpression::Missing),
                };
                let op = match operator {
                    AssignmentOperator::Assign => None,
                    other => Some(compound_assignment_operator_text(*other).to_owned()),
                };
                let value = self.lower_expression(value);
                self.expression_id(MirExpression::Assign {
                    target: name,
                    op,
                    value,
                })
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
            ast::ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                if *optional {
                    self.diagnose(&object.span, "可选成员访问 `?.`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let property = property.name.clone();
                self.expression_id(MirExpression::Member { object, property })
            }
            ast::ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.lower_expression(condition);
                let when_true = self.lower_expression(when_true);
                let when_false = self.lower_expression(when_false);
                self.expression_id(MirExpression::Conditional {
                    condition,
                    when_true,
                    when_false,
                })
            }
            ast::ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                if *optional {
                    self.diagnose(&object.span, "可选索引访问 `?.[]`");
                    return self.expression_id(MirExpression::Missing);
                }
                let object = self.lower_expression(object);
                let index = self.lower_expression(index);
                self.expression_id(MirExpression::Index { object, index })
            }
            ast::ExpressionKind::ArrayLiteral(elements) => {
                let mut lowered = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ast::ArrayElement::Expression(expression) => {
                            lowered.push(self.lower_expression(expression));
                        }
                        ast::ArrayElement::Spread(spread) => {
                            self.diagnose(&spread.span, "数组展开 `...`");
                            return self.expression_id(MirExpression::Missing);
                        }
                        ast::ArrayElement::Hole => {
                            self.diagnose(&expression.span, "数组空洞");
                            return self.expression_id(MirExpression::Missing);
                        }
                    }
                }
                self.expression_id(MirExpression::ArrayLiteral { elements: lowered })
            }
            ast::ExpressionKind::Template(template) => {
                let mut quasis = Vec::with_capacity(template.quasis.len());
                for quasi in &template.quasis {
                    quasis.push(quasi.raw.clone());
                }
                let mut parts = Vec::with_capacity(template.expressions.len());
                for expression in &template.expressions {
                    parts.push(self.lower_expression(expression));
                }
                self.expression_id(MirExpression::TemplateConcat { quasis, parts })
            }
            other => {
                let _ = other;
                self.diagnose(
                    &expression.span,
                    format!("该表达式（`{}`）", expression_kind_name(other)),
                );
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
            ast::BindingPattern::Identifier(identifier) => Some(identifier.name.clone()),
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
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::NullishCoalescing => "??",
    }
}

/// Maps a compound-assignment operator (`+=` and friends) to the binary
/// operator the emitter applies to the current value and the right operand.
fn compound_assignment_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::AddAssign => "+",
        AssignmentOperator::SubtractAssign => "-",
        AssignmentOperator::MultiplyAssign => "*",
        AssignmentOperator::DivideAssign => "/",
        AssignmentOperator::RemainderAssign => "%",
        AssignmentOperator::ExponentAssign => "**",
        AssignmentOperator::LogicalAndAssign => "&&",
        AssignmentOperator::LogicalOrAssign => "||",
        AssignmentOperator::NullishAssign => "??",
        AssignmentOperator::BitwiseAndAssign => "&",
        AssignmentOperator::BitwiseOrAssign => "|",
        AssignmentOperator::BitwiseXorAssign => "^",
        AssignmentOperator::ShiftLeftAssign => "<<",
        AssignmentOperator::ShiftRightAssign => ">>",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>",
        AssignmentOperator::Assign => "=",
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
