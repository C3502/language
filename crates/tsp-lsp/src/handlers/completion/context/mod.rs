//! Cursor classification for completion. This module deliberately keeps the
//! first pass lexical: incomplete source is normal while an editor is typing,
//! so completion must not depend on a successful AST for the cursor token.

use super::path::module_specifier_at;
use tsp_diagnostics::SourceId;
use tsp_syntax::lex;

mod scan;
mod state_machine;

use scan::{
    dot_receiver_prefix, ends_with_number_literal, import_specifier_context,
    is_expression_operand_position, is_type_position, suppressed_at,
};
use state_machine::{scan_frames, FrameKind, Mode, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompletionContext {
    Suppressed,
    ClassMember,
    InterfaceMember,
    TopLevelStatement,
    BlockStatement,
    ModuleSpecifier,
    ImportExportSpecifiers,
    Annotation,
    AnnotationArgument,
    QualifiedTypeName,
    BareTypePosition,
    MemberAccess,
    Expression,
    Lexical,
}

pub(super) fn classify(text: &str, offset: u32) -> CompletionContext {
    let offset = offset as usize;
    if module_specifier_at(text, offset as u32).is_some() {
        return CompletionContext::ModuleSpecifier;
    }
    if suppressed_at(text, offset) {
        return CompletionContext::Suppressed;
    }
    let before = &text[..offset.min(text.len())];
    if before.chars().next_back().is_some_and(|ch| {
        !ch.is_ascii() && !ch.is_alphanumeric() && ch != '_' && ch != '$' && !ch.is_whitespace()
    }) {
        return CompletionContext::Suppressed;
    }
    if before.ends_with('@')
        || before.rfind('@').is_some_and(|at| {
            before[at + 1..]
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '_')
                && !before[at + 1..].contains([' ', '\n', ';'])
        })
    {
        return CompletionContext::Annotation;
    }
    if import_specifier_context(before) {
        return CompletionContext::ImportExportSpecifiers;
    }

    // Lex once for the rest of this classification. All frame and operand
    // queries below reuse this token stream, including shortened prefixes.
    let lexed = lex(SourceId(0), before);
    let tokens = lexed.tokens;

    if let Some(before_dot) = dot_receiver_prefix(before) {
        // Spread/ellipsis (`..`, `...`) and decimal points being typed on
        // numeric literals (`2.5`) must not trigger member or lexical
        // completion.
        if before_dot.ends_with('.') || ends_with_number_literal(before_dot) {
            return CompletionContext::Suppressed;
        }
        let qualifier = before_dot.strip_suffix('?').unwrap_or(before_dot);
        if is_type_position(qualifier, &tokens) {
            return CompletionContext::QualifiedTypeName;
        }
        return CompletionContext::MemberAccess;
    }
    let frames = scan_frames(before, &tokens);
    if let Some(frame) = frames.last() {
        if matches!(
            frame.kind,
            FrameKind::ValueParen {
                role: state_machine::ValueParenRole::AnnotationArgs
            }
        ) {
            return CompletionContext::AnnotationArgument;
        }
        match frame.kind {
            FrameKind::Root | FrameKind::Block | FrameKind::NamespaceBody
                if frame.mode == Mode::Value
                    && matches!(
                        frame.state,
                        State::VarBinding
                            | State::ClassHeader
                            | State::InterfaceHeader
                            | State::EnumHeader
                            | State::TypeAliasName
                            | State::NamespaceHeader
                            | State::AnnotationHeader
                            | State::FunctionHeader
                    ) =>
            {
                return CompletionContext::Suppressed;
            }
            FrameKind::Params { .. }
                if matches!(frame.state, State::ParamStart | State::ParamBinding) =>
            {
                return CompletionContext::Suppressed;
            }
            FrameKind::EnumBody
                if matches!(frame.state, State::MemberStart | State::MemberName) =>
            {
                return CompletionContext::Suppressed;
            }
            FrameKind::ClassBody
                if frame.mode == Mode::Value && matches!(frame.state, State::MemberStart) =>
            {
                return CompletionContext::ClassMember;
            }
            FrameKind::InterfaceBody
                if frame.mode == Mode::Value && matches!(frame.state, State::MemberStart) =>
            {
                return CompletionContext::InterfaceMember;
            }
            _ => {}
        }
    }
    let prefix_start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
        .last()
        .map_or(before.len(), |(index, _)| index);
    if is_type_position(&before[..prefix_start], &tokens) {
        return CompletionContext::BareTypePosition;
    }
    if is_expression_operand_position(&before[..prefix_start], &tokens) {
        return CompletionContext::Expression;
    }
    if let Some(frame) = frames.last() {
        match frame.kind {
            FrameKind::Root
                if frame.mode == Mode::Value && matches!(frame.state, State::Normal) =>
            {
                return CompletionContext::TopLevelStatement;
            }
            FrameKind::NamespaceBody
                if frame.mode == Mode::Value && matches!(frame.state, State::Normal) =>
            {
                return CompletionContext::TopLevelStatement;
            }
            FrameKind::Block
                if frame.mode == Mode::Value && matches!(frame.state, State::Normal) =>
            {
                return CompletionContext::BlockStatement;
            }
            _ => {}
        }
    }
    CompletionContext::Lexical
}
