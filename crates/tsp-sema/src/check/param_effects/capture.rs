//! Arrow, generator, and nested-declaration capture scanning.

use tsp_syntax::ast::{
    ArrowBody, ArrowFnExpr, ArrowFnParams, ClassMember, Declaration, GeneratorFnExpr,
    InterfaceMember, NamespaceItem,
};

use super::scan::UsageScanner;

impl UsageScanner<'_> {
    pub(super) fn scan_arrow(&mut self, arrow: &ArrowFnExpr) {
        if let ArrowFnParams::List { params, .. } = &arrow.params {
            for param in params {
                if let Some(default) = &param.default {
                    self.scan_expr(default, true);
                }
            }
        }
        match &arrow.body {
            ArrowBody::Block(block) => self.scan_block(block, true),
            ArrowBody::Expr(expr) => self.scan_expr(expr, true),
        }
    }

    pub(super) fn scan_generator(&mut self, generator: &GeneratorFnExpr) {
        for param in &generator.params {
            if let Some(default) = &param.default {
                self.scan_expr(default, true);
            }
        }
        self.scan_block(&generator.body, true);
    }

    pub(super) fn scan_declaration_capture(&mut self, declaration: &Declaration) {
        match declaration {
            Declaration::Function(function) => {
                for param in &function.params {
                    if let Some(default) = &param.default {
                        self.scan_expr(default, true);
                    }
                }
                if let Some(body) = &function.body {
                    self.scan_block(body, true);
                }
            }
            Declaration::Class(class) => {
                for member in &class.members {
                    match member {
                        ClassMember::Field {
                            default: Some(expr),
                            ..
                        } => self.scan_expr(expr, true),
                        ClassMember::Method {
                            params,
                            body: Some(body),
                            ..
                        }
                        | ClassMember::Constructor {
                            params,
                            body: Some(body),
                            ..
                        } => {
                            for param in params {
                                if let Some(default) = &param.default {
                                    self.scan_expr(default, true);
                                }
                            }
                            self.scan_block(body, true);
                        }
                        ClassMember::Setter {
                            param,
                            body: Some(body),
                            ..
                        } => {
                            if let Some(default) = &param.default {
                                self.scan_expr(default, true);
                            }
                            self.scan_block(body, true);
                        }
                        ClassMember::Getter {
                            body: Some(body), ..
                        } => self.scan_block(body, true),
                        _ => {}
                    }
                }
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    match member {
                        InterfaceMember::Method {
                            params,
                            body: Some(body),
                            ..
                        } => {
                            for param in params {
                                if let Some(default) = &param.default {
                                    self.scan_expr(default, true);
                                }
                            }
                            self.scan_block(body, true);
                        }
                        InterfaceMember::Setter {
                            param,
                            body: Some(body),
                            ..
                        } => {
                            if let Some(default) = &param.default {
                                self.scan_expr(default, true);
                            }
                            self.scan_block(body, true);
                        }
                        InterfaceMember::Getter {
                            body: Some(body), ..
                        } => self.scan_block(body, true),
                        _ => {}
                    }
                }
            }
            Declaration::Macro(macro_decl) => {
                for param in &macro_decl.params {
                    if let Some(default) = &param.default {
                        self.scan_expr(default, true);
                    }
                }
                if let Some(body) = &macro_decl.body {
                    self.scan_block(body, true);
                }
            }
            Declaration::Namespace(namespace) => {
                for item in &namespace.items {
                    if let NamespaceItem::Statement(statement) = item {
                        self.scan_statement(statement, true);
                    }
                }
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.scan_statement(statement, true);
                }
            }
            Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_)
            | Declaration::Effect(_) => {}
        }
    }
}
