//! Compiler AST standard library module (`std/ast`).
//!
//! This module is the compile-time AST surface used by macros. Public AST
//! nodes are interfaces; concrete nodes are managed internally by the compiler.
//! Node construction is exposed only through independent `createXxx()`
//! factories, `parseAst`, or `quote`; there is no public constructor or
//! NodeFactory object.
//!
//! v0.1.59 fixes the category hierarchy, factory identities and return
//! categories, the minimal `MacroContext`, and the exported identities of
//! `SyntaxKind` and semantic `Type`. The readonly fields below describe what
//! the current macro interpreter can read. The complete node schema,
//! `SyntaxKind` taxonomy, semantic type operations, factory parameters, and
//! node update APIs remain deferred.
//!
//! @example
//! ```tsp
//! import type { ClassDeclaration } from "std/ast"
//! import { createIdentifier } from "std/ast"
//!
//! const name = createIdentifier("User")
//! const declaration: ClassDeclaration = quote {
//!   class ${name} {}
//! }
//! ```

import type { Optional } from "std"

/**
 * Root interface for all compiler-produced syntax nodes.
 *
 * Nodes are compile-time values owned by the macro system. The v0.1.59
 * contract intentionally exposes no fields, constructor, or mutation API;
 * obtain nodes from `quote`, `parseAst`, or an independent `createXxx()`
 * factory. Do not rely on object identity, property enumeration, or a
 * runtime object representation.
 */
export interface Node {}

/**
 * Opaque identity for a syntax category.
 *
 * A `SyntaxKind` classifies AST syntax. It is not a `TypeNode` and it is not a
 * resolved semantic `Type`. v0.1.59 fixes only this exported identity; the
 * member taxonomy, numeric or string encodings, and node category accessors
 * remain intentionally unspecified.
 */
export interface SyntaxKind {}

/**
 * Root interface for source-level declarations.
 *
 * A declaration introduces an entity such as a class, function, type, import,
 * or namespace. Each concrete declaration interface lists the fields the
 * macro interpreter can read for that category.
 */
export interface Declaration extends Node {}

/**
 * Root interface for nodes in expression position.
 *
 * An expression node describes source syntax; it is not the result of
 * evaluating that syntax during macro execution.
 */
export interface Expression extends Node {}

/**
 * Root interface for nodes in statement position.
 *
 * Statements occupy ordered positions in modules, blocks, and other statement
 * lists. Only the category relationship is fixed in v0.1.59.
 */
export interface Statement extends Node {}

/**
 * Root interface for nodes in type position.
 *
 * Annotating a variable as `TypeNode` selects type syntax for its `quote`
 * initializer. Semantic queries return the separate `Type` interface through
 * `TypeChecker`.
 *
 * @example `const type: TypeNode = quote { Array<String> }`
 */
export interface TypeNode extends Node {}

/**
 * Opaque resolved semantic type.
 *
 * `Type` represents the result of semantic analysis, not the written type
 * syntax represented by `TypeNode` or `TypeReference`. v0.1.59 fixes only this
 * identity: fields, type arguments, relationships, formatting, and operations
 * on semantic types remain deferred. Obtain a `Type` from a `TypeChecker`
 * query and do not construct one directly.
 */
export interface Type {}

/**
 * Root interface for match and destructuring patterns.
 *
 * Patterns describe which input values are accepted and may bind names.
 * Concrete matching behavior and fields remain unspecified in v0.1.59.
 */
export interface Pattern extends Node {}

/**
 * Pattern category that introduces a binding for a matched value.
 *
 * This category groups name-binding syntax. Its payload, scope rules, and
 * source range are part of the deferred AST schema.
 */
export interface BindingPattern extends Pattern {}

/**
 * Source file containing the current macro invocation.
 *
 * `MacroContext.getSourceFile()` supplies the invocation module's metadata.
 * Files produced by `parseAst` or `quote` support only `statementCount` and
 * `statements`, including when annotated as `SourceFile`.
 */
export interface SourceFile extends Node {
  /**
   * Number of top-level statements.
   */
  readonly statementCount: Number

  /**
   * Top-level statements in source order.
   */
  readonly statements: Statement[]

  /**
   * Path of the invocation module, or its specifier for an in-memory module.
   */
  readonly path: String

  /**
   * Source text of the invocation module.
   */
  readonly text: String

  /**
   * Number of macros in the invocation module.
   */
  readonly macroCount: Number

  /**
   * Number of functions in the invocation module.
   */
  readonly functionCount: Number

