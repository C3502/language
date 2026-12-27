//! Shared declaration export modifiers.

use super::super::NodeOperations;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::macro_ast) struct DeclarationFlags {
    pub(in crate::macro_ast) is_exported: bool,
    pub(in crate::macro_ast) is_default_export: bool,
}

impl DeclarationFlags {
    pub(in crate::macro_ast) fn render_prefix(self) -> String {
        if self.is_default_export {
            "export default ".into()
        } else if self.is_exported {
            "export ".into()
        } else {
            String::new()
        }
    }

    pub(in crate::macro_ast) fn read(self, member: &str) -> Option<bool> {
        match member {
            "isExported" => Some(self.is_exported),
            "isDefaultExport" => Some(self.is_default_export),
            _ => None,
        }
    }

    pub(in crate::macro_ast) fn write(&mut self, member: &str, value: bool) -> bool {
        match member {
            "isExported" => self.is_exported = value,
            "isDefaultExport" => self.is_default_export = value,
            _ => return false,
        }
        true
    }
}

pub(in crate::macro_ast) fn render_type_parameters<T>(
    parameters: &[T],
    render: impl Fn(&T) -> String,
) -> String {
    if parameters.is_empty() {
        return String::new();
    }
    format!(
        "<{}>",
        parameters.iter().map(render).collect::<Vec<_>>().join(", ")
    )
}

pub(in crate::macro_ast) fn render_braced<T>(
    items: &[T],
    render: impl Fn(&T) -> String,
    separator: &str,
) -> String {
    if items.is_empty() {
        return "{}".into();
    }
    format!(
        "{{ {} }}",
        items.iter().map(render).collect::<Vec<_>>().join(separator)
    )
}
