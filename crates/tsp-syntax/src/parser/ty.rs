//! Type syntax and type precedence (grammar.ebnf 4.7).
//!
//! Precedence runs from `[]` / `[K]` suffixes, then `&`, then `|`, then
//! conditional `extends ... ? ... : ...`. This module also parses type blocks
//! and type-level matches, including their restricted statement sets.

use tsp_diagnostics::Span;

use super::Parser;
use crate::ast::{
    KeywordType, LiteralType, TupleElement, TypeAliasStmt, TypeBlock, TypeBlockItem, TypeKind,
    TypeMatch, TypeMatchArm, TypeMatchArmBody, TypeMatchBlock, TypeMatchBlockItem,
    TypeMatchPattern, TypeNode, TypeQuery, TypeReference,
};
use crate::token::{Keyword, TokenKind};

const INLINE_ARROW_FUNCTION_ERROR: &str = "inline arrow function types are not supported; declare a function-signature interface instead (e.g. `interface Fn { (...): R }`)";

impl Parser<'_> {
    pub(super) fn parse_type(&mut self) -> TypeNode {
        let Some(_guard) = self.enter_nesting() else {
            return self.placeholder_type(self.current().span);
        };
        self.parse_conditional_type()
    }

    fn parse_conditional_type(&mut self) -> TypeNode {
        let check = self.parse_union_type();
        if !self.at_keyword(Keyword::Extends) {
            return check;
        }
        let start = check.span.start;
        self.bump();
        let extends = self.parse_union_type();
        if !self.eat(TokenKind::Question) {
            let span = Span::new(self.source, start, extends.span.end);
            self.error(
                self.current().span,
                "conditional type requires `?` after `extends`",
            );
            return self.placeholder_type(span);
        }
        let true_type = self.parse_type();
        self.expect(TokenKind::Colon, "`:` in conditional type");
        let false_type = self.parse_type();
        let end = self.prev_end().max(false_type.span.end);
        let span = Span::new(self.source, start, end);
        self.type_node(
            TypeKind::Conditional {
                check: Box::new(check),
                extends: Box::new(extends),
                true_type: Box::new(true_type),
                false_type: Box::new(false_type),
            },
            span,
        )
    }

    fn parse_union_type(&mut self) -> TypeNode {
        let start = self.current().span.start;
        let has_leading_pipe = self.eat(TokenKind::Pipe);
        let first = self.parse_intersection_type();
        let mut members = vec![first];
        while self.eat(TokenKind::Pipe) {
            members.push(self.parse_intersection_type());
        }
        if members.len() == 1 && !has_leading_pipe {
            if let Some(member) = members.pop() {
                return member;
            }
        }
        let end = members.last().map_or(start, |member| member.span.end);
        let span = Span::new(self.source, start, end);
        self.type_node(TypeKind::Union(members), span)
    }

    fn parse_intersection_type(&mut self) -> TypeNode {
        let start = self.current().span.start;
        let has_leading_amp = self.eat(TokenKind::Amp);
        let first = self.parse_type_operator();
        let mut members = vec![first];
        while self.eat(TokenKind::Amp) {
            members.push(self.parse_type_operator());
        }
        if members.len() == 1 && !has_leading_amp {
            if let Some(member) = members.pop() {
                return member;
            }
        }
        let end = members.last().map_or(start, |member| member.span.end);
        let span = Span::new(self.source, start, end);
        self.type_node(TypeKind::Intersection(members), span)
    }

    fn parse_type_operator(&mut self) -> TypeNode {
        if self.at_keyword(Keyword::Readonly) && starts_type(self.peek_kind(1)) {
            return self.parse_readonly_type();
        }
        let primary = self.parse_type_primary();
        self.parse_array_index_suffixes(primary)
    }

    /// `ReadonlyType ::= "readonly" ( ArrayType | TupleType )`.
    fn parse_readonly_type(&mut self) -> TypeNode {
        let keyword = self.bump();
        let inner = self.parse_type_primary();
        let inner = self.parse_array_index_suffixes(inner);
        let span = Span::new(self.source, keyword.span.start, inner.span.end);
        if !matches!(inner.kind, TypeKind::Array(_) | TypeKind::Tuple(_)) {
            self.error(
                span,
                "`readonly` type modifier must be applied to an array or tuple type",
            );
        }
        self.type_node(TypeKind::Readonly(Box::new(inner)), span)
    }

    fn parse_array_index_suffixes(&mut self, mut ty: TypeNode) -> TypeNode {
        loop {
            if !self.at(TokenKind::LeftBracket) {
                return ty;
            }
            let start = ty.span.start;
            self.bump();
            if self.eat(TokenKind::RightBracket) {
                let span = Span::new(self.source, start, self.prev_end());
                ty = self.type_node(TypeKind::Array(Box::new(ty)), span);
                continue;
            }
            let index = self.parse_type();
            self.expect(TokenKind::RightBracket, "`]` to close indexed access type");
            let span = Span::new(self.source, start, self.prev_end().max(index.span.end));
            ty = self.type_node(
                TypeKind::IndexedAccess {
                    object: Box::new(ty),
                    index: Box::new(index),
                },
                span,
            );
        }
    }

    fn parse_type_primary(&mut self) -> TypeNode {
        let token = self.current();
        match token.kind {
            TokenKind::LeftBracket => self.parse_tuple_type(),
            TokenKind::LeftParen => {
                if self.looks_like_inline_function_type() {
                    return self.reject_inline_function_type(token.span.start);
                }
                self.parse_parenthesized_type()
            }
            TokenKind::Less if self.looks_like_inline_function_type() => {
                self.reject_inline_function_type(token.span.start)
            }
            TokenKind::At => self.reject_annotated_type(),
            TokenKind::Minus => self.parse_negative_literal_type(),
            TokenKind::IntLiteral => {
                self.bump();
                let literal = LiteralType::Int {
                    negative: false,
                    raw: self.token_text(&token).to_string(),
                    span: token.span,
                };
                self.type_node(TypeKind::Literal(literal), token.span)
            }
            TokenKind::FloatLiteral => {
                self.bump();
                let literal = LiteralType::Float {
                    negative: false,
                    raw: self.token_text(&token).to_string(),
                    span: token.span,
                };
                self.type_node(TypeKind::Literal(literal), token.span)
            }
            TokenKind::StringLiteral => {
                self.bump();
                let literal = LiteralType::String {
                    raw: self.token_text(&token).to_string(),
                    span: token.span,
                };
                self.type_node(TypeKind::Literal(literal), token.span)
            }
            TokenKind::Keyword(keyword) => match keyword {
                Keyword::True | Keyword::False => {
                    self.bump();
                    let value = keyword == Keyword::True;
                    let literal = LiteralType::Boolean {
                        value,
                        span: token.span,
                    };
                    self.type_node(TypeKind::Literal(literal), token.span)
                }
                Keyword::Null => {
                    self.bump();
                    let literal = LiteralType::Null(token.span);
                    self.type_node(TypeKind::Literal(literal), token.span)
                }
                Keyword::Undefined => {
                    self.bump();
                    let literal = LiteralType::Undefined(token.span);
                    self.type_node(TypeKind::Literal(literal), token.span)
                }
                Keyword::Unknown => self.finish_keyword_type(KeywordType::Unknown),
                Keyword::Never => self.finish_keyword_type(KeywordType::Never),
                Keyword::Void => self.finish_keyword_type(KeywordType::Void),
                Keyword::This => self.finish_keyword_type(KeywordType::This),
                Keyword::Typeof => self.parse_type_query(),
                Keyword::Infer => self.parse_infer_type(),
                Keyword::Match if self.looks_like_type_match() => {
                    let type_match = self.parse_type_match();
                    let span = type_match.span;
                    self.type_node(TypeKind::Match(type_match), span)
                }
                _ if !keyword.is_reserved() => self.parse_type_reference_primary(),
                _ => {
                    self.error(token.span, "expected a type");
                    self.placeholder_type(token.span)
                }
            },
            TokenKind::Ident => self.parse_type_reference_primary(),
            _ => {
                self.error(token.span, "expected a type");
                self.placeholder_type(token.span)
            }
        }
    }

    fn finish_keyword_type(&mut self, keyword_type: KeywordType) -> TypeNode {
        let token = self.bump();
        self.type_node(TypeKind::Keyword(keyword_type), token.span)
    }

    fn parse_negative_literal_type(&mut self) -> TypeNode {
        let minus = self.bump();
        let start = minus.span.start;
        match self.current_kind() {
            TokenKind::IntLiteral => {
                let token = self.bump();
                let span = Span::new(self.source, start, token.span.end);
                let literal = LiteralType::Int {
                    negative: true,
                    raw: self.token_text(&token).to_string(),
                    span,
                };
                self.type_node(TypeKind::Literal(literal), span)
            }
            TokenKind::FloatLiteral => {
                let token = self.bump();
                let span = Span::new(self.source, start, token.span.end);
                let literal = LiteralType::Float {
                    negative: true,
                    raw: self.token_text(&token).to_string(),
                    span,
                };
                self.type_node(TypeKind::Literal(literal), span)
            }
            _ => {
                self.error(
                    self.current().span,
                    "expected a numeric literal after `-` in a literal type",
                );
                let span = Span::new(self.source, start, self.prev_end());
                self.placeholder_type(span)
            }
        }
    }

    fn parse_type_query(&mut self) -> TypeNode {
        let keyword = self.bump();
        let start = keyword.span.start;
        if self.at_keyword(Keyword::Import) {
            self.bump();
            self.expect(TokenKind::LeftParen, "`(` after `import` in type query");
            let source = self.parse_string_literal_raw();
            self.expect(TokenKind::RightParen, "`)` to close import type");
            let span = Span::new(self.source, start, self.prev_end());
            return self.type_node(TypeKind::TypeQuery(TypeQuery::Import(source)), span);
        }
        let name = self.parse_qualified_name();
        let end = name.span.end;
        let span = Span::new(self.source, start, end);
        self.type_node(TypeKind::TypeQuery(TypeQuery::QualifiedName(name)), span)
    }

    fn parse_infer_type(&mut self) -> TypeNode {
        let keyword = self.bump();
        let start = keyword.span.start;
        let name = self.expect_identifier("after `infer`");
        let constraint = if self.eat_keyword(Keyword::Extends) {
            Some(Box::new(self.parse_type()))
        } else {
            None
        };
        let end = self.prev_end();
        let span = Span::new(self.source, start, end);
        self.type_node(TypeKind::Infer { name, constraint }, span)
    }

    fn parse_parenthesized_type(&mut self) -> TypeNode {
        let open = self.bump();
        let inner = self.parse_type();
        self.expect(TokenKind::RightParen, "`)` to close parenthesized type");
        let span = Span::new(self.source, open.span.start, self.prev_end());
        self.type_node(TypeKind::Paren(Box::new(inner)), span)
    }

    /// Rejects annotations in type position. Function contracts belong on the
    /// declaration head of a function-signature interface.
    fn reject_annotated_type(&mut self) -> TypeNode {
        let start = self.current().span.start;
        let _ = self.parse_annotations();
        if self.looks_like_inline_function_type() {
            return self.reject_inline_function_type(start);
        }
        let span = Span::new(self.source, start, self.prev_end().max(start));
        self.error(
            span,
            "annotations are not supported in type position; declare a function-signature interface instead",
        );
        self.placeholder_type(span)
    }

    /// Whether the cursor starts `TypeParameters? ParameterList => Type`.
    fn looks_like_inline_function_type(&mut self) -> bool {
        let checkpoint = self.checkpoint();
        if self.at(TokenKind::Less) {
            self.parse_type_parameters();
        }
        if !self.at(TokenKind::LeftParen) {
            self.restore(checkpoint);
            return false;
        }
        self.parse_parameter_list();
        let is_function_type = self.at(TokenKind::Arrow);
        self.restore(checkpoint);
        is_function_type
    }

    /// Reports the unsupported inline arrow type and consumes its complete
    /// syntax so the surrounding declaration can continue parsing.
    fn reject_inline_function_type(&mut self, start: u32) -> TypeNode {
        if self.at(TokenKind::Less) {
            self.parse_type_parameters();
        }
        if self.at(TokenKind::LeftParen) {
            self.parse_parameter_list();
        }
        if self.eat(TokenKind::Arrow) {
            let _ = self.parse_type();
        }
        let end = self.prev_end().max(start);
        let span = Span::new(self.source, start, end);
        self.error(span, INLINE_ARROW_FUNCTION_ERROR);
        self.placeholder_type(span)
    }

    fn parse_tuple_type(&mut self) -> TypeNode {
        let open = self.bump();
        let mut elements = Vec::new();
        if self.eat(TokenKind::RightBracket) {
            let span = Span::new(self.source, open.span.start, self.prev_end());
            return self.type_node(TypeKind::Tuple(elements), span);
        }
        loop {
            if self.at_eof() {
                self.error(self.current().span, "expected `]` to close tuple type");
                break;
            }
            let before = (self.pos, self.pending_gt);
            let element = self.parse_tuple_element();
            elements.push(element);
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                if self.at_eof() {
                    self.error(self.current().span, "expected `]` to close tuple type");
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBracket) {
                self.bump();
                break;
            }
            self.error(self.current().span, "expected `,` or `]` in tuple type");
            if (self.pos, self.pending_gt) == before {
                self.bump();
            }
            while !self.at(TokenKind::Comma) && !self.at(TokenKind::RightBracket) && !self.at_eof()
            {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBracket) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBracket) {
                self.bump();
            }
            break;
        }
        let span = Span::new(self.source, open.span.start, self.prev_end());
        self.type_node(TypeKind::Tuple(elements), span)
    }

    fn parse_tuple_element(&mut self) -> TupleElement {
        let start = self.current().span.start;
        let is_rest = self.eat(TokenKind::Ellipsis);
        let label = if self.at_identifier() && self.peek_kind(1) == TokenKind::Colon {
            let label = self.parse_identifier();
            self.bump();
            label
        } else {
            None
        };
        let ty = self.parse_type();
        let end = self.prev_end().max(ty.span.end);
        TupleElement {
            is_rest,
            label,
            ty,
            span: Span::new(self.source, start, end),
        }
    }

    pub(super) fn parse_type_reference(&mut self) -> TypeReference {
        let start = self.current().span.start;
        let name = self.parse_qualified_name();
        let (type_args, effect_args) = if self.at(TokenKind::Less) {
            self.parse_type_arguments_with_effects()
        } else {
            (Vec::new(), Vec::new())
        };
        let end = self.prev_end().max(start);
        TypeReference {
            name,
            type_args,
            effect_args,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_type_reference_primary(&mut self) -> TypeNode {
        let reference = self.parse_type_reference();
        let span = reference.span;
        self.type_node(TypeKind::Reference(reference), span)
    }

    /// Parses `<...>` type arguments, splitting data arguments from the
    /// escaping effect row introduced by a contextual `with`.
    pub(super) fn parse_type_arguments_with_effects(&mut self) -> (Vec<TypeNode>, Vec<TypeNode>) {
        let mut args = Vec::new();
        let mut effect_args = Vec::new();
        if !self.eat(TokenKind::Less) {
            return (args, effect_args);
        }
        if self.at_gt() {
            let span = self.current().span;
            self.error(span, "type argument list cannot be empty");
            self.consume_gt();
            return (args, effect_args);
        }
        let mut in_effects = false;
        if self.at_contextual_with() {
            self.bump();
            in_effects = true;
            if self.at_gt() {
                self.error(self.current().span, "expected a type after `with`");
                self.consume_gt();
                return (args, effect_args);
            }
        }
        loop {
            if self.at_eof() {
                self.error(self.current().span, "expected `>` to close type arguments");
                break;
            }
            if in_effects {
                effect_args.push(self.parse_type());
            } else {
                let before = (self.pos, self.pending_gt);
                args.push(self.parse_type());
                if self.at_contextual_with() {
                    self.bump();
                    in_effects = true;
                    if self.at_gt() {
                        self.error(self.current().span, "expected a type after `with`");
                        self.consume_gt();
                        break;
                    }
                    continue;
                }
                let _ = before;
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                if !in_effects && self.at_contextual_with() {
                    self.bump();
                    in_effects = true;
                    if self.at_gt() {
                        self.error(self.current().span, "expected a type after `with`");
                        self.consume_gt();
                        break;
                    }
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
                break;
            }
            self.error(self.current().span, "expected `,` or `>` in type arguments");
            let before = (self.pos, self.pending_gt);
            while !self.at_gt()
                && !self.at(TokenKind::Comma)
                && !self.at_eof()
                && !self.at(TokenKind::RightBrace)
                && !self.at(TokenKind::RightParen)
                && !self.at(TokenKind::Semicolon)
            {
                self.bump();
            }
            if (self.pos, self.pending_gt) == before {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at_gt() {
                    self.report_trailing_comma(comma.span);
                    self.consume_gt();
                    break;
                }
                continue;
            }
            if self.at_gt() {
                self.consume_gt();
            }
            break;
        }
        (args, effect_args)
    }

    // ------------------------------------------------------------------
    // Type-level match and type blocks
    // ------------------------------------------------------------------

    fn looks_like_type_match(&self) -> bool {
        self.at_keyword(Keyword::Match)
            && self.peek_kind(1) == TokenKind::LeftParen
            && self.paren_group_followed_by_brace(1)
    }

    pub(super) fn paren_group_followed_by_brace(&self, lparen_index: usize) -> bool {
        let mut depth = 0usize;
        let mut index = lparen_index;
        loop {
            let token = self.peek_token(index);
            match token.kind {
                TokenKind::LeftParen => depth += 1,
                TokenKind::RightParen => {
                    depth -= 1;
                    if depth == 0 {
                        return self.peek_kind(index + 1) == TokenKind::LeftBrace;
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
            if index > self.tokens.len() + 2 {
                return false;
            }
        }
    }

    fn parse_type_match(&mut self) -> TypeMatch {
        let keyword = self.bump();
        let start = keyword.span.start;
        self.expect(TokenKind::LeftParen, "`(` after `match`");
        let scrutinee = self.parse_type();
        self.expect(TokenKind::RightParen, "`)` after type match scrutinee");
        let mut arms = Vec::new();
        if self.expect(TokenKind::LeftBrace, "`{` to start type match") {
            arms = self.parse_type_match_arms();
        }
        let end = self.prev_end().max(start);
        TypeMatch {
            scrutinee: Box::new(scrutinee),
            arms,
            span: Span::new(self.source, start, end),
        }
    }

    fn parse_type_match_arms(&mut self) -> Vec<TypeMatchArm> {
        let mut arms = Vec::new();
        loop {
            if self.at(TokenKind::RightBrace) {
                self.bump();
                break;
            }
            if self.at_eof() {
                self.error(self.current().span, "expected `}` to close type match");
                break;
            }
            let before = (self.pos, self.pending_gt);
            let arm_start = self.current().span.start;
            let pattern = if self.at_identifier() && self.current_ident_text() == Some("_") {
                let token = self.bump();
                TypeMatchPattern::Wildcard(token.span)
            } else {
                TypeMatchPattern::Type(self.parse_type())
            };
            self.expect(TokenKind::Arrow, "`=>` in type match arm");
            let body = if self.at(TokenKind::LeftBrace) {
                TypeMatchArmBody::Block(self.parse_type_match_block())
            } else {
                TypeMatchArmBody::Type(self.parse_type())
            };
            let arm_end = self.prev_end().max(arm_start);
            arms.push(TypeMatchArm {
                pattern,
                body,
                span: Span::new(self.source, arm_start, arm_end),
            });
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBrace) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBrace) {
                self.bump();
                break;
            }
            self.error(self.current().span, "expected `,` or `}` in type match");
            if (self.pos, self.pending_gt) == before {
                self.bump();
            }
            while !self.at(TokenKind::Comma) && !self.at(TokenKind::RightBrace) && !self.at_eof() {
                self.bump();
            }
            if self.at(TokenKind::Comma) {
                let comma = self.bump();
                if self.at(TokenKind::RightBrace) {
                    self.report_trailing_comma(comma.span);
                    self.bump();
                    break;
                }
                continue;
            }
            if self.at(TokenKind::RightBrace) {
                self.bump();
            }
            break;
        }
        arms
    }

    fn parse_type_match_block(&mut self) -> TypeMatchBlock {
        let open = self.bump();
        let mut items = Vec::new();
        let mut tail = None;
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            if self.at_keyword(Keyword::Export) {
                let token = self.bump();
                self.error(token.span, "`export` is not allowed inside a type block");
            }
            if self.at_keyword(Keyword::Return) {
                let statement = self.parse_type_return_statement();
                items.push(TypeMatchBlockItem::Return(statement));
            } else if self.at_keyword(Keyword::Match) && self.looks_like_type_match() {
                let type_match = self.parse_type_match();
                items.push(TypeMatchBlockItem::Match(type_match));
            } else if self.at_keyword(Keyword::Yield) {
                items.push(self.parse_yield_type_statement());
            } else if self.at_keyword(Keyword::Type) && self.at_type_alias_statement() {
                let statement = self.parse_type_alias_statement();
                items.push(TypeMatchBlockItem::TypeAlias(statement));
            } else if starts_type(self.current_kind()) {
                if tail.is_some() {
                    self.error(
                        self.current().span,
                        "a type match block may only have one trailing type",
                    );
                }
                let ty = self.parse_type();
                if tail.is_none() {
                    tail = Some(Box::new(ty));
                }
                if self.at(TokenKind::RightBrace) {
                    break;
                }
                self.error(
                    self.current().span,
                    "expected `}` after the trailing type of a type match block",
                );
                while !self.at(TokenKind::RightBrace) && !self.at_eof() {
                    self.bump();
                }
                break;
            } else {
                self.report_block_item_error();
                self.recover_to_statement();
            }
            if (self.pos, self.pending_gt) == before
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
            {
                self.bump();
            }
        }
        self.expect(TokenKind::RightBrace, "`}` to close type match block");
        let span = Span::new(self.source, open.span.start, self.prev_end());
        TypeMatchBlock { items, tail, span }
    }

    fn parse_yield_type_statement(&mut self) -> TypeMatchBlockItem {
        let keyword = self.bump();
        let start = keyword.span.start;
        let ty = if self.at_asi_operand_end() {
            self.error(
                keyword.span,
                "expected a type after `yield` in a type match block",
            );
            self.placeholder_type(keyword.span)
        } else {
            self.parse_type()
        };
        let end = self.prev_end().max(start);
        self.expect_eos();
        let span = Span::new(self.source, start, self.prev_end().max(end));
        TypeMatchBlockItem::Yield { ty, span }
    }

    /// `TypeBlock ::= "{" TypeBlockItem* "}"`.
    pub(super) fn parse_type_block(&mut self) -> TypeBlock {
        let open = self.current();
        if !self.expect(TokenKind::LeftBrace, "`{` to start type block") {
            return TypeBlock {
                items: Vec::new(),
                span: Span::new(self.source, open.span.start, open.span.end),
            };
        }
        let mut items = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at_eof() {
            let before = (self.pos, self.pending_gt);
            if self.at_keyword(Keyword::Export) {
                let token = self.bump();
                self.error(token.span, "`export` is not allowed inside a type block");
            }
            if self.at_keyword(Keyword::Return) {
                let statement = self.parse_type_return_statement();
                items.push(TypeBlockItem::Return(statement));
            } else if self.at_keyword(Keyword::Match) && self.looks_like_type_match() {
                let type_match = self.parse_type_match();
                items.push(TypeBlockItem::Match(type_match));
            } else if self.at_keyword(Keyword::Type) && self.at_type_alias_statement() {
                let statement = self.parse_type_alias_statement();
                items.push(TypeBlockItem::TypeAlias(statement));
            } else if self.at_keyword(Keyword::If) || self.at_keyword(Keyword::Else) {
                let token = self.current();
                self.error(
                    token.span,
                    "`if`/`else` statements are not allowed in a type block",
                );
                self.bump();
                if self.at(TokenKind::LeftParen) {
                    self.skip_balanced_parens();
                }
                if self.at(TokenKind::LeftBrace) {
                    self.skip_balanced_braces();
                }
            } else if self.at(TokenKind::LeftBrace) {
                let token = self.current();
                self.error(token.span, "nested type blocks are not allowed");
                self.skip_balanced_braces();
            } else {
                self.report_block_item_error();
                self.recover_to_statement();
            }
            if (self.pos, self.pending_gt) == before
                && !self.at(TokenKind::RightBrace)
                && !self.at_eof()
            {
                self.bump();
            }
        }
        self.expect(TokenKind::RightBrace, "`}` to close type block");
        let span = Span::new(
            self.source,
            open.span.start,
            self.prev_end().max(open.span.end),
        );
        TypeBlock { items, span }
    }

    fn report_block_item_error(&mut self) {
        let span = self.current().span;
        self.error(
            span,
            "only type statements, `return`, and `match` are allowed in a type block",
        );
    }

    fn at_type_alias_statement(&mut self) -> bool {
        if !self.at_keyword(Keyword::Type) {
            return false;
        }
        let checkpoint = self.checkpoint();
        self.bump();
        let matches = if self.at_identifier() {
            self.bump();
            self.parse_type_parameters();
            self.at(TokenKind::Assign)
        } else {
            false
        };
        self.restore(checkpoint);
        matches
    }

    fn parse_type_alias_statement(&mut self) -> TypeAliasStmt {
        let keyword = self.bump();
        let start = keyword.span.start;
        let name = self.expect_identifier("after `type`");
        let type_params = self.parse_type_parameters();
        self.expect(TokenKind::Assign, "`=` in type statement");
        let ty = self.parse_type();
        let end = self.prev_end().max(ty.span.end);
        self.expect_eos();
        let span = Span::new(self.source, start, self.prev_end().max(end));
        TypeAliasStmt {
            is_export: false,
            name,
            type_params,
            ty,
            span,
        }
    }
}

/// Whether `kind` can begin a `TypeNode` (including leading `|` / `&`).
pub(super) fn starts_type(kind: TokenKind) -> bool {
    match kind {
        TokenKind::Ident
        | TokenKind::At
        | TokenKind::LeftParen
        | TokenKind::LeftBracket
        | TokenKind::Minus
        | TokenKind::IntLiteral
        | TokenKind::FloatLiteral
        | TokenKind::StringLiteral
        | TokenKind::Pipe
        | TokenKind::Amp => true,
        TokenKind::Keyword(keyword) => {
            !keyword.is_reserved()
                || matches!(
                    keyword,
                    Keyword::Unknown
                        | Keyword::Never
                        | Keyword::Void
                        | Keyword::This
                        | Keyword::Typeof
                        | Keyword::Infer
                        | Keyword::True
                        | Keyword::False
                        | Keyword::Null
                        | Keyword::Undefined
                )
        }
        _ => false,
    }
}
