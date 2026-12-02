use super::*;
use crate::project::{standard_declaration_module, type_definition_module, LinkedModule};

#[derive(PartialEq, Eq)]
enum Constraint {
    Primitive(String),
    Literal(TypeLiteral),
    ConstantEnum(String),
    Annotation(String),
    Array(usize),
    Tuple(Vec<usize>),
    Union(Vec<usize>),
    Intersection(Vec<usize>),
}

#[derive(Default)]
struct Constraints {
    nodes: Vec<Constraint>,
    instances: HashMap<(String, Vec<usize>), usize>,
}

impl Constraints {
    fn intern(&mut self, node: Constraint) -> usize {
        if let Some(index) = self.nodes.iter().position(|existing| *existing == node) {
            return index;
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn accepts(
        &self,
        index: usize,
        value: &ConstantValue,
        active: &mut HashSet<(usize, *const ConstantValue)>,
    ) -> bool {
        let key = (index, std::ptr::from_ref(value));
        if !active.insert(key) {
            return false;
        }
        let accepts = match &self.nodes[index] {
            Constraint::Primitive(name) => value.category() == name,
            Constraint::Literal(literal) => constant_matches_literal(value, literal),
            Constraint::ConstantEnum(owner) => {
                matches!(value, ConstantValue::Enum { name, .. } if name == owner)
            }
            Constraint::Annotation(owner) => {
                matches!(value, ConstantValue::Annotation { name, .. } if name == owner)
            }
            Constraint::Array(element) => value.as_array().is_some_and(|array| {
                array
                    .snapshot()
                    .iter()
                    .all(|item| self.accepts(*element, item, active))
            }),
            Constraint::Tuple(elements) => value.as_array().is_some_and(|array| {
                array.len() == elements.len()
                    && array
                        .snapshot()
                        .iter()
                        .zip(elements)
                        .all(|(item, element)| self.accepts(*element, item, active))
            }),
            Constraint::Union(members) => members
                .iter()
                .any(|member| self.accepts(*member, value, active)),
            Constraint::Intersection(bases) => {
                bases.iter().all(|base| self.accepts(*base, value, active))
            }
        };
        active.remove(&key);
        accepts
    }
}

struct ConstraintBuilder<'a> {
    environment: &'a TypeEnvironment,
    semantics: &'a AnnotationSemantics,
    source: Option<DeclarationScope<'a>>,
    constraints: Constraints,
}

impl AnnotationValidator<'_> {
    pub(super) fn annotation_type_accepts(
        &self,
        ty: &TypeNode,
        value: Option<&ConstantValue>,
        scope: Option<DeclarationScope<'_>>,
    ) -> bool {
        let module = scope.and_then(|scope| scope.project.quote_module(scope.path));
        let mut builder = ConstraintBuilder {
            environment: self.environment,
            semantics: self.semantics,
            source: self.declaration_scope(),
            constraints: Constraints::default(),
        };
        builder
            .build(ty, module.as_deref(), &HashMap::new(), 0)
            .is_some_and(|index| {
                value.is_none_or(|value| {
                    builder
                        .constraints
                        .accepts(index, value, &mut HashSet::new())
                })
            })
    }
}

type Parameters = HashMap<String, usize>;

