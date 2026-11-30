use crate::{Diagnostic, Span};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RuntimeDescriptorKind {
    TypeIdentity,
    RuntimeCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDescriptorRequirement {
    pub origin: String,
    pub declaration: Span,
    pub parameter_index: usize,
    pub kind: RuntimeDescriptorKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct DescriptorCallable {
    pub origin: String,
    pub span: Span,
}

impl DescriptorCallable {
    pub(super) fn member(&self, name: &str, span: Span) -> Self {
        Self {
            origin: format!("{}.{name}", self.origin),
            span,
        }
    }

    pub(super) fn parameter(&self, index: usize) -> DescriptorParameter {
        DescriptorParameter {
            callable: self.clone(),
            index,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct DescriptorParameter {
    callable: DescriptorCallable,
    index: usize,
}

#[derive(Clone)]
pub(super) struct DescriptorArgument {
    pub availability: Option<RuntimeDescriptorKind>,
    pub parameters: Vec<DescriptorParameter>,
}

impl DescriptorArgument {
    pub(super) fn new(availability: Option<RuntimeDescriptorKind>) -> Self {
        Self {
            availability,
            parameters: Vec::new(),
        }
    }

    pub(super) fn combine(&mut self, other: Self) {
        self.availability = self.availability.min(other.availability);
        self.parameters.extend(other.parameters);
    }

    pub(super) fn supports(&self, kind: RuntimeDescriptorKind) -> bool {
        self.availability >= Some(kind)
    }
}

pub(super) struct DescriptorUse {
    pub module: Option<PathBuf>,
    pub span: Span,
    pub formal: String,
    pub argument: DescriptorArgument,
}

impl DescriptorUse {
    pub(super) fn diagnostic(&self, kind: RuntimeDescriptorKind) -> Diagnostic {
        let descriptor = match kind {
            RuntimeDescriptorKind::TypeIdentity => "runtime type descriptor",
            RuntimeDescriptorKind::RuntimeCheck => "runtime-checkable type descriptor",
        };
        Diagnostic::error_with_code(
            self.span,
            "runtime-descriptor-unavailable",
            format!(
                "type argument for `{}` requires a {descriptor} available through a runtime binding",
                self.formal
            ),
        )
    }
}

#[derive(Default)]
pub(crate) struct DescriptorAnalysis {
    required: HashMap<DescriptorParameter, RuntimeDescriptorKind>,
    calls: Vec<(DescriptorParameter, DescriptorUse)>,
}

impl DescriptorAnalysis {
    pub(super) fn require(&mut self, parameter: DescriptorParameter, kind: RuntimeDescriptorKind) {
        self.required
            .entry(parameter)
            .and_modify(|previous| *previous = (*previous).max(kind))
            .or_insert(kind);
    }

    pub(super) fn call(&mut self, parameter: DescriptorParameter, site: DescriptorUse) {
        self.calls.push((parameter, site));
    }

    pub(crate) fn extend(&mut self, other: Self) {
        for (parameter, kind) in other.required {
            self.require(parameter, kind);
        }
        self.calls.extend(other.calls);
    }

    pub(crate) fn finish(
        mut self,
    ) -> (
        Vec<RuntimeDescriptorRequirement>,
        Vec<(Option<PathBuf>, Diagnostic)>,
    ) {
        let mut dependents: HashMap<_, Vec<_>> = HashMap::new();
        for (parameter, site) in &self.calls {
            dependents.entry(parameter.clone()).or_default().push(site);
        }
        let mut pending: VecDeque<_> = self.required.keys().cloned().collect();
        while let Some(parameter) = pending.pop_front() {
            let kind = self.required[&parameter];
            for site in dependents.get(&parameter).into_iter().flatten() {
                if !site.argument.supports(kind) {
                    continue;
                }
                for forwarded in &site.argument.parameters {
                    if self.required.get(forwarded).is_none_or(|old| *old < kind) {
                        self.required.insert(forwarded.clone(), kind);
                        pending.push_back(forwarded.clone());
                    }
                }
            }
        }
        let mut reported = HashSet::new();
        let diagnostics = self
            .calls
            .into_iter()
            .filter_map(|(parameter, site)| {
                let kind = self.required.get(&parameter).copied()?;
                (!site.argument.supports(kind)
                    && reported.insert((site.module.clone(), site.span, parameter)))
                .then(|| (site.module.clone(), site.diagnostic(kind)))
            })
            .collect();
        let mut requirements = self
            .required
            .into_iter()
            .map(|(parameter, kind)| RuntimeDescriptorRequirement {
                origin: parameter.callable.origin,
                declaration: parameter.callable.span,
                parameter_index: parameter.index,
                kind,
            })
            .collect::<Vec<_>>();
        requirements.sort_by(|left, right| {
            (
                &left.origin,
                left.declaration.start,
                left.declaration.end,
                left.parameter_index,
            )
                .cmp(&(
                    &right.origin,
                    right.declaration.start,
                    right.declaration.end,
                    right.parameter_index,
                ))
        });
        (requirements, diagnostics)
    }
}
