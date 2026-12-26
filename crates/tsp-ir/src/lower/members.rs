//! Function signature collection, globals, and interface default methods.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::Lowerer;

impl Lowerer<'_> {
    pub(crate) fn collect_functions(&mut self) {
        let modules: Vec<LoadedModule> = self
            .model
            .modules()
            .iter()
            .filter(|module| !module.is_declaration_file)
            .cloned()
            .collect();
        for module in &modules {
            for item in &module.ast.items {
                if let ModuleItem::Statement(statement) = item {
                    self.collect_function_statement(module.id, statement);
                }
            }
        }
    }

    pub(crate) fn collect_function_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            match declaration.as_ref() {
                AstDeclaration::Function(function) => {
                    self.collect_function(module, statement.id, function);
                }
                AstDeclaration::Namespace(namespace) => {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.collect_function_statement(module, inner);
                        }
                    }
                }
                AstDeclaration::Macro(macro_declaration) => {
                    if let Some(body) = &macro_declaration.body {
                        let symbol = self.symbol_at_span(module, macro_declaration.name.span);
                        let name = macro_declaration.name.name.clone();
                        let mangled = format!("macro_{name}");
                        let func = self.alloc_function(name, mangled, macro_declaration.span);
                        self.program.functions[func.0 as usize].symbol = symbol;
                        self.program.functions[func.0 as usize].is_macro = true;
                        if let Some(index) = self.module_index(module) {
                            self.program.modules[index].functions.push(func);
                        }
                        let _ = body;
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn collect_function(
        &mut self,
        module: ModuleId,
        node: NodeId,
        function: &FunctionDeclaration,
    ) {
        let name = function
            .name
            .as_ref()
            .map_or("default", |name| name.name.as_str());
        let (overload_symbol, overload_index) =
            if let Some(found) = self.node_overloads.get(&(module, node)).copied() {
                found
            } else {
                let Some(symbol) = self.symbol_at_span(
                    module,
                    function
                        .name
                        .as_ref()
                        .map_or(function.span, |name| name.span),
                ) else {
                    return;
                };
                (symbol, 0)
            };
        let total = self.model.symbols().symbol(overload_symbol).overloads.len();
        let mangled = if total > 1 {
            format!("{name}${overload_index}")
        } else {
            name.to_string()
        };
        let func = self.alloc_function(name.to_string(), mangled, function.span);
        {
            let core = &mut self.program.functions[func.0 as usize];
            core.symbol = Some(overload_symbol);
            core.is_async = function.is_async;
            core.is_generator = function.is_generator;
        }
        self.node_funcs.insert((module, node), func);
        self.func_overloads
            .insert((overload_symbol, overload_index), func);
        if let Some(index) = self.module_index(module) {
            self.program.modules[index].functions.push(func);
        }
    }

    pub(crate) fn collect_globals(&mut self) {
        let modules: Vec<LoadedModule> = self
            .model
            .modules()
            .iter()
            .filter(|module| !module.is_declaration_file)
            .cloned()
            .collect();
        for module in &modules {
            for item in &module.ast.items {
                match item {
                    ModuleItem::Statement(statement) => {
                        self.collect_global_statement(module.id, statement)
                    }
                    ModuleItem::ExportDefault(default) => {
                        if let Some(symbol) = self.symbol_at_span(module.id, default.span) {
                            self.collect_global(module.id, symbol, "default", VariableKind::Const);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn collect_global_statement(&mut self, module: ModuleId, statement: &Statement) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                self.collect_global_pattern(module, &variable.pattern, variable.kind);
            }
            StmtKind::Decl(declaration) => {
                if let AstDeclaration::Namespace(namespace) = declaration.as_ref() {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.collect_global_statement(module, inner);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn collect_global_pattern(
        &mut self,
        module: ModuleId,
        pattern: &BindingPattern,
        kind: VariableKind,
    ) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let Some(symbol) = self.symbol_at_span(module, name.span) else {
                    return;
                };
                self.collect_global(module, symbol, &name.name, kind);
            }
            BindingPattern::Array { elements, rest, .. } => {
                for element in elements.iter().flatten() {
                    self.collect_global_pattern(module, element, kind);
                }
                if let Some(rest) = rest {
                    self.collect_global_pattern(module, rest, kind);
                }
            }
        }
    }

    fn collect_global(
        &mut self,
        module: ModuleId,
        symbol: SymbolId,
        name: &str,
        kind: VariableKind,
    ) {
        if self.global_ids.contains_key(&symbol) {
            return;
        }
        let id = GlobalId(self.next_global);
        self.next_global += 1;
        let ty = self.model.type_of_symbol(symbol).unwrap_or(TypeId::UNKNOWN);
        self.global_ids.insert(symbol, id);
        self.global_by_name.insert(name.to_string(), id);
        self.program.globals.push(CoreGlobal {
            id,
            symbol,
            module,
            name: name.to_string(),
            mutable: matches!(kind, VariableKind::Let),
            ty,
            init: None,
        });
        if let Some(index) = self.module_index(module) {
            self.program.modules[index].globals.push(id);
        }
    }

    pub(crate) fn materialize_default_methods(&mut self) {
        let class_ids: Vec<ClassId> = self.program.classes.iter().map(|class| class.id).collect();
        let mut done = HashSet::new();
        for class in class_ids {
            self.materialize_class_defaults(class, &mut done);
        }
    }

    fn materialize_class_defaults(&mut self, class_id: ClassId, done: &mut HashSet<ClassId>) {
        if !done.insert(class_id) {
            return;
        }
        let Some(core) = self.program.class(class_id).cloned() else {
            return;
        };
        if let Some(base) = core.base {
            self.materialize_class_defaults(base, done);
        }
        let method_key = |method: &CoreMethod| {
            let shape: Vec<_> = self
                .program
                .function(method.func)
                .into_iter()
                .flat_map(|func| &func.params)
                .map(|param| {
                    (
                        self.param_dispatch(param),
                        param.is_optional || param.default.is_some(),
                        param.is_rest,
                    )
                })
                .collect();
            (method.name.clone(), shape)
        };
        let mut supplied = HashSet::new();
        let mut ancestor = Some(class_id);
        let mut visited_classes = HashSet::new();
        while let Some(id) = ancestor.filter(|id| visited_classes.insert(*id)) {
            let Some(class) = self.program.class(id) else {
                break;
            };
            supplied.extend(
                class
                    .methods
                    .iter()
                    .chain(&class.default_methods)
                    .filter(|method| !method.is_static && !method.is_abstract)
                    .map(method_key),
            );
            ancestor = class.base;
        }

        let mut defaults = Vec::new();
        for interface in &core.interfaces {
            if let Some(entries) = self.interface_defaults.get(interface) {
                for (name, _, func) in entries {
                    let mut method = CoreMethod {
                        func: *func,
                        name: name.clone(),
                        is_static: false,
                        is_abstract: false,
                        dispatch: Vec::new(),
                    };
                    let key = method_key(&method);
                    if supplied.insert(key.clone()) {
                        method.dispatch = key.1.into_iter().map(|(ty, _, _)| ty).collect();
                        defaults.push(method);
                    }
                }
            }
        }
        self.program.classes[class_id.0 as usize].default_methods = defaults;
    }
}
