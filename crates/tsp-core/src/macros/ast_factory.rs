//! Macros: ast factory.

use super::*;

pub(super) fn empty_semantic_type(kind: &str) -> SemanticTypeValue {
    let static_kind: &'static str = match kind {
        "Class" => "Class",
        "Keyword" => "Keyword",
        "Literal" => "Literal",
        "Function" => "Function",
        "Union" => "Union",
        "Intersection" => "Intersection",
        "Tuple" => "Tuple",
        "Enum" => "Enum",
        "Interface" => "Interface",
        _ => "Keyword",
    };
    SemanticTypeValue {
        kind: static_kind,
        display: kind.to_owned(),
        data: std::rc::Rc::new(std::cell::RefCell::new(SemanticTypeData::default())),
    }
}

/// Maps a macro-level severity number onto the compiler severity.
///
/// `std/ast` declares `DiagnosticSeverity` with `Info = 0`,
/// `Error = 1` and `Warning = 2`; unknown numbers are treated as errors
/// because an unrecognized severity must never silently downgrade a failure.
pub(super) fn macro_diagnostic_severity(severity: u8) -> DiagnosticSeverity {
    match severity {
        0 => DiagnosticSeverity::Info,
        2 => DiagnosticSeverity::Warning,
        _ => DiagnosticSeverity::Error,
    }
}

pub(super) fn enum_variant_number(value: &MacroValue) -> u8 {
    match value {
        MacroValue::Int(number) => *number as u8,
        MacroValue::UInt(number) => *number as u8,
        MacroValue::Float(number) => *number as u8,
        MacroValue::String(text) => enum_variant_number_from_name(text),
        MacroValue::Opaque(text) => enum_variant_number_from_name(text),
        MacroValue::EnumValue(value) => enum_variant_number_from_name(&value.member),
        _ => 1,
    }
}

fn enum_variant_number_from_name(text: &str) -> u8 {
    match text.rsplit('.').next().unwrap_or(text) {
        "Info" => 0,
        "Error" | "Public" | "Let" | "Positive" | "Increment" | "Assign" | "This" => 1,
        "Warning" | "Protected" | "Const" | "Negation" | "Decrement" => 2,
        "Private" | "LogicalNot" => 3,
        _ => 0,
    }
}

