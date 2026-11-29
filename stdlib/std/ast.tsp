//! Compiler AST standard library module (`std/ast`).
//!
//! This file is an ambient declaration surface. Public AST nodes are
//! interfaces; concrete nodes are managed internally by the compiler. Node
//! construction is exposed only through independent `createXxx()` factories.
//!
//! Factory parameter lists and concrete AST fields are intentionally left as
//! variadic signatures because v0.1.57 does not finalize them.

/** Root interface for all syntax nodes. */
export interface Node {}

/** Syntax node representing a declaration. */
export interface Declaration extends Node {}

/** Syntax node representing an expression. */
export interface Expression extends Node {}

/** Syntax node representing a statement. */
export interface Statement extends Node {}

/** Syntax node representing a type. */
export interface TypeNode extends Node {}

/** Syntax node representing a binding pattern. */
export interface Pattern extends Node {}

/** Root syntax node representing a parsed source file. */
export interface SourceFile extends Node {}

/** Compiler diagnostic value. */
export interface Diagnostic {}

/** Identifier expression node. */
export interface Identifier extends Expression {}

/** Literal expression node. */
export interface Literal extends Expression {}

/** Annotation node. */
export interface Annotation extends Node {}

/** Class declaration node. */
export interface ClassDeclaration extends Declaration {}

/** Function declaration node. */
export interface FunctionDeclaration extends Declaration {}

/** Method declaration node. */
export interface MethodDeclaration extends Declaration {}

/** Interface declaration node. */
export interface InterfaceDeclaration extends Declaration {}

/** Enum declaration node. */
export interface EnumDeclaration extends Declaration {}

/** Type alias declaration node. */
export interface TypeAliasDeclaration extends Declaration {}

/** Namespace declaration node. */
export interface NamespaceDeclaration extends Declaration {}

/** Annotation declaration node. */
export interface AnnotationDeclaration extends Declaration {}

/** Macro declaration node. */
export interface MacroDeclaration extends Declaration {}

/** Import declaration node. */
export interface ImportDeclaration extends Statement {}

/** Export declaration node. */
export interface ExportDeclaration extends Statement {}

/** Type reference node. */
export interface TypeReference extends TypeNode {}

/** Call expression node. */
export interface CallExpression extends Expression {}

/** Arrow function expression node. */
export interface ArrowFunctionExpression extends Expression {}

/** Return statement node. */
export interface ReturnStatement extends Statement {}

/** Block statement node. */
export interface BlockStatement extends Statement {}

/** Minimal type-checker interface exposed to macros. */
export interface TypeChecker {}

/** Minimal macro execution context exposed to macros. */
export interface MacroContext {
  /** Returns the type checker for the current compilation. */
  getTypeChecker(): TypeChecker

  /** Returns the source file containing the macro invocation. */
  getSourceFile(): SourceFile

  /** Reports a diagnostic from the macro. */
  report(diagnostic: Diagnostic): void
}

/** Creates an identifier node. */
export declare function createIdentifier(...args): Identifier

/** Creates an annotation node. */
export declare function createAnnotation(...args): Annotation

/** Creates a class declaration node. */
export declare function createClassDeclaration(...args): ClassDeclaration

/** Creates an interface declaration node. */
export declare function createInterfaceDeclaration(...args): InterfaceDeclaration

/** Creates an enum declaration node. */
export declare function createEnumDeclaration(...args): EnumDeclaration

/** Creates a type alias declaration node. */
export declare function createTypeAliasDeclaration(...args): TypeAliasDeclaration

/** Creates a namespace declaration node. */
export declare function createNamespaceDeclaration(...args): NamespaceDeclaration

/** Creates an import declaration node. */
export declare function createImportDeclaration(...args): ImportDeclaration

/** Creates an export declaration node. */
export declare function createExportDeclaration(...args): ExportDeclaration

/** Creates a function declaration node. */
export declare function createFunctionDeclaration(...args): FunctionDeclaration

/** Creates a type reference node. */
export declare function createTypeReference(...args): TypeReference

/** Creates a call expression node. */
export declare function createCallExpression(...args): CallExpression

/** Creates an arrow function expression node. */
export declare function createArrowFunctionExpression(...args): ArrowFunctionExpression

/** Creates a return statement node. */
export declare function createReturnStatement(...args): ReturnStatement

/** Creates a block statement node. */
export declare function createBlockStatement(...args): BlockStatement

/**
 * Parses source text into a syntax node. `source` is the text to parse and
 * `category` selects the expected AST category; `...args` are reserved for
 * parser options that are not finalized in v0.1.57.
 */
export declare function parseAst(...args): Node

/** Returns the macro context for the currently executing macro. */
export declare function useMacroContext(): MacroContext

/**
 * Built-in macro that marks a declaration as transparent.
 * Recognized by compiler declaration identity, not by source name.
 */
export declare macro Transparent

/**
 * Built-in macro that controls compile-time/runtime evaluation.
 * Recognized by compiler declaration identity, not by source name.
 */
export declare macro Evaluation

/**
 * Built-in macro that selects a target platform.
 * Recognized by compiler declaration identity, not by source name.
 */
export declare macro Platform

/**
 * Built-in macro that selects a target architecture.
 * Recognized by compiler declaration identity, not by source name.
 */
export declare macro Architecture
