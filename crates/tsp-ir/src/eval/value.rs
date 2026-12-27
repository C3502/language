//! Runtime values and errors for the unified Core IR evaluator.
//!
//! Input: values produced by evaluating [`crate::ir::CoreProgram`].
//! Output: plain Rust values that hosts can inspect, compare, and convert.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;

pub use super::error::EvalError;
use std::rc::Rc;

use crate::eval::collection::{MapState, SetState};
use crate::ir::{ClassId, EnumId, FuncId};

/// Internal metadata attached to a runtime object.
///
/// Evaluator protocol state never lives in user-visible [`RuntimeObject::fields`],
/// so a user class cannot hijack builtin dispatch by declaring a field named
/// `__builtin` or by colliding with any other internal protocol name.
#[derive(Clone, Debug, Default)]
pub enum InternalState {
    /// Ordinary user object.
    #[default]
    Plain,
    /// Standard-library builtin constructor or static namespace.
    Builtin {
        /// Builtin module name.
        module: String,
        /// Builtin type/namespace name.
        name: String,
        /// Optional AST metadata for `std/ast` helper objects.
        ast: Option<AstMeta>,
    },
    /// Bridged AST value without builtin methods.
    Ast(AstMeta),
    /// Class reference with lazily evaluated static field values.
    ClassRef {
        /// Cached static field values keyed by static field name.
        statics: HashMap<String, RuntimeValue>,
    },
    /// `super` proxy carrying its receiver and starting base class.
    Super {
        /// Receiver that methods are invoked on.
        receiver: RuntimeValue,
        /// Base class where lookup starts.
        class: Option<ClassId>,
    },
    /// State for a `for...of` iterator object.
    Iterator {
        /// Array or tuple of values being iterated.
        source: RuntimeValue,
        /// Next index to yield.
        index: usize,
    },
    /// Hash-indexed ordered map state.
    Map(MapState),
    /// Hash-indexed ordered set state.
    Set(SetState),
    /// Marker for macro quote spread objects.
    QuoteSpread,
}

/// Metadata retained for bridged AST objects used by compile-time macros.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AstMeta {
    /// Source AST node kind (for example `Identifier` or `SourceFile`).
    pub kind: String,
    /// Source file identifier for the node's original span.
    pub span_source: Option<u32>,
    /// Source byte offset where the node starts.
    pub span_start: Option<u32>,
    /// Source byte offset where the node ends.
    pub span_end: Option<u32>,
    /// Original identifier spelling before macro mutation.
    pub original_name: Option<String>,
    /// Relative byte offset of the identifier spelling inside `text`.
    pub name_rel_start: Option<u32>,
    /// End relative byte offset of the identifier spelling inside `text`.
    pub name_rel_end: Option<u32>,
    /// Byte-for-byte copies of raw quote parts in the value's `text` field.
    pub(crate) rendered_origins: Vec<RenderedOrigin>,
}

/// A byte-for-byte copy of source text at an offset in a rendered fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderedOrigin {
    pub offset: u32,
    pub span: tsp_diagnostics::Span,
}

impl RenderedOrigin {
    /// Keeps only the part copied by an edit and translates its output offset.
    pub(crate) fn copy(self, start: u32, end: u32, dest: u32) -> Option<Self> {
        let from = start.max(self.offset);
        let to = end.min(self.offset + self.span.len());
        (from < to).then(|| {
            let origin_start = self.span.start + (from - self.offset);
            Self {
                offset: dest + (from - start),
                span: tsp_diagnostics::Span::new(
                    self.span.source,
                    origin_start,
                    origin_start + (to - from),
                ),
            }
        })
    }
}

/// Mutable heap object used by classes, builtins, and iterators.
///
/// Objects are shared by handle so method calls and field assignments on
/// `this` are visible through every alias of the same instance.
#[derive(Clone, Debug)]
pub struct RuntimeObject {
    /// Instantiated class, when this is a user class instance.
    pub class: Option<ClassId>,
    /// Named user-visible fields.
    pub fields: HashMap<String, RuntimeValue>,
    /// Typed evaluator-internal protocol state.
    pub internal: InternalState,
}