  /**
   * Compiler-generated summary of the invocation module's syntax.
   */
  readonly astSummary: String
}

/**
 * Compiler diagnostic value accepted by `MacroContext.report()`.
 *
 * Macros can read the message and optional code before reporting a diagnostic.
 * Severity and source-location details remain compiler-managed.
 */
export interface Diagnostic {
  /**
   * Text reported to the user.
   */
  readonly message: String

  /**
   * Code supplied with the diagnostic, or `undefined` when omitted.
   */
  readonly code: Optional<String>
}

/**
 * Expression node for an identifier reference.
 *
 * The node identifies a source-level name; binding resolution and source-range
 * access are not exposed by the v0.1.59 AST contract.
 */
export interface Identifier extends Expression {
  /**
   * Spelling of the identifier.
   */
  readonly name: String
}

/**
 * Base category for literal expressions.
 *
 * Concrete literal kinds such as `NumberLiteral`, `StringLiteral`, and
 * `NullLiteral` extend this interface. Literal payload access is deferred.
 */
export interface Literal extends Expression {}

/**
 * Node representing an annotation use.
 *
 * It associates an annotation identity and arguments with a declaration or
 * another supported target. Target matching and argument fields are deferred.
 */
export interface Annotation extends Node {}

/**
 * Declaration node for a class.
 *
 * The interpreter exposes the class name, members, and type parameter defaults.
 */
export interface ClassDeclaration extends Declaration {
  /**
   * Declared class name.
   */
  readonly name: Identifier

  /**
   * Class members in source order.
   */
  readonly members: ClassMember[]

  /**
   * Default type nodes of parameters that declare a default, in source order.
   */
  readonly typeParameters: TypeNode[]
}

/**
 * Declaration node for a named function.
 */
export interface FunctionDeclaration extends Declaration {
  /**
   * Declared function name.
   */
  readonly name: Identifier

  /**
   * Parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Explicit return type, or `undefined` when omitted.
   */
  readonly returnType: Optional<TypeNode>

  /**
   * Block containing the function's statements.
   */
  readonly body: BlockStatement
}

/**
 * Class member node for a method declaration.
 *
 * This is the member declaration category used by class bodies. It is distinct
 * from `FunctionDeclaration` and `FunctionExpression`.
 */
export interface MethodDeclaration extends ClassMember {
  /**
   * Identifier, literal, or computed expression naming the method.
   */
  readonly name: Expression

  /**
   * Parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Explicit return type, or `undefined` when omitted.
   */
  readonly returnType: Optional<TypeNode>

  /**
   * Block containing the method's statements.
   */
  readonly body: BlockStatement
}

/**
 * Declaration node for an interface.
 */
export interface InterfaceDeclaration extends Declaration {
  /**
   * Declared interface name.
   */
  readonly name: Identifier

  /**
   * Base types in the order written in the extends clause.
   */
  readonly extends: TypeNode[]
}

/**
 * Declaration node for a transparent, constant, or tagged enum.
 *
 * The concrete enum form and member representation are intentionally omitted
 * until the enum AST contract is finalized.
 */
export interface EnumDeclaration extends Declaration {}

/**
 * Declaration node for a type alias.
 *
 * The alias target is represented as type syntax, not as a resolved semantic
 * type. Field access and type-parameter details are deferred.
 */
export interface TypeAliasDeclaration extends Declaration {}

/**
 * Declaration node for a namespace.
 *
 * Namespace body contents and source ranges are not exposed by the v0.1.59
 * public AST contract.
 */
export interface NamespaceDeclaration extends Declaration {}

/**
 * Declaration node for a user-defined annotation.
 *
 * Annotation targets, retention, repeatability, inheritance, and constructor
 * shape remain compiler-managed and are not fields of this interface yet.
 */
export interface AnnotationDeclaration extends Declaration {}

/**
 * Declaration node for a compile-time macro.
 *
 * A macro declaration is a module-level compile-time entity and has no runtime
 * value. Its parameter and body fields remain deferred.
 */
export interface MacroDeclaration extends Declaration {}

/**
 * Declaration node for a `declare global` block.
 *
 * The block contributes ambient declarations; its member list is not part of
 * the v0.1.59 public schema.
 */
export interface DeclareGlobalDeclaration extends Declaration {}

/**
 * Statement node for a static import declaration.
 *
 * This includes named, default, namespace, side-effect, and `import type`
 * forms. A user macro can target this node through its first parameter type;
 * dynamic `import()` is represented by `ImportExpression` instead.
 */
