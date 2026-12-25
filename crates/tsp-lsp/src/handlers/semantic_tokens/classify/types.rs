//! Syntax helpers shared by semantic-token classification.
//!
//! These functions map class/interface members, symbol kinds, and operators
//! onto the LSP token types and modifier bits used by [`super::Classifier`].

use tsp_sema::SymbolKind;
use tsp_syntax::ast::{ClassDeclaration, ClassMember, InterfaceDeclaration, InterfaceMember};
use tsp_syntax::TokenKind;

use super::*;

pub(super) fn kind_token_type(kind: SymbolKind, modifiers: &mut u32) -> u32 {
    match kind {
        SymbolKind::Class => CLASS,
        SymbolKind::Interface => INTERFACE,
        SymbolKind::Enum => ENUM,
        SymbolKind::EnumMember => ENUM_MEMBER,
        SymbolKind::Function => FUNCTION,
        SymbolKind::Namespace => NAMESPACE,
        SymbolKind::TypeAlias | SymbolKind::TypeBlock => TYPE,
        SymbolKind::TypeParameter => TYPE_PARAMETER,
        SymbolKind::Parameter => PARAMETER,
        SymbolKind::Variable(kind) => {
            if matches!(kind, VariableKind::Const) {
                *modifiers |= READONLY;
            }
            VARIABLE
        }
        SymbolKind::Annotation => DECORATOR,
        SymbolKind::Macro => MACRO,
    }
}

pub(super) fn class_member_type(
    owner: &ClassDeclaration,
    member: &ClassMember,
    name: &str,
    modifiers: &mut u32,
) -> Option<u32> {
    match member {
        ClassMember::Method {
            is_static,
            is_async,
            ..
        } => {
            if *is_static {
                *modifiers |= STATIC;
            }
            if *is_async {
                *modifiers |= ASYNC;
            }
            Some(METHOD)
        }
        ClassMember::Field {
            is_readonly,
            is_static,
            ..
        } => {
            if *is_static {
                *modifiers |= STATIC;
            }
            if *is_readonly {
                *modifiers |= READONLY;
            }
            Some(PROPERTY)
        }
        ClassMember::Getter { is_static, .. } => {
            if *is_static {
                *modifiers |= STATIC;
            }
            if !has_class_setter(owner, name) {
                *modifiers |= READONLY;
            }
            Some(PROPERTY)
        }
        ClassMember::Setter { is_static, .. } => {
            if *is_static {
                *modifiers |= STATIC;
            }
            Some(PROPERTY)
        }
        ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => None,
    }
}

pub(super) fn interface_member_type(
    owner: &InterfaceDeclaration,
    member: &InterfaceMember,
    name: &str,
    modifiers: &mut u32,
) -> Option<u32> {
    match member {
        InterfaceMember::Method { .. } => Some(METHOD),
        InterfaceMember::Field { is_readonly, .. } => {
            if *is_readonly {
                *modifiers |= READONLY;
            }
            Some(PROPERTY)
        }
        InterfaceMember::Getter { .. } => {
            if !has_interface_setter(owner, name) {
                *modifiers |= READONLY;
            }
            Some(PROPERTY)
        }
        InterfaceMember::Setter { .. } => Some(PROPERTY),
        InterfaceMember::CallSignature { .. } | InterfaceMember::ConstructSignature { .. } => None,
    }
}

fn has_class_setter(owner: &ClassDeclaration, name: &str) -> bool {
    owner.members.iter().any(
        |member| matches!(member, ClassMember::Setter { name: setter, .. } if setter.name == name),
    )
}

fn has_interface_setter(owner: &InterfaceDeclaration, name: &str) -> bool {
    owner.members.iter().any(|member| {
        matches!(member, InterfaceMember::Setter { name: setter, .. } if setter.name == name)
    })
}

pub(super) fn is_operator(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Assign
            | TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::StarStar
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::SlashAssign
            | TokenKind::PercentAssign
            | TokenKind::StarStarAssign
            | TokenKind::AmpAssign
            | TokenKind::PipeAssign
            | TokenKind::CaretAssign
            | TokenKind::AmpAmpAssign
            | TokenKind::PipePipeAssign
            | TokenKind::QuestionQuestionAssign
            | TokenKind::Equal
            | TokenKind::StrictEqual
            | TokenKind::NotEqual
            | TokenKind::StrictNotEqual
            | TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::LessLess
            | TokenKind::LessLessAssign
            | TokenKind::Greater
            | TokenKind::GreaterEqual
            | TokenKind::GreaterGreater
            | TokenKind::GreaterGreaterAssign
            | TokenKind::GreaterGreaterGreater
            | TokenKind::GreaterGreaterGreaterAssign
            | TokenKind::AmpAmp
            | TokenKind::PipePipe
            | TokenKind::QuestionQuestion
            | TokenKind::Amp
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::Tilde
            | TokenKind::Bang
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
            | TokenKind::Arrow
    )
}
