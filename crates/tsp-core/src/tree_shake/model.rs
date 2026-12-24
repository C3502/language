//! Tree shaking: model.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ArgInfo {
    Known(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CallSite {
    pub(super) arg_count: usize,
    pub(super) args: Vec<ArgInfo>,
    pub(super) has_spread: bool,
}

#[derive(Debug, Clone)]
pub(super) enum ExportDef {
    Local(String),
    LocalStatement(usize),
    DefaultExpr(usize),
    ReexportNamed { source: String, imported: String },
    ReexportNamespace { source: String },
}

#[derive(Debug, Clone)]
pub(super) struct StarExport {
    pub(super) statement: usize,
    pub(super) source: String,
}

#[derive(Debug, Clone)]
pub(super) struct ImportBinding {
    pub(super) imported: String,
    pub(super) target: Option<PathBuf>,
    pub(super) is_namespace: bool,
}

#[derive(Debug, Clone)]
pub(super) struct ClassInfo {
    pub(super) bases: Vec<String>,
    pub(super) unknown_base: bool,
    pub(super) members: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub(super) struct InterfaceInfo {
    pub(super) bases: Vec<String>,
    pub(super) members: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub(super) struct ModuleInfo {
    pub(super) path: PathBuf,
    pub(super) file: SourceFile,
    pub(super) exports: BTreeMap<String, ExportDef>,
    pub(super) stars: Vec<StarExport>,
    pub(super) imports: BTreeMap<String, ImportBinding>,
    pub(super) function_groups: BTreeMap<String, Vec<usize>>,
    pub(super) classes: BTreeMap<String, ClassInfo>,
    pub(super) interfaces: BTreeMap<String, InterfaceInfo>,
    pub(super) top_var_types: BTreeMap<String, String>,
    pub(super) dependencies: Vec<(usize, Option<PathBuf>)>,
    pub(super) direct_side_effects: bool,
    pub(super) side_effectful: bool,
    pub(super) stmt_impure: Vec<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ShakeState {
    pub(super) active_modules: BTreeSet<PathBuf>,
    pub(super) requested_exports: BTreeSet<(PathBuf, String)>,
    pub(super) all_exports: BTreeSet<PathBuf>,
    pub(super) referenced_names: BTreeSet<(PathBuf, String)>,
    pub(super) plain_refs: BTreeSet<(PathBuf, String)>,
    pub(super) value_refs: BTreeSet<(PathBuf, String)>,
    pub(super) namespace_opaque: BTreeSet<(PathBuf, String)>,
    pub(super) namespace_members: BTreeMap<(PathBuf, String), BTreeSet<String>>,
    pub(super) member_names: BTreeSet<String>,
    pub(super) member_receivers: BTreeSet<(PathBuf, String, String)>,
    pub(super) call_sites: BTreeMap<(PathBuf, String), Vec<CallSite>>,
    pub(super) dynamic_imports: BTreeSet<(PathBuf, String)>,
    pub(super) dynamic_import_unknown: BTreeSet<PathBuf>,
    pub(super) star_used: BTreeSet<(PathBuf, usize)>,
    pub(super) active_extra: BTreeSet<(PathBuf, usize)>,
}

#[derive(Clone, Debug)]
pub(super) struct Resolver {
    pub(super) keys: Vec<PathBuf>,
    pub(super) normalized: BTreeMap<PathBuf, PathBuf>,
}
