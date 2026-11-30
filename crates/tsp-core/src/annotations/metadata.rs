use super::{AnnotationRetention, AnnotationTarget};
use crate::span::Span;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnnotationSite {
    pub path: PathBuf,
    pub span: Span,
}

/// A validated source application and the declaration on which it is effective.
/// The application span belongs to the file containing `declared_on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveAnnotation {
    pub identity: String,
    pub retention: AnnotationRetention,
    pub target: AnnotationTarget,
    pub declared_on: AnnotationSite,
    pub effective_on: AnnotationSite,
    pub application_span: Span,
}

#[derive(Default)]
pub(crate) struct ModuleAnnotations {
    pub declarations: Vec<(EffectiveAnnotation, bool, bool)>,
    pub parents: Vec<(AnnotationSite, AnnotationSite)>,
}

impl ModuleAnnotations {
    pub fn extend(&mut self, module: Self) {
        self.declarations.extend(module.declarations);
        self.parents.extend(module.parents);
    }

    pub fn effective(self) -> Vec<EffectiveAnnotation> {
        let parents: HashMap<_, _> = self.parents.into_iter().collect();
        let mut classes = HashMap::<_, Vec<_>>::new();
        let mut result = Vec::new();
        for (application, inherited, repeatable) in self.declarations {
            if application.target == AnnotationTarget::ClassDeclaration && inherited {
                classes
                    .entry(application.declared_on.clone())
                    .or_default()
                    .push((application.clone(), repeatable));
            }
            result.push(application);
        }
        for subject in parents.keys() {
            let mut seen = HashSet::from([subject]);
            let mut present: HashSet<&str> = classes
                .get(subject)
                .into_iter()
                .flatten()
                .map(|(application, _)| application.identity.as_str())
                .collect();
            let mut current = subject;
            while let Some(base) = parents.get(current) {
                if !seen.insert(base) {
                    break;
                }
                for (application, repeatable) in classes.get(base).into_iter().flatten() {
                    if *repeatable || present.insert(&application.identity) {
                        result.push(EffectiveAnnotation {
                            effective_on: subject.clone(),
                            ..application.clone()
                        });
                    }
                }
                current = base;
            }
        }
        // Stable sort preserves source order within a target, including repeatable applications.
        result.sort_by(|a, b| {
            (&a.effective_on.path, a.effective_on.span.start)
                .cmp(&(&b.effective_on.path, b.effective_on.span.start))
        });
        result
    }
}
