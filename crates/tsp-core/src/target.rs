use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Platform {
    Windows,
    MacOS,
    Linux,
    Android,
    IOS,
    HarmonyOS,
    OpenHarmony,
    FreeBSD,
}

impl Platform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOS => "macos",
            Self::Linux => "linux",
            Self::Android => "android",
            Self::IOS => "ios",
            Self::HarmonyOS => "harmonyos",
            Self::OpenHarmony => "openharmony",
            Self::FreeBSD => "freebsd",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match normalize_name(value).as_str() {
            "windows" | "win32" => Some(Self::Windows),
            "macos" | "darwin" | "osx" => Some(Self::MacOS),
            "linux" => Some(Self::Linux),
            "android" => Some(Self::Android),
            "ios" => Some(Self::IOS),
            "harmonyos" | "harmony" => Some(Self::HarmonyOS),
            "openharmony" | "ohos" => Some(Self::OpenHarmony),
            "freebsd" => Some(Self::FreeBSD),
            _ => None,
        }
    }
}

impl FromStr for Platform {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| {
            format!(
                "unknown platform `{value}`; expected one of: windows, macos, linux, android, ios, harmonyos, openharmony, freebsd"
            )
        })
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Architecture {
    X64,
    ARM64,
    X86,
    ARM,
    RISCV64,
    WASM32,
    WASM64,
}

impl Architecture {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::ARM64 => "arm64",
            Self::X86 => "x86",
            Self::ARM => "arm",
            Self::RISCV64 => "riscv64",
            Self::WASM32 => "wasm32",
            Self::WASM64 => "wasm64",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match normalize_name(value).as_str() {
            "x64" | "amd64" | "x8664" => Some(Self::X64),
            "arm64" | "aarch64" => Some(Self::ARM64),
            "x86" | "i386" | "i686" => Some(Self::X86),
            "arm" | "armv7" | "armv7l" => Some(Self::ARM),
            "riscv64" => Some(Self::RISCV64),
            "wasm32" => Some(Self::WASM32),
            "wasm64" => Some(Self::WASM64),
            _ => None,
        }
    }
}

impl FromStr for Architecture {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| {
            format!(
                "unknown architecture `{value}`; expected one of: x64, arm64, x86, arm, riscv64, wasm32, wasm64"
            )
        })
    }
}

impl fmt::Display for Architecture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvaluationPhase {
    CompileTime,
    Runtime,
}

impl EvaluationPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CompileTime => "compile-time",
            Self::Runtime => "runtime",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match normalize_name(value).as_str() {
            "compiletime" => Some(Self::CompileTime),
            "runtime" => Some(Self::Runtime),
            _ => None,
        }
    }
}

impl FromStr for EvaluationPhase {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| {
            format!("unknown evaluation phase `{value}`; expected one of: compile-time, runtime")
        })
    }
}

impl fmt::Display for EvaluationPhase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompilationTarget {
    pub platform: Platform,
    pub architecture: Architecture,
    pub evaluation: EvaluationPhase,
}

impl CompilationTarget {
    pub fn host() -> Self {
        Self {
            platform: host_platform(),
            architecture: host_architecture(),
            evaluation: EvaluationPhase::Runtime,
        }
    }
}

impl Default for CompilationTarget {
    fn default() -> Self {
        Self::host()
    }
}

impl fmt::Display for CompilationTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}/{} at {}",
            self.platform,
            self.architecture,
            self.evaluation.as_str()
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ConditionalSet {
    platforms: Option<BTreeSet<Platform>>,
    architectures: Option<BTreeSet<Architecture>>,
    evaluations: Option<BTreeSet<EvaluationPhase>>,
    explicit: bool,
}

impl ConditionalSet {
    fn matches(&self, target: CompilationTarget) -> bool {
        self.platforms
            .as_ref()
            .is_none_or(|platforms| platforms.contains(&target.platform))
            && self
                .architectures
                .as_ref()
                .is_none_or(|architectures| architectures.contains(&target.architecture))
            && self.effective_evaluations().contains(&target.evaluation)
    }

    fn strictly_more_specific_than(&self, other: &Self) -> bool {
        self.is_subset_of(other) && !self.same_applicability(other)
    }

    fn is_subset_of(&self, other: &Self) -> bool {
        platform_set_is_subset(self.platforms.as_ref(), other.platforms.as_ref())
            && architecture_set_is_subset(self.architectures.as_ref(), other.architectures.as_ref())
            && evaluation_set_is_subset(
                &self.effective_evaluations(),
                &other.effective_evaluations(),
            )
    }

    fn same_applicability(&self, other: &Self) -> bool {
        self.platforms == other.platforms
            && self.architectures == other.architectures
            && self.effective_evaluations() == other.effective_evaluations()
    }

