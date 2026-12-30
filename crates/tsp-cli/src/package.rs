//! Package-mode CLI commands implementing `language-design.md` 1.19.1–1.19.6.
//!
//! Every command in this module discovers the nearest `tsp.json`, validates
//! the manifest through [`tsp_pkg::PackageManifest`], and reuses the
//! existing single-file compilation pipeline for individual entries so that
//! zero-configuration single-file mode stays unchanged.

use crate::commands::{build_file, check_file};
use crate::runner::run_file;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tsp_backend_c::NativeOptions;
use tsp_diagnostics::render_all;
use tsp_driver::CompileSession;
use tsp_pkg::{
    absolute_path, build_entry_list, collect_manifest_entries, default_package_segment,
    expand_workspace_members, find_nearest_manifest, find_workspace_root,
    normalize_dependency_path, normalize_lexical_path as normalize_lexical, read_manifest,
    resolve_build_targets, solve_lockfile_with_warnings, validate_package_name,
    write_initial_manifest, write_manifest, BuildConfig, BuildEntry, BuildTarget, DependencySpec,
    ExportEntry, LockedSource, PackageManifest, VersionReq, WorkspaceConfig,
};
use tsp_sema::CompilationTarget;

// ---------------------------------------------------------------------------
// Path and manifest helpers
// ---------------------------------------------------------------------------

fn current_dir() -> Result<PathBuf, ExitCode> {
    std::env::current_dir()
        .map(|dir| absolute_path(&dir))
        .map_err(|error| {
            eprintln!("error: failed to determine the current directory: {error}");
            ExitCode::FAILURE
        })
}

/// Locates the nearest package root and manifest from the current directory.
fn current_package() -> Result<(PathBuf, PathBuf), ExitCode> {
    let cwd = current_dir()?;
    let Some(manifest_path) = find_nearest_manifest(&cwd) else {
        eprintln!(
            "error: no `tsp.json` found in `{}` or any parent directory",
            cwd.display()
        );
        return Err(ExitCode::FAILURE);
    };
    let root = manifest_path
        .parent()
        .map(absolute_path)
        .unwrap_or_else(|| cwd.clone());
    Ok((root, manifest_path))
}

/// Reads and validates a manifest, printing diagnostics on failure.
fn load_manifest(path: &Path) -> Result<PackageManifest, ExitCode> {
    match read_manifest(path) {
        Ok(manifest) => Ok(manifest),
        Err(message) => {
            eprintln!("error: {message}");
            Err(ExitCode::FAILURE)
        }
    }
}

fn package_label(root: &Path, manifest: &PackageManifest) -> String {
    manifest
        .name
        .clone()
        .unwrap_or_else(|| root.display().to_string())
}

fn manifest_of(root: &Path) -> String {
    root.join("tsp.json").display().to_string()
}

// ---------------------------------------------------------------------------
// `tsp check` (package mode)
// ---------------------------------------------------------------------------

