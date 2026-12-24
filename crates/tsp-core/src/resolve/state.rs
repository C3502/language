//! Resolver support: Resolver 状态：作用域、上下文、解析器实例和 flow 状态。

use super::*;

pub(super) type NullishRefinements = HashMap<(usize, String), usize>;

pub(super) struct Scope {
    pub(super) receiver: Option<usize>,
    pub(super) id: usize,
    pub(super) is_function_boundary: bool,
    pub(super) parent_refinements: NullishRefinements,
    pub(super) values: HashMap<String, Binding>,
    pub(super) types: HashMap<String, TypeBinding>,
    pub(super) namespace_roots: HashMap<String, String>,
    pub(super) namespace_block: Option<NamespaceBlock>,
    pub(super) type_only_imports: HashSet<String>,
    pub(super) unresolved_value_types: HashMap<String, UnresolvedTypeReference>,
    pub(super) type_aliases: HashMap<String, TypeAliasDeclaration>,
    pub(super) generic_type_parameters: HashMap<String, Vec<TypeParameter>>,
    pub(super) type_parameters: HashSet<String>,
    pub(super) runtime_type_parameters: HashMap<String, usize>,
    pub(super) function_overloads: HashMap<String, Vec<FunctionSignature>>,
    pub(super) function_contracts: HashMap<String, Vec<CallableContract>>,
}

