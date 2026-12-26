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
        let Some(name) = &function.name else {
            return;
        };
        let (overload_symbol, overload_index) =
            if let Some(found) = self.node_overloads.get(&(module, node)).copied() {
                found
            } else {
                let Some(symbol) = self.symbol_at_span(module, name.span) else {
                    return;
                };
                (symbol, 0)
            };
        let total = self.model.symbols().symbol(overload_symbol).overloads.len();
        let mangled = if total > 1 {
            format!("{}${}", name.name, overload_index)
        } else {
            name.name.clone()
        };
        let func = self.alloc_function(name.name.clone(), mangled, function.span);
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
                if let ModuleItem::Statement(statement) = item {
                    self.collect_global_statement(module.id, statement);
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
                if self.global_ids.contains_key(&symbol) {
                    return;
                }
                let id = GlobalId(self.next_global);
                self.next_global += 1;
                let ty = self.model.type_of_symbol(symbol).unwrap_or(TypeId::UNKNOWN);
                self.global_ids.insert(symbol, id);
                self.global_by_name.insert(name.name.clone(), id);
                self.program.globals.push(CoreGlobal {
                    id,
                    symbol,
                    module,
                    name: name.name.clone(),
                    mutable: matches!(kind, VariableKind::Let),
                    ty,
                    init: None,
                });
                if let Some(index) = self.module_index(module) {
                    self.program.modules[index].globals.push(id);
                }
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

    pub(crate) fn materialize_default_methods(&mut self) {
        let class_ids: Vec<ClassId> = self.program.classes.iter().map(|class| class.id).collect();
        for class_id in class_ids {
            let Some(core) = self.program.class(class_id).cloned() else {
                continue;
            };
            let own_methods: HashSet<String> = core
                .methods
                .iter()
                .filter(|method| !method.is_static)
                .map(|method| method.name.clone())
                .collect();
            let base_methods: HashSet<String> = core
                .base
                .and_then(|base| self.program.class(base))
                .map(|base| {
                    base.methods
                        .iter()
                        .chain(base.default_methods.iter())
                        .map(|method| method.name.clone())
                        .collect()
                })
                .unwrap_or_default();

            let mut visited_interfaces = HashSet::new();
            let mut queue: Vec<SymbolId> = core.interfaces.clone();
            let mut defaults = Vec::new();
            let mut seen_names = HashSet::new();
            while let Some(interface) = queue.pop() {
                if !visited_interfaces.insert(interface) {
                    continue;
                }
                if let Some(entries) = self.interface_defaults.get(&interface).cloned() {
                    for (name, _ordinal, func) in entries {
                        if own_methods.contains(&name)
                            || base_methods.contains(&name)
                            || !seen_names.insert(name.clone())
                        {
                            continue;
                        }
                        defaults.push(CoreMethod {
                            func,
                            name,
                            is_static: false,
                            is_abstract: false,
                            dispatch: Vec::new(),
                        });
                    }
                }
                if let Some(extends) = self.interface_extends.get(&interface) {
                    queue.extend(extends.iter().copied());
                }
            }
            if !defaults.is_empty() {
                if let Some(class) = self.program.classes.get_mut(class_id.0 as usize) {
                    class.default_methods = defaults;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Body lowering
    // ------------------------------------------------------------------
}
