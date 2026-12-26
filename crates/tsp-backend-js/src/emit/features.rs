//! Finds the runtime sections referenced by a lowered program. Selection is
//! conservative across function boundaries; imports used only as types do not
//! introduce any runtime code.

use std::collections::BTreeSet;

use tsp_ir::{CoreBinaryOp, CoreExprKind, CoreProgram};

use super::walk::visit_program_exprs;
use crate::runtime::{Section, SECTIONS};

#[derive(Default)]
pub(crate) struct RuntimeFeatures(BTreeSet<Section>);

impl RuntimeFeatures {
    pub(super) fn analyze(program: &CoreProgram) -> Self {
        use Section::*;

        let mut features = Self::default();
        if !program.enums.is_empty() {
            features.require(Enums);
        }
        if !program.classes.is_empty() {
            features.require(Classes);
        }
        if program
            .functions
            .iter()
            .any(|f| f.is_generator && !f.is_macro)
        {
            features.require(Iterators);
        }
        visit_program_exprs(program, &mut |expr| {
            match &expr.kind {
                CoreExprKind::StdBuiltin { module, name } => features.builtin(module, name),
                CoreExprKind::Binary {
                    op: CoreBinaryOp::Lt | CoreBinaryOp::Le | CoreBinaryOp::Gt | CoreBinaryOp::Ge,
                    ..
                } => features.require(Ordering),
                CoreExprKind::MakeEnum { .. }
                | CoreExprKind::EnumTag(_)
                | CoreExprKind::EnumField { .. }
                | CoreExprKind::InstanceOf { .. }
                | CoreExprKind::CheckedCast { .. } => features.require(Enums),
                CoreExprKind::New { .. } | CoreExprKind::ClassRef(_) => features.require(Classes),
                CoreExprKind::Yield { delegate: true, .. } => features.require(Iterators),
                CoreExprKind::CallMethod { object, .. }
                | CoreExprKind::MemberGet { object, .. }
                    if !matches!(object.kind, CoreExprKind::StdBuiltin { .. }) =>
                {
                    // The receiver may have flowed through an alias, an
                    // interface, or an exported function called from JS.
                    features.require(PrimitiveMembers);
                    features.require(CollectionMembers);
                }
                CoreExprKind::Call { callee, .. }
                    if !matches!(
                        callee.kind,
                        CoreExprKind::StdBuiltin { .. } | CoreExprKind::FuncRef(_)
                    ) =>
                {
                    // A class can also be called through a value or parameter.
                    features.require(Classes);
                }
                _ => {}
            }
        });
        features
    }

    fn builtin(&mut self, module: &str, name: &str) {
        use Section::*;
        let section = match name.split('.').next().unwrap_or(name) {
            "Console" => Console,
            "Int" | "Float" | "String" | "Boolean" | "Object" | "Error" => Namespaces,
            "Date" | "Month" | "Weekday" => Date,
            "Json" | "JsonValue" => Json,
            "Base64" | "TextEncoding" => Encoding,
            "Math" => Math,
            "Promise" => Promise,
            "Timer" | "AbortController" | "AbortSignal" => Timers,
            "Process" => Process,
            "Array" => Arrays,
            "Map" | "Set" => Collections,
            "Iterator" => IteratorNamespace,
            "Ordering" | "SettleMode" | "IteratorResult" => Enums,
            "RegExp" => RegExp,
            _ if module == "std/math" => Math,
            _ => {
                // Unknown stdlib keys retain the complete runtime; do not
                // silently remove a dependency when the namespace evolves.
                self.0.extend(SECTIONS.iter().map(|(section, _)| *section));
                return;
            }
        };
        self.require(section);
    }

    fn require(&mut self, section: Section) {
        use Section::*;
        if !self.0.insert(section) {
            return;
        }
        let dependencies: &[Section] = match section {
            Iterators | Classes | Date | Promise => &[Enums],
            PrimitiveMembers => &[Hashing, Iterators],
            CollectionMembers => &[Iterators, Ordering],
            Collections => &[Hashing, Iterators],
            Json => &[Collections, Enums],
            Math => &[Ordering, Iterators],
            Namespaces | Arrays | Encoding | Timers | IteratorNamespace => &[Iterators],
            Console | Enums | Hashing | Ordering | Process | RegExp => &[],
        };
        for &dependency in dependencies {
            self.require(dependency);
        }
    }

    pub(crate) fn contains(&self, section: Section) -> bool {
        self.0.contains(&section)
    }
}