impl ConstraintBuilder<'_> {
    fn build(
        &mut self,
        ty: &TypeNode,
        module: Option<&LinkedModule>,
        parameters: &Parameters,
        depth: usize,
    ) -> Option<usize> {
        if depth >= 64 {
            return None;
        }
        let (path, arguments) = match &ty.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(bound) = parameters.get(&name.name) {
                    return arguments.is_empty().then_some(*bound);
                }
                (std::slice::from_ref(name), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => (name.segments.as_slice(), arguments),
            TypeNodeKind::Array(element) => {
                let element = self.build(element, module, parameters, depth + 1)?;
                return Some(self.constraints.intern(Constraint::Array(element)));
            }
            TypeNodeKind::Tuple(elements) => {
                let elements = self.build_list(elements, module, parameters, depth + 1)?;
                return Some(self.constraints.intern(Constraint::Tuple(elements)));
            }
            TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => {
                return self.build(inner, module, parameters, depth + 1);
            }
            TypeNodeKind::Literal(literal) => {
                return Some(
                    self.constraints
                        .intern(Constraint::Literal(literal.clone())),
                )
            }
            _ => return None,
        };
        let actuals = self.build_list(arguments, module, parameters, depth + 1)?;
        let first = path.first()?;
        let project = self.source.map(|scope| scope.project);
        let quoted;
        let module = match first.quote_origin.as_deref().map(|origin| &origin.module) {
            Some(QuoteModule::Linked(path)) => {
                quoted = project?.quote_module(path)?;
                Some(quoted.as_ref())
            }
            None | Some(QuoteModule::Local) => module,
            Some(QuoteModule::Prelude) if path.len() == 1 => {
                return self.builtin(&first.name, &actuals)
            }
            _ => return None,
        };
        let segments = path.iter().map(|id| id.name.clone()).collect::<Vec<_>>();
        if let Some(module) = module {
            let linked = module
                .namespace_type_reference(ty.span, &segments)
                .cloned()
                .or_else(|| module.local_type_reference(&segments))
                .or_else(|| module.imported_type_reference(&segments, project))
                .or_else(|| {
                    module
                        .type_reference(&segments)
                        .filter(|_| module.path.to_string_lossy().starts_with("<std:"))
                });
            if let Some(linked) = linked {
                let owner = type_definition_module(linked.canonical()?, project);
                return self.linked(&linked, owner.as_deref().unwrap_or(module), &actuals, depth);
            }
        }
        let local =
            module.is_none_or(|module| self.source.is_some_and(|scope| module.path == scope.path));
        if local {
            let environment = self.environment;
            if let [name] = path {
                if let Some(declaration) = environment.enums.get(&name.name) {
                    return self.enumeration(declaration, &name.name, module, &actuals, depth);
                }
                if let Some(declaration) = environment.interfaces.get(&name.name) {
                    return self.interface(declaration, &name.name, module, &actuals, depth);
                }
                if let Some(alias) = environment.aliases.get(&name.name) {
                    return self.instantiate(
                        &name.name,
                        &alias.type_parameters,
                        &actuals,
                        std::slice::from_ref(&alias.target),
                        Constraint::Intersection,
                        module,
                        depth,
                    );
                }
                if let Some(annotation) = self.semantics.rules.get(&name.name) {
                    return actuals.is_empty().then(|| {
                        self.constraints
                            .intern(Constraint::Annotation(annotation.identity.clone()))
                    });
                }
                if environment.classes.contains(&name.name) {
                    return None;
                }
            }
            if let Some(import) = environment.imports.get(&first.name) {
                let name = match (import.canonical.as_str(), &path[1..]) {
                    ("*", [member]) => &member.name,
                    (name, []) => name,
                    _ => return None,
                };
                let module = standard_declaration_module(&import.module)?;
                let ty = module.exports.get(name)?.ty.as_ref()?;
                return self.linked(ty, &module, &actuals, depth);
            }
        }
        if path.len() == 1 {
            self.builtin(&first.name, &actuals)
        } else {
            None
        }
    }

    fn builtin(&mut self, name: &str, arguments: &[usize]) -> Option<usize> {
        let constraint = match arguments {
            [] if is_allowed_annotation_primitive(name) => Constraint::Primitive(name.to_owned()),
            [element] if is_array_type_name(name) => Constraint::Array(*element),
            _ => return None,
        };
        Some(self.constraints.intern(constraint))
    }

    fn linked(
        &mut self,
        ty: &LinkedType,
        module: &LinkedModule,
        actuals: &[usize],
        depth: usize,
    ) -> Option<usize> {
        let canonical = ty.canonical()?;
        match ty {
            LinkedType::Enum { declaration, .. } => {
                self.enumeration(declaration, canonical, Some(module), actuals, depth)
            }
            LinkedType::Interface { declaration, .. }
                if module.path != std::path::Path::new("<std:std/collections>")
                    || !is_array_type_name(&declaration.name.name) =>
            {
                self.interface(declaration, canonical, Some(module), actuals, depth)
            }
            LinkedType::TypeAlias { declaration, .. } => self.instantiate(
                canonical,
                &declaration.type_parameters,
                actuals,
                std::slice::from_ref(&declaration.type_node),
                Constraint::Intersection,
                Some(module),
                depth,
            ),
            LinkedType::Annotation { .. } if actuals.is_empty() => Some(
                self.constraints
                    .intern(Constraint::Annotation(canonical.to_owned())),
            ),
            LinkedType::Class { .. } | LinkedType::Interface { .. } => {
                let name = crate::project::std_prelude_class_name(canonical).or_else(|| {
                    (module.path == std::path::Path::new("<std:std/collections>"))
                        .then_some(canonical)
                })?;
                self.builtin(name, actuals)
            }
            _ => None,
        }
    }

    fn transparent(&self, annotations: &[Annotation], module: Option<&LinkedModule>) -> bool {
        match module {
            Some(module) => AnnotationSemantics::linked_transparent(
                annotations,
                module,
                self.source.map(|scope| scope.project),
            ),
            None => annotations.iter().any(|annotation| {
                self.semantics
                    .is_builtin_macro_annotation(annotation, BuiltinMacro::Transparent)
            }),
        }
    }

    fn enumeration(
        &mut self,
        declaration: &EnumDeclaration,
        canonical: &str,
        module: Option<&LinkedModule>,
        actuals: &[usize],
        depth: usize,
    ) -> Option<usize> {
        match declaration.category(self.transparent(&declaration.annotations, module)) {
            EnumCategory::Constant if actuals.is_empty() => Some(self.constraints.intern(
                Constraint::ConstantEnum(nominal::enum_identity(canonical, declaration)),
            )),
            EnumCategory::Transparent => self.instantiate(
                canonical,
                &declaration.type_parameters,
                actuals,
                declaration.type_members().map(|(_, ty)| ty),
                Constraint::Union,
                module,
                depth,
            ),
            _ => None,
        }
    }

    fn interface(
        &mut self,
        declaration: &InterfaceDeclaration,
        canonical: &str,
        module: Option<&LinkedModule>,
        actuals: &[usize],
        depth: usize,
    ) -> Option<usize> {
        if !self.transparent(&declaration.annotations, module) {
            return None;
        }
        self.instantiate(
            canonical,
            &declaration.type_parameters,
            actuals,
            &declaration.extends,
            Constraint::Intersection,
            module,
            depth,
        )
    }

    fn build_list<'a>(
        &mut self,
        types: impl IntoIterator<Item = &'a TypeNode>,
        module: Option<&LinkedModule>,
        parameters: &Parameters,
        depth: usize,
    ) -> Option<Vec<usize>> {
        types
            .into_iter()
            .map(|ty| self.build(ty, module, parameters, depth))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn instantiate<'a>(
        &mut self,
        canonical: &str,
        formals: &[TypeParameter],
        actuals: &[usize],
        types: impl IntoIterator<Item = &'a TypeNode>,
        compose: fn(Vec<usize>) -> Constraint,
        module: Option<&LinkedModule>,
        depth: usize,
    ) -> Option<usize> {
        if actuals.len() > formals.len() {
            return None;
        }
        let mut parameters = Parameters::new();
        let mut arguments = actuals.to_vec();
        for (index, formal) in formals.iter().enumerate() {
            let argument = match actuals.get(index) {
                Some(argument) => *argument,
                None => {
                    let default =
                        self.build(formal.default.as_ref()?, module, &parameters, depth + 1)?;
                    arguments.push(default);
                    default
                }
            };
            parameters.insert(formal.name.name.clone(), argument);
        }
        let key = (canonical.to_owned(), arguments);
        if let Some(index) = self.constraints.instances.get(&key) {
            return Some(*index);
        }
        let index = self.constraints.nodes.len();
        self.constraints.instances.insert(key, index);
        self.constraints.nodes.push(Constraint::Union(Vec::new()));
        let members = self.build_list(types, module, &parameters, depth + 1)?;
        self.constraints.nodes[index] = compose(members);
        Some(index)
    }
}
