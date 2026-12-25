//! Runtime values and errors for the unified Core IR evaluator.
//!
//! Input: values produced by evaluating [`crate::ir::CoreProgram`].
//! Output: plain Rust values that hosts can inspect, compare, and convert.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use crate::ir::{ClassId, EnumId, FuncId};

/// Mutable heap object used by classes, builtins, and iterators.
///
/// Objects are shared by handle so method calls and field assignments on
/// `this` are visible through every alias of the same instance.
#[derive(Clone, Debug)]
pub struct RuntimeObject {
    /// Instantiated class, when this is a user class instance.
    pub class: Option<ClassId>,
    /// Named fields and internal marker fields.
    pub fields: HashMap<String, RuntimeValue>,
}

impl RuntimeObject {
    /// Creates an empty object with an optional class identity.
    pub fn new(class: Option<ClassId>) -> Self {
        Self {
            class,
            fields: HashMap::new(),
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

    /// Creates a class-reference marker object.
    pub fn class_ref(class: ClassId) -> Self {
        let object = RuntimeObject::new(Some(class));
        let value = Self::Object(Rc::new(RefCell::new(object)));
        value.set_field("__class_ref", Self::Bool(true));
        value
    }

    /// Creates a standard-library builtin marker object.
    pub fn builtin(module: &str, name: &str) -> Self {
        let value = Self::object(None);
        value.set_field("__builtin", Self::String(name.to_string()));
        value.set_field("__builtin_module", Self::String(module.to_string()));
        value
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

    /// Returns the builtin marker name (`"Console"`, `"Math"`, ...), if any.
    pub fn builtin_name(&self) -> Option<String> {
        match self.get_field("__builtin") {
            Some(Self::String(name)) => Some(name),
            _ => None,
        }
    }

    /// Returns the builtin module marker, if any.
    pub fn builtin_module(&self) -> Option<String> {
        match self.get_field("__builtin_module") {
            Some(Self::String(module)) => Some(module),
            _ => None,
        }
    }

    /// Returns whether this object is a class-reference marker.
    pub fn is_class_ref(&self) -> bool {
        matches!(self.get_field("__class_ref"), Some(Self::Bool(true)))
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
            Self::Array(_) => "Array",
            Self::Tuple(_) => "Tuple",
            Self::Enum { .. } => "Enum",
            Self::Object(_) => "Object",
            Self::Closure { .. } => "Closure",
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
            Self::Closure { .. } => "[closure]".to_string(),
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
    if value.is_nan() {
        "NaN".to_string()
    } else if value == f64::INFINITY {
        "Infinity".to_string()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_string()
    } else if value.fract() == 0.0 && value.abs() < 1e16 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

/// Errors reported by the unified Core IR evaluator.
#[derive(Clone, Debug, PartialEq)]
pub enum EvalError {
    /// An explicit runtime trap (overflow, division by zero, checked cast
    /// failure, non-exhaustive match, ...).
    Trap(String),
    /// The active capability profile denied a feature.
    CapabilityDenied(&'static str),
    /// The step budget was exhausted.
    StepLimitExceeded,
    /// The call-depth budget was exhausted.
    DepthLimitExceeded,
    /// A rejected promise escaped without a handler.
    UnhandledRejection(RuntimeValue),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trap(message) => write!(f, "trap: {message}"),
            Self::CapabilityDenied(feature) => {
                write!(f, "capability denied: {feature}")
            }
            Self::StepLimitExceeded => write!(f, "step limit exceeded"),
            Self::DepthLimitExceeded => write!(f, "call depth limit exceeded"),
            Self::UnhandledRejection(value) => {
                write!(f, "unhandled promise rejection: {}", value.stringify())
            }
        }
    }
}

impl std::error::Error for EvalError {}
