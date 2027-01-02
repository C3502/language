//! Formatting for methods, properties, and class/interface members.

use tsp_syntax::ast::{
    Annotation, ClassMember, EffectOperation, InterfaceMember, Parameter, TypeParameter,
};

use super::{
    declaration_annotation_prefix, params_text_with_forward, return_text, type_params_text,
    type_text, ReturnDisplay,
};

pub fn method_signature(
    owner: &str,
    name: &str,
    type_params: &[TypeParameter],
    params: &[Parameter],
    return_display: ReturnDisplay<'_>,
    source: &str,
    forward_params: &[usize],
) -> String {
    let type_params = type_params_text(type_params, source);
    let params = params_text_with_forward(params, source, forward_params);
    let ret = return_text(return_display, source);
    format!("(method) {owner}.{name}{type_params}{params}{ret}")
}

/// Formats a class/interface method for completion details, without the
/// hover-only `(method) Owner.` prefix and with an explicit `static` marker
/// for static members.
#[allow(clippy::too_many_arguments)]
pub fn completion_method_signature(
    name: &str,
    type_params: &[TypeParameter],
    params: &[Parameter],
    return_display: ReturnDisplay<'_>,
    is_static: bool,
    source: &str,
    annotation_prefix: &str,
    forward_params: &[usize],
) -> String {
    let type_params = type_params_text(type_params, source);
    let params = params_text_with_forward(params, source, forward_params);
    let ret = return_text(return_display, source);
    let static_prefix = if is_static { "static " } else { "" };
    format!("{annotation_prefix}{static_prefix}{name}{type_params}{params}{ret}")
}

/// Formats a property (field, getter, or setter) signature.
pub fn property_signature(
    owner: &str,
    name: &str,
    is_optional: bool,
    is_readonly: bool,
    ty: &str,
) -> String {
    let mut text = String::from("(property) ");
    if is_readonly {
        text.push_str("readonly ");
    }
    text.push_str(owner);
    text.push('.');
    text.push_str(name);
    if is_optional {
        text.push('?');
    }
    text.push_str(": ");
    text.push_str(ty);
    text
}

/// Extra display context for a class member signature.
pub struct ClassMemberDisplay<'a> {
    pub is_readonly: bool,
    pub fallback_type: Option<&'a str>,
    pub inferred_return: Option<&'a str>,
    pub inject_lines: &'a [String],
    pub throws_lines: &'a [String],
    pub forward_params: &'a [usize],
}

/// Formats a class member declaration.
pub fn class_member_signature(
    owner: &str,
    member: &ClassMember,
    source: &str,
    display: &ClassMemberDisplay<'_>,
) -> Option<String> {
    let ClassMemberDisplay {
        is_readonly,
        fallback_type,
        inferred_return,
        inject_lines,
        throws_lines,
        forward_params,
    } = *display;
    let annotations: &[Annotation] = match member {
        ClassMember::Field { annotations, .. }
        | ClassMember::Method { annotations, .. }
        | ClassMember::Getter { annotations, .. }
        | ClassMember::Setter { annotations, .. }
        | ClassMember::Constructor { annotations, .. } => annotations,
        ClassMember::StaticBlock { .. } => &[],
    };
    let inject = declaration_annotation_prefix(annotations, source, inject_lines, throws_lines);
    let signature = match member {
        ClassMember::Field {
            name,
            is_optional,
            ty,
            ..
        } => {
            let ty_text = ty
                .as_ref()
                .map(|ty| type_text(ty, source))
                .or_else(|| fallback_type.map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string());
            Some(property_signature(
                owner,
                &name.name,
                *is_optional,
                is_readonly,
                &ty_text,
            ))
        }
        ClassMember::Method {
            name,
            is_optional: _,
            type_params,
            params,
            return_type,
            with_effects,
            is_async,
            ..
        } => Some(method_signature(
            owner,
            &name.name,
            type_params,
            params,
            ReturnDisplay {
                return_type: return_type.as_ref(),
                is_async: *is_async,
                inferred: inferred_return,
                with_effects,
            },
            source,
            forward_params,
        )),
        ClassMember::Getter {
            name, return_type, ..
        } => {
            let ty_text = return_type
                .as_ref()
                .map(|ty| type_text(ty, source))
                .or_else(|| inferred_return.map(str::to_string))
                .or_else(|| fallback_type.map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string());
            Some(property_signature(
                owner,
                &name.name,
                false,
                is_readonly,
                &ty_text,
            ))
        }
        ClassMember::Setter { name, param, .. } => {
            let ty_text = param
                .ty
                .as_ref()
                .map(|ty| type_text(ty, source))
                .or_else(|| fallback_type.map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string());
            Some(property_signature(
                owner, &name.name, false, false, &ty_text,
            ))
        }
        ClassMember::Constructor {
            type_params,
            params,
            ..
        } => Some(format!(
            "(constructor) {owner}.constructor{}{}",
            type_params_text(type_params, source),
            params_text_with_forward(params, source, forward_params)
        )),
        ClassMember::StaticBlock { .. } => None,
    };
    signature.map(|signature| format!("{inject}{signature}"))
}

