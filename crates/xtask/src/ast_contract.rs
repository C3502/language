use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;

const SOURCE_REL: &str = "stdlib/std/ast.d.tsp";
const MANIFEST_REL: &str = "crates/tsp-macro/src/macro_ast/contract_manifest.json";
const BASE_METHODS: &[&str] = &["getSourcePosition", "clone", "toString"];

const IMPLEMENTED_MEMBERS: &[(&str, &[&str])] = &[
    ("Identifier", &["getName", "setName"]),
    ("ReadonlyIdentifier", &["getName"]),
    (
        "ClassDeclaration",
        &[
            "annotations",
            "getExtends",
            "getIdentifier",
            "implements",
            "isAbstract",
            "isDefaultExport",
            "isExported",
            "members",
            "setExtends",
            "setIdentifier",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyClassDeclaration",
        &[
            "annotations",
            "getExtends",
            "getIdentifier",
            "implements",
            "isAbstract",
            "isDefaultExport",
            "isExported",
            "members",
            "typeParameters",
        ],
    ),
    (
        "InterfaceDeclaration",
        &[
            "annotations",
            "extends",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "members",
            "setIdentifier",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyInterfaceDeclaration",
        &[
            "annotations",
            "extends",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "members",
            "typeParameters",
        ],
    ),
    (
        "EnumDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "isTagged",
            "members",
            "setIdentifier",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyEnumDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "isTagged",
            "members",
            "typeParameters",
        ],
    ),
    (
        "EnumMember",
        &[
            "getIdentifier",
            "getInitializer",
            "parameters",
            "setIdentifier",
            "setInitializer",
        ],
    ),
    (
        "ReadonlyEnumMember",
        &["getIdentifier", "getInitializer", "parameters"],
    ),
    ("Declaration", &["isDefaultExport", "isExported"]),
    ("ReadonlyDeclaration", &["isDefaultExport", "isExported"]),
    (
        "TypeDeclaration",
        &[
            "getBody",
            "getBound",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "setBody",
            "setBound",
            "setIdentifier",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyTypeDeclaration",
        &[
            "getBody",
            "getBound",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "typeParameters",
        ],
    ),
    (
        "FunctionDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isDefaultExport",
            "isExported",
            "isGenerator",
            "parameters",
            "setBody",
            "setIdentifier",
            "setReturnType",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ReadonlyFunctionDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isDefaultExport",
            "isExported",
            "isGenerator",
            "parameters",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "NamespaceDeclaration",
        &[
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "setIdentifier",
            "statements",
        ],
    ),
    (
        "ReadonlyNamespaceDeclaration",
        &[
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "statements",
        ],
    ),
    (
        "AnnotationDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "parameters",
            "setIdentifier",
        ],
    ),
    (
        "ReadonlyAnnotationDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "parameters",
        ],
    ),
    (
        "MacroDeclaration",
        &[
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isDefaultExport",
            "isExported",
            "parameters",
            "setBody",
            "setIdentifier",
            "setReturnType",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyMacroDeclaration",
        &[
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isDefaultExport",
            "isExported",
            "parameters",
            "typeParameters",
        ],
    ),
    (
        "DeclareGlobalDeclaration",
        &["isDefaultExport", "isExported", "statements"],
    ),
    (
        "ReadonlyDeclareGlobalDeclaration",
        &["isDefaultExport", "isExported", "statements"],
    ),
    (
        "ImportDeclaration",
        &[
            "annotations",
            "getDefaultImport",
            "getFrom",
            "getNamespaceImport",
            "isDefaultExport",
            "isExported",
            "isTypeOnly",
            "setDefaultImport",
            "setFrom",
            "setNamespaceImport",
            "specifiers",
        ],
    ),
    (
        "ReadonlyImportDeclaration",
        &[
            "annotations",
            "getDefaultImport",
            "getFrom",
            "getNamespaceImport",
            "isDefaultExport",
            "isExported",
            "isTypeOnly",
            "specifiers",
        ],
    ),
    (
        "ImportSpecifier",
        &[
            "getImported",
            "getLocal",
            "isTypeOnly",
            "setImported",
            "setLocal",
        ],
    ),
    (
        "ReadonlyImportSpecifier",
        &["getImported", "getLocal", "isTypeOnly"],
    ),
    (
        "ExportDeclaration",
        &[
            "getFrom",
            "getNamespaceExport",
            "isAllExport",
            "isDefaultExport",
            "isExported",
            "isTypeOnly",
            "setFrom",
            "setNamespaceExport",
            "specifiers",
        ],
    ),
    (
        "ReadonlyExportDeclaration",
        &[
            "getFrom",
            "getNamespaceExport",
            "isAllExport",
            "isDefaultExport",
            "isExported",
            "isTypeOnly",
            "specifiers",
        ],
    ),
    (
        "ExportSpecifier",
        &[
            "getExported",
            "getLocal",
            "isTypeOnly",
            "setExported",
            "setLocal",
        ],
    ),
    (
        "ReadonlyExportSpecifier",
        &["getExported", "getLocal", "isTypeOnly"],
    ),
    (
        "ExportDefaultDeclaration",
        &[
            "getExpression",
            "isDefaultExport",
            "isExported",
            "setExpression",
        ],
    ),
    (
        "ReadonlyExportDefaultDeclaration",
        &["getExpression", "isDefaultExport", "isExported"],
    ),
    ("IntLiteral", &["getValue", "setValue"]),
    ("ReadonlyIntLiteral", &["getValue"]),
    ("StringLiteral", &["getValue", "setValue"]),
    ("ReadonlyStringLiteral", &["getValue"]),
    ("BooleanLiteral", &["getValue", "setValue"]),
    ("ReadonlyBooleanLiteral", &["getValue"]),
    ("FloatLiteral", &["getValue", "setValue"]),
    ("ReadonlyFloatLiteral", &["getValue"]),
    (
        "Diagnostic",
        &[
            "getCode",
            "getMessage",
            "getNode",
            "getSeverity",
            "setCode",
            "setMessage",
            "setNode",
            "setSeverity",
        ],
    ),
    (
        "SourcePosition",
        &["getColumn", "getEnd", "getLine", "getStart"],
    ),
    (
        "ReadonlySourceFile",
        &["getSourcePath", "getSourceText", "statements"],
    ),
    (
        "SourceFile",
        &["getSourcePath", "getSourceText", "statements"],
    ),
    (
        "MacroContext",
        &[
            "getArchitectureTarget",
            "getPlatformTarget",
            "getSourceFile",
            "getTypeChecker",
            "report",
        ],
    ),
    ("Type", &["compareTo", "equals", "toString"]),
    (
        "Type.Member",
        &[
            "getAccessModifier",
            "getDeclaration",
            "getName",
            "getType",
            "isMethod",
            "isOptional",
            "isReadonly",
            "isStatic",
        ],
    ),
    (
        "Type.Keyword",
        &["compareTo", "equals", "getName", "toString"],
    ),
    (
        "Type.Literal",
        &["compareTo", "equals", "getValue", "toString"],
    ),
    (
        "Type.Class",
        &[
            "compareTo",
            "equals",
            "getBaseType",
            "getDeclaration",
            "getInterfaces",
            "getMember",
            "getMembers",
            "toString",
            "typeArguments",
        ],
    ),
    (
        "Type.Interface",
        &[
            "compareTo",
            "equals",
            "getBaseInterfaces",
            "getDeclaration",
            "getMember",
            "getMembers",
            "toString",
            "typeArguments",
        ],
    ),
    (
        "Type.Enum",
        &[
            "compareTo",
            "equals",
            "getDeclaration",
            "isTagged",
            "toString",
            "typeArguments",
        ],
    ),
    (
        "Type.Function",
        &[
            "compareTo",
            "equals",
            "getReturnType",
            "isAsync",
            "parameters",
            "toString",
        ],
    ),
    (
        "Type.Union",
        &["compareTo", "equals", "members", "toString"],
    ),
    (
        "Type.Intersection",
        &["compareTo", "equals", "members", "toString"],
    ),
    (
        "Type.Tuple",
        &["compareTo", "elements", "equals", "isReadonly", "toString"],
    ),
    (
        "Type.TypeParameter",
        &[
            "compareTo",
            "equals",
            "getConstraint",
            "getName",
            "toString",
        ],
    ),
    (
        "QualifiedName",
        &["getLeft", "getRight", "setLeft", "setRight"],
    ),
    ("ReadonlyQualifiedName", &["getLeft", "getRight"]),
    (
        "TypeReference",
        &["effectArguments", "getTarget", "setTarget", "typeArguments"],
    ),
    (
        "ReadonlyTypeReference",
        &["effectArguments", "getTarget", "typeArguments"],
    ),
    ("UnionType", &["types"]),
    ("ReadonlyUnionType", &["types"]),
    ("IntersectionType", &["types"]),
    ("ReadonlyIntersectionType", &["types"]),
    (
        "ArrayType",
        &["getElementType", "isReadonly", "setElementType"],
    ),
    ("ReadonlyArrayType", &["getElementType", "isReadonly"]),
    (
        "TupleElement",
        &[
            "getIdentifier",
            "getType",
            "isOptional",
            "isRest",
            "setIdentifier",
            "setType",
        ],
    ),
    (
        "ReadonlyTupleElement",
        &["getIdentifier", "getType", "isOptional", "isRest"],
    ),
    ("TupleType", &["elements", "isReadonly"]),
    ("ReadonlyTupleType", &["elements", "isReadonly"]),
    ("LiteralType", &["getValue", "setValue"]),
    ("ReadonlyLiteralType", &["getValue"]),
    ("KeywordType", &["getKind", "setKind"]),
    ("ReadonlyKeywordType", &["getKind"]),
    ("TypeQuery", &["getExpression", "setExpression"]),
    ("ReadonlyTypeQuery", &["getExpression"]),
    (
        "IndexedAccessType",
        &[
            "getIndexType",
            "getObjectType",
            "setIndexType",
            "setObjectType",
        ],
    ),
    (
        "ReadonlyIndexedAccessType",
        &["getIndexType", "getObjectType"],
    ),
    (
        "InferType",
        &[
            "getConstraint",
            "getIdentifier",
            "setConstraint",
            "setIdentifier",
        ],
    ),
    ("ReadonlyInferType", &["getConstraint", "getIdentifier"]),
    ("TypeMatch", &["arms", "getSubject", "setSubject"]),
    ("ReadonlyTypeMatch", &["arms", "getSubject"]),
    (
        "TypeMatchArm",
        &[
            "getBody",
            "getGuard",
            "getPattern",
            "setBody",
            "setGuard",
            "setPattern",
        ],
    ),
    (
        "ReadonlyTypeMatchArm",
        &["getBody", "getGuard", "getPattern"],
    ),
    (
        "ConditionalType",
        &[
            "getCheckType",
            "getElseType",
            "getExtendsType",
            "getThenType",
            "setCheckType",
            "setElseType",
            "setExtendsType",
            "setThenType",
        ],
    ),
    (
        "ReadonlyConditionalType",
        &[
            "getCheckType",
            "getElseType",
            "getExtendsType",
            "getThenType",
        ],
    ),
    ("ParenthesizedType", &["getType", "setType"]),
    ("ReadonlyParenthesizedType", &["getType"]),
    (
        "IdentifierPattern",
        &["getIdentifier", "isMutable", "setIdentifier"],
    ),
    ("ReadonlyIdentifierPattern", &["getIdentifier", "isMutable"]),
    ("LiteralPattern", &["getLiteral", "setLiteral"]),
    ("ReadonlyLiteralPattern", &["getLiteral"]),
    ("FloatConstantPattern", &["getKind", "setKind"]),
    ("ReadonlyFloatConstantPattern", &["getKind"]),
    (
        "TypePattern",
        &[
            "getIdentifier",
            "getType",
            "isMutable",
            "setIdentifier",
            "setType",
        ],
    ),
    (
        "ReadonlyTypePattern",
        &["getIdentifier", "getType", "isMutable"],
    ),
    ("OrPattern", &["patterns"]),
    ("ReadonlyOrPattern", &["patterns"]),
    ("ArrayPattern", &["elements", "getRest", "setRest"]),
    ("ReadonlyArrayPattern", &["elements", "getRest"]),
    (
        "EnumPattern",
        &[
            "arguments",
            "getEnumExpression",
            "isTagged",
            "setEnumExpression",
        ],
    ),
    (
        "ReadonlyEnumPattern",
        &["arguments", "getEnumExpression", "isTagged"],
    ),
    (
        "RegExpLiteral",
        &["getFlags", "getPattern", "setFlags", "setPattern"],
    ),
    (
        "ParenthesizedExpression",
        &["getExpression", "setExpression"],
    ),
    ("ReadonlyParenthesizedExpression", &["getExpression"]),
    (
        "UnaryExpression",
        &[
            "getExpression",
            "getOperator",
            "setExpression",
            "setOperator",
        ],
    ),
    ("ReadonlyUnaryExpression", &["getExpression", "getOperator"]),
    (
        "UpdateExpression",
        &[
            "getExpression",
            "getOperator",
            "isPrefix",
            "setExpression",
            "setOperator",
        ],
    ),
    (
        "ReadonlyUpdateExpression",
        &["getExpression", "getOperator", "isPrefix"],
    ),
    (
        "BinaryExpression",
        &[
            "getLeft",
            "getOperator",
            "getRight",
            "isStrict",
            "setLeft",
            "setOperator",
            "setRight",
        ],
    ),
    (
        "ReadonlyBinaryExpression",
        &["getLeft", "getOperator", "getRight", "isStrict"],
    ),
    (
        "AssignmentExpression",
        &[
            "getOperator",
            "getTarget",
            "getValue",
            "setOperator",
            "setTarget",
            "setValue",
        ],
    ),
    (
        "ReadonlyAssignmentExpression",
        &["getOperator", "getTarget", "getValue"],
    ),
    (
        "ConditionalExpression",
        &[
            "getCondition",
            "getElse",
            "getThen",
            "setCondition",
            "setElse",
            "setThen",
        ],
    ),
    (
        "ReadonlyConditionalExpression",
        &["getCondition", "getElse", "getThen"],
    ),
    (
        "InstanceOfExpression",
        &["getExpression", "getType", "setExpression", "setType"],
    ),
    (
        "ReadonlyInstanceOfExpression",
        &["getExpression", "getType"],
    ),
    (
        "AsExpression",
        &["getExpression", "getType", "setExpression", "setType"],
    ),
    ("ReadonlyAsExpression", &["getExpression", "getType"]),
    (
        "MemberExpression",
        &[
            "getIdentifier",
            "getObject",
            "isOptional",
            "setIdentifier",
            "setObject",
        ],
    ),
    (
        "ReadonlyMemberExpression",
        &["getIdentifier", "getObject", "isOptional"],
    ),
    (
        "IndexExpression",
        &[
            "getIndex",
            "getObject",
            "isOptional",
            "setIndex",
            "setObject",
        ],
    ),
    (
        "ReadonlyIndexExpression",
        &["getIndex", "getObject", "isOptional"],
    ),
    (
        "CallExpression",
        &[
            "arguments",
            "effectArguments",
            "getCallee",
            "isNew",
            "isOptional",
            "isTrailingClosure",
            "setCallee",
            "typeArguments",
        ],
    ),
    (
        "ReadonlyCallExpression",
        &[
            "arguments",
            "effectArguments",
            "getCallee",
            "isNew",
            "isOptional",
            "isTrailingClosure",
            "typeArguments",
        ],
    ),
    ("SpreadExpression", &["getExpression", "setExpression"]),
    ("ReadonlySpreadExpression", &["getExpression"]),
    (
        "Interpolation",
        &["getExpression", "isSpread", "setExpression"],
    ),
    ("ReadonlyInterpolation", &["getExpression", "isSpread"]),
    (
        "Annotation",
        &["arguments", "getExpression", "setExpression"],
    ),
    ("ReadonlyAnnotation", &["arguments", "getExpression"]),
    (
        "Parameter",
        &[
            "annotations",
            "getAccessModifier",
            "getDefaultValue",
            "getPattern",
            "getType",
            "isOptional",
            "isReadonly",
            "isRest",
            "setAccessModifier",
            "setDefaultValue",
            "setPattern",
            "setType",
        ],
    ),
    (
        "ReadonlyParameter",
        &[
            "annotations",
            "getAccessModifier",
            "getDefaultValue",
            "getPattern",
            "getType",
            "isOptional",
            "isReadonly",
            "isRest",
        ],
    ),
    (
        "TypeParameter",
        &[
            "getConstraint",
            "getDefault",
            "getIdentifier",
            "isEffectRow",
            "setConstraint",
            "setDefault",
            "setIdentifier",
        ],
    ),
    (
        "ReadonlyTypeParameter",
        &[
            "getConstraint",
            "getDefault",
            "getIdentifier",
            "isEffectRow",
        ],
    ),
    ("ArrayLiteral", &["elements"]),
    ("ReadonlyArrayLiteral", &["elements"]),
    (
        "TemplateLiteral",
        &["getTag", "interpolations", "quasis", "setTag"],
    ),
    (
        "ReadonlyTemplateLiteral",
        &["getTag", "interpolations", "quasis"],
    ),
    (
        "ArrowFunctionExpression",
        &[
            "getBody",
            "getReturnType",
            "isAsync",
            "parameters",
            "setBody",
            "setReturnType",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ReadonlyArrowFunctionExpression",
        &[
            "getBody",
            "getReturnType",
            "isAsync",
            "parameters",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "GeneratorFunctionExpression",
        &[
            "getBody",
            "getReturnType",
            "isAsync",
            "parameters",
            "setBody",
            "setReturnType",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyGeneratorFunctionExpression",
        &[
            "getBody",
            "getReturnType",
            "isAsync",
            "parameters",
            "typeParameters",
        ],
    ),
    ("MatchExpression", &["arms", "getSubject", "setSubject"]),
    ("ReadonlyMatchExpression", &["arms", "getSubject"]),
    (
        "MatchArm",
        &[
            "getBody",
            "getGuard",
            "getPattern",
            "setBody",
            "setGuard",
            "setPattern",
        ],
    ),
    ("ReadonlyMatchArm", &["getBody", "getGuard", "getPattern"]),
    ("AwaitExpression", &["getExpression", "setExpression"]),
    ("ReadonlyAwaitExpression", &["getExpression"]),
    ("YieldExpression", &["getValue", "isDelegate", "setValue"]),
    ("ReadonlyYieldExpression", &["getValue", "isDelegate"]),
    ("ImportExpression", &["getFrom", "setFrom"]),
    ("ReadonlyImportExpression", &["getFrom"]),
    ("QuoteExpression", &["getBody", "setBody"]),
    ("ReadonlyQuoteExpression", &["getBody"]),
    ("ReadonlyRegExpLiteral", &["getFlags", "getPattern"]),
    ("BlockStatement", &["statements"]),
    ("ReadonlyBlockStatement", &["statements"]),
    (
        "VariableStatement",
        &[
            "getInitializer",
            "getPattern",
            "getType",
            "getVariableKind",
            "isAwait",
            "isExported",
            "setInitializer",
            "setPattern",
            "setType",
            "setVariableKind",
        ],
    ),
    (
        "ReadonlyVariableStatement",
        &[
            "getInitializer",
            "getPattern",
            "getType",
            "getVariableKind",
            "isAwait",
            "isExported",
        ],
    ),
    (
        "TypeStatement",
        &[
            "getIdentifier",
            "getType",
            "isExported",
            "setIdentifier",
            "setType",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyTypeStatement",
        &["getIdentifier", "getType", "isExported", "typeParameters"],
    ),
    (
        "IfStatement",
        &[
            "getCondition",
            "getElseBranch",
            "getThenBranch",
            "setCondition",
            "setElseBranch",
            "setThenBranch",
        ],
    ),
    (
        "ReadonlyIfStatement",
        &["getCondition", "getElseBranch", "getThenBranch"],
    ),
    (
        "IterationStatement",
        &["getBody", "getLabel", "setBody", "setLabel"],
    ),
    ("ReadonlyIterationStatement", &["getBody", "getLabel"]),
    ("WhileStatement", &["getCondition", "setCondition"]),
    ("ReadonlyWhileStatement", &["getCondition"]),
    ("DoWhileStatement", &["getCondition", "setCondition"]),
    ("ReadonlyDoWhileStatement", &["getCondition"]),
    (
        "ForStatement",
        &[
            "getCondition",
            "getInitializer",
            "getUpdate",
            "setCondition",
            "setInitializer",
            "setUpdate",
        ],
    ),
    (
        "ReadonlyForStatement",
        &["getCondition", "getInitializer", "getUpdate"],
    ),
    (
        "ForInStatement",
        &["getBinding", "getExpression", "setBinding", "setExpression"],
    ),
    ("ReadonlyForInStatement", &["getBinding", "getExpression"]),
    (
        "ForOfStatement",
        &[
            "getBinding",
            "getExpression",
            "isAwait",
            "setBinding",
            "setExpression",
        ],
    ),
    (
        "ReadonlyForOfStatement",
        &["getBinding", "getExpression", "isAwait"],
    ),
    ("ReturnStatement", &["getValue", "setValue"]),
    ("ReadonlyReturnStatement", &["getValue"]),
    ("BreakStatement", &["getLabel", "setLabel"]),
    ("ReadonlyBreakStatement", &["getLabel"]),
    ("ContinueStatement", &["getLabel", "setLabel"]),
    ("ReadonlyContinueStatement", &["getLabel"]),
    ("ThrowStatement", &["getValue", "setValue"]),
    ("ReadonlyThrowStatement", &["getValue"]),
    (
        "TryStatement",
        &["catches", "getBody", "getFinally", "setBody", "setFinally"],
    ),
    (
        "ReadonlyTryStatement",
        &["catches", "getBody", "getFinally"],
    ),
    (
        "CatchClause",
        &[
            "getBody",
            "getEffect",
            "getGuard",
            "getPattern",
            "setBody",
            "setEffect",
            "setGuard",
            "setPattern",
        ],
    ),
    (
        "ReadonlyCatchClause",
        &["getBody", "getEffect", "getGuard", "getPattern"],
    ),
    (
        "EffectDeclaration",
        &[
            "annotations",
            "extends",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "operations",
            "setIdentifier",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyEffectDeclaration",
        &[
            "annotations",
            "extends",
            "getIdentifier",
            "isDefaultExport",
            "isExported",
            "operations",
            "typeParameters",
        ],
    ),
    (
        "EffectOperation",
        &[
            "annotations",
            "getIdentifier",
            "getReturnType",
            "parameters",
            "setIdentifier",
            "setReturnType",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyEffectOperation",
        &[
            "annotations",
            "getIdentifier",
            "getReturnType",
            "parameters",
            "typeParameters",
        ],
    ),
    (
        "EffectCatchPattern",
        &[
            "getEffect",
            "getOperation",
            "getResume",
            "parameters",
            "setEffect",
            "setOperation",
            "setResume",
        ],
    ),
    (
        "ReadonlyEffectCatchPattern",
        &["getEffect", "getOperation", "getResume", "parameters"],
    ),
    (
        "TryExpression",
        &["catches", "getBody", "getFinally", "setBody", "setFinally"],
    ),
    (
        "ReadonlyTryExpression",
        &["catches", "getBody", "getFinally"],
    ),
    ("ExpressionStatement", &["getExpression", "setExpression"]),
    ("ReadonlyExpressionStatement", &["getExpression"]),
    (
        "ClassFieldDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getIdentifier",
            "getInitializer",
            "getType",
            "isAbstract",
            "isOptional",
            "isOverride",
            "isReadonly",
            "isStatic",
            "setAccessModifier",
            "setIdentifier",
            "setInitializer",
            "setType",
        ],
    ),
    (
        "ReadonlyClassFieldDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getIdentifier",
            "getInitializer",
            "getType",
            "isAbstract",
            "isOptional",
            "isOverride",
            "isReadonly",
            "isStatic",
        ],
    ),
    (
        "ClassMethodDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAbstract",
            "isAsync",
            "isGenerator",
            "isOverride",
            "isStatic",
            "parameters",
            "setAccessModifier",
            "setBody",
            "setIdentifier",
            "setReturnType",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ReadonlyClassMethodDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAbstract",
            "isAsync",
            "isGenerator",
            "isOverride",
            "isStatic",
            "parameters",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ClassGetterDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAbstract",
            "isAsync",
            "isStatic",
            "setAccessModifier",
            "setBody",
            "setIdentifier",
            "setReturnType",
        ],
    ),
    (
        "ReadonlyClassGetterDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAbstract",
            "isAsync",
            "isStatic",
        ],
    ),
    (
        "ClassSetterDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "isAbstract",
            "isStatic",
            "parameters",
            "setAccessModifier",
            "setBody",
            "setIdentifier",
        ],
    ),
    (
        "ReadonlyClassSetterDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "getIdentifier",
            "isAbstract",
            "isStatic",
            "parameters",
        ],
    ),
    (
        "ClassConstructorDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "parameters",
            "setAccessModifier",
            "setBody",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyClassConstructorDeclaration",
        &[
            "annotations",
            "getAccessModifier",
            "getBody",
            "parameters",
            "typeParameters",
        ],
    ),
    (
        "StaticBlockDeclaration",
        &["annotations", "getBody", "setBody"],
    ),
    (
        "ReadonlyStaticBlockDeclaration",
        &["annotations", "getBody"],
    ),
    (
        "InterfaceFieldDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "getType",
            "isOptional",
            "isReadonly",
            "setIdentifier",
            "setType",
        ],
    ),
    (
        "ReadonlyInterfaceFieldDeclaration",
        &[
            "annotations",
            "getIdentifier",
            "getType",
            "isOptional",
            "isReadonly",
        ],
    ),
    (
        "InterfaceMethodDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isGenerator",
            "isOptional",
            "parameters",
            "setBody",
            "setIdentifier",
            "setReturnType",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ReadonlyInterfaceMethodDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "isAsync",
            "isGenerator",
            "isOptional",
            "parameters",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "InterfaceGetterDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "getReturnType",
            "setBody",
            "setIdentifier",
            "setReturnType",
        ],
    ),
    (
        "ReadonlyInterfaceGetterDeclaration",
        &["annotations", "getBody", "getIdentifier", "getReturnType"],
    ),
    (
        "InterfaceSetterDeclaration",
        &[
            "annotations",
            "getBody",
            "getIdentifier",
            "parameters",
            "setBody",
            "setIdentifier",
        ],
    ),
    (
        "ReadonlyInterfaceSetterDeclaration",
        &["annotations", "getBody", "getIdentifier", "parameters"],
    ),
    (
        "InterfaceCallSignature",
        &[
            "annotations",
            "getReturnType",
            "parameters",
            "setReturnType",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "ReadonlyInterfaceCallSignature",
        &[
            "annotations",
            "getReturnType",
            "parameters",
            "typeParameters",
            "withEffects",
        ],
    ),
    (
        "InterfaceConstructSignature",
        &[
            "annotations",
            "getReturnType",
            "parameters",
            "setReturnType",
            "typeParameters",
        ],
    ),
    (
        "ReadonlyInterfaceConstructSignature",
        &[
            "annotations",
            "getReturnType",
            "parameters",
            "typeParameters",
        ],
    ),
];

