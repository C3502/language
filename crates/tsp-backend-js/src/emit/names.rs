//! Identifier allocation and literal formatting for the JavaScript emitter.
//!
//! Every generated name flows through [`NameAllocator`], which sanitizes source
//! names into JavaScript identifiers, escapes reserved words, and guarantees
//! uniqueness (using a `$` suffix, which cannot occur in TSP identifiers).
//! Literal rendering lives here too so declaration and expression emitters can
//! share one canonical representation.

use std::collections::{HashMap, HashSet};

use tsp_ir::ir::{ClassId, CoreConst, CoreProgram, EnumId, FuncId, GlobalId};

/// JavaScript keywords, strict-mode reserved words, and identifiers that cannot
/// be declared as bindings in generated code.
const RESERVED_WORDS: &[&str] = &[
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
    "arguments",
    "eval",
    "WeakMap",
    "WeakSet",
    "Map",
    "Set",
    "Object",
    "Array",
    "ArrayBuffer",
    "DataView",
    "Promise",
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "AggregateError",
    "RegExp",
    "Date",
    "Math",
    "JSON",
    "BigInt",
    "Number",
    "String",
    "Boolean",
    "Symbol",
    "Reflect",
    "Proxy",
    "Function",
    "Uint8Array",
    "Uint16Array",
    "Uint32Array",
    "TextEncoder",
    "TextDecoder",
    "AbortController",
    "AbortSignal",
    "URL",
    "console",
    "process",
    "globalThis",
    "undefined",
    "NaN",
    "Infinity",
    "setTimeout",
    "clearTimeout",
    "setInterval",
    "clearInterval",
    "queueMicrotask",
    "parseInt",
    "parseFloat",
    "isNaN",
    "isFinite",
    "atob",
    "btoa",
    "Buffer",
];

/// Returns whether `name` is a JavaScript keyword or restricted binding name.
pub(crate) fn is_reserved_word(name: &str) -> bool {
    RESERVED_WORDS.contains(&name)
}

/// Returns whether `name` can be written after a dot or as a class member name.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !is_identifier_start(first) {
        return false;
    }
    chars.all(is_identifier_part)
}

fn is_identifier_start(character: char) -> bool {
    character.is_alphabetic() || character == '_' || character == '$'
}

fn is_identifier_part(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// Converts a source-level name into a legal, non-internal JavaScript name.
pub(crate) fn sanitize_identifier(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len() + 1);
    for (index, character) in raw.chars().enumerate() {
        let valid = if index == 0 {
            is_identifier_start(character)
        } else {
            is_identifier_part(character)
        };
        if valid {
            result.push(character);
        } else if index == 0 && character.is_ascii_digit() {
            result.push('_');
            result.push(character);
        } else {
            result.push('_');
        }
    }
    if result.is_empty() {
        result.push_str("value");
    }
    if is_reserved_word(&result) || result.starts_with("__tsp") || result.starts_with("__Tsp") {
        result.push('_');
    }
    result
}

/// Monotonic identifier allocator that never hands out the same name twice.
#[derive(Clone)]
pub(crate) struct NameAllocator {
    used: HashSet<String>,
    counters: HashMap<String, usize>,
}

impl NameAllocator {
    /// Creates an allocator whose names avoid every entry in `reserved`.
    pub(crate) fn from_used(used: HashSet<String>) -> Self {
        Self {
            used,
            counters: HashMap::new(),
        }
    }

    /// Every name handed out so far, including the initial reserved set.
    pub(crate) fn used(&self) -> &HashSet<String> {
        &self.used
    }

    /// Allocates the closest free identifier to `preferred`.
    pub(crate) fn allocate(&mut self, preferred: &str) -> String {
        let base = sanitize_identifier(preferred);
        if self.used.insert(base.clone()) {
            return base;
        }
        let mut counter = self.counters.get(&base).copied().unwrap_or(1) + 1;
        loop {
            let candidate = format!("{base}${counter}");
            if self.used.insert(candidate.clone()) {
                self.counters.insert(base, counter);
                return candidate;
            }
            counter += 1;
        }
    }
}

