//! Declaration collection: modules, enums, and symbol indexing.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::support::{decode_string_literal, parse_signed_int_literal};
use super::Lowerer;

impl Lowerer<'_> {
    pub(crate) fn index_symbols(&mut self) {
        self.enum_parents = build_enum_parents(self.model.symbols());
        let symbols = self.model.symbols();
        for symbol in symbols.iter_symbols() {
            self.span_symbols
                .entry(symbol.decl_span)
                .or_insert(symbol.id);
            if symbol.kind == SymbolKind::Function {
                for (index, node) in symbol.overloads.iter().enumerate() {
                    self.node_overloads
                        .insert((symbol.module, *node), (symbol.id, index));
                }
            }
            if symbol.kind == SymbolKind::EnumMember {
                if let Some(enum_symbol) = self.enum_parent_of(symbol.id) {
                    if let Some(enum_id) = self.enum_ids.get(&enum_symbol).copied() {
                        let index = self
                            .enum_variant_index(enum_symbol, &symbol.name)
                            .unwrap_or(0);
                        self.enum_variant_ids.insert(symbol.id, (enum_id, index));
                    }
                }
            }
        }
    }

    /// Finds the parent enum symbol of an `EnumMember` symbol.
    pub(crate) fn enum_parent_of(&self, member: SymbolId) -> Option<SymbolId> {
        self.enum_parents.get(&member).copied()
    }

    pub(crate) fn enum_variant_index(&self, enum_symbol: SymbolId, name: &str) -> Option<usize> {
        let info = self.model.registry().enumeration(enum_symbol)?;
        info.variants
            .iter()
            .position(|variant| variant.name == name)
    }

    pub(crate) fn create_modules(&mut self) {
        let graph: &ModuleGraph = self.model.modules();
        for module in graph.iter() {
            if module.is_declaration_file {
                continue;
            }
            let index = self.program.modules.len();
            self.module_index.insert(module.id, index);
            self.program.modules.push(CoreModule {
                id: module.id,
                path: module.path.clone(),
                is_stdlib: module.is_stdlib,
                imports: Vec::new(),
                exports: Vec::new(),
                init_stmts: Vec::new(),
                functions: Vec::new(),
                classes: Vec::new(),
                enums: Vec::new(),
                globals: Vec::new(),
            });
        }
    }

    pub(crate) fn module_index(&self, module: ModuleId) -> Option<usize> {
        self.module_index.get(&module).copied()
    }

    pub(crate) fn symbol_at_span(&self, module: ModuleId, span: Span) -> Option<SymbolId> {
        self.span_symbols
            .get(&span)
            .copied()
            .filter(|symbol| self.model.symbols().symbol(*symbol).module == module)
    }

    /// Whether a semantic callable type still carries unresolved effect-row
    /// variables contributed by a `with E` clause. Such a callable may
    /// dynamically raise an algebraic effect once `E` is instantiated with an
    /// effect type, so both backends must build its effect stepper.
    pub(crate) fn type_carries_effect_row(&self, ty: TypeId) -> bool {
        match self.model.types().get(ty) {
            Type::Callable(callable) => !callable.with_row_vars.is_empty(),
            Type::OverloadSet(items) | Type::Union(items) => {
                items.iter().any(|item| self.type_carries_effect_row(*item))
            }
            _ => false,
        }
    }

    /// Whether the named member of `owner` has any overload whose signature
    /// still carries effect-row variables.
    pub(crate) fn member_carries_effect_row(&self, owner: SymbolId, name: &str) -> bool {
        self.model
            .registry()
            .member(owner, name)
            .is_some_and(|member| {
                member
                    .overloads
                    .iter()
                    .any(|overload| self.type_carries_effect_row(overload.ty))
            })
    }

    pub(crate) fn alloc_function(&mut self, name: String, mangled: String, span: Span) -> FuncId {
        let id = FuncId(self.next_func);
        self.next_func += 1;
        self.program.functions.push(CoreFunction {
            id,
            symbol: None,
            name,
            mangled_name: mangled,
            is_async: false,
            is_generator: false,
            effectful: false,
            is_macro: false,
            params: Vec::new(),
            capabilities: Vec::new(),
            captures: Vec::new(),
            lexical_receiver: None,
            calls_super: false,
            body: Vec::new(),
            return_type: TypeId::UNKNOWN,
            span,
        });
        id
    }

    // ------------------------------------------------------------------
    // Enum, class, interface, function, and global collection
    // ------------------------------------------------------------------

    pub(crate) fn collect_enums(&mut self) {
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
                    self.collect_enum_statement(module.id, statement);
                }
            }
        }
        self.register_iterator_result_enum();
        self.register_json_value_enum();
        self.register_ordering_enum();
        self.register_month_enum();
        self.register_weekday_enum();
        self.register_base64_alphabet_enum();
        self.register_text_encoding_enum();
        self.register_promise_settled_result_enum();
        self.register_settle_mode_enum();
        // Enum-member symbols are indexed after enum ids exist.
        self.index_enum_variants();
    }

    /// Registers the stdlib declaration-file `IteratorResult` enum under its
    /// synthetic handle, since declaration modules emit no Core enums.
    pub(crate) fn register_iterator_result_enum(&mut self) {
        self.register_stdlib_enum("IteratorResult", crate::ir::ITERATOR_RESULT_ENUM);
    }

    /// Registers the stdlib declaration-file `JsonValue` enum under its
    /// synthetic handle, since declaration modules emit no Core enums.
    pub(crate) fn register_json_value_enum(&mut self) {
        self.register_stdlib_enum("JsonValue", crate::ir::JSON_VALUE_ENUM);
    }

    /// Registers the stdlib declaration-file `Ordering` constant enum.
    pub(crate) fn register_ordering_enum(&mut self) {
        self.register_stdlib_enum("Ordering", crate::ir::ORDERING_ENUM);
    }

    /// Registers the stdlib declaration-file `Month` constant enum.
    pub(crate) fn register_month_enum(&mut self) {
        self.register_stdlib_enum("Month", crate::ir::MONTH_ENUM);
    }

    /// Registers the stdlib declaration-file `Weekday` constant enum.
    pub(crate) fn register_weekday_enum(&mut self) {
        self.register_stdlib_enum("Weekday", crate::ir::WEEKDAY_ENUM);
    }

    /// Registers `Base64.Alphabet` from `std/encoding`.
    pub(crate) fn register_base64_alphabet_enum(&mut self) {
        self.register_stdlib_enum("Alphabet", crate::ir::BASE64_ALPHABET_ENUM);
    }

    /// Registers `TextEncoding` from `std/encoding`.
    pub(crate) fn register_text_encoding_enum(&mut self) {
        self.register_stdlib_enum("TextEncoding", crate::ir::TEXT_ENCODING_ENUM);
    }

    pub(crate) fn register_promise_settled_result_enum(&mut self) {
        self.register_stdlib_enum("SettledResult", crate::ir::PROMISE_SETTLED_RESULT_ENUM);
    }

    pub(crate) fn register_settle_mode_enum(&mut self) {
        self.register_stdlib_enum("SettleMode", crate::ir::SETTLE_MODE_ENUM);
    }

    /// Maps every stdlib enum declaration named `name` to the synthetic
    /// `enum_id` handle reserved for it.
    fn register_stdlib_enum(&mut self, name: &str, enum_id: EnumId) {
        let symbols: Vec<SymbolId> = self
            .model
            .symbols()
            .iter_symbols()
            .filter(|symbol| {
                symbol.kind == SymbolKind::Enum
                    && symbol.name == name
                    && self.model.modules().module(symbol.module).is_stdlib
            })
            .map(|symbol| symbol.id)
            .collect();
        for symbol in symbols {
            self.enum_ids.insert(symbol, enum_id);
        }
    }

    pub(crate) fn collect_enum_statement(&mut self, module: ModuleId, statement: &Statement) {
        if let StmtKind::Decl(declaration) = &statement.kind {
            if let AstDeclaration::Enum(enumeration) = declaration.as_ref() {
                self.collect_enum(module, enumeration);
            }
            if let AstDeclaration::Namespace(namespace) = declaration.as_ref() {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(inner) = item {
                        self.collect_enum_statement(module, inner);
                    }
                }
            }
        }
    }

    pub(crate) fn collect_enum(&mut self, module: ModuleId, enumeration: &EnumDeclaration) {
        let Some(symbol) = self.symbol_at_span(module, enumeration.name.span) else {
            return;
        };
        let id = EnumId(self.next_enum);
        self.next_enum += 1;
        self.enum_ids.insert(symbol, id);
        let is_tagged = matches!(enumeration.body, EnumBody::Tagged(_));
        let mut variants = Vec::new();
        let mut next_const: Option<i64> = Some(0);
        match &enumeration.body {
            EnumBody::Constant(members) => {
                for member in members {
                    let value = match &member.value {
                        Some(EnumConstantValue::Int { negative, raw }) => {
                            let value = match parse_signed_int_literal(raw, *negative) {
                                Some(parsed) => parsed,
                                None => {
                                    self.invalid_numeric_literal(raw, "integer", member.span);
                                    0
                                }
                            };
                            next_const = Some(value.saturating_add(1));
                            Some(CoreConst::Int(value))
                        }
                        Some(EnumConstantValue::String(raw)) => {
                            next_const = None;
                            Some(CoreConst::String(decode_string_literal(raw)))
                        }
                        None => {
                            let value = next_const.map(CoreConst::Int);
                            if let Some(CoreConst::Int(value)) = &value {
                                next_const = Some(value.saturating_add(1));
                            }
                            value
                        }
                    };
                    variants.push(CoreEnumVariant {
                        name: member.name.name.clone(),
                        const_value: value,
                        payload_len: 0,
                    });
                }
            }
            EnumBody::Tagged(members) => {
                for member in members {
                    variants.push(CoreEnumVariant {
                        name: member.name.name.clone(),
                        const_value: None,
                        payload_len: member.params.len(),
                    });
                }
            }
        }
        self.program.enums.push(CoreEnum {
            id,
            symbol,
            name: enumeration.name.name.clone(),
            is_tagged,
            variants,
        });
        if let Some(index) = self.module_index(module) {
            self.program.modules[index].enums.push(id);
        }
    }

    pub(crate) fn index_enum_variants(&mut self) {
        let updates: Vec<(SymbolId, (EnumId, usize))> = {
            let symbols = self.model.symbols();
            symbols
                .iter_symbols()
                .filter(|symbol| symbol.kind == SymbolKind::EnumMember)
                .filter_map(|symbol| {
                    let enum_symbol = self.implementation_symbol(self.enum_parent_of(symbol.id)?);
                    let enum_id = *self.enum_ids.get(&enum_symbol)?;
                    let index = self.enum_variant_index(enum_symbol, &symbol.name)?;
                    Some((symbol.id, (enum_id, index)))
                })
                .collect()
        };
        for (symbol, entry) in updates {
            self.enum_variant_ids.insert(symbol, entry);
        }
    }
}

/// Maps every enum member symbol to its declaring enum symbol in one pass.
fn build_enum_parents(symbols: &tsp_sema::SymbolTable) -> HashMap<SymbolId, SymbolId> {
    let mut parents = HashMap::new();
    for symbol in symbols.iter_symbols() {
        if symbol.kind != SymbolKind::Enum {
            continue;
        }
        let Some(scope) = symbol.namespace_scope else {
            continue;
        };
        for &member in symbols.scope(scope).value_bindings.values() {
            parents.entry(member).or_insert(symbol.id);
        }
    }
    parents
}