const IMPLEMENTED_OVERLOADS: &[(&str, &[&str])] = &[
    ("TypeChecker", &[
        "getAnnotations(target:|ReadonlyDeclaration|ReadonlyClassMember|ReadonlyInterfaceMember|ReadonlyParameter):ReadonlyArray<ReadonlyAnnotation>",
        "getImportedSourceFile(from:String,relativeTo?:ReadonlySourceFile):Optional<ReadonlySourceFile>",
        "resolveDeclaration(identifier:ReadonlyIdentifier):Optional<ReadonlyNode>",
        "resolveDeclaration(qualifiedName:ReadonlyQualifiedName):Optional<ReadonlyNode>",
        "resolveDeclaration(typeReference:ReadonlyTypeReference):Optional<ReadonlyNode>",
        "typeOf(expression:ReadonlyExpression):Optional<Type>",
        "typeOf(target:|ReadonlyDeclaration|ReadonlyTypeStatement|ReadonlyVariableStatement|ReadonlyClassMember|ReadonlyInterfaceMember|ReadonlyParameter):Optional<Type>",
        "typeOf(typeNode:ReadonlyTypeNode):Optional<Type>",
    ]),
];

const IMPLEMENTED_FACTORIES: &[&str] = &[
    "Annotation",
    "AnnotationDeclaration",
    "ArrayLiteral",
    "ArrayPattern",
    "ArrayType",
    "ArrowFunctionExpression",
    "AsExpression",
    "AssignmentExpression",
    "AwaitExpression",
    "BinaryExpression",
    "BlockStatement",
    "BooleanLiteral",
    "BreakStatement",
    "CallExpression",
    "CatchClause",
    "ClassConstructorDeclaration",
    "ClassDeclaration",
    "ClassFieldDeclaration",
    "ClassGetterDeclaration",
    "ClassMethodDeclaration",
    "ClassSetterDeclaration",
    "ConditionalExpression",
    "ConditionalType",
    "ContinueStatement",
    "DeclareGlobalDeclaration",
    "Diagnostic",
    "DoWhileStatement",
    "EffectCatchPattern",
    "EffectDeclaration",
    "EffectOperation",
    "EnumDeclaration",
    "EnumMember",
    "EnumPattern",
    "ExportDeclaration",
    "ExportDefaultDeclaration",
    "ExportSpecifier",
    "ExpressionStatement",
    "FloatConstantPattern",
    "FloatLiteral",
    "ForInStatement",
    "ForOfStatement",
    "ForStatement",
    "FunctionDeclaration",
    "GeneratorFunctionExpression",
    "Identifier",
    "IdentifierPattern",
    "IfStatement",
    "ImportDeclaration",
    "ImportExpression",
    "ImportSpecifier",
    "IndexExpression",
    "IndexedAccessType",
    "InferType",
    "InstanceOfExpression",
    "IntLiteral",
    "InterfaceCallSignature",
    "InterfaceConstructSignature",
    "InterfaceDeclaration",
    "InterfaceFieldDeclaration",
    "InterfaceGetterDeclaration",
    "InterfaceMethodDeclaration",
    "InterfaceSetterDeclaration",
    "Interpolation",
    "IntersectionType",
    "KeywordType",
    "LiteralPattern",
    "LiteralType",
    "MacroDeclaration",
    "MatchArm",
    "MatchExpression",
    "MemberExpression",
    "NamespaceDeclaration",
    "NullLiteral",
    "OrPattern",
    "Parameter",
    "ParenthesizedExpression",
    "ParenthesizedType",
    "QualifiedName",
    "QuoteExpression",
    "RegExpLiteral",
    "ReturnStatement",
    "SpreadExpression",
    "StaticBlockDeclaration",
    "StringLiteral",
    "SuperExpression",
    "TemplateLiteral",
    "ThisExpression",
    "ThrowStatement",
    "TryExpression",
    "TryStatement",
    "TupleElement",
    "TupleType",
    "TypeDeclaration",
    "TypeMatch",
    "TypeMatchArm",
    "TypeParameter",
    "TypePattern",
    "TypeQuery",
    "TypeReference",
    "TypeStatement",
    "UnaryExpression",
    "UndefinedLiteral",
    "UnionType",
    "UpdateExpression",
    "VariableStatement",
    "WhileStatement",
    "WildcardPattern",
    "YieldExpression",
];