impl RuntimeObject {
    /// Creates an empty object with an optional class identity.
    pub fn new(class: Option<ClassId>) -> Self {
        Self {
            class,
            fields: HashMap::new(),
            internal: InternalState::Plain,
        }
    }

    /// Creates an empty object carrying internal protocol state.
    pub fn with_internal(class: Option<ClassId>, internal: InternalState) -> Self {
        Self {
            class,
            fields: HashMap::new(),
            internal,
        }
    }

    /// Reads a field value by name.
    pub fn get(&self, name: &str) -> Option<RuntimeValue> {
        self.fields.get(name).cloned()
    }

    /// Writes a field value by name.
    pub fn set(&mut self, name: impl Into<String>, value: RuntimeValue) {
        self.fields.insert(name.into(), value);
    }
}

/// Shared mutable sequence handle backing `Array` and `Tuple` values.
///
/// Arrays and tuples use reference semantics: copying a `RuntimeValue` copies
/// the handle, so mutating operations such as `push` and `pop` are visible
/// through every alias.
pub type RuntimeArray = Rc<RefCell<Vec<RuntimeValue>>>;

/// Value produced by evaluating Core IR.
#[derive(Clone, Debug)]
pub enum RuntimeValue {
    /// Signed 64-bit integer.
    Int(i64),
    /// IEEE-754 float.
    Float(f64),
    /// UTF-8 string.
    String(String),
    /// Boolean.
    Bool(bool),
    /// `null`.
    Null,
    /// `undefined`.
    Undefined,
    /// Sentinel for a binding that has been declared but not assigned yet.
    Uninitialized,
    /// Ordered array value with reference semantics.
    Array(RuntimeArray),
    /// Fixed tuple value with reference semantics.
    Tuple(RuntimeArray),
    /// Tagged or constant enum value.
    Enum {
        /// Enum identity.
        enum_id: EnumId,
        /// Variant index.
        variant: usize,
        /// Variant payload values.
        payload: Vec<RuntimeValue>,
    },
    /// Shared mutable object (class instance, builtin marker, iterator).
    Object(Rc<RefCell<RuntimeObject>>),
    /// Function closure with captured values.
    Closure {
        /// Closure body handle.
        func: FuncId,
        /// Captured values in declaration order.
        captures: Vec<RuntimeValue>,
    },
    /// A bound method or ordered overload set carrying its receiver.
    BoundMethod {
        /// Receiver used for virtual dispatch.
        receiver: Box<RuntimeValue>,
        /// Exact dispatch slots in semantic overload order.
        slots: Vec<String>,
    },
    /// Fulfilled promise value.
    PromiseResolved(Box<RuntimeValue>),
    /// Rejected promise value.
    PromiseRejected(Box<RuntimeValue>),
}

impl RuntimeValue {
    /// Creates an empty shared object.
    pub fn object(class: Option<ClassId>) -> Self {
        Self::Object(Rc::new(RefCell::new(RuntimeObject::new(class))))
    }

    /// Creates an array value from an owned element list.
    pub fn array(items: Vec<RuntimeValue>) -> Self {
        Self::Array(Rc::new(RefCell::new(items)))
    }

    /// Creates a tuple value from an owned element list.
    pub fn tuple(items: Vec<RuntimeValue>) -> Self {
        Self::Tuple(Rc::new(RefCell::new(items)))
    }

    /// Returns the shared sequence handle when this is an array or tuple.
    pub fn as_sequence(&self) -> Option<RuntimeArray> {
        match self {
            Self::Array(items) | Self::Tuple(items) => Some(Rc::clone(items)),
            _ => None,
        }
    }

    pub(crate) fn bound_method(receiver: Self, slots: Vec<String>) -> Self {
        Self::BoundMethod {
            receiver: Box::new(receiver),
            slots,
        }
    }

    /// Creates a class-reference object.
    pub fn class_ref(class: ClassId) -> Self {
        let object = RuntimeObject::with_internal(
            Some(class),
            InternalState::ClassRef {
                statics: HashMap::new(),
            },
        );
        Self::Object(Rc::new(RefCell::new(object)))
    }

