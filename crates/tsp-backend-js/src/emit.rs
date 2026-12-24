//! Statement and expression emission for the JavaScript backend.

mod emitter;

use std::collections::{BTreeSet, HashMap};
use tsp::ast::*;
use tsp::ast_helpers::{collect_binding_names, statement_kind_label as statement_kind_name};
use tsp::{Diagnostic, Span};

use crate::modules::{class_member_name_text, DefaultMember, DefaultMemberKind, InterfaceDefaults};
use crate::runtime::*;
use crate::{js_string, reserved_word, unbindable_name, ProcessBindings, PROCESS_MODULE};

pub(crate) struct BundleContext {
    pub module_var: String,
    pub imports: HashMap<String, String>,
    /// The exports of every relative module this module depends on, keyed by
    /// the module specifier as it is written in the source.
    pub import_exports: HashMap<String, crate::modules::ModuleExports>,
    pub exports: Vec<BundleExport>,
}

pub(crate) enum BundleExport {
    Entry(String, String),
    Star(String),
}

struct NamespaceScope {
    target: String,
    members: BTreeSet<String>,
}

pub(crate) struct Emitter {
    pub(crate) out: String,
    pub(crate) indent: usize,
    pub(crate) diagnostics: Vec<Diagnostic>,
    runtime: Runtime,
    used_names: BTreeSet<String>,
    fresh_names: BTreeSet<String>,
    interfaces: InterfaceDefaults,
    interface_names: BTreeSet<String>,
    class_names: BTreeSet<String>,
    method_names: BTreeSet<String>,
    enums: HashMap<String, bool>,
    existing_values: BTreeSet<String>,
    compile_time_names: BTreeSet<String>,
    declared_namespaces: BTreeSet<String>,
    namespace_members: HashMap<String, BTreeSet<String>>,
    namespace_scopes: Vec<NamespaceScope>,
    live_bindings: HashMap<String, String>,
    local_scopes: Vec<BTreeSet<String>>,
    length_receivers: Vec<BTreeSet<String>>,
    size_receivers: Vec<BTreeSet<String>>,
    match_yield: bool,
    temp_counter: usize,
    operators_enabled: bool,
    pub(crate) process_bindings: ProcessBindings,
    bundle: Option<BundleContext>,
    needed_interfaces: BTreeSet<String>,
    fn_type_params: Vec<Vec<String>>,
    class_type_params: Vec<Vec<String>>,
    return_types: Vec<Option<TypeNode>>,
    overload_spans: HashMap<String, Vec<Span>>,
    overload_declarations: HashMap<(String, Span), FunctionDeclaration>,
    exported_overload_names: BTreeSet<String>,
    emitted_overload_wrappers: BTreeSet<String>,
}

struct CompiledPattern {
    condition: String,
    bindings: Vec<(String, String)>,
}

fn join_and(conditions: &[String]) -> String {
    let parts: Vec<String> = conditions
        .iter()
        .filter(|condition| !condition.is_empty())
        .map(|condition| format!("({condition})"))
        .collect();
    if parts.is_empty() {
        String::new()
    } else if parts.len() == 1 {
        parts[0].clone()
    } else {
        parts.join(" && ")
    }
}

fn collect_parameter_names(parameters: &[Parameter], out: &mut BTreeSet<String>) {
    for parameter in parameters {
        collect_pattern_names(&parameter.pattern, out);
    }
}

fn collect_pattern_names(pattern: &BindingPattern, out: &mut BTreeSet<String>) {
    out.extend(tsp::ast_helpers::binding_pattern_names(pattern));
}