const IMPLEMENTED_ENUMS: &[&str] = &[
    "AccessModifier",
    "AssignmentOperator",
    "BinaryOperator",
    "DiagnosticSeverity",
    "FloatConstantKind",
    "KeywordTypeKind",
    "UnaryOperator",
    "UpdateOperator",
    "VariableKind",
];

const IMPLEMENTED_FUNCTIONS: &[&str] = &["useMacroContext"];

pub fn run(root: &Path, check: bool) -> Result<(), String> {
    let stdlib = root.join("stdlib/std");
    let source_path = root.join(SOURCE_REL);
    let raw = fs::read(&source_path)
        .map_err(|e| format!("Cannot read {}: {e}", source_path.display()))?;
    let digest = sha256_hex(&raw);
    let manifest = extract(&stdlib, &raw, &digest)?;
    let text = format!("{}\n", manifest_to_json(&manifest).to_pretty());
    let manifest_path = root.join(MANIFEST_REL);
    if check {
        let current = fs::read_to_string(&manifest_path).ok();
        if current.as_deref() != Some(text.as_str()) {
            return Err(
                "contract_manifest.json is stale; run cargo xtask extract-ast-contract".into(),
            );
        }
    } else {
        fs::write(&manifest_path, text)
            .map_err(|e| format!("Cannot write {}: {e}", manifest_path.display()))?;
        println!("{}", counts_to_json(&manifest.counts).to_pretty());
    }
    Ok(())
}

