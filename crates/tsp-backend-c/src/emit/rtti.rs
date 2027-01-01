//! Runtime type identifiers and descriptor interning.

use tsp_ir::{ClassId, EnumId, RuntimeTypeDesc};
use tsp_sema::SymbolId;

use super::{CEmitter, TypeDescEntry};

/// Reserved runtime type id for the built-in `Error` class; mirrors
/// `tsp_runtime::vm::stdlib::ERROR_TYPE_ID`.
pub(crate) const ERROR_TYPE_ID: u32 = 0xFFFF_FF00;

impl CEmitter<'_> {
    pub(super) fn assign_type_ids(&mut self) {
        for class in &self.program.classes {
            let id = self.next_type_id;
            self.next_type_id += 1;
            self.class_type_ids.insert(class.id, id);
        }
        for enumeration in &self.program.enums {
            let id = self.next_type_id;
            self.next_type_id += 1;
            self.enum_type_ids.insert(enumeration.id, id);
        }
    }

    pub(super) fn assign_interface_ids(&mut self) {
        let interface_lists: Vec<Vec<SymbolId>> = self
            .program
            .classes
            .iter()
            .map(|class| class.interfaces.clone())
            .collect();
        for interfaces in interface_lists {
            for symbol in interfaces {
                self.interface_type_id(symbol);
            }
        }
    }

    pub(crate) fn class_type_id(&self, class: ClassId) -> u32 {
        *self.class_type_ids.get(&class).unwrap_or(&0)
    }

    pub(crate) fn enum_type_id(&self, enumeration: EnumId) -> u32 {
        if enumeration == tsp_ir::ITERATOR_RESULT_ENUM {
            return 0xFFFF_FFF0;
        }
        if enumeration == tsp_ir::JSON_VALUE_ENUM {
            return 0xFFFF_FFE0;
        }
        if enumeration == tsp_ir::ORDERING_ENUM {
            return 0xFFFF_FFD0;
        }
        if enumeration == tsp_ir::MONTH_ENUM {
            return 0xFFFF_FFC0;
        }
        if enumeration == tsp_ir::WEEKDAY_ENUM {
            return 0xFFFF_FFB0;
        }
        if enumeration == tsp_ir::BASE64_ALPHABET_ENUM {
            return 0xFFFF_FFA0;
        }
        if enumeration == tsp_ir::TEXT_ENCODING_ENUM {
            return 0xFFFF_FF90;
        }
        if enumeration == tsp_ir::PROMISE_SETTLED_RESULT_ENUM {
            return 0xFFFF_FF80;
        }
        if enumeration == tsp_ir::SETTLE_MODE_ENUM {
            return 0xFFFF_FF70;
        }
        *self.enum_type_ids.get(&enumeration).unwrap_or(&0)
    }

    pub(crate) fn lookup_interface_type_id(&self, symbol: &SymbolId) -> u32 {
        for (existing, id) in &self.interface_ids {
            if existing == symbol {
                return *id;
            }
        }
        0
    }

    pub(crate) fn interface_type_id(&mut self, symbol: SymbolId) -> u32 {
        for (existing, id) in &self.interface_ids {
            if *existing == symbol {
                return *id;
            }
        }
        let id = self.next_type_id;
        self.next_type_id += 1;
        self.interface_ids.push((symbol, id));
        id
    }

    pub(crate) fn intern_type_desc(&mut self, desc: &RuntimeTypeDesc) -> usize {
        let entry = match desc {
            RuntimeTypeDesc::Int => TypeDescEntry {
                kind: "TSP_TYPE_INT",
                type_id: 0,
                display: "Int".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Float => TypeDescEntry {
                kind: "TSP_TYPE_FLOAT",
                type_id: 0,
                display: "Float".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::String => TypeDescEntry {
                kind: "TSP_TYPE_STRING",
                type_id: 0,
                display: "String".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Bool => TypeDescEntry {
                kind: "TSP_TYPE_BOOL",
                type_id: 0,
                display: "Boolean".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Null => TypeDescEntry {
                kind: "TSP_TYPE_NULL",
                type_id: 0,
                display: "null".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Undefined => TypeDescEntry {
                kind: "TSP_TYPE_UNDEFINED",
                type_id: 0,
                display: "undefined".to_string(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Class(class, name) => {
                let mut type_id = self.class_type_id(*class);
                if type_id == 0 && name == "Error" {
                    type_id = ERROR_TYPE_ID;
                }
                TypeDescEntry {
                    kind: "TSP_TYPE_CLASS",
                    type_id,
                    display: name.clone(),
                    members: Vec::new(),
                }
            }
            RuntimeTypeDesc::Interface(symbol, name) => TypeDescEntry {
                kind: "TSP_TYPE_INTERFACE",
                type_id: self.interface_type_id(*symbol),
                display: name.clone(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Enum(enumeration, name) => TypeDescEntry {
                kind: "TSP_TYPE_ENUM",
                type_id: self.enum_type_id(*enumeration),
                display: name.clone(),
                members: Vec::new(),
            },
            RuntimeTypeDesc::Union(members) => {
                let ids = members
                    .iter()
                    .map(|member| self.intern_type_desc(member))
                    .collect();
                TypeDescEntry {
                    kind: "TSP_TYPE_UNION",
                    type_id: 0,
                    display: "union".to_string(),
                    members: ids,
                }
            }
            RuntimeTypeDesc::Intersection(members) => {
                let ids = members
                    .iter()
                    .map(|member| self.intern_type_desc(member))
                    .collect();
                TypeDescEntry {
                    kind: "TSP_TYPE_INTERSECTION",
                    type_id: 0,
                    display: "intersection".to_string(),
                    members: ids,
                }
            }
            RuntimeTypeDesc::Unknown => TypeDescEntry {
                kind: "TSP_TYPE_UNKNOWN",
                type_id: 0,
                display: "unknown".to_string(),
                members: Vec::new(),
            },
        };
        let index = self.type_descs.len();
        self.type_descs.push(entry);
        index
    }
}