export interface ImportDeclaration extends Statement {
  /**
   * Module specifier from the import's string literal.
   */
  readonly source: String
}

/**
 * Statement node for an export declaration.
 *
 * It covers declaration exports and re-export forms. Export targets, aliases,
 * and type-only flags are not exposed until the AST schema is finalized.
 */
export interface ExportDeclaration extends Statement {}

/**
 * Type node that names a type, optionally through a qualified name and type
 * arguments.
 *
 * The interpreter supports field reads on unqualified references only.
 */
export interface TypeReference extends TypeNode {
  /**
   * Identifier naming the unqualified type.
   */
  readonly name: Identifier

  /**
   * Type arguments of the unqualified reference, in source order.
   */
  readonly arguments: TypeNode[]
}

/**
 * Expression node for a call expression.
 *
 * Creating or inspecting this node does not execute the callee during macro
 * expansion. Argument and callee fields remain deferred.
 */
export interface CallExpression extends Expression {}

/**
 * Expression node for an arrow function.
 *
 * Arrow parameters, body, and captured lexical context are not exposed as
 * public fields in v0.1.59.
 */
export interface ArrowFunctionExpression extends Expression {}

/**
 * Statement node for a `return` statement.
 *
 * The returned expression, if any, and its source range remain deferred.
 */
export interface ReturnStatement extends Statement {}

/**
 * Statement node for a braced block.
 */
export interface BlockStatement extends Statement {
  /**
   * Statements in the order they appear in the block.
   */
  readonly statements: Statement[]
}

/**
 * Syntax of a source file produced by `parseAst` or `quote`.
 */
export interface SourceFileNode extends Node {
  /**
   * Number of top-level statements.
   */
  readonly statementCount: Number

  /**
   * Top-level statements in source order.
   */
  readonly statements: Statement[]
}

/**
 * Shared category for class member nodes.
 *
 * Methods, fields, accessors, the constructor, index signatures, and static
 * blocks extend this interface.
 */
export interface ClassMember extends Node {}

/**
 * Shared category for interface member nodes.
 *
 * Fields, methods, accessors, call/construct signatures, and return
 * declarations extend this interface.
 */
export interface InterfaceMember extends Node {}

/**
 * Node category for a function, method, constructor, or macro parameter.
 */
export interface Parameter extends Node {
  /**
   * Explicit parameter type, or `undefined` when omitted.
   */
  readonly type: Optional<TypeNode>
}

/**
 * Type node for array type syntax.
 *
 * It records an element type in type position; element and length semantics
 * are determined during semantic analysis, not by this node alone.
 */
export interface ArrayType extends TypeNode {}

/**
 * Type node for tuple type syntax.
 *
 * The ordered element list, optional elements, and rest element representation
 * remain deferred and are not public fields in v0.1.59.
 */
export interface TupleType extends TypeNode {}

/**
 * Type node denoting a specific literal value.
 *
 * The literal payload is not exposed until the common literal AST schema is
 * finalized.
 */
export interface LiteralType extends TypeNode {}

/**
 * Type node that queries the type of a value from type position.
 *
 * This is a compile-time type query; it does not perform a runtime `typeof`
 * operation or evaluate the referenced value.
 */
export interface TypeQuery extends TypeNode {}

/**
 * Type node for conditional type syntax.
 *
 * Selection among its branches is a compile-time type computation. Branch
 * storage and inference details are not public in v0.1.59.
 */
export interface ConditionalType extends TypeNode {}

/**
 * Type node for mapped type syntax.
 *
 * Key remapping, modifiers, and the mapped value type remain compiler-managed
 * until the type-node schema is finalized.
 */
export interface MappedType extends TypeNode {}

/**
 * Type node for template-literal type syntax.
 *
 * Interpolated type parts are represented by compiler internals; no string
 * concatenation occurs when this node is created.
 */
export interface TemplateLiteralType extends TypeNode {}

/**
 * Type node for a function type.
 *
 * Its parameter list, return type, and generic parameters are part of the
 * deferred type-node schema.
 */
export interface FunctionType extends TypeNode {}

/**
 * Type node for object type syntax.
 *
 * Object members and index signatures are not exposed through v0.1.59.
 */
export interface ObjectType extends TypeNode {}

/**
 * Type node for indexed access type syntax.
 *
 * The object type and index type are resolved later by semantic analysis; the
 * node itself only represents the syntax.
 */
export interface IndexedAccessType extends TypeNode {}

