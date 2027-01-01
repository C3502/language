//! Declaration, class, and interface member filtering.

use tsp_syntax::ast::{
    ClassDeclaration, ClassMember, Declaration, DeclareGlobalDeclaration, EnumDeclaration,
    FunctionDeclaration, InterfaceDeclaration, InterfaceMember, MacroDeclaration,
    NamespaceDeclaration, TypeDeclaration,
};

use super::annotations::{
    class_member_annotations, class_member_span, interface_member_annotations,
    interface_member_span,
};
use super::specificity::{
    class_method_group_info, interface_method_group_info, specificity_decisions,
};
use super::{FilterContext, GroupInfo, KeepDecision};

impl FilterContext {
    pub(super) fn filter_declaration_children(&mut self, declaration: &Declaration) -> Declaration {
        match declaration {
            Declaration::Class(class) => Declaration::Class(ClassDeclaration {
                members: self.filter_class_members(&class.members),
                ..class.clone()
            }),
            Declaration::Interface(interface) => Declaration::Interface(InterfaceDeclaration {
                members: self.filter_interface_members(&interface.members),
                ..interface.clone()
            }),
            Declaration::Effect(effect) => Declaration::Effect(effect.clone()),
            Declaration::Enum(enum_decl) => Declaration::Enum(EnumDeclaration {
                ..enum_decl.clone()
            }),
            Declaration::TypeBlock(type_decl) => Declaration::TypeBlock(TypeDeclaration {
                ..type_decl.clone()
            }),
            Declaration::Function(function) => Declaration::Function(FunctionDeclaration {
                body: function.body.as_ref().map(|body| self.filter_block(body)),
                ..function.clone()
            }),
            Declaration::Namespace(namespace) => Declaration::Namespace(NamespaceDeclaration {
                items: self.filter_namespace_items(&namespace.items),
                ..namespace.clone()
            }),
            Declaration::Annotation(annotation) => Declaration::Annotation(annotation.clone()),
            Declaration::Macro(macro_decl) => Declaration::Macro(MacroDeclaration {
                body: macro_decl.body.as_ref().map(|body| self.filter_block(body)),
                ..macro_decl.clone()
            }),
            Declaration::DeclareGlobal(global) => {
                Declaration::DeclareGlobal(DeclareGlobalDeclaration {
                    statements: self.filter_statement_list(&global.statements),
                    span: global.span,
                })
            }
        }
    }

    pub(super) fn filter_class_members(&mut self, members: &[ClassMember]) -> Vec<ClassMember> {
        let mut survivors: Vec<&ClassMember> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for member in members {
            let annotations = class_member_annotations(member).unwrap_or(&[]);
            let (condition, conditional) =
                self.evaluate_annotations(annotations, self.declaration_file);
            if !condition.matches(self.target) {
                self.record_inactive(
                    class_member_span(member),
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match member {
                ClassMember::Method { .. } => {
                    class_method_group_info(member, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(member);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((member, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_class_member_children(member)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    class_member_span(member),
                    class_member_annotations(member).unwrap_or(&[]),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    pub(super) fn filter_class_member_children(&mut self, member: &ClassMember) -> ClassMember {
        let mut member = member.clone();
        match &mut member {
            ClassMember::Field { default, .. } => {
                if let Some(default) = default {
                    *default = self.filter_expr(default);
                }
            }
            ClassMember::Method { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Getter { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Setter { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::Constructor { body, .. } => {
                if let Some(body) = body {
                    *body = self.filter_block(body);
                }
            }
            ClassMember::StaticBlock { body, .. } => {
                *body = self.filter_block(body);
            }
        }
        member
    }

    pub(super) fn filter_interface_members(
        &mut self,
        members: &[InterfaceMember],
    ) -> Vec<InterfaceMember> {
        let mut survivors: Vec<&InterfaceMember> = Vec::new();
        let mut infos: Vec<Option<GroupInfo>> = Vec::new();
        for member in members {
            let annotations = interface_member_annotations(member);
            let (condition, conditional) =
                self.evaluate_annotations(annotations, self.declaration_file);
            if !condition.matches(self.target) {
                self.record_inactive(
                    interface_member_span(member),
                    annotations,
                    condition.sample_target(self.target),
                );
                continue;
            }
            let info = match member {
                InterfaceMember::Method { .. } => {
                    interface_method_group_info(member, condition, conditional)
                }
                _ => None,
            };
            infos.push(info);
            survivors.push(member);
        }
        let decisions = specificity_decisions(&infos, &mut self.diagnostics);
        let mut result = Vec::new();
        for ((member, info), decision) in survivors.into_iter().zip(infos).zip(decisions) {
            match decision {
                KeepDecision::Keep => result.push(self.filter_interface_member_children(member)),
                KeepDecision::Inactive(winner) => self.record_shadowed(
                    interface_member_span(member),
                    interface_member_annotations(member),
                    info.map(|info| info.condition),
                    winner,
                ),
            }
        }
        result
    }

    pub(super) fn filter_interface_member_children(
        &mut self,
        member: &InterfaceMember,
    ) -> InterfaceMember {
        let mut member = member.clone();
        match &mut member {
            InterfaceMember::Method {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            InterfaceMember::Getter {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            InterfaceMember::Setter {
                body: Some(body), ..
            } => *body = self.filter_block(body),
            _ => {}
        }
        member
    }
}