/// Top-level JavaScript names assigned to each Core IR declaration.
pub(crate) struct ProgramNames {
    pub(crate) classes: HashMap<ClassId, String>,
    pub(crate) enums: HashMap<EnumId, String>,
    pub(crate) functions: HashMap<FuncId, String>,
    pub(crate) globals: HashMap<GlobalId, String>,
    /// Every top-level name; nested scopes copy this set to avoid shadowing.
    pub(crate) reserved: HashSet<String>,
}

impl ProgramNames {
    /// Assigns one unique top-level identifier to every emitted declaration.
    pub(crate) fn build(
        program: &CoreProgram,
        class_owned: &HashSet<FuncId>,
        closure_funcs: &HashSet<FuncId>,
    ) -> Self {
        let mut allocator = NameAllocator::from_used(HashSet::new());

        let mut classes = HashMap::new();
        for class in &program.classes {
            classes.insert(class.id, allocator.allocate(&class.name));
        }

        let mut enums = HashMap::new();
        for enumeration in &program.enums {
            enums.insert(enumeration.id, allocator.allocate(&enumeration.name));
        }

        let mut functions = HashMap::new();
        for function in &program.functions {
            if class_owned.contains(&function.id) || closure_funcs.contains(&function.id) {
                continue;
            }
            let preferred = if function.mangled_name.is_empty() {
                function.name.as_str()
            } else {
                function.mangled_name.as_str()
            };
            functions.insert(function.id, allocator.allocate(preferred));
        }

        // Constructors live at top level as plain functions invoked with
        // `Function.prototype.apply(self, args)` by the runtime.
        for class in &program.classes {
            for &constructor in &class.constructors {
                if functions.contains_key(&constructor) {
                    continue;
                }
                let preferred = program
                    .function(constructor)
                    .map(|function| function.mangled_name.clone())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| format!("{}_ctor", class.name));
                functions.insert(constructor, allocator.allocate(&preferred));
            }
        }

        let mut globals = HashMap::new();
        for global in &program.globals {
            globals.insert(global.id, allocator.allocate(&global.name));
        }

        let reserved = allocator.used().clone();
        Self {
            classes,
            enums,
            functions,
            globals,
            reserved,
        }
    }
}

/// Escapes `text` into a double-quoted JavaScript string literal.
pub(crate) fn js_string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Never emit a bare `\0`: when followed by a decimal digit it
            // becomes a legacy octal escape, which is a SyntaxError in
            // strict-mode ESM.  The fixed-width form is unambiguous.
            '\u{0}' => out.push_str("\\u0000"),
            character if (character as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// Renders `base.name` when possible, and `base["name"]` otherwise.
pub(crate) fn property_access(base: &str, name: &str) -> String {
    if is_identifier(name) {
        format!("{base}.{name}")
    } else {
        format!("{base}[{}]", js_string_literal(name))
    }
}

/// Renders a computed-key form for class members that must not be plain names.
pub(crate) fn computed_member_key(name: &str, forbid_constructor: bool) -> String {
    if is_identifier(name) && !(forbid_constructor && name == "constructor") {
        name.to_string()
    } else {
        format!("[{}]", js_string_literal(name))
    }
}

/// Renders a compile-time constant as a JavaScript literal expression.
pub(crate) fn const_to_js(value: &CoreConst) -> String {
    match value {
        CoreConst::Int(number) => format!("{number}n"),
        CoreConst::Float(bits) => float_literal(f64::from_bits(*bits)),
        CoreConst::String(text) => js_string_literal(text),
        CoreConst::Bool(value) => value.to_string(),
        CoreConst::Null => "null".to_string(),
        CoreConst::Undefined => "undefined".to_string(),
        CoreConst::RegExp { pattern, flags } => format!(
            "new RegExp({}, {})",
            js_string_literal(pattern),
            js_string_literal(flags)
        ),
    }
}

/// Renders an IEEE-754 double, keeping `NaN`, infinities, and `-0` readable.
pub(crate) fn float_literal(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value == f64::INFINITY {
        return "Infinity".to_string();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_string();
    }
    if value == 0.0 && value.is_sign_negative() {
        return "-0".to_string();
    }
    format!("{value:?}")
}