/**
 * Type node for a type-level `match` expression.
 *
 * It selects a compile-time branch using type patterns. Type evaluation is not
 * performed while the node is constructed.
 */
export interface TypeMatchExpression extends TypeNode {}

/**
 * Statement node for a lexical variable declaration.
 *
 * It covers `let` and `const` bindings; `using` declarations use
 * `UsingStatement`. Declarators and initializers are not exposed in v0.1.59.
 */
export interface VariableStatement extends Statement {}

/**
 * Statement node for an `if` statement.
 *
 * The condition, consequent branch, and optional alternative branch remain
 * part of the deferred AST schema.
 */
export interface IfStatement extends Statement {}

/**
 * Statement node for a `while` loop.
 *
 * Its condition and body are not exposed through v0.1.59.
 */
export interface WhileStatement extends Statement {}

/**
 * Statement node for a `do...while` loop.
 *
 * Body-first execution is a semantic property of the statement; node fields
 * remain deferred.
 */
export interface DoWhileStatement extends Statement {}

/**
 * Statement node for a classic `for` loop.
 *
 * Initializer, condition, increment, and body storage are not public in
 * v0.1.59.
 */
export interface ForStatement extends Statement {}

/**
 * Statement node for a `for...in` loop.
 *
 * It represents the statement syntax only; enumeration behavior belongs to
 * semantic and runtime contracts.
 */
export interface ForInStatement extends Statement {}

/**
 * Statement node for a `for...of` loop.
 *
 * The eventual statement schema will expose whether iteration is awaitable;
 * no modifier details are public in v0.1.59.
 */
export interface ForOfStatement extends Statement {}

/**
 * Statement node for a `break` statement.
 *
 * Optional labels and loop/switch targeting are not exposed in v0.1.59.
 */
export interface BreakStatement extends Statement {}

/**
 * Statement node for a `continue` statement.
 *
 * Optional labels and loop targeting are not exposed in v0.1.59.
 */
export interface ContinueStatement extends Statement {}

/**
 * Statement node for a `try` statement.
 *
 * Catch clauses and the finalizer are part of the deferred AST schema.
 */
export interface TryStatement extends Statement {}

/**
 * Statement node for a resource-binding `using` declaration.
 *
 * It represents the statement syntax; disposal behavior is part of the
 * resource protocol, not of this node category.
 */
export interface UsingStatement extends Statement {}

/**
 * Statement node wrapping an expression evaluated for its effects.
 *
 * The contained expression is not exposed as a public field in v0.1.59.
 */
export interface ExpressionStatement extends Statement {}

/**
 * Statement node for an empty statement.
 *
 * It represents a syntactic no-op and carries no runtime behavior.
 */
export interface EmptyStatement extends Statement {}

/**
 * Class member node for a field declaration.
 */
export interface ClassFieldDeclaration extends ClassMember {
  /**
   * Identifier, literal, or computed expression naming the field.
   */
  readonly name: Expression

  /**
   * Explicit field type, or `undefined` when omitted.
   */
  readonly type: Optional<TypeNode>
}

/**
 * Class member node for a getter declaration.
 *
 * Getter return behavior and parameter restrictions are semantic rules; the
 * public field layout is not fixed in v0.1.59.
 */
export interface ClassGetterDeclaration extends ClassMember {}

/**
 * Class member node for a setter declaration.
 *
 * Setter parameter and assignment behavior are semantic rules; node fields
 * remain deferred.
 */
export interface ClassSetterDeclaration extends ClassMember {}

/**
 * Class member node for a constructor declaration.
 *
 * Constructor parameters, initializers, and visibility modifiers are not
 * exposed through v0.1.59.
 */
export interface ClassConstructorDeclaration extends ClassMember {}

/**
 * Class member node for an index signature.
 *
 * Key and value types, readonlyness, and compatibility rules are part of the
 * deferred member schema.
 */
export interface IndexSignatureDeclaration extends ClassMember {}

/**
 * Class member node for a static initialization block.
 *
 * The block body is a separate statement list and is not exposed as a public
 * field in v0.1.59.
 */
export interface StaticBlockDeclaration extends ClassMember {}

/**
 * Interface member node for a field declaration.
 *
 * Optionality, readonlyness, and type syntax remain part of the deferred
 * interface-member schema.
 */
export interface InterfaceFieldDeclaration extends InterfaceMember {}

/**
 * Interface member node for a method declaration.
 *
 * Parameters, return type, overloads, and modifiers are not public in v0.1.59.
 */
