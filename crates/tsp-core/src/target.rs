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
    fn matches(&self, target: CompilationTarget) -> bool {
        self.matches_import(target)
            && (self.evaluations.is_some() || target.evaluation == EvaluationPhase::Runtime)
    }

    fn matches_import(&self, target: CompilationTarget) -> bool {
        self.platforms
            .as_ref()
            .is_none_or(|platforms| platforms.contains(&target.platform))
            && self
                .architectures
                .as_ref()
                .is_none_or(|architectures| architectures.contains(&target.architecture))
            && self
                .evaluations
                .as_ref()
                .is_none_or(|evaluations| evaluations.contains(&target.evaluation))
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
        // Ordinary runtime overloads are checked by the overload resolver.
        if !has_conditional_implementation && target.evaluation == EvaluationPhase::Runtime {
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
            if !conditional_set(&import.annotations, semantics).matches_import(target) {
                push_statement_mask_spans(statement, removed_spans);
                continue;
            }
        }
        if let Some(statement) = filter_nested_statement(
            statement,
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
    let mut filter_body = |body: &mut BlockStatement| {
        body.statements = filter_statements(
            &body.statements,
            namespace_path,
            target,
            semantics,
            diagnostics,
            unavailable_functions,
            removed_spans,
        );
    };
    match &mut statement.kind {
        StatementKind::Function(function) => filter_body(&mut function.body),
        StatementKind::Class(class) => {
            for member in &mut class.members {
                match &mut member.kind {
                    ClassMemberKind::Method(method) => filter_body(&mut method.body),
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &mut accessor.body {
                            filter_body(body);
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => filter_body(&mut constructor.body),
                    ClassMemberKind::StaticBlock(block) => filter_body(&mut block.body),
                    _ => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &mut interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &mut member.kind
                {
                    if let Some(body) = &mut method.body {
                        filter_body(body);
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
            _ => {}
        },
        _ => {}
    }
    Some(statement)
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
