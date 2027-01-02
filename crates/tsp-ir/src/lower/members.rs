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
        let carries_effect_row = self
            .model
            .type_of_symbol(overload_symbol)
            .is_some_and(|ty| self.type_carries_effect_row(ty));
        {
            let core = &mut self.program.functions[func.0 as usize];
            core.symbol = Some(overload_symbol);
            core.is_async = function.is_async;
            core.is_generator = function.is_generator;
            core.effectful = carries_effect_row;
        }
        self.set_symbol_capabilities(func, overload_symbol, (total > 1).then_some(overload_index));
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

    /// Materialize each semantically selected interface default once on the
    /// class chain, and expose base/interface slot keys on their receiver class.
    pub(crate) fn link_virtual_methods(&mut self) {
        let mut done = HashSet::new();
        for index in 0..self.program.classes.len() {
            self.link_class_methods(self.program.classes[index].id, &mut done);
        }
    }

    fn link_class_methods(&mut self, id: ClassId, done: &mut HashSet<ClassId>) {
        if !done.insert(id) {
            return;
        }
        let core = self.program.classes[id.0 as usize].clone();
        if let Some(base) = core.base {
            self.link_class_methods(base, done);
        }
        let mut ancestors = Vec::new();
        let mut visited = HashSet::from([id]);
        let mut base = core.base;
        while let Some(class) = base.filter(|class| visited.insert(*class)) {
            let class = &self.program.classes[class.0 as usize];
            ancestors.push(class);
            base = class.base;
        }
        let mut defaults = Vec::new();
        let mut default_owners: HashMap<_, _> = ancestors
            .iter()
            .rev()
            .flat_map(|class| {
                class
                    .default_methods
                    .iter()
                    .map(|method| (method.func, class.id))
            })
            .collect();
        let mut aliases = Vec::new();
        let mut linked = HashSet::new();
        for alias in self.model.method_aliases(core.symbol) {
            let implementation = self.implementation_method_key(&alias.implementation);
            let Some(&func) = self.method_funcs.get(&implementation) else {
                continue;
            };
            let dispatch_name = self
                .dispatch_slot_for(&implementation)
                .unwrap_or_else(|| implementation.name.clone());
            let owner = if let Some(&class) = self.class_ids.get(&implementation.owner) {
                class
            } else {
                *default_owners.entry(func).or_insert_with(|| {
                    let dispatch = self.program.functions[func.0 as usize]
                        .params
                        .iter()
                        .map(|param| self.param_dispatch(param))
                        .collect();
                    defaults.push(CoreMethod {
                        func,
                        name: implementation.name.clone(),
                        dispatch_name: dispatch_name.clone(),
                        is_static: false,
                        is_abstract: false,
                        dispatch,
                    });
                    id
                })
            };
            let slot = self
                .dispatch_slot_for(&self.implementation_method_key(&alias.slot))
                .unwrap_or_else(|| alias.slot.name.clone());
            if slot != dispatch_name && linked.insert((slot.clone(), implementation.is_static)) {
                aliases.push(CoreMethodAlias {
                    slot,
                    owner,
                    implementation: dispatch_name,
                    func,
                    is_static: implementation.is_static,
                });
            }
        }

        // Accessors are not method overloads: retain the plain runtime keys.
        let mut supplied: HashSet<_> = std::iter::once(&core)
            .chain(ancestors.iter().copied())
            .flat_map(|class| class.methods.iter().chain(&class.default_methods))
            .filter(|method| !method.is_static && !method.is_abstract)
            .map(|method| method.name.as_str())
            .collect();
        for (name, func) in core
            .interfaces
            .iter()
            .filter_map(|interface| self.interface_accessors.get(interface))
            .flatten()
        {
            if supplied.insert(name) {
                defaults.push(CoreMethod {
                    func: *func,
                    name: name.clone(),
                    dispatch_name: name.clone(),
                    is_static: false,
                    is_abstract: false,
                    dispatch: Vec::new(),
                });
            }
        }
        let core = &mut self.program.classes[id.0 as usize];
        core.default_methods = defaults;
        core.method_aliases = aliases;
    }
}
