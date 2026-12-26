//! Implementation grouping and conditional specificity selection.

use std::collections::BTreeMap;

use tsp_diagnostics::{Diagnostic, DiagnosticBag};
use tsp_syntax::ast::{
    ClassMember, Declaration, FunctionDeclaration, InterfaceMember, ModuleItem, Statement, StmtKind,
};

use super::{ArchitectureTarget, CompilationTarget, ConditionSet, EvaluationPhase, PlatformTarget};

use super::signature::CallableSignature;
use super::{GroupInfo, KeepDecision};

pub(super) fn function_info_from_statement(
    statement: &Statement,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return None;
    };
    let Declaration::Function(function) = declaration.as_ref() else {
        return None;
    };
    function_group_info(function, condition, conditional)
}

pub(super) fn function_group_info(
    function: &FunctionDeclaration,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let name = function.name.as_ref()?.name.clone();
    Some(GroupInfo {
        name,
        signature: CallableSignature {
            type_params: &function.type_params,
            params: &function.params,
            return_type: function.return_type.as_ref(),
            is_async: function.is_async,
            is_generator: function.is_generator,
            access: None,
            is_static: false,
            is_optional: false,
        }
        .normalize(),
        condition,
        conditional,
        span: function.span,
    })
}

pub(super) fn function_info_from_module_item(
    item: &ModuleItem,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    match item {
        ModuleItem::Statement(statement) => {
            function_info_from_statement(statement, condition, conditional)
        }
        _ => None,
    }
}

pub(super) fn class_method_group_info(
    member: &ClassMember,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let ClassMember::Method {
        access,
        is_static,
        is_async,
        is_generator,
        name,
        is_optional,
        type_params,
        params,
        return_type,
        span,
        ..
    } = member
    else {
        return None;
    };
    Some(GroupInfo {
        name: name.name.clone(),
        signature: CallableSignature {
            type_params,
            params,
            return_type: return_type.as_ref(),
            is_async: *is_async,
            is_generator: *is_generator,
            access: *access,
            is_static: *is_static,
            is_optional: *is_optional,
        }
        .normalize(),
        condition,
        conditional,
        span: *span,
    })
}

pub(super) fn interface_method_group_info(
    member: &InterfaceMember,
    condition: ConditionSet,
    conditional: bool,
) -> Option<GroupInfo> {
    let InterfaceMember::Method {
        name,
        is_optional,
        type_params,
        params,
        return_type,
        span,
        ..
    } = member
    else {
        return None;
    };
    Some(GroupInfo {
        name: name.name.clone(),
        signature: CallableSignature {
            type_params,
            params,
            return_type: return_type.as_ref(),
            is_async: false,
            is_generator: false,
            access: None,
            is_static: false,
            is_optional: *is_optional,
        }
        .normalize(),
        condition,
        conditional,
        span: *span,
    })
}

/// Selects the unique strict-subset winner of every group that contains at
/// least one conditional implementation.
pub(super) fn specificity_decisions(
    infos: &[Option<GroupInfo>],
    diagnostics: &mut DiagnosticBag,
) -> Vec<KeepDecision> {
    // `BTreeMap` keeps diagnostic order deterministic across runs while
    // grouping by the full normalized signature (not just name and arity).
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (index, info) in infos.iter().enumerate() {
        if let Some(info) = info {
            groups
                .entry((info.name.clone(), info.signature.clone()))
                .or_default()
                .push(index);
        }
    }

    let mut decisions = vec![KeepDecision::Keep; infos.len()];
    for ((name, _signature), indices) in &groups {
        if indices.len() < 2 {
            continue;
        }
        let has_conditional = indices
            .iter()
            .any(|&index| infos[index].as_ref().is_some_and(|info| info.conditional));
        if !has_conditional {
            continue;
        }
        let winners: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&candidate| {
                let candidate_condition = infos[candidate]
                    .as_ref()
                    .expect("group index has info")
                    .condition;
                indices.iter().all(|&other| {
                    if other == candidate {
                        true
                    } else {
                        let other_condition = infos[other]
                            .as_ref()
                            .expect("group index has info")
                            .condition;
                        candidate_condition.is_strict_subset_of(&other_condition)
                    }
                })
            })
            .collect();
        if winners.len() == 1 {
            let winner_condition = infos[winners[0]]
                .as_ref()
                .expect("group index has info")
                .condition;
            for &index in indices {
                if index != winners[0] {
                    decisions[index] = KeepDecision::Inactive(Some(winner_condition));
                }
            }
        } else {
            let mut diagnostic = Diagnostic::error(format!(
                "ambiguous conditional implementation of `{name}`: {} matching implementations are not comparable by specificity",
                indices.len()
            ))
            .with_code("E1001")
            .with_primary(
                infos[indices[0]].as_ref().expect("group index has info").span,
                "competing implementation",
            );
            for &index in indices.iter().skip(1) {
                diagnostic = diagnostic.with_secondary(
                    infos[index].as_ref().expect("group index has info").span,
                    "competing implementation",
                );
            }
            diagnostics.push(diagnostic);
            for &index in indices {
                decisions[index] = KeepDecision::Inactive(None);
            }
        }
    }
    decisions
}

/// Finds a representative target where a shadowed implementation would be
/// active, avoiding the more specific winner's condition when possible.
pub(super) fn shadowed_active_target(
    condition: ConditionSet,
    winner: Option<ConditionSet>,
    base: CompilationTarget,
) -> Option<CompilationTarget> {
    let sample = condition.sample_target(base)?;
    let Some(winner) = winner else {
        return Some(sample);
    };
    if !winner.matches(sample) {
        return Some(sample);
    }
    for platform in PlatformTarget::ALL {
        for architecture in ArchitectureTarget::ALL {
            for evaluation in [EvaluationPhase::Runtime, EvaluationPhase::CompileTime] {
                let target = CompilationTarget {
                    platform,
                    architecture,
                    evaluation,
                };
                if condition.matches(target) && !winner.matches(target) {
                    return Some(target);
                }
            }
        }
    }
    None
}
