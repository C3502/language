//! JavaScript emitter: emitter construction and finalization.

use super::*;

impl Emitter {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        runtime: Runtime,
        used_names: BTreeSet<String>,
        interfaces: InterfaceDefaults,
        interface_names: BTreeSet<String>,
        class_names: BTreeSet<String>,
        method_names: BTreeSet<String>,
        enums: HashMap<String, bool>,
        existing_values: BTreeSet<String>,
        compile_time_names: BTreeSet<String>,
        operators_enabled: bool,
        process_bindings: ProcessBindings,
        bundle: Option<BundleContext>,
    ) -> Self {
        let mut all_used = used_names.clone();
        for name in runtime.allocated_names() {
            all_used.insert(name.clone());
        }
        Self {
            out: String::new(),
            indent: 0,
            diagnostics: Vec::new(),
            runtime,
            used_names: all_used,
            fresh_names: BTreeSet::new(),
            interfaces,
            interface_names,
            class_names,
            method_names,
            enums,
            existing_values,
            compile_time_names,
            declared_namespaces: BTreeSet::new(),
            namespace_members: HashMap::new(),
            namespace_scopes: Vec::new(),
            live_bindings: HashMap::new(),
            local_scopes: Vec::new(),
            length_receivers: vec![BTreeSet::new()],
            size_receivers: vec![BTreeSet::new()],
            match_yield: false,
            temp_counter: 0,
            operators_enabled,
            process_bindings,
            bundle,
            needed_interfaces: BTreeSet::new(),
            fn_type_params: Vec::new(),
            class_type_params: Vec::new(),
            return_types: Vec::new(),
            overload_spans: HashMap::new(),
            overload_declarations: HashMap::new(),
            exported_overload_names: BTreeSet::new(),
            emitted_overload_wrappers: BTreeSet::new(),
        }
    }

    pub(crate) fn finish(mut self) -> (String, Vec<Diagnostic>, Runtime) {
        let exports = self
            .bundle
            .take()
            .map(|bundle| (bundle.module_var, bundle.exports));
        if let Some((module_var, exports)) = exports {
            let mut prefix = String::new();
            for name in &self.needed_interfaces {
                let iface = self.runtime.name(IFACE);
                prefix.push_str(&format!("const {name} = {iface}({});\n", js_string(name)));
            }
            let global = self.need(GLOBAL);
            let mut body = String::new();
            body.push_str("const ");
            body.push_str(&module_var);
            body.push_str(" = await (async () => {\n");
            body.push_str(&prefix);
            body.push_str(&self.out);
            let exports_var = format!("{module_var}_exports");
            body.push_str(&format!("const {exports_var} = {{}};\n"));
            for export in &exports {
                if let BundleExport::Entry(name, expr) = export {
                    body.push_str(&format!(
                        "{global}.Object.defineProperty({exports_var}, {}, {{ enumerable: true, get: () => ({expr}) }});\n",
                        js_string(name)
                    ));
                }
            }
            for export in &exports {
                if let BundleExport::Star(dep) = export {
                    let key = "__tsp_key";
                    body.push_str(&format!(
                        "for (const {key} of {global}.Object.keys({dep})) {{\n\
                         if ({key} !== \"default\" && !{global}.Object.prototype.hasOwnProperty.call({exports_var}, {key})) {{\n\
                         {global}.Object.defineProperty({exports_var}, {key}, {{ enumerable: true, get: () => {dep}[{key}] }});\n\
                         }}\n\
                         }}\n"
                    ));
                }
            }
            body.push_str(&format!("return {exports_var};\n}})();\n\n"));
            return (body, self.diagnostics, self.runtime);
        }
        let mut body = String::new();
        for name in &self.needed_interfaces {
            let iface = self.runtime.name(IFACE);
            body.push_str(&format!("const {name} = {iface}({});\n", js_string(name)));
        }
        body.push_str(&self.out);
        (body, self.diagnostics, self.runtime)
    }
}
