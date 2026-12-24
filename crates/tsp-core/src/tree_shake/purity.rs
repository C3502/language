//! Tree shaking: purity.

use super::*;

pub(super) struct PurityEnv<'a> {
    pub(super) info: &'a ModuleInfo,
    pub(super) fn_purity: &'a BTreeMap<(PathBuf, String), bool>,
    pub(super) scopes: Vec<HashMap<String, String>>,
}

impl<'a> PurityEnv<'a> {
    pub(super) fn new(
        info: &'a ModuleInfo,
        fn_purity: &'a BTreeMap<(PathBuf, String), bool>,
    ) -> Self {
        Self {
            info,
            fn_purity,
            scopes: Vec::new(),
        }
    }

    pub(super) fn lookup_type(&self, name: &str) -> Option<&str> {
        for scope in self.scopes.iter().rev() {
            if let Some(found) = scope.get(name) {
                return Some(found.as_str());
            }
        }
        self.info.top_var_types.get(name).map(String::as_str)
    }

    pub(super) fn function_is_pure(&self, name: &str) -> bool {
        if self
            .fn_purity
            .get(&(self.info.path.clone(), name.to_owned()))
            .copied()
            .unwrap_or(false)
        {
            return true;
        }
        if let Some(binding) = self.info.imports.get(name) {
            if let Some(target) = &binding.target {
                if !binding.is_namespace
                    && self
                        .fn_purity
                        .get(&(target.clone(), binding.imported.clone()))
                        .copied()
                        .unwrap_or(false)
                {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn call_is_pure(&self, callee: &Expression) -> bool {
        match &callee.kind {
            ExpressionKind::Identifier(identifier) => {
                self.function_is_pure(&identifier.name)
                    || matches!(
                        identifier.name.as_str(),
                        "Boolean" | "Number" | "parseFloat" | "parseInt" | "isNaN" | "isFinite"
                    )
            }
            ExpressionKind::Member {
                object, property, ..
            } => match &object.kind {
                ExpressionKind::Identifier(identifier) => match identifier.name.as_str() {
                    "Math" => true,
                    "Number" => matches!(
                        property.name.as_str(),
                        "isFinite"
                            | "isNaN"
                            | "isInteger"
                            | "isSafeInteger"
                            | "parseFloat"
                            | "parseInt"
                    ),
                    "String" => matches!(property.name.as_str(), "fromCharCode" | "fromCodePoint"),
                    "Array" => property.name == "isArray",
                    namespace => {
                        if let Some(binding) = self.info.imports.get(namespace) {
                            if binding.is_namespace {
                                if let Some(target) = &binding.target {
                                    return self
                                        .fn_purity
                                        .get(&(target.clone(), property.name.clone()))
                                        .copied()
                                        .unwrap_or(false);
                                }
                            }
                        }
                        false
                    }
                },
                _ => false,
            },
            ExpressionKind::Parenthesized(inner) => self.call_is_pure(inner),
            _ => false,
        }
    }

    pub(super) fn may_be_integer(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::IntLiteral(_) => true,
            ExpressionKind::FloatLiteral(_) => false,
            ExpressionKind::Identifier(identifier) => self
                .lookup_type(&identifier.name)
                .is_some_and(|name| name == "Int" || name.starts_with("Int.")),
            ExpressionKind::Parenthesized(inner) => self.may_be_integer(inner),
            ExpressionKind::As { type_node, .. } => type_node_name(type_node)
                .is_some_and(|name| name == "Int" || name.starts_with("Int.")),
            ExpressionKind::Unary { operand, .. } => self.may_be_integer(operand),
            ExpressionKind::Binary { left, right, .. } => {
                self.may_be_integer(left) && self.may_be_integer(right)
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => self.may_be_integer(when_true) && self.may_be_integer(when_false),
            _ => false,
        }
    }

    pub(super) fn known_integer_value(&self, expression: &Expression) -> Option<i64> {
        match &expression.kind {
            ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<i64>().ok(),
            ExpressionKind::Parenthesized(inner) => self.known_integer_value(inner),
            ExpressionKind::Unary { operator, operand } => {
                let value = self.known_integer_value(operand)?;
                match operator {
                    UnaryOperator::Positive => Some(value),
                    UnaryOperator::Negate => value.checked_neg(),
                    UnaryOperator::BitwiseNot => Some(!value),
                    _ => None,
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.known_integer_value(left)?;
                let right = self.known_integer_value(right)?;
                match operator {
                    BinaryOperator::Add => left.checked_add(right),
                    BinaryOperator::Subtract => left.checked_sub(right),
                    BinaryOperator::Multiply => left.checked_mul(right),
                    BinaryOperator::Divide if right != 0 => left.checked_div(right),
                    BinaryOperator::Remainder if right != 0 => left.checked_rem(right),
                    BinaryOperator::Exponent if right >= 0 => {
                        left.checked_pow(u32::try_from(right).ok()?)
                    }
                    BinaryOperator::BitwiseAnd => Some(left & right),
                    BinaryOperator::BitwiseOr => Some(left | right),
                    BinaryOperator::BitwiseXor => Some(left ^ right),
                    BinaryOperator::ShiftLeft if (0..64).contains(&right) => {
                        Some(left << (right as u32))
                    }
                    BinaryOperator::ShiftRight if (0..64).contains(&right) => {
                        Some(left >> (right as u32))
                    }
                    BinaryOperator::UnsignedShiftRight if (0..64).contains(&right) => {
                        Some(((left as u64) >> (right as u32)) as i64)
                    }
                    _ => None,
                }
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                let when_true = self.known_integer_value(when_true)?;
                (self.known_integer_value(when_false)? == when_true).then_some(when_true)
            }
            _ => None,
        }
    }

    pub(super) fn integer_operation_is_proven_safe(
        &self,
        operator: BinaryOperator,
        left: &Expression,
        right: &Expression,
    ) -> bool {
        let Some(left) = self.known_integer_value(left) else {
            return false;
        };
        let Some(right) = self.known_integer_value(right) else {
            return false;
        };
        match operator {
            BinaryOperator::Add => left.checked_add(right).is_some(),
            BinaryOperator::Subtract => left.checked_sub(right).is_some(),
            BinaryOperator::Multiply => left.checked_mul(right).is_some(),
            BinaryOperator::Divide | BinaryOperator::Remainder => {
                right != 0 && left.checked_div(right).is_some()
            }
            BinaryOperator::Exponent => {
                right >= 0
                    && u32::try_from(right)
                        .ok()
                        .and_then(|exponent| left.checked_pow(exponent))
                        .is_some()
            }
            _ => true,
        }
    }

    pub(super) fn static_array_index_pure(
        &mut self,
        object: &Expression,
        index: &Expression,
    ) -> bool {
        let index_value = match &index.kind {
            ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<usize>().ok(),
            ExpressionKind::Parenthesized(inner) => match &inner.kind {
                ExpressionKind::IntLiteral(text) => text.replace('_', "").parse::<usize>().ok(),
                _ => None,
            },
            _ => None,
        };
        let Some(index_value) = index_value else {
            return false;
        };
        match &object.kind {
            ExpressionKind::ArrayLiteral(elements) => {
                if index_value >= elements.len() {
                    return false;
                }
                match &elements[index_value] {
                    ArrayElement::Expression(expression) => self.expr_pure(expression),
                    ArrayElement::Hole => true,
                    ArrayElement::Spread(_) => false,
                }
            }
            ExpressionKind::StringLiteral(string) => index_value < string.value.chars().count(),
            ExpressionKind::Parenthesized(inner) => self.static_array_index_pure(inner, index),
            _ => false,
        }
    }

    pub(super) fn expr_pure(&mut self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral
            | ExpressionKind::Identifier(_)
            | ExpressionKind::This
            | ExpressionKind::Super
            | ExpressionKind::Arrow(_)
            | ExpressionKind::Function(_)
            | ExpressionKind::Quote(_)
            | ExpressionKind::Annotation(_) => true,
            ExpressionKind::Parenthesized(inner) => self.expr_pure(inner),
            ExpressionKind::ArrayLiteral(elements) => {
                elements.iter().all(|element| match element {
                    ArrayElement::Expression(expression) => self.expr_pure(expression),
                    ArrayElement::Hole => true,
                    ArrayElement::Spread(_) => false,
                })
            }
            ExpressionKind::Unary { operator, operand } => {
                if !self.expr_pure(operand) {
                    return false;
                }
                if self.may_be_integer(operand) && matches!(operator, UnaryOperator::Negate) {
                    return self
                        .known_integer_value(operand)
                        .and_then(i64::checked_neg)
                        .is_some();
                }
                true
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                if !self.expr_pure(left) || !self.expr_pure(right) {
                    return false;
                }
                if self.may_be_integer(left) && self.may_be_integer(right) {
                    return match operator {
                        BinaryOperator::Add
                        | BinaryOperator::Subtract
                        | BinaryOperator::Multiply
                        | BinaryOperator::Divide
                        | BinaryOperator::Remainder
                        | BinaryOperator::Exponent => {
                            self.integer_operation_is_proven_safe(*operator, left, right)
                        }
                        _ => true,
                    };
                }
                true
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                self.expr_pure(condition) && self.expr_pure(when_true) && self.expr_pure(when_false)
            }
            ExpressionKind::Call {
                callee,
                type_arguments: _,
                arguments,
                trailing_closure,
                ..
            } => {
                if !self.call_is_pure(callee) {
                    return false;
                }
                if trailing_closure.is_some() {
                    return false;
                }
                arguments.iter().all(|argument| match argument {
                    CallArgument::Expression(expression) => self.expr_pure(expression),
                    CallArgument::Spread(_) => false,
                })
            }
            ExpressionKind::Member {
                object, property, ..
            } => match &object.kind {
                ExpressionKind::Identifier(identifier) => match identifier.name.as_str() {
                    "Math" => true,
                    "Number" => matches!(
                        property.name.as_str(),
                        "MAX_VALUE"
                            | "MIN_VALUE"
                            | "EPSILON"
                            | "MAX_SAFE_INTEGER"
                            | "MIN_SAFE_INTEGER"
                            | "POSITIVE_INFINITY"
                            | "NEGATIVE_INFINITY"
                            | "NaN"
                    ),
                    _ => false,
                },
                _ => false,
            },
            ExpressionKind::Index { object, index, .. } => {
                self.expr_pure(object) && self.static_array_index_pure(object, index)
            }
            ExpressionKind::Template(template) => template
                .expressions
                .iter()
                .all(|expression| self.expr_pure(expression)),
            ExpressionKind::InstanceOf { value, .. } => self.expr_pure(value),
            ExpressionKind::As { .. } => false,
            ExpressionKind::Update { .. }
            | ExpressionKind::Assignment { .. }
            | ExpressionKind::Await(_)
            | ExpressionKind::Yield(_)
            | ExpressionKind::Import(_)
            | ExpressionKind::New { .. } => false,
            ExpressionKind::Class(class) => self.class_expression_pure(class),
            ExpressionKind::Match(match_expression) => {
                if !self.expr_pure(&match_expression.subject) {
                    return false;
                }
                match_expression.arms.iter().all(|arm| {
                    let guard_pure = arm
                        .guard
                        .as_ref()
                        .map(|guard| self.expr_pure(guard))
                        .unwrap_or(true);
                    if !guard_pure {
                        return false;
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => self.expr_pure(expression),
                        MatchArmBody::Block(block) => self.block_pure(block),
                    }
                })
            }
        }
    }

    pub(super) fn class_definition_pure(&mut self, class: &ClassDeclaration) -> bool {
        if let Some(ClassHeritage::Expression(expression)) = &class.extends {
            if !self.expr_pure(expression) {
                return false;
            }
        }
        for member in &class.members {
            if let Some(computed) = member.kind.computed_name() {
                if !self.expr_pure(computed) {
                    return false;
                }
            }
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    if let Some(initializer) = &field.initializer {
                        if !self.expr_pure(initializer) {
                            return false;
                        }
                    }
                }
                ClassMemberKind::StaticBlock(block) if !self.block_pure(&block.body) => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn class_expression_pure(&mut self, class: &ClassExpression) -> bool {
        if let Some(ClassHeritage::Expression(expression)) = &class.extends {
            if !self.expr_pure(expression) {
                return false;
            }
        }
        for member in &class.members {
            if let Some(computed) = member.kind.computed_name() {
                if !self.expr_pure(computed) {
                    return false;
                }
            }
            match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_static => {
                    if let Some(initializer) = &field.initializer {
                        if !self.expr_pure(initializer) {
                            return false;
                        }
                    }
                }
                ClassMemberKind::StaticBlock(block) if !self.block_pure(&block.body) => {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn array_pattern_pure(
        &mut self,
        pattern: &ArrayBindingPattern,
        initializer: Option<&Expression>,
    ) -> bool {
        let Some(initializer) = initializer else {
            return true;
        };
        let ExpressionKind::ArrayLiteral(elements) = &initializer.kind else {
            return false;
        };
        if elements
            .iter()
            .any(|element| matches!(element, ArrayElement::Spread(_)))
        {
            return false;
        }
        if elements.iter().any(|element| match element {
            ArrayElement::Expression(expression) => !self.expr_pure(expression),
            ArrayElement::Hole => false,
            ArrayElement::Spread(_) => true,
        }) {
            return false;
        }
        pattern.elements.iter().all(|element| match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                let default_pure = default_value
                    .as_ref()
                    .map(|value| self.expr_pure(value))
                    .unwrap_or(true);
                default_pure && self.binding_pattern_pure(pattern)
            }
            ArrayBindingElement::Hole(_) => true,
            ArrayBindingElement::Rest(rest) => self.binding_pattern_pure(&rest.pattern),
        })
    }

    pub(super) fn binding_pattern_pure(&mut self, pattern: &BindingPattern) -> bool {
        match pattern {
            BindingPattern::Identifier(_) => true,
            BindingPattern::Array(array) => array.elements.iter().all(|element| match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    default_value
                        .as_ref()
                        .map(|value| self.expr_pure(value))
                        .unwrap_or(true)
                        && self.binding_pattern_pure(pattern)
                }
                ArrayBindingElement::Hole(_) => true,
                ArrayBindingElement::Rest(rest) => self.binding_pattern_pure(&rest.pattern),
            }),
        }
    }

    pub(super) fn block_pure(&mut self, block: &BlockStatement) -> bool {
        self.scopes.push(HashMap::new());
        for statement in &block.statements {
            if !self.stmt_pure(statement) {
                self.scopes.pop();
                return false;
            }
        }
        self.scopes.pop();
        true
    }

    pub(super) fn stmt_pure(&mut self, statement: &Statement) -> bool {
        match &statement.kind {
            StatementKind::Function(_)
            | StatementKind::Interface(_)
            | StatementKind::TypeAlias(_)
            | StatementKind::Annotation(_)
            | StatementKind::Macro(_)
            | StatementKind::DeclareGlobal(_)
            | StatementKind::Import(_)
            | StatementKind::Empty
            | StatementKind::Break(_)
            | StatementKind::Continue(_) => true,
            StatementKind::Class(class) => self.class_definition_pure(class),
            StatementKind::Enum(enum_declaration) => {
                enum_declaration.members.iter().all(|member| {
                    member
                        .initializer
                        .as_ref()
                        .map(|initializer| self.expr_pure(initializer))
                        .unwrap_or(true)
                })
            }
            StatementKind::Namespace(namespace) => {
                self.scopes.push(HashMap::new());
                let pure = namespace
                    .body
                    .iter()
                    .all(|statement| self.stmt_pure(statement));
                self.scopes.pop();
                pure
            }
            StatementKind::Variable(variable) => self.variable_statement_pure(variable),
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    self.stmt_pure(inner)
                }
                ExportKind::DefaultExpression(expression) => self.expr_pure(expression),
                ExportKind::Named { .. } | ExportKind::All { .. } => true,
            },
            StatementKind::Expression(expression) => self.expr_pure(&expression.expression),
            StatementKind::Return(return_statement) => return_statement
                .argument
                .as_ref()
                .map(|argument| self.expr_pure(argument))
                .unwrap_or(true),
            StatementKind::Block(block) => self.block_pure(block),
            StatementKind::If(if_statement) => {
                if !self.expr_pure(&if_statement.condition) {
                    return false;
                }
                if !self.stmt_pure(&if_statement.then_branch) {
                    return false;
                }
                if let Some(else_branch) = &if_statement.else_branch {
                    if !self.stmt_pure(else_branch) {
                        return false;
                    }
                }
                true
            }
            StatementKind::While(_)
            | StatementKind::DoWhile(_)
            | StatementKind::For(_)
            | StatementKind::ForIn(_)
            | StatementKind::ForOf(_)
            | StatementKind::Try(_)
            | StatementKind::Using(_) => false,
        }
    }

    pub(super) fn variable_statement_pure(&mut self, variable: &VariableStatement) -> bool {
        let mut pure = true;
        let mut new_types = Vec::new();
        for declarator in &variable.declarations {
            let initializer_pure = match &declarator.pattern {
                BindingPattern::Identifier(_) => declarator
                    .initializer
                    .as_ref()
                    .map(|initializer| self.expr_pure(initializer))
                    .unwrap_or(true),
                BindingPattern::Array(array) => {
                    self.array_pattern_pure(array, declarator.initializer.as_ref())
                }
            };
            if !initializer_pure {
                pure = false;
            }
            let type_name = declarator
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    declarator
                        .initializer
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            for name in binding_pattern_names(&declarator.pattern) {
                if let Some(type_name) = &type_name {
                    new_types.push((name, type_name.clone()));
                }
            }
        }
        if let Some(scope) = self.scopes.last_mut() {
            for (name, type_name) in new_types {
                scope.insert(name, type_name);
            }
        }
        pure
    }

    pub(super) fn function_body_pure(&mut self, function: &FunctionDeclaration) -> bool {
        if has_compile_time_evaluation(&function.annotations) {
            return true;
        }
        self.scopes.push(HashMap::new());
        for parameter in &function.parameters {
            let type_name = parameter
                .type_node
                .as_ref()
                .and_then(type_node_name)
                .or_else(|| {
                    parameter
                        .default_value
                        .as_ref()
                        .and_then(expression_literal_type)
                });
            for name in binding_pattern_names(&parameter.pattern) {
                if let Some(type_name) = &type_name {
                    self.scopes
                        .last_mut()
                        .expect("function scope")
                        .insert(name, type_name.clone());
                }
            }
            if let Some(default_value) = &parameter.default_value {
                if !self.expr_pure(default_value) {
                    self.scopes.pop();
                    return false;
                }
            }
        }
        let pure = self.block_pure(&function.body);
        self.scopes.pop();
        pure
    }
}

pub(super) fn compute_function_purity(
    modules: &BTreeMap<PathBuf, ModuleInfo>,
) -> BTreeMap<(PathBuf, String), bool> {
    let mut purity: BTreeMap<(PathBuf, String), bool> = BTreeMap::new();
    for (path, info) in modules {
        for statement_index in info
            .file
            .statements
            .iter()
            .enumerate()
            .map(|(index, _)| index)
        {
            let statement = &info.file.statements[statement_index];
            let Some(function) = function_declaration(statement) else {
                continue;
            };
            if has_compile_time_evaluation(&function.annotations) && !function.name.name.is_empty()
            {
                purity.insert((path.clone(), function.name.name.clone()), true);
            }
        }
    }
    loop {
        let mut changed = false;
        for (path, info) in modules {
            for (name, statements) in &info.function_groups {
                let key = (path.clone(), name.clone());
                if purity.get(&key).copied().unwrap_or(false) {
                    continue;
                }
                let all_pure = statements.iter().all(|statement_index| {
                    let statement = &info.file.statements[*statement_index];
                    let Some(function) = function_declaration(statement) else {
                        return false;
                    };
                    if has_compile_time_evaluation(&function.annotations) {
                        return true;
                    }
                    let mut env = PurityEnv::new(info, &purity);
                    env.function_body_pure(function)
                });
                if all_pure && !statements.is_empty() {
                    purity.insert(key, true);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    purity
}

pub(super) fn compute_side_effects(
    modules: &mut BTreeMap<PathBuf, ModuleInfo>,
    purity: &BTreeMap<(PathBuf, String), bool>,
) {
    for info in modules.values_mut() {
        let mut env = PurityEnv::new(info, purity);
        let mut stmt_impure = Vec::with_capacity(info.file.statements.len());
        for statement in &info.file.statements {
            stmt_impure.push(!env.stmt_pure(statement));
        }
        info.direct_side_effects = stmt_impure.iter().any(|impure| *impure);
        info.stmt_impure = stmt_impure;
    }
    let mut side_effectful = modules
        .iter()
        .map(|(path, info)| (path.clone(), info.direct_side_effects))
        .collect::<BTreeMap<_, _>>();
    loop {
        let mut changed = false;
        for (path, info) in modules.iter() {
            if side_effectful.get(path).copied().unwrap_or(false) {
                continue;
            }
            let inherited = info.dependencies.iter().any(|(_, target)| {
                target
                    .as_ref()
                    .and_then(|target| side_effectful.get(target).copied())
                    .unwrap_or(false)
            });
            if inherited {
                side_effectful.insert(path.clone(), true);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (path, info) in modules.iter_mut() {
        info.side_effectful = side_effectful.get(path).copied().unwrap_or(false);
    }
}

pub(super) fn resolve_type_members(
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
    type_name: &str,
    visited: &mut BTreeSet<(PathBuf, String)>,
) -> Option<BTreeSet<String>> {
    let key = (module_info.path.clone(), type_name.to_owned());
    if !visited.insert(key) {
        return Some(BTreeSet::new());
    }
    if let Some(interface) = module_info.interfaces.get(type_name) {
        let mut members = interface.members.clone();
        for base in &interface.bases {
            members.extend(resolve_type_members(module_info, all_infos, base, visited)?);
        }
        return Some(members);
    }
    if let Some(class) = module_info.classes.get(type_name) {
        let mut members = class.members.clone();
        for base in &class.bases {
            members.extend(resolve_type_members(module_info, all_infos, base, visited)?);
        }
        return Some(members);
    }
    if let Some(binding) = module_info.imports.get(type_name) {
        if !binding.is_namespace {
            if let Some(target) = &binding.target {
                if let Some(target_info) = all_infos.get(target) {
                    return resolve_type_members(
                        target_info,
                        all_infos,
                        &binding.imported,
                        visited,
                    );
                }
            }
        }
    }
    None
}

pub(super) fn class_override_info(
    module_info: &ModuleInfo,
    class_name: &str,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> Option<BTreeSet<String>> {
    let class = module_info.classes.get(class_name)?;
    if class.unknown_base {
        return None;
    }
    if class.bases.is_empty() {
        return Some(BTreeSet::new());
    }
    let mut names = BTreeSet::new();
    for base in &class.bases {
        let mut visited = BTreeSet::new();
        let members = resolve_type_members(module_info, all_infos, base, &mut visited)?;
        names.extend(members);
    }
    Some(names)
}

pub(super) fn class_member_kept(
    module_info: &ModuleInfo,
    class_name: &str,
    member: &ClassMember,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    let member_name = class_member_name(&member.kind);
    match &member.kind {
        ClassMemberKind::Constructor(_) | ClassMemberKind::StaticBlock(_) => true,
        ClassMemberKind::Field(_) => true,
        ClassMemberKind::IndexSignature(_) => true,
        ClassMemberKind::Method(method) => {
            let name = member_name.unwrap_or_default();
            if method.modifiers.is_override
                || method.modifiers.is_abstract
                || is_protocol_method(&name)
                || state.member_names.contains(&name)
            {
                return true;
            }
            match class_override_info(module_info, class_name, all_infos) {
                None => true,
                Some(overrides) => overrides.contains(&name),
            }
        }
        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
            let name = member_name.unwrap_or_default();
            if accessor.modifiers.is_override
                || accessor.modifiers.is_abstract
                || is_protocol_method(&name)
                || state.member_names.contains(&name)
            {
                return true;
            }
            match class_override_info(module_info, class_name, all_infos) {
                None => true,
                Some(overrides) => overrides.contains(&name),
            }
        }
    }
}

pub(super) fn export_requests_local_name(
    module_info: &ModuleInfo,
    name: &str,
    state: &ShakeState,
) -> bool {
    if state.all_exports.contains(&module_info.path) {
        return module_info
            .exports
            .values()
            .any(|definition| matches!(definition, ExportDef::Local(local) if local == name));
    }
    state.requested_exports.iter().any(|(path, export_name)| {
        *path == module_info.path
            && matches!(
                module_info.exports.get(export_name),
                Some(ExportDef::Local(local)) if local == name
            )
    })
}

pub(super) fn is_subtype(
    argument: &str,
    parameter: &str,
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    if argument == parameter {
        return true;
    }
    if matches!(parameter, "Object" | "unknown") {
        return true;
    }
    if matches!(argument, "null" | "undefined") {
        return true;
    }
    let mut queue = vec![argument.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(current) = queue.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        let bases = if let Some(class) = module_info.classes.get(&current) {
            class.bases.clone()
        } else if let Some(binding) = module_info.imports.get(&current) {
            if let Some(target) = &binding.target {
                all_infos
                    .get(target)
                    .and_then(|info| info.classes.get(&binding.imported))
                    .map(|class| class.bases.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        for base in bases {
            if base == parameter {
                return true;
            }
            queue.push(base);
        }
    }
    false
}

pub(super) fn overload_accepts(
    function: &FunctionDeclaration,
    site: &CallSite,
    module_info: &ModuleInfo,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> bool {
    if site.has_spread {
        return true;
    }
    let has_rest = function
        .parameters
        .iter()
        .any(|parameter| parameter.is_rest);
    let required = function
        .parameters
        .iter()
        .filter(|parameter| {
            !parameter.is_rest && !parameter.optional && parameter.default_value.is_none()
        })
        .count();
    if site.arg_count < required {
        return false;
    }
    if !has_rest && site.arg_count > function.parameters.len() {
        return false;
    }
    for (index, argument) in site.args.iter().enumerate() {
        let parameter = if index < function.parameters.len() {
            &function.parameters[index]
        } else if let Some(rest) = function
            .parameters
            .last()
            .filter(|parameter| parameter.is_rest)
        {
            rest
        } else {
            return false;
        };
        let ArgInfo::Known(argument_type) = argument else {
            continue;
        };
        let parameter_type = parameter
            .type_node
            .as_ref()
            .and_then(type_node_name)
            .or_else(|| {
                parameter
                    .default_value
                    .as_ref()
                    .and_then(expression_literal_type)
            });
        let Some(parameter_type) = parameter_type else {
            continue;
        };
        if !is_subtype(argument_type, &parameter_type, module_info, all_infos) {
            return false;
        }
    }
    true
}

pub(super) fn selected_function_overloads(
    module_info: &ModuleInfo,
    name: &str,
    state: &ShakeState,
    all_infos: &BTreeMap<PathBuf, ModuleInfo>,
) -> BTreeSet<usize> {
    let Some(group) = module_info.function_groups.get(name) else {
        return BTreeSet::new();
    };
    let all = || group.iter().copied().collect::<BTreeSet<_>>();
    if !state
        .referenced_names
        .contains(&(module_info.path.clone(), name.to_owned()))
        && !group.iter().any(|index| {
            state
                .active_extra
                .contains(&(module_info.path.clone(), *index))
        })
    {
        return BTreeSet::new();
    }
    if state
        .value_refs
        .contains(&(module_info.path.clone(), name.to_owned()))
        || export_requests_local_name(module_info, name, state)
    {
        return all();
    }
    let Some(sites) = state
        .call_sites
        .get(&(module_info.path.clone(), name.to_owned()))
    else {
        return all();
    };
    if sites.is_empty() || sites.iter().any(|site| site.has_spread) {
        return all();
    }
    let mut selected = BTreeSet::new();
    for statement_index in group {
        let statement = &module_info.file.statements[*statement_index];
        let Some(function) = function_declaration(statement) else {
            selected.insert(*statement_index);
            continue;
        };
        if sites
            .iter()
            .any(|site| overload_accepts(function, site, module_info, all_infos))
        {
            selected.insert(*statement_index);
        }
    }
    if selected.is_empty() {
        return all();
    }
    selected
}