    fn effective_evaluations(&self) -> BTreeSet<EvaluationPhase> {
        self.evaluations
            .clone()
            .unwrap_or_else(|| BTreeSet::from([EvaluationPhase::Runtime]))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConditionalSignature {
    name: String,
    type_parameters: Vec<ConditionalTypeParameter>,
    parameters: Vec<ConditionalParameter>,
    return_type: Option<String>,
    is_async: bool,
    is_generator: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConditionalTypeParameter {
    name: String,
    constraint: Option<String>,
    default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConditionalParameter {
    type_key: Option<String>,
    optional: bool,
    is_rest: bool,
}

#[derive(Debug)]
struct ConditionalGroup {
    signature: ConditionalSignature,
    indices: Vec<usize>,
}

#[derive(Debug)]
struct FunctionCandidate {
    index: usize,
    condition: ConditionalSet,
    span: Span,
}

pub struct FilteredSource {
    pub source_file: SourceFile,
    pub diagnostics: Vec<Diagnostic>,
    pub(crate) unavailable_functions: HashSet<String>,
    pub target: CompilationTarget,
    pub(crate) removed_spans: Vec<Span>,
}

impl FilteredSource {
    /// Returns a copy of `source` with inactive target regions blanked out while
    /// preserving byte offsets and line breaks. Analysis indexes built from the
    /// filtered AST should use this text so source-wide scans cannot observe
    /// declarations or imports that were excluded for the compilation target.
    pub fn masked_source(&self, source: &str) -> String {
        if self.removed_spans.is_empty() {
            return source.to_owned();
        }

        let mut bytes = source.as_bytes().to_vec();
        for span in &self.removed_spans {
            let start = span.start.min(bytes.len());
            let end = span.end.min(bytes.len());
            for byte in &mut bytes[start..end] {
                if !matches!(*byte, b'\n' | b'\r') {
                    *byte = b' ';
                }
            }
        }
        String::from_utf8(bytes).expect("blanking source bytes preserves UTF-8")
    }
}

pub fn filter_source_file(source_file: &SourceFile, target: CompilationTarget) -> FilteredSource {
    let shadowed_builtins =
        crate::annotations::collect_local_annotation_names(&source_file.statements);
    let mut diagnostics = Vec::new();
    let mut unavailable_functions = HashSet::new();
    let mut removed_spans = Vec::new();
    let statements = filter_statements(
        &source_file.statements,
        &[],
        target,
        &shadowed_builtins,
        &mut diagnostics,
        &mut unavailable_functions,
        &mut removed_spans,
    );

    FilteredSource {
        source_file: SourceFile {
            span: source_file.span,
            statements,
        },
        diagnostics,
        unavailable_functions,
        target,
        removed_spans,
    }
}

fn filter_statements(
    statements: &[Statement],
    namespace_path: &[String],
    target: CompilationTarget,
    shadowed_builtins: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) -> Vec<Statement> {
    let mut groups = Vec::<ConditionalGroup>::new();
    for (index, statement) in statements.iter().enumerate() {
        let Some(function) = function_declaration(statement) else {
            continue;
        };
        let signature = conditional_signature(function);
        if let Some(group) = groups.iter_mut().find(|group| group.signature == signature) {
            group.indices.push(index);
        } else {
            groups.push(ConditionalGroup {
                signature,
                indices: vec![index],
            });
        }
    }

    let mut removed = vec![false; statements.len()];
    for group in groups {
        let candidates = group
            .indices
            .iter()
            .filter_map(|index| {
                let function = function_declaration(&statements[*index])?;
                Some(FunctionCandidate {
                    index: *index,
                    condition: conditional_set(&function.annotations, shadowed_builtins),
                    span: function.span,
                })
            })
            .collect::<Vec<_>>();
        if !candidates
            .iter()
            .any(|candidate| candidate.condition.explicit)
        {
            continue;
        }

        let name = qualified_name(namespace_path, &group.signature.name);
        match select_implementation(&candidates, target) {
            ConditionalSelection::Selected(selected) => {
                for candidate in &candidates {
                    if candidate.index != selected {
                        removed[candidate.index] = true;
                        push_statement_mask_spans(&statements[candidate.index], removed_spans);
                    }
                }
            }
            ConditionalSelection::Ambiguous => {
                diagnostics.push(Diagnostic::error_with_code(
                    candidates
                        .first()
                        .map_or(Span::new(0, 0), |candidate| candidate.span),
                    "conditional-implementation-ambiguous",
                    format!(
                        "conditional implementations of `{name}` are ambiguous for target `{target}`"
                    ),
                ));
                unavailable_functions.insert(name);
                for candidate in candidates {
                    removed[candidate.index] = true;
                    push_statement_mask_spans(&statements[candidate.index], removed_spans);
                }
            }
            ConditionalSelection::Unavailable => {
                unavailable_functions.insert(name);
                for candidate in candidates {
                    removed[candidate.index] = true;
                    push_statement_mask_spans(&statements[candidate.index], removed_spans);
                }
            }
        }
    }

    let mut filtered = Vec::new();
    for (index, statement) in statements.iter().enumerate() {
        if removed[index] {
            continue;
        }
        if let StatementKind::Import(import) = &statement.kind {
            if !conditional_set(&import.annotations, shadowed_builtins).matches(target) {
                push_statement_mask_spans(statement, removed_spans);
                continue;
            }
        }
        if let Some(statement) = filter_nested_statement(
            statement,
            namespace_path,
            target,
            shadowed_builtins,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ) {
            filtered.push(statement);
        }
    }
    filtered
}

fn filter_nested_statement(
    statement: &Statement,
    namespace_path: &[String],
    target: CompilationTarget,
    shadowed_builtins: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) -> Option<Statement> {
    let mut statement = statement.clone();
    match &mut statement.kind {
        StatementKind::Namespace(namespace) => {
            let mut path = namespace_path.to_vec();
            path.extend(
                namespace
                    .name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone()),
            );
            namespace.body = filter_statements(
                &namespace.body,
                &path,
                target,
                shadowed_builtins,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Export(export) => match &mut export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                if let Some(filtered) = filter_nested_statement(
                    inner,
                    namespace_path,
                    target,
                    shadowed_builtins,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ) {
                    **inner = filtered;
                }
            }
            _ => {}
        },
        _ => {}
    }
    Some(statement)
}

fn push_statement_mask_spans(statement: &Statement, spans: &mut Vec<Span>) {
    spans.push(statement.span);
    match &statement.kind {
        StatementKind::Import(import) => {
            spans.extend(import.annotations.iter().map(|annotation| annotation.span));
        }
        StatementKind::Function(function) => {
            spans.extend(
                function
                    .annotations
                    .iter()
                    .map(|annotation| annotation.span),
            );
        }
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                push_statement_mask_spans(inner, spans);
            }
            _ => {}
        },
        _ => {}
    }
}

enum ConditionalSelection {
    Selected(usize),
    Ambiguous,
    Unavailable,
}

fn select_implementation(
    candidates: &[FunctionCandidate],
    target: CompilationTarget,
) -> ConditionalSelection {
    let active = candidates
        .iter()
        .filter(|candidate| candidate.condition.matches(target))
        .collect::<Vec<_>>();
    if active
        .iter()
        .filter(|candidate| !candidate.condition.explicit)
        .count()
        > 1
    {
        return ConditionalSelection::Ambiguous;
    }
    let conditional = active
        .iter()
        .copied()
        .filter(|candidate| candidate.condition.explicit)
        .collect::<Vec<_>>();

    if !conditional.is_empty() {
        let most_specific = conditional
            .iter()
            .copied()
            .filter(|candidate| {
                !conditional.iter().any(|other| {
                    other.index != candidate.index
                        && other
                            .condition
                            .strictly_more_specific_than(&candidate.condition)
                })
            })
            .collect::<Vec<_>>();
        return if most_specific.len() == 1 {
            ConditionalSelection::Selected(most_specific[0].index)
        } else {
            ConditionalSelection::Ambiguous
        };
    }

    let defaults = active
        .iter()
        .copied()
        .filter(|candidate| !candidate.condition.explicit)
        .collect::<Vec<_>>();
    match defaults.as_slice() {
        [default] => ConditionalSelection::Selected(default.index),
        [] => ConditionalSelection::Unavailable,
        _ => ConditionalSelection::Ambiguous,
    }
}

fn conditional_set(
    annotations: &[Annotation],
    shadowed_builtins: &HashSet<String>,
) -> ConditionalSet {
    let mut condition = ConditionalSet::default();
    for annotation in annotations {
        let Some(name) = simple_annotation_name(annotation) else {
            continue;
        };
        if shadowed_builtins.contains(name) {
            continue;
        }
        match name {
            "Platform" => {
                condition.explicit = true;
                let platforms = condition.platforms.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    if let Some(platform) = platform_argument(argument) {
                        platforms.insert(platform);
                    }
                }
            }
            "Architecture" => {
                condition.explicit = true;
                let architectures = condition.architectures.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    if let Some(architecture) = architecture_argument(argument) {
                        architectures.insert(architecture);
                    }
                }
            }
            "Evaluation" => {
                condition.explicit = true;
                let evaluations = condition.evaluations.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    if let Some(evaluation) = evaluation_argument(argument) {
                        evaluations.insert(evaluation);
                    }
                }
            }
            _ => {}
        }
    }
    condition
}

