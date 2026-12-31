//! Declaration and program assembly for the standalone backend.
//!
//! Emits the native structs, forward declarations, function definitions,
//! module initializers, and `main`, and selects only the prelude fragments the
//! program actually needs.

use std::collections::HashMap;

use tsp_ir::{ClassId, CoreClass, CoreFunction, CoreProgram, GlobalId, ModuleInitItem};

use super::super::c_ident;
use super::super::scalar::{
    collect_locals_expr, collect_locals_function, collect_locals_stmt, LocalsMode,
};
use super::body::BodyEmitter;
use super::prelude;
use super::types::{Owners, Signature, Solution, ValueKind};

pub(crate) fn c_return_type(kind: ValueKind) -> Option<String> {
    match kind {
        ValueKind::Void => Some("void".to_string()),
        _ => kind.c_type(),
    }
}

pub(crate) fn function_name(function: &CoreFunction) -> String {
    format!(
        "tsp_sa_fn_{}_{}",
        function.id.0,
        c_ident(&function.mangled_name)
    )
}

pub(crate) fn constructor_name(class: ClassId) -> String {
    format!("tsp_sa_ctor_{}", class.0)
}

pub(crate) fn method_name(function: &CoreFunction) -> String {
    format!(
        "tsp_sa_method_{}_{}",
        function.id.0,
        c_ident(&function.mangled_name)
    )
}

pub(crate) fn emitted_function_name(
    function: &CoreFunction,
    owner: Option<ClassId>,
    is_constructor: bool,
) -> String {
    if is_constructor {
        if let Some(class) = owner {
            return constructor_name(class);
        }
    }
    if owner.is_some() {
        method_name(function)
    } else {
        function_name(function)
    }
}

pub(crate) fn global_name(global: GlobalId) -> String {
    format!("tsp_sa_global_{}", global.0)
}