pub(super) struct QuoteLookup {
    pub(super) spelling: String,
    pub(super) module: QuoteModule,
    pub(super) span: Span,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum GeneratorYield {
    Annotated(Option<usize>),
    Inferred,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Context {
    pub(super) returns_allowed: bool,
    pub(super) return_value_required: bool,
    pub(super) return_type: Option<usize>,
    pub(super) return_promise_type: Option<usize>,
    pub(super) generator_yield: Option<GeneratorYield>,
    pub(super) await_allowed: bool,
    pub(super) this_allowed: bool,
    pub(super) super_allowed: bool,
    pub(super) break_allowed: bool,
    pub(super) continue_allowed: bool,
    pub(super) catch_depth: usize,
}

#[derive(Debug, Clone)]
pub(super) struct PromiseEffectFrame {
    pub(super) span: Span,
    pub(super) declared_error: Option<usize>,
    pub(super) inferred_errors: Vec<usize>,
    pub(super) pending_release_errors: Vec<usize>,
    pub(super) unknown_awaited_error: bool,
}

#[derive(Debug, Clone)]
pub(super) struct CatchHandler {
    pub(super) catch_all: bool,
    pub(super) types: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct CatchScope {
    pub(super) handlers: Vec<CatchHandler>,
    pub(super) seen_errors: Vec<usize>,
    pub(super) unknown_errors: bool,
}

pub(super) type LocalAliasScope = HashMap<String, Rc<LocalAlias>>;

pub(super) struct LocalAlias {
    pub(super) declaration: TypeAliasDeclaration,
    pub(super) substitutions: HashMap<String, usize>,
    pub(super) scopes: Vec<LocalAliasScope>,
}

#[derive(Clone)]
pub(super) struct TypeComputationProofContext {
    pub(super) bounds: HashMap<String, usize>,
    pub(super) expanding: HashSet<String>,
}

pub(super) struct Resolver {
    pub(super) editor_types: Option<HashMap<EditorTypeSite, usize>>,
    pub(super) module_strings: Option<ModuleExpressionStrings>,
    pub(super) nullish_refinements: NullishRefinements,
    pub(super) immediate_closure_writes: Vec<(usize, HashSet<(usize, String)>)>,
    pub(super) loop_exit_refinements: Vec<Option<NullishRefinements>>,
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) scopes: Vec<Scope>,
    pub(super) quote_lookups: HashMap<String, QuoteLookup>,
    pub(super) registered_quote_modules: HashSet<PathBuf>,
    pub(super) import_type_query_names: HashMap<String, String>,
    pub(super) module_namespace_types: HashMap<usize, Rc<LinkedModule>>,
    pub(super) module_namespace_type_ids: HashMap<PathBuf, usize>,
    pub(super) module_initialization_error_type_ids: HashMap<PathBuf, usize>,
    pub(super) contexts: Vec<Context>,
    pub(super) in_macro_declaration: bool,
    pub(super) inferred_generator_yields: Vec<Vec<Option<usize>>>,
    pub(super) class_contexts: Vec<ClassContext>,
    pub(super) classes: HashMap<String, ClassInfo>,
    pub(super) class_definitions: HashSet<String>,
    pub(super) enums: HashMap<String, EnumInfo>,
    pub(super) interfaces: HashMap<String, InterfaceContract>,
    pub(super) registered_interface_declarations: HashSet<(String, Span)>,
    pub(super) heritage_instances: Option<Vec<usize>>,
    pub(super) annotation_semantics: AnnotationSemantics,
    pub(super) qualified_types: HashMap<String, TypeBinding>,
    pub(super) qualified_type_aliases: HashMap<String, TypeAliasDeclaration>,
    pub(super) namespace_declarations: HashMap<Span, NamespaceDeclarationBinding>,
    pub(super) namespace_type_alias_blocks: HashMap<String, NamespaceBlock>,
    pub(super) namespace_private_paths: HashMap<String, Vec<String>>,
    pub(super) namespace_members: HashMap<String, HashMap<String, QualifiedValue>>,
    pub(super) std_namespaces: HashMap<String, StdNamespaceImport>,
    pub(super) linked_imports: Option<LinkedImportEnvironment>,
    pub(super) global_extensions: Vec<GlobalInterfaceExtension>,
    pub(super) current_module: Option<PathBuf>,
    pub(super) injected_global_interface_spans: HashSet<Span>,
    pub(super) registered_linked_modules: HashSet<PathBuf>,
    pub(super) standard_type_identities: HashSet<String>,
    pub(super) standard_collection_types_installed: bool,
    pub(super) type_only_import_names: HashSet<String>,
    pub(super) type_only_namespaces: HashSet<String>,
    pub(super) readonly_namespace_roots: HashSet<String>,
    pub(super) types: Vec<StaticType>,
    pub(super) type_ids_by_key: HashMap<String, usize>,
    pub(super) object_types: Vec<StaticObjectType>,
    pub(super) next_type_parameter_id: usize,
    pub(super) type_parameter_constraints: HashMap<usize, usize>,
    pub(super) runtime_type_parameters: HashMap<usize, DescriptorParameter>,
    pub(super) runtime_type_imports: HashMap<String, bool>,
    pub(super) runtime_descriptors: DescriptorAnalysis,
    pub(super) expression_static_types: HashMap<(usize, usize), usize>,
    // Scoped memo for `static_type_during_chain`. Chain resolution re-enters
    // the same subexpressions many times within a single outer evaluation,
    // which is exponential without memoization. The cache is cleared once the
    // outermost evaluation finishes so flow-sensitive refinements stay valid.
    pub(super) chain_static_types: HashMap<(usize, usize), Option<usize>>,
    pub(super) chain_static_types_in_progress: HashSet<(usize, usize)>,
    pub(super) chain_static_type_depth: usize,
    // Flow analysis revisits the same AST nodes after their lexical scope has closed.
    // Independently expanded functions can contain expressions with identical source spans.
    pub(super) flow_expression_types: HashMap<*const Expression, usize>,
    pub(super) flow_rejections: HashMap<RejectionSite, usize>,
    pub(super) flow_catch_handlers: HashMap<*const CatchClause, CatchHandler>,
    pub(super) expression_expected_types: HashMap<(usize, usize), usize>,
    pub(super) inferred_types: Vec<HashSet<String>>,
    pub(super) local_type_aliases: Vec<LocalAliasScope>,
    pub(super) type_computation_cache: HashMap<String, Option<usize>>,
    pub(super) type_computation_depth: usize,
    pub(super) reported_match_value_errors: HashSet<(usize, usize)>,
    pub(super) reported_match_result_errors: HashSet<(usize, usize)>,
    pub(super) reported_operator_errors: HashSet<(usize, usize)>,
    pub(super) reported_indexed_access_errors: HashSet<(usize, usize, &'static str)>,
    pub(super) reported_expression_errors: HashSet<(usize, usize, &'static str)>,
    pub(super) reported_call_errors: HashSet<(usize, usize, &'static str)>,
    pub(super) reported_type_query_member_errors: HashSet<(usize, usize)>,
    pub(super) reported_type_match_instances: HashSet<(usize, usize, usize)>,
    pub(super) enum_constructor_callees: HashSet<Span>,
    pub(super) match_value_cache: HashMap<(usize, usize), MatchValueInfo>,
    pub(super) arrow_return_overrides: HashMap<(usize, usize), usize>,
    pub(super) promise_effects: Vec<PromiseEffectFrame>,
    pub(super) module_initialization_error: Option<usize>,
    pub(super) catch_scopes: Vec<CatchScope>,
    pub(super) next_scope_id: usize,
    pub(super) unavailable_functions: HashSet<String>,
    pub(super) target: CompilationTarget,
    pub(super) ambient_spans: HashSet<(usize, usize)>,
    pub(super) declaration_file: bool,
    pub(super) standard_library: bool,
}
