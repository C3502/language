use crate::annotations::{
    conditional_macro_argument_diagnostics, AnnotationSemantics, BuiltinMacro, StdEnum,
};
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
    fn matches_import(&self, target: CompilationTarget) -> bool {
        self.matches_dimensions(target)
            && self
                .evaluations
                .as_ref()
                .is_none_or(|evaluations| evaluations.contains(&target.evaluation))
    }

    fn matches_dimensions(&self, target: CompilationTarget) -> bool {
        self.platforms
            .as_ref()
            .is_none_or(|platforms| platforms.contains(&target.platform))
            && self
                .architectures
                .as_ref()
                .is_none_or(|architectures| architectures.contains(&target.architecture))
    }

    fn matches_phase(&self, target: CompilationTarget) -> bool {
        self.effective_evaluations().contains(&target.evaluation)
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ConditionalSignature {
    name: String,
    type_parameters: Vec<String>,
    parameters: Vec<ConditionalParameter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConditionalImplementation {
    return_type: Option<String>,
    is_async: bool,
    is_generator: bool,
    exported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    implementation: ConditionalImplementation,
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
    let semantics = AnnotationSemantics::from_source(source_file, None);
    filter_source_file_with_semantics(source_file, target, &semantics)
}

pub(crate) fn filter_source_file_with_semantics(
    source_file: &SourceFile,
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
) -> FilteredSource {
    let mut diagnostics = Vec::new();
    let mut unavailable_functions = HashSet::new();
    let mut removed_spans = Vec::new();
    let statements = filter_statements(
        &source_file.statements,
        &[],
        target,
        semantics,
        &mut diagnostics,
        &mut unavailable_functions,
        &mut removed_spans,
    );

    FilteredSource {
        source_file: SourceFile {
            span: source_file.span,
            statements,
            kind: source_file.kind,
            ambient_spans: source_file.ambient_spans.clone(),
            quote_modules: source_file.quote_modules.clone(),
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
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) -> Vec<Statement> {
    let mut removed = vec![false; statements.len()];
    let mut declaration_only = HashSet::new();
    let mut groups = Vec::<ConditionalGroup>::new();
    for (index, statement) in statements.iter().enumerate() {
        validate_conditional_annotations(statement, semantics, diagnostics);
        let Some(function) = function_declaration(statement) else {
            continue;
        };
        let signature = conditional_signature(function);
        if let Some(group) = groups.iter_mut().find(|group| {
            !signature.name.is_empty()
                && group.signature.name == signature.name
                && group.signature.parameters.len() == signature.parameters.len()
                && group.signature.type_parameters.len() == signature.type_parameters.len()
                && group
                    .signature
                    .parameters
                    .iter()
                    .zip(&signature.parameters)
                    .all(|(first, second)| {
                        first.optional == second.optional && first.is_rest == second.is_rest
                    })
                && group
                    .signature
                    .type_parameters
                    .iter()
                    .zip(&signature.type_parameters)
                    .all(|(first, second)| first == second)
        }) {
            group.indices.push(index);
        } else {
            if groups
                .iter()
                .any(|group| !signature.name.is_empty() && group.signature.name == signature.name)
            {
                let mismatch = format!(
                    "conditional implementations of `{}` must use the same signature",
                    qualified_name(namespace_path, &signature.name)
                );
                for group in &mut groups {
                    if group.signature.name != signature.name {
                        continue;
                    }
                    let has_conditional_implementation = group.indices.iter().any(|index| {
                        function_declaration(&statements[*index]).is_some_and(|function| {
                            conditional_set(&function.annotations, semantics).explicit
                        })
                    });
                    let other_has_conditional =
                        conditional_set(&function.annotations, semantics).explicit;
                    if has_conditional_implementation || other_has_conditional {
                        diagnostics.push(Diagnostic::error_with_code(
                            function.span,
                            "conditional-implementation-signature-mismatch",
                            mismatch.clone(),
                        ));
                        removed[index] = true;
                        push_statement_mask_spans(statement, &mut *removed_spans);
                        continue;
                    }
                }
                groups.push(ConditionalGroup {
                    signature,
                    indices: vec![index],
                });
                continue;
            }
            groups.push(ConditionalGroup {
                signature,
                indices: vec![index],
            });
        }
    }

    for group in groups {
        let candidates = group
            .indices
            .iter()
            .filter_map(|index| {
                let function = function_declaration(&statements[*index])?;
                Some(FunctionCandidate {
                    index: *index,
                    condition: conditional_set(&function.annotations, semantics),
                    implementation: conditional_implementation(function, &statements[*index]),
                    span: function.span,
                })
            })
            .collect::<Vec<_>>();
        let has_conditional_implementation = candidates
            .iter()
            .any(|candidate| candidate.condition.explicit);
        if !has_conditional_implementation {
            // Ordinary runtime overloads are checked by the overload resolver.
            if target.evaluation == EvaluationPhase::Runtime {
                continue;
            }
            // A compile-time view still needs the runtime declarations, but it
            // must not resolve their bodies or allow calls to them.
            if !group.signature.name.is_empty() {
                unavailable_functions.insert(qualified_name(namespace_path, &group.signature.name));
            }
            declaration_only.extend(group.indices.iter().copied());
            continue;
        }
        let default_count = candidates
            .iter()
            .filter(|candidate| !candidate.condition.explicit)
            .count();
        if has_conditional_implementation && default_count > 1 {
            let name = qualified_name(namespace_path, &group.signature.name);
            diagnostics.push(Diagnostic::error_with_code(
                candidates
                    .first()
                    .map_or(Span::new(0, 0), |candidate| candidate.span),
                "conditional-implementation-ambiguous",
                format!(
                    "conditional implementations of `{name}` must have at most one unconditional default implementation"
                ),
            ));
            unavailable_functions.insert(name);
            for candidate in &candidates {
                removed[candidate.index] = true;
                push_statement_mask_spans(&statements[candidate.index], removed_spans);
            }
            continue;
        }
        let name = qualified_name(namespace_path, &group.signature.name);
        let mut implementation_mismatch = false;
        if let Some(first) = candidates
            .first()
            .filter(|_| has_conditional_implementation)
        {
            if candidates
                .iter()
                .any(|candidate| candidate.implementation.exported != first.implementation.exported)
            {
                diagnostics.push(Diagnostic::error_with_code(
                    first.span,
                    "conditional-implementation-access-mismatch",
                    format!(
                        "conditional implementations of `{name}` must use the same export visibility"
                    ),
                ));
                implementation_mismatch = true;
            }
            if candidates.iter().any(|candidate| {
                candidate.implementation.return_type != first.implementation.return_type
            }) {
                diagnostics.push(Diagnostic::error_with_code(
                    first.span,
                    "conditional-implementation-signature-mismatch",
                    format!(
                        "conditional implementations of `{name}` must use the same return type"
                    ),
                ));
                implementation_mismatch = true;
            }
            if candidates
                .iter()
                .any(|candidate| candidate.implementation.is_async != first.implementation.is_async)
            {
                diagnostics.push(Diagnostic::error_with_code(
                    first.span,
                    "conditional-implementation-signature-mismatch",
                    format!("conditional implementations of `{name}` must agree on async behavior"),
                ));
                implementation_mismatch = true;
            }
            if candidates.iter().any(|candidate| {
                candidate.implementation.is_generator != first.implementation.is_generator
            }) {
                diagnostics.push(Diagnostic::error_with_code(
                    first.span,
                    "conditional-implementation-signature-mismatch",
                    format!(
                        "conditional implementations of `{name}` must agree on generator behavior"
                    ),
                ));
                implementation_mismatch = true;
            }
        }
        if implementation_mismatch {
            unavailable_functions.insert(name);
            for candidate in candidates {
                removed[candidate.index] = true;
                push_statement_mask_spans(&statements[candidate.index], removed_spans);
            }
            continue;
        }
        match select_implementation(&candidates, target) {
            ConditionalSelection::Callable(selected) => {
                for candidate in &candidates {
                    if candidate.index != selected {
                        removed[candidate.index] = true;
                        push_statement_mask_spans(&statements[candidate.index], removed_spans);
                    }
                }
            }
            ConditionalSelection::DeclarationOnly(selected) => {
                unavailable_functions.insert(name);
                for candidate in &candidates {
                    if candidate.index != selected {
                        removed[candidate.index] = true;
                        push_statement_mask_spans(&statements[candidate.index], removed_spans);
                    } else {
                        declaration_only.insert(selected);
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
            if !conditional_set(&import.annotations, semantics).matches_import(target) {
                push_statement_mask_spans(statement, removed_spans);
                continue;
            }
        }
        let mut statement = statement.clone();
        if declaration_only.contains(&index) {
            convert_non_callable_declaration(&mut statement, removed_spans);
        }
        if let Some(statement) = filter_nested_statement(
            &statement,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ) {
            let is_compound = matches!(
                statement.kind,
                StatementKind::Namespace(_)
                    | StatementKind::DeclareGlobal(_)
                    | StatementKind::Block(_)
                    | StatementKind::If(_)
                    | StatementKind::While(_)
                    | StatementKind::DoWhile(_)
                    | StatementKind::For(_)
                    | StatementKind::ForIn(_)
                    | StatementKind::ForOf(_)
                    | StatementKind::Try(_)
            );
            if !is_compound || filter_compound_statement(&statement) {
                filtered.push(statement);
            }
        }
    }
    filtered
}

fn filter_nested_statement(
    statement: &Statement,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) -> Option<Statement> {
    let mut statement = statement.clone();
    match &mut statement.kind {
        StatementKind::Import(import) => filter_annotations(
            &mut import.annotations,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        StatementKind::Function(function) => {
            filter_annotations(
                &mut function.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_parameters(
                &mut function.parameters,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_block(
                &mut function.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Class(class) => {
            filter_annotations(
                &mut class.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_class_parts(
                &mut class.extends,
                &mut class.members,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Interface(interface) => {
            filter_annotations(
                &mut interface.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for member in &mut interface.members {
                filter_annotations(
                    &mut member.annotations,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &mut member.kind
                {
                    filter_member_name(
                        &mut method.name,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                    filter_parameters(
                        &mut method.parameters,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                    if let Some(body) = &mut method.body {
                        filter_block(
                            body,
                            namespace_path,
                            target,
                            semantics,
                            diagnostics,
                            unavailable_functions,
                            removed_spans,
                        );
                    }
                }
            }
        }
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
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::DeclareGlobal(global) => {
            global.body = filter_statements(
                &global.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Annotation(annotation) => {
            filter_annotations(
                &mut annotation.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            if let Some(constructor) = &mut annotation.constructor {
                filter_parameters(
                    &mut constructor.parameters,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                filter_block(
                    &mut constructor.body,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        StatementKind::Macro(macro_declaration) => {
            filter_annotations(
                &mut macro_declaration.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_parameters(
                &mut macro_declaration.parameters,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_block(
                &mut macro_declaration.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Variable(variable) => filter_variable(
            variable,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        StatementKind::Enum(enum_declaration) => {
            let transparent = enum_declaration.annotations.iter().any(|annotation| {
                semantics.is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
            });
            if enum_declaration.category(transparent) == EnumCategory::Constant {
                for member in &mut enum_declaration.members {
                    member.member_type = None;
                }
            }
            filter_annotations(
                &mut enum_declaration.annotations,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for member in &mut enum_declaration.members {
                if let Some(initializer) = &mut member.initializer {
                    filter_expression(
                        initializer,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
            }
        }
        StatementKind::TypeAlias(type_alias) => filter_annotations(
            &mut type_alias.annotations,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        StatementKind::Return(return_statement) => {
            if let Some(argument) = &mut return_statement.argument {
                filter_expression(
                    argument,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        StatementKind::Using(using) => {
            for declaration in &mut using.declarations {
                filter_expression(
                    &mut declaration.initializer,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        StatementKind::Expression(expression) => filter_expression(
            &mut expression.expression,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        StatementKind::Block(block) => {
            block.statements = filter_statements(
                &block.statements,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::If(if_statement) => {
            filter_expression(
                &mut if_statement.condition,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            if_statement.then_branch = filter_nested_statement_box(
                &if_statement.then_branch,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            if let Some(else_branch) = &mut if_statement.else_branch {
                *else_branch = filter_nested_statement_box(
                    else_branch,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        StatementKind::While(while_statement) => {
            filter_expression(
                &mut while_statement.condition,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            while_statement.body = filter_nested_statement_box(
                &while_statement.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::DoWhile(do_while) => {
            filter_expression(
                &mut do_while.condition,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            do_while.body = filter_nested_statement_box(
                &do_while.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::For(for_statement) => {
            match &mut for_statement.initializer {
                Some(ForInitializer::Variable(variable)) => filter_variable(
                    variable,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ),
                Some(ForInitializer::Expression(expression)) => filter_expression(
                    expression,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ),
                None => {}
            }
            if let Some(condition) = &mut for_statement.condition {
                filter_expression(
                    condition,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            if let Some(update) = &mut for_statement.update {
                filter_expression(
                    update,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            for_statement.body = filter_nested_statement_box(
                &for_statement.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::ForIn(for_in) => {
            filter_for_each_binding(
                &mut for_in.binding,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                &mut for_in.expression,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for_in.body = filter_nested_statement_box(
                &for_in.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::ForOf(for_of) => {
            filter_for_each_binding(
                &mut for_of.binding,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                &mut for_of.expression,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for_of.body = filter_nested_statement_box(
                &for_of.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        StatementKind::Try(try_statement) => {
            try_statement.body.statements = filter_statements(
                &try_statement.body.statements,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for clause in &mut try_statement.catch_clauses {
                if let Some(parameter) = &mut clause.parameter {
                    if let Some(guard) = &mut parameter.guard {
                        filter_expression(
                            guard,
                            namespace_path,
                            target,
                            semantics,
                            diagnostics,
                            unavailable_functions,
                            removed_spans,
                        );
                    }
                }
                clause.body.statements = filter_statements(
                    &clause.body.statements,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            if let Some(finally_body) = &mut try_statement.finally_body {
                finally_body.statements = filter_statements(
                    &finally_body.statements,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        StatementKind::Export(export) => match &mut export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                if let Some(filtered) = filter_nested_statement(
                    inner,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ) {
                    **inner = filtered;
                }
            }
            ExportKind::DefaultExpression(expression) => filter_expression(
                expression,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            ),
            ExportKind::Named { .. } | ExportKind::All { .. } => {}
        },
        StatementKind::Break(_) | StatementKind::Continue(_) | StatementKind::Empty => {}
    }
    Some(statement)
}

#[allow(clippy::too_many_arguments)]
fn filter_block(
    block: &mut BlockStatement,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    block.statements = filter_statements(
        &block.statements,
        namespace_path,
        target,
        semantics,
        diagnostics,
        unavailable_functions,
        removed_spans,
    );
}

#[allow(clippy::too_many_arguments)]
fn filter_variable(
    variable: &mut VariableStatement,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    for declaration in &mut variable.declarations {
        if let Some(initializer) = &mut declaration.initializer {
            filter_expression(
                initializer,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_for_each_binding(
    binding: &mut ForEachBinding,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    match binding {
        ForEachBinding::Variable(variable) => filter_variable(
            variable,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ForEachBinding::Expression(expression) => filter_expression(
            expression,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_annotations(
    annotations: &mut [Annotation],
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    for annotation in annotations {
        for argument in &mut annotation.arguments {
            match argument {
                AnnotationArgument::Expression(expression) => filter_expression(
                    expression,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ),
                AnnotationArgument::Spread(spread) => filter_expression(
                    &mut spread.argument,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                ),
                AnnotationArgument::Type(_) => {}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_parameters(
    parameters: &mut [Parameter],
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    for parameter in parameters {
        filter_annotations(
            &mut parameter.annotations,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
        filter_binding_pattern_defaults(
            &mut parameter.pattern,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
        if let Some(default_value) = &mut parameter.default_value {
            filter_expression(
                default_value,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_binding_pattern_defaults(
    pattern: &mut BindingPattern,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    let BindingPattern::Array(array) = pattern else {
        return;
    };
    for element in &mut array.elements {
        match element {
            ArrayBindingElement::Binding {
                pattern,
                default_value,
                ..
            } => {
                if let Some(default_value) = default_value {
                    filter_expression(
                        default_value,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
                filter_binding_pattern_defaults(
                    pattern,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            ArrayBindingElement::Rest(rest) => filter_binding_pattern_defaults(
                &mut rest.pattern,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            ),
            ArrayBindingElement::Hole(_) => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_member_name(
    name: &mut MemberName,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    if let MemberName::Computed(expression) = name {
        filter_expression(
            expression,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_class_parts(
    extends: &mut Option<ClassHeritage>,
    members: &mut [ClassMember],
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    if let Some(ClassHeritage::Expression(expression)) = extends {
        filter_expression(
            expression,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
    }
    for member in members {
        filter_annotations(
            &mut member.annotations,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
        match &mut member.kind {
            ClassMemberKind::Field(field) => {
                filter_member_name(
                    &mut field.name,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                if let Some(initializer) = &mut field.initializer {
                    filter_expression(
                        initializer,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
            }
            ClassMemberKind::Method(method) => {
                filter_member_name(
                    &mut method.name,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                filter_parameters(
                    &mut method.parameters,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                filter_block(
                    &mut method.body,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                filter_member_name(
                    &mut accessor.name,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                filter_parameters(
                    &mut accessor.parameters,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                if let Some(body) = &mut accessor.body {
                    filter_block(
                        body,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
            }
            ClassMemberKind::Constructor(constructor) => {
                filter_parameters(
                    &mut constructor.parameters,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
                filter_block(
                    &mut constructor.body,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
            ClassMemberKind::StaticBlock(block) => filter_block(
                &mut block.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            ),
            ClassMemberKind::IndexSignature(_) => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_expression(
    expression: &mut Expression,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    match &mut expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::NumberLiteral(_)
        | ExpressionKind::BigIntLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral
        | ExpressionKind::This
        | ExpressionKind::Super => {}
        ExpressionKind::ArrayLiteral(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(expression) => filter_expression(
                        expression,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                    ArrayElement::Spread(spread) => filter_expression(
                        &mut spread.argument,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                    ArrayElement::Hole => {}
                }
            }
        }
        ExpressionKind::Parenthesized(inner) => filter_expression(
            inner,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Unary { operand, .. } => filter_expression(
            operand,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Update { operand, .. } => filter_expression(
            operand,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Binary { left, right, .. } => {
            filter_expression(
                left,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                right,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::InstanceOf { value, .. } => filter_expression(
            value,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Conditional {
            condition,
            when_true,
            when_false,
        } => {
            filter_expression(
                condition,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                when_true,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                when_false,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::Assignment {
            target: assignment_target,
            value,
            ..
        } => {
            filter_expression(
                assignment_target,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                value,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            filter_expression(
                callee,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for argument in arguments {
                match argument {
                    CallArgument::Expression(expression) => filter_expression(
                        expression,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                    CallArgument::Spread(spread) => filter_expression(
                        &mut spread.argument,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                }
            }
            if let Some(closure) = trailing_closure {
                filter_arrow(
                    closure,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        ExpressionKind::Member { object, .. } => filter_expression(
            object,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Index { object, index, .. } => {
            filter_expression(
                object,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_expression(
                index,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::New {
            callee,
            arguments,
            trailing_closure,
            ..
        } => {
            filter_expression(
                callee,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for argument in arguments {
                match argument {
                    CallArgument::Expression(expression) => filter_expression(
                        expression,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                    CallArgument::Spread(spread) => filter_expression(
                        &mut spread.argument,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                }
            }
            if let Some(closure) = trailing_closure {
                filter_arrow(
                    closure,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        ExpressionKind::Await(inner) => filter_expression(
            inner,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Yield(yield_expression) => {
            if let Some(argument) = &mut yield_expression.argument {
                filter_expression(
                    argument,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        ExpressionKind::Arrow(arrow) => filter_arrow(
            arrow,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Function(function) => {
            filter_parameters(
                &mut function.parameters,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            filter_block(
                &mut function.body,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::Class(class) => {
            filter_class_parts(
                &mut class.extends,
                &mut class.members,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
        ExpressionKind::Import(import) => filter_expression(
            &mut import.argument,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::As {
            expression: inner, ..
        } => filter_expression(
            inner,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ExpressionKind::Match(match_expression) => {
            filter_expression(
                &mut match_expression.subject,
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
            for arm in &mut match_expression.arms {
                if let Some(guard) = &mut arm.guard {
                    filter_expression(
                        guard,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
                match &mut arm.body {
                    MatchArmBody::Expression(expression) => filter_expression(
                        expression,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                    MatchArmBody::Block(block) => filter_block(
                        block,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    ),
                }
            }
        }
        ExpressionKind::Template(template) => {
            for expression in &mut template.expressions {
                filter_expression(
                    expression,
                    namespace_path,
                    target,
                    semantics,
                    diagnostics,
                    unavailable_functions,
                    removed_spans,
                );
            }
        }
        ExpressionKind::Quote(quote) => {
            for item in &mut quote.body.items {
                if let QuoteItem::Interpolation(interpolation) = item {
                    filter_expression(
                        &mut interpolation.expression,
                        namespace_path,
                        target,
                        semantics,
                        diagnostics,
                        unavailable_functions,
                        removed_spans,
                    );
                }
            }
        }
        ExpressionKind::Annotation(annotation) => {
            filter_annotations(
                std::slice::from_mut(annotation.as_mut()),
                namespace_path,
                target,
                semantics,
                diagnostics,
                unavailable_functions,
                removed_spans,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn filter_arrow(
    arrow: &mut ArrowFunctionExpression,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) {
    filter_parameters(
        &mut arrow.parameters,
        namespace_path,
        target,
        semantics,
        diagnostics,
        unavailable_functions,
        removed_spans,
    );
    match &mut arrow.body {
        ArrowFunctionBody::Block(block) => filter_block(
            block,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
        ArrowFunctionBody::Expression(expression) => filter_expression(
            expression,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        ),
    }
}

fn filter_nested_statement_box(
    statement: &Statement,
    namespace_path: &[String],
    target: CompilationTarget,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    unavailable_functions: &mut HashSet<String>,
    removed_spans: &mut Vec<Span>,
) -> Box<Statement> {
    if let Some(filtered) = filter_statements(
        std::slice::from_ref(statement),
        namespace_path,
        target,
        semantics,
        diagnostics,
        unavailable_functions,
        removed_spans,
    )
    .pop()
    {
        Box::new(filtered)
    } else {
        Box::new(Statement {
            span: statement.span,
            kind: StatementKind::Empty,
        })
    }
}

fn filter_compound_statement(statement: &Statement) -> bool {
    match &statement.kind {
        StatementKind::Namespace(_) => true,
        StatementKind::DeclareGlobal(global) => !global.body.is_empty(),
        StatementKind::Block(block) => !block.statements.is_empty(),
        StatementKind::If(_)
        | StatementKind::While(_)
        | StatementKind::DoWhile(_)
        | StatementKind::For(_)
        | StatementKind::ForIn(_)
        | StatementKind::ForOf(_) => true,
        StatementKind::Try(try_statement) => {
            !try_statement.body.statements.is_empty()
                || try_statement
                    .catch_clauses
                    .iter()
                    .any(|clause| !clause.body.statements.is_empty())
                || try_statement
                    .finally_body
                    .as_ref()
                    .is_some_and(|body| !body.statements.is_empty())
        }
        _ => true,
    }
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

fn convert_non_callable_declaration(statement: &mut Statement, removed_spans: &mut Vec<Span>) {
    match &mut statement.kind {
        StatementKind::Function(function) => {
            let replacement = non_callable_function_declaration(function, removed_spans);
            if let Some(replacement) = replacement {
                statement.kind = replacement;
            }
        }
        StatementKind::Export(export) => match &mut export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                convert_non_callable_declaration(inner, removed_spans);
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        _ => {}
    }
}

fn non_callable_function_declaration(
    function: &mut FunctionDeclaration,
    removed_spans: &mut Vec<Span>,
) -> Option<StatementKind> {
    removed_spans.push(function.body.span);
    function.body.statements.clear();
    for parameter in &mut function.parameters {
        parameter.default_value = None;
    }
    if function.name.name.is_empty() {
        if !function.is_generator
            && function
                .return_type
                .as_ref()
                .is_some_and(type_node_requires_value)
        {
            function
                .body
                .statements
                .push(synthetic_unknown_return(function.body.span));
        }
        return None;
    }

    let span = function.span;
    let parameters = function
        .parameters
        .iter()
        .cloned()
        .map(|mut parameter| {
            parameter.annotations.clear();
            parameter.default_value = None;
            parameter.modifiers.clear();
            parameter
        })
        .collect::<Vec<_>>();
    let return_type = function
        .return_type
        .clone()
        .unwrap_or_else(|| void_type_node(function.name.span));
    Some(StatementKind::Interface(InterfaceDeclaration {
        span,
        annotations: Vec::new(),
        name: function.name.clone(),
        type_parameters: Vec::new(),
        extends: Vec::new(),
        members: vec![InterfaceMember {
            span,
            annotations: Vec::new(),
            kind: InterfaceMemberKind::CallSignature(InterfaceCallSignature {
                span,
                type_parameters: function.type_parameters.clone(),
                parameters,
                return_type,
            }),
        }],
        type_computation: None,
    }))
}

fn synthetic_unknown_return(span: Span) -> Statement {
    Statement {
        span,
        kind: StatementKind::Return(ReturnStatement {
            span,
            argument: Some(Expression {
                span,
                kind: ExpressionKind::Quote(QuoteExpression {
                    span,
                    category: QuoteCategory::Statement,
                    body: QuoteBody {
                        span,
                        items: Vec::new(),
                        node: None,
                    },
                }),
            }),
        }),
    }
}

fn void_type_node(span: Span) -> TypeNode {
    TypeNode {
        span,
        kind: TypeNodeKind::Named {
            name: Identifier::new(span, "void"),
            arguments: Vec::new(),
        },
    }
}

fn type_node_requires_value(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. }
            if matches!(name.name.as_str(), "void" | "undefined" | "never") =>
        {
            false
        }
        TypeNodeKind::Parenthesized(inner) => type_node_requires_value(inner),
        _ => true,
    }
}

enum ConditionalSelection {
    Callable(usize),
    DeclarationOnly(usize),
    Ambiguous,
    Unavailable,
}

fn select_implementation(
    candidates: &[FunctionCandidate],
    target: CompilationTarget,
) -> ConditionalSelection {
    let dimension_candidates = candidates
        .iter()
        .filter(|candidate| candidate.condition.matches_dimensions(target))
        .collect::<Vec<_>>();
    if dimension_candidates
        .iter()
        .filter(|candidate| !candidate.condition.explicit)
        .count()
        > 1
    {
        return ConditionalSelection::Ambiguous;
    }

    let callable = dimension_candidates
        .iter()
        .copied()
        .filter(|candidate| candidate.condition.matches_phase(target))
        .collect::<Vec<_>>();
    if !callable.is_empty() {
        return select_most_specific(&callable)
            .map_or(ConditionalSelection::Ambiguous, |selected| {
                ConditionalSelection::Callable(selected)
            });
    }

    if target.evaluation == EvaluationPhase::CompileTime && !dimension_candidates.is_empty() {
        return select_most_specific(&dimension_candidates).map_or(
            ConditionalSelection::Ambiguous,
            ConditionalSelection::DeclarationOnly,
        );
    }

    ConditionalSelection::Unavailable
}

fn select_most_specific(candidates: &[&FunctionCandidate]) -> Option<usize> {
    let most_specific = candidates
        .iter()
        .copied()
        .filter(|candidate| {
            !candidates.iter().any(|other| {
                other.index != candidate.index
                    && other
                        .condition
                        .strictly_more_specific_than(&candidate.condition)
            })
        })
        .collect::<Vec<_>>();
    if most_specific.len() == 1 {
        Some(most_specific[0].index)
    } else {
        None
    }
}

fn conditional_set(annotations: &[Annotation], semantics: &AnnotationSemantics) -> ConditionalSet {
    let mut condition = ConditionalSet::default();
    for annotation in annotations {
        let Some(builtin) = semantics.builtin_macro_for_annotation(annotation) else {
            continue;
        };
        match builtin {
            BuiltinMacro::Platform => {
                condition.explicit = true;
                let platforms = condition.platforms.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    let AnnotationArgument::Expression(expression) = argument else {
                        continue;
                    };
                    if let Some(platform) = semantics
                        .std_enum_member(expression, StdEnum::PlatformTarget)
                        .and_then(Platform::parse)
                    {
                        platforms.insert(platform);
                    }
                }
            }
            BuiltinMacro::Architecture => {
                condition.explicit = true;
                let architectures = condition.architectures.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    let AnnotationArgument::Expression(expression) = argument else {
                        continue;
                    };
                    if let Some(architecture) = semantics
                        .std_enum_member(expression, StdEnum::ArchitectureTarget)
                        .and_then(Architecture::parse)
                    {
                        architectures.insert(architecture);
                    }
                }
            }
            BuiltinMacro::Evaluation => {
                condition.explicit = true;
                let evaluations = condition.evaluations.get_or_insert_with(BTreeSet::new);
                for argument in &annotation.arguments {
                    let AnnotationArgument::Expression(expression) = argument else {
                        continue;
                    };
                    if let Some(evaluation) = semantics
                        .std_enum_member(expression, StdEnum::EvaluationTarget)
                        .and_then(evaluation_phase)
                    {
                        evaluations.insert(evaluation);
                    }
                }
            }
            BuiltinMacro::Transparent => {}
        }
    }
    if condition.platforms.as_ref().is_some_and(|platforms| {
        crate::stdlib::enum_members("std", "PlatformTarget")
            .is_some_and(|members| platforms.len() == members.len())
    }) {
        condition.platforms = None;
    }
    if condition
        .architectures
        .as_ref()
        .is_some_and(|architectures| {
            crate::stdlib::enum_members("std", "ArchitectureTarget")
                .is_some_and(|members| architectures.len() == members.len())
        })
    {
        condition.architectures = None;
    }
    condition
}

fn evaluation_phase(member: &str) -> Option<EvaluationPhase> {
    match member {
        "CompileTime" => Some(EvaluationPhase::CompileTime),
        "Runtime" => Some(EvaluationPhase::Runtime),
        _ => None,
    }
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

fn function_is_exported(statement: &Statement) -> bool {
    match &statement.kind {
        StatementKind::Function(_) => false,
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                function_is_exported(inner) || matches!(inner.kind, StatementKind::Function(_))
            }
            _ => false,
        },
        _ => false,
    }
}

fn conditional_signature(function: &FunctionDeclaration) -> ConditionalSignature {
    let type_parameter_names = function
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<Vec<_>>();
    ConditionalSignature {
        name: function.name.name.clone(),
        type_parameters: function
            .type_parameters
            .iter()
            .map(|parameter| {
                crate::resolve::alpha_normalized_type_parameter_key(
                    parameter,
                    &type_parameter_names,
                )
            })
            .collect(),
        parameters: function
            .parameters
            .iter()
            .map(|parameter| ConditionalParameter {
                type_key: parameter.type_node.as_ref().map(|type_node| {
                    crate::resolve::alpha_normalized_type_key_for_parameters(
                        type_node,
                        &function.type_parameters,
                    )
                }),
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
            })
            .collect(),
    }
}

fn conditional_implementation(
    function: &FunctionDeclaration,
    statement: &Statement,
) -> ConditionalImplementation {
    ConditionalImplementation {
        return_type: function.return_type.as_ref().map(|type_node| {
            crate::resolve::alpha_normalized_type_key_for_parameters(
                type_node,
                &function.type_parameters,
            )
        }),
        is_async: function.is_async,
        is_generator: function.is_generator,
        exported: function_is_exported(statement),
    }
}

fn validate_conditional_annotations(
    statement: &Statement,
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match &statement.kind {
        StatementKind::Namespace(namespace) => {
            validate_statement_annotations(&namespace.annotations, semantics, diagnostics, false);
        }
        StatementKind::Function(function) => {
            validate_statement_annotations(&function.annotations, semantics, diagnostics, true);
        }
        StatementKind::Import(import) => {
            validate_statement_annotations(&import.annotations, semantics, diagnostics, true);
        }
        StatementKind::Class(class) => {
            validate_statement_annotations(&class.annotations, semantics, diagnostics, false);
            for member in &class.members {
                validate_statement_annotations(&member.annotations, semantics, diagnostics, false);
            }
        }
        StatementKind::Enum(enum_declaration) => {
            validate_statement_annotations(
                &enum_declaration.annotations,
                semantics,
                diagnostics,
                false,
            );
        }
        StatementKind::Interface(interface) => {
            validate_statement_annotations(&interface.annotations, semantics, diagnostics, false);
            for member in &interface.members {
                validate_statement_annotations(&member.annotations, semantics, diagnostics, false);
            }
        }
        StatementKind::TypeAlias(type_alias) => {
            validate_statement_annotations(&type_alias.annotations, semantics, diagnostics, false);
        }
        StatementKind::Annotation(annotation_declaration) => {
            validate_statement_annotations(
                &annotation_declaration.annotations,
                semantics,
                diagnostics,
                false,
            );
        }
        StatementKind::Macro(macro_declaration) => {
            validate_statement_annotations(
                &macro_declaration.annotations,
                semantics,
                diagnostics,
                false,
            );
        }
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                validate_conditional_annotations(inner, semantics, diagnostics);
            }
            _ => {}
        },
        _ => {}
    }
}

fn validate_statement_annotations(
    annotations: &[Annotation],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
    conditional_allowed: bool,
) {
    for annotation in annotations {
        let Some(builtin) = semantics.builtin_macro_for_annotation(annotation) else {
            continue;
        };
        if !matches!(
            builtin,
            BuiltinMacro::Platform | BuiltinMacro::Architecture | BuiltinMacro::Evaluation
        ) {
            continue;
        }
        if !conditional_allowed {
            diagnostics.push(Diagnostic::error_with_code(
                annotation.span,
                "conditional-macro-invalid-target",
                format!(
                    "`@{}` is only allowed on function declarations and import declarations",
                    builtin_name(builtin)
                ),
            ));
            continue;
        }
        diagnostics.extend(conditional_macro_argument_diagnostics(
            annotation, builtin, semantics,
        ));
    }
}

fn builtin_name(builtin: BuiltinMacro) -> &'static str {
    match builtin {
        BuiltinMacro::Evaluation => "Evaluation",
        BuiltinMacro::Platform => "Platform",
        BuiltinMacro::Architecture => "Architecture",
        BuiltinMacro::Transparent => "Transparent",
    }
}

fn qualified_name(namespace_path: &[String], name: &str) -> String {
    if namespace_path.is_empty() {
        name.to_owned()
    } else {
        format!("{}.{name}", namespace_path.join("."))
    }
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