export interface InterfaceMethodDeclaration extends InterfaceMember {}

/**
 * Interface member node for a getter declaration.
 *
 * Its return type and compatibility constraints are semantic rules; fields
 * remain deferred.
 */
export interface InterfaceGetterDeclaration extends InterfaceMember {}

/**
 * Interface member node for a setter declaration.
 *
 * Its parameter type and compatibility constraints are semantic rules; fields
 * remain deferred.
 */
export interface InterfaceSetterDeclaration extends InterfaceMember {}

/**
 * Interface member node for a call signature.
 *
 * It describes callable behavior of an interface; generic parameters and
 * argument details are not exposed in v0.1.59.
 */
export interface InterfaceCallSignature extends InterfaceMember {}

/**
 * Interface member node for a construct signature.
 *
 * It describes constructible behavior of an interface; constructor parameters
 * and return type access remain deferred.
 */
export interface InterfaceConstructSignature extends InterfaceMember {}

/**
 * Interface member node for a compile-time return declaration.
 *
 * It represents an interface-level return/match contract rather than a runtime
 * function body.
 */
export interface InterfaceReturnDeclaration extends InterfaceMember {}

/**
 * Pattern that matches values by type.
 *
 * Type matching and narrowing happen during compile-time analysis; this node
 * only identifies the pattern category.
 */
export interface TypePattern extends Pattern {}

/**
 * Pattern that matches any one of several alternatives.
 *
 * Alternative order, binding consistency, and exhaustiveness behavior belong
 * to semantic analysis.
 */
export interface OrPattern extends Pattern {}

/**
 * Pattern for matching or destructuring an ordered sequence.
 *
 * Element, hole, and rest-pattern storage is not exposed in v0.1.59.
 */
export interface ArrayPattern extends Pattern {}

/**
 * Pattern for matching an enum variant and its payload.
 *
 * Variant identity and payload patterns are compiler-managed until the pattern
 * schema is finalized.
 */
export interface EnumPattern extends Pattern {}

/**
 * Pattern that accepts any value without binding it.
 *
 * A wildcard does not introduce a name and may serve as an exhaustive fallback
 * in a match expression.
 */
export interface WildcardPattern extends Pattern {}

/**
 * Pattern representing an omitted position in an array pattern.
 *
 * It skips the corresponding element without creating a binding.
 */
export interface HolePattern extends Pattern {}

/**
 * Pattern that collects the remaining elements of a sequence.
 *
 * Placement of this pattern in an array is constrained by the language; the
 * collected element representation is deferred.
 */
export interface RestPattern extends Pattern {}

/**
 * Pattern that matches a specific literal value.
 *
 * Literal payload access and equality rules are part of the deferred match
 * contract.
 */
export interface LiteralPattern extends Pattern {}

/**
 * Pattern that matches a special language constant.
 *
 * The concrete constant payload is not exposed in v0.1.59.
 */
export interface SpecialConstantPattern extends Pattern {}

/**
 * Expression node for a number literal.
 *
 * The literal's numeric payload is not part of the v0.1.59 public schema.
 */
export interface NumberLiteral extends Literal {}

/**
 * Expression node for a string literal.
 *
 * The literal's text payload is not part of the v0.1.59 public schema.
 */
export interface StringLiteral extends Literal {}

/**
 * Expression node for a boolean literal.
 *
 * Its boolean value and source range remain deferred.
 */
export interface BooleanLiteral extends Literal {}

/**
 * Expression node for a BigInt literal.
 *
 * The arbitrary-precision literal payload is not exposed in v0.1.59.
 */
export interface BigIntLiteral extends Literal {}

/**
 * Expression node for the `null` literal.
 *
 * It has no payload beyond its category in the current public contract.
 */
export interface NullLiteral extends Literal {}

/**
 * Expression node for the `undefined` literal.
 *
 * It has no payload beyond its category in the current public contract.
 */
export interface UndefinedLiteral extends Literal {}

/**
 * Expression node for `this`.
 *
 * It represents the receiver syntax; receiver resolution is a semantic
 * operation and is not exposed by this node.
 */
export interface ThisExpression extends Expression {}

/**
 * Expression node for `super`.
 *
 * Applicability depends on the enclosing class and member context; this
 * interface only identifies the syntax category.
 */
export interface SuperExpression extends Expression {}

/**
 * Expression node for a unary operation.
 *
 * Operator identity and operand storage remain deferred.
 */
export interface UnaryExpression extends Expression {}