/// Emits the complete standalone translation unit.
///
/// Returns the generated C11 source together with whether it calls into
/// `libm`, which the driver uses to decide whether to link `-lm`.
pub(crate) fn emit_c_program(
    program: &CoreProgram,
    plan: &tsp_ir::BackendPlan,
    owners: &Owners,
    solution: &Solution,
) -> Option<(String, bool)> {
    let uses_arrays = solution_uses_arrays(solution);
    let uses_alloc = !program.classes.is_empty() || uses_arrays;
    let mut declarations = String::new();
    let mut definitions = String::new();
    let mut uses_math = false;

    for class in &program.classes {
        declarations.push_str(&format!("typedef struct TspClass_{} {{\n", class.id.0));
        if class.fields.is_empty() {
            declarations.push_str("  uint8_t _dummy;\n");
        } else {
            let info = solution.classes.get(&class.id)?;
            for (index, field) in info.fields.iter().enumerate() {
                declarations.push_str(&format!("  {} f{};\n", field.kind.c_type()?, index));
            }
        }
        declarations.push_str(&format!("}} TspClass_{};\n\n", class.id.0));
    }

    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        let signature = solution.signatures.get(&function.id)?;
        let owner = owners.owner.get(&function.id).copied();
        let is_constructor = owner.is_some_and(|class| {
            program
                .class(class)
                .is_some_and(|class| class.constructors.contains(&function.id))
        });
        declarations.push_str(&forward_declaration(
            function,
            signature,
            owner,
            is_constructor,
        )?);
    }
    // Classes without an explicit constructor still need one native factory.
    for class in &program.classes {
        if class.constructors.is_empty() {
            declarations.push_str(&format!(
                "static TspClass_{} *{}(void);\n",
                class.id.0,
                constructor_name(class.id)
            ));
        }
    }
    for &index in &plan.module_order {
        declarations.push_str(&format!("static void tsp_sa_module_{index}(void);\n"));
    }
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        let signature = solution.signatures.get(&function.id)?;
        let owner = owners.owner.get(&function.id).copied();
        let is_constructor = owner.is_some_and(|class| {
            program
                .class(class)
                .is_some_and(|class| class.constructors.contains(&function.id))
        });
        let (code, math) = if is_constructor {
            emit_constructor(function, signature, owner?, solution, program)?
        } else if let Some(class) = owner {
            emit_method(function, signature, class, program, solution)?
        } else {
            emit_plain_function(function, signature, program, solution)?
        };
        uses_math |= math;
        definitions.push_str(&code);
        definitions.push('\n');
    }
    for class in &program.classes {
        if class.constructors.is_empty() {
            let (code, math) = emit_implicit_constructor(class, program, solution)?;
            uses_math |= math;
            definitions.push_str(&code);
            definitions.push('\n');
        }
    }

    for &index in &plan.module_order {
        let module_plan = plan.module(index)?;
        let mut raw_locals = HashMap::new();
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { global, .. } => {
                    let init = program.global(*global)?.init.as_ref()?;
                    collect_locals_expr(init, &mut raw_locals, LocalsMode::Standalone).ok()?;
                }
                ModuleInitItem::Stmt { stmt, .. } => {
                    collect_locals_stmt(stmt, &mut raw_locals, LocalsMode::Standalone).ok()?;
                }
                ModuleInitItem::Class { .. } => return None,
            }
        }
        let locals = raw_locals
            .into_iter()
            .map(|(local, ty)| Some((local, *solution.types.get(&ty)?)))
            .collect::<Option<HashMap<_, _>>>()?;
        let mut body = BodyEmitter::new(solution, program, locals, ValueKind::Void, None, false);
        for item in &module_plan.init_items {
            match item {
                ModuleInitItem::Global { global, .. } => {
                    let global = program.global(*global)?;
                    let init = global.init.as_ref()?;
                    let kind = body.expr_kind(init)?;
                    let temp = body.alloc_temp(kind)?;
                    body.emit_expr(init, Some(&temp))?;
                    body.line(&format!("{} = {temp};", global_name(global.id)));
                }
                ModuleInitItem::Stmt { stmt, .. } => body.emit_stmt(stmt)?,
                ModuleInitItem::Class { .. } => return None,
            }
        }
        uses_math |= body.uses_math;
        definitions.push_str(&body.finish_function(
            &format!("tsp_sa_module_{index}"),
            &[],
            &Signature {
                params: Vec::new(),
                result: ValueKind::Void,
            },
            false,
        )?);
        definitions.push('\n');
    }
    let mut code = prelude::prelude(uses_alloc, uses_arrays);
    code.push_str("\n/* ---- generated declarations ---- */\n");
    code.push_str(&declarations);
    for global in &program.globals {
        let kind = *solution.globals.get(&global.id)?;
        code.push_str(&format!(
            "static {} {} = {};\n",
            kind.c_type()?,
            global_name(global.id),
            kind.zero()?
        ));
    }
    code.push_str("\n/* ---- generated functions ---- */\n");
    code.push_str(&definitions);
    code.push_str("\n/* ---- program entry ---- */\n");
    code.push_str("int main(void) {\n");
    code.push_str("#ifdef _WIN32\n");
    code.push_str("  _setmode(_fileno(stdout), _O_BINARY);\n");
    code.push_str("  _setmode(_fileno(stderr), _O_BINARY);\n");
    code.push_str("#endif\n");
    for function in program
        .functions
        .iter()
        .filter(|function| !function.is_macro)
    {
        let owner = owners.owner.get(&function.id).copied();
        let is_constructor = owner.is_some_and(|class| {
            program
                .class(class)
                .is_some_and(|class| class.constructors.contains(&function.id))
        });
        code.push_str(&format!(
            "  (void)&{};\n",
            emitted_function_name(function, owner, is_constructor)
        ));
    }
    for class in &program.classes {
        if class.constructors.is_empty() {
            code.push_str(&format!("  (void)&{};\n", constructor_name(class.id)));
        }
    }
    for global in &program.globals {
        code.push_str(&format!("  (void)&{};\n", global_name(global.id)));
    }
    for &index in &plan.module_order {
        code.push_str(&format!("  tsp_sa_module_{index}();\n"));
    }
    if uses_alloc {
        code.push_str("  tsp_sa_free_all();\n");
    }
    code.push_str("  return 0;\n}\n");
    Some((code, uses_math))
}

/// Whether the inferred solution contains an array anywhere.
///
/// The array fragment of the prelude depends on the allocation fragment, so a
/// program without any array type (and without classes) receives neither.
pub(crate) fn solution_uses_arrays(solution: &Solution) -> bool {
    let is_array = |kind: &ValueKind| matches!(kind, ValueKind::Array(_));
    solution.types.values().any(is_array)
        || solution.globals.values().any(is_array)
        || solution
            .signatures
            .values()
            .any(|signature| is_array(&signature.result) || signature.params.iter().any(is_array))
}

pub(crate) fn forward_declaration(
    function: &CoreFunction,
    signature: &Signature,
    owner: Option<ClassId>,
    is_constructor: bool,
) -> Option<String> {
    let params = signature
        .params
        .iter()
        .zip(&function.params)
        .map(|(kind, param)| Some(format!("{} v{}", kind.c_type()?, param.local.0)))
        .collect::<Option<Vec<_>>>()?
        .join(", ");
    if is_constructor {
        let class = owner?;
        let params = if params.is_empty() {
            "void".to_string()
        } else {
            params
        };
        return Some(format!(
            "static TspClass_{} *{}({});\n",
            class.0,
            constructor_name(class),
            params
        ));
    }
    let mut params = params;
    if owner.is_some() {
        let class = owner?;
        params = if params.is_empty() {
            format!("TspClass_{} *self", class.0)
        } else {
            format!("TspClass_{} *self, {params}", class.0)
        };
    } else if params.is_empty() {
        params = "void".to_string();
    }
    Some(format!(
        "static {} {}({});\n",
        c_return_type(signature.result)?,
        if owner.is_some() {
            method_name(function)
        } else {
            function_name(function)
        },
        params
    ))
}