fn collect_declared_names(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        match &statement.kind {
            StatementKind::Function(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Class(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Enum(declaration) => {
                out.insert(declaration.name.name.clone());
            }
            StatementKind::Variable(declaration) => {
                for declarator in &declaration.declarations {
                    collect_pattern_names(&declarator.pattern, out);
                }
            }
            StatementKind::Namespace(namespace) => {
                if let Some(first) = namespace.name.segments.first() {
                    out.insert(first.name.clone());
                }
            }
            StatementKind::Export(declaration) => match &declaration.kind {
                ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                    collect_declared_names(std::slice::from_ref(inner.as_ref()), out);
                }
                _ => {}
            },
            StatementKind::Block(block) => collect_declared_names(&block.statements, out),
            _ => {}
        }
    }
}

fn collect_exported_names(statements: &[Statement], out: &mut BTreeSet<String>) {
    for statement in statements {
        let StatementKind::Export(declaration) = &statement.kind else {
            continue;
        };
        let inner = match &declaration.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                inner.as_ref()
            }
            _ => continue,
        };
        collect_declared_names(std::slice::from_ref(inner), out);
    }
}

fn pattern_literal_text(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Int(text) => int_literal_text(text),
        PatternLiteral::Float(text) => float_literal_text(text),
        PatternLiteral::String(string) => js_string(&string.value),
        PatternLiteral::Boolean(value) => value.to_string(),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "void 0".to_owned(),
    }
}

fn type_literal_text(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => js_string(&string.value),
        TypeLiteral::Int(text) => int_literal_text(text),
        TypeLiteral::Float(text) => float_literal_text(text),
        TypeLiteral::Boolean(value) => value.to_string(),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "void 0".to_owned(),
    }
}

fn int_literal_text(text: &str) -> String {
    let normalized = text.replace('_', "");
    if normalized.ends_with('n') || normalized.ends_with('N') {
        normalized
    } else {
        format!("{normalized}n")
    }
}

fn float_literal_text(text: &str) -> String {
    text.replace('_', "")
}

fn describe_type(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => name.name.clone(),
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .iter()
            .map(|segment| segment.name.clone())
            .collect::<Vec<_>>()
            .join("."),
        TypeNodeKind::Array(_) => "Array".to_owned(),
        TypeNodeKind::Union(_) => "union".to_owned(),
        TypeNodeKind::Intersection(_) => "intersection".to_owned(),
        _ => "type".to_owned(),
    }
}

fn binary_operator_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Exponent => "**",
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
        BinaryOperator::NullishCoalescing => "??",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
    }
}

fn compound_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::AddAssign => "+",
        AssignmentOperator::SubtractAssign => "-",
        AssignmentOperator::MultiplyAssign => "*",
        AssignmentOperator::DivideAssign => "/",
        AssignmentOperator::RemainderAssign => "%",
        AssignmentOperator::ExponentAssign => "**",
        AssignmentOperator::BitwiseAndAssign => "&",
        AssignmentOperator::BitwiseOrAssign => "|",
        AssignmentOperator::BitwiseXorAssign => "^",
        AssignmentOperator::ShiftLeftAssign => "<<",
        AssignmentOperator::ShiftRightAssign => ">>",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>",
        _ => "=",
    }
}

fn assignment_operator_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::Assign => "=",
        AssignmentOperator::AddAssign => "+=",
        AssignmentOperator::SubtractAssign => "-=",
        AssignmentOperator::MultiplyAssign => "*=",
        AssignmentOperator::DivideAssign => "/=",
        AssignmentOperator::RemainderAssign => "%=",
        AssignmentOperator::ExponentAssign => "**=",
        AssignmentOperator::LogicalAndAssign => "&&=",
        AssignmentOperator::LogicalOrAssign => "||=",
        AssignmentOperator::NullishAssign => "??=",
        AssignmentOperator::BitwiseAndAssign => "&=",
        AssignmentOperator::BitwiseOrAssign => "|=",
        AssignmentOperator::BitwiseXorAssign => "^=",
        AssignmentOperator::ShiftLeftAssign => "<<=",
        AssignmentOperator::ShiftRightAssign => ">>=",
        AssignmentOperator::UnsignedShiftRightAssign => ">>>=",
    }
}