fn platform_argument(argument: &AnnotationArgument) -> Option<Platform> {
    enum_member_argument(argument, "PlatformTarget").and_then(Platform::parse)
}

fn architecture_argument(argument: &AnnotationArgument) -> Option<Architecture> {
    enum_member_argument(argument, "ArchitectureTarget").and_then(Architecture::parse)
}

fn evaluation_argument(argument: &AnnotationArgument) -> Option<EvaluationPhase> {
    enum_member_argument(argument, "EvaluationTarget").and_then(|member| match member {
        "CompileTime" => Some(EvaluationPhase::CompileTime),
        "Runtime" => Some(EvaluationPhase::Runtime),
        _ => None,
    })
}

fn enum_member_argument<'a>(argument: &'a AnnotationArgument, enum_name: &str) -> Option<&'a str> {
    let AnnotationArgument::Expression(expression) = argument else {
        return None;
    };
    let ExpressionKind::Member {
        object, property, ..
    } = &expression.kind
    else {
        return None;
    };
    let ExpressionKind::Identifier(object) = &object.kind else {
        return None;
    };
    (object.name == enum_name).then_some(property.name.as_str())
}

fn function_declaration(statement: &Statement) -> Option<&FunctionDeclaration> {
    match &statement.kind {
        StatementKind::Function(function) => Some(function),
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                function_declaration(inner)
            }
            _ => None,
        },
        _ => None,
    }
}