/**
 * Expression node for a prefix or postfix update operation.
 *
 * Operator, operand, and update order are part of the deferred expression
 * schema.
 */
export interface UpdateExpression extends Expression {}

/**
 * Expression node for a binary operation.
 *
 * The left and right operands and operator identity are not exposed in
 * v0.1.59.
 */
export interface BinaryExpression extends Expression {}

/**
 * Expression node for an `instanceof` check.
 *
 * Runtime type-testing behavior is separate from the syntax represented by
 * this node.
 */
export interface InstanceOfExpression extends Expression {}

/**
 * Expression node for a conditional expression.
 *
 * Condition, consequent, and alternative storage are deferred.
 */
export interface ConditionalExpression extends Expression {}

/**
 * Expression node for an assignment expression.
 *
 * Assignment targets and operators are validated by semantic analysis; node
 * fields remain deferred.
 */
export interface AssignmentExpression extends Expression {}

/**
 * Expression node for a `new` expression.
 *
 * Constructing this node does not invoke a constructor during macro execution.
 */
export interface NewExpression extends Expression {}

/**
 * Expression node for `await`.
 *
 * Its operand and rejection handling are semantic concerns; node fields are
 * not public in v0.1.59.
 */
export interface AwaitExpression extends Expression {}

/**
 * Expression node for `yield` or `yield*` syntax.
 *
 * Generator context and delegation behavior are checked by semantic analysis,
 * not encoded by this interface alone.
 */
export interface YieldExpression extends Expression {}

/**
 * Expression node for a dynamic `import()` expression.
 *
 * This is distinct from the static `ImportDeclaration` and does not by itself
 * load a module during macro execution.
 */
export interface ImportExpression extends Expression {}

/**
 * Expression node for an `as` type assertion.
 *
 * The target type is represented as type syntax. Whether the assertion is
 * legal is determined by semantic analysis.
 */
export interface AsExpression extends Expression {}

/**
 * Expression node for an annotation expression.
 *
 * It associates an annotation with an expression context; target matching and
 * argument payloads remain deferred.
 */
export interface AnnotationExpression extends Expression {}

/**
 * Expression node for an array literal.
 *
 * Element order and holes are part of the eventual expression schema but are
 * not public fields in v0.1.59.
 */
export interface ArrayLiteral extends Expression {}

/**
 * Expression node for property access through `.`.
 *
 * Receiver and member-name storage are not exposed in v0.1.59.
 */
export interface MemberExpression extends Expression {}

/**
 * Expression node for indexed access through `[]`.
 *
 * Receiver and index storage are not exposed in v0.1.59.
 */
export interface IndexExpression extends Expression {}

/**
 * Expression node for an anonymous generator function, including an async generator.
 *
 * This is distinct from `FunctionDeclaration` and `ArrowFunctionExpression`.
 * Parameter and body fields remain deferred.
 */
export interface FunctionExpression extends Expression {}

/**
 * Expression node for a class expression.
 *
 * Class member and heritage storage are not part of the v0.1.59 public
 * expression schema.
 */
export interface ClassExpression extends Expression {}

/**
 * Expression node for a `quote { ... }` construct.
 *
 * Evaluating a quote creates AST for the enclosed syntax; interpolations insert
 * AST nodes or node sequences rather than stringifying them. Concrete fields
 * and explicit category storage remain deferred.
 */
export interface QuoteExpression extends Expression {}

/**
 * Expression node for a `match` expression.
 *
 * Arms and guards are evaluated according to match semantics; their storage is
 * not exposed in v0.1.59.
 */
export interface MatchExpression extends Expression {}

/**
 * Expression node for a template literal.
 *
 * Quasis and interpolated expressions are part of the deferred expression
 * schema; no interpolation is performed merely by constructing the node.
 */
export interface TemplateLiteral extends Expression {}

/**
 * Expression node that preserves explicit parentheses.
 *
 * Parentheses may affect grouping or evaluation order, while the contained
 * expression remains compiler-managed.
 */
export interface ParenthesizedExpression extends Expression {}

/**
 * Opaque compile-time type checker supplied for the active macro expansion.
 *
 * Obtain a checker from `MacroContext.getTypeChecker()` during macro expansion.
 * It provides access to compiler analysis state. v0.1.59 confirms this role
 * and defers the concrete query interface. These provisional declarations
 * describe the current query surface.
 */
