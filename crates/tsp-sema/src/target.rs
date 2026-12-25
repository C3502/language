//! Compile-time target description and conditional-compilation filtering.
//!
//! The compiler treats `@Platform`, `@Architecture`, and `@Evaluation` as
//! built-in conditional macros. They are resolved before ordinary macro
//! expansion, dependency discovery, and type checking: every source file is
//! processed by [`filter_source_file`] as soon as it is parsed, and inactive
//! imports, declarations, members, and statements are removed from the AST
//! that enters the [`crate::module_graph::ModuleGraph`].

use tsp_diagnostics::Span;

mod filter;

pub use filter::{
    filter_declaration_file_with_inactive, filter_source_file, filter_source_file_with_inactive,
};

/// Operating-system family recognized by `@Platform`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PlatformTarget {
    Windows,
    MacOS,
    Linux,
    Android,
    IOS,
    HarmonyOS,
    OpenHarmony,
    FreeBSD,
}

impl PlatformTarget {
    /// Every platform in declaration order.
    pub const ALL: [Self; 8] = [
        Self::Windows,
        Self::MacOS,
        Self::Linux,
        Self::Android,
        Self::IOS,
        Self::HarmonyOS,
        Self::OpenHarmony,
        Self::FreeBSD,
    ];

    /// Parses a platform name case-insensitively (`macos`, `linux`, ...).
    pub fn parse(name: &str) -> Option<Self> {
        match normalize(name).as_str() {
            "windows" | "win" => Some(Self::Windows),
            "macos" | "darwin" | "osx" => Some(Self::MacOS),
            "linux" => Some(Self::Linux),
            "android" => Some(Self::Android),
            "ios" => Some(Self::IOS),
            "harmonyos" | "harmony" => Some(Self::HarmonyOS),
            "openharmony" => Some(Self::OpenHarmony),
            "freebsd" => Some(Self::FreeBSD),
            _ => None,
        }
    }

    /// Canonical spelling used in diagnostics and CLI messages.
    pub fn as_str(self) -> &'static str {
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

    fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// CPU architecture recognized by `@Architecture`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ArchitectureTarget {
    X64,
    ARM64,
    X86,
    ARM,
    RISCV64,
    WASM32,
    WASM64,
}

impl ArchitectureTarget {
    /// Every architecture in declaration order.
    pub const ALL: [Self; 7] = [
        Self::X64,
        Self::ARM64,
        Self::X86,
        Self::ARM,
        Self::RISCV64,
        Self::WASM32,
        Self::WASM64,
    ];

    /// Parses an architecture name case-insensitively (`x64`, `arm64`, ...).
    pub fn parse(name: &str) -> Option<Self> {
        match normalize(name).as_str() {
            "x64" | "x8664" | "amd64" => Some(Self::X64),
            "arm64" | "aarch64" => Some(Self::ARM64),
            "x86" | "i386" | "i686" => Some(Self::X86),
            "arm" | "arm32" | "armv7" => Some(Self::ARM),
            "riscv64" | "riscv" => Some(Self::RISCV64),
            "wasm32" => Some(Self::WASM32),
            "wasm64" => Some(Self::WASM64),
            _ => None,
        }
    }

    /// Canonical spelling used in diagnostics and CLI messages.
    pub fn as_str(self) -> &'static str {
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

    fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// Phase in which an annotated declaration is active (`@Evaluation`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EvaluationPhase {
    CompileTime,
    Runtime,
}

impl EvaluationPhase {
    /// Parses an evaluation phase case-insensitively.
    pub fn parse(name: &str) -> Option<Self> {
        match normalize(name).as_str() {
            "compiletime" | "compile" => Some(Self::CompileTime),
            "runtime" | "run" => Some(Self::Runtime),
            _ => None,
        }
    }

    /// Canonical spelling used in diagnostics and CLI messages.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CompileTime => "compile-time",
            Self::Runtime => "runtime",
        }
    }

    fn bit(self) -> u32 {
        match self {
            Self::CompileTime => 1,
            Self::Runtime => 2,
        }
    }
}

/// Complete compilation target used by conditional compilation and code
/// generation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CompilationTarget {
    pub platform: PlatformTarget,
    pub architecture: ArchitectureTarget,
    pub evaluation: EvaluationPhase,
}