    /// Creates a standard-library builtin object.
    pub fn builtin(module: &str, name: &str) -> Self {
        Self::builtin_with_ast(module, name, None)
    }

    /// Creates a standard-library builtin object with optional AST metadata.
    pub fn builtin_with_ast(module: &str, name: &str, ast: Option<AstMeta>) -> Self {
        let object = RuntimeObject::with_internal(
            None,
            InternalState::Builtin {
                module: module.to_string(),
                name: name.to_string(),
                ast,
            },
        );
        Self::Object(Rc::new(RefCell::new(object)))
    }

    /// Creates a user-visible object carrying typed internal state.
    pub fn with_internal(class: Option<ClassId>, internal: InternalState) -> Self {
        Self::Object(Rc::new(RefCell::new(RuntimeObject::with_internal(
            class, internal,
        ))))
    }

    /// Replaces this object's internal state, returning whether it was an object.
    pub fn set_internal(&self, internal: InternalState) -> bool {
        match self {
            Self::Object(object) => {
                object.borrow_mut().internal = internal;
                true
            }
            _ => false,
        }
    }

    /// Clones this value's internal state when it is an object.
    pub fn internal_state(&self) -> Option<InternalState> {
        match self {
            Self::Object(object) => Some(object.borrow().internal.clone()),
            _ => None,
        }
    }