#[derive(Clone)]
struct Member {
    from: Option<String>,
    name: String,
    kind: String,
    signature: String,
    writable: bool,
    status: String,
}

#[derive(Clone)]
struct FactoryRow {
    operation: String,
    signature: String,
    status: String,
}

#[derive(Clone)]
struct EnumVariant {
    name: String,
    value: i64,
}

#[derive(Clone)]
struct EnumRow {
    name: String,
    variants: Vec<EnumVariant>,
    status: String,
}

#[derive(Clone)]
struct FunctionRow {
    name: String,
    signature: String,
    status: String,
}

struct InterfaceRow {
    name: String,
    extends: Vec<String>,
    members: Vec<Member>,
    inherited: Vec<Member>,
    inherits_node: bool,
    factory: Option<FactoryRow>,
}

#[derive(Clone)]
struct Counts {
    interfaces: usize,
    runtime_kinds: usize,
    readonly_interfaces: usize,
    factories: usize,
    implemented_factories: usize,
    unsupported_factories: usize,
    enums: usize,
    implemented_enums: usize,
    functions: usize,
    implemented_functions: usize,
    direct_member_rows: usize,
    implemented_direct_member_rows: usize,
    inherited_member_rows: usize,
    implemented_inherited_member_rows: usize,
}

struct Manifest {
    schema: i64,
    source: String,
    source_sha256: String,
    interfaces: Vec<InterfaceRow>,
    enums: Vec<EnumRow>,
    functions: Vec<FunctionRow>,
    namespaces: Vec<String>,
    factories: Vec<FactoryRow>,
    counts: Counts,
}

