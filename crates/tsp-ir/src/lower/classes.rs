//! Class and interface declaration collection.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::Lowerer;

impl Lowerer<'_> {
    pub(crate) fn link_classes(&mut self) {
        for class_index in 0..self.program.classes.len() {
            let symbol = self.program.classes[class_index].symbol;
            let registry = self.model.registry();
            let base = registry
                .class(symbol)
                .and_then(|info| info.base_class)
                .and_then(|ty| match self.model.types().get(ty) {
                    Type::Nominal { symbol, .. } => self
                        .class_ids
                        .get(&self.implementation_symbol(*symbol))
                        .copied(),
                    _ => None,
                });
            let builtin_base = match base {
                Some(_) => None,
                None => registry
                    .class(symbol)
                    .and_then(|info| info.base_class)
                    .and_then(|ty| match self.model.types().get(ty) {
                        Type::Nominal { symbol, .. } => {
                            let symbol = self.implementation_symbol(*symbol);
                            if self.class_ids.contains_key(&symbol) {
                                return None;
                            }
                            let name = self.model.symbols().symbol(symbol).name.clone();
                            (name == "Error").then_some(name)
                        }
                        _ => None,
                    }),
            };
            self.program.classes[class_index].base = base;
            self.program.classes[class_index].builtin_base = builtin_base;
            let mut resolved_interfaces = Vec::new();
            let mut seen = HashSet::new();
            let mut queue = self.program.classes[class_index].interfaces.clone();
            let mut index = 0;
            while let Some(interface) = queue.get(index).copied() {
                index += 1;
                if seen.insert(interface) {
                    resolved_interfaces.push(interface);
                    if let Some(info) = registry.interface(interface) {
                        queue.extend(info.extends.iter().filter_map(|ty| {
                            match self.model.types().get(*ty) {
                                Type::Nominal { symbol, .. } => {
                                    Some(self.implementation_symbol(*symbol))
                                }
                                _ => None,
                            }
                        }));
                    }
                }
            }
            self.program.classes[class_index].interfaces = resolved_interfaces;
        }
    }

    pub(crate) fn collect_classes(&mut self) {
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
                    self.collect_class_statement(module.id, statement);
                }
            }
        }
    }

    pub(crate) fn collect_class_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            match declaration.as_ref() {
                AstDeclaration::Class(class) => self.collect_class(module, class),
                AstDeclaration::Namespace(namespace) => {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.collect_class_statement(module, inner);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn collect_class(&mut self, module: ModuleId, class: &ClassDeclaration) {
        let Some(name) = &class.name else {
            return;
        };
        let Some(symbol) = self.symbol_at_span(module, name.span) else {
            return;
        };
        let id = ClassId(self.next_class);
        self.next_class += 1;
        self.class_ids.insert(symbol, id);

        let info = self.model.registry().class(symbol).cloned();
        let interfaces: Vec<SymbolId> = info
            .as_ref()
            .map(|info| {
                info.implements
                    .iter()
                    .filter_map(|ty| self.nominal_symbol(*ty))
                    .collect()
            })
            .unwrap_or_default();

        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut constructors = Vec::new();
        let mut static_blocks_count = 0usize;

        for member in &class.members {
            match member {
                ClassMember::Field {
                    annotations,
                    is_static,
                    is_readonly,
                    name: field_name,
                    ..
                } => {
                    let field_symbol = self.symbol_at_span(module, field_name.span);
                    let ty = field_symbol
                        .and_then(|symbol| self.model.type_of_symbol(symbol))
                        .unwrap_or(TypeId::UNKNOWN);
                    let injected = annotations.iter().find_map(|annotation| {
                        match self.model.capability_annotation(annotation.span)? {
                            tsp_sema::model::CapabilityAnnotation::InjectBinding { tag } => {
                                Some(CoreCapability {
                                    ty,
                                    tag: tag.clone(),
                                })
                            }
                            _ => None,
                        }
                    });
                    let default = injected.as_ref().map(|key| CoreExpr {
                        kind: CoreExprKind::Capability { key: key.clone() },
                        ty,
                        span: field_name.span,
                    });
                    fields.push(CoreField {
                        name: field_name.name.clone(),
                        ty,
                        is_static: *is_static,
                        is_readonly: *is_readonly,
                        default,
                        injected,
                    });
                }
                ClassMember::Method { .. } => {}
                ClassMember::Getter {
                    name: getter_name, ..
                } => {
                    // Getters are exposed as `get_<name>` methods; the
                    // evaluator's MemberGet checks for the matching getter.
                    let _ = getter_name;
                }
                ClassMember::Setter { .. } => {}
                ClassMember::Constructor { params, .. } => {
                    for param in params {
                        if param.access.is_none() && !param.is_readonly {
                            continue;
                        }
                        let BindingPattern::Ident {
                            name: param_name, ..
                        } = &param.pattern
                        else {
                            continue;
                        };
                        if !fields.iter().any(|field| field.name == param_name.name) {
                            let ty = self
                                .symbol_at_span(module, param_name.span)
                                .and_then(|symbol| self.model.type_of_symbol(symbol))
                                .unwrap_or(TypeId::UNKNOWN);
                            fields.push(CoreField {
                                name: param_name.name.clone(),
                                ty,
                                is_static: false,
                                is_readonly: param.is_readonly,
                                default: None,
                                injected: None,
                            });
                        }
                    }
                }
                ClassMember::StaticBlock { .. } => {
                    static_blocks_count += 1;
                }
            }
        }

        let mut method_counts: HashMap<(String, bool), usize> = HashMap::new();
        for member in &class.members {
            if let ClassMember::Method {
                is_static,
                name: member_name,
                ..
            } = member
            {
                *method_counts
                    .entry((member_name.name.clone(), *is_static))
                    .or_insert(0) += 1;
            }
        }
        let mut method_ordinals: HashMap<(String, bool), usize> = HashMap::new();
        let ctor_count = class
            .members
            .iter()
            .filter(|member| matches!(member, ClassMember::Constructor { .. }))
            .count();

        let mut next_ctor = 0usize;
        for member in &class.members {
            match member {
                ClassMember::Method {
                    is_static,
                    is_abstract,
                    is_async,
                    is_generator,
                    name: member_name,
                    body,
                    span,
                    ..
                } => {
                    let key = (member_name.name.clone(), *is_static);
                    let total = method_counts.get(&key).copied().unwrap_or(1);
                    let ordinal = *method_ordinals.get(&key).unwrap_or(&0);
                    method_ordinals.insert(key.clone(), ordinal + 1);
                    let mangled = if total > 1 {
                        format!("{}.{}${}", name.name, member_name.name, ordinal)
                    } else {
                        format!("{}.{}", name.name, member_name.name)
                    };
                    let func = self.alloc_function(member_name.name.clone(), mangled, *span);
                    let method_symbol = self.symbol_at_span(module, member_name.span);
                    let carries_effect_row =
                        self.member_carries_effect_row(symbol, &member_name.name);
                    {
                        let core = &mut self.program.functions[func.0 as usize];
                        core.symbol = method_symbol;
                        core.is_async = *is_async;
                        core.is_generator = *is_generator;
                        core.effectful = carries_effect_row;
                    }
                    if let Some(method_symbol) = method_symbol {
                        self.set_symbol_capabilities(func, method_symbol, None);
                    }
                    let key = MethodKey {
                        owner: symbol,
                        name: member_name.name.clone(),
                        is_static: *is_static,
                        overload_index: ordinal,
                    };
                    let dispatch_name = self
                        .dispatch_slot_for(&key)
                        .unwrap_or_else(|| member_name.name.clone());
                    self.method_funcs.insert(key, func);
                    methods.push(CoreMethod {
                        func,
                        name: member_name.name.clone(),
                        dispatch_name,
                        is_static: *is_static,
                        is_abstract: *is_abstract || body.is_none(),
                        dispatch: Vec::new(),
                    });
                }
                ClassMember::Getter {
                    is_static,
                    is_abstract,
                    name: getter_name,
                    body,
                    span,
                    ..
                } => {
                    let mangled = format!("{}.get_{}", name.name, getter_name.name);
                    let func = self.alloc_function(getter_name.name.clone(), mangled, *span);
                    let method_symbol = self.symbol_at_span(module, getter_name.span);
                    self.program.functions[func.0 as usize].symbol = method_symbol;
                    if let Some(method_symbol) = method_symbol {
                        self.set_symbol_capabilities(func, method_symbol, None);
                    }
                    methods.push(CoreMethod {
                        func,
                        name: format!("get_{}", getter_name.name),
                        dispatch_name: format!("get_{}", getter_name.name),
                        is_static: *is_static,
                        is_abstract: *is_abstract || body.is_none(),
                        dispatch: Vec::new(),
                    });
                }
                ClassMember::Setter {
                    is_static,
                    is_abstract,
                    name: setter_name,
                    body,
                    span,
                    ..
                } => {
                    let mangled = format!("{}.set_{}", name.name, setter_name.name);
                    let func = self.alloc_function(setter_name.name.clone(), mangled, *span);
                    let method_symbol = self.symbol_at_span(module, setter_name.span);
                    self.program.functions[func.0 as usize].symbol = method_symbol;
                    if let Some(method_symbol) = method_symbol {
                        self.set_symbol_capabilities(func, method_symbol, None);
                    }
                    methods.push(CoreMethod {
                        func,
                        name: format!("set_{}", setter_name.name),
                        dispatch_name: format!("set_{}", setter_name.name),
                        is_static: *is_static,
                        is_abstract: *is_abstract || body.is_none(),
                        dispatch: Vec::new(),
                    });
                }
                ClassMember::Constructor { span, .. } => {
                    let ordinal = next_ctor;
                    next_ctor += 1;
                    let mangled = if ctor_count > 1 {
                        format!("{}.constructor${ordinal}", name.name)
                    } else {
                        format!("{}.constructor", name.name)
                    };
                    let func = self.alloc_function("constructor".to_string(), mangled, *span);
                    self.program.functions[func.0 as usize].capabilities = self
                        .capabilities_from_sema(
                            self.model
                                .effects()
                                .class_requirements
                                .get(&symbol)
                                .map_or(&[], Vec::as_slice),
                        );
                    constructors.push(func);
                    self.ctor_funcs.insert((symbol, ordinal), func);
                }
                _ => {}
            }
        }

        self.program.classes.push(CoreClass {
            id,
            symbol,
            name: name.name.clone(),
            base: None,
            builtin_base: None,
            interfaces,
            fields,
            constructors,
            methods,
            default_methods: Vec::new(),
            method_aliases: Vec::new(),
            static_blocks: vec![Vec::new(); static_blocks_count],
        });
        if let Some(index) = self.module_index(module) {
            self.program.modules[index].classes.push(id);
        }
    }

    pub(crate) fn collect_interfaces(&mut self) {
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
                    self.collect_interface_statement(module.id, statement);
                }
            }
        }
    }

    pub(crate) fn collect_interface_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            match declaration.as_ref() {
                AstDeclaration::Interface(interface) => {
                    self.collect_interface(module, interface);
                }
                AstDeclaration::Namespace(namespace) => {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.collect_interface_statement(module, inner);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn collect_interface(&mut self, module: ModuleId, interface: &InterfaceDeclaration) {
        let Some(symbol) = self.symbol_at_span(module, interface.name.span) else {
            return;
        };
        let mut extends = Vec::new();
        for ty in &interface.extends {
            if let Some(base) = self.type_ref_symbol(module, ty) {
                extends.push(base);
            }
        }
        self.interface_extends.insert(symbol, extends);

        let mut counts: HashMap<String, usize> = HashMap::new();
        for member in &interface.members {
            if let InterfaceMember::Method { name, .. } = member {
                *counts.entry(name.name.clone()).or_insert(0) += 1;
            }
        }
        let mut ordinals: HashMap<String, usize> = HashMap::new();
        for member in &interface.members {
            match member {
                InterfaceMember::Method {
                    is_default,
                    name,
                    body,
                    span,
                    ..
                } => {
                    let ordinal = *ordinals.get(&name.name).unwrap_or(&0);
                    ordinals.insert(name.name.clone(), ordinal + 1);
                    if !is_default || body.is_none() {
                        continue;
                    }
                    let total = counts.get(&name.name).copied().unwrap_or(1);
                    let mangled = if total > 1 {
                        format!("{}.{}${}", interface.name.name, name.name, ordinal)
                    } else {
                        format!("{}.{}", interface.name.name, name.name)
                    };
                    let func = self.alloc_function(name.name.clone(), mangled, *span);
                    self.program.functions[func.0 as usize].symbol =
                        self.symbol_at_span(module, name.span);
                    self.program.functions[func.0 as usize].effectful =
                        self.member_carries_effect_row(symbol, &name.name);
                    self.default_methods
                        .insert((symbol, name.name.clone(), ordinal), func);
                    self.method_funcs.insert(
                        MethodKey {
                            owner: symbol,
                            name: name.name.clone(),
                            is_static: false,
                            overload_index: ordinal,
                        },
                        func,
                    );
                    if let Some(index) = self.module_index(module) {
                        self.program.modules[index].functions.push(func);
                    }
                }
                InterfaceMember::Getter {
                    is_default: true,
                    name,
                    body: Some(_),
                    span,
                    ..
                } => {
                    let mangled = format!("{}.get_{}", interface.name.name, name.name);
                    let func = self.alloc_function(name.name.clone(), mangled, *span);
                    self.default_methods
                        .insert((symbol, format!("get_{}", name.name), 0), func);
                    self.interface_accessors
                        .entry(symbol)
                        .or_default()
                        .push((format!("get_{}", name.name), func));

                    if let Some(index) = self.module_index(module) {
                        self.program.modules[index].functions.push(func);
                    }
                }
                InterfaceMember::Setter {
                    is_default: true,
                    name,
                    body: Some(_),
                    span,
                    ..
                } => {
                    let mangled = format!("{}.set_{}", interface.name.name, name.name);
                    let func = self.alloc_function(name.name.clone(), mangled, *span);
                    self.default_methods
                        .insert((symbol, format!("set_{}", name.name), 0), func);
                    self.interface_accessors
                        .entry(symbol)
                        .or_default()
                        .push((format!("set_{}", name.name), func));

                    if let Some(index) = self.module_index(module) {
                        self.program.modules[index].functions.push(func);
                    }
                }
                _ => {}
            }
        }
    }
}
