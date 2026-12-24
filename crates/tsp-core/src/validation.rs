use crate::annotations::ConstantStrings;
use crate::annotations::{AnnotationSemantics, BuiltinMacro};
use crate::ast::*;
use crate::ast_helpers::{
    collect_binding_names, member_name_key, module_export_name as module_export_name_value,
};
use crate::diagnostic::Diagnostic;
use crate::resolve::type_key;
use crate::span::Span;
use crate::static_module_path::ModuleExpressionStrings;
use std::collections::{HashMap, HashSet};

mod helpers;
mod heritage;
mod match_coverage;
mod members;
mod statements;
mod validator;
mod visitors;

use helpers::*;
use heritage::*;
use match_coverage::*;
use members::*;
use statements::*;
use validator::*;
use visitors::*;

pub(crate) use members::interface_overload_diagnostics;

pub(crate) struct SourceValidation {
    pub(crate) annotation_metadata: crate::annotations::metadata::ModuleAnnotations,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) module_expression_strings: ModuleExpressionStrings,
}

pub(crate) fn validate(source_file: &SourceFile) -> Vec<Diagnostic> {
    // An annotation declaration can depend on compile-time helpers even in an unapplied default.
    if !crate::annotations::default_expression_spans(&source_file.statements).is_empty() {
        let main = std::path::PathBuf::from("source.tsp");
        let files = [(main.clone(), source_file.clone())];
        return crate::compile_time::with_program(
            &files,
            &main,
            Default::default(),
            |context, _| {
                let semantics = AnnotationSemantics::from_source(source_file, None);
                Ok(
                    validate_with_semantics_and_compile_time(
                        source_file,
                        &semantics,
                        Some(context),
                    )
                    .diagnostics,
                )
            },
        )
        .unwrap_or_else(|diagnostics| diagnostics);
    }
    let annotation_validation = crate::annotations::validate(source_file);
    validate_with_annotation_validation(source_file, annotation_validation, None).diagnostics
}

pub(crate) fn validate_with_semantics_and_compile_time(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> SourceValidation {
    let annotation_validation = crate::annotations::validate_with_semantics_and_compile_time(
        source_file,
        semantics,
        compile_time.clone(),
    );
    validate_with_annotation_validation(source_file, annotation_validation, compile_time)
}

fn validate_with_annotation_validation(
    source_file: &SourceFile,
    annotation_validation: crate::annotations::AnnotationValidation,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> SourceValidation {
    let semantics = &annotation_validation.semantics;
    let mut match_enums = HashMap::new();
    collect_match_enums(&source_file.statements, "", &mut match_enums);
    let mut project_type_alias_diagnostics = Vec::new();
    if let Some(compile_time) = compile_time.as_ref() {
        validate_project_type_alias_cycles(compile_time, &mut project_type_alias_diagnostics);
    }
    let mut validator = Validator {
        static_paths: ConstantStrings::new(&source_file.statements, semantics, compile_time),
        semantics: semantics.clone(),
        match_subject_scopes: vec![HashMap::new()],
        match_enums,
        ..Validator::default()
    };
    validator.statements(&source_file.statements, YieldContext::default(), false);
    validator.default_export_limit(&source_file.statements);
    let mut declare_global_diagnostics = Vec::new();
    validate_statement_placement(
        &source_file.statements,
        StatementScope::Module,
        &mut declare_global_diagnostics,
    );
    validate_heritage_declarations(
        &source_file.statements,
        semantics,
        &mut declare_global_diagnostics,
    );
    validate_type_alias_cycles(&source_file.statements, &mut declare_global_diagnostics);
    declare_global_diagnostics.extend(project_type_alias_diagnostics);
    deduplicate_cyclic_alias_diagnostics(&mut declare_global_diagnostics);
    validate_member_conflicts(
        &source_file.statements,
        semantics,
        &mut declare_global_diagnostics,
    );
    let mut diagnostics = validator.diagnostics;
    diagnostics.extend(annotation_validation.diagnostics);
    diagnostics.extend(declare_global_diagnostics);
    SourceValidation {
        annotation_metadata: annotation_validation.metadata,
        diagnostics,
        module_expression_strings: validator.module_expression_strings,
    }
}

pub(crate) fn validate_statement_fragment(statement: &Statement) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.statement(statement, fragment_yield_context(), false);
    let mut diagnostics = validator.diagnostics;
    let statements = std::slice::from_ref(statement);
    validate_statement_placement(statements, StatementScope::Module, &mut diagnostics);
    validate_heritage_declarations(
        statements,
        &AnnotationSemantics::default(),
        &mut diagnostics,
    );
    validate_type_alias_cycles(statements, &mut diagnostics);
    validate_member_conflicts(
        statements,
        &AnnotationSemantics::default(),
        &mut diagnostics,
    );
    diagnostics
}

pub(crate) fn validate_expression_fragment(expression: &Expression) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.expression(expression, fragment_yield_context(), false);
    validator.diagnostics
}

pub(crate) fn validate_pattern_fragment(pattern: &Pattern) -> Vec<Diagnostic> {
    let mut validator = Validator::default();
    validator.pattern(pattern);
    validator.diagnostics
}

pub(crate) fn validate_annotation_fragment(annotation: &Annotation) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    for argument in &annotation.arguments {
        match argument {
            AnnotationArgument::Expression(expression) => {
                validator.expression(expression, YieldContext::default(), false)
            }
            AnnotationArgument::Type(type_node) => validator.type_node(type_node),
            AnnotationArgument::Spread(spread) => {
                validator.expression(&spread.argument, YieldContext::default(), false)
            }
        }
    }
    validator.diagnostics
}

pub(crate) fn validate_parameter_fragment(parameter: &Parameter) -> Vec<Diagnostic> {
    let mut validator = Validator {
        match_subject_scopes: vec![HashMap::new()],
        ..Validator::default()
    };
    validator.parameters(
        std::slice::from_ref(parameter),
        YieldContext::default(),
        false,
    );
    validator.diagnostics
}

fn fragment_yield_context() -> YieldContext {
    YieldContext {
        generator: true,
        match_target: false,
        generator_finally: false,
    }
}