pub(super) fn std_numeric_enum_member(enum_name: &str, member_name: &str) -> Option<i64> {
    let offset: i64 = match enum_name {
        "Month" | "Weekday" => 1,
        _ => 0,
    };
    let members: &[&str] = match enum_name {
        "DiagnosticSeverity" => &["Info", "Error", "Warning"],
        "EvaluationTarget" => &["CompileTime", "Runtime"],
        "PlatformTarget" => &[
            "Windows",
            "MacOS",
            "Linux",
            "Android",
            "IOS",
            "HarmonyOS",
            "OpenHarmony",
            "FreeBSD",
        ],
        "ArchitectureTarget" => &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"],
        "Ordering" => &["Less", "Equal", "Greater", "Unordered"],
        "Month" => &[
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
        "Weekday" => &[
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ],
        "SettleMode" => &["FailFast", "AllSettled"],
        "Base64.Alphabet" => &["Standard", "UrlSafe"],
        "TextEncoding" => &["Utf8"],
        _ => return None,
    };
    members
        .iter()
        .position(|candidate| *candidate == member_name)
        .map(|index| index as i64 + offset)
}

pub(super) fn enum_variant_name(value: &MacroValue) -> Option<String> {
    match value {
        MacroValue::String(text) => Some(text.rsplit('.').next().unwrap_or(text).to_owned()),
        MacroValue::Opaque(text) => Some(text.rsplit('.').next().unwrap_or(text).to_owned()),
        _ => None,
    }
}

pub(super) fn ast_factory_category(node: &str) -> &'static str {
    match node {
        "Identifier" | "QualifiedName" => "Identifier",
        "Annotation" => "Annotation",
        "Parameter" => "Parameter",
        "ClassDeclaration"
        | "InterfaceDeclaration"
        | "EnumDeclaration"
        | "TypeDeclaration"
        | "FunctionDeclaration"
        | "NamespaceDeclaration"
        | "ImportDeclaration"
        | "ExportDeclaration"
        | "ExportDefaultDeclaration" => "Declaration",
        "BlockStatement"
        | "VariableStatement"
        | "TypeStatement"
        | "ReturnStatement"
        | "BreakStatement"
        | "ContinueStatement"
        | "IfStatement"
        | "WhileStatement"
        | "DoWhileStatement"
        | "ForStatement"
        | "ForInStatement"
        | "ForOfStatement"
        | "TryStatement"
        | "ExpressionStatement" => "Statement",
        "IntLiteral"
        | "StringLiteral"
        | "BooleanLiteral"
        | "FloatLiteral"
        | "NullLiteral"
        | "UndefinedLiteral"
        | "ArrayLiteral"
        | "TemplateLiteral"
        | "SpreadExpression"
        | "CallExpression"
        | "MemberExpression"
        | "IndexExpression"
        | "BinaryExpression"
        | "UnaryExpression"
        | "UpdateExpression"
        | "AssignmentExpression"
        | "ConditionalExpression"
        | "InstanceOfExpression"
        | "AsExpression"
        | "ArrowFunctionExpression" => "Expression",
        "TypeReference" | "ArrayType" | "UnionType" | "IntersectionType" | "TupleType"
        | "LiteralType" | "KeywordType" => "TypeNode",
        "IdentifierPattern"
        | "WildcardPattern"
        | "LiteralPattern"
        | "FloatConstantPattern"
        | "TypePattern"
        | "OrPattern"
        | "ArrayPattern"
        | "EnumPattern" => "Pattern",
        "AnnotationDeclaration" | "DeclareGlobalDeclaration" => "Declaration",
        "ClassFieldDeclaration"
        | "ClassMethodDeclaration"
        | "ClassGetterDeclaration"
        | "ClassSetterDeclaration"
        | "ClassConstructorDeclaration"
        | "StaticBlockDeclaration" => "ClassMember",
        "InterfaceFieldDeclaration"
        | "InterfaceMethodDeclaration"
        | "InterfaceGetterDeclaration"
        | "InterfaceSetterDeclaration"
        | "InterfaceCallSignature"
        | "InterfaceConstructSignature" => "InterfaceMember",
        "GeneratorFunctionExpression"
        | "MatchExpression"
        | "AwaitExpression"
        | "YieldExpression"
        | "ImportExpression"
        | "QuoteExpression" => "Expression",
        "TypeQuery" | "IndexedAccessType" | "InferType" | "TypeMatch" | "ConditionalType"
        | "ParenthesizedType" => "TypeNode",
        "MatchArm" | "TypeMatchArm" => "Node",
        _ => "Node",
    }
}

pub(super) fn ast_factory_source_arg(
    arguments: &[MacroValue],
    index: usize,
    span: Span,
) -> MacroResult<String> {
    let value = arguments.get(index).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-argument-type",
            format!("missing factory argument #{}", index + 1),
        )
    })?;
    macro_value_source(value, span)
}

pub(super) fn macro_value_source(value: &MacroValue, span: Span) -> MacroResult<String> {
    Ok(match value {
        MacroValue::String(text) => format!("{:?}", text),
        MacroValue::UnpairedString(_) => return Err(unpaired_string_error(span, "AST factory")),
        MacroValue::Float(number) => format_number(*number),
        MacroValue::Int(value) => value.to_string(),
        MacroValue::Boolean(value) => value.to_string(),
        MacroValue::Null => "null".to_owned(),
        MacroValue::Undefined | MacroValue::Void => "undefined".to_owned(),
        MacroValue::Node(node) => node_to_source(node),
        MacroValue::Array(values) => {
            let mut items = Vec::new();
            for value in values.snapshot().iter() {
                items.push(macro_value_source(value, span)?);
            }
            format!("[{}]", items.join(", "))
        }
        other => enum_variant_name(other).unwrap_or_else(|| other.type_description().to_owned()),
    })
}