impl CompilationTarget {
    /// Detects the host platform and architecture from Rust `cfg!` values.
    /// Evaluation defaults to [`EvaluationPhase::Runtime`].
    pub fn host() -> Self {
        let platform = if cfg!(target_os = "windows") {
            PlatformTarget::Windows
        } else if cfg!(target_os = "macos") {
            PlatformTarget::MacOS
        } else if cfg!(target_os = "ios") {
            PlatformTarget::IOS
        } else if cfg!(target_os = "android") {
            PlatformTarget::Android
        } else if cfg!(target_os = "freebsd") {
            PlatformTarget::FreeBSD
        } else {
            PlatformTarget::Linux
        };
        let architecture = if cfg!(target_arch = "aarch64") {
            ArchitectureTarget::ARM64
        } else if cfg!(target_arch = "x86") {
            ArchitectureTarget::X86
        } else if cfg!(target_arch = "arm") {
            ArchitectureTarget::ARM
        } else if cfg!(target_arch = "riscv64") {
            ArchitectureTarget::RISCV64
        } else if cfg!(target_arch = "wasm32") {
            ArchitectureTarget::WASM32
        } else if cfg!(target_arch = "wasm64") {
            ArchitectureTarget::WASM64
        } else {
            ArchitectureTarget::X64
        };
        Self {
            platform,
            architecture,
            evaluation: EvaluationPhase::Runtime,
        }
    }
}

/// Effective set of targets on which a declaration or import is active.
///
/// Each dimension is a bitmask; an unconstrained dimension contains every
/// value. Evaluation defaults to `Runtime` only, matching the language rule
/// that declarations are runtime-only unless `@Evaluation` says otherwise.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConditionSet {
    pub(crate) platforms: u32,
    pub(crate) architectures: u32,
    pub(crate) evaluations: u32,
}

impl ConditionSet {
    pub(crate) const PLATFORM_ALL: u32 = (1 << PlatformTarget::ALL.len()) - 1;
    pub(crate) const ARCHITECTURE_ALL: u32 = (1 << ArchitectureTarget::ALL.len()) - 1;
    pub(crate) const EVALUATION_RUNTIME: u32 = 2;

    /// Returns whether `target` belongs to this applicable set.
    pub(crate) fn matches(&self, target: CompilationTarget) -> bool {
        self.platforms & target.platform.bit() != 0
            && self.architectures & target.architecture.bit() != 0
            && self.evaluations & target.evaluation.bit() != 0
    }

    /// Returns whether `self` is a strict subset of `other`.
    pub(crate) fn is_strict_subset_of(&self, other: &Self) -> bool {
        let contained = self.platforms & !other.platforms == 0
            && self.architectures & !other.architectures == 0
            && self.evaluations & !other.evaluations == 0;
        contained
            && (self.platforms != other.platforms
                || self.architectures != other.architectures
                || self.evaluations != other.evaluations)
    }

    /// Picks a representative target inside this condition set, keeping each
    /// dimension of `base` when it already matches and otherwise taking the
    /// first matching value in declaration order (evaluation prefers
    /// [`EvaluationPhase::Runtime`] over [`EvaluationPhase::CompileTime`]).
    ///
    /// Returns `None` when any dimension of the condition is empty, meaning
    /// no compilation target can satisfy it.
    pub fn sample_target(&self, base: CompilationTarget) -> Option<CompilationTarget> {
        let platform = if self.platforms & base.platform.bit() != 0 {
            base.platform
        } else {
            PlatformTarget::ALL
                .into_iter()
                .find(|platform| self.platforms & platform.bit() != 0)?
        };
        let architecture = if self.architectures & base.architecture.bit() != 0 {
            base.architecture
        } else {
            ArchitectureTarget::ALL
                .into_iter()
                .find(|architecture| self.architectures & architecture.bit() != 0)?
        };
        let evaluation = if self.evaluations & base.evaluation.bit() != 0 {
            base.evaluation
        } else if self.evaluations & EvaluationPhase::Runtime.bit() != 0 {
            EvaluationPhase::Runtime
        } else if self.evaluations & EvaluationPhase::CompileTime.bit() != 0 {
            EvaluationPhase::CompileTime
        } else {
            return None;
        };
        Some(CompilationTarget {
            platform,
            architecture,
            evaluation,
        })
    }
}

/// A source span excluded by conditional compilation for the active target,
/// paired with a representative target where that item is active (if
/// satisfiable).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct InactiveRegion {
    pub span: Span,
    pub active_target: Option<CompilationTarget>,
}

/// A parsed `--platform` / `--arch` CLI pair (or defaults) resolved against
/// the host target.
pub fn target_from_cli(
    platform: Option<&str>,
    architecture: Option<&str>,
) -> Result<CompilationTarget, String> {
    let mut target = CompilationTarget::host();
    if let Some(name) = platform {
        target.platform = PlatformTarget::parse(name)
            .ok_or_else(|| format!("unknown platform target `{name}`"))?;
    }
    if let Some(name) = architecture {
        target.architecture = ArchitectureTarget::parse(name)
            .ok_or_else(|| format!("unknown architecture target `{name}`"))?;
    }
    Ok(target)
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|ch| !matches!(ch, '-' | '_' | ' ' | '\t'))
        .flat_map(char::to_lowercase)
        .collect()
}