struct ScanRows {
    interfaces: Vec<InterfaceRow>,
    enums: Vec<EnumRow>,
    functions: Vec<FunctionRow>,
    namespaces: Vec<String>,
    factories: Vec<FactoryRow>,
}

fn status(supported: bool) -> &'static str {
    if supported {
        "implemented"
    } else {
        "unsupported"
    }
}

fn signature_key(signature: &str) -> String {
    signature.chars().filter(|c| !c.is_whitespace()).collect()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn take_word(s: &str) -> Option<(&str, &str)> {
    let mut end = 0;
    for (index, c) in s.char_indices() {
        if is_word_char(c) {
            end = index + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        None
    } else {
        Some((&s[..end], &s[end..]))
    }
}

fn strip_block_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn source_lines(text: &str) -> Vec<String> {
    let text = strip_block_comments(text);
    text.lines()
        .map(|line| match line.find("//") {
            Some(index) => line[..index].to_string(),
            None => line.to_string(),
        })
        .collect()
}

fn strip_quoted_strings(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' {
            let mut j = i + 1;
            let mut closed = None;
            while j < chars.len() {
                if chars[j] == '\\' {
                    j = (j + 2).min(chars.len());
                } else if chars[j] == '"' {
                    closed = Some(j);
                    break;
                } else {
                    j += 1;
                }
            }
            if let Some(end) = closed {
                i = end + 1;
                continue;
            }
            out.extend(chars[i..].iter());
            break;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn block_end(lines: &[String], start: usize) -> Result<usize, String> {
    let mut depth = 0i64;
    for (index, line) in lines.iter().enumerate().skip(start) {
        let sanitized = strip_quoted_strings(line);
        depth += sanitized.chars().filter(|c| *c == '{').count() as i64;
        depth -= sanitized.chars().filter(|c| *c == '}').count() as i64;
        if depth == 0 {
            return Ok(index);
        }
    }
    Err(format!("Unclosed declaration at line {}", start + 1))
}

fn parse_property(text: &str) -> Option<(String, bool)> {
    let (readonly, rest) = if let Some(after) = text.strip_prefix("readonly") {
        match after.chars().next() {
            Some(c) if c.is_whitespace() => (true, after.trim_start()),
            _ => (false, text),
        }
    } else {
        (false, text)
    };
    let (word, rest) = take_word(rest)?;
    let rest = rest.strip_prefix('?').unwrap_or(rest);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix(':')?;
    let rest = rest.trim_start();
    if rest.is_empty() {
        None
    } else {
        Some((word.to_string(), !readonly))
    }
}

fn method_name(text: &str) -> Option<String> {
    let (word, rest) = take_word(text)?;
    let rest = rest.strip_prefix('?').unwrap_or(rest);
    if rest.trim_start().starts_with('(') {
        Some(word.to_string())
    } else {
        None
    }
}

fn paren_depth(text: &str) -> i64 {
    text.chars().filter(|c| *c == '(').count() as i64
        - text.chars().filter(|c| *c == ')').count() as i64
}

fn member_rows(body: &[String]) -> Result<Vec<Member>, String> {
    let texts: Vec<String> = body
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    let mut rows = Vec::new();
    let mut i = 0;
    while i < texts.len() {
        let mut text = texts[i].clone();
        if let Some(name) = method_name(&text) {
            let mut depth = paren_depth(&text);
            while depth > 0 {
                i += 1;
                if i >= texts.len() {
                    return Err(format!("Unterminated interface method: {text:?}"));
                }
                text.push(' ');
                text.push_str(&texts[i]);
                depth = paren_depth(&text);
            }
            rows.push(Member {
                from: None,
                name,
                kind: "method".into(),
                signature: text.trim_end_matches(';').to_string(),
                writable: false,
                status: String::new(),
            });
            i += 1;
        } else if let Some((name, writable)) = parse_property(&text) {
            rows.push(Member {
                from: None,
                name,
                kind: "property".into(),
                signature: text.trim_end_matches(';').to_string(),
                writable,
                status: String::new(),
            });
            i += 1;
        } else {
            return Err(format!("Unrecognized interface member: {text:?}"));
        }
    }
    Ok(rows)
}

fn parse_enum_entry(entry: &str) -> Option<(String, Option<i64>)> {
    let entry = entry.trim();
    let (name, rest) = take_word(entry)?;
    let rest = rest.trim();
    if rest.is_empty() {
        return Some((name.to_string(), None));
    }
    let rest = rest.strip_prefix('=')?.trim();
    if rest.is_empty() {
        return None;
    }
    let mut chars = rest.chars();
    let mut number = String::new();
    if let Some(first) = chars.next() {
        if first == '-' || first.is_ascii_digit() {
            number.push(first);
        } else {
            return None;
        }
    }
    for c in chars {
        if c.is_ascii_digit() {
            number.push(c);
        } else {
            return None;
        }
    }
    if number == "-" {
        return None;
    }
    number
        .parse::<i64>()
        .ok()
        .map(|value| (name.to_string(), Some(value)))
}

enum DeclKind {
    Interface,
    Enum,
    Namespace,
}

fn parse_declaration(line: &str) -> Option<(DeclKind, String, Option<String>, String)> {
    let (kind, rest) = if let Some(rest) = line.strip_prefix("export interface ") {
        (DeclKind::Interface, rest)
    } else if let Some(rest) = line.strip_prefix("export enum ") {
        (DeclKind::Enum, rest)
    } else {
        let rest = line.strip_prefix("export namespace ")?;
        (DeclKind::Namespace, rest)
    };
    let (short, mut rest) = take_word(rest)?;
    if let Some(after) = rest.strip_prefix('<') {
        let close = after.find('>')?;
        if close == 0 {
            return None;
        }
        rest = &after[close + 1..];
    }
    let brace = rest.find('{')?;
    let header = &rest[..brace];
    let inline = rest[brace + 1..].to_string();
    let bases = if header.trim().is_empty() {
        None
    } else {
        let trimmed = header.trim();
        let after = trimmed.strip_prefix("extends")?;
        if !after.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
        let bases = after.trim_start();
        if bases.is_empty() {
            return None;
        }
        Some(bases.to_string())
    };
    Some((kind, short.to_string(), bases, inline))
}

fn export_interface_name(line: &str) -> Option<String> {
    let rest = line.strip_prefix("export interface ")?;
    let (word, _) = take_word(rest)?;
    Some(word.to_string())
}

fn scan(lines: &[String], namespace: &str) -> Result<ScanRows, String> {
    let mut rows = ScanRows {
        interfaces: Vec::new(),
        enums: Vec::new(),
        functions: Vec::new(),
        namespaces: Vec::new(),
        factories: Vec::new(),
    };
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if let Some((kind, short, bases, inline)) = parse_declaration(line) {
            let name = format!("{namespace}{short}");
            let stop = block_end(lines, index)?;
            let body: Vec<String> = if stop > index {
                lines[index + 1..stop].to_vec()
            } else {
                let before = inline
                    .rsplit_once('}')
                    .map(|(head, _)| head)
                    .unwrap_or(&inline);
                vec![before.to_string()]
            };
            match kind {
                DeclKind::Interface => {
                    let extends = bases
                        .as_deref()
                        .unwrap_or("")
                        .split(',')
                        .filter_map(|base| {
                            let base = base.trim();
                            if base.is_empty() {
                                None
                            } else {
                                Some(base.split('<').next().unwrap_or(base).to_string())
                            }
                        })
                        .collect();
                    rows.interfaces.push(InterfaceRow {
                        name,
                        extends,
                        members: member_rows(&body)?,
                        inherited: Vec::new(),
                        inherits_node: false,
                        factory: None,
                    });
                }
                DeclKind::Enum => {
                    let joined = body
                        .iter()
                        .filter_map(|line| {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                None
                            } else {
                                Some(trimmed.trim_end_matches(','))
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    let mut variants = Vec::new();
                    let mut value = -1i64;
                    for entry in joined.split(',') {
                        let (variant_name, explicit) =
                            parse_enum_entry(entry).ok_or_else(|| {
                                format!("Unrecognized enum variant for {name}: {entry:?}")
                            })?;
                        value = explicit.unwrap_or(value + 1);
                        variants.push(EnumVariant {
                            name: variant_name,
                            value,
                        });
                    }
                    rows.enums.push(EnumRow {
                        name: name.clone(),
                        variants,
                        status: status(IMPLEMENTED_ENUMS.contains(&name.as_str())).into(),
                    });
                }
                DeclKind::Namespace => {
                    rows.namespaces.push(name.clone());
                    let nested = scan(&body, &format!("{name}."))?;
                    rows.interfaces.extend(nested.interfaces);
                    rows.enums.extend(nested.enums);
                    rows.functions.extend(nested.functions);
                    rows.namespaces.extend(nested.namespaces);
                    rows.factories.extend(nested.factories);
                }
            }
            index = stop + 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("export function ") {
            if let Some((short, rest)) = take_word(rest) {
                if rest.trim_start().starts_with('(') {
                    let name = format!("{namespace}{short}");
                    let signature = line.trim_end_matches(';').to_string();
                    if !namespace.is_empty() && short == "create" {
                        let owner = namespace.strip_suffix('.').unwrap_or(namespace);
                        rows.factories.push(FactoryRow {
                            operation: name,
                            signature,
                            status: status(IMPLEMENTED_FACTORIES.contains(&owner)).into(),
                        });
                    } else {
                        rows.functions.push(FunctionRow {
                            name: name.clone(),
                            signature,
                            status: status(IMPLEMENTED_FUNCTIONS.contains(&name.as_str())).into(),
                        });
                    }
                }
            }
        }
        index += 1;
    }
    Ok(rows)
}

fn implemented_members(name: &str) -> Option<&'static [&'static str]> {
    IMPLEMENTED_MEMBERS
        .iter()
        .find(|(interface, _)| *interface == name)
        .map(|(_, members)| *members)
}

fn implemented_overloads(name: &str) -> Option<&'static [&'static str]> {
    IMPLEMENTED_OVERLOADS
        .iter()
        .find(|(interface, _)| *interface == name)
        .map(|(_, overloads)| *overloads)
}

fn extract(stdlib: &Path, raw: &[u8], digest: &str) -> Result<Manifest, String> {
    let text = std::str::from_utf8(raw).map_err(|e| format!("Invalid UTF-8 source: {e}"))?;
    let lines = source_lines(text);
    let ScanRows {
        interfaces,
        enums,
        functions,
        namespaces,
        factories,
    } = scan(&lines, "")?;
    let mut all = interfaces;
    let ast_count = all.len();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (index, row) in all.iter().enumerate() {
        by_name.insert(row.name.clone(), index);
    }
    for (file, names) in [
        ("types", &["Cloneable"][..]),
        ("operator", &["Equatable", "Comparable"][..]),
    ] {
        let path = stdlib.join(format!("{file}.d.tsp"));
        let file_text = fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let file_lines = source_lines(&file_text);
        for (index, line) in file_lines.iter().enumerate() {
            if let Some(short) = export_interface_name(line) {
                if names.contains(&short.as_str()) {
                    let stop = block_end(&file_lines, index)?;
                    let imported = scan(&file_lines[index..=stop], "")?;
                    if imported.interfaces.len() != 1 {
                        return Err(format!(
                            "Expected one imported interface for {short}, found {}",
                            imported.interfaces.len()
                        ));
                    }
                    let row = imported.interfaces.into_iter().next().unwrap();
                    let row_name = row.name.clone();
                    let idx = all.len();
                    all.push(row);
                    by_name.insert(row_name, idx);
                }
            }
        }
    }

    let mut factory_by_owner: HashMap<String, FactoryRow> = HashMap::new();
    for row in &factories {
        let owner = row
            .operation
            .strip_suffix(".create")
            .unwrap_or(&row.operation)
            .to_string();
        factory_by_owner.insert(owner, row.clone());
    }
    for owner in factory_by_owner.keys() {
        if !by_name.contains_key(owner) {
            return Err("unowned factory declaration".into());
        }
    }
    for name in IMPLEMENTED_FACTORIES {
        if !factory_by_owner.contains_key(*name) {
            return Err("stale implemented factory status".into());
        }
    }
    let enum_names: HashSet<&str> = enums.iter().map(|row| row.name.as_str()).collect();
    for name in IMPLEMENTED_ENUMS {
        if !enum_names.contains(name) {
            return Err("stale implemented enum status".into());
        }
    }
    let function_names: HashSet<&str> = functions.iter().map(|row| row.name.as_str()).collect();
    for name in IMPLEMENTED_FUNCTIONS {
        if !function_names.contains(name) {
            return Err("stale implemented function status".into());
        }
    }
    let ast_names: HashSet<&str> = all[..ast_count]
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    for (name, _) in IMPLEMENTED_MEMBERS {
        if !ast_names.contains(name) {
            return Err("stale implemented interface status".into());
        }
    }

    for index in 0..ast_count {
        let row_name = all[index].name.clone();
        let mut pending: VecDeque<String> = all[index].extends.iter().cloned().collect();
        let mut visited = HashSet::new();
        visited.insert(row_name.clone());
        let mut inherited = Vec::new();
        while let Some(parent) = pending.pop_front() {
            if !visited.insert(parent.clone()) {
                continue;
            }
            let base_index = *by_name
                .get(&parent)
                .ok_or_else(|| format!("Unknown base interface: {parent}"))?;
            for member in &all[base_index].members {
                let mut copied = member.clone();
                copied.from = Some(parent.clone());
                inherited.push(copied);
            }
            pending.extend(all[base_index].extends.iter().cloned());
        }
        let inherits_node = visited.contains("Node") || visited.contains("ReadonlyNode");
        let factory = factory_by_owner.get(&row_name).cloned();
        let supported = implemented_members(&row_name);
        if let Some(supported) = supported {
            for member_name in supported {
                let present = all[index].members.iter().any(|m| m.name == *member_name)
                    || inherited.iter().any(|m| m.name == *member_name);
                if !present {
                    return Err(format!(
                        "stale implemented member: {row_name}.{member_name}"
                    ));
                }
            }
        }
        let row_overloads = implemented_overloads(&row_name);
        let is_row_supported = |member_name: &str| -> bool {
            supported.is_some_and(|list| list.contains(&member_name))
                || (inherits_node && BASE_METHODS.contains(&member_name))
        };
        let compute_status = |member: &Member| -> bool {
            if let Some(owner) = member.from.as_deref() {
                if BASE_METHODS.contains(&member.name.as_str()) {
                    true
                } else if let Some(overloads) = implemented_overloads(owner) {
                    let key = signature_key(&member.signature);
                    overloads.contains(&key.as_str())
                } else {
                    let mut result = implemented_members(owner)
                        .is_some_and(|list| list.contains(&member.name.as_str()))
                        || is_row_supported(&member.name);
                    if let Some(overloads) = row_overloads {
                        let key = signature_key(&member.signature);
                        result = result || overloads.contains(&key.as_str());
                    }
                    result
                }
            } else {
                let mut result = is_row_supported(&member.name);
                if let Some(overloads) = row_overloads {
                    let key = signature_key(&member.signature);
                    result = overloads.contains(&key.as_str());
                }
                result
            }
        };
        for member in &mut all[index].members {
            let supported = compute_status(member);
            member.status = status(supported).into();
        }
        for member in &mut inherited {
            let supported = compute_status(member);
            member.status = status(supported).into();
        }
        all[index].inherited = inherited;
        all[index].inherits_node = inherits_node;
        all[index].factory = factory;
    }

    let interfaces = all.into_iter().take(ast_count).collect::<Vec<_>>();
    let readonly = interfaces
        .iter()
        .filter(|row| {
            row.name
                .rsplit('.')
                .next()
                .is_some_and(|short| short.starts_with("Readonly"))
        })
        .count();
    let direct_member_rows: usize = interfaces.iter().map(|row| row.members.len()).sum();
    let implemented_direct_member_rows: usize = interfaces
        .iter()
        .flat_map(|row| row.members.iter())
        .filter(|member| member.status == "implemented")
        .count();
    let inherited_member_rows: usize = interfaces.iter().map(|row| row.inherited.len()).sum();
    let implemented_inherited_member_rows: usize = interfaces
        .iter()
        .flat_map(|row| row.inherited.iter())
        .filter(|member| member.status == "implemented")
        .count();
    let counts = Counts {
        interfaces: interfaces.len(),
        runtime_kinds: interfaces.len() - readonly,
        readonly_interfaces: readonly,
        factories: factories.len(),
        implemented_factories: IMPLEMENTED_FACTORIES.len(),
        unsupported_factories: factories.len() - IMPLEMENTED_FACTORIES.len(),
        enums: enums.len(),
        implemented_enums: IMPLEMENTED_ENUMS.len(),
        functions: functions.len(),
        implemented_functions: IMPLEMENTED_FUNCTIONS.len(),
        direct_member_rows,
        implemented_direct_member_rows,
        inherited_member_rows,
        implemented_inherited_member_rows,
    };
    Ok(Manifest {
        schema: 1,
        source: SOURCE_REL.to_string(),
        source_sha256: digest.to_string(),
        interfaces,
        enums,
        functions,
        namespaces,
        factories,
        counts,
    })
}

enum Json {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(&'static str, Json)>),
}

impl Json {
    fn render(&self, indent: usize, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Json::Num(value) => out.push_str(&value.to_string()),
            Json::Str(value) => out.push_str(&json_string(value)),
            Json::Arr(items) => {
                out.push('[');
                if items.is_empty() {
                    out.push(']');
                    return;
                }
                out.push('\n');
                for (index, item) in items.iter().enumerate() {
                    push_indent(out, indent + 1);
                    item.render(indent + 1, out);
                    if index + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push(']');
            }
            Json::Obj(entries) => {
                out.push('{');
                if entries.is_empty() {
                    out.push('}');
                    return;
                }
                out.push('\n');
                for (index, (key, value)) in entries.iter().enumerate() {
                    push_indent(out, indent + 1);
                    out.push_str(&json_string(key));
                    out.push_str(": ");
                    value.render(indent + 1, out);
                    if index + 1 < entries.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push('}');
            }
        }
    }

    fn to_pretty(&self) -> String {
        let mut out = String::new();
        self.render(0, &mut out);
        out
    }
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent * 2 {
        out.push(' ');
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).expect("serializing a JSON string")
}

fn member_to_json(member: &Member) -> Json {
    let mut entries = Vec::new();
    if let Some(from) = &member.from {
        entries.push(("from", Json::Str(from.clone())));
    }
    entries.push(("name", Json::Str(member.name.clone())));
    entries.push(("kind", Json::Str(member.kind.clone())));
    entries.push(("signature", Json::Str(member.signature.clone())));
    entries.push(("writable", Json::Bool(member.writable)));
    entries.push(("status", Json::Str(member.status.clone())));
    Json::Obj(entries)
}

fn factory_to_json(factory: &FactoryRow) -> Json {
    Json::Obj(vec![
        ("operation", Json::Str(factory.operation.clone())),
        ("signature", Json::Str(factory.signature.clone())),
        ("status", Json::Str(factory.status.clone())),
    ])
}

fn enum_to_json(row: &EnumRow) -> Json {
    let variants = row
        .variants
        .iter()
        .map(|variant| {
            Json::Obj(vec![
                ("name", Json::Str(variant.name.clone())),
                ("value", Json::Num(variant.value)),
            ])
        })
        .collect();
    Json::Obj(vec![
        ("name", Json::Str(row.name.clone())),
        ("variants", Json::Arr(variants)),
        ("status", Json::Str(row.status.clone())),
    ])
}

fn function_to_json(row: &FunctionRow) -> Json {
    Json::Obj(vec![
        ("name", Json::Str(row.name.clone())),
        ("signature", Json::Str(row.signature.clone())),
        ("status", Json::Str(row.status.clone())),
    ])
}

fn counts_to_json(counts: &Counts) -> Json {
    Json::Obj(vec![
        ("interfaces", Json::Num(counts.interfaces as i64)),
        ("runtimeKinds", Json::Num(counts.runtime_kinds as i64)),
        (
            "readonlyInterfaces",
            Json::Num(counts.readonly_interfaces as i64),
        ),
        ("factories", Json::Num(counts.factories as i64)),
        (
            "implementedFactories",
            Json::Num(counts.implemented_factories as i64),
        ),
        (
            "unsupportedFactories",
            Json::Num(counts.unsupported_factories as i64),
        ),
        ("enums", Json::Num(counts.enums as i64)),
        (
            "implementedEnums",
            Json::Num(counts.implemented_enums as i64),
        ),
        ("functions", Json::Num(counts.functions as i64)),
        (
            "implementedFunctions",
            Json::Num(counts.implemented_functions as i64),
        ),
        (
            "directMemberRows",
            Json::Num(counts.direct_member_rows as i64),
        ),
        (
            "implementedDirectMemberRows",
            Json::Num(counts.implemented_direct_member_rows as i64),
        ),
        (
            "inheritedMemberRows",
            Json::Num(counts.inherited_member_rows as i64),
        ),
        (
            "implementedInheritedMemberRows",
            Json::Num(counts.implemented_inherited_member_rows as i64),
        ),
    ])
}

fn manifest_to_json(manifest: &Manifest) -> Json {
    let interfaces = manifest
        .interfaces
        .iter()
        .map(|row| {
            let extends = row
                .extends
                .iter()
                .map(|base| Json::Str(base.clone()))
                .collect();
            let members = row.members.iter().map(member_to_json).collect();
            let inherited = row.inherited.iter().map(member_to_json).collect();
            Json::Obj(vec![
                ("name", Json::Str(row.name.clone())),
                ("extends", Json::Arr(extends)),
                ("members", Json::Arr(members)),
                ("inherited", Json::Arr(inherited)),
                ("inheritsNode", Json::Bool(row.inherits_node)),
                (
                    "factory",
                    row.factory
                        .as_ref()
                        .map(factory_to_json)
                        .unwrap_or(Json::Null),
                ),
            ])
        })
        .collect();
    let enums = manifest.enums.iter().map(enum_to_json).collect();
    let functions = manifest.functions.iter().map(function_to_json).collect();
    let namespaces = manifest
        .namespaces
        .iter()
        .map(|namespace| Json::Str(namespace.clone()))
        .collect();
    let factories = manifest.factories.iter().map(factory_to_json).collect();
    Json::Obj(vec![
        ("schema", Json::Num(manifest.schema)),
        ("source", Json::Str(manifest.source.clone())),
        ("sourceSha256", Json::Str(manifest.source_sha256.clone())),
        ("interfaces", Json::Arr(interfaces)),
        ("enums", Json::Arr(enums)),
        ("functions", Json::Arr(functions)),
        ("namespaces", Json::Arr(namespaces)),
        ("factories", Json::Arr(factories)),
        ("counts", counts_to_json(&manifest.counts)),
    ])
}

fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut words = [0u32; 64];
        for (index, word) in words.iter_mut().take(16).enumerate() {
            let bytes = [
                chunk[index * 4],
                chunk[index * 4 + 1],
                chunk[index * 4 + 2],
                chunk[index * 4 + 3],
            ];
            *word = u32::from_be_bytes(bytes);
        }
        for index in 16..64 {
            let s0 = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let s1 = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(words[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    state
        .iter()
        .map(|word| format!("{word:08x}"))
        .collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
