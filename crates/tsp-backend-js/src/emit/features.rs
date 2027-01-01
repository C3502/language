//! Finds the runtime sections referenced by a lowered program. Selection is
//! conservative across function boundaries; imports used only as types do not
//! introduce any runtime code.

use std::collections::BTreeSet;

use tsp_ir::{visit_program_exprs, CoreBinaryOp, CoreExpr, CoreExprKind, CoreProgram};
use tsp_sema::ty::{Type, TypeId};
use tsp_sema::SemanticModel;

use crate::runtime::{Section, SECTIONS};

#[derive(Default)]
pub(crate) struct RuntimeFeatures(BTreeSet<Section>);

impl RuntimeFeatures {
    pub(super) fn analyze(program: &CoreProgram, model: Option<&SemanticModel>) -> Self {
        use Section::*;

        let mut features = Self::default();
        if !program.enums.is_empty() {
            features.require(Enums);
        }
        if !program.classes.is_empty() {
            features.require(Classes);
        }
        if program
            .classes
            .iter()
            .any(|class| class.builtin_base.is_some())
        {
            features.require(Namespaces);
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
                CoreExprKind::StdBuiltin { module, name } => {
                    features.builtin(module.as_str(), name.as_str())
                }
                CoreExprKind::Binary {
                    op: CoreBinaryOp::Lt | CoreBinaryOp::Le | CoreBinaryOp::Gt | CoreBinaryOp::Ge,
                    ..
                } => features.require(Ordering),
                CoreExprKind::MakeEnum { .. }
                | CoreExprKind::EnumTag(_)
                | CoreExprKind::EnumField { .. }
                | CoreExprKind::InstanceOf { .. }
                | CoreExprKind::CheckedCast { .. } => features.require(Enums),
                CoreExprKind::New { .. }
                | CoreExprKind::NewCap { .. }
                | CoreExprKind::NewValue { .. }
                | CoreExprKind::NewValueCap { .. }
                | CoreExprKind::ClassRef(_) => features.require(Classes),
                CoreExprKind::Yield { delegate: true, .. } => features.require(Iterators),
                CoreExprKind::CallMethod { object, .. }
                | CoreExprKind::CallMethodCap { object, .. }
                | CoreExprKind::MethodGroup { object, .. }
                | CoreExprKind::MemberGet { object, .. }
                    if !matches!(object.kind, CoreExprKind::StdBuiltin { .. }) =>
                {
                    match receiver_category(model, object.as_ref()) {
                        ReceiverKind::Class => features.require(Classes),
                        ReceiverKind::Collection => features.require(CollectionMembers),
                        ReceiverKind::Primitive => features.require(PrimitiveMembers),
                        ReceiverKind::Dynamic => {
                            // Aliases, interfaces, and exported values remain
                            // dynamic; retain the conservative fallback.
                            features.require(PrimitiveMembers);
                            features.require(CollectionMembers);
                        }
                    }
                }
                CoreExprKind::Call { callee, .. } | CoreExprKind::CallCap { callee, .. }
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
            Classes | Date | Iterators => &[Enums],
            Promise => &[Enums, Iterators],
            PrimitiveMembers => &[Hashing, Iterators],
            CollectionMembers => &[Iterators, Ordering],
            Collections => &[Hashing, Iterators],
            Json => &[Collections, Enums],
            Math => &[Ordering, Iterators],
            Namespaces | Arrays | Encoding | Timers | IteratorNamespace => &[Iterators],
            Console | Enums | Hashing | Ordering | Process => &[],
            RegExp => &[CollectionMembers],
        };
        for &dependency in dependencies {
            self.require(dependency);
        }
    }

    pub(crate) fn contains(&self, section: Section) -> bool {
        self.0.contains(&section)
    }
}

enum ReceiverKind {
    Class,
    Collection,
    Primitive,
    Dynamic,
}

fn receiver_category(model: Option<&SemanticModel>, expr: &CoreExpr) -> ReceiverKind {
    match &expr.kind {
        CoreExprKind::ClassRef(_)
        | CoreExprKind::New { .. }
        | CoreExprKind::This
        | CoreExprKind::Super => ReceiverKind::Class,
        CoreExprKind::MakeArray(_) | CoreExprKind::MakeTuple { .. } => ReceiverKind::Collection,
        CoreExprKind::Const(_) => ReceiverKind::Primitive,
        _ => model.map_or(ReceiverKind::Dynamic, |model| classify_type(model, expr.ty)),
    }
}

fn classify_type(model: &SemanticModel, ty: TypeId) -> ReceiverKind {
    match model.types().get(ty) {
        Type::Literal(_) => ReceiverKind::Primitive,
        Type::Tuple { .. } => ReceiverKind::Collection,
        Type::Nominal { symbol, .. } => {
            let well_known = model.types().well_known();
            let regexp_match = well_known
                .regexp
                .and_then(|regexp| model.symbols().lookup_member_in_namespace(regexp, "Match"));
            let regexp_indices = well_known.regexp.and_then(|regexp| {
                model
                    .symbols()
                    .lookup_member_in_namespace(regexp, "MatchIndices")
            });
            let regexp_groups = well_known
                .regexp
                .and_then(|regexp| model.symbols().lookup_member_in_namespace(regexp, "Groups"));
            if well_known.is_int(*symbol)
                || well_known.is_float(*symbol)
                || well_known.is_string(*symbol)
                || well_known.is_boolean(*symbol)
                || well_known.int_range(*symbol).is_some()
                || well_known.float32 == Some(*symbol)
            {
                return ReceiverKind::Primitive;
            }
            if well_known.is_array(*symbol)
                || well_known.is_readonly_array(*symbol)
                || well_known.is_readonly_map(*symbol)
                || well_known.is_readonly_set(*symbol)
                || well_known.map == Some(*symbol)
                || well_known.set == Some(*symbol)
                || well_known.regexp == Some(*symbol)
                || regexp_match == Some(*symbol)
                || regexp_indices == Some(*symbol)
                || regexp_groups == Some(*symbol)
            {
                return ReceiverKind::Collection;
            }
            let registry = model.registry();
            if registry.class(*symbol).is_some()
                || registry.interface(*symbol).is_some()
                || registry.enumeration(*symbol).is_some()
            {
                return ReceiverKind::Class;
            }
            ReceiverKind::Dynamic
        }
        _ => ReceiverKind::Dynamic,
    }
}