    /// Returns AST metadata attached to this value, when present.
    pub fn ast_meta(&self) -> Option<AstMeta> {
        match self {
            Self::Object(object) => match &object.borrow().internal {
                InternalState::Ast(meta)
                | InternalState::Builtin {
                    ast: Some(meta), ..
                } => Some(meta.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns the shared object handle when this is an object value.
    pub fn as_object(&self) -> Option<Rc<RefCell<RuntimeObject>>> {
        match self {
            Self::Object(object) => Some(Rc::clone(object)),
            _ => None,
        }
    }

    /// Gets a field from an object value.
    pub fn get_field(&self, name: &str) -> Option<RuntimeValue> {
        match self {
            Self::Object(object) => object.borrow().get(name),
            _ => None,
        }
    }

    /// Sets a field on an object value.
    pub fn set_field(&self, name: &str, value: RuntimeValue) -> bool {
        match self {
            Self::Object(object) => {
                object.borrow_mut().set(name, value);
                true
            }
            _ => false,
        }
    }

    /// Returns the builtin name (`"Console"`, `"Math"`, ...), if any.
    pub fn builtin_name(&self) -> Option<String> {
        match self {
            Self::Object(object) => match &object.borrow().internal {
                InternalState::Builtin { name, .. } => Some(name.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns the builtin module name, if any.
    pub fn builtin_module(&self) -> Option<String> {
        match self {
            Self::Object(object) => match &object.borrow().internal {
                InternalState::Builtin { module, .. } => Some(module.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Returns whether this object is a class-reference object.
    pub fn is_class_ref(&self) -> bool {
        match self {
            Self::Object(object) => {
                matches!(object.borrow().internal, InternalState::ClassRef { .. })
            }
            _ => false,
        }
    }

    /// Returns whether the value is `null` or `undefined`.
    pub fn is_nullish(&self) -> bool {
        matches!(self, Self::Null | Self::Undefined)
    }

    /// Returns whether the value is truthy under TSP/JS boolean coercion.
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0 && !value.is_nan(),
            Self::String(value) => !value.is_empty(),
            Self::Bool(value) => *value,
            Self::Null | Self::Undefined => false,
            _ => true,
        }
    }

    /// Human-readable runtime name used by diagnostics.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::String(_) => "String",
            Self::Bool(_) => "Bool",
            Self::Null => "Null",
            Self::Undefined => "Undefined",
            Self::Uninitialized => "Uninitialized",
            Self::Array(_) => "Array",
            Self::Tuple(_) => "Tuple",
            Self::Enum { .. } => "Enum",
            Self::Object(_) => "Object",
            Self::Closure { .. } | Self::BoundMethod { .. } => "Closure",
            Self::PromiseResolved(_) => "Promise",
            Self::PromiseRejected(_) => "Promise",
        }
    }

    /// Converts a value to its display string form.
    pub fn stringify(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Float(value) => format_float(*value),
            Self::String(value) => value.clone(),
            Self::Bool(value) => value.to_string(),
            Self::Null => "null".to_string(),
            Self::Undefined => "undefined".to_string(),
            Self::Uninitialized => "<uninitialized>".to_string(),
            Self::Array(values) | Self::Tuple(values) => {
                let items = values
                    .borrow()
                    .iter()
                    .map(|value| value.stringify())
                    .collect::<Vec<_>>()
                    .join(",");
                format!("[{items}]")
            }
            Self::Enum { .. } => "[enum]".to_string(),
            Self::Object(object) => {
                if let Some(name) = self.builtin_name() {
                    format!("[builtin {name}]")
                } else {
                    format!("[object {:?}]", object.borrow().class)
                }
            }
            Self::Closure { .. } | Self::BoundMethod { .. } => "[closure]".to_string(),
            Self::PromiseResolved(_) => "[Promise resolved]".to_string(),
            Self::PromiseRejected(_) => "[Promise rejected]".to_string(),
        }
    }

    /// Converts a value to `f64` for mixed numeric comparison or math.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Float(value) => Some(*value),
            _ => None,
        }
    }

    /// Compares two runtime values for equality.
    pub fn equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Null, Self::Null) | (Self::Undefined, Self::Undefined) => true,
            (Self::Array(a), Self::Array(b)) | (Self::Tuple(a), Self::Tuple(b)) => {
                // Arrays and tuples are reference types; equality is identity.
                Rc::ptr_eq(a, b)
            }
            (
                Self::Enum {
                    enum_id: a_id,
                    variant: a_variant,
                    payload: a_payload,
                },
                Self::Enum {
                    enum_id: b_id,
                    variant: b_variant,
                    payload: b_payload,
                },
            ) => {
                a_id == b_id
                    && a_variant == b_variant
                    && a_payload.len() == b_payload.len()
                    && a_payload.iter().zip(b_payload).all(|(x, y)| x.equals(y))
            }
            // Objects are reference types; equality is identity.
            (Self::Object(a), Self::Object(b)) => Rc::ptr_eq(a, b),
            (
                Self::Closure {
                    func: a_func,
                    captures: a_captures,
                },
                Self::Closure {
                    func: b_func,
                    captures: b_captures,
                },
            ) => {
                a_func == b_func
                    && a_captures.len() == b_captures.len()
                    && a_captures.iter().zip(b_captures).all(|(x, y)| x.equals(y))
            }
            (
                Self::BoundMethod {
                    receiver: a,
                    slots: a_slots,
                },
                Self::BoundMethod {
                    receiver: b,
                    slots: b_slots,
                },
            ) => a_slots == b_slots && a.equals(b),
            (Self::PromiseResolved(a), Self::PromiseResolved(b))
            | (Self::PromiseRejected(a), Self::PromiseRejected(b)) => a.equals(b),
            _ => false,
        }
    }

    /// Compares two values for ordering, returning `None` for unordered values
    /// (including any comparison involving `NaN`).
    pub fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Some(a.cmp(b)),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b),
            (Self::Int(a), Self::Float(b)) => (*a as f64).partial_cmp(b),
            (Self::Float(a), Self::Int(b)) => a.partial_cmp(&(*b as f64)),
            (Self::String(a), Self::String(b)) => Some(a.cmp(b)),
            _ => None,
        }
    }
}

impl PartialEq for RuntimeValue {
    fn eq(&self, other: &Self) -> bool {
        self.equals(other)
    }
}

/// Formats a float in the shortest stable representation suitable for output.
pub fn format_float(value: f64) -> String {
    // Keep the diagnostic distinction between an integral Float and an Int.
    if value.fract() == 0.0 && value.abs() < 1e16 {
        format!("{value:.1}")
    } else {
        tsp_runtime::core::float_fmt::to_string(value)
    }
}