/// Formats an interface member declaration.
pub fn interface_member_signature(
    owner: &str,
    member: &InterfaceMember,
    source: &str,
    is_readonly: bool,
    inject_lines: &[String],
    throws_lines: &[String],
    forward_params: &[usize],
) -> Option<String> {
    let annotations: &[Annotation] = match member {
        InterfaceMember::Field { annotations, .. }
        | InterfaceMember::Method { annotations, .. }
        | InterfaceMember::Getter { annotations, .. }
        | InterfaceMember::Setter { annotations, .. }
        | InterfaceMember::CallSignature { annotations, .. }
        | InterfaceMember::ConstructSignature { annotations, .. } => annotations,
    };
    let inject = declaration_annotation_prefix(annotations, source, inject_lines, throws_lines);
    let signature = match member {
        InterfaceMember::Field {
            name,
            is_optional,
            ty,
            ..
        } => Some(property_signature(
            owner,
            &name.name,
            *is_optional,
            is_readonly,
            &type_text(ty, source),
        )),
        InterfaceMember::Method {
            name,
            is_optional: _,
            type_params,
            params,
            return_type,
            with_effects,
            ..
        } => Some(method_signature(
            owner,
            &name.name,
            type_params,
            params,
            ReturnDisplay {
                return_type: return_type.as_ref(),
                is_async: false,
                inferred: None,
                with_effects,
            },
            source,
            forward_params,
        )),
        InterfaceMember::Getter {
            name, return_type, ..
        } => Some(property_signature(
            owner,
            &name.name,
            false,
            is_readonly,
            &return_type
                .as_ref()
                .map(|ty| type_text(ty, source))
                .unwrap_or_else(|| "unknown".to_string()),
        )),
        InterfaceMember::Setter { name, param, .. } => Some(property_signature(
            owner,
            &name.name,
            false,
            false,
            &param
                .ty
                .as_ref()
                .map(|ty| type_text(ty, source))
                .unwrap_or_else(|| "unknown".to_string()),
        )),
        InterfaceMember::CallSignature { .. } | InterfaceMember::ConstructSignature { .. } => None,
    };
    signature.map(|signature| format!("{inject}{signature}"))
}

/// Formats an `effect` operation declaration.
pub fn effect_operation_signature(
    owner: &str,
    operation: &EffectOperation,
    source: &str,
) -> String {
    let inject = declaration_annotation_prefix(&operation.annotations, source, &[], &[]);
    let signature = method_signature(
        owner,
        &operation.name.name,
        &operation.type_params,
        &operation.params,
        ReturnDisplay {
            return_type: Some(&operation.return_type),
            is_async: false,
            inferred: None,
            with_effects: &[],
        },
        source,
        &[],
    );
    format!("{inject}{signature}")
}
