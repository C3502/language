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

/** Binding pattern node. */
export interface BindingPattern extends Pattern {}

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

/** Class method declaration node. */
export interface MethodDeclaration extends ClassMember {}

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

/** Global declaration node. */
export interface DeclareGlobalDeclaration extends Declaration {}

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

/** Parsed source-file node category used by `parseAst`. */
export interface SourceFileNode extends Node {}

/** Shared category for class member nodes. */
export interface ClassMember extends Node {}

/** Shared category for interface member nodes. */
export interface InterfaceMember extends Node {}

/** Parameter node category. */
export interface Parameter extends Node {}

/** Array type node. */
export interface ArrayType extends TypeNode {}

/** Tuple type node. */
export interface TupleType extends TypeNode {}

/** Literal type node. */
export interface LiteralType extends TypeNode {}

/** Type query node. */
export interface TypeQuery extends TypeNode {}

/** Conditional type node. */
export interface ConditionalType extends TypeNode {}

/** Mapped type node. */
export interface MappedType extends TypeNode {}

/** Template literal type node. */
export interface TemplateLiteralType extends TypeNode {}

/** Function type node. */
export interface FunctionType extends TypeNode {}

/** Object type node. */
export interface ObjectType extends TypeNode {}

/** Indexed access type node. */
export interface IndexedAccessType extends TypeNode {}

/** Type match expression node. */
export interface TypeMatchExpression extends TypeNode {}

/** Variable statement node. */
export interface VariableStatement extends Statement {}

/** If statement node. */
export interface IfStatement extends Statement {}

/** While statement node. */
export interface WhileStatement extends Statement {}

/** Do-while statement node. */
export interface DoWhileStatement extends Statement {}

/** For statement node. */
export interface ForStatement extends Statement {}

/** For-in statement node. */
export interface ForInStatement extends Statement {}

/** For-of statement node. */
export interface ForOfStatement extends Statement {}

/** Break statement node. */
export interface BreakStatement extends Statement {}

/** Continue statement node. */
export interface ContinueStatement extends Statement {}

/** Try statement node. */
export interface TryStatement extends Statement {}

/** Using statement node. */
export interface UsingStatement extends Statement {}

/** Expression statement node. */
export interface ExpressionStatement extends Statement {}

/** Empty statement node. */
export interface EmptyStatement extends Statement {}

/** Class field declaration node. */
export interface ClassFieldDeclaration extends ClassMember {}

/** Class getter declaration node. */
export interface ClassGetterDeclaration extends ClassMember {}

/** Class setter declaration node. */
export interface ClassSetterDeclaration extends ClassMember {}

/** Class constructor declaration node. */
export interface ClassConstructorDeclaration extends ClassMember {}

/** Index signature declaration node. */
export interface IndexSignatureDeclaration extends ClassMember {}

/** Static block declaration node. */
export interface StaticBlockDeclaration extends ClassMember {}

/** Interface field declaration node. */
export interface InterfaceFieldDeclaration extends InterfaceMember {}

/** Interface method declaration node. */
export interface InterfaceMethodDeclaration extends InterfaceMember {}

/** Interface getter declaration node. */
export interface InterfaceGetterDeclaration extends InterfaceMember {}

/** Interface setter declaration node. */
export interface InterfaceSetterDeclaration extends InterfaceMember {}

/** Interface call signature node. */
export interface InterfaceCallSignature extends InterfaceMember {}

/** Interface construct signature node. */
export interface InterfaceConstructSignature extends InterfaceMember {}

/** Interface return declaration node. */
export interface InterfaceReturnDeclaration extends InterfaceMember {}

/** Type pattern node. */
export interface TypePattern extends Pattern {}

/** Alternative pattern node. */
export interface OrPattern extends Pattern {}

/** Array pattern node. */
export interface ArrayPattern extends Pattern {}

/** Enum variant pattern node. */
export interface EnumPattern extends Pattern {}

/** Wildcard pattern node. */
export interface WildcardPattern extends Pattern {}

/** Array hole pattern node. */
export interface HolePattern extends Pattern {}

/** Rest pattern node. */
export interface RestPattern extends Pattern {}

/** Literal pattern node. */
export interface LiteralPattern extends Pattern {}

/** Special constant pattern node. */
export interface SpecialConstantPattern extends Pattern {}

/** Number literal expression node. */
export interface NumberLiteral extends Literal {}

/** String literal expression node. */
export interface StringLiteral extends Literal {}

/** Boolean literal expression node. */
export interface BooleanLiteral extends Literal {}

/** BigInt literal expression node. */
export interface BigIntLiteral extends Literal {}

/** Null literal expression node. */
export interface NullLiteral extends Literal {}

/** Undefined literal expression node. */
export interface UndefinedLiteral extends Literal {}

/** `this` expression node. */
export interface ThisExpression extends Expression {}

/** `super` expression node. */
export interface SuperExpression extends Expression {}

/** Unary expression node. */
export interface UnaryExpression extends Expression {}

/** Update expression node. */
export interface UpdateExpression extends Expression {}

/** Binary expression node. */
export interface BinaryExpression extends Expression {}

/** `instanceof` expression node. */
export interface InstanceOfExpression extends Expression {}

/** Conditional expression node. */
export interface ConditionalExpression extends Expression {}

/** Assignment expression node. */
export interface AssignmentExpression extends Expression {}

/** Constructor call expression node. */
export interface NewExpression extends Expression {}

/** Await expression node. */
export interface AwaitExpression extends Expression {}

/** Yield expression node. */
export interface YieldExpression extends Expression {}

/** Dynamic import expression node. */
export interface ImportExpression extends Expression {}

/** Type assertion expression node. */
export interface AsExpression extends Expression {}

/** Annotation expression node. */
export interface AnnotationExpression extends Expression {}

/** Array literal expression node. */
export interface ArrayLiteral extends Expression {}

/** Member access expression node. */
export interface MemberExpression extends Expression {}

/** Index access expression node. */
export interface IndexExpression extends Expression {}

/** Function expression node. */
export interface FunctionExpression extends Expression {}

/** Class expression node. */
export interface ClassExpression extends Expression {}

/** Quote expression node. */
export interface QuoteExpression extends Expression {}

/** Match expression node. */
export interface MatchExpression extends Expression {}

/** Template literal expression node. */
export interface TemplateLiteral extends Expression {}

/** Parenthesized expression node. */
export interface ParenthesizedExpression extends Expression {}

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