fn conditional_signature(function: &FunctionDeclaration) -> ConditionalSignature {
    ConditionalSignature {
        name: function.name.name.clone(),
        type_parameters: function
            .type_parameters
            .iter()
            .map(|parameter| ConditionalTypeParameter {
                name: parameter.name.name.clone(),
                constraint: parameter.constraint.as_ref().map(crate::resolve::type_key),
                default: parameter.default.as_ref().map(crate::resolve::type_key),
            })
            .collect(),
        parameters: function
            .parameters
            .iter()
            .map(|parameter| ConditionalParameter {
                type_key: parameter.type_node.as_ref().map(crate::resolve::type_key),
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
            })
            .collect(),
        return_type: function.return_type.as_ref().map(crate::resolve::type_key),
        is_async: function.is_async,
        is_generator: function.is_generator,
    }
}

fn qualified_name(namespace_path: &[String], name: &str) -> String {
    if namespace_path.is_empty() {
        name.to_owned()
    } else {
        format!("{}.{name}", namespace_path.join("."))
    }
}

fn simple_annotation_name(annotation: &Annotation) -> Option<&str> {
    (annotation.name.segments.len() == 1).then(|| annotation.name.segments[0].name.as_str())
}

fn platform_set_is_subset(
    candidate: Option<&BTreeSet<Platform>>,
    other: Option<&BTreeSet<Platform>>,
) -> bool {
    match (candidate, other) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(_), None) => true,
        (Some(candidate), Some(other)) => candidate.is_subset(other),
    }
}

fn architecture_set_is_subset(
    candidate: Option<&BTreeSet<Architecture>>,
    other: Option<&BTreeSet<Architecture>>,
) -> bool {
    match (candidate, other) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(_), None) => true,
        (Some(candidate), Some(other)) => candidate.is_subset(other),
    }
}

fn evaluation_set_is_subset(
    candidate: &BTreeSet<EvaluationPhase>,
    other: &BTreeSet<EvaluationPhase>,
) -> bool {
    candidate.is_subset(other)
}

fn normalize_name(value: &str) -> String {
    value
        .chars()
        .filter(|character| !matches!(character, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn host_platform() -> Platform {
    if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::MacOS
    } else if cfg!(target_os = "android") {
        Platform::Android
    } else if cfg!(target_os = "ios") {
        Platform::IOS
    } else if cfg!(target_os = "freebsd") {
        Platform::FreeBSD
    } else if cfg!(target_env = "ohos") {
        Platform::OpenHarmony
    } else {
        Platform::Linux
    }
}

fn host_architecture() -> Architecture {
    if cfg!(target_arch = "x86_64") {
        Architecture::X64
    } else if cfg!(target_arch = "aarch64") {
        Architecture::ARM64
    } else if cfg!(target_arch = "x86") {
        Architecture::X86
    } else if cfg!(target_arch = "arm") {
        Architecture::ARM
    } else if cfg!(target_arch = "riscv64") {
        Architecture::RISCV64
    } else if cfg!(target_arch = "wasm32") {
        Architecture::WASM32
    } else if cfg!(target_arch = "wasm64") {
        Architecture::WASM64
    } else {
        Architecture::X64
    }
}
