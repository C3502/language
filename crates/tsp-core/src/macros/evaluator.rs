//! Macros: evaluator.

use super::*;

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub(super) enum Flow {
    None,
    Return(MacroValue),
    MatchYield(MacroValue),
    Break,
    Continue,
}

// Keep the short circuit and the receiver of a method local to the postfix chain.
pub(super) enum ChainResult<'e> {
    ShortCircuit,
    Value(MacroValue),
    Member(MacroValue, Cow<'e, str>, Span),
}

pub(super) enum MacroPlace<'a> {
    Binding(&'a Identifier),
    Element(EvalArray<MacroValue>, usize),
    Property {
        parent: Box<MacroPlace<'a>>,
        property: String,
    },
    This,
}

pub(super) enum CallTarget<'e> {
    Binding(ImportBinding),
    ContextMethod(Cow<'e, str>),
    SourceFileMethod(usize, Cow<'e, str>),
    TypeCheckerMethod(usize, Cow<'e, str>),
    NodeMethod(MacroNode, Cow<'e, str>),
    SemanticMethod(MacroValue, Cow<'e, str>),
    DiagnosticMethod(
        std::rc::Rc<std::cell::RefCell<MacroDiagnostic>>,
        Cow<'e, str>,
    ),
    ArrayMethod(EvalArray<MacroValue>, Cow<'e, str>),
    PrimitiveMethod(MacroValue, Cow<'e, str>),
    PreludeStatic(String, Cow<'e, str>),
    StdStatic(&'static str, Cow<'e, str>),
    StdFunction(&'static str),
    ValueMethod(MacroValue, Cow<'e, str>),
    Closure(std::rc::Rc<MacroClosure>),
    SuperConstructor,
    SuperMethod(Cow<'e, str>),
    NotCallable(MacroValue),
}

pub(super) struct Evaluator<'a, 'b> {
    pub(super) type_parameters: HashSet<String>,
    pub(super) world: &'a World,
    pub(super) module: usize,
    pub(super) invocation_module: usize,
    pub(super) scopes: Vec<HashMap<String, MacroBinding>>,
    pub(super) state: &'b mut ExpansionState,
    pub(super) call_depth: usize,
    pub(super) invocation_span: Span,
    pub(super) this_value: Option<MacroValue>,
    pub(super) super_value: Option<std::rc::Rc<MacroClassData>>,
}

pub(super) mod async_std;
mod binding;
mod builtins;
mod calls;
pub(super) mod collections;
mod context;
pub(super) mod encoding;
mod expressions;
pub(super) mod math;
mod members;
mod objects;
mod scopes;
mod statements;
mod stdlib;
pub(super) mod time;