pub(crate) fn emit_plain_function(
    function: &CoreFunction,
    signature: &Signature,
    program: &CoreProgram,
    solution: &Solution,
) -> Option<(String, bool)> {
    let mut raw_locals = function
        .params
        .iter()
        .map(|param| (param.local, param.ty))
        .collect::<HashMap<_, _>>();
    collect_locals_function(function, &mut raw_locals, LocalsMode::Standalone).ok()?;
    let locals = raw_locals
        .into_iter()
        .map(|(local, ty)| Some((local, *solution.types.get(&ty)?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let mut body = BodyEmitter::new(solution, program, locals, signature.result, None, false);
    body.emit_stmts(&function.body)?;
    match signature.result {
        ValueKind::Void => body.line("return;"),
        ValueKind::Undefined => body.line("return UINT8_C(0);"),
        _ => body.line("tsp_sa_trap(\"missing return value\");"),
    }
    let uses_math = body.uses_math;
    Some((
        body.finish_function(&function_name(function), &function.params, signature, false)?,
        uses_math,
    ))
}

pub(crate) fn emit_method(
    function: &CoreFunction,
    signature: &Signature,
    class: ClassId,
    program: &CoreProgram,
    solution: &Solution,
) -> Option<(String, bool)> {
    let mut raw_locals = function
        .params
        .iter()
        .map(|param| (param.local, param.ty))
        .collect::<HashMap<_, _>>();
    collect_locals_function(function, &mut raw_locals, LocalsMode::Standalone).ok()?;
    let locals = raw_locals
        .into_iter()
        .map(|(local, ty)| Some((local, *solution.types.get(&ty)?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let mut body = BodyEmitter::new(
        solution,
        program,
        locals,
        signature.result,
        Some(class),
        false,
    );
    body.emit_stmts(&function.body)?;
    match signature.result {
        ValueKind::Void => body.line("return;"),
        ValueKind::Undefined => body.line("return UINT8_C(0);"),
        _ => body.line("tsp_sa_trap(\"missing return value\");"),
    }
    let uses_math = body.uses_math;
    Some((
        body.finish_function(&method_name(function), &function.params, signature, true)?,
        uses_math,
    ))
}

pub(crate) fn emit_constructor(
    function: &CoreFunction,
    signature: &Signature,
    class: ClassId,
    solution: &Solution,
    program: &CoreProgram,
) -> Option<(String, bool)> {
    let mut raw_locals = function
        .params
        .iter()
        .map(|param| (param.local, param.ty))
        .collect::<HashMap<_, _>>();
    collect_locals_function(function, &mut raw_locals, LocalsMode::Standalone).ok()?;
    let locals = raw_locals
        .into_iter()
        .map(|(local, ty)| Some((local, *solution.types.get(&ty)?)))
        .collect::<Option<HashMap<_, _>>>()?;
    let mut body = BodyEmitter::new(
        solution,
        program,
        locals,
        signature.result,
        Some(class),
        true,
    );
    body.line(&format!(
        "TspClass_{0} *self = (TspClass_{0} *)tsp_sa_alloc(sizeof(*self));",
        class.0
    ));
    body.line("memset(self, 0, sizeof(*self));");
    initialize_fields(&mut body, class)?;
    body.emit_stmts(&function.body)?;
    body.line("return self;");
    let uses_math = body.uses_math;
    Some((
        body.finish_constructor(&constructor_name(class), &function.params)?,
        uses_math,
    ))
}

pub(crate) fn emit_implicit_constructor(
    class: &CoreClass,
    program: &CoreProgram,
    solution: &Solution,
) -> Option<(String, bool)> {
    let mut body = BodyEmitter::new(
        solution,
        program,
        HashMap::new(),
        ValueKind::Class(class.id),
        Some(class.id),
        true,
    );
    body.line(&format!(
        "TspClass_{0} *self = (TspClass_{0} *)tsp_sa_alloc(sizeof(*self));",
        class.id.0
    ));
    body.line("memset(self, 0, sizeof(*self));");
    initialize_fields(&mut body, class.id)?;
    body.line("return self;");
    let uses_math = body.uses_math;
    Some((
        body.finish_constructor(&constructor_name(class.id), &[])?,
        uses_math,
    ))
}

pub(crate) fn initialize_fields(body: &mut BodyEmitter<'_>, class: ClassId) -> Option<()> {
    let info = body.solution.classes.get(&class)?;
    let fields = info.fields.clone();
    let core_class = body.program.class(class)?;
    for (index, field) in fields.iter().enumerate() {
        if let Some(default) = core_class
            .fields
            .get(index)
            .and_then(|field| field.default.as_ref())
        {
            body.emit_expr(default, Some(&format!("self->f{index}")))?;
        } else {
            body.line(&format!("self->f{index} = {};", field.kind.zero()?));
        }
    }
    Some(())
}