/// Checks the enclosing package or every member of the enclosing workspace.
pub(crate) fn check_package_mode(target: CompilationTarget, json: bool) -> ExitCode {
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    let manifest = match load_manifest(&manifest_path) {
        Ok(manifest) => manifest,
        Err(code) => return code,
    };

    let mut success = true;
    if let Some(workspace) = &manifest.workspace {
        let members = expand_workspace_members(&root, &workspace.members);
        for member in members {
            let member_manifest_path = member.join("tsp.json");
            match load_manifest(&member_manifest_path) {
                Ok(member_manifest) => {
                    if !check_package_entries(&member, &member_manifest, target, json) {
                        success = false;
                    }
                }
                Err(_) => success = false,
            }
        }
        if manifest.name.is_some() && !check_package_entries(&root, &manifest, target, json) {
            success = false;
        }
    } else if !check_package_entries(&root, &manifest, target, json) {
        success = false;
    }

    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn check_package_entries(
    root: &Path,
    manifest: &PackageManifest,
    target: CompilationTarget,
    json: bool,
) -> bool {
    let entries = collect_manifest_entries(root, manifest);
    if entries.is_empty() {
        println!(
            "checked package {}: no entries",
            package_label(root, manifest)
        );
        return true;
    }
    let mut success = true;
    for entry in entries {
        if check_file(&entry, target, json) != ExitCode::SUCCESS {
            success = false;
        }
    }
    success
}

// ---------------------------------------------------------------------------
// `tsp build` (package mode)
// ---------------------------------------------------------------------------

struct BuildSettings {
    target_override: Option<String>,
    emit_c: bool,
    force: bool,
    native_options: NativeOptions,
    compilation_target: CompilationTarget,
    interrupt: Option<Arc<AtomicBool>>,
}

/// Builds the enclosing package, or every member of the enclosing workspace.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_package_mode(
    target_override: Option<&str>,
    emit_c: bool,
    force: bool,
    native_options: NativeOptions,
    compilation_target: CompilationTarget,
    interrupt: Option<Arc<AtomicBool>>,
) -> ExitCode {
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    let manifest = match load_manifest(&manifest_path) {
        Ok(manifest) => manifest,
        Err(code) => return code,
    };
    let settings = BuildSettings {
        target_override: target_override.map(str::to_string),
        emit_c,
        force,
        native_options,
        compilation_target,
        interrupt,
    };

    let mut success = true;
    if let Some(workspace) = &manifest.workspace {
        for member in expand_workspace_members(&root, &workspace.members) {
            match load_manifest(&member.join("tsp.json")) {
                Ok(member_manifest) => {
                    if !build_package(&member, &member_manifest, &settings) {
                        success = false;
                    }
                }
                Err(_) => success = false,
            }
        }
        if manifest.name.is_some()
            && manifest.build.is_some()
            && !build_package(&root, &manifest, &settings)
        {
            success = false;
        }
    } else if !build_package(&root, &manifest, &settings) {
        success = false;
    }

    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn build_package(root: &Path, manifest: &PackageManifest, settings: &BuildSettings) -> bool {
    let label = package_label(root, manifest);
    let manifest_path = manifest_of(root);
    let Some(configs) = manifest
        .build
        .as_ref()
        .filter(|configs| !configs.is_empty())
    else {
        if manifest.exports.contains_key(".") || root.join("src/index.tsp").is_file() {
            eprintln!(
                "error: package `{label}` has no `build` configuration in {manifest_path}; add a `build` section (for example {{\"entry\": \"./src/index.tsp\", \"target\": [\"js\"]}})"
            );
        } else {
            eprintln!("error: package `{label}` has no `build` configuration in {manifest_path}");
        }
        return false;
    };

    let mut success = true;
    for config in configs {
        let entries = match build_entry_list(&config.entry) {
            Ok(entries) => entries,
            Err(message) => {
                eprintln!("error: {message}");
                success = false;
                continue;
            }
        };
        let targets = match resolve_build_targets(config, settings.target_override.as_deref()) {
            Ok(targets) => targets,
            Err(message) => {
                eprintln!("error: {message}");
                success = false;
                continue;
            }
        };
        let has_native = targets.contains(&BuildTarget::Native);
        if settings.emit_c && !has_native {
            eprintln!("error: --emit-c is only supported with --target native");
            success = false;
            continue;
        }
        if !has_native
            && (settings.native_options.opt_level > 0 || settings.native_options.sanitize)
        {
            eprintln!("error: --opt and --sanitize are only supported with --target native");
            success = false;
            continue;
        }
        let out_dir = normalize_lexical(&root.join(&config.out_dir));
        if let Err(error) = fs::create_dir_all(&out_dir) {
            eprintln!(
                "error: failed to create output directory {}: {error}",
                out_dir.display()
            );
            success = false;
            continue;
        }

        for (name, entry_relative) in &entries {
            let entry_path = normalize_lexical(&root.join(entry_relative));
            let mut entry_ok = true;
            for target in &targets {
                let output_path = match target {
                    BuildTarget::Js => out_dir.join(format!("{name}.mjs")),
                    BuildTarget::Native if settings.emit_c => out_dir.join(format!("{name}.c")),
                    BuildTarget::Native => {
                        out_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
                    }
                };
                if let Some(parent) = output_path.parent() {
                    if let Err(error) = fs::create_dir_all(parent) {
                        eprintln!(
                            "error: failed to create directory {}: {error}",
                            parent.display()
                        );
                        entry_ok = false;
                        continue;
                    }
                }
                let output = output_path.to_string_lossy().into_owned();
                let code = match target {
                    BuildTarget::Js => build_file(
                        &entry_path,
                        "js",
                        Some(&output),
                        false,
                        settings.force,
                        NativeOptions::default(),
                        settings.compilation_target,
                        settings.interrupt.clone(),
                    ),
                    BuildTarget::Native => {
                        let mut options = settings.native_options.clone();
                        if options.interrupt.is_none() {
                            options.interrupt = settings.interrupt.clone();
                        }
                        build_file(
                            &entry_path,
                            "native",
                            Some(&output),
                            settings.emit_c,
                            settings.force,
                            options,
                            settings.compilation_target,
                            settings.interrupt.clone(),
                        )
                    }
                };
                if code != ExitCode::SUCCESS {
                    entry_ok = false;
                }
            }
            if config.dtsp && entry_ok {
                let dtsp_path = out_dir.join(format!("{name}.d.tsp"));
                if let Err(message) =
                    generate_declaration(&entry_path, &dtsp_path, settings.compilation_target)
                {
                    eprintln!("error: {message}");
                    entry_ok = false;
                }
            }
            if !entry_ok {
                success = false;
            }
        }
    }
    success
}

fn generate_declaration(
    entry: &Path,
    output: &Path,
    compilation_target: CompilationTarget,
) -> Result<(), String> {
    let model = tsp_sema::SemanticModel::analyze_disk_file_with_target(entry, compilation_target)
        .map_err(|error| format!("failed to read {}: {error}", entry.display()))?;
    let mut session = CompileSession::new(&model);
    let prepared = session
        .prepare_for_codegen()
        .map_err(|_| format!("declaration generation interrupted for {}", entry.display()))?;
    if prepared.has_errors() {
        return Err(render_all(
            &prepared.all_diagnostics_in_raw_coordinates(),
            prepared.raw_sources(),
        ));
    }
    let declarations = tsp_driver::emit_prepared_declaration_graph(prepared, output)?;
    for declaration in declarations {
        if let Some(parent) = declaration.output_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
        }
        fs::write(&declaration.output_path, declaration.content).map_err(|error| {
            format!(
                "failed to write {}: {error}",
                declaration.output_path.display()
            )
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `tsp run` (package mode)
// ---------------------------------------------------------------------------

/// Runs a package `bin` entry (or the sole/default entry) from `tsp.json`.
pub(crate) fn run_package_mode(
    bin_name: Option<&str>,
    target: &str,
    options: NativeOptions,
    compilation_target: CompilationTarget,
) -> ExitCode {
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    let manifest = match load_manifest(&manifest_path) {
        Ok(manifest) => manifest,
        Err(code) => return code,
    };

    let entry_relative = match bin_name {
        Some(name) => match manifest.bin.get(name) {
            Some(path) => path.clone(),
            None => {
                eprintln!(
                    "error: bin `{name}` is not defined in {}",
                    manifest_path.display()
                );
                if manifest.bin.is_empty() {
                    eprintln!("available bins: (none)");
                } else {
                    let names: Vec<&str> = manifest.bin.keys().map(String::as_str).collect();
                    eprintln!("available bins: {}", names.join(", "));
                }
                return ExitCode::FAILURE;
            }
        },
        None => {
            if manifest.bin.len() == 1 {
                manifest.bin.values().next().cloned().unwrap_or_default()
            } else if manifest.bin.len() > 1 {
                let names: Vec<&str> = manifest.bin.keys().map(String::as_str).collect();
                eprintln!(
                    "error: {} defines multiple bins ({}); specify one with `tsp run <binName>`",
                    manifest_path.display(),
                    names.join(", ")
                );
                return ExitCode::FAILURE;
            } else if root.join("src/index.tsp").is_file() {
                "./src/index.tsp".to_string()
            } else if let Some(export) = manifest.exports.get(".") {
                match export {
                    ExportEntry::Simple(path) => path.clone(),
                    ExportEntry::Layered { types, source } => {
                        source.clone().or_else(|| types.clone()).unwrap_or_default()
                    }
                }
            } else {
                eprintln!(
                    "error: no `bin`, `exports[\".\"]`, or `src/index.tsp` entry found in {}",
                    manifest_path.display()
                );
                return ExitCode::FAILURE;
            }
        }
    };
    let entry_path = normalize_lexical(&root.join(entry_relative));
    run_file(&entry_path, target, options, compilation_target)
}

// ---------------------------------------------------------------------------
// `tsp init`
// ---------------------------------------------------------------------------

/// Creates a `tsp.json` manifest (and a starter `src/index.tsp` for packages).
pub(crate) fn init_command(
    name: Option<&str>,
    private: bool,
    workspace: bool,
    force: bool,
) -> ExitCode {
    let cwd = match current_dir() {
        Ok(dir) => dir,
        Err(code) => return code,
    };
    let manifest_path = cwd.join("tsp.json");
    if manifest_path.exists() && !force {
        eprintln!(
            "error: {} already exists; pass --force to overwrite it",
            manifest_path.display()
        );
        return ExitCode::FAILURE;
    }

    let (manifest, create_source) = if workspace {
        (
            PackageManifest {
                private: true,
                workspace: Some(WorkspaceConfig {
                    members: vec!["packages/*".to_string()],
                }),
                ..PackageManifest::default()
            },
            false,
        )
    } else {
        let package_name = match name {
            Some(name) => match validate_package_name(name) {
                Ok(()) => name.to_string(),
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            },
            None => format!("@local/{}", default_package_segment(&cwd)),
        };
        let mut exports = BTreeMap::new();
        exports.insert(
            ".".to_string(),
            ExportEntry::Layered {
                types: Some("./dist/index.d.tsp".to_string()),
                source: Some("./src/index.tsp".to_string()),
            },
        );
        let build = BuildConfig {
            entry: BuildEntry::Single("./src/index.tsp".to_string()),
            dtsp: true,
            out_dir: "dist".to_string(),
            target: vec![BuildTarget::Js],
        };
        (
            PackageManifest {
                name: Some(package_name),
                version: Some("0.1.0".to_string()),
                private,
                exports,
                build: Some(vec![build]),
                ..PackageManifest::default()
            },
            true,
        )
    };

    let write_result = if workspace {
        write_manifest(&manifest_path, &manifest)
    } else {
        write_initial_manifest(&manifest_path, &manifest)
    };
    if let Err(message) = write_result {
        eprintln!("error: {message}");
        return ExitCode::FAILURE;
    }
    if create_source {
        let src_dir = cwd.join("src");
        let index_path = src_dir.join("index.tsp");
        if !index_path.exists() {
            if let Err(error) = fs::create_dir_all(&src_dir) {
                eprintln!("error: failed to create {}: {error}", src_dir.display());
                return ExitCode::FAILURE;
            }
            let package_name = manifest.name.as_deref().unwrap_or("@local/package");
            if let Err(error) = fs::write(&index_path, default_index_source(package_name)) {
                eprintln!("error: failed to write {}: {error}", index_path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    println!("created {}", manifest_path.display());
    ExitCode::SUCCESS
}

fn default_index_source(package_name: &str) -> String {
    format!(
        "import {{ Console }} from \"std/process\"\n\nexport function main(): void {{\n  Console.info(\"hello from {package_name}\")\n}}\n\nmain()\n"
    )
}

// ---------------------------------------------------------------------------
// `tsp install`, `tsp add`, `tsp remove`
// ---------------------------------------------------------------------------

/// Resolves dependencies for the enclosing package or workspace and writes
/// the shared root `tsp.lock`.
pub(crate) fn install_command() -> ExitCode {
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    if let Err(code) = load_manifest(&manifest_path) {
        return code;
    }
    update_lockfile_for_package(&root)
}

/// Adds a dependency to the nearest manifest and updates the root `tsp.lock`.
pub(crate) fn add_command(
    package: &str,
    dev: bool,
    path: Option<&str>,
    workspace: bool,
    git: Option<&str>,
    rev: Option<&str>,
) -> ExitCode {
    let (name, range) = match package.rfind('@') {
        Some(index) if index > 0 => (&package[..index], Some(&package[index + 1..])),
        _ => (package, None),
    };
    if let Err(message) = validate_package_name(name) {
        eprintln!("error: {message}");
        return ExitCode::FAILURE;
    }
    if let Some(range) = range {
        if let Err(error) = VersionReq::parse(range) {
            eprintln!("error: `{range}` is not a valid SemVer range: {error}");
            return ExitCode::FAILURE;
        }
    }
    let source_count =
        usize::from(path.is_some()) + usize::from(workspace) + usize::from(git.is_some());
    if source_count > 1 {
        eprintln!("error: `--path`, `--workspace`, and `--git` are mutually exclusive");
        return ExitCode::FAILURE;
    }
    if rev.is_some() && git.is_none() {
        eprintln!("error: `--rev` requires `--git`");
        return ExitCode::FAILURE;
    }
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    let mut manifest = match load_manifest(&manifest_path) {
        Ok(manifest) => manifest,
        Err(code) => return code,
    };
    if manifest.workspace.is_some() && manifest.name.is_none() {
        eprintln!(
            "error: {} is a virtual workspace; run `tsp add` from a workspace member",
            manifest_path.display()
        );
        return ExitCode::FAILURE;
    }
    let normalized_path = match path {
        Some(path) => match normalize_dependency_path(&root, path) {
            Ok(path) => Some(path),
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    let spec = if let Some(path) = &normalized_path {
        let target = normalize_lexical(&root.join(path));
        match read_manifest(&target.join("tsp.json")) {
            Ok(target_manifest) => {
                if target_manifest.name.as_deref() != Some(name) {
                    eprintln!(
                        "error: path dependency `{name}` resolves to `{}` whose package name is `{}`",
                        target.display(),
                        target_manifest.name.as_deref().unwrap_or("<none>")
                    );
                    return ExitCode::FAILURE;
                }
            }
            Err(message) => {
                eprintln!("error: path dependency `{name}` is invalid: {message}");
                return ExitCode::FAILURE;
            }
        }
        DependencySpec::Path { path: path.clone() }
    } else if workspace {
        let Some((ws_root, ws_manifest)) = find_workspace_root(&root) else {
            eprintln!(
                "error: `--workspace` requires a workspace root `tsp.json` with `workspace.members`"
            );
            return ExitCode::FAILURE;
        };
        let members = ws_manifest
            .workspace
            .as_ref()
            .map(|workspace| expand_workspace_members(&ws_root, &workspace.members))
            .unwrap_or_default();
        let found = members.iter().any(|member| {
            read_manifest(&member.join("tsp.json"))
                .ok()
                .and_then(|member_manifest| member_manifest.name)
                .as_deref()
                == Some(name)
        });
        if !found {
            eprintln!("error: workspace has no member package named `{name}`");
            return ExitCode::FAILURE;
        }
        DependencySpec::Workspace
    } else if let Some(git) = git {
        DependencySpec::Git {
            git: git.to_string(),
            rev: rev.map(str::to_string),
            tag: None,
            branch: None,
        }
    } else {
        DependencySpec::Registry(range.unwrap_or("^0.1.0").to_string())
    };

    if dev {
        manifest.dev_dependencies.insert(name.to_string(), spec);
    } else {
        manifest.dependencies.insert(name.to_string(), spec);
    }
    if let Err(message) = write_manifest(&manifest_path, &manifest) {
        eprintln!("error: {message}");
        return ExitCode::FAILURE;
    }
    let code = update_lockfile_for_package(&root);
    if code != ExitCode::SUCCESS {
        return code;
    }
    println!(
        "added `{name}` to {} in {}",
        if dev {
            "devDependencies"
        } else {
            "dependencies"
        },
        manifest_path.display()
    );
    ExitCode::SUCCESS
}

/// Removes a dependency from the nearest manifest and updates the root `tsp.lock`.
pub(crate) fn remove_command(package: &str) -> ExitCode {
    if let Err(message) = validate_package_name(package) {
        eprintln!("error: {message}");
        return ExitCode::FAILURE;
    }
    let (root, manifest_path) = match current_package() {
        Ok(package) => package,
        Err(code) => return code,
    };
    let mut manifest = match load_manifest(&manifest_path) {
        Ok(manifest) => manifest,
        Err(code) => return code,
    };
    if manifest.workspace.is_some() && manifest.name.is_none() {
        eprintln!(
            "error: {} is a virtual workspace; run `tsp remove` from a workspace member",
            manifest_path.display()
        );
        return ExitCode::FAILURE;
    }
    let removed_dependency = manifest.dependencies.remove(package).is_some();
    let removed_dev_dependency = manifest.dev_dependencies.remove(package).is_some();
    if !removed_dependency && !removed_dev_dependency {
        eprintln!(
            "error: package `{package}` is not listed in `dependencies` or `devDependencies` of {}",
            manifest_path.display()
        );
        return ExitCode::FAILURE;
    }
    if let Err(message) = write_manifest(&manifest_path, &manifest) {
        eprintln!("error: {message}");
        return ExitCode::FAILURE;
    }
    let code = update_lockfile_for_package(&root);
    if code != ExitCode::SUCCESS {
        return code;
    }
    println!("removed `{package}` from {}", manifest_path.display());
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------------------
// Lockfile generation
// ---------------------------------------------------------------------------

fn update_lockfile_for_package(package_root: &Path) -> ExitCode {
    let lock_root = match find_workspace_root(package_root) {
        Some((workspace_root, _)) => workspace_root,
        None => absolute_path(package_root),
    };
    let solved = match solve_lockfile_with_warnings(&lock_root) {
        Ok(solved) => solved,
        Err(error) => {
            for line in error.lines() {
                eprintln!("error: {line}");
            }
            return ExitCode::FAILURE;
        }
    };
    for warning in &solved.warnings {
        eprintln!("warning: {warning}");
    }
    let lock_path = lock_root.join("tsp.lock");
    if let Err(error) = solved.lockfile.save(&lock_path) {
        eprintln!("error: failed to write {}: {error}", lock_path.display());
        return ExitCode::FAILURE;
    }
    println!(
        "resolved {} package(s) into {}",
        solved.lockfile.packages.len(),
        lock_path.display()
    );
    for package in solved.lockfile.packages.values() {
        println!(
            "  {}@{} ({})",
            package.name,
            package.version,
            locked_source_label(&package.source)
        );
    }
    ExitCode::SUCCESS
}

fn locked_source_label(source: &LockedSource) -> String {
    match source {
        LockedSource::Registry => "registry".to_string(),
        LockedSource::Path { path } => format!("path:{path}"),
        LockedSource::Workspace { path } => format!("workspace:{path}"),
        LockedSource::Git { git, rev } => format!("git:{git}#{rev}"),
    }
}