export interface TypeChecker {
  /**
   * Provisional query that resolves the semantic type of a compile-time value.
   *
   * The result represents a semantic type. The contract for unresolved values
   * remains deferred.
   *
   * @param value AST node or compile-time macro value to inspect.
   * @returns The resolved semantic type.
   *
   * @example
   * ```tsp
   * const checker = useMacroContext().getTypeChecker()
   * const type: Type = checker.getTypeOf(1)
   * ```
   */
  getTypeOf(value: unknown): Type

  /**
   * Provisional query that resolves the semantic type associated with a
   * source-level name.
   *
   * The result is an opaque semantic `Type`. The exact lookup scope and
   * behavior for unresolved names remain deferred.
   *
   * @param name Source-level declaration or binding name to resolve.
   * @returns The resolved semantic type on a successful lookup.
   */
  getTypeOfName(name: String): Type
}

/**
 * Minimal context for the macro expansion currently being executed.
 *
 * Obtain it through `useMacroContext()` only. This version exposes exactly the
 * three capabilities below; phase, target platform/architecture, resource
 * access, and a separate `reportDiagnostic` API are intentionally absent.
 */
export interface MacroContext {
  /**
   * Returns the type checker associated with the current macro expansion.
   *
   * The checker is an opaque query entry point whose concrete methods are
   * deferred. Its lifetime outside the active expansion is not part of the
   * v0.1.59 contract.
   *
   * @returns The compiler type checker for the current expansion.
   */
  getTypeChecker(): TypeChecker

  /**
   * Returns the source file containing the current macro invocation.
   *
   * The result provides the invocation module's source text, top-level
   * statements, and metadata during macro expansion.
   *
   * @returns The source file that contains the invoking macro use.
   */
  getSourceFile(): SourceFile

  /**
   * Reports a compiler diagnostic from the current macro expansion.
   *
   * Reporting is the macro diagnostic channel; macros do not use synchronous
   * exceptions. The final severity, source-location, and diagnostic payload
   * contract remains deferred.
   *
   * @param diagnostic Diagnostic to associate with the current expansion.
   * @returns Nothing; the observable effect is compiler diagnostic reporting.
   */
  report(diagnostic: Diagnostic): void
}

/**
 * Creates an identifier expression node.
 *
 * The `...args` list is a v0.1.59 placeholder: argument order, accepted
 * overloads, and validation rules are not yet stable public API. The call has
 * no runtime side effects and returns compiler-owned syntax.
 *
 * @param args Implementation-defined identifier factory arguments.
 * @returns A new `Identifier` node.
 *
 * @example
 * ```tsp
 * const name = createIdentifier("User")
 * ```
 */
export declare function createIdentifier(...args: unknown[]): Identifier

/**
 * Creates an annotation node.
 *
 * The variadic parameter list is intentionally unresolved in v0.1.59;
 * annotation identity, arguments, and target attachment are supplied in the
 * future factory contract. No runtime annotation object is created.
 *
 * @param args Implementation-defined annotation factory arguments.
 * @returns A new `Annotation` node.
 */
export declare function createAnnotation(...args: unknown[]): Annotation

/**
 * Creates a class declaration node.
 *
 * Argument order, class members, heritage, and modifiers remain deferred. The
 * returned node is AST only and does not execute or define a runtime class.
 *
 * @param args Implementation-defined class declaration factory arguments.
 * @returns A new `ClassDeclaration` node.
 */
export declare function createClassDeclaration(...args: unknown[]): ClassDeclaration

/**
 * Creates an interface declaration node.
 *
 * Interface members, heritage, and transparency are not fixed by this
 * v0.1.59 signature. The call only constructs compile-time syntax.
 *
 * @param args Implementation-defined interface declaration factory arguments.
 * @returns A new `InterfaceDeclaration` node.
 */
export declare function createInterfaceDeclaration(...args: unknown[]): InterfaceDeclaration

/**
 * Creates an enum declaration node.
 *
 * The enum form and member payloads are supplied through the future argument
 * contract; v0.1.59 does not expose their concrete fields.
 *
 * @param args Implementation-defined enum declaration factory arguments.
 * @returns A new `EnumDeclaration` node.
 */
export declare function createEnumDeclaration(...args: unknown[]): EnumDeclaration

/**
 * Creates a type alias declaration node.
 *
 * The alias target and generic parameters remain part of the deferred argument
 * contract. Creating the node does not resolve the target type.
 *
 * @param args Implementation-defined type alias factory arguments.
 * @returns A new `TypeAliasDeclaration` node.
 */
export declare function createTypeAliasDeclaration(...args: unknown[]): TypeAliasDeclaration

