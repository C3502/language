//! JavaScript emitter: import binding and standard import emission.

use super::*;

impl Emitter {
    pub(super) fn emit_import(&mut self, declaration: &ImportDeclaration) {
        if declaration.is_type_only {
            return;
        }
        let source = declaration.source.value.as_str();
        if crate::is_compile_time_module(source) {
            // `std/ast` and `std/types` only exist while the compiler runs.
            // Importing them must not emit any runtime import statement.
            return;
        }
        if source.starts_with('.') && self.bundle.is_some() {
            self.emit_local_module_binding(source, declaration);
            return;
        }
        let standard_library = source == crate::PROCESS_MODULE
            || source == "std"
            || source == "std/index"
            || source == "std/operator"
            || source == "std/collections"
            || source == "std/async"
            || source == "std/math"
            || source == "std/time"
            || source == "std/encoding";
        if !standard_library && declaration.default_import.is_some() {
            self.unsupported(declaration.span, "默认导入");
            return;
        }
        if !standard_library && declaration.namespace_import.is_some() {
            self.unsupported(declaration.span, "命名空间导入");
            return;
        }
        if declaration.named_imports.is_empty()
            && declaration.default_import.is_none()
            && declaration.namespace_import.is_none()
        {
            self.unsupported(declaration.span, "空的具名导入列表");
            return;
        }
        if source == crate::PROCESS_MODULE {
            self.emit_process_import(declaration);
            return;
        }
        self.emit_std_import(declaration, source);
    }

    fn emit_process_import(&mut self, declaration: &ImportDeclaration) {
        if declaration.default_import.is_some() {
            self.unsupported(declaration.span, "标准库默认导入");
            return;
        }
        if let Some(namespace) = &declaration.namespace_import {
            self.check_binding_name(namespace);
            let console = self.process_bindings.console.clone();
            let process = self.process_bindings.process.clone();
            self.line(&format!(
                "const {} = {{ Console: {console}, Process: {process} }};",
                namespace.name
            ));
        }
        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            let internal = match imported.name.as_str() {
                "Console" => self.process_bindings.console.clone(),
                "Process" => self.process_bindings.process.clone(),
                _ => {
                    self.unsupported(
                        specifier.span,
                        format!(
                            "从 \u{60}{PROCESS_MODULE}\u{60} 导入 \u{60}{}\u{60}（目前只支持 \u{60}Console\u{60} 与 \u{60}Process\u{60}）",
                            imported.name
                        ),
                    );
                    continue;
                }
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.check_binding_name(local);
            self.line(&format!("const {} = {internal};", local.name));
        }
    }

