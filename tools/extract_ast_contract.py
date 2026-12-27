#!/usr/bin/env python3
"""Inventory std/ast declarations and their Wave 1 runtime status.

After changing the contract or implementing a row, update this status table and
run this script, then tools/generate_ast_nodes.py. Neither modifies stdlib files.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[1]
STDLIB = ROOT / "stdlib/std"
SOURCE = STDLIB / "ast.d.tsp"
MANIFEST = ROOT / "crates/tsp-ir/src/macro_ast/contract_manifest.json"
BASE_METHODS = {"getSourcePosition", "clone", "toString"}
IMPLEMENTED_MEMBERS = {
    "Identifier": {"getName", "setName"},
    "ReadonlyIdentifier": {"getName"},
    "ClassDeclaration": {
        "getIdentifier", "setIdentifier", "isAbstract", "getExtends", "setExtends",
        "typeParameters", "implements", "members", "annotations", "isExported",
        "isDefaultExport",
    },
    "ReadonlyClassDeclaration": {
        "getIdentifier", "isAbstract", "getExtends", "typeParameters", "implements",
        "members", "annotations", "isExported", "isDefaultExport",
    },
    "InterfaceDeclaration": {
        "getIdentifier", "setIdentifier", "typeParameters", "extends", "members",
        "annotations", "isExported", "isDefaultExport",
    },
    "ReadonlyInterfaceDeclaration": {
        "getIdentifier", "typeParameters", "extends", "members", "annotations",
        "isExported", "isDefaultExport",
    },
    "EnumDeclaration": {
        "getIdentifier", "setIdentifier", "isTagged", "typeParameters", "members",
        "annotations", "isExported", "isDefaultExport",
    },
    "ReadonlyEnumDeclaration": {
        "getIdentifier", "isTagged", "typeParameters", "members", "annotations",
        "isExported", "isDefaultExport",
    },
    "EnumMember": {
        "getIdentifier", "setIdentifier", "getInitializer", "setInitializer", "parameters",
    },
    "ReadonlyEnumMember": {"getIdentifier", "getInitializer", "parameters"},
    "Declaration": {"isExported", "isDefaultExport"},
    "ReadonlyDeclaration": {"isExported", "isDefaultExport"},
    "TypeDeclaration": {
        "getIdentifier", "setIdentifier", "typeParameters", "getBound", "setBound",
        "getBody", "setBody", "isExported", "isDefaultExport",
    },
    "ReadonlyTypeDeclaration": {
        "getIdentifier", "typeParameters", "getBound", "getBody", "isExported",
        "isDefaultExport",
    },
    "FunctionDeclaration": {
        "getIdentifier", "setIdentifier", "isAsync", "isGenerator", "typeParameters",
        "parameters", "getReturnType", "setReturnType", "getBody", "setBody",
        "annotations", "isExported", "isDefaultExport",
    },
    "ReadonlyFunctionDeclaration": {
        "getIdentifier", "isAsync", "isGenerator", "typeParameters", "parameters",
        "getReturnType", "getBody", "annotations", "isExported", "isDefaultExport",
    },
    "NamespaceDeclaration": {
        "getIdentifier", "setIdentifier", "statements", "isExported", "isDefaultExport",
    },
    "ReadonlyNamespaceDeclaration": {
        "getIdentifier", "statements", "isExported", "isDefaultExport",
    },
    "AnnotationDeclaration": {
        "getIdentifier", "setIdentifier", "parameters", "annotations", "isExported",
        "isDefaultExport",
    },
    "ReadonlyAnnotationDeclaration": {
        "getIdentifier", "parameters", "annotations", "isExported", "isDefaultExport",
    },
    "MacroDeclaration": {
        "getIdentifier", "setIdentifier", "isAsync", "typeParameters", "parameters",
        "getReturnType", "setReturnType", "getBody", "setBody", "isExported",
        "isDefaultExport",
    },
    "ReadonlyMacroDeclaration": {
        "getIdentifier", "isAsync", "typeParameters", "parameters", "getReturnType",
        "getBody", "isExported", "isDefaultExport",
    },
    "DeclareGlobalDeclaration": {
        "statements", "isExported", "isDefaultExport",
    },
    "ReadonlyDeclareGlobalDeclaration": {
        "statements", "isExported", "isDefaultExport",
    },
    "ImportDeclaration": {
        "getFrom", "setFrom", "isTypeOnly", "getDefaultImport", "setDefaultImport",
        "getNamespaceImport", "setNamespaceImport", "specifiers", "annotations",
        "isExported", "isDefaultExport",
    },
    "ReadonlyImportDeclaration": {
        "getFrom", "isTypeOnly", "getDefaultImport", "getNamespaceImport", "specifiers",
        "annotations", "isExported", "isDefaultExport",
    },
    "ImportSpecifier": {
        "getImported", "setImported", "getLocal", "setLocal", "isTypeOnly",
    },
    "ReadonlyImportSpecifier": {"getImported", "getLocal", "isTypeOnly"},
    "ExportDeclaration": {
        "isTypeOnly", "isAllExport", "getFrom", "setFrom", "getNamespaceExport",
        "setNamespaceExport", "specifiers", "isExported", "isDefaultExport",
    },
    "ReadonlyExportDeclaration": {
        "isTypeOnly", "isAllExport", "getFrom", "getNamespaceExport", "specifiers",
        "isExported", "isDefaultExport",
    },
    "ExportSpecifier": {
        "getLocal", "setLocal", "getExported", "setExported", "isTypeOnly",
    },
    "ReadonlyExportSpecifier": {"getLocal", "getExported", "isTypeOnly"},
    "ExportDefaultDeclaration": {
        "getExpression", "setExpression", "isExported", "isDefaultExport",
    },
    "ReadonlyExportDefaultDeclaration": {
        "getExpression", "isExported", "isDefaultExport",
    },
    "IntLiteral": {"getValue", "setValue"},
    "ReadonlyIntLiteral": {"getValue"},
    "StringLiteral": {"getValue", "setValue"},
    "ReadonlyStringLiteral": {"getValue"},
    "BooleanLiteral": {"getValue", "setValue"},
    "ReadonlyBooleanLiteral": {"getValue"},
    "FloatLiteral": {"getValue", "setValue"},
    "ReadonlyFloatLiteral": {"getValue"},
    "Diagnostic": {f"{verb}{field}" for verb in ("get", "set")
                   for field in ("Message", "Severity", "Code", "Node")},
    "SourcePosition": {"getStart", "getEnd", "getLine", "getColumn"},
    "ReadonlySourceFile": {"getSourcePath", "getSourceText", "statements"},
    "SourceFile": {"getSourcePath", "getSourceText", "statements"},
    "MacroContext": {
        "getTypeChecker",
        "getSourceFile",
        "getPlatformTarget",
        "getArchitectureTarget",
        "report",
    },
    "Type": {"toString", "equals", "compareTo"},
    "Type.Member": {
        "getName", "getType", "getAccessModifier", "isStatic", "isReadonly",
        "isOptional", "isMethod", "getDeclaration",
    },
    "Type.Keyword": {"getName", "toString", "equals", "compareTo"},
    "Type.Literal": {"getValue", "toString", "equals", "compareTo"},
    "Type.Class": {
        "getDeclaration", "typeArguments", "getBaseType", "getInterfaces",
        "getMembers", "getMember", "toString", "equals", "compareTo",
    },
    "Type.Interface": {
        "getDeclaration", "typeArguments", "getBaseInterfaces", "getMembers",
        "getMember", "toString", "equals", "compareTo",
    },
    "Type.Enum": {
        "getDeclaration", "isTagged", "typeArguments", "toString", "equals",
        "compareTo",
    },
    "Type.Function": {
        "isAsync", "parameters", "getReturnType", "toString", "equals",
        "compareTo",
    },
    "Type.Union": {"members", "toString", "equals", "compareTo"},
    "Type.Intersection": {"members", "toString", "equals", "compareTo"},
    "Type.Tuple": {
        "isReadonly", "elements", "toString", "equals", "compareTo",
    },
    "Type.TypeParameter": {
        "getName", "getConstraint", "toString", "equals", "compareTo",
    },
    "QualifiedName": {"getLeft", "setLeft", "getRight", "setRight"},
    "ReadonlyQualifiedName": {"getLeft", "getRight"},
    "TypeReference": {"getTarget", "setTarget", "typeArguments"},
    "ReadonlyTypeReference": {"getTarget", "typeArguments"},
    "UnionType": {"types"},
    "ReadonlyUnionType": {"types"},
    "IntersectionType": {"types"},
    "ReadonlyIntersectionType": {"types"},
    "ArrayType": {"getElementType", "setElementType", "isReadonly"},
    "ReadonlyArrayType": {"getElementType", "isReadonly"},
    "TupleElement": {
        "getIdentifier", "setIdentifier", "getType", "setType", "isOptional", "isRest",
    },
    "ReadonlyTupleElement": {"getIdentifier", "getType", "isOptional", "isRest"},
    "TupleType": {"elements", "isReadonly"},
    "ReadonlyTupleType": {"elements", "isReadonly"},
    "LiteralType": {"getValue", "setValue"},
    "ReadonlyLiteralType": {"getValue"},
    "KeywordType": {"getKind", "setKind"},
    "ReadonlyKeywordType": {"getKind"},
    "TypeQuery": {"getExpression", "setExpression"},
    "ReadonlyTypeQuery": {"getExpression"},
    "IndexedAccessType": {
        "getObjectType", "setObjectType", "getIndexType", "setIndexType",
    },
    "ReadonlyIndexedAccessType": {"getObjectType", "getIndexType"},
    "InferType": {"getIdentifier", "setIdentifier", "getConstraint", "setConstraint"},
    "ReadonlyInferType": {"getIdentifier", "getConstraint"},
    "TypeMatch": {"getSubject", "setSubject", "arms"},
    "ReadonlyTypeMatch": {"getSubject", "arms"},
    "TypeMatchArm": {
        "getPattern", "setPattern", "getGuard", "setGuard", "getBody", "setBody",
    },
    "ReadonlyTypeMatchArm": {"getPattern", "getGuard", "getBody"},
    "ConditionalType": {
        "getCheckType", "setCheckType", "getExtendsType", "setExtendsType",
        "getThenType", "setThenType", "getElseType", "setElseType",
    },
    "ReadonlyConditionalType": {
        "getCheckType", "getExtendsType", "getThenType", "getElseType",
    },
    "ParenthesizedType": {"getType", "setType"},
    "ReadonlyParenthesizedType": {"getType"},
    "IdentifierPattern": {
        "getIdentifier", "setIdentifier", "isMutable",
    },
    "ReadonlyIdentifierPattern": {"getIdentifier", "isMutable"},
    "LiteralPattern": {"getLiteral", "setLiteral"},
    "ReadonlyLiteralPattern": {"getLiteral"},
    "FloatConstantPattern": {"getKind", "setKind"},
    "ReadonlyFloatConstantPattern": {"getKind"},
    "TypePattern": {
        "getIdentifier", "setIdentifier", "getType", "setType", "isMutable",
    },
    "ReadonlyTypePattern": {"getIdentifier", "getType", "isMutable"},
    "OrPattern": {"patterns"},
    "ReadonlyOrPattern": {"patterns"},
    "ArrayPattern": {"elements", "getRest", "setRest"},
    "ReadonlyArrayPattern": {"elements", "getRest"},
    "EnumPattern": {
        "getEnumExpression", "setEnumExpression", "arguments", "isTagged",
    },
    "ReadonlyEnumPattern": {"getEnumExpression", "arguments", "isTagged"},
    "RegExpLiteral": {"getPattern", "setPattern", "getFlags", "setFlags"},
    "ParenthesizedExpression": {"getExpression", "setExpression"},
    "ReadonlyParenthesizedExpression": {"getExpression"},
    "UnaryExpression": {"getOperator", "setOperator", "getExpression", "setExpression"},
    "ReadonlyUnaryExpression": {"getOperator", "getExpression"},
    "UpdateExpression": {"getOperator", "setOperator", "isPrefix", "getExpression", "setExpression"},
    "ReadonlyUpdateExpression": {"getOperator", "isPrefix", "getExpression"},
    "BinaryExpression": {
        "getLeft", "setLeft", "getOperator", "setOperator", "getRight", "setRight", "isStrict",
    },
    "ReadonlyBinaryExpression": {"getLeft", "getOperator", "getRight", "isStrict"},
    "AssignmentExpression": {
        "getTarget", "setTarget", "getOperator", "setOperator", "getValue", "setValue",
    },
    "ReadonlyAssignmentExpression": {"getTarget", "getOperator", "getValue"},
    "ConditionalExpression": {
        "getCondition", "setCondition", "getThen", "setThen", "getElse", "setElse",
    },
    "ReadonlyConditionalExpression": {"getCondition", "getThen", "getElse"},
    "InstanceOfExpression": {"getExpression", "setExpression", "getType", "setType"},
    "ReadonlyInstanceOfExpression": {"getExpression", "getType"},
    "AsExpression": {"getExpression", "setExpression", "getType", "setType"},
    "ReadonlyAsExpression": {"getExpression", "getType"},
    "MemberExpression": {"getObject", "setObject", "getIdentifier", "setIdentifier", "isOptional"},
    "ReadonlyMemberExpression": {"getObject", "getIdentifier", "isOptional"},
    "IndexExpression": {"getObject", "setObject", "getIndex", "setIndex", "isOptional"},
    "ReadonlyIndexExpression": {"getObject", "getIndex", "isOptional"},
    "CallExpression": {
        "isOptional", "isNew", "isTrailingClosure", "getCallee", "setCallee",
        "typeArguments", "arguments",
    },
    "ReadonlyCallExpression": {
        "isOptional", "isNew", "isTrailingClosure", "getCallee", "typeArguments", "arguments",
    },
    "SpreadExpression": {"getExpression", "setExpression"},
    "ReadonlySpreadExpression": {"getExpression"},
    "Interpolation": {"getExpression", "setExpression", "isSpread"},
    "ReadonlyInterpolation": {"getExpression", "isSpread"},
    "Annotation": {"getExpression", "setExpression", "arguments"},
    "ReadonlyAnnotation": {"getExpression", "arguments"},
    "Parameter": {
        "getPattern", "setPattern", "getType", "setType", "getDefaultValue", "setDefaultValue",
        "getAccessModifier", "setAccessModifier", "isOptional", "isRest", "isReadonly", "annotations",
    },
    "ReadonlyParameter": {
        "getPattern", "getType", "getDefaultValue", "getAccessModifier",
        "isOptional", "isRest", "isReadonly", "annotations",
    },
    "TypeParameter": {
        "getIdentifier", "setIdentifier", "getConstraint", "setConstraint", "getDefault", "setDefault",
    },
    "ReadonlyTypeParameter": {"getIdentifier", "getConstraint", "getDefault"},
    "ArrayLiteral": {"elements"},
    "ReadonlyArrayLiteral": {"elements"},
    "TemplateLiteral": {"getTag", "setTag", "quasis", "interpolations"},
    "ReadonlyTemplateLiteral": {"getTag", "quasis", "interpolations"},
    "ArrowFunctionExpression": {
        "isAsync", "typeParameters", "parameters", "getReturnType", "setReturnType",
        "getBody", "setBody",
    },
    "ReadonlyArrowFunctionExpression": {
        "isAsync", "typeParameters", "parameters", "getReturnType", "getBody",
    },
    "GeneratorFunctionExpression": {
        "isAsync", "typeParameters", "parameters", "getReturnType", "setReturnType",
        "getBody", "setBody",
    },
    "ReadonlyGeneratorFunctionExpression": {
        "isAsync", "typeParameters", "parameters", "getReturnType", "getBody",
    },
    "MatchExpression": {"getSubject", "setSubject", "arms"},
    "ReadonlyMatchExpression": {"getSubject", "arms"},
    "MatchArm": {"getPattern", "setPattern", "getGuard", "setGuard", "getBody", "setBody"},
    "ReadonlyMatchArm": {"getPattern", "getGuard", "getBody"},
    "AwaitExpression": {"getExpression", "setExpression"},
    "ReadonlyAwaitExpression": {"getExpression"},
    "YieldExpression": {"isDelegate", "getValue", "setValue"},
    "ReadonlyYieldExpression": {"isDelegate", "getValue"},
    "ImportExpression": {"getFrom", "setFrom"},
    "ReadonlyImportExpression": {"getFrom"},
    "QuoteExpression": {"getBody", "setBody"},
    "ReadonlyQuoteExpression": {"getBody"},
    "ReadonlyRegExpLiteral": {"getPattern", "getFlags"},
    "BlockStatement": {"statements"},
    "ReadonlyBlockStatement": {"statements"},
    "VariableStatement": {
        "getVariableKind", "setVariableKind", "isAwait", "isExported",
        "getPattern", "setPattern", "getType", "setType", "getInitializer", "setInitializer",
    },
    "ReadonlyVariableStatement": {
        "getVariableKind", "isAwait", "isExported", "getPattern", "getType", "getInitializer",
    },
    "TypeStatement": {
        "isExported", "getIdentifier", "setIdentifier", "typeParameters", "getType", "setType",
    },
    "ReadonlyTypeStatement": {"isExported", "getIdentifier", "typeParameters", "getType"},
    "IfStatement": {
        "getCondition", "setCondition", "getThenBranch", "setThenBranch",
        "getElseBranch", "setElseBranch",
    },
    "ReadonlyIfStatement": {"getCondition", "getThenBranch", "getElseBranch"},
    "IterationStatement": {"getLabel", "setLabel", "getBody", "setBody"},
    "ReadonlyIterationStatement": {"getLabel", "getBody"},
    "WhileStatement": {"getCondition", "setCondition"},
    "ReadonlyWhileStatement": {"getCondition"},
    "DoWhileStatement": {"getCondition", "setCondition"},
    "ReadonlyDoWhileStatement": {"getCondition"},
    "ForStatement": {
        "getInitializer", "setInitializer", "getCondition", "setCondition", "getUpdate", "setUpdate",
    },
    "ReadonlyForStatement": {"getInitializer", "getCondition", "getUpdate"},
    "ForInStatement": {
        "getBinding", "setBinding", "getExpression", "setExpression",
    },
    "ReadonlyForInStatement": {"getBinding", "getExpression"},
    "ForOfStatement": {
        "isAwait", "getBinding", "setBinding", "getExpression", "setExpression",
    },
    "ReadonlyForOfStatement": {"isAwait", "getBinding", "getExpression"},
    "ReturnStatement": {"getValue", "setValue"},
    "ReadonlyReturnStatement": {"getValue"},
    "BreakStatement": {"getLabel", "setLabel"},
    "ReadonlyBreakStatement": {"getLabel"},
    "ContinueStatement": {"getLabel", "setLabel"},
    "ReadonlyContinueStatement": {"getLabel"},
    "TryStatement": {"getBody", "setBody", "catches", "getFinally", "setFinally"},
    "ReadonlyTryStatement": {"getBody", "catches", "getFinally"},
    "CatchClause": {"getPattern", "setPattern", "getGuard", "setGuard", "getBody", "setBody"},
    "ReadonlyCatchClause": {"getPattern", "getGuard", "getBody"},
    "ExpressionStatement": {"getExpression", "setExpression"},
    "ReadonlyExpressionStatement": {"getExpression"},
    "ClassFieldDeclaration": {
        "getIdentifier", "setIdentifier", "getType", "setType", "getInitializer", "setInitializer",
        "getAccessModifier", "setAccessModifier", "isOptional", "isReadonly", "isStatic",
        "isAbstract", "isOverride", "annotations",
    },
    "ReadonlyClassFieldDeclaration": {
        "getIdentifier", "getType", "getInitializer", "getAccessModifier", "isOptional",
        "isReadonly", "isStatic", "isAbstract", "isOverride", "annotations",
    },
    "ClassMethodDeclaration": {
        "getIdentifier", "setIdentifier", "typeParameters", "parameters", "getReturnType",
        "setReturnType", "getBody", "setBody", "getAccessModifier", "setAccessModifier",
        "isStatic", "isAbstract", "isOverride", "isAsync", "isGenerator", "annotations",
    },
    "ReadonlyClassMethodDeclaration": {
        "getIdentifier", "typeParameters", "parameters", "getReturnType", "getBody",
        "getAccessModifier", "isStatic", "isAbstract", "isOverride", "isAsync", "isGenerator",
        "annotations",
    },
    "ClassGetterDeclaration": {
        "getIdentifier", "setIdentifier", "getReturnType", "setReturnType", "getBody", "setBody",
        "getAccessModifier", "setAccessModifier", "isStatic", "isAbstract", "isAsync",
        "annotations",
    },
    "ReadonlyClassGetterDeclaration": {
        "getIdentifier", "getReturnType", "getBody", "getAccessModifier", "isStatic", "isAbstract",
        "isAsync", "annotations",
    },
    "ClassSetterDeclaration": {
        "getIdentifier", "setIdentifier", "parameters", "getBody", "setBody", "getAccessModifier",
        "setAccessModifier", "isStatic", "isAbstract", "annotations",
    },
    "ReadonlyClassSetterDeclaration": {
        "getIdentifier", "parameters", "getBody", "getAccessModifier", "isStatic", "isAbstract",
        "annotations",
    },
    "ClassConstructorDeclaration": {
        "typeParameters", "parameters", "getBody", "setBody", "getAccessModifier",
        "setAccessModifier", "annotations",
    },
    "ReadonlyClassConstructorDeclaration": {
        "typeParameters", "parameters", "getBody", "getAccessModifier", "annotations",
    },
    "StaticBlockDeclaration": {"getBody", "setBody", "annotations"},
    "ReadonlyStaticBlockDeclaration": {"getBody", "annotations"},
    "InterfaceFieldDeclaration": {
        "getIdentifier", "setIdentifier", "getType", "setType", "isOptional", "isReadonly",
        "annotations",
    },
    "ReadonlyInterfaceFieldDeclaration": {
        "getIdentifier", "getType", "isOptional", "isReadonly", "annotations",
    },
    "InterfaceMethodDeclaration": {
        "getIdentifier", "setIdentifier", "typeParameters", "parameters", "getReturnType",
        "setReturnType", "getBody", "setBody", "isOptional", "isAsync", "isGenerator",
        "annotations",
    },
    "ReadonlyInterfaceMethodDeclaration": {
        "getIdentifier", "typeParameters", "parameters", "getReturnType", "getBody", "isOptional",
        "isAsync", "isGenerator", "annotations",
    },
    "InterfaceGetterDeclaration": {
        "getIdentifier", "setIdentifier", "getReturnType", "setReturnType", "getBody", "setBody",
        "annotations",
    },
    "ReadonlyInterfaceGetterDeclaration": {"getIdentifier", "getReturnType", "getBody", "annotations"},
    "InterfaceSetterDeclaration": {
        "getIdentifier", "setIdentifier", "parameters", "getBody", "setBody", "annotations",
    },
    "ReadonlyInterfaceSetterDeclaration": {"getIdentifier", "parameters", "getBody", "annotations"},
    "InterfaceCallSignature": {
        "typeParameters", "parameters", "getReturnType", "setReturnType", "annotations",
    },
    "ReadonlyInterfaceCallSignature": {"typeParameters", "parameters", "getReturnType", "annotations"},
    "InterfaceConstructSignature": {
        "typeParameters", "parameters", "getReturnType", "setReturnType", "annotations",
    },
    "ReadonlyInterfaceConstructSignature": {
        "typeParameters", "parameters", "getReturnType", "annotations",
    },
}
# Overloaded operations are tracked by exact normalized signature. Runtime
# support is intentionally narrower than the union in the declaration, and
# unsupported target shapes trap rather than fabricating a semantic answer.
IMPLEMENTED_OVERLOADS = {
    "TypeChecker": {
        "typeOf(expression:ReadonlyExpression):Optional<Type>",
        "typeOf(typeNode:ReadonlyTypeNode):Optional<Type>",
        "typeOf(target:|ReadonlyDeclaration|ReadonlyTypeStatement|ReadonlyVariableStatement|ReadonlyClassMember|ReadonlyInterfaceMember|ReadonlyParameter):Optional<Type>",
        "resolveDeclaration(identifier:ReadonlyIdentifier):Optional<ReadonlyNode>",
        "resolveDeclaration(qualifiedName:ReadonlyQualifiedName):Optional<ReadonlyNode>",
        "resolveDeclaration(typeReference:ReadonlyTypeReference):Optional<ReadonlyNode>",
        "getImportedSourceFile(from:String,relativeTo?:ReadonlySourceFile):Optional<ReadonlySourceFile>",
        "getAnnotations(target:|ReadonlyDeclaration|ReadonlyClassMember|ReadonlyInterfaceMember|ReadonlyParameter):ReadonlyArray<ReadonlyAnnotation>",
    },
}
IMPLEMENTED_FACTORIES = {
    "Identifier",
    "IntLiteral",
    "StringLiteral",
    "BooleanLiteral",
    "FloatLiteral",
    "NullLiteral",
    "UndefinedLiteral",
    "Diagnostic",
    "QualifiedName",
    "TypeReference",
    "UnionType",
    "IntersectionType",
    "ArrayType",
    "TupleElement",
    "TupleType",
    "LiteralType",
    "KeywordType",
    "TypeQuery",
    "IndexedAccessType",
    "InferType",
    "TypeMatch",
    "TypeMatchArm",
    "ConditionalType",
    "ParenthesizedType",
    "IdentifierPattern",
    "WildcardPattern",
    "LiteralPattern",
    "FloatConstantPattern",
    "TypePattern",
    "OrPattern",
    "ArrayPattern",
    "EnumPattern",
    "RegExpLiteral",
    "ParenthesizedExpression",
    "UnaryExpression",
    "UpdateExpression",
    "BinaryExpression",
    "AssignmentExpression",
    "ConditionalExpression",
    "InstanceOfExpression",
    "AsExpression",
    "MemberExpression",
    "IndexExpression",
    "CallExpression",
    "SpreadExpression",
    "Interpolation",
    "Annotation",
    "Parameter",
    "TypeParameter",
    "ArrayLiteral",
    "TemplateLiteral",
    "ArrowFunctionExpression",
    "GeneratorFunctionExpression",
    "MatchExpression",
    "MatchArm",
    "AwaitExpression",
    "YieldExpression",
    "ImportExpression",
    "QuoteExpression",
    "ThisExpression",
    "SuperExpression",
    "BlockStatement",
    "VariableStatement",
    "TypeStatement",
    "IfStatement",
    "WhileStatement",
    "DoWhileStatement",
    "ForStatement",
    "ForInStatement",
    "ForOfStatement",
    "ReturnStatement",
    "BreakStatement",
    "ContinueStatement",
    "TryStatement",
    "CatchClause",
    "ExpressionStatement",
    "ClassFieldDeclaration",
    "ClassDeclaration",
    "InterfaceDeclaration",
    "EnumDeclaration",
    "EnumMember",
    "TypeDeclaration",
    "FunctionDeclaration",
    "NamespaceDeclaration",
    "AnnotationDeclaration",
    "MacroDeclaration",
    "DeclareGlobalDeclaration",
    "ImportDeclaration",
    "ImportSpecifier",
    "ExportDeclaration",
    "ExportSpecifier",
    "ExportDefaultDeclaration",
    "ClassMethodDeclaration",
    "ClassGetterDeclaration",
    "ClassSetterDeclaration",
    "ClassConstructorDeclaration",
    "StaticBlockDeclaration",
    "InterfaceFieldDeclaration",
    "InterfaceMethodDeclaration",
    "InterfaceGetterDeclaration",
    "InterfaceSetterDeclaration",
    "InterfaceCallSignature",
    "InterfaceConstructSignature",
}
IMPLEMENTED_ENUMS = {
    "AccessModifier",
    "VariableKind",
    "UnaryOperator",
    "UpdateOperator",
    "BinaryOperator",
    "AssignmentOperator",
    "KeywordTypeKind",
    "FloatConstantKind",
    "DiagnosticSeverity",
}
IMPLEMENTED_FUNCTIONS = {"useMacroContext"}


def status(supported: bool) -> str:
    return "implemented" if supported else "unsupported"


def signature_key(signature: str) -> str:
    return "".join(signature.split())


def member_rows(body: str) -> list[dict]:
    """Capture complete overload signatures without treating parameters as fields."""
    rows: list[dict] = []
    lines = iter(line.strip() for line in body.splitlines() if line.strip())
    for text in lines:
        if method := re.match(r"(\w+)\??\s*\(", text):
            depth = text.count("(") - text.count(")")
            while depth > 0:
                tail = next(lines)
                depth += tail.count("(") - tail.count(")")
                text += " " + tail
            rows.append({"name": method[1], "kind": "method",
                         "signature": text.rstrip(";"), "writable": False})
        elif prop := re.fullmatch(r"(readonly\s+)?(\w+)\??\s*:\s*.+", text):
            rows.append({"name": prop[2], "kind": "property",
                         "signature": text.rstrip(";"), "writable": not bool(prop[1])})
        else:
            raise ValueError(f"Unrecognized interface member: {text!r}")
    return rows


def source_lines(text: str) -> list[str]:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return [re.sub(r"//.*", "", line) for line in text.splitlines()]


def block_end(lines: list[str], start: int) -> int:
    depth = 0
    for index in range(start, len(lines)):
        line = re.sub(r'"(?:\\.|[^"\\])*"', '""', lines[index])
        depth += line.count("{") - line.count("}")
        if depth == 0:
            return index
    raise ValueError(f"Unclosed declaration at line {start + 1}")


def scan(lines: list[str], namespace: str = "") -> dict[str, list]:
    rows: dict[str, list] = {key: [] for key in ("interfaces", "enums", "functions", "namespaces", "factories")}
    index = 0
    while index < len(lines):
        line = lines[index].strip()
        if match := re.match(r"export (interface|enum|namespace) (\w+)(?:<[^>]+>)?(?:\s+extends\s+([^{]+))?\s*\{(.*)", line):
            kind, short, bases, inline = match.groups()
            name = namespace + short
            stop = block_end(lines, index)
            body = lines[index + 1:stop] if stop > index else [inline.rsplit("}", 1)[0]]
            if kind == "interface":
                rows["interfaces"].append({"name": name,
                    "extends": [base.strip().split("<")[0] for base in (bases or "").split(",") if base.strip()],
                    "members": member_rows("\n".join(body))})
            elif kind == "enum":
                variants = []
                value = -1
                for entry in ",".join(item.strip().rstrip(",") for item in body if item.strip()).split(","):
                    variant = re.fullmatch(r"\s*(\w+)(?:\s*=\s*(-?\d+))?\s*", entry)
                    if not variant:
                        raise ValueError(f"Unrecognized enum variant for {name}: {entry!r}")
                    value = int(variant[2]) if variant[2] is not None else value + 1
                    variants.append({"name": variant[1], "value": value})
                rows["enums"].append({"name": name, "variants": variants,
                                       "status": status(name in IMPLEMENTED_ENUMS)})
            else:
                rows["namespaces"].append(name)
                for key, entries in scan(body, name + ".").items():
                    rows[key].extend(entries)
            index = stop + 1
            continue
        if match := re.match(r"export function (\w+)\s*\(", line):
            name = namespace + match[1]
            if namespace and match[1] == "create":
                rows["factories"].append({"operation": name, "signature": line.rstrip(";"),
                                          "status": status(namespace[:-1] in IMPLEMENTED_FACTORIES)})
            else:
                rows["functions"].append({"name": name, "signature": line.rstrip(";"),
                                          "status": status(name in IMPLEMENTED_FUNCTIONS)})
        index += 1
    return rows


def extract(raw: bytes) -> dict:
    rows = scan(source_lines(raw.decode()))
    interfaces = rows["interfaces"]
    by_name = {row["name"]: row for row in interfaces}
    # Include the direct imported bases; they contribute inherited API, not
    # additional std/ast factory rows or runtime kinds.
    for file, names in (("types", {"Cloneable"}), ("operator", {"Equatable", "Comparable"})):
        lines = source_lines((STDLIB / f"{file}.d.tsp").read_text())
        for index, line in enumerate(lines):
            if match := re.match(r"export interface (\w+)\b", line):
                if match[1] in names:
                    row, = scan(lines[index:block_end(lines, index) + 1])["interfaces"]
                    by_name[row["name"]] = row

    factories = {row["operation"].removesuffix(".create"): row for row in rows["factories"]}
    assert factories.keys() <= by_name.keys(), "unowned factory declaration"
    assert IMPLEMENTED_FACTORIES <= factories.keys(), "stale implemented factory status"
    assert IMPLEMENTED_ENUMS <= {row["name"] for row in rows["enums"]}, "stale implemented enum status"
    assert IMPLEMENTED_FUNCTIONS <= {row["name"] for row in rows["functions"]}, "stale implemented function status"
    assert IMPLEMENTED_MEMBERS.keys() <= {row["name"] for row in interfaces}, "stale implemented interface status"
    for row in interfaces:
        inherited = []
        pending = list(row["extends"])
        visited = {row["name"]}
        while pending:
            parent = pending.pop(0)
            if parent in visited:
                continue
            visited.add(parent)
            base = by_name[parent]
            inherited.extend({"from": parent, **member} for member in base["members"])
            pending.extend(base["extends"])
        row["inherited"] = inherited
        row["inheritsNode"] = bool(visited & {"Node", "ReadonlyNode"})
        row["factory"] = factories.get(row["name"], None)
        supported = IMPLEMENTED_MEMBERS.get(row["name"], set())
        overloads = IMPLEMENTED_OVERLOADS.get(row["name"], set())
        assert supported <= {member["name"] for member in row["members"] + inherited}, row["name"]
        if row["inheritsNode"]:
            supported = supported | BASE_METHODS
        for member in row["members"] + inherited:
            if "from" in member:
                owner = member["from"]
                owner_supported = IMPLEMENTED_MEMBERS.get(owner, set())
                if member["name"] in BASE_METHODS:
                    member_status = True
                elif owner in IMPLEMENTED_OVERLOADS:
                    # Inherited overloads use the implementation status of the
                    # interface that declared them, not the child interface.
                    member_status = (
                        signature_key(member["signature"])
                        in IMPLEMENTED_OVERLOADS[owner]
                    )
                else:
                    # Abstract protocol bases can leave an operation to the
                    # concrete child (for example, Type.equals/compareTo).
                    member_status = (
                        member["name"] in owner_supported
                        or member["name"] in supported
                    )
                    if row["name"] in IMPLEMENTED_OVERLOADS:
                        member_status = member_status or (
                            signature_key(member["signature"]) in overloads
                        )
            else:
                member_status = member["name"] in supported
                if row["name"] in IMPLEMENTED_OVERLOADS:
                    member_status = signature_key(member["signature"]) in overloads
            member["status"] = status(member_status)

    readonly = sum(row["name"].split(".")[-1].startswith("Readonly") for row in interfaces)
    direct = [member for row in interfaces for member in row["members"]]
    inherited = [member for row in interfaces for member in row["inherited"]]
    return {
        "schema": 1,
        "source": "stdlib/std/ast.d.tsp",
        "sourceSha256": hashlib.sha256(raw).hexdigest(),
        **rows,
        "counts": {
            "interfaces": len(interfaces),
            "runtimeKinds": len(interfaces) - readonly,
            "readonlyInterfaces": readonly,
            "factories": len(rows["factories"]),
            "implementedFactories": len(IMPLEMENTED_FACTORIES),
            "unsupportedFactories": len(rows["factories"]) - len(IMPLEMENTED_FACTORIES),
            "enums": len(rows["enums"]),
            "implementedEnums": len(IMPLEMENTED_ENUMS),
            "functions": len(rows["functions"]),
            "implementedFunctions": len(IMPLEMENTED_FUNCTIONS),
            "directMemberRows": len(direct),
            "implementedDirectMemberRows": sum(m["status"] == "implemented" for m in direct),
            "inheritedMemberRows": len(inherited),
            "implementedInheritedMemberRows": sum(m["status"] == "implemented" for m in inherited),
        },
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the checked-in manifest is stale")
    args = parser.parse_args()
    manifest = extract(SOURCE.read_bytes())
    text = json.dumps(manifest, indent=2, ensure_ascii=False) + "\n"
    if args.check:
        if not MANIFEST.exists() or MANIFEST.read_text() != text:
            raise SystemExit("contract_manifest.json is stale; run tools/extract_ast_contract.py")
    else:
        MANIFEST.write_text(text)
        print(json.dumps(manifest["counts"], indent=2))


if __name__ == "__main__":
    main()
