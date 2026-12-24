//! JavaScript emitter: overload registration and wrapper emission.

use super::*;

impl Emitter {
    pub(crate) fn register_overloads(&mut self, source_file: &SourceFile) {
        let mut spans = HashMap::<String, Vec<Span>>::new();
        let mut declarations = HashMap::new();
        let mut exported_names = BTreeSet::new();
        for statement in &source_file.statements {
            let (declaration, exported) = match &statement.kind {
                StatementKind::Function(function) => (Some(function), false),
                StatementKind::Export(export) => {
                    let declaration = match &export.kind {
                        ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                            match &inner.kind {
                                StatementKind::Function(function) => Some(function),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    (declaration, true)
                }
                _ => (None, false),
            };
            if let Some(function) = declaration {
                spans
                    .entry(function.name.name.clone())
                    .or_default()
                    .push(function.span);
                declarations.insert(
                    (function.name.name.clone(), function.span),
                    function.clone(),
                );
                if exported {
                    exported_names.insert(function.name.name.clone());
                }
            }
        }
        self.overload_spans = spans
            .into_iter()
            .filter(|(_, declarations)| declarations.len() > 1)
            .collect();
        self.overload_declarations = declarations;
        self.exported_overload_names = exported_names;
    }

    pub(super) fn overload_slot(&self, declaration: &FunctionDeclaration) -> Option<usize> {
        self.overload_spans
            .get(&declaration.name.name)
            .and_then(|spans| spans.iter().position(|span| *span == declaration.span))
    }

    pub(super) fn overload_implementation_name(&self, declaration: &FunctionDeclaration) -> String {
        match self.overload_slot(declaration) {
            Some(slot) => format!("{}__tsp_overload_{slot}", declaration.name.name),
            None => declaration.name.name.clone(),
        }
    }

    pub(super) fn overload_type_condition(
        &self,
        type_node: &TypeNode,
        value: &str,
    ) -> Option<String> {
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => match name.name.as_str() {
                "Int" | "BigInt" => Some(format!("typeof {value} === \"bigint\"")),
                "Float" | "Number" => Some(format!("typeof {value} === \"number\"")),
                "String" => Some(format!("typeof {value} === \"string\"")),
                "Boolean" => Some(format!("typeof {value} === \"boolean\"")),
                "Array" | "ReadonlyArray" => Some(format!("Array.isArray({value})")),
                "Object" => Some(format!("{value} !== null && typeof {value} === \"object\"")),
                "unknown" | "any" => None,
                name if self.class_names.contains(name) => {
                    Some(format!("{value} instanceof {name}"))
                }
                _ => None,
            },
            TypeNodeKind::Qualified { name, .. } => {
                let name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if self.class_names.contains(&name) {
                    Some(format!("{value} instanceof {name}"))
                } else {
                    None
                }
            }
            TypeNodeKind::Union(types) => {
                let conditions = types
                    .iter()
                    .filter_map(|ty| self.overload_type_condition(ty, value))
                    .collect::<Vec<_>>();
                (!conditions.is_empty()).then(|| conditions.join(" || "))
            }
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Rest(inner) => self.overload_type_condition(inner, value),
            _ => None,
        }
    }

    pub(super) fn emit_overload_wrapper(
        &mut self,
        declaration: &FunctionDeclaration,
        exported: bool,
    ) {
        let name = declaration.name.name.clone();
        if !self.emitted_overload_wrappers.insert(name.clone()) {
            return;
        }
        let Some(spans) = self.overload_spans.get(&name).cloned() else {
            return;
        };
        let prefix = if exported || self.exported_overload_names.contains(&name) {
            "export "
        } else {
            ""
        };
        self.line(&format!("{prefix}function {name}(...args) {{"));
        self.indent += 1;
        for (slot, span) in spans.iter().enumerate() {
            let Some(function) = self
                .overload_declarations
                .get(&(name.clone(), *span))
                .cloned()
            else {
                continue;
            };
            let required = function
                .parameters
                .iter()
                .filter(|parameter| {
                    !parameter.optional && !parameter.is_rest && parameter.default_value.is_none()
                })
                .count();
            let fixed = function
                .parameters
                .iter()
                .filter(|parameter| !parameter.is_rest)
                .count();
            let mut conditions = vec![format!("args.length >= {required}")];
            if !function
                .parameters
                .iter()
                .any(|parameter| parameter.is_rest)
            {
                conditions.push(format!("args.length <= {fixed}"));
            }
            for (index, parameter) in function.parameters.iter().enumerate() {
                if parameter.is_rest {
                    break;
                }
                if let Some(type_node) = &parameter.type_node {
                    if let Some(condition) =
                        self.overload_type_condition(type_node, &format!("args[{index}]"))
                    {
                        conditions.push(format!("(args.length <= {index} || {condition})"));
                    }
                }
            }
            let condition = conditions.join(" && ");
            let implementation = format!("{name}__tsp_overload_{slot}");
            self.line(&format!(
                "if ({condition}) return {implementation}(...args);"
            ));
        }
        self.line(&format!(
            "throw new TypeError(\"no matching overload for {name}\");"
        ));
        self.indent -= 1;
        self.line("}");
    }
}