    pub(super) fn emit_local_module_binding(
        &mut self,
        source: &str,
        declaration: &ImportDeclaration,
    ) {
        let exports = self
            .bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .cloned();
        if exports
            .as_ref()
            .is_some_and(|exports| exports.body_is_compile_time_only)
        {
            // The imported module only declares macros, types and other
            // compile-time entities, so the whole import statement is erased
            // and the module is never initialized at runtime.
            return;
        }
        let Some(module_var) = self
            .bundle
            .as_ref()
            .and_then(|bundle| bundle.imports.get(source).cloned())
        else {
            self.unsupported(declaration.span, format!("无法解析相对模块 {source}"));
            return;
        };
        if let Some(default) = &declaration.default_import {
            if !self.target_export_is_compile_time(source, "default") {
                self.check_binding_name(default);
                let expression = format!("{module_var}[\"default\"]");
                self.line(&format!("const {} = {expression};", default.name));
                self.live_bindings.insert(default.name.clone(), expression);
            }
        }
        if let Some(namespace) = &declaration.namespace_import {
            self.check_binding_name(namespace);
            self.line(&format!("const {} = {module_var};", namespace.name));
            self.live_bindings
                .insert(namespace.name.clone(), module_var.clone());
        }
        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            if self.target_export_is_compile_time(source, &imported.name) {
                // Macros, types, interfaces and annotations have no runtime
                // representation, so the binding is dropped.
                continue;
            }
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.check_binding_name(local);
            if self.is_interface_name(&imported.name) {
                self.ensure_interface(&local.name);
                continue;
            }
            let expression = format!("{module_var}[{}]", js_string(&imported.name));
            self.line(&format!("const {} = {expression};", local.name));
            self.live_bindings.insert(local.name.clone(), expression);
        }
    }

    /// Whether the named export of a relative module only exists at compile
    /// time.
    pub(super) fn target_export_is_compile_time(&self, source: &str, name: &str) -> bool {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .is_some_and(|exports| exports.is_compile_time(name))
    }

    /// Whether a relative module only declares compile-time entities.
    pub(super) fn target_module_is_compile_time_only(&self, source: &str) -> bool {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.import_exports.get(source))
            .is_some_and(|exports| exports.body_is_compile_time_only)
    }

    pub(super) fn emit_std_import(&mut self, declaration: &ImportDeclaration, source: &str) {
        let module = match source {
            "std" | "std/index" => "std",
            "std/operator" | "std/collections" | "std/async" | "std/math" | "std/time"
            | "std/encoding" => source,
            _ => {
                self.unsupported(
                    declaration.span,
                    format!("从 {source} 导入模块（目前只支持 {PROCESS_MODULE}）"),
                );
                return;
            }
        };
        if declaration.default_import.is_some() {
            self.unsupported(declaration.span, "标准库默认导入");
            return;
        }
        if let Some(namespace) = &declaration.namespace_import {
            self.check_binding_name(namespace);
            match module {
                "std/operator" => {
                    let ordering = self.need(ORDERING);
                    self.line(&format!(
                        "const {} = {{ Ordering: {ordering} }};",
                        namespace.name
                    ));
                }
                "std/async" => {
                    let std = self.need(STD);
                    self.line(&format!(
                        "const {} = {{ Promise: {std}.Promise, SettleMode: {std}.SettleMode, AbortController: {std}.AbortController, AbortSignal: {std}.AbortSignal, Timer: {std}.Timer }};",
                        namespace.name
                    ));
                }
                "std/math" => {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std}.Math;", namespace.name));
                }
                "std/time" => {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std}.Time;", namespace.name));
                }
                "std/encoding" => {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std}.Encoding;", namespace.name));
                }
                _ => {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std};", namespace.name));
                }
            }
        }
        if module == "std/operator"
            && !declaration.named_imports.is_empty()
            && declaration.named_imports.iter().all(|specifier| {
                specifier.is_type_only
                    || specifier
                        .imported
                        .as_identifier()
                        .is_some_and(|imported| self.is_interface_name(&imported.name))
            })
        {
            // Every export of `std/operator` is a protocol interface, so the
            // import carries no runtime value and is erased.
            return;
        }
        for specifier in &declaration.named_imports {
            if specifier.is_type_only {
                continue;
            }
            let Some(imported) = specifier.imported.as_identifier() else {
                self.unsupported(specifier.span, "以字符串命名的导入项");
                continue;
            };
            let local = specifier.local.as_ref().unwrap_or(imported);
            self.check_binding_name(local);
            let name = imported.name.as_str();
            if module == "std/operator" {
                if name == "Ordering" {
                    let ordering = self.need(ORDERING);
                    self.line(&format!("const {} = {ordering};", local.name));
                } else if self.is_interface_name(name) {
                    self.ensure_interface(&local.name);
                } else {
                    self.unsupported(specifier.span, format!("从 {source} 导入 {name}"));
                }
                continue;
            }
            if name == "IteratorResult" {
                let std = self.need(STD);
                self.line(&format!("const {} = {std}.IteratorResult;", local.name));
                continue;
            }
            if name == "Iterator" {
                let std = self.need(STD);
                self.line(&format!("const {} = {std}.Iterator;", local.name));
                continue;
            }
            let skip_interface = matches!(
                name,
                "Disposable"
                    | "Iterable"
                    | "ReadonlyArray"
                    | "ReadonlyMap"
                    | "ReadonlySet"
                    | "ReadonlySetLike"
                    | "Generator"
                    | "Constructor"
                    | "ArrayLike"
                    | "TypedArrayIterator"
            );
            if skip_interface {
                if name == "ReadonlyArray" && local.name != "ReadonlyArray" {
                    let std = self.need(STD);
                    self.line(&format!("const {} = {std}.Array;", local.name));
                } else {
                    self.ensure_interface(&local.name);
                }
                continue;
            }
            let std = self.need(STD);
            self.line(&format!("const {} = {std}.{name};", local.name));
        }
    }
}