/**
 * Creates a namespace declaration node.
 *
 * Namespace members and source ranges are not exposed by the current signature;
 * the variadic arguments are a placeholder for the finalized factory API.
 *
 * @param args Implementation-defined namespace factory arguments.
 * @returns A new `NamespaceDeclaration` node.
 */
export declare function createNamespaceDeclaration(...args: unknown[]): NamespaceDeclaration

/**
 * Creates a static import declaration node.
 *
 * The caller supplies the eventual import form and module specifier through
 * arguments that are not yet finalized. This does not load a module or execute
 * module initialization code.
 *
 * @param args Implementation-defined import factory arguments.
 * @returns A new `ImportDeclaration` statement node.
 */
export declare function createImportDeclaration(...args: unknown[]): ImportDeclaration

/**
 * Creates an export declaration node.
 *
 * Export targets, aliases, and type-only flags remain part of the deferred
 * factory contract. No module evaluation occurs.
 *
 * @param args Implementation-defined export factory arguments.
 * @returns A new `ExportDeclaration` statement node.
 */
export declare function createExportDeclaration(...args: unknown[]): ExportDeclaration

/**
 * Creates a function declaration node.
 *
 * Parameters, return type, body, and modifiers are not fixed in v0.1.59. The
 * resulting node is compile-time syntax, not a runtime function object.
 *
 * @param args Implementation-defined function declaration factory arguments.
 * @returns A new `FunctionDeclaration` node.
 */
export declare function createFunctionDeclaration(...args: unknown[]): FunctionDeclaration

/**
 * Creates a type reference node.
 *
 * The eventual argument contract carries the written type name and optional
 * type arguments. This factory does not resolve a type declaration.
 *
 * @param args Implementation-defined type reference factory arguments.
 * @returns A new `TypeReference` type node.
 */
export declare function createTypeReference(...args: unknown[]): TypeReference

/**
 * Creates a call expression node.
 *
 * Callee, arguments, and optional type arguments remain deferred. Creating the
 * node does not invoke the callee during macro expansion.
 *
 * @param args Implementation-defined call expression factory arguments.
 * @returns A new `CallExpression` node.
 */
export declare function createCallExpression(...args: unknown[]): CallExpression

/**
 * Creates an arrow function expression node.
 *
 * Parameter and body representation is not yet fixed. The node describes
 * syntax and does not execute the function body.
 *
 * @param args Implementation-defined arrow function factory arguments.
 * @returns A new `ArrowFunctionExpression` node.
 */
export declare function createArrowFunctionExpression(...args: unknown[]): ArrowFunctionExpression

/**
 * Creates a return statement node.
 *
 * The optional return expression remains part of the deferred argument
 * contract. The factory does not control or execute function flow.
 *
 * @param args Implementation-defined return statement factory arguments.
 * @returns A new `ReturnStatement` node.
 */
export declare function createReturnStatement(...args: unknown[]): ReturnStatement

/**
 * Creates a block statement node.
 *
 * The ordered statement list is not yet part of the public factory signature.
 * The returned node is a syntactic block and has no runtime behavior on its
 * own.
 *
 * @param args Implementation-defined block statement factory arguments.
 * @returns A new `BlockStatement` node.
 */
export declare function createBlockStatement(...args: unknown[]): BlockStatement

/**
 * Parses source text into an AST node during macro execution.
 *
 * v0.1.59 fixes the string-to-AST capability but not the argument list,
 * category-selection rule, source-position options, or parser diagnostics.
 * The variadic signature is therefore a placeholder, not a stable call
 * convention. Parsing does not execute the parsed source, emit runtime code, or
 * mutate an existing AST node.
 *
 * Syntax errors and category mismatches are reported through compiler/macro
 * diagnostics; no synchronous exception API is introduced here.
 *
 * @param args Implementation-defined source text, category, and parser options.
 * @returns A parsed AST node in the category selected by the call.
 */
export declare function parseAst(...args: unknown[]): Node

/**
 * Returns the context for the macro expansion currently being executed.
 *
 * This is a compile-time-only API: call it only inside a macro or a helper
 * running during macro execution. The compiler is expected to reject calls
 * outside an active expansion; the exact diagnostic is deferred. It does not
 * expose phase, target, resource access, or runtime state.
 *
 * @returns The context associated with the current macro expansion.
 *
 * @example
 * ```tsp
 * const context = useMacroContext()
 * const source = context.getSourceFile()
 * ```
 */
export declare function useMacroContext(): MacroContext