pub(super) fn synthesize_ast_factory_source(
    node: &str,
    args: &[MacroValue],
    span: Span,
) -> MacroResult<String> {
    let a = |i: usize| ast_factory_source_arg(args, i, span);
    let opt = |i: usize| -> MacroResult<Option<String>> {
        match args.get(i) {
            None | Some(MacroValue::Undefined) | Some(MacroValue::Null) => Ok(None),
            _ => a(i).map(Some),
        }
    };
    let boolean = |i: usize| args.get(i).is_some_and(truthy);
    let id = |i: usize| match args.get(i) {
        Some(MacroValue::String(s)) => Ok(s.clone()),
        _ => a(i),
    };
    let ok = |source: String| Ok(source);
    let array_sources = |i: usize| -> Vec<String> {
        match args.get(i) {
            Some(MacroValue::Array(list)) => list
                .snapshot()
                .iter()
                .filter_map(|value| match value {
                    MacroValue::Node(node) => Some(node_to_source(node)),
                    MacroValue::String(text) => Some(text.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    let parameters = |i: usize| -> String { array_sources(i).join(", ") };
    match node {
        "QualifiedName" => ok(format!("{}::{}", a(0)?, a(1)?)),
        "Interpolation" => ok(format!("${}{}", if boolean(1) { "..." } else { "" }, a(0)?)),
        "Annotation" => {
            let mut source = format!("@{}", a(0)?);
            if let Some(list) = opt(1)? {
                source.push_str(&list);
            }
            ok(source)
        }
        "Parameter" => {
            let mut source = String::new();
            if args
                .get(3)
                .is_some_and(|value| !matches!(value, MacroValue::Undefined))
            {
                if let Some(modifier) = enum_variant_name(&args[3]) {
                    source.push_str(&modifier.to_lowercase());
                    source.push(' ');
                }
            }
            let pattern = opt(2)?;
            let pattern_text = a(0)?;
            source.push_str(&pattern.map_or(pattern_text.clone(), |p| {
                format!("{} = {}", pattern_text, p)
            }));
            if let Some(ty) = opt(1)? {
                source.push_str(&format!(": {}", ty));
            }
            ok(source)
        }
        "TypeParameter" => {
            let mut source = a(0)?;
            if let Some(c) = opt(1)? {
                source.push_str(&format!(" extends {}", c));
            }
            if let Some(d) = opt(2)? {
                source.push_str(&format!(" = {}", d));
            }
            ok(source)
        }
        "ClassDeclaration" => {
            let mut source = String::from("class ");
            source.push_str(&id(0)?);
            if let Some(tp) = opt(2)? {
                source.push_str(&tp);
            }
            source.push_str(" { ");
            if let Some(m) = opt(1)? {
                source.push_str(m.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" }");
            ok(source)
        }
        "InterfaceDeclaration" => {
            let mut source = format!("interface {} ", id(0)?);
            if let Some(tp) = opt(2)? {
                source.push_str(&tp);
                source.push(' ');
            }
            source.push_str("{ ");
            if let Some(m) = opt(1)? {
                source.push_str(m.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" }");
            ok(source)
        }
        "EnumDeclaration" => ok(format!(
            "enum {} {{ {} }}",
            id(0)?,
            opt(1)?.map_or_else(Default::default, |m| m
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "EnumMember" => ok(format!(
            "{}{}",
            id(0)?,
            opt(2)?.map_or_else(Default::default, |v| format!(" = {}", v))
        )),
        "TypeDeclaration" | "TypeStatement" => ok(format!(
            "type {} = {}",
            id(0)?,
            if node == "TypeDeclaration" {
                a(1)?
                    .trim_matches(|c| c == '{' || c == '}')
                    .trim()
                    .to_owned()
            } else {
                a(1)?
            }
        )),
        "FunctionDeclaration" => {
            let mut source = String::new();
            if boolean(4) {
                source.push_str("async ");
            }
            source.push_str("function ");
            if let Some(name) = opt(0)? {
                source.push_str(&if matches!(args.first(), Some(MacroValue::String(_))) {
                    id(0)?
                } else {
                    name
                });
            }
            if let Some(tp) = opt(3)? {
                source.push_str(&tp);
            }
            source.push('(');
            if let Some(p) = args.get(1).and_then(|v| v.as_array()) {
                let mut ps = Vec::new();
                for v in p.snapshot().iter() {
                    ps.push(macro_value_source(v, span)?);
                }
                source.push_str(&ps.join(", "));
            }
            source.push(')');
            if let Some(r) = opt(4)? {
                source.push_str(&format!(": {}", r));
            }
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "MacroDeclaration" => {
            let mut source = String::from("macro ");
            source.push_str(&id(0)?);
            if let Some(tp) = opt(3)? {
                source.push_str(&tp);
            }
            source.push('(');
            if let Some(p) = args.get(1).and_then(|v| v.as_array()) {
                let mut ps = Vec::new();
                for v in p.snapshot().iter() {
                    ps.push(macro_value_source(v, span)?);
                }
                source.push_str(&ps.join(", "));
            }
            source.push(')');
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "NamespaceDeclaration" => ok(format!(
            "namespace {} {{ {} }}",
            id(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ImportDeclaration" => {
            let mut source = String::from("import ");
            if boolean(4) {
                source.push_str("type ");
            }
            if let Some(d) = opt(2)? {
                source.push_str(&d);
                source.push_str(", ");
            }
            if let Some(n) = opt(3)? {
                source.push_str(&format!("* as {} ", n));
            }
            if let Some(s) = opt(1)? {
                source.push_str(&s);
            }
            source.push_str(" from ");
            source.push_str(&a(0)?);
            ok(source)
        }
        "ImportSpecifier" => {
            let imported = a(0)?;
            ok(format!(
                "{}{}",
                opt(1)?.map_or(format!("{} as {}", imported, "{local}"), |l| format!(
                    "{} as {}",
                    imported, l
                )),
                if boolean(2) { " type" } else { "" }
            )
            .replace("{local}", &opt(1)?.unwrap_or_default()))
        }
        "ExportDeclaration" => {
            let mut source = String::from("export ");
            if boolean(1) {
                source.push_str("type ");
            }
            if boolean(2) {
                source.push('*');
            } else if let Some(s) = opt(0)? {
                source.push_str(&s);
            }
            if let Some(f) = opt(3)? {
                source.push_str(&format!(" from {}", f));
            }
            ok(source)
        }
        "ExportSpecifier" => ok(format!(
            "{}{}{}",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |e| format!(" as {}", e)),
            if boolean(2) { " type" } else { "" }
        )),
        "ExportDefaultDeclaration" => ok(format!("export default {}", a(0)?)),
        "BlockStatement" => ok(format!(
            "{{ {} }}",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "VariableStatement" => {
            let kind = args
                .first()
                .and_then(enum_variant_name)
                .unwrap_or_else(|| "let".to_owned())
                .to_lowercase();
            let mut source = format!("{} {}", kind, a(1)?);
            if let Some(t) = opt(2)? {
                source.push_str(&format!(": {}", t));
            }
            if let Some(i) = opt(3)? {
                source.push_str(&format!(" = {}", i));
            }
            ok(source)
        }
        "IfStatement" => ok(format!(
            "if ({}) {} {}",
            a(0)?,
            a(1)?,
            opt(2)?.map_or_else(Default::default, |e| format!("else {}", e))
        )),
        "WhileStatement" => ok(format!("while ({}) {}", a(0)?, a(1)?)),
        "DoWhileStatement" => ok(format!("do {} while ({})", a(1)?, a(0)?)),
        "ForStatement" => {
            let init = match args.first() {
                None | Some(MacroValue::Undefined) | Some(MacroValue::Null) => String::new(),
                Some(_) => a(0)?,
            };
            ok(format!(
                "for ({}; {}; {}) {}",
                init,
                opt(1)?.unwrap_or_default(),
                opt(2)?.unwrap_or_default(),
                a(3)?
            ))
        }
        "ForInStatement" => ok(format!("for (const {} in {}) {}", a(0)?, a(1)?, a(2)?)),
        "ForOfStatement" => ok(format!(
            "for {}(const {} of {}) {}",
            if boolean(3) { "await " } else { "" },
            a(0)?,
            a(1)?,
            a(2)?
        )),
        "ReturnStatement" => ok(format!(
            "return{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "BreakStatement" => ok(format!(
            "break{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "ContinueStatement" => ok(format!(
            "continue{}",
            opt(0)?.map_or_else(Default::default, |v| format!(" {}", v))
        )),
        "TryStatement" => ok(format!(
            "try {} {} {}",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned()),
            opt(2)?.map_or_else(Default::default, |f| format!("finally {}", f))
        )),
        "CatchClause" => ok(format!(
            "catch{} {}",
            opt(0)?.map_or_else(Default::default, |p| format!(" ({})", p)),
            opt(2)?.unwrap_or_else(|| "{ }".to_owned())
        )),
        "ExpressionStatement" => ok(format!("{};", a(0)?)),
        "IntLiteral" => ok(match args.first() {
            Some(MacroValue::Int(n)) => n.to_string(),
            _ => a(0)?,
        }),
        "FloatLiteral" => ok(match args.first() {
            Some(MacroValue::Float(n)) => format_number(*n),
            _ => a(0)?,
        }),
        "StringLiteral" => ok(a(0)?),
        "BooleanLiteral" => ok(a(0)?),
        "RegExpLiteral" => {
            let pattern = match args.first() {
                Some(MacroValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            let flags = match args.get(1) {
                Some(MacroValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            ok(format!("/{}/{}", pattern, flags))
        }
        "NullLiteral" => ok("null".to_owned()),
        "UndefinedLiteral" => ok("undefined".to_owned()),
        "ArrayLiteral" => ok(format!(
            "[{}]",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "TemplateLiteral" => {
            let quasis = match args.first().and_then(|v| v.as_array()) {
                Some(list) => list
                    .snapshot()
                    .iter()
                    .filter_map(|v| match v {
                        MacroValue::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                None => Vec::new(),
            };
            let interps = match args.get(1) {
                Some(MacroValue::Array(list)) => list
                    .snapshot()
                    .iter()
                    .filter_map(|v| {
                        if let MacroValue::Node(n) = v {
                            Some(node_to_source(n))
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<String>>(),
                _ => Vec::new(),
            };
            let mut source = String::from("`");
            for (i, q) in quasis.iter().enumerate() {
                source.push_str(q);
                if let Some(e) = interps.get(i) {
                    source.push_str("${");
                    source.push_str(e);
                    source.push('}');
                }
            }
            source.push('`');
            ok(source)
        }
        "SpreadExpression" => ok(format!("...{}", a(0)?)),
        "ThisExpression" => ok("this".to_owned()),
        "SuperExpression" => ok("super".to_owned()),
        "ParenthesizedExpression" => ok(format!("({})", a(0)?)),
        "UnaryExpression" => {
            let op = match args.first().and_then(enum_variant_name).as_deref() {
                Some("Positive") => "+",
                Some("Negation") => "-",
                Some("LogicalNot") => "!",
                Some("BitwiseNot") => "~",
                _ => "~",
            };
            ok(format!("{}{}", op, a(1)?))
        }
        "UpdateExpression" => {
            let op = if enum_variant_name(args.first().unwrap_or(&MacroValue::Undefined)).as_deref()
                == Some("Decrement")
            {
                "--"
            } else {
                "++"
            };
            ok(if boolean(2) {
                format!("{}{}", op, a(1)?)
            } else {
                format!("{}{}", a(1)?, op)
            })
        }
        "BinaryExpression" => {
            let op = match args.get(1).and_then(enum_variant_name).as_deref() {
                Some("Add") => "+",
                Some("Subtract") => "-",
                Some("Multiply") => "*",
                Some("Divide") => "/",
                Some("Remainder") => "%",
                Some("Exponent") => "**",
                Some("Equal") | Some("NotEqual") => {
                    if args.get(3).is_some_and(truthy) {
                        if enum_variant_name(&args[1]).as_deref() == Some("Equal") {
                            "==="
                        } else {
                            "!=="
                        }
                    } else if enum_variant_name(&args[1]).as_deref() == Some("Equal") {
                        "=="
                    } else {
                        "!="
                    }
                }
                Some("Less") => "<",
                Some("LessEqual") => "<=",
                Some("Greater") => ">",
                Some("GreaterEqual") => ">=",
                Some("LogicalAnd") => "&&",
                Some("LogicalOr") => "||",
                Some("NullishCoalescing") => "??",
                _ => "+",
            };
            ok(format!("{} {} {}", a(0)?, op, a(2)?))
        }
        "AssignmentExpression" => {
            let op = match args.get(1).and_then(enum_variant_name).as_deref() {
                Some("AddAssign") => "+=",
                Some("SubtractAssign") => "-=",
                _ => "=",
            };
            ok(format!("{} {} {}", a(0)?, op, a(2)?))
        }
        "ConditionalExpression" => ok(format!("{} ? {} : {}", a(0)?, a(1)?, a(2)?)),
        "InstanceOfExpression" => ok(format!("{} instanceof {}", a(0)?, a(1)?)),
        "AsExpression" => ok(format!("{} as {}", a(0)?, a(1)?)),
        "MemberExpression" => ok(format!(
            "{}{}{}",
            a(0)?,
            if boolean(2) { "?." } else { "." },
            a(1)?
        )),
        "IndexExpression" => ok(format!(
            "{}{}[{}]",
            a(0)?,
            if boolean(2) { "?." } else { "" },
            a(1)?
        )),
        "CallExpression" => ok(format!(
            "{}({})",
            a(0)?,
            opt(1)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrowFunctionExpression" => {
            let mut ps = Vec::new();
            if let Some(MacroValue::Array(list)) = args.first() {
                for p in list.snapshot().iter() {
                    ps.push(macro_value_source(p, span)?);
                }
            }
            let body = opt(1)?.unwrap_or_else(|| "{}".to_owned());
            ok(format!(
                "{}({}) => {}",
                if boolean(3) { "async " } else { "" },
                ps.join(", "),
                body
            ))
        }
        "TypeReference" => {
            let mut source = match args.first() {
                Some(MacroValue::String(name)) => name.clone(),
                _ => a(0)?,
            };
            if let Some(ta) = opt(1)? {
                source.push_str(&ta);
            }
            ok(source)
        }
        "UnionType" => ok(format!(
            "({})",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "IntersectionType" => ok(format!(
            "({})",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrayType" => ok(format!(
            "{}{}",
            if boolean(1) { "readonly " } else { "" },
            match a(0)? {
                s if s.ends_with(')') => s,
                s => format!("({})", s),
            }
        ) + "[]"),
        "TupleType" => ok(format!(
            "{}[{}{}]",
            if boolean(1) { "readonly " } else { "" },
            "",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "TupleElement" => ok(format!(
            "{}{}{}",
            if boolean(2) { "..." } else { "" },
            a(0)?,
            if boolean(1) { "?" } else { "" }
        )),
        "LiteralType" => ok(a(0)?),
        "KeywordType" => {
            let kind = args
                .first()
                .and_then(enum_variant_name)
                .unwrap_or_else(|| "unknown".to_owned());
            ok(match kind.as_str() {
                "Unknown" => "unknown",
                "Never" => "never",
                "Void" => "void",
                "This" => "this",
                _ => "unknown",
            }
            .to_owned())
        }
        "IdentifierPattern" => ok(format!(
            "{}{}",
            if boolean(1) { "mut " } else { "" },
            id(0)?
        )),
        "WildcardPattern" => ok("_".to_owned()),
        "LiteralPattern" => ok(a(0)?),
        "FloatConstantPattern" => ok(match args.first().and_then(enum_variant_name).as_deref() {
            Some("NaN") => "NaN",
            Some("Infinity") => "Infinity",
            Some("NegativeInfinity") => "-Infinity",
            _ => "NaN",
        }
        .to_owned()),
        "TypePattern" => {
            let mut source = if boolean(2) {
                "mut ".to_owned()
            } else {
                String::new()
            };
            if let Some(id) = opt(1)? {
                source.push_str(&format!("{}: ", id));
            }
            let _ = a(0);
            source.push_str(&a(0)?);
            ok(source)
        }
        "OrPattern" => ok(format!(
            "|{}",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "ArrayPattern" => ok(format!(
            "[{}]",
            opt(0)?.map_or_else(Default::default, |s| s
                .trim_matches(|c| c == '[' || c == ']')
                .to_owned())
        )),
        "EnumPattern" => {
            let mut source = a(0)?;
            if let Some(p) = opt(1)? {
                source.push_str(&format!(
                    "({})",
                    p.trim_matches(|c| c == '[' || c == ']').to_owned()
                ));
            }
            ok(source)
        }
        "AnnotationDeclaration" => {
            let mut source = String::new();
            for annotation in array_sources(2) {
                source.push_str(&annotation);
                source.push(' ');
            }
            source.push_str("annotation ");
            source.push_str(&id(0)?);
            if let Some(list) = opt(1)? {
                source.push_str(list.trim_matches(|c| c == '[' || c == ']'));
            }
            source.push_str(" { }");
            ok(source)
        }
        "DeclareGlobalDeclaration" => {
            let mut source = String::from("declare global { ");
            for statement in array_sources(0) {
                source.push_str(&statement);
                source.push(' ');
            }
            source.push('}');
            ok(source)
        }
        "ClassFieldDeclaration" => {
            let mut source = id(0)?;
            if let Some(type_node) = opt(1)? {
                source.push_str(&format!(": {type_node}"));
            }
            if let Some(initializer) = opt(2)? {
                source.push_str(&format!(" = {initializer}"));
            }
            ok(source)
        }
        "ClassMethodDeclaration" => {
            let mut source = id(0)?;
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            if let Some(return_type) = opt(3)? {
                source.push_str(&format!(": {return_type}"));
            }
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassGetterDeclaration" => {
            let mut source = format!("get {}", id(0)?);
            if let Some(return_type) = opt(2)? {
                source.push_str(&format!("(): {return_type}"));
            }
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassSetterDeclaration" => {
            let mut source = format!("set {}", id(0)?);
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(2)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "ClassConstructorDeclaration" => {
            let mut source = String::from("constructor(");
            source.push_str(&parameters(0));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "StaticBlockDeclaration" => ok(format!(
            "static {}",
            opt(0)?.unwrap_or_else(|| "{ }".to_owned())
        )),
        "InterfaceFieldDeclaration" => ok(format!("{}: {}", id(0)?, a(1)?)),
        "InterfaceMethodDeclaration" => {
            let mut source = id(0)?;
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            if let Some(return_type) = opt(2)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "InterfaceGetterDeclaration" => {
            let mut source = format!("get {}", id(0)?);
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!("(): {return_type}"));
            }
            ok(source)
        }
        "InterfaceSetterDeclaration" => {
            let mut source = format!("set {}", id(0)?);
            source.push('(');
            source.push_str(&parameters(1));
            source.push(')');
            ok(source)
        }
        "InterfaceCallSignature" => {
            let mut source = String::from("(");
            source.push_str(&parameters(0));
            source.push(')');
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "InterfaceConstructSignature" => {
            let mut source = String::from("new (");
            source.push_str(&parameters(0));
            source.push(')');
            if let Some(return_type) = opt(1)? {
                source.push_str(&format!(": {return_type}"));
            }
            ok(source)
        }
        "GeneratorFunctionExpression" => {
            let mut source = String::new();
            if boolean(3) {
                source.push_str("async ");
            }
            source.push_str("function*");
            if let Some(type_parameters) = opt(2)? {
                if !type_parameters
                    .trim_matches(|c| c == '[' || c == ']')
                    .is_empty()
                {
                    source.push_str(&type_parameters);
                }
            }
            source.push('(');
            source.push_str(&parameters(0));
            source.push(')');
            source.push(' ');
            source.push_str(&opt(1)?.unwrap_or_else(|| "{ }".to_owned()));
            ok(source)
        }
        "MatchExpression" => {
            let mut source = format!("match ({}) {{ ", a(0)?);
            source.push_str(&array_sources(1).join(", "));
            source.push_str(" }");
            ok(source)
        }
        "MatchArm" => {
            let mut source = a(0)?;
            if let Some(guard) = opt(2)? {
                source.push_str(&format!(" if {guard}"));
            }
            source.push_str(" => ");
            source.push_str(&a(1)?);
            ok(source)
        }
        "AwaitExpression" => ok(format!("await {}", a(0)?)),
        "YieldExpression" => {
            let mut source = String::from("yield");
            if boolean(1) {
                source.push('*');
            }
            if let Some(value) = opt(0)? {
                source.push(' ');
                source.push_str(&value);
            }
            ok(source)
        }
        "ImportExpression" => ok(format!("import({})", a(0)?)),
        "QuoteExpression" => ok(format!("quote {{ {} }}", a(0)?)),
        "TypeQuery" => ok(format!("typeof {}", id(0)?)),
        "IndexedAccessType" => ok(format!("{}[{}]", a(0)?, a(1)?)),
        "InferType" => {
            let mut source = format!("infer {}", id(0)?);
            if let Some(constraint) = opt(1)? {
                source.push_str(&format!(" extends {constraint}"));
            }
            ok(source)
        }
        "TypeMatch" => {
            let mut source = format!("match ({}) {{ ", a(0)?);
            source.push_str(&array_sources(1).join(", "));
            source.push_str(" }");
            ok(source)
        }
        "TypeMatchArm" => {
            let mut source = a(0)?;
            if let Some(guard) = opt(2)? {
                source.push_str(&format!(" if {guard}"));
            }
            source.push_str(" => ");
            source.push_str(&a(1)?);
            ok(source)
        }
        "ConditionalType" => ok(format!(
            "{} extends {} ? {} : {}",
            a(0)?,
            a(1)?,
            a(2)?,
            a(3)?
        )),
        "ParenthesizedType" => ok(format!("({})", a(0)?)),
        _ => Err(MacroError::new(
            span,
            "macro-unsupported",
            format!("unknown AST factory `{node}.create`"),
        )),
    }
}

pub(super) fn node_to_source(node: &MacroNode) -> String {
    match node {
        MacroNode::Identifier(identifier) => identifier.name.clone(),
        MacroNode::SourceFile(file) => file
            .statements
            .iter()
            .map(|statement| node_to_source(&MacroNode::Statement(Box::new(statement.clone()))))
            .collect::<Vec<_>>()
            .join("\n"),
        MacroNode::Type(type_node) => type_node_to_source(type_node),
        MacroNode::Pattern(pattern) => pattern_to_source(pattern),
        MacroNode::Annotation(annotation) => format!(
            "@{}",
            expression_to_source(&Expression {
                span: annotation.span,
                kind: ExpressionKind::Identifier(
                    annotation
                        .name
                        .segments
                        .last()
                        .cloned()
                        .unwrap_or_else(|| Identifier::new(annotation.span, ""))
                )
            })
        ),
        MacroNode::Parameter(parameter) => parameter_to_source(parameter),
        MacroNode::ClassMember(member) => class_member_to_source(member),
        MacroNode::InterfaceMember(member) => interface_member_to_source(member),
        MacroNode::Import(import) => format!("import \"{}\"", import.source.value),
        MacroNode::Statement(statement) => statement_to_source(statement),
        MacroNode::Expression(expression) => expression_to_source(expression),
    }
}

pub(super) fn literal_to_source(literal: &ExpressionKind) -> Option<String> {
    Some(match literal {
        ExpressionKind::IntLiteral(text) => text.clone(),
        ExpressionKind::FloatLiteral(text) => text.clone(),
        ExpressionKind::StringLiteral(text) => format!("{:?}", text.value),
        ExpressionKind::BooleanLiteral(value) => value.to_string(),
        ExpressionKind::NullLiteral => "null".to_owned(),
        ExpressionKind::UndefinedLiteral => "undefined".to_owned(),
        _ => return None,
    })
}

/// Records an in-place array mutation so it can be written back onto the
/// node that owns the array once the macro finishes.
pub(super) fn register_array_mutation(
    mutations: &std::rc::Rc<std::cell::RefCell<Vec<ArrayMutation>>>,
    container: &MacroNode,
    property: &str,
    value: &MacroValue,
) {
    let MacroValue::Array(array) = value else {
        return;
    };
    if !matches!(
        property,
        "statements" | "members" | "parameters" | "arguments"
    ) {
        return;
    }
    mutations.borrow_mut().push(ArrayMutation {
        container: node_to_source(container),
        property: property.to_owned(),
        array: array.clone(),
    });
}

pub(super) fn take_array_mutations(
    mutations: &mut Vec<ArrayMutation>,
    container: &str,
) -> Vec<ArrayMutation> {
    let matching = mutations
        .iter()
        .filter(|mutation| mutation.container == container)
        .cloned()
        .collect();
    mutations.retain(|mutation| mutation.container != container);
    matching
}

pub(super) fn collect_statements(array: &EvalArray<MacroValue>) -> Vec<Statement> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Statement(statement)) => Some((**statement).clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn collect_class_members(array: &EvalArray<MacroValue>) -> Vec<ClassMember> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::ClassMember(member)) => Some(member.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn collect_parameters(array: &EvalArray<MacroValue>) -> Vec<Parameter> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Parameter(parameter)) => Some(parameter.clone()),
            _ => None,
        })
        .collect()
}

pub(super) fn collect_call_arguments(array: &EvalArray<MacroValue>) -> Vec<CallArgument> {
    array
        .snapshot()
        .iter()
        .filter_map(|value| match value {
            MacroValue::Node(MacroNode::Expression(expression)) => {
                Some(CallArgument::Expression((**expression).clone()))
            }
            _ => None,
        })
        .collect()
}
