/**
 * Compiler AST standard library module (std/ast).
 *
 * This module is the compile-time AST surface used by macros. Every concrete
 * AST node is an interface merged with a namespace that exposes an Xxx.create
 * factory. Syntax is created through those factories or through quote; nodes
 * are inspected and updated in place through getters, setters, writable
 * boolean flags, and mutable readonly-declared node arrays.
 *
 * @example
 * ```tsp
 * import type { ClassDeclaration } from "std/ast"
 * import { Identifier } from "std/ast"
 *
 * const name = Identifier.create("User")
 * const declaration: ClassDeclaration = quote {
 *   class ${name} {}
 * }
 * ```
 */

import type { Optional, Cloneable } from "std/types"
import type { PlatformTarget, ArchitectureTarget } from "std"
import type { ReadonlyArray } from "std/collections"
import type { Equatable, Comparable } from "std/operator"

/**
 * Read-only view of {@link Node}.
 */
export interface ReadonlyNode extends Cloneable {
  /**
   * Returns the source range of this node, or undefined for synthesized nodes.
   */
  getSourcePosition(): Optional<SourcePosition>
  /**
   * Deep-copies this node and its entire subtree.
   * @returns A detached copy of the same node category.
   */
  clone(): this
  /**
   * Renders this node as equivalent source text.
   * @returns The generated source text.
   */
  toString(): String
}

/**
 * Root interface for all compiler-produced syntax nodes.
 *
 * Nodes are compile-time values owned by the macro system. Node identity is
 * not observable; obtain nodes from quote or from a concrete node factory.
 */
export interface Node extends Cloneable, ReadonlyNode {
  /**
   * Returns the source range of this node, or undefined for synthesized nodes.
   */
  getSourcePosition(): Optional<SourcePosition>

  /**
   * Deep-copies this node and its entire subtree.
   * @returns A detached copy of the same node category.
   */
  clone(): this

  /**
   * Renders this node as equivalent source text.
   * @returns The generated source text.
   */
  toString(): String
}

/**
 * Source range of a node in a source file.
 *
 * Offsets are absolute source positions; line and column are one-based
 * coordinates of the range start.
 */
export interface SourcePosition {
  /**
   * Returns the absolute start offset of the range.
   */
  getStart(): Int

  /**
   * Returns the absolute exclusive end offset of the range.
   */
  getEnd(): Int

  /**
   * Returns the one-based line number of the range start.
   */
  getLine(): Int

  /**
   * Returns the one-based column number of the range start.
   */
  getColumn(): Int
}

/**
 * Read-only view of {@link SourceFile}.
 */
export interface ReadonlySourceFile extends ReadonlyNode {
  /**
   * Returns the module path or in-memory module specifier.
   */
  getSourcePath(): String
  /**
   * Returns the complete source text of the file.
   */
  getSourceText(): String
  /**
   * Top-level statements in source order.
   */
  readonly statements: ReadonlyArray<ReadonlyStatement>
}

/**
 * Source file containing the current macro invocation or generated syntax.
 */
export interface SourceFile extends Node, ReadonlySourceFile {
  /**
   * Returns the module path or in-memory module specifier.
   */
  getSourcePath(): String

  /**
   * Returns the complete source text of the file.
   */
  getSourceText(): String

  /**
   * Top-level statements in source order.
   */
  readonly statements: Statement[]
}

/**
 * Read-only view of {@link Identifier}.
 */
export interface ReadonlyIdentifier extends ReadonlyExpression {
  /**
   * Returns the identifier spelling.
   */
  getName(): String
}

/**
 * Expression node referencing a source-level identifier.
 */
export interface Identifier extends Expression, ReadonlyIdentifier {
  /**
   * Returns the identifier spelling.
   */
  getName(): String

  /**
   * Replaces the identifier spelling.
   * @param name The new identifier spelling.
   * @returns This node for chaining.
   */
  setName(name: String): this
}

/**
 * Factory for identifier expression nodes.
 */
export namespace Identifier {
  /**
   * Creates an identifier node.
   * @param name The identifier spelling.
   * @param unique When true, generates a hygienic unique identifier.
   * @returns A new Identifier node.
   */
  export function create(name: String, unique?: Boolean): Identifier
}

/**
 * Read-only view of {@link QualifiedName}.
 */
export interface ReadonlyQualifiedName extends ReadonlyNode {
  /**
   * Returns the left qualifier, either an identifier or a nested qualified name.
   */
  getLeft(): ReadonlyIdentifier | ReadonlyQualifiedName
  /**
   * Returns the rightmost identifier segment.
   */
  getRight(): ReadonlyIdentifier
}

/**
 * Recursively nested namespace-qualified name path.
 */
export interface QualifiedName extends Node, ReadonlyQualifiedName {
  /**
   * Returns the left qualifier, either an identifier or a nested qualified name.
   */
  getLeft(): Identifier | QualifiedName

  /**
   * Replaces the left qualifier.
   * @param left The new left qualifier.
   * @returns This node for chaining.
   */
  setLeft(left: Identifier | QualifiedName): this

  /**
   * Returns the rightmost identifier segment.
   */
  getRight(): Identifier

  /**
   * Replaces the rightmost identifier segment.
   * @param right The new right segment.
   * @returns This node for chaining.
   */
  setRight(right: Identifier): this
}

/**
 * Factory for qualified name nodes.
 */
export namespace QualifiedName {
  /**
   * Creates a namespace-qualified name node.
   * @param left The left qualifier path or identifier.
   * @param right The rightmost identifier segment.
   * @returns A new QualifiedName node.
   */
  export function create(left: Identifier | QualifiedName, right: Identifier): QualifiedName
}

/**
 * Read-only view of {@link Interpolation}.
 */
export interface ReadonlyInterpolation extends ReadonlyNode {
  /**
   * Returns the interpolated expression evaluated during macro execution.
   */
  getExpression(): ReadonlyExpression
  /**
   * Whether this interpolation splices a node sequence into a list position.
   */
  readonly isSpread: Boolean
}

/**
 * Interpolation node shared by TemplateLiteral and QuoteExpression.
 */
export interface Interpolation extends Node, ReadonlyInterpolation {
  /**
   * Returns the interpolated expression evaluated during macro execution.
   */
  getExpression(): Expression

  /**
   * Replaces the interpolated expression.
   * @param expression The new interpolation expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this

  /**
   * Whether this interpolation splices a node sequence into a list position.
   */
  isSpread: Boolean
}

/**
 * Factory for interpolation nodes.
 */
export namespace Interpolation {
  /**
   * Creates an interpolation node.
   * @param expression The interpolated expression.
   * @param isSpread Whether the expression expands as a node sequence.
   * @returns A new Interpolation node.
   */
  export function create(expression: Expression, isSpread?: Boolean): Interpolation
}

/**
 * Read-only view of {@link Annotation}.
 */
export interface ReadonlyAnnotation extends ReadonlyNode {
  /**
   * Returns the annotation expression naming the annotation.
   */
  getExpression(): ReadonlyExpression
  /**
   * Annotation arguments in source order.
   */
  readonly arguments: ReadonlyArray<ReadonlyExpression>
}

/**
 * Node representing an annotation use on a declaration or parameter.
 */
export interface Annotation extends Node, ReadonlyAnnotation {
  /**
   * Returns the annotation expression naming the annotation.
   */
  getExpression(): Expression

  /**
   * Replaces the annotation expression.
   * @param expression The new annotation expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this

  /**
   * Annotation arguments in source order.
   */
  readonly arguments: Expression[]
}

/**
 * Factory for annotation nodes.
 */
export namespace Annotation {
  /**
   * Creates an annotation node.
   * @param expression The annotation expression.
   * @param arguments The annotation arguments.
   * @returns A new Annotation node.
   */
  export function create(expression: Expression, arguments?: Expression[]): Annotation
}

/**
 * Read-only view of {@link Parameter}.
 */
export interface ReadonlyParameter extends ReadonlyNode {
  /**
   * Returns the binding pattern introducing the parameter name.
   */
  getPattern(): ReadonlyBindingPattern
  /**
   * Returns the explicit parameter type, or undefined when omitted.
   */
  getType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the default value expression, or undefined when omitted.
   */
  getDefaultValue(): Optional<ReadonlyExpression>
  /**
   * Returns the parameter property access modifier, or undefined when absent.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Whether the parameter is optional.
   */
  readonly isOptional: Boolean
  /**
   * Whether the parameter collects remaining arguments as a rest parameter.
   */
  readonly isRest: Boolean
  /**
   * Whether the parameter is a readonly parameter property.
   */
  readonly isReadonly: Boolean
  /**
   * Annotations attached to the parameter in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Node category for a function, method, constructor, or macro parameter.
 */
export interface Parameter extends Node, ReadonlyParameter {
  /**
   * Returns the binding pattern introducing the parameter name.
   */
  getPattern(): BindingPattern

  /**
   * Replaces the parameter binding pattern.
   * @param pattern The new binding pattern.
   * @returns This node for chaining.
   */
  setPattern(pattern: BindingPattern): this

  /**
   * Returns the explicit parameter type, or undefined when omitted.
   */
  getType(): Optional<TypeNode>

  /**
   * Replaces the explicit parameter type.
   * @param typeNode The new parameter type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setType(typeNode?: TypeNode): this

  /**
   * Returns the default value expression, or undefined when omitted.
   */
  getDefaultValue(): Optional<Expression>

  /**
   * Replaces the default value expression.
   * @param defaultValue The new default value, or undefined to remove it.
   * @returns This node for chaining.
   */
  setDefaultValue(defaultValue?: Expression): this

  /**
   * Returns the parameter property access modifier, or undefined when absent.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the parameter property access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Whether the parameter is optional.
   */
  isOptional: Boolean

  /**
   * Whether the parameter collects remaining arguments as a rest parameter.
   */
  isRest: Boolean

  /**
   * Whether the parameter is a readonly parameter property.
   */
  isReadonly: Boolean

  /**
   * Annotations attached to the parameter in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for parameter nodes.
 */
export namespace Parameter {
  /**
   * Creates a parameter node.
   * @param pattern The binding pattern introducing the parameter.
   * @param typeNode The optional explicit parameter type.
   * @param defaultValue The optional default value expression.
   * @param accessModifier The optional parameter property access modifier.
   * @returns A new Parameter node.
   */
  export function create(pattern: BindingPattern, typeNode?: TypeNode, defaultValue?: Expression, accessModifier?: AccessModifier): Parameter
}

/**
 * Read-only view of {@link TypeParameter}.
 */
export interface ReadonlyTypeParameter extends ReadonlyNode {
  /**
   * Returns the type parameter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the constraint type, or undefined when unconstrained.
   */
  getConstraint(): Optional<ReadonlyTypeNode>
  /**
   * Returns the default type, or undefined when omitted.
   */
  getDefault(): Optional<ReadonlyTypeNode>
  /**
   * Whether this parameter introduces an escaping effect row (`<T with E>`).
   */
  readonly isEffectRow: Boolean
}

/**
 * Node representing a generic type parameter.
 */
export interface TypeParameter extends Node, ReadonlyTypeParameter {
  /**
   * Returns the type parameter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the type parameter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the constraint type, or undefined when unconstrained.
   */
  getConstraint(): Optional<TypeNode>

  /**
   * Replaces the constraint type.
   * @param constraint The new constraint, or undefined to remove it.
   * @returns This node for chaining.
   */
  setConstraint(constraint?: TypeNode): this

  /**
   * Returns the default type, or undefined when omitted.
   */
  getDefault(): Optional<TypeNode>

  /**
   * Replaces the default type.
   * @param defaultType The new default type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setDefault(defaultType?: TypeNode): this
  /**
   * Whether this parameter introduces an escaping effect row (`<T with E>`).
   */
  isEffectRow: Boolean
}

/**
 * Factory for type parameter nodes.
 */
export namespace TypeParameter {
  /**
   * Creates a type parameter node.
   * @param identifier The type parameter identifier.
   * @param constraint The optional constraint type.
   * @param defaultType The optional default type.
   * @param isEffectRow Whether this parameter introduces an escaping effect row.
   * @returns A new TypeParameter node.
   */
  export function create(identifier: Identifier, constraint?: TypeNode, defaultType?: TypeNode, isEffectRow?: Boolean): TypeParameter
}

/**
 * Read-only view of {@link Statement}.
 */
export interface ReadonlyStatement extends ReadonlyNode {}

/**
 * Root interface for nodes in statement position.
 */
export interface Statement extends Node, ReadonlyStatement {}

/**
 * Read-only view of {@link Declaration}.
 */
export interface ReadonlyDeclaration extends ReadonlyStatement {
  /**
   * Whether the declaration carries an export modifier.
   */
  readonly isExported: Boolean
  /**
   * Whether the declaration is an export default declaration.
   */
  readonly isDefaultExport: Boolean
}

/**
 * Root interface for source-level declarations.
 */
export interface Declaration extends Statement, ReadonlyDeclaration {
  /**
   * Whether the declaration carries an export modifier.
   */
  isExported: Boolean

  /**
   * Whether the declaration is an export default declaration.
   */
  isDefaultExport: Boolean
}

/**
 * Read-only view of {@link ClassDeclaration}.
 */
export interface ReadonlyClassDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the declared class identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Whether the class is declared abstract.
   */
  readonly isAbstract: Boolean
  /**
   * Returns the extends heritage node, or undefined when absent.
   */
  getExtends(): Optional<ReadonlyTypeNode | ReadonlyExpression>
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Implemented types in source order.
   */
  readonly implements: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Class members in source order.
   */
  readonly members: ReadonlyArray<ReadonlyClassMember>
  /**
   * Annotations attached to the class in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for a class.
 */
export interface ClassDeclaration extends Declaration, ReadonlyClassDeclaration {
  /**
   * Returns the declared class identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared class identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Whether the class is declared abstract.
   */
  isAbstract: Boolean

  /**
   * Returns the extends heritage node, or undefined when absent.
   */
  getExtends(): Optional<TypeNode | Expression>

  /**
   * Replaces the extends heritage node.
   * @param extendsType The new heritage node, or undefined to remove it.
   * @returns This node for chaining.
   */
  setExtends(extendsType?: TypeNode | Expression): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Implemented types in source order.
   */
  readonly implements: TypeNode[]

  /**
   * Class members in source order.
   */
  readonly members: ClassMember[]

  /**
   * Annotations attached to the class in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class declaration nodes.
 */
export namespace ClassDeclaration {
  /**
   * Creates a class declaration node.
   * @param identifier The class identifier.
   * @param members The class members.
   * @param typeParameters The generic type parameters.
   * @param annotations The declaration annotations.
   * @returns A new ClassDeclaration node.
   */
  export function create(identifier: Identifier, members?: ClassMember[], typeParameters?: TypeParameter[], annotations?: Annotation[]): ClassDeclaration
}

/**
 * Read-only view of {@link InterfaceDeclaration}.
 */
export interface ReadonlyInterfaceDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the declared interface identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Base interface types in source order.
   */
  readonly extends: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Interface members in source order.
   */
  readonly members: ReadonlyArray<ReadonlyInterfaceMember>
  /**
   * Annotations attached to the interface in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for an interface.
 */
export interface InterfaceDeclaration extends Declaration, ReadonlyInterfaceDeclaration {
  /**
   * Returns the declared interface identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared interface identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Base interface types in source order.
   */
  readonly extends: TypeNode[]

  /**
   * Interface members in source order.
   */
  readonly members: InterfaceMember[]

  /**
   * Annotations attached to the interface in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface declaration nodes.
 */
export namespace InterfaceDeclaration {
  /**
   * Creates an interface declaration node.
   * @param identifier The interface identifier.
   * @param members The interface members.
   * @param typeParameters The generic type parameters.
   * @param annotations The declaration annotations.
   * @returns A new InterfaceDeclaration node.
   */
  export function create(identifier: Identifier, members?: InterfaceMember[], typeParameters?: TypeParameter[], annotations?: Annotation[]): InterfaceDeclaration
}

/**
 * Read-only view of {@link EffectDeclaration}.
 */
export interface ReadonlyEffectDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the declared effect identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Parent effect types in source order.
   */
  readonly extends: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Abstract operation signatures in source order.
   */
  readonly operations: ReadonlyArray<ReadonlyEffectOperation>
  /**
   * Annotations attached to the effect in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for an algebraic `effect`.
 */
export interface EffectDeclaration extends Declaration, ReadonlyEffectDeclaration {
  /**
   * Returns the declared effect identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared effect identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Parent effect types in source order.
   */
  readonly extends: TypeNode[]

  /**
   * Abstract operation signatures in source order.
   */
  readonly operations: EffectOperation[]

  /**
   * Annotations attached to the effect in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for effect declaration nodes.
 */
export namespace EffectDeclaration {
  /**
   * Creates an effect declaration node.
   * @param identifier The effect identifier.
   * @param operations The abstract operation signatures.
   * @param typeParameters The generic type parameters.
   * @param extendedTypes The parent effect types.
   * @param annotations The declaration annotations.
   * @returns A new EffectDeclaration node.
   */
  export function create(identifier: Identifier, operations?: EffectOperation[], typeParameters?: TypeParameter[], extendedTypes?: TypeNode[], annotations?: Annotation[]): EffectDeclaration
}

/**
 * Read-only view of {@link EffectOperation}.
 */
export interface ReadonlyEffectOperation extends ReadonlyNode {
  /**
   * Returns the operation identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Operation parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the declared result type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Annotations attached to the operation in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Node representing one abstract operation signature of an `effect`.
 */
export interface EffectOperation extends Node, ReadonlyEffectOperation {
  /**
   * Returns the operation identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the operation identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Operation parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the declared result type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>

  /**
   * Replaces the declared result type.
   * @param returnType The new result type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Annotations attached to the operation in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for effect operation signature nodes.
 */
export namespace EffectOperation {
  /**
   * Creates an effect operation signature node.
   * @param identifier The operation identifier.
   * @param parameters The operation parameters.
   * @param returnType The declared result type.
   * @param typeParameters The generic type parameters.
   * @param annotations The operation annotations.
   * @returns A new EffectOperation node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], returnType?: TypeNode, typeParameters?: TypeParameter[], annotations?: Annotation[]): EffectOperation
}

/**
 * Read-only view of {@link EnumDeclaration}.
 */
export interface ReadonlyEnumDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the declared enum identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Whether this enum is a tagged enum with payload fields.
   */
  readonly isTagged: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Enum members in source order.
   */
  readonly members: ReadonlyArray<ReadonlyEnumMember>
  /**
   * Annotations attached to the enum in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for a constant or tagged enum.
 */
export interface EnumDeclaration extends Declaration, ReadonlyEnumDeclaration {
  /**
   * Returns the declared enum identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared enum identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Whether this enum is a tagged enum with payload fields.
   */
  isTagged: Boolean

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Enum members in source order.
   */
  readonly members: EnumMember[]

  /**
   * Annotations attached to the enum in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for enum declaration nodes.
 */
export namespace EnumDeclaration {
  /**
   * Creates an enum declaration node.
   * @param identifier The enum identifier.
   * @param members The enum members.
   * @param typeParameters The generic type parameters.
   * @param annotations The declaration annotations.
   * @returns A new EnumDeclaration node.
   */
  export function create(identifier: Identifier, members?: EnumMember[], typeParameters?: TypeParameter[], annotations?: Annotation[]): EnumDeclaration
}

/**
 * Read-only view of {@link EnumMember}.
 */
export interface ReadonlyEnumMember extends ReadonlyNode {
  /**
   * Returns the enum member identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the constant enum initializer, or undefined when absent.
   */
  getInitializer(): Optional<ReadonlyExpression>
  /**
   * Tagged enum payload parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
}

/**
 * Node representing one member of an enum declaration.
 */
export interface EnumMember extends Node, ReadonlyEnumMember {
  /**
   * Returns the enum member identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the enum member identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the constant enum initializer, or undefined when absent.
   */
  getInitializer(): Optional<Expression>

  /**
   * Replaces the constant enum initializer.
   * @param initializer The new initializer, or undefined to remove it.
   * @returns This node for chaining.
   */
  setInitializer(initializer?: Expression): this

  /**
   * Tagged enum payload parameters in declaration order.
   */
  readonly parameters: Parameter[]
}

/**
 * Factory for enum member nodes.
 */
export namespace EnumMember {
  /**
   * Creates an enum member node.
   * @param identifier The member identifier.
   * @param parameters The tagged payload parameters.
   * @param initializer The optional constant initializer.
   * @returns A new EnumMember node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], initializer?: Expression): EnumMember
}

/**
 * Read-only view of {@link TypeDeclaration}.
 */
export interface ReadonlyTypeDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the declared type identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Returns the bound type, or undefined when unbounded.
   */
  getBound(): Optional<ReadonlyTypeNode>
  /**
   * Returns the type computation block body.
   */
  getBody(): ReadonlyBlockStatement
}

/**
 * Declaration node for a type computation block or type alias.
 */
export interface TypeDeclaration extends Declaration, ReadonlyTypeDeclaration {
  /**
   * Returns the declared type identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared type identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Returns the bound type, or undefined when unbounded.
   */
  getBound(): Optional<TypeNode>

  /**
   * Replaces the bound type.
   * @param bound The new bound type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBound(bound?: TypeNode): this

  /**
   * Returns the type computation block body.
   */
  getBody(): BlockStatement

  /**
   * Replaces the type computation block body.
   * @param body The new block body.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this
}

/**
 * Factory for type declaration nodes.
 */
export namespace TypeDeclaration {
  /**
   * Creates a type declaration node.
   * @param identifier The type identifier.
   * @param body The type computation block body.
   * @param bound The optional bound type.
   * @returns A new TypeDeclaration node.
   */
  export function create(identifier: Identifier, body: BlockStatement, bound?: TypeNode): TypeDeclaration
}

/**
 * Read-only view of {@link FunctionDeclaration}.
 */
export interface ReadonlyFunctionDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the function identifier, or undefined for a default export.
   */
  getIdentifier(): Optional<ReadonlyIdentifier>
  /**
   * Whether the function is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Whether the function is a generator.
   */
  readonly isGenerator: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Returns the function body, or undefined for a signature declaration.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Annotations attached to the function in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for a named function.
 */
export interface FunctionDeclaration extends Declaration, ReadonlyFunctionDeclaration {
  /**
   * Returns the function identifier, or undefined for a default export.
   */
  getIdentifier(): Optional<Identifier>

  /**
   * Replaces the function identifier.
   * @param identifier The new identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setIdentifier(identifier?: Identifier): this

  /**
   * Whether the function is asynchronous.
   */
  isAsync: Boolean

  /**
   * Whether the function is a generator.
   */
  isGenerator: Boolean

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: TypeNode[]

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the function body, or undefined for a signature declaration.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the function body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Annotations attached to the function in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for function declaration nodes.
 */
export namespace FunctionDeclaration {
  /**
   * Creates a function declaration node.
   * @param identifier The optional function identifier.
   * @param parameters The function parameters.
   * @param body The optional function body.
   * @param typeParameters The generic type parameters.
   * @param withEffects The escaping effect row items declared after the return type.
   * @returns A new FunctionDeclaration node.
   */
  export function create(identifier?: Identifier, parameters?: Parameter[], body?: BlockStatement, typeParameters?: TypeParameter[], withEffects?: TypeNode[]): FunctionDeclaration
}

/**
 * Read-only view of {@link NamespaceDeclaration}.
 */
export interface ReadonlyNamespaceDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the namespace identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Statements inside the namespace body in source order.
   */
  readonly statements: ReadonlyArray<ReadonlyStatement>
}

/**
 * Declaration node for a namespace block.
 */
export interface NamespaceDeclaration extends Declaration, ReadonlyNamespaceDeclaration {
  /**
   * Returns the namespace identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the namespace identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Statements inside the namespace body in source order.
   */
  readonly statements: Statement[]
}

/**
 * Factory for namespace declaration nodes.
 */
export namespace NamespaceDeclaration {
  /**
   * Creates a namespace declaration node.
   * @param identifier The namespace identifier.
   * @param statements The namespace body statements.
   * @returns A new NamespaceDeclaration node.
   */
  export function create(identifier: Identifier, statements?: Statement[]): NamespaceDeclaration
}

/**
 * Read-only view of {@link AnnotationDeclaration}.
 */
export interface ReadonlyAnnotationDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the annotation identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Constructor parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Annotations attached to the declaration in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for a user-defined annotation.
 */
export interface AnnotationDeclaration extends Declaration, ReadonlyAnnotationDeclaration {
  /**
   * Returns the annotation identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the annotation identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Constructor parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Annotations attached to the declaration in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for annotation declaration nodes.
 */
export namespace AnnotationDeclaration {
  /**
   * Creates an annotation declaration node.
   * @param identifier The annotation identifier.
   * @param parameters The constructor parameters.
   * @param annotations The declaration annotations.
   * @returns A new AnnotationDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], annotations?: Annotation[]): AnnotationDeclaration
}

/**
 * Read-only view of {@link MacroDeclaration}.
 */
export interface ReadonlyMacroDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the macro identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Whether the macro is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Macro parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the macro body, or undefined for a signature declaration.
   */
  getBody(): Optional<ReadonlyBlockStatement>
}

/**
 * Declaration node for a compile-time macro.
 */
export interface MacroDeclaration extends Declaration, ReadonlyMacroDeclaration {
  /**
   * Returns the macro identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the macro identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this


  /**
   * Whether the macro is asynchronous.
   */
  isAsync: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Macro parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the macro body, or undefined for a signature declaration.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the macro body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this
}

/**
 * Factory for macro declaration nodes.
 */
export namespace MacroDeclaration {
  /**
   * Creates a macro declaration node.
   * @param identifier The macro identifier.
   * @param parameters The macro parameters.
   * @param body The optional macro body.
   * @param typeParameters The generic type parameters.
   * @returns A new MacroDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], body?: BlockStatement, typeParameters?: TypeParameter[]): MacroDeclaration
}

/**
 * Read-only view of {@link DeclareGlobalDeclaration}.
 */
export interface ReadonlyDeclareGlobalDeclaration extends ReadonlyDeclaration {
  /**
   * Ambient statements in source order.
   */
  readonly statements: ReadonlyArray<ReadonlyStatement>
}

/**
 * Declaration node for a declare global block.
 */
export interface DeclareGlobalDeclaration extends Declaration, ReadonlyDeclareGlobalDeclaration {
  /**
   * Ambient statements in source order.
   */
  readonly statements: Statement[]
}

/**
 * Factory for declare global declaration nodes.
 */
export namespace DeclareGlobalDeclaration {
  /**
   * Creates a declare global declaration node.
   * @param statements The ambient statements.
   * @returns A new DeclareGlobalDeclaration node.
   */
  export function create(statements?: Statement[]): DeclareGlobalDeclaration
}

/**
 * Read-only view of {@link ImportDeclaration}.
 */
export interface ReadonlyImportDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the module specifier string.
   */
  getFrom(): String
  /**
   * Whether this import is a type-only import.
   */
  readonly isTypeOnly: Boolean
  /**
   * Returns the default import identifier, or undefined when absent.
   */
  getDefaultImport(): Optional<ReadonlyIdentifier>
  /**
   * Returns the namespace import identifier, or undefined when absent.
   */
  getNamespaceImport(): Optional<ReadonlyIdentifier>
  /**
   * Named import specifiers in source order.
   */
  readonly specifiers: ReadonlyArray<ReadonlyImportSpecifier>
  /**
   * Annotations attached to the import in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Declaration node for a static import declaration.
 */
export interface ImportDeclaration extends Declaration, ReadonlyImportDeclaration {
  /**
   * Returns the module specifier string.
   */
  getFrom(): String

  /**
   * Replaces the module specifier string.
   * @param from The new module specifier.
   * @returns This node for chaining.
   */
  setFrom(from: String): this

  /**
   * Whether this import is a type-only import.
   */
  isTypeOnly: Boolean

  /**
   * Returns the default import identifier, or undefined when absent.
   */
  getDefaultImport(): Optional<Identifier>

  /**
   * Replaces the default import identifier.
   * @param identifier The new identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setDefaultImport(identifier?: Identifier): this

  /**
   * Returns the namespace import identifier, or undefined when absent.
   */
  getNamespaceImport(): Optional<Identifier>

  /**
   * Replaces the namespace import identifier.
   * @param identifier The new identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setNamespaceImport(identifier?: Identifier): this

  /**
   * Named import specifiers in source order.
   */
  readonly specifiers: ImportSpecifier[]

  /**
   * Annotations attached to the import in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for import declaration nodes.
 */
export namespace ImportDeclaration {
  /**
   * Creates an import declaration node.
   * @param from The module specifier string.
   * @param specifiers The named import specifiers.
   * @param defaultImport The optional default import identifier.
   * @param namespaceImport The optional namespace import identifier.
   * @returns A new ImportDeclaration node.
   */
  export function create(from: String, specifiers?: ImportSpecifier[], defaultImport?: Identifier, namespaceImport?: Identifier): ImportDeclaration
}

/**
 * Read-only view of {@link ImportSpecifier}.
 */
export interface ReadonlyImportSpecifier extends ReadonlyNode {
  /**
   * Returns the imported binding name.
   */
  getImported(): ReadonlyIdentifier
  /**
   * Returns the local alias identifier, or undefined when unaliased.
   */
  getLocal(): Optional<ReadonlyIdentifier>
  /**
   * Whether this specifier is type-only.
   */
  readonly isTypeOnly: Boolean
}

/**
 * Node representing one named import specifier.
 */
export interface ImportSpecifier extends Node, ReadonlyImportSpecifier {
  /**
   * Returns the imported binding name.
   */
  getImported(): Identifier

  /**
   * Replaces the imported binding name.
   * @param imported The new imported identifier.
   * @returns This node for chaining.
   */
  setImported(imported: Identifier): this

  /**
   * Returns the local alias identifier, or undefined when unaliased.
   */
  getLocal(): Optional<Identifier>

  /**
   * Replaces the local alias identifier.
   * @param local The new local identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setLocal(local?: Identifier): this

  /**
   * Whether this specifier is type-only.
   */
  isTypeOnly: Boolean
}

/**
 * Factory for import specifier nodes.
 */
export namespace ImportSpecifier {
  /**
   * Creates an import specifier node.
   * @param imported The imported binding identifier.
   * @param local The optional local alias identifier.
   * @param isTypeOnly Whether the specifier is type-only.
   * @returns A new ImportSpecifier node.
   */
  export function create(imported: Identifier, local?: Identifier, isTypeOnly?: Boolean): ImportSpecifier
}

/**
 * Read-only view of {@link ExportDeclaration}.
 */
export interface ReadonlyExportDeclaration extends ReadonlyDeclaration {
  /**
   * Whether this export is type-only.
   */
  readonly isTypeOnly: Boolean
  /**
   * Whether this export re-exports all members of a module.
   */
  readonly isAllExport: Boolean
  /**
   * Returns the module specifier string, or undefined when absent.
   */
  getFrom(): Optional<String>
  /**
   * Returns the namespace export identifier, or undefined when absent.
   */
  getNamespaceExport(): Optional<ReadonlyIdentifier>
  /**
   * Export specifiers in source order.
   */
  readonly specifiers: ReadonlyArray<ReadonlyExportSpecifier>
}

/**
 * Declaration node for an export declaration.
 */
export interface ExportDeclaration extends Declaration, ReadonlyExportDeclaration {
  /**
   * Whether this export is type-only.
   */
  isTypeOnly: Boolean

  /**
   * Whether this export re-exports all members of a module.
   */
  isAllExport: Boolean

  /**
   * Returns the module specifier string, or undefined when absent.
   */
  getFrom(): Optional<String>

  /**
   * Replaces the module specifier string.
   * @param from The new module specifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setFrom(from?: String): this

  /**
   * Returns the namespace export identifier, or undefined when absent.
   */
  getNamespaceExport(): Optional<Identifier>

  /**
   * Replaces the namespace export identifier.
   * @param identifier The new identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setNamespaceExport(identifier?: Identifier): this

  /**
   * Export specifiers in source order.
   */
  readonly specifiers: ExportSpecifier[]
}

/**
 * Factory for export declaration nodes.
 */
export namespace ExportDeclaration {
  /**
   * Creates an export declaration node.
   * @param specifiers The export specifiers.
   * @param isTypeOnly Whether the export is type-only.
   * @param isAllExport Whether the export re-exports all module members.
   * @param from The optional module specifier string.
   * @param namespaceExport The optional namespace export identifier.
   * @returns A new ExportDeclaration node.
   */
  export function create(specifiers?: ExportSpecifier[], isTypeOnly?: Boolean, isAllExport?: Boolean, from?: String, namespaceExport?: Identifier): ExportDeclaration
}

/**
 * Read-only view of {@link ExportSpecifier}.
 */
export interface ReadonlyExportSpecifier extends ReadonlyNode {
  /**
   * Returns the local exported binding name.
   */
  getLocal(): ReadonlyIdentifier
  /**
   * Returns the exported alias identifier, or undefined when unaliased.
   */
  getExported(): Optional<ReadonlyIdentifier>
  /**
   * Whether this specifier is type-only.
   */
  readonly isTypeOnly: Boolean
}

/**
 * Node representing one export specifier.
 */
export interface ExportSpecifier extends Node, ReadonlyExportSpecifier {
  /**
   * Returns the local exported binding name.
   */
  getLocal(): Identifier

  /**
   * Replaces the local binding name.
   * @param local The new local identifier.
   * @returns This node for chaining.
   */
  setLocal(local: Identifier): this

  /**
   * Returns the exported alias identifier, or undefined when unaliased.
   */
  getExported(): Optional<Identifier>

  /**
   * Replaces the exported alias identifier.
   * @param exported The new exported identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setExported(exported?: Identifier): this

  /**
   * Whether this specifier is type-only.
   */
  isTypeOnly: Boolean
}

/**
 * Factory for export specifier nodes.
 */
export namespace ExportSpecifier {
  /**
   * Creates an export specifier node.
   * @param local The local binding identifier.
   * @param exported The optional exported alias identifier.
   * @param isTypeOnly Whether the specifier is type-only.
   * @returns A new ExportSpecifier node.
   */
  export function create(local: Identifier, exported?: Identifier, isTypeOnly?: Boolean): ExportSpecifier
}

/**
 * Read-only view of {@link ExportDefaultDeclaration}.
 */
export interface ReadonlyExportDefaultDeclaration extends ReadonlyDeclaration {
  /**
   * Returns the default-exported expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Declaration node for an export default declaration.
 */
export interface ExportDefaultDeclaration extends Declaration, ReadonlyExportDefaultDeclaration {
  /**
   * Returns the default-exported expression.
   */
  getExpression(): Expression

  /**
   * Replaces the default-exported expression.
   * @param expression The new expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for export default declaration nodes.
 */
export namespace ExportDefaultDeclaration {
  /**
   * Creates an export default declaration node.
   * @param expression The default-exported expression.
   * @returns A new ExportDefaultDeclaration node.
   */
  export function create(expression: Expression): ExportDefaultDeclaration
}

/**
 * Access modifier on class members and parameter properties.
 */
export enum AccessModifier {
  /**
   * Public member accessibility.
   */
  Public = 0,
  /**
   * Protected member accessibility.
   */
  Protected = 1,
  /**
   * Private member accessibility.
   */
  Private = 2
}

/**
 * Read-only view of {@link ClassMember}.
 */
export interface ReadonlyClassMember extends ReadonlyNode {}

/**
 * Shared category for class member nodes.
 */
export interface ClassMember extends Node, ReadonlyClassMember {}

/**
 * Read-only view of {@link ClassFieldDeclaration}.
 */
export interface ReadonlyClassFieldDeclaration extends ReadonlyClassMember {
  /**
   * Returns the field identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the explicit field type, or undefined when omitted.
   */
  getType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the field initializer, or undefined when absent.
   */
  getInitializer(): Optional<ReadonlyExpression>
  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Whether the field is optional.
   */
  readonly isOptional: Boolean
  /**
   * Whether the field is readonly.
   */
  readonly isReadonly: Boolean
  /**
   * Whether the field is static.
   */
  readonly isStatic: Boolean
  /**
   * Whether the field is abstract.
   */
  readonly isAbstract: Boolean
  /**
   * Whether the field overrides a base member.
   */
  readonly isOverride: Boolean
  /**
   * Annotations attached to the field in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a field declaration.
 */
export interface ClassFieldDeclaration extends ClassMember, ReadonlyClassFieldDeclaration {
  /**
   * Returns the field identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the field identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the explicit field type, or undefined when omitted.
   */
  getType(): Optional<TypeNode>

  /**
   * Replaces the explicit field type.
   * @param typeNode The new field type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setType(typeNode?: TypeNode): this

  /**
   * Returns the field initializer, or undefined when absent.
   */
  getInitializer(): Optional<Expression>

  /**
   * Replaces the field initializer.
   * @param initializer The new initializer, or undefined to remove it.
   * @returns This node for chaining.
   */
  setInitializer(initializer?: Expression): this

  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Whether the field is optional.
   */
  isOptional: Boolean

  /**
   * Whether the field is readonly.
   */
  isReadonly: Boolean

  /**
   * Whether the field is static.
   */
  isStatic: Boolean

  /**
   * Whether the field is abstract.
   */
  isAbstract: Boolean

  /**
   * Whether the field overrides a base member.
   */
  isOverride: Boolean

  /**
   * Annotations attached to the field in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class field declaration nodes.
 */
export namespace ClassFieldDeclaration {
  /**
   * Creates a class field declaration node.
   * @param identifier The field identifier.
   * @param typeNode The optional field type.
   * @param initializer The optional field initializer.
   * @returns A new ClassFieldDeclaration node.
   */
  export function create(identifier: Identifier, typeNode?: TypeNode, initializer?: Expression): ClassFieldDeclaration
}

/**
 * Read-only view of {@link ClassMethodDeclaration}.
 */
export interface ReadonlyClassMethodDeclaration extends ReadonlyClassMember {
  /**
   * Returns the method identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Method parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Returns the method body, or undefined for a signature.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Whether the method is static.
   */
  readonly isStatic: Boolean
  /**
   * Whether the method is abstract.
   */
  readonly isAbstract: Boolean
  /**
   * Whether the method overrides a base member.
   */
  readonly isOverride: Boolean
  /**
   * Whether the method is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Whether the method is a generator.
   */
  readonly isGenerator: Boolean
  /**
   * Annotations attached to the method in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a method declaration.
 */
export interface ClassMethodDeclaration extends ClassMember, ReadonlyClassMethodDeclaration {
  /**
   * Returns the method identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the method identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Method parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: TypeNode[]

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the method body, or undefined for a signature.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the method body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Whether the method is static.
   */
  isStatic: Boolean

  /**
   * Whether the method is abstract.
   */
  isAbstract: Boolean

  /**
   * Whether the method overrides a base member.
   */
  isOverride: Boolean

  /**
   * Whether the method is asynchronous.
   */
  isAsync: Boolean

  /**
   * Whether the method is a generator.
   */
  isGenerator: Boolean

  /**
   * Annotations attached to the method in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class method declaration nodes.
 */
export namespace ClassMethodDeclaration {
  /**
   * Creates a class method declaration node.
   * @param identifier The method identifier.
   * @param parameters The method parameters.
   * @param body The optional method body.
   * @param returnType The optional explicit return type.
   * @param withEffects The escaping effect row items declared after the return type.
   * @returns A new ClassMethodDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], body?: BlockStatement, returnType?: TypeNode, withEffects?: TypeNode[]): ClassMethodDeclaration
}

/**
 * Read-only view of {@link ClassGetterDeclaration}.
 */
export interface ReadonlyClassGetterDeclaration extends ReadonlyClassMember {
  /**
   * Returns the getter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the getter body, or undefined for a signature.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Whether the getter is static.
   */
  readonly isStatic: Boolean
  /**
   * Whether the getter is abstract.
   */
  readonly isAbstract: Boolean
  /**
   * Whether the getter is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Annotations attached to the getter in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a getter declaration.
 */
export interface ClassGetterDeclaration extends ClassMember, ReadonlyClassGetterDeclaration {
  /**
   * Returns the getter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the getter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the getter body, or undefined for a signature.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the getter body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Whether the getter is static.
   */
  isStatic: Boolean

  /**
   * Whether the getter is abstract.
   */
  isAbstract: Boolean

  /**
   * Whether the getter is asynchronous.
   */
  isAsync: Boolean

  /**
   * Annotations attached to the getter in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class getter declaration nodes.
 */
export namespace ClassGetterDeclaration {
  /**
   * Creates a class getter declaration node.
   * @param identifier The getter identifier.
   * @param body The optional getter body.
   * @param returnType The optional explicit return type.
   * @returns A new ClassGetterDeclaration node.
   */
  export function create(identifier: Identifier, body?: BlockStatement, returnType?: TypeNode): ClassGetterDeclaration
}

/**
 * Read-only view of {@link ClassSetterDeclaration}.
 */
export interface ReadonlyClassSetterDeclaration extends ReadonlyClassMember {
  /**
   * Returns the setter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Setter parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the setter body, or undefined for a signature.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Whether the setter is static.
   */
  readonly isStatic: Boolean
  /**
   * Whether the setter is abstract.
   */
  readonly isAbstract: Boolean
  /**
   * Annotations attached to the setter in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a setter declaration.
 */
export interface ClassSetterDeclaration extends ClassMember, ReadonlyClassSetterDeclaration {
  /**
   * Returns the setter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the setter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Setter parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the setter body, or undefined for a signature.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the setter body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Whether the setter is static.
   */
  isStatic: Boolean

  /**
   * Whether the setter is abstract.
   */
  isAbstract: Boolean

  /**
   * Annotations attached to the setter in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class setter declaration nodes.
 */
export namespace ClassSetterDeclaration {
  /**
   * Creates a class setter declaration node.
   * @param identifier The setter identifier.
   * @param parameters The setter parameters.
   * @param body The optional setter body.
   * @returns A new ClassSetterDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], body?: BlockStatement): ClassSetterDeclaration
}

/**
 * Read-only view of {@link ClassConstructorDeclaration}.
 */
export interface ReadonlyClassConstructorDeclaration extends ReadonlyClassMember {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Constructor parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the constructor body, or undefined for an overload signature.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>
  /**
   * Annotations attached to the constructor in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a constructor declaration.
 */
export interface ClassConstructorDeclaration extends ClassMember, ReadonlyClassConstructorDeclaration {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Constructor parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the constructor body, or undefined for an overload signature.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the constructor body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Returns the access modifier, or undefined when default public.
   */
  getAccessModifier(): Optional<AccessModifier>

  /**
   * Replaces the access modifier.
   * @param accessModifier The new modifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setAccessModifier(accessModifier?: AccessModifier): this

  /**
   * Annotations attached to the constructor in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for class constructor declaration nodes.
 */
export namespace ClassConstructorDeclaration {
  /**
   * Creates a class constructor declaration node.
   * @param parameters The constructor parameters.
   * @param body The optional constructor body.
   * @param typeParameters The generic type parameters.
   * @returns A new ClassConstructorDeclaration node.
   */
  export function create(parameters?: Parameter[], body?: BlockStatement, typeParameters?: TypeParameter[]): ClassConstructorDeclaration
}

/**
 * Read-only view of {@link StaticBlockDeclaration}.
 */
export interface ReadonlyStaticBlockDeclaration extends ReadonlyClassMember {
  /**
   * Returns the static block body.
   */
  getBody(): ReadonlyBlockStatement
  /**
   * Annotations attached to the static block in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Class member node for a static initialization block.
 */
export interface StaticBlockDeclaration extends ClassMember, ReadonlyStaticBlockDeclaration {
  /**
   * Returns the static block body.
   */
  getBody(): BlockStatement

  /**
   * Replaces the static block body.
   * @param body The new block body.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this

  /**
   * Annotations attached to the static block in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for static block declaration nodes.
 */
export namespace StaticBlockDeclaration {
  /**
   * Creates a static block declaration node.
   * @param body The block body.
   * @returns A new StaticBlockDeclaration node.
   */
  export function create(body?: BlockStatement): StaticBlockDeclaration
}

/**
 * Read-only view of {@link InterfaceMember}.
 */
export interface ReadonlyInterfaceMember extends ReadonlyNode {}

/**
 * Shared category for interface member nodes.
 */
export interface InterfaceMember extends Node, ReadonlyInterfaceMember {}

/**
 * Read-only view of {@link InterfaceFieldDeclaration}.
 */
export interface ReadonlyInterfaceFieldDeclaration extends ReadonlyInterfaceMember {
  /**
   * Returns the field identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the field type.
   */
  getType(): ReadonlyTypeNode
  /**
   * Whether the field is optional.
   */
  readonly isOptional: Boolean
  /**
   * Whether the field is readonly.
   */
  readonly isReadonly: Boolean
  /**
   * Annotations attached to the field in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a field declaration.
 */
export interface InterfaceFieldDeclaration extends InterfaceMember, ReadonlyInterfaceFieldDeclaration {
  /**
   * Returns the field identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the field identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the field type.
   */
  getType(): TypeNode

  /**
   * Replaces the field type.
   * @param typeNode The new field type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this

  /**
   * Whether the field is optional.
   */
  isOptional: Boolean

  /**
   * Whether the field is readonly.
   */
  isReadonly: Boolean

  /**
   * Annotations attached to the field in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface field declaration nodes.
 */
export namespace InterfaceFieldDeclaration {
  /**
   * Creates an interface field declaration node.
   * @param identifier The field identifier.
   * @param typeNode The field type.
   * @returns A new InterfaceFieldDeclaration node.
   */
  export function create(identifier: Identifier, typeNode: TypeNode): InterfaceFieldDeclaration
}

/**
 * Read-only view of {@link InterfaceMethodDeclaration}.
 */
export interface ReadonlyInterfaceMethodDeclaration extends ReadonlyInterfaceMember {
  /**
   * Returns the method identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Method parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Whether the method is optional.
   */
  readonly isOptional: Boolean
  /**
   * Whether the method is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Whether the method is a generator.
   */
  readonly isGenerator: Boolean
  /**
   * Annotations attached to the method in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a method declaration.
 */
export interface InterfaceMethodDeclaration extends InterfaceMember, ReadonlyInterfaceMethodDeclaration {
  /**
   * Returns the method identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the method identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Method parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: TypeNode[]

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the default implementation body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Whether the method is optional.
   */
  isOptional: Boolean

  /**
   * Whether the method is asynchronous.
   */
  isAsync: Boolean

  /**
   * Whether the method is a generator.
   */
  isGenerator: Boolean

  /**
   * Annotations attached to the method in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface method declaration nodes.
 */
export namespace InterfaceMethodDeclaration {
  /**
   * Creates an interface method declaration node.
   * @param identifier The method identifier.
   * @param parameters The method parameters.
   * @param returnType The optional explicit return type.
   * @param body The optional default implementation body.
   * @param withEffects The escaping effect row items declared after the return type.
   * @returns A new InterfaceMethodDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], returnType?: TypeNode, body?: BlockStatement, withEffects?: TypeNode[]): InterfaceMethodDeclaration
}

/**
 * Read-only view of {@link InterfaceGetterDeclaration}.
 */
export interface ReadonlyInterfaceGetterDeclaration extends ReadonlyInterfaceMember {
  /**
   * Returns the getter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Annotations attached to the getter in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a getter declaration.
 */
export interface InterfaceGetterDeclaration extends InterfaceMember, ReadonlyInterfaceGetterDeclaration {
  /**
   * Returns the getter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the getter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the default implementation body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Annotations attached to the getter in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface getter declaration nodes.
 */
export namespace InterfaceGetterDeclaration {
  /**
   * Creates an interface getter declaration node.
   * @param identifier The getter identifier.
   * @param returnType The optional explicit return type.
   * @param body The optional default implementation body.
   * @returns A new InterfaceGetterDeclaration node.
   */
  export function create(identifier: Identifier, returnType?: TypeNode, body?: BlockStatement): InterfaceGetterDeclaration
}

/**
 * Read-only view of {@link InterfaceSetterDeclaration}.
 */
export interface ReadonlyInterfaceSetterDeclaration extends ReadonlyInterfaceMember {
  /**
   * Returns the setter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Setter parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<ReadonlyBlockStatement>
  /**
   * Annotations attached to the setter in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a setter declaration.
 */
export interface InterfaceSetterDeclaration extends InterfaceMember, ReadonlyInterfaceSetterDeclaration {
  /**
   * Returns the setter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the setter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Setter parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the default implementation body, or undefined when absent.
   */
  getBody(): Optional<BlockStatement>

  /**
   * Replaces the default implementation body.
   * @param body The new body, or undefined to remove it.
   * @returns This node for chaining.
   */
  setBody(body?: BlockStatement): this

  /**
   * Annotations attached to the setter in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface setter declaration nodes.
 */
export namespace InterfaceSetterDeclaration {
  /**
   * Creates an interface setter declaration node.
   * @param identifier The setter identifier.
   * @param parameters The setter parameters.
   * @param body The optional default implementation body.
   * @returns A new InterfaceSetterDeclaration node.
   */
  export function create(identifier: Identifier, parameters?: Parameter[], body?: BlockStatement): InterfaceSetterDeclaration
}

/**
 * Read-only view of {@link InterfaceCallSignature}.
 */
export interface ReadonlyInterfaceCallSignature extends ReadonlyInterfaceMember {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Signature parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the call signature return type.
   */
  getReturnType(): ReadonlyTypeNode
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Annotations attached to the signature in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a call signature.
 */
export interface InterfaceCallSignature extends InterfaceMember, ReadonlyInterfaceCallSignature {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Signature parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the call signature return type.
   */
  getReturnType(): TypeNode
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: TypeNode[]

  /**
   * Replaces the call signature return type.
   * @param returnType The new return type.
   * @returns This node for chaining.
   */
  setReturnType(returnType: TypeNode): this

  /**
   * Annotations attached to the signature in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface call signature nodes.
 */
export namespace InterfaceCallSignature {
  /**
   * Creates an interface call signature node.
   * @param parameters The signature parameters.
   * @param returnType The signature return type.
   * @param typeParameters The generic type parameters.
   * @param withEffects The escaping effect row items declared after the return type.
   * @returns A new InterfaceCallSignature node.
   */
  export function create(parameters?: Parameter[], returnType?: TypeNode, typeParameters?: TypeParameter[], withEffects?: TypeNode[]): InterfaceCallSignature
}

/**
 * Read-only view of {@link InterfaceConstructSignature}.
 */
export interface ReadonlyInterfaceConstructSignature extends ReadonlyInterfaceMember {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Signature parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the constructed type.
   */
  getReturnType(): ReadonlyTypeNode
  /**
   * Annotations attached to the signature in source order.
   */
  readonly annotations: ReadonlyArray<ReadonlyAnnotation>
}

/**
 * Interface member node for a construct signature.
 */
export interface InterfaceConstructSignature extends InterfaceMember, ReadonlyInterfaceConstructSignature {
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Signature parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the constructed type.
   */
  getReturnType(): TypeNode

  /**
   * Replaces the constructed type.
   * @param returnType The new return type.
   * @returns This node for chaining.
   */
  setReturnType(returnType: TypeNode): this

  /**
   * Annotations attached to the signature in source order.
   */
  readonly annotations: Annotation[]
}

/**
 * Factory for interface construct signature nodes.
 */
export namespace InterfaceConstructSignature {
  /**
   * Creates an interface construct signature node.
   * @param parameters The signature parameters.
   * @param returnType The constructed type.
   * @param typeParameters The generic type parameters.
   * @returns A new InterfaceConstructSignature node.
   */
  export function create(parameters?: Parameter[], returnType?: TypeNode, typeParameters?: TypeParameter[]): InterfaceConstructSignature
}

/**
 * Variable declaration category.
 */
export enum VariableKind {
  /**
   * Mutable let binding.
   */
  Let = 0,
  /**
   * Immutable const binding.
   */
  Const = 1,
  /**
   * Resource-managing using binding.
   */
  Using = 2
}

/**
 * Read-only view of {@link BlockStatement}.
 */
export interface ReadonlyBlockStatement extends ReadonlyStatement {
  /**
   * Statements in source order.
   */
  readonly statements: ReadonlyArray<ReadonlyStatement>
}

/**
 * Statement node for a braced statement block.
 */
export interface BlockStatement extends Statement, ReadonlyBlockStatement {
  /**
   * Statements in source order.
   */
  readonly statements: Statement[]
}

/**
 * Factory for block statement nodes.
 */
export namespace BlockStatement {
  /**
   * Creates a block statement node.
   * @param statements The statements inside the block.
   * @returns A new BlockStatement node.
   */
  export function create(statements?: Statement[]): BlockStatement
}

/**
 * Read-only view of {@link VariableStatement}.
 */
export interface ReadonlyVariableStatement extends ReadonlyStatement {
  /**
   * Returns the declaration keyword category.
   */
  getVariableKind(): VariableKind
  /**
   * Whether this is an awaited using declaration.
   */
  readonly isAwait: Boolean
  /**
   * Whether this variable statement is exported.
   */
  readonly isExported: Boolean
  /**
   * Returns the declared binding pattern.
   */
  getPattern(): ReadonlyBindingPattern
  /**
   * Returns the explicit declared type, or undefined when inferred.
   */
  getType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the initializer expression, or undefined when absent.
   */
  getInitializer(): Optional<ReadonlyExpression>
}

/**
 * Statement node for a lexical bindings declaration.
 */
export interface VariableStatement extends Statement, ReadonlyVariableStatement {
  /**
   * Returns the declaration keyword category.
   */
  getVariableKind(): VariableKind

  /**
   * Replaces the declaration keyword category.
   * @param kind The new variable kind.
   * @returns This node for chaining.
   */
  setVariableKind(kind: VariableKind): this

  /**
   * Whether this is an awaited using declaration.
   */
  isAwait: Boolean

  /**
   * Whether this variable statement is exported.
   */
  isExported: Boolean

  /**
   * Returns the declared binding pattern.
   */
  getPattern(): BindingPattern

  /**
   * Replaces the declared binding pattern.
   * @param pattern The new binding pattern.
   * @returns This node for chaining.
   */
  setPattern(pattern: BindingPattern): this

  /**
   * Returns the explicit declared type, or undefined when inferred.
   */
  getType(): Optional<TypeNode>

  /**
   * Replaces the explicit declared type.
   * @param typeNode The new type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setType(typeNode?: TypeNode): this

  /**
   * Returns the initializer expression, or undefined when absent.
   */
  getInitializer(): Optional<Expression>

  /**
   * Replaces the initializer expression.
   * @param initializer The new initializer, or undefined to remove it.
   * @returns This node for chaining.
   */
  setInitializer(initializer?: Expression): this
}

/**
 * Factory for variable statement nodes.
 */
export namespace VariableStatement {
  /**
   * Creates a variable statement node.
   * @param variableKind The declaration keyword category.
   * @param pattern The declared binding pattern.
   * @param typeNode The optional explicit type.
   * @param initializer The optional initializer expression.
   * @returns A new VariableStatement node.
   */
  export function create(variableKind: VariableKind, pattern: BindingPattern, typeNode?: TypeNode, initializer?: Expression): VariableStatement
}

/**
 * Read-only view of {@link TypeStatement}.
 */
export interface ReadonlyTypeStatement extends ReadonlyStatement {
  /**
   * Whether this type statement is exported.
   */
  readonly isExported: Boolean
  /**
   * Returns the declared type identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Returns the declared type syntax.
   */
  getType(): ReadonlyTypeNode
}

/**
 * Statement node for a type statement declaration.
 */
export interface TypeStatement extends Statement, ReadonlyTypeStatement {
  /**
   * Whether this type statement is exported.
   */
  isExported: Boolean

  /**
   * Returns the declared type identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the declared type identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Returns the declared type syntax.
   */
  getType(): TypeNode

  /**
   * Replaces the declared type syntax.
   * @param typeNode The new type node.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this
}

/**
 * Factory for type statement nodes.
 */
export namespace TypeStatement {
  /**
   * Creates a type statement node.
   * @param identifier The type identifier.
   * @param type The declared type syntax.
   * @returns A new TypeStatement node.
   */
  export function create(identifier: Identifier, type: TypeNode): TypeStatement
}

/**
 * Read-only view of {@link IfStatement}.
 */
export interface ReadonlyIfStatement extends ReadonlyStatement {
  /**
   * Returns the branch condition expression.
   */
  getCondition(): ReadonlyExpression
  /**
   * Returns the consequent branch statement.
   */
  getThenBranch(): ReadonlyStatement
  /**
   * Returns the alternative branch, or undefined when absent.
   */
  getElseBranch(): Optional<ReadonlyStatement>
}

/**
 * Statement node for an if statement.
 */
export interface IfStatement extends Statement, ReadonlyIfStatement {
  /**
   * Returns the branch condition expression.
   */
  getCondition(): Expression

  /**
   * Replaces the branch condition expression.
   * @param condition The new condition expression.
   * @returns This node for chaining.
   */
  setCondition(condition: Expression): this

  /**
   * Returns the consequent branch statement.
   */
  getThenBranch(): Statement

  /**
   * Replaces the consequent branch statement.
   * @param thenBranch The new then branch.
   * @returns This node for chaining.
   */
  setThenBranch(thenBranch: Statement): this

  /**
   * Returns the alternative branch, or undefined when absent.
   */
  getElseBranch(): Optional<Statement>

  /**
   * Replaces the alternative branch statement.
   * @param elseBranch The new else branch, or undefined to remove it.
   * @returns This node for chaining.
   */
  setElseBranch(elseBranch?: Statement): this
}

/**
 * Factory for if statement nodes.
 */
export namespace IfStatement {
  /**
   * Creates an if statement node.
   * @param condition The branch condition expression.
   * @param thenBranch The consequent branch statement.
   * @param elseBranch The optional alternative branch statement.
   * @returns A new IfStatement node.
   */
  export function create(condition: Expression, thenBranch: Statement, elseBranch?: Statement): IfStatement
}

/**
 * Read-only view of {@link IterationStatement}.
 */
export interface ReadonlyIterationStatement extends ReadonlyStatement {
  /**
   * Returns the optional loop label identifier.
   */
  getLabel(): Optional<ReadonlyIdentifier>
  /**
   * Returns the loop body statement.
   */
  getBody(): ReadonlyStatement
}

/**
 * Abstract base category for iteration statements.
 */
export interface IterationStatement extends Statement, ReadonlyIterationStatement {
  /**
   * Returns the optional loop label identifier.
   */
  getLabel(): Optional<Identifier>

  /**
   * Replaces the loop label identifier.
   * @param label The new label, or undefined to remove it.
   * @returns This node for chaining.
   */
  setLabel(label?: Identifier): this

  /**
   * Returns the loop body statement.
   */
  getBody(): Statement

  /**
   * Replaces the loop body statement.
   * @param body The new loop body.
   * @returns This node for chaining.
   */
  setBody(body: Statement): this
}

/**
 * Read-only view of {@link WhileStatement}.
 */
export interface ReadonlyWhileStatement extends ReadonlyIterationStatement {
  /**
   * Returns the loop condition expression.
   */
  getCondition(): ReadonlyExpression
}

/**
 * Statement node for a while loop.
 */
export interface WhileStatement extends IterationStatement, ReadonlyWhileStatement {
  /**
   * Returns the loop condition expression.
   */
  getCondition(): Expression

  /**
   * Replaces the loop condition expression.
   * @param condition The new condition expression.
   * @returns This node for chaining.
   */
  setCondition(condition: Expression): this
}

/**
 * Factory for while statement nodes.
 */
export namespace WhileStatement {
  /**
   * Creates a while statement node.
   * @param condition The loop condition expression.
   * @param body The loop body statement.
   * @returns A new WhileStatement node.
   */
  export function create(condition: Expression, body: Statement): WhileStatement
}

/**
 * Read-only view of {@link DoWhileStatement}.
 */
export interface ReadonlyDoWhileStatement extends ReadonlyIterationStatement {
  /**
   * Returns the loop condition expression.
   */
  getCondition(): ReadonlyExpression
}

/**
 * Statement node for a do while loop.
 */
export interface DoWhileStatement extends IterationStatement, ReadonlyDoWhileStatement {
  /**
   * Returns the loop condition expression.
   */
  getCondition(): Expression

  /**
   * Replaces the loop condition expression.
   * @param condition The new condition expression.
   * @returns This node for chaining.
   */
  setCondition(condition: Expression): this
}

/**
 * Factory for do while statement nodes.
 */
export namespace DoWhileStatement {
  /**
   * Creates a do while statement node.
   * @param condition The loop condition expression.
   * @param body The loop body statement.
   * @returns A new DoWhileStatement node.
   */
  export function create(condition: Expression, body: Statement): DoWhileStatement
}

/**
 * Read-only view of {@link ForStatement}.
 */
export interface ReadonlyForStatement extends ReadonlyIterationStatement {
  /**
   * Returns the loop initializer statement or expression, or undefined when absent.
   */
  getInitializer(): Optional<ReadonlyStatement | ReadonlyExpression>
  /**
   * Returns the loop condition expression, or undefined when absent.
   */
  getCondition(): Optional<ReadonlyExpression>
  /**
   * Returns the loop update expression, or undefined when absent.
   */
  getUpdate(): Optional<ReadonlyExpression>
}

/**
 * Statement node for a classic for loop.
 */
export interface ForStatement extends IterationStatement, ReadonlyForStatement {
  /**
   * Returns the loop initializer statement or expression, or undefined when absent.
   */
  getInitializer(): Optional<Statement | Expression>

  /**
   * Replaces the loop initializer.
   * @param initializer The new initializer, or undefined to remove it.
   * @returns This node for chaining.
   */
  setInitializer(initializer?: Statement | Expression): this

  /**
   * Returns the loop condition expression, or undefined when absent.
   */
  getCondition(): Optional<Expression>

  /**
   * Replaces the loop condition expression.
   * @param condition The new condition, or undefined to remove it.
   * @returns This node for chaining.
   */
  setCondition(condition?: Expression): this

  /**
   * Returns the loop update expression, or undefined when absent.
   */
  getUpdate(): Optional<Expression>

  /**
   * Replaces the loop update expression.
   * @param update The new update expression, or undefined to remove it.
   * @returns This node for chaining.
   */
  setUpdate(update?: Expression): this
}

/**
 * Factory for for statement nodes.
 */
export namespace ForStatement {
  /**
   * Creates a for statement node.
   * @param initializer The optional initializer statement or expression.
   * @param condition The optional condition expression.
   * @param update The optional update expression.
   * @param body The loop body statement.
   * @returns A new ForStatement node.
   */
  export function create(initializer: Optional<Statement | Expression>, condition: Optional<Expression>, update: Optional<Expression>, body: Statement): ForStatement
}

/**
 * Read-only view of {@link ForInStatement}.
 */
export interface ReadonlyForInStatement extends ReadonlyIterationStatement {
  /**
   * Returns the loop binding pattern.
   */
  getBinding(): ReadonlyBindingPattern
  /**
   * Returns the enumerated expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Statement node for a for in loop.
 */
export interface ForInStatement extends IterationStatement, ReadonlyForInStatement {
  /**
   * Returns the loop binding pattern.
   */
  getBinding(): BindingPattern

  /**
   * Replaces the loop binding pattern.
   * @param binding The new binding pattern.
   * @returns This node for chaining.
   */
  setBinding(binding: BindingPattern): this

  /**
   * Returns the enumerated expression.
   */
  getExpression(): Expression

  /**
   * Replaces the enumerated expression.
   * @param expression The new enumerated expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for for in statement nodes.
 */
export namespace ForInStatement {
  /**
   * Creates a for in statement node.
   * @param binding The loop binding pattern.
   * @param expression The enumerated expression.
   * @param body The loop body statement.
   * @returns A new ForInStatement node.
   */
  export function create(binding: BindingPattern, expression: Expression, body: Statement): ForInStatement
}

/**
 * Read-only view of {@link ForOfStatement}.
 */
export interface ReadonlyForOfStatement extends ReadonlyIterationStatement {
  /**
   * Whether this is an awaited for await of loop.
   */
  readonly isAwait: Boolean
  /**
   * Returns the loop binding pattern.
   */
  getBinding(): ReadonlyBindingPattern
  /**
   * Returns the iterated expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Statement node for a for of loop.
 */
export interface ForOfStatement extends IterationStatement, ReadonlyForOfStatement {
  /**
   * Whether this is an awaited for await of loop.
   */
  isAwait: Boolean

  /**
   * Returns the loop binding pattern.
   */
  getBinding(): BindingPattern

  /**
   * Replaces the loop binding pattern.
   * @param binding The new binding pattern.
   * @returns This node for chaining.
   */
  setBinding(binding: BindingPattern): this

  /**
   * Returns the iterated expression.
   */
  getExpression(): Expression

  /**
   * Replaces the iterated expression.
   * @param expression The new iterated expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for for of statement nodes.
 */
export namespace ForOfStatement {
  /**
   * Creates a for of statement node.
   * @param binding The loop binding pattern.
   * @param expression The iterated expression.
   * @param body The loop body statement.
   * @param isAwait Whether the loop is awaited.
   * @returns A new ForOfStatement node.
   */
  export function create(binding: BindingPattern, expression: Expression, body: Statement, isAwait?: Boolean): ForOfStatement
}

/**
 * Read-only view of {@link ReturnStatement}.
 */
export interface ReadonlyReturnStatement extends ReadonlyStatement {
  /**
   * Returns the returned expression or type, or undefined when absent.
   */
  getValue(): Optional<ReadonlyExpression | ReadonlyTypeNode>
}

/**
 * Statement node for a return statement.
 */
export interface ReturnStatement extends Statement, ReadonlyReturnStatement {
  /**
   * Returns the returned expression or type, or undefined when absent.
   */
  getValue(): Optional<Expression | TypeNode>

  /**
   * Replaces the returned expression or type.
   * @param value The new return value, or undefined to remove it.
   * @returns This node for chaining.
   */
  setValue(value?: Expression | TypeNode): this
}

/**
 * Factory for return statement nodes.
 */
export namespace ReturnStatement {
  /**
   * Creates a return statement node.
   * @param value The optional returned expression or type.
   * @returns A new ReturnStatement node.
   */
  export function create(value?: Expression | TypeNode): ReturnStatement
}

/**
 * Read-only view of {@link BreakStatement}.
 */
export interface ReadonlyBreakStatement extends ReadonlyStatement {
  /**
   * Returns the optional target label identifier.
   */
  getLabel(): Optional<ReadonlyIdentifier>
}

/**
 * Statement node for a break statement.
 */
export interface BreakStatement extends Statement, ReadonlyBreakStatement {
  /**
   * Returns the optional target label identifier.
   */
  getLabel(): Optional<Identifier>

  /**
   * Replaces the target label identifier.
   * @param label The new label, or undefined to remove it.
   * @returns This node for chaining.
   */
  setLabel(label?: Identifier): this
}

/**
 * Factory for break statement nodes.
 */
export namespace BreakStatement {
  /**
   * Creates a break statement node.
   * @param label The optional target label identifier.
   * @returns A new BreakStatement node.
   */
  export function create(label?: Identifier): BreakStatement
}

/**
 * Read-only view of {@link ContinueStatement}.
 */
export interface ReadonlyContinueStatement extends ReadonlyStatement {
  /**
   * Returns the optional target label identifier.
   */
  getLabel(): Optional<ReadonlyIdentifier>
}

/**
 * Statement node for a continue statement.
 */
export interface ContinueStatement extends Statement, ReadonlyContinueStatement {
  /**
   * Returns the optional target label identifier.
   */
  getLabel(): Optional<Identifier>

  /**
   * Replaces the target label identifier.
   * @param label The new label, or undefined to remove it.
   * @returns This node for chaining.
   */
  setLabel(label?: Identifier): this
}

/**
 * Factory for continue statement nodes.
 */
export namespace ContinueStatement {
  /**
   * Creates a continue statement node.
   * @param label The optional target label identifier.
   * @returns A new ContinueStatement node.
   */
  export function create(label?: Identifier): ContinueStatement
}

/**
 * Read-only view of {@link ThrowStatement}.
 */
export interface ReadonlyThrowStatement extends ReadonlyStatement {
  /**
   * Returns the thrown error expression.
   */
  getValue(): ReadonlyExpression
}

/**
 * Statement node for a throw statement.
 */
export interface ThrowStatement extends Statement, ReadonlyThrowStatement {
  /**
   * Returns the thrown error expression.
   */
  getValue(): Expression

  /**
   * Replaces the thrown error expression.
   * @param value The new thrown error expression.
   * @returns This node for chaining.
   */
  setValue(value: Expression): this
}

/**
 * Factory for throw statement nodes.
 */
export namespace ThrowStatement {
  /**
   * Creates a throw statement node.
   * @param value The thrown error expression.
   * @returns A new ThrowStatement node.
   */
  export function create(value: Expression): ThrowStatement
}

/**
 * Read-only view of {@link TryStatement}.
 */
export interface ReadonlyTryStatement extends ReadonlyStatement {
  /**
   * Returns the guarded try block.
   */
  getBody(): ReadonlyBlockStatement
  /**
   * Catch clauses in source order.
   */
  readonly catches: ReadonlyArray<ReadonlyCatchClause>
  /**
   * Returns the finally block, or undefined when absent.
   */
  getFinally(): Optional<ReadonlyBlockStatement>
}

/**
 * Statement node for a try statement.
 */
export interface TryStatement extends Statement, ReadonlyTryStatement {
  /**
   * Returns the guarded try block.
   */
  getBody(): BlockStatement

  /**
   * Replaces the guarded try block.
   * @param body The new try block.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this

  /**
   * Catch clauses in source order.
   */
  readonly catches: CatchClause[]

  /**
   * Returns the finally block, or undefined when absent.
   */
  getFinally(): Optional<BlockStatement>

  /**
   * Replaces the finally block.
   * @param finallyBlock The new finally block, or undefined to remove it.
   * @returns This node for chaining.
   */
  setFinally(finallyBlock?: BlockStatement): this
}

/**
 * Factory for try statement nodes.
 */
export namespace TryStatement {
  /**
   * Creates a try statement node.
   * @param body The try block.
   * @param catches The catch clauses.
   * @param finallyBlock The optional finally block.
   * @returns A new TryStatement node.
   */
  export function create(body: BlockStatement, catches?: CatchClause[], finallyBlock?: BlockStatement): TryStatement
}

/**
 * Read-only view of {@link CatchClause}.
 */
export interface ReadonlyCatchClause extends ReadonlyNode {
  /**
   * Returns the optional catch pattern, or undefined when catch is unbound.
   */
  getPattern(): Optional<ReadonlyPattern>
  /**
   * Returns the dual-parameter effect handler pattern, or undefined when this
   * clause is an ordinary value catch.
   */
  getEffect(): Optional<ReadonlyEffectCatchPattern>
  /**
   * Returns the optional catch guard expression.
   */
  getGuard(): Optional<ReadonlyExpression>
  /**
   * Returns the catch block body.
   */
  getBody(): ReadonlyBlockStatement
}

/**
 * Node representing one catch clause of a try statement.
 */
export interface CatchClause extends Node, ReadonlyCatchClause {
  /**
   * Returns the optional catch pattern, or undefined when catch is unbound.
   */
  getPattern(): Optional<Pattern>

  /**
   * Replaces the catch pattern.
   * @param pattern The new catch pattern, or undefined to remove it.
   * @returns This node for chaining.
   */
  setPattern(pattern?: Pattern): this

  /**
   * Returns the dual-parameter effect handler pattern, or undefined when this
   * clause is an ordinary value catch.
   */
  getEffect(): Optional<EffectCatchPattern>

  /**
   * Replaces the dual-parameter effect handler pattern.
   * @param effect The new effect handler pattern, or undefined to remove it.
   * @returns This node for chaining.
   */
  setEffect(effect?: EffectCatchPattern): this

  /**
   * Returns the optional catch guard expression.
   */
  getGuard(): Optional<Expression>

  /**
   * Replaces the catch guard expression.
   * @param guard The new guard expression, or undefined to remove it.
   * @returns This node for chaining.
   */
  setGuard(guard?: Expression): this

  /**
   * Returns the catch block body.
   */
  getBody(): BlockStatement

  /**
   * Replaces the catch block body.
   * @param body The new catch block body.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this
}

/**
 * Factory for catch clause nodes.
 */
export namespace CatchClause {
  /**
   * Creates a catch clause node.
   * @param body The catch block body.
   * @param pattern The optional catch pattern.
   * @param guard The optional catch guard expression.
   * @param effect The optional dual-parameter effect handler pattern.
   * @returns A new CatchClause node.
   */
  export function create(body: BlockStatement, pattern?: Pattern, guard?: Expression, effect?: EffectCatchPattern): CatchClause
}

/**
 * Read-only view of {@link EffectCatchPattern}.
 */
export interface ReadonlyEffectCatchPattern extends ReadonlyNode {
  /**
   * Returns the handled effect type, including explicit type arguments.
   */
  getEffect(): ReadonlyTypeNode
  /**
   * Returns the handled operation identifier.
   */
  getOperation(): ReadonlyIdentifier
  /**
   * Parameter patterns bound from the operation arguments in source order.
   */
  readonly parameters: ReadonlyArray<ReadonlyPattern>
  /**
   * Returns the continuation identifier resumed with the operation result.
   */
  getResume(): ReadonlyIdentifier
}

/**
 * Node representing the `Eff.op(patterns...), resume` binding of a control-flow
 * `catch` clause.
 */
export interface EffectCatchPattern extends Node, ReadonlyEffectCatchPattern {
  /**
   * Returns the handled effect type, including explicit type arguments.
   */
  getEffect(): TypeNode

  /**
   * Replaces the handled effect type.
   * @param effect The new effect type reference.
   * @returns This node for chaining.
   */
  setEffect(effect: TypeNode): this

  /**
   * Returns the handled operation identifier.
   */
  getOperation(): Identifier

  /**
   * Replaces the handled operation identifier.
   * @param operation The new operation identifier.
   * @returns This node for chaining.
   */
  setOperation(operation: Identifier): this

  /**
   * Parameter patterns bound from the operation arguments in source order.
   */
  readonly parameters: Pattern[]

  /**
   * Returns the continuation identifier resumed with the operation result.
   */
  getResume(): Identifier

  /**
   * Replaces the continuation identifier.
   * @param resume The new continuation identifier.
   * @returns This node for chaining.
   */
  setResume(resume: Identifier): this
}

/**
 * Factory for effect catch pattern nodes.
 */
export namespace EffectCatchPattern {
  /**
   * Creates an effect catch pattern node.
   * @param effect The handled effect type reference.
   * @param operation The handled operation identifier.
   * @param resume The continuation identifier.
   * @param parameters The operation argument patterns.
   * @returns A new EffectCatchPattern node.
   */
  export function create(effect: TypeNode, operation: Identifier, resume: Identifier, parameters?: Pattern[]): EffectCatchPattern
}

/**
 * Read-only view of {@link ExpressionStatement}.
 */
export interface ReadonlyExpressionStatement extends ReadonlyStatement {
  /**
   * Returns the wrapped expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Statement node wrapping an expression evaluated for its effects.
 */
export interface ExpressionStatement extends Statement, ReadonlyExpressionStatement {
  /**
   * Returns the wrapped expression.
   */
  getExpression(): Expression

  /**
   * Replaces the wrapped expression.
   * @param expression The new expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for expression statement nodes.
 */
export namespace ExpressionStatement {
  /**
   * Creates an expression statement node.
   * @param expression The wrapped expression.
   * @returns A new ExpressionStatement node.
   */
  export function create(expression: Expression): ExpressionStatement
}

/**
 * Read-only view of {@link Expression}.
 */
export interface ReadonlyExpression extends ReadonlyNode {}

/**
 * Root interface for nodes in expression position.
 */
export interface Expression extends Node, ReadonlyExpression {}

/**
 * Read-only view of {@link Literal}.
 */
export interface ReadonlyLiteral extends ReadonlyExpression {}

/**
 * Abstract base category for literal expressions.
 */
export interface Literal extends Expression, ReadonlyLiteral {}

/**
 * Read-only view of {@link IntLiteral}.
 */
export interface ReadonlyIntLiteral extends ReadonlyLiteral {
  /**
   * Returns the integer value.
   */
  getValue(): Int
}

/**
 * Expression node for an integer literal.
 */
export interface IntLiteral extends Literal, ReadonlyIntLiteral {
  /**
   * Returns the integer value.
   */
  getValue(): Int

  /**
   * Replaces the integer value.
   * @param value The new integer value.
   * @returns This node for chaining.
   */
  setValue(value: Int): this
}

/**
 * Factory for integer literal nodes.
 */
export namespace IntLiteral {
  /**
   * Creates an integer literal node.
   * @param value The integer value.
   * @returns A new IntLiteral node.
   */
  export function create(value: Int): IntLiteral
}

/**
 * Read-only view of {@link StringLiteral}.
 */
export interface ReadonlyStringLiteral extends ReadonlyLiteral {
  /**
   * Returns the string value.
   */
  getValue(): String
}

/**
 * Expression node for a string literal.
 */
export interface StringLiteral extends Literal, ReadonlyStringLiteral {
  /**
   * Returns the string value.
   */
  getValue(): String

  /**
   * Replaces the string value.
   * @param value The new string value.
   * @returns This node for chaining.
   */
  setValue(value: String): this
}

/**
 * Factory for string literal nodes.
 */
export namespace StringLiteral {
  /**
   * Creates a string literal node.
   * @param value The string value.
   * @returns A new StringLiteral node.
   */
  export function create(value: String): StringLiteral
}

/**
 * Read-only view of {@link BooleanLiteral}.
 */
export interface ReadonlyBooleanLiteral extends ReadonlyLiteral {
  /**
   * Returns the boolean value.
   */
  getValue(): Boolean
}

/**
 * Expression node for a boolean literal.
 */
export interface BooleanLiteral extends Literal, ReadonlyBooleanLiteral {
  /**
   * Returns the boolean value.
   */
  getValue(): Boolean

  /**
   * Replaces the boolean value.
   * @param value The new boolean value.
   * @returns This node for chaining.
   */
  setValue(value: Boolean): this
}

/**
 * Factory for boolean literal nodes.
 */
export namespace BooleanLiteral {
  /**
   * Creates a boolean literal node.
   * @param value The boolean value.
   * @returns A new BooleanLiteral node.
   */
  export function create(value: Boolean): BooleanLiteral
}

/**
 * Read-only view of {@link FloatLiteral}.
 */
export interface ReadonlyFloatLiteral extends ReadonlyLiteral {
  /**
   * Returns the floating-point value.
   */
  getValue(): Float
}

/**
 * Expression node for a floating-point literal.
 */
export interface FloatLiteral extends Literal, ReadonlyFloatLiteral {
  /**
   * Returns the floating-point value.
   */
  getValue(): Float

  /**
   * Replaces the floating-point value.
   * @param value The new floating-point value.
   * @returns This node for chaining.
   */
  setValue(value: Float): this
}

/**
 * Factory for floating-point literal nodes.
 */
export namespace FloatLiteral {
  /**
   * Creates a floating-point literal node.
   * @param value The floating-point value.
   * @returns A new FloatLiteral node.
   */
  export function create(value: Float): FloatLiteral
}

/**
 * Read-only view of {@link RegExpLiteral}.
 */
export interface ReadonlyRegExpLiteral extends ReadonlyLiteral {
  /**
   * Returns the regular expression source pattern.
   */
  getPattern(): String
  /**
   * Returns the regular expression flag string.
   */
  getFlags(): String
}

/**
 * Expression node for a regular expression literal.
 */
export interface RegExpLiteral extends Literal, ReadonlyRegExpLiteral {
  /**
   * Returns the regular expression source pattern.
   */
  getPattern(): String

  /**
   * Replaces the regular expression source pattern.
   * @param pattern The new pattern text.
   * @returns This node for chaining.
   */
  setPattern(pattern: String): this

  /**
   * Returns the regular expression flag string.
   */
  getFlags(): String

  /**
   * Replaces the regular expression flag string.
   * @param flags The new flag string.
   * @returns This node for chaining.
   */
  setFlags(flags: String): this
}

/**
 * Factory for regular expression literal nodes.
 */
export namespace RegExpLiteral {
  /**
   * Creates a regular expression literal node.
   * @param pattern The pattern source text.
   * @param flags The optional flag string.
   * @returns A new RegExpLiteral node.
   */
  export function create(pattern: String, flags?: String): RegExpLiteral
}

/**
 * Read-only view of {@link NullLiteral}.
 */
export interface ReadonlyNullLiteral extends ReadonlyLiteral {}

/**
 * Expression node for the null literal.
 */
export interface NullLiteral extends Literal, ReadonlyNullLiteral {}

/**
 * Factory for null literal nodes.
 */
export namespace NullLiteral {
  /**
   * Creates a null literal node.
   * @returns A new NullLiteral node.
   */
  export function create(): NullLiteral
}

/**
 * Read-only view of {@link UndefinedLiteral}.
 */
export interface ReadonlyUndefinedLiteral extends ReadonlyLiteral {}

/**
 * Expression node for the undefined literal.
 */
export interface UndefinedLiteral extends Literal, ReadonlyUndefinedLiteral {}

/**
 * Factory for undefined literal nodes.
 */
export namespace UndefinedLiteral {
  /**
   * Creates an undefined literal node.
   * @returns A new UndefinedLiteral node.
   */
  export function create(): UndefinedLiteral
}

/**
 * Read-only view of {@link ArrayLiteral}.
 */
export interface ReadonlyArrayLiteral extends ReadonlyExpression {
  /**
   * Element expressions in source order; holes are undefined entries.
   */
  readonly elements: ReadonlyArray<Optional<ReadonlyExpression>>
}

/**
 * Expression node for an array literal, whose entries may contain holes.
 */
export interface ArrayLiteral extends Expression, ReadonlyArrayLiteral {
  /**
   * Element expressions in source order; holes are undefined entries.
   */
  readonly elements: Optional<Expression>[]
}

/**
 * Factory for array literal nodes.
 */
export namespace ArrayLiteral {
  /**
   * Creates an array literal node.
   * @param elements The element expressions.
   * @returns A new ArrayLiteral node.
   */
  export function create(elements?: Optional<Expression>[]): ArrayLiteral
}

/**
 * Read-only view of {@link TemplateLiteral}.
 */
export interface ReadonlyTemplateLiteral extends ReadonlyExpression {
  /**
   * Returns the optional tag expression.
   */
  getTag(): Optional<ReadonlyExpression>
  /**
   * Template static segments in source order.
   */
  readonly quasis: ReadonlyArray<String>
  /**
   * Interpolated expressions in source order.
   */
  readonly interpolations: ReadonlyArray<ReadonlyInterpolation>
}

/**
 * Expression node for a template literal, optionally tagged.
 */
export interface TemplateLiteral extends Expression, ReadonlyTemplateLiteral {
  /**
   * Returns the optional tag expression.
   */
  getTag(): Optional<Expression>

  /**
   * Replaces the tag expression.
   * @param tag The new tag expression, or undefined to remove it.
   * @returns This node for chaining.
   */
  setTag(tag?: Expression): this

  /**
   * Template static segments in source order.
   */
  readonly quasis: String[]

  /**
   * Interpolated expressions in source order.
   */
  readonly interpolations: Interpolation[]
}

/**
 * Factory for template literal nodes.
 */
export namespace TemplateLiteral {
  /**
   * Creates a template literal node.
   * @param quasis The static template segments.
   * @param interpolations The interpolated expressions.
   * @param tag The optional tag expression.
   * @returns A new TemplateLiteral node.
   */
  export function create(quasis?: String[], interpolations?: Interpolation[], tag?: Expression): TemplateLiteral
}

/**
 * Read-only view of {@link SpreadExpression}.
 */
export interface ReadonlySpreadExpression extends ReadonlyExpression {
  /**
   * Returns the spread operand expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Expression node for a spread expression.
 */
export interface SpreadExpression extends Expression, ReadonlySpreadExpression {
  /**
   * Returns the spread operand expression.
   */
  getExpression(): Expression

  /**
   * Replaces the spread operand expression.
   * @param expression The new operand expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for spread expression nodes.
 */
export namespace SpreadExpression {
  /**
   * Creates a spread expression node.
   * @param expression The spread operand expression.
   * @returns A new SpreadExpression node.
   */
  export function create(expression: Expression): SpreadExpression
}

/**
 * Read-only view of {@link ThisExpression}.
 */
export interface ReadonlyThisExpression extends ReadonlyExpression {}

/**
 * Expression node for the this receiver.
 */
export interface ThisExpression extends Expression, ReadonlyThisExpression {}

/**
 * Factory for this expression nodes.
 */
export namespace ThisExpression {
  /**
   * Creates a this expression node.
   * @returns A new ThisExpression node.
   */
  export function create(): ThisExpression
}

/**
 * Read-only view of {@link SuperExpression}.
 */
export interface ReadonlySuperExpression extends ReadonlyExpression {}

/**
 * Expression node for the super receiver.
 */
export interface SuperExpression extends Expression, ReadonlySuperExpression {}

/**
 * Factory for super expression nodes.
 */
export namespace SuperExpression {
  /**
   * Creates a super expression node.
   * @returns A new SuperExpression node.
   */
  export function create(): SuperExpression
}

/**
 * Read-only view of {@link ParenthesizedExpression}.
 */
export interface ReadonlyParenthesizedExpression extends ReadonlyExpression {
  /**
   * Returns the inner expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Expression node for a parenthesized expression.
 */
export interface ParenthesizedExpression extends Expression, ReadonlyParenthesizedExpression {
  /**
   * Returns the inner expression.
   */
  getExpression(): Expression

  /**
   * Replaces the inner expression.
   * @param expression The new inner expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for parenthesized expression nodes.
 */
export namespace ParenthesizedExpression {
  /**
   * Creates a parenthesized expression node.
   * @param expression The inner expression.
   * @returns A new ParenthesizedExpression node.
   */
  export function create(expression: Expression): ParenthesizedExpression
}

/**
 * Unary operator category.
 */
export enum UnaryOperator {
  /**
   * Unary plus.
   */
  Positive = 0,
  /**
   * Unary negation.
   */
  Negation = 1,
  /**
   * Logical not.
   */
  LogicalNot = 2,
  /**
   * Bitwise not.
   */
  BitwiseNot = 3
}

/**
 * Read-only view of {@link UnaryExpression}.
 */
export interface ReadonlyUnaryExpression extends ReadonlyExpression {
  /**
   * Returns the unary operator.
   */
  getOperator(): UnaryOperator
  /**
   * Returns the unary operand expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Expression node for a unary operation.
 */
export interface UnaryExpression extends Expression, ReadonlyUnaryExpression {
  /**
   * Returns the unary operator.
   */
  getOperator(): UnaryOperator

  /**
   * Replaces the unary operator.
   * @param operator The new operator.
   * @returns This node for chaining.
   */
  setOperator(operator: UnaryOperator): this

  /**
   * Returns the unary operand expression.
   */
  getExpression(): Expression

  /**
   * Replaces the unary operand expression.
   * @param expression The new operand expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for unary expression nodes.
 */
export namespace UnaryExpression {
  /**
   * Creates a unary expression node.
   * @param operator The unary operator.
   * @param expression The operand expression.
   * @returns A new UnaryExpression node.
   */
  export function create(operator: UnaryOperator, expression: Expression): UnaryExpression
}

/**
 * Update operator category.
 */
export enum UpdateOperator {
  /**
   * Prefix or postfix increment.
   */
  Increment = 0,
  /**
   * Prefix or postfix decrement.
   */
  Decrement = 1
}

/**
 * Read-only view of {@link UpdateExpression}.
 */
export interface ReadonlyUpdateExpression extends ReadonlyExpression {
  /**
   * Returns the update operator.
   */
  getOperator(): UpdateOperator
  /**
   * Whether the operator is written before the operand.
   */
  readonly isPrefix: Boolean
  /**
   * Returns the updated operand expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Expression node for a prefix or postfix update operation.
 */
export interface UpdateExpression extends Expression, ReadonlyUpdateExpression {
  /**
   * Returns the update operator.
   */
  getOperator(): UpdateOperator

  /**
   * Replaces the update operator.
   * @param operator The new operator.
   * @returns This node for chaining.
   */
  setOperator(operator: UpdateOperator): this

  /**
   * Whether the operator is written before the operand.
   */
  isPrefix: Boolean

  /**
   * Returns the updated operand expression.
   */
  getExpression(): Expression

  /**
   * Replaces the updated operand expression.
   * @param expression The new operand expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for update expression nodes.
 */
export namespace UpdateExpression {
  /**
   * Creates an update expression node.
   * @param operator The update operator.
   * @param expression The operand expression.
   * @param isPrefix Whether the operator precedes the operand.
   * @returns A new UpdateExpression node.
   */
  export function create(operator: UpdateOperator, expression: Expression, isPrefix?: Boolean): UpdateExpression
}

/**
 * Binary operator category for equality comparison.
 */
export enum BinaryOperator {
  /**
   * Equality comparison; strictness is selected by isStrict.
   */
  Equal = 0,
  /**
   * Inequality comparison; strictness is selected by isStrict.
   */
  NotEqual = 1
}

/**
 * Read-only view of {@link BinaryExpression}.
 */
export interface ReadonlyBinaryExpression extends ReadonlyExpression {
  /**
   * Returns the left operand expression.
   */
  getLeft(): ReadonlyExpression
  /**
   * Returns the binary operator.
   */
  getOperator(): BinaryOperator
  /**
   * Returns the right operand expression.
   */
  getRight(): ReadonlyExpression
  /**
   * Whether the equality comparison uses strict equality.
   */
  readonly isStrict: Boolean
}

/**
 * Expression node for a binary comparison operation.
 */
export interface BinaryExpression extends Expression, ReadonlyBinaryExpression {
  /**
   * Returns the left operand expression.
   */
  getLeft(): Expression

  /**
   * Replaces the left operand expression.
   * @param left The new left operand.
   * @returns This node for chaining.
   */
  setLeft(left: Expression): this

  /**
   * Returns the binary operator.
   */
  getOperator(): BinaryOperator

  /**
   * Replaces the binary operator.
   * @param operator The new operator.
   * @returns This node for chaining.
   */
  setOperator(operator: BinaryOperator): this

  /**
   * Returns the right operand expression.
   */
  getRight(): Expression

  /**
   * Replaces the right operand expression.
   * @param right The new right operand.
   * @returns This node for chaining.
   */
  setRight(right: Expression): this

  /**
   * Whether the equality comparison uses strict equality.
   */
  isStrict: Boolean
}

/**
 * Factory for binary expression nodes.
 */
export namespace BinaryExpression {
  /**
   * Creates a binary expression node.
   * @param left The left operand expression.
   * @param operator The binary operator.
   * @param right The right operand expression.
   * @param isStrict Whether equality comparison is strict.
   * @returns A new BinaryExpression node.
   */
  export function create(left: Expression, operator: BinaryOperator, right: Expression, isStrict?: Boolean): BinaryExpression
}

/**
 * Assignment operator category.
 */
export enum AssignmentOperator {
  /**
   * Direct assignment.
   */
  Assign = 0,
  /**
   * Addition assignment.
   */
  AddAssign = 1,
  /**
   * Subtraction assignment.
   */
  SubtractAssign = 2,
  /**
   * Multiplication assignment.
   */
  MultiplyAssign = 3,
  /**
   * Division assignment.
   */
  DivideAssign = 4,
  /**
   * Remainder assignment.
   */
  RemainderAssign = 5,
  /**
   * Exponentiation assignment.
   */
  ExponentiateAssign = 6,
  /**
   * Logical and assignment.
   */
  LogicalAndAssign = 7,
  /**
   * Logical or assignment.
   */
  LogicalOrAssign = 8,
  /**
   * Nullish coalescing assignment.
   */
  NullishAssign = 9,
  /**
   * Bitwise and assignment.
   */
  BitwiseAndAssign = 10,
  /**
   * Bitwise or assignment.
   */
  BitwiseOrAssign = 11,
  /**
   * Bitwise xor assignment.
   */
  BitwiseXorAssign = 12,
  /**
   * Left shift assignment.
   */
  ShiftLeftAssign = 13,
  /**
   * Right shift assignment.
   */
  ShiftRightAssign = 14,
  /**
   * Unsigned right shift assignment.
   */
  UnsignedShiftRightAssign = 15
}

/**
 * Read-only view of {@link AssignmentExpression}.
 */
export interface ReadonlyAssignmentExpression extends ReadonlyExpression {
  /**
   * Returns the assignment target expression.
   */
  getTarget(): ReadonlyExpression
  /**
   * Returns the assignment operator.
   */
  getOperator(): AssignmentOperator
  /**
   * Returns the assigned value expression.
   */
  getValue(): ReadonlyExpression
}

/**
 * Expression node for an assignment operation.
 */
export interface AssignmentExpression extends Expression, ReadonlyAssignmentExpression {
  /**
   * Returns the assignment target expression.
   */
  getTarget(): Expression

  /**
   * Replaces the assignment target expression.
   * @param target The new assignment target.
   * @returns This node for chaining.
   */
  setTarget(target: Expression): this

  /**
   * Returns the assignment operator.
   */
  getOperator(): AssignmentOperator

  /**
   * Replaces the assignment operator.
   * @param operator The new operator.
   * @returns This node for chaining.
   */
  setOperator(operator: AssignmentOperator): this

  /**
   * Returns the assigned value expression.
   */
  getValue(): Expression

  /**
   * Replaces the assigned value expression.
   * @param value The new assigned value.
   * @returns This node for chaining.
   */
  setValue(value: Expression): this
}

/**
 * Factory for assignment expression nodes.
 */
export namespace AssignmentExpression {
  /**
   * Creates an assignment expression node.
   * @param target The assignment target expression.
   * @param operator The assignment operator.
   * @param value The assigned value expression.
   * @returns A new AssignmentExpression node.
   */
  export function create(target: Expression, operator: AssignmentOperator, value: Expression): AssignmentExpression
}

/**
 * Read-only view of {@link ConditionalExpression}.
 */
export interface ReadonlyConditionalExpression extends ReadonlyExpression {
  /**
   * Returns the condition expression.
   */
  getCondition(): ReadonlyExpression
  /**
   * Returns the expression selected when the condition holds.
   */
  getThen(): ReadonlyExpression
  /**
   * Returns the expression selected when the condition fails.
   */
  getElse(): ReadonlyExpression
}

/**
 * Expression node for a conditional expression.
 */
export interface ConditionalExpression extends Expression, ReadonlyConditionalExpression {
  /**
   * Returns the condition expression.
   */
  getCondition(): Expression

  /**
   * Replaces the condition expression.
   * @param condition The new condition expression.
   * @returns This node for chaining.
   */
  setCondition(condition: Expression): this

  /**
   * Returns the expression selected when the condition holds.
   */
  getThen(): Expression

  /**
   * Replaces the expression selected when the condition holds.
   * @param thenExpression The new then expression.
   * @returns This node for chaining.
   */
  setThen(thenExpression: Expression): this

  /**
   * Returns the expression selected when the condition fails.
   */
  getElse(): Expression

  /**
   * Replaces the expression selected when the condition fails.
   * @param elseExpression The new else expression.
   * @returns This node for chaining.
   */
  setElse(elseExpression: Expression): this
}

/**
 * Factory for conditional expression nodes.
 */
export namespace ConditionalExpression {
  /**
   * Creates a conditional expression node.
   * @param condition The condition expression.
   * @param thenExpression The expression selected when the condition holds.
   * @param elseExpression The expression selected when the condition fails.
   * @returns A new ConditionalExpression node.
   */
  export function create(condition: Expression, thenExpression: Expression, elseExpression: Expression): ConditionalExpression
}

/**
 * Read-only view of {@link InstanceOfExpression}.
 */
export interface ReadonlyInstanceOfExpression extends ReadonlyExpression {
  /**
   * Returns the checked value expression.
   */
  getExpression(): ReadonlyExpression
  /**
   * Returns the tested type node.
   */
  getType(): ReadonlyTypeNode
}

/**
 * Expression node for an instanceof type check.
 */
export interface InstanceOfExpression extends Expression, ReadonlyInstanceOfExpression {
  /**
   * Returns the checked value expression.
   */
  getExpression(): Expression

  /**
   * Replaces the checked value expression.
   * @param expression The new checked value.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this

  /**
   * Returns the tested type node.
   */
  getType(): TypeNode

  /**
   * Replaces the tested type node.
   * @param typeNode The new tested type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this
}

/**
 * Factory for instanceof expression nodes.
 */
export namespace InstanceOfExpression {
  /**
   * Creates an instanceof expression node.
   * @param expression The checked value expression.
   * @param typeNode The tested type node.
   * @returns A new InstanceOfExpression node.
   */
  export function create(expression: Expression, typeNode: TypeNode): InstanceOfExpression
}

/**
 * Read-only view of {@link AsExpression}.
 */
export interface ReadonlyAsExpression extends ReadonlyExpression {
  /**
   * Returns the converted expression.
   */
  getExpression(): ReadonlyExpression
  /**
   * Returns the target type node.
   */
  getType(): ReadonlyTypeNode
}

/**
 * Expression node for a checked as type conversion.
 */
export interface AsExpression extends Expression, ReadonlyAsExpression {
  /**
   * Returns the converted expression.
   */
  getExpression(): Expression

  /**
   * Replaces the converted expression.
   * @param expression The new converted expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this

  /**
   * Returns the target type node.
   */
  getType(): TypeNode

  /**
   * Replaces the target type node.
   * @param typeNode The new target type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this
}

/**
 * Factory for as expression nodes.
 */
export namespace AsExpression {
  /**
   * Creates an as expression node.
   * @param expression The converted expression.
   * @param typeNode The target type node.
   * @returns A new AsExpression node.
   */
  export function create(expression: Expression, typeNode: TypeNode): AsExpression
}

/**
 * Read-only view of {@link MemberExpression}.
 */
export interface ReadonlyMemberExpression extends ReadonlyExpression {
  /**
   * Returns the receiver expression.
   */
  getObject(): ReadonlyExpression
  /**
   * Returns the accessed member identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Whether the property access uses optional chaining.
   */
  readonly isOptional: Boolean
}

/**
 * Expression node for property or namespace member access.
 */
export interface MemberExpression extends Expression, ReadonlyMemberExpression {
  /**
   * Returns the receiver expression.
   */
  getObject(): Expression

  /**
   * Replaces the receiver expression.
   * @param object The new receiver expression.
   * @returns This node for chaining.
   */
  setObject(object: Expression): this

  /**
   * Returns the accessed member identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the accessed member identifier.
   * @param identifier The new member identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Whether the property access uses optional chaining.
   */
  isOptional: Boolean
}

/**
 * Factory for member expression nodes.
 */
export namespace MemberExpression {
  /**
   * Creates a member expression node.
   * @param object The receiver expression.
   * @param identifier The accessed member identifier.
   * @param isOptional Whether the access is optional.
   * @returns A new MemberExpression node.
   */
  export function create(object: Expression, identifier: Identifier, isOptional?: Boolean): MemberExpression
}

/**
 * Read-only view of {@link IndexExpression}.
 */
export interface ReadonlyIndexExpression extends ReadonlyExpression {
  /**
   * Returns the receiver expression.
   */
  getObject(): ReadonlyExpression
  /**
   * Returns the index expression.
   */
  getIndex(): ReadonlyExpression
  /**
   * Whether the indexed access uses optional chaining.
   */
  readonly isOptional: Boolean
}

/**
 * Expression node for indexed element access.
 */
export interface IndexExpression extends Expression, ReadonlyIndexExpression {
  /**
   * Returns the receiver expression.
   */
  getObject(): Expression

  /**
   * Replaces the receiver expression.
   * @param object The new receiver expression.
   * @returns This node for chaining.
   */
  setObject(object: Expression): this

  /**
   * Returns the index expression.
   */
  getIndex(): Expression

  /**
   * Replaces the index expression.
   * @param index The new index expression.
   * @returns This node for chaining.
   */
  setIndex(index: Expression): this

  /**
   * Whether the indexed access uses optional chaining.
   */
  isOptional: Boolean
}

/**
 * Factory for index expression nodes.
 */
export namespace IndexExpression {
  /**
   * Creates an index expression node.
   * @param object The receiver expression.
   * @param index The index expression.
   * @param isOptional Whether the access is optional.
   * @returns A new IndexExpression node.
   */
  export function create(object: Expression, index: Expression, isOptional?: Boolean): IndexExpression
}

/**
 * Read-only view of {@link CallExpression}.
 */
export interface ReadonlyCallExpression extends ReadonlyExpression {
  /**
   * Whether the call uses optional chaining.
   */
  readonly isOptional: Boolean
  /**
   * Whether the call is a constructor call.
   */
  readonly isNew: Boolean
  /**
   * Whether the call uses a trailing closure argument.
   */
  readonly isTrailingClosure: Boolean
  /**
   * Returns the callee expression.
   */
  getCallee(): ReadonlyExpression
  /**
   * Explicit type arguments in source order.
   */
  readonly typeArguments: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Type arguments forming the escaping effect row after `with`.
   */
  readonly effectArguments: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Argument expressions in source order.
   */
  readonly arguments: ReadonlyArray<ReadonlyExpression>
}

/**
 * Expression node for a call or constructor call.
 */
export interface CallExpression extends Expression, ReadonlyCallExpression {
  /**
   * Whether the call uses optional chaining.
   */
  isOptional: Boolean

  /**
   * Whether the call is a constructor call.
   */
  isNew: Boolean

  /**
   * Whether the call uses a trailing closure argument.
   */
  isTrailingClosure: Boolean

  /**
   * Returns the callee expression.
   */
  getCallee(): Expression

  /**
   * Replaces the callee expression.
   * @param callee The new callee expression.
   * @returns This node for chaining.
   */
  setCallee(callee: Expression): this

  /**
   * Explicit type arguments in source order.
   */
  readonly typeArguments: TypeNode[]
  /**
   * Type arguments forming the escaping effect row after `with`.
   */
  readonly effectArguments: TypeNode[]

  /**
   * Argument expressions in source order.
   */
  readonly arguments: Expression[]
}

/**
 * Factory for call expression nodes.
 */
export namespace CallExpression {
  /**
   * Creates a call expression node.
   * @param callee The callee expression.
   * @param arguments The argument expressions.
   * @param typeArguments The explicit type arguments.
   * @param effectArguments The explicit escaping effect row arguments after `with`.
   * @returns A new CallExpression node.
   */
  export function create(callee: Expression, arguments?: Expression[], typeArguments?: TypeNode[], effectArguments?: TypeNode[]): CallExpression
}

/**
 * Read-only view of {@link ArrowFunctionExpression}.
 */
export interface ReadonlyArrowFunctionExpression extends ReadonlyExpression {
  /**
   * Whether the arrow function is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Returns the expression or block body.
   */
  getBody(): ReadonlyExpression | ReadonlyBlockStatement
}

/**
 * Expression node for an arrow function.
 */
export interface ArrowFunctionExpression extends Expression, ReadonlyArrowFunctionExpression {
  /**
   * Whether the arrow function is asynchronous.
   */
  isAsync: Boolean

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>
  /**
   * Escaping effect row items declared after the return type.
   */
  readonly withEffects: TypeNode[]

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the expression or block body.
   */
  getBody(): Expression | BlockStatement

  /**
   * Replaces the arrow function body.
   * @param body The new expression or block body.
   * @returns This node for chaining.
   */
  setBody(body: Expression | BlockStatement): this
}

/**
 * Factory for arrow function expression nodes.
 */
export namespace ArrowFunctionExpression {
  /**
   * Creates an arrow function expression node.
   * @param parameters The arrow parameters.
   * @param body The expression or block body.
   * @param typeParameters The generic type parameters.
   * @param isAsync Whether the function is asynchronous.
   * @param withEffects The escaping effect row items declared after the return type.
   * @returns A new ArrowFunctionExpression node.
   */
  export function create(parameters?: Parameter[], body?: Expression | BlockStatement, typeParameters?: TypeParameter[], isAsync?: Boolean, withEffects?: TypeNode[]): ArrowFunctionExpression
}

/**
 * Read-only view of {@link GeneratorFunctionExpression}.
 */
export interface ReadonlyGeneratorFunctionExpression extends ReadonlyExpression {
  /**
   * Whether the generator function is asynchronous.
   */
  readonly isAsync: Boolean
  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: ReadonlyArray<ReadonlyTypeParameter>
  /**
   * Parameters in declaration order.
   */
  readonly parameters: ReadonlyArray<ReadonlyParameter>
  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<ReadonlyTypeNode>
  /**
   * Returns the generator body block.
   */
  getBody(): ReadonlyBlockStatement
}

/**
 * Expression node for an anonymous generator function.
 */
export interface GeneratorFunctionExpression extends Expression, ReadonlyGeneratorFunctionExpression {
  /**
   * Whether the generator function is asynchronous.
   */
  isAsync: Boolean

  /**
   * Generic type parameters in declaration order.
   */
  readonly typeParameters: TypeParameter[]

  /**
   * Parameters in declaration order.
   */
  readonly parameters: Parameter[]

  /**
   * Returns the explicit return type, or undefined when omitted.
   */
  getReturnType(): Optional<TypeNode>

  /**
   * Replaces the explicit return type.
   * @param returnType The new return type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setReturnType(returnType?: TypeNode): this

  /**
   * Returns the generator body block.
   */
  getBody(): BlockStatement

  /**
   * Replaces the generator body block.
   * @param body The new generator body.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this
}

/**
 * Factory for generator function expression nodes.
 */
export namespace GeneratorFunctionExpression {
  /**
   * Creates a generator function expression node.
   * @param parameters The function parameters.
   * @param body The function body block.
   * @param typeParameters The generic type parameters.
   * @param isAsync Whether the generator is asynchronous.
   * @returns A new GeneratorFunctionExpression node.
   */
  export function create(parameters?: Parameter[], body?: BlockStatement, typeParameters?: TypeParameter[], isAsync?: Boolean): GeneratorFunctionExpression
}

/**
 * Read-only view of {@link MatchExpression}.
 */
export interface ReadonlyMatchExpression extends ReadonlyExpression {
  /**
   * Returns the matched subject expression.
   */
  getSubject(): ReadonlyExpression
  /**
   * Match arms in source order.
   */
  readonly arms: ReadonlyArray<ReadonlyMatchArm>
}

/**
 * Expression node for a pattern match expression.
 */
export interface MatchExpression extends Expression, ReadonlyMatchExpression {
  /**
   * Returns the matched subject expression.
   */
  getSubject(): Expression

  /**
   * Replaces the matched subject expression.
   * @param subject The new subject expression.
   * @returns This node for chaining.
   */
  setSubject(subject: Expression): this

  /**
   * Match arms in source order.
   */
  readonly arms: MatchArm[]
}

/**
 * Factory for match expression nodes.
 */
export namespace MatchExpression {
  /**
   * Creates a match expression node.
   * @param subject The matched subject expression.
   * @param arms The match arms.
   * @returns A new MatchExpression node.
   */
  export function create(subject: Expression, arms?: MatchArm[]): MatchExpression
}

/**
 * Read-only view of {@link MatchArm}.
 */
export interface ReadonlyMatchArm extends ReadonlyNode {
  /**
   * Returns the arm pattern.
   */
  getPattern(): ReadonlyPattern
  /**
   * Returns the optional arm guard expression.
   */
  getGuard(): Optional<ReadonlyExpression>
  /**
   * Returns the expression or block body of the arm.
   */
  getBody(): ReadonlyExpression | ReadonlyBlockStatement
}

/**
 * Node representing one arm of a match expression.
 */
export interface MatchArm extends Node, ReadonlyMatchArm {
  /**
   * Returns the arm pattern.
   */
  getPattern(): Pattern

  /**
   * Replaces the arm pattern.
   * @param pattern The new arm pattern.
   * @returns This node for chaining.
   */
  setPattern(pattern: Pattern): this

  /**
   * Returns the optional arm guard expression.
   */
  getGuard(): Optional<Expression>

  /**
   * Replaces the arm guard expression.
   * @param guard The new guard expression, or undefined to remove it.
   * @returns This node for chaining.
   */
  setGuard(guard?: Expression): this

  /**
   * Returns the expression or block body of the arm.
   */
  getBody(): Expression | BlockStatement

  /**
   * Replaces the arm body.
   * @param body The new expression or block body.
   * @returns This node for chaining.
   */
  setBody(body: Expression | BlockStatement): this
}

/**
 * Factory for match arm nodes.
 */
export namespace MatchArm {
  /**
   * Creates a match arm node.
   * @param pattern The arm pattern.
   * @param body The expression or block body.
   * @param guard The optional guard expression.
   * @returns A new MatchArm node.
   */
  export function create(pattern: Pattern, body: Expression | BlockStatement, guard?: Expression): MatchArm
}

/**
 * Read-only view of {@link TryExpression}.
 */
export interface ReadonlyTryExpression extends ReadonlyExpression {
  /**
   * Returns the guarded try block.
   */
  getBody(): ReadonlyBlockStatement
  /**
   * Catch clauses in source order.
   */
  readonly catches: ReadonlyArray<ReadonlyCatchClause>
  /**
   * Returns the finally block, or undefined when absent.
   */
  getFinally(): Optional<ReadonlyBlockStatement>
}

/**
 * Expression node for a `try` expression whose blocks yield their tail
 * expression.
 */
export interface TryExpression extends Expression, ReadonlyTryExpression {
  /**
   * Returns the guarded try block.
   */
  getBody(): BlockStatement

  /**
   * Replaces the guarded try block.
   * @param body The new try block.
   * @returns This node for chaining.
   */
  setBody(body: BlockStatement): this

  /**
   * Catch clauses in source order.
   */
  readonly catches: CatchClause[]

  /**
   * Returns the finally block, or undefined when absent.
   */
  getFinally(): Optional<BlockStatement>

  /**
   * Replaces the finally block.
   * @param finallyBlock The new finally block, or undefined to remove it.
   * @returns This node for chaining.
   */
  setFinally(finallyBlock?: BlockStatement): this
}

/**
 * Factory for try expression nodes.
 */
export namespace TryExpression {
  /**
   * Creates a try expression node.
   * @param body The try block.
   * @param catches The catch clauses.
   * @param finallyBlock The optional finally block.
   * @returns A new TryExpression node.
   */
  export function create(body: BlockStatement, catches?: CatchClause[], finallyBlock?: BlockStatement): TryExpression
}

/**
 * Read-only view of {@link AwaitExpression}.
 */
export interface ReadonlyAwaitExpression extends ReadonlyExpression {
  /**
   * Returns the awaited expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Expression node for await.
 */
export interface AwaitExpression extends Expression, ReadonlyAwaitExpression {
  /**
   * Returns the awaited expression.
   */
  getExpression(): Expression

  /**
   * Replaces the awaited expression.
   * @param expression The new awaited expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for await expression nodes.
 */
export namespace AwaitExpression {
  /**
   * Creates an await expression node.
   * @param expression The awaited expression.
   * @returns A new AwaitExpression node.
   */
  export function create(expression: Expression): AwaitExpression
}

/**
 * Read-only view of {@link YieldExpression}.
 */
export interface ReadonlyYieldExpression extends ReadonlyExpression {
  /**
   * Whether the yield delegates iteration with yield star.
   */
  readonly isDelegate: Boolean
  /**
   * Returns the yielded expression or type, or undefined when absent.
   */
  getValue(): Optional<ReadonlyExpression | ReadonlyTypeNode>
}

/**
 * Expression node for yield or yield star.
 */
export interface YieldExpression extends Expression, ReadonlyYieldExpression {
  /**
   * Whether the yield delegates iteration with yield star.
   */
  isDelegate: Boolean

  /**
   * Returns the yielded expression or type, or undefined when absent.
   */
  getValue(): Optional<Expression | TypeNode>

  /**
   * Replaces the yielded expression or type.
   * @param value The new yield value, or undefined to remove it.
   * @returns This node for chaining.
   */
  setValue(value?: Expression | TypeNode): this
}

/**
 * Factory for yield expression nodes.
 */
export namespace YieldExpression {
  /**
   * Creates a yield expression node.
   * @param value The optional yielded expression or type.
   * @param isDelegate Whether the yield delegates iteration.
   * @returns A new YieldExpression node.
   */
  export function create(value?: Expression | TypeNode, isDelegate?: Boolean): YieldExpression
}

/**
 * Read-only view of {@link ImportExpression}.
 */
export interface ReadonlyImportExpression extends ReadonlyExpression {
  /**
   * Returns the imported module specifier.
   */
  getFrom(): String
}

/**
 * Expression node for a dynamic import expression.
 */
export interface ImportExpression extends Expression, ReadonlyImportExpression {
  /**
   * Returns the imported module specifier.
   */
  getFrom(): String

  /**
   * Replaces the imported module specifier.
   * @param from The new module specifier.
   * @returns This node for chaining.
   */
  setFrom(from: String): this
}

/**
 * Factory for import expression nodes.
 */
export namespace ImportExpression {
  /**
   * Creates an import expression node.
   * @param from The module specifier.
   * @returns A new ImportExpression node.
   */
  export function create(from: String): ImportExpression
}

/**
 * Read-only view of {@link QuoteExpression}.
 */
export interface ReadonlyQuoteExpression extends ReadonlyExpression {
  /**
   * Returns the quoted syntax body node.
   */
  getBody(): ReadonlyNode
}

/**
 * Expression node for a quote construct.
 */
export interface QuoteExpression extends Expression, ReadonlyQuoteExpression {
  /**
   * Returns the quoted syntax body node.
   */
  getBody(): Node

  /**
   * Replaces the quoted syntax body node.
   * @param body The new quote body.
   * @returns This node for chaining.
   */
  setBody(body: Node): this
}

/**
 * Factory for quote expression nodes.
 */
export namespace QuoteExpression {
  /**
   * Creates a quote expression node.
   * @param body The quoted syntax body node.
   * @returns A new QuoteExpression node.
   */
  export function create(body: Node): QuoteExpression
}

/**
 * Read-only view of {@link TypeNode}.
 */
export interface ReadonlyTypeNode extends ReadonlyNode {}

/**
 * Root interface for nodes in type position.
 */
export interface TypeNode extends Node, ReadonlyTypeNode {}

/**
 * Read-only view of {@link TypeReference}.
 */
export interface ReadonlyTypeReference extends ReadonlyTypeNode {
  /**
   * Returns the referenced identifier or qualified name.
   */
  getTarget(): ReadonlyIdentifier | ReadonlyQualifiedName
  /**
   * Type arguments in source order.
   */
  readonly typeArguments: ReadonlyArray<ReadonlyTypeNode>
  /**
   * Type arguments forming the escaping effect row after `with`.
   */
  readonly effectArguments: ReadonlyArray<ReadonlyTypeNode>
}

/**
 * Type node naming a type reference or instantiated type.
 */
export interface TypeReference extends TypeNode, ReadonlyTypeReference {
  /**
   * Returns the referenced identifier or qualified name.
   */
  getTarget(): Identifier | QualifiedName

  /**
   * Replaces the referenced identifier or qualified name.
   * @param target The new reference target.
   * @returns This node for chaining.
   */
  setTarget(target: Identifier | QualifiedName): this

  /**
   * Type arguments in source order.
   */
  readonly typeArguments: TypeNode[]
  /**
   * Type arguments forming the escaping effect row after `with`.
   */
  readonly effectArguments: TypeNode[]
}

/**
 * Factory for type reference nodes.
 */
export namespace TypeReference {
  /**
   * Creates a type reference node.
   * @param target The referenced identifier or qualified name.
   * @param typeArguments The type arguments.
   * @param effectArguments The escaping effect row arguments after `with`.
   * @returns A new TypeReference node.
   */
  export function create(target: Identifier | QualifiedName, typeArguments?: TypeNode[], effectArguments?: TypeNode[]): TypeReference
}

/**
 * Read-only view of {@link UnionType}.
 */
export interface ReadonlyUnionType extends ReadonlyTypeNode {
  /**
   * Union member types in source order.
   */
  readonly types: ReadonlyArray<ReadonlyTypeNode>
}

/**
 * Type node for a union type.
 */
export interface UnionType extends TypeNode, ReadonlyUnionType {
  /**
   * Union member types in source order.
   */
  readonly types: TypeNode[]
}

/**
 * Factory for union type nodes.
 */
export namespace UnionType {
  /**
   * Creates a union type node.
   * @param types The union member types.
   * @returns A new UnionType node.
   */
  export function create(types?: TypeNode[]): UnionType
}

/**
 * Read-only view of {@link IntersectionType}.
 */
export interface ReadonlyIntersectionType extends ReadonlyTypeNode {
  /**
   * Intersection member types in source order.
   */
  readonly types: ReadonlyArray<ReadonlyTypeNode>
}

/**
 * Type node for an intersection type.
 */
export interface IntersectionType extends TypeNode, ReadonlyIntersectionType {
  /**
   * Intersection member types in source order.
   */
  readonly types: TypeNode[]
}

/**
 * Factory for intersection type nodes.
 */
export namespace IntersectionType {
  /**
   * Creates an intersection type node.
   * @param types The intersection member types.
   * @returns A new IntersectionType node.
   */
  export function create(types?: TypeNode[]): IntersectionType
}

/**
 * Read-only view of {@link ArrayType}.
 */
export interface ReadonlyArrayType extends ReadonlyTypeNode {
  /**
   * Whether the array type is readonly.
   */
  readonly isReadonly: Boolean
  /**
   * Returns the element type.
   */
  getElementType(): ReadonlyTypeNode
}

/**
 * Type node for an array type.
 */
export interface ArrayType extends TypeNode, ReadonlyArrayType {
  /**
   * Whether the array type is readonly.
   */
  isReadonly: Boolean

  /**
   * Returns the element type.
   */
  getElementType(): TypeNode

  /**
   * Replaces the element type.
   * @param elementType The new element type.
   * @returns This node for chaining.
   */
  setElementType(elementType: TypeNode): this
}

/**
 * Factory for array type nodes.
 */
export namespace ArrayType {
  /**
   * Creates an array type node.
   * @param elementType The element type.
   * @param isReadonly Whether the array is readonly.
   * @returns A new ArrayType node.
   */
  export function create(elementType: TypeNode, isReadonly?: Boolean): ArrayType
}

/**
 * Read-only view of {@link TupleElement}.
 */
export interface ReadonlyTupleElement extends ReadonlyNode {
  /**
   * Returns the optional tuple element label identifier.
   */
  getIdentifier(): Optional<ReadonlyIdentifier>
  /**
   * Returns the element type.
   */
  getType(): ReadonlyTypeNode
  /**
   * Whether the tuple element is optional.
   */
  readonly isOptional: Boolean
  /**
   * Whether the tuple element is a rest element.
   */
  readonly isRest: Boolean
}

/**
 * Node representing one element of a tuple type.
 */
export interface TupleElement extends Node, ReadonlyTupleElement {
  /**
   * Returns the optional tuple element label identifier.
   */
  getIdentifier(): Optional<Identifier>

  /**
   * Replaces the tuple element label identifier.
   * @param identifier The new label identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setIdentifier(identifier?: Identifier): this

  /**
   * Returns the element type.
   */
  getType(): TypeNode

  /**
   * Replaces the element type.
   * @param typeNode The new element type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this

  /**
   * Whether the tuple element is optional.
   */
  isOptional: Boolean

  /**
   * Whether the tuple element is a rest element.
   */
  isRest: Boolean
}

/**
 * Factory for tuple element nodes.
 */
export namespace TupleElement {
  /**
   * Creates a tuple element node.
   * @param typeNode The element type.
   * @param isOptional Whether the element is optional.
   * @param isRest Whether the element is a rest element.
   * @returns A new TupleElement node.
   */
  export function create(typeNode: TypeNode, isOptional?: Boolean, isRest?: Boolean): TupleElement
}

/**
 * Read-only view of {@link TupleType}.
 */
export interface ReadonlyTupleType extends ReadonlyTypeNode {
  /**
   * Whether the tuple type is readonly.
   */
  readonly isReadonly: Boolean
  /**
   * Tuple elements in source order.
   */
  readonly elements: ReadonlyArray<ReadonlyTupleElement>
}

/**
 * Type node for a tuple type.
 */
export interface TupleType extends TypeNode, ReadonlyTupleType {
  /**
   * Whether the tuple type is readonly.
   */
  isReadonly: Boolean

  /**
   * Tuple elements in source order.
   */
  readonly elements: TupleElement[]
}

/**
 * Factory for tuple type nodes.
 */
export namespace TupleType {
  /**
   * Creates a tuple type node.
   * @param elements The tuple elements.
   * @param isReadonly Whether the tuple is readonly.
   * @returns A new TupleType node.
   */
  export function create(elements?: TupleElement[], isReadonly?: Boolean): TupleType
}

/**
 * Read-only view of {@link LiteralType}.
 */
export interface ReadonlyLiteralType extends ReadonlyTypeNode {
  /**
   * Returns the literal type value.
   */
  getValue(): Int | Float | String | Boolean
}

/**
 * Type node for a literal value type.
 */
export interface LiteralType extends TypeNode, ReadonlyLiteralType {
  /**
   * Returns the literal type value.
   */
  getValue(): Int | Float | String | Boolean

  /**
   * Replaces the literal type value.
   * @param value The new literal type value.
   * @returns This node for chaining.
   */
  setValue(value: Int | Float | String | Boolean): this
}

/**
 * Factory for literal type nodes.
 */
export namespace LiteralType {
  /**
   * Creates a literal type node.
   * @param value The literal type value.
   * @returns A new LiteralType node.
   */
  export function create(value: Int | Float | String | Boolean): LiteralType
}

/**
 * Keyword type category.
 */
export enum KeywordTypeKind {
  /**
   * The unknown type.
   */
  Unknown = 0,
  /**
   * The never type.
   */
  Never = 1,
  /**
   * The void type.
   */
  Void = 2,
  /**
   * The polymorphic this type.
   */
  This = 3
}

/**
 * Read-only view of {@link KeywordType}.
 */
export interface ReadonlyKeywordType extends ReadonlyTypeNode {
  /**
   * Returns the keyword type category.
   */
  getKind(): KeywordTypeKind
}

/**
 * Type node for a language keyword type.
 */
export interface KeywordType extends TypeNode, ReadonlyKeywordType {
  /**
   * Returns the keyword type category.
   */
  getKind(): KeywordTypeKind

  /**
   * Replaces the keyword type category.
   * @param kind The new keyword type.
   * @returns This node for chaining.
   */
  setKind(kind: KeywordTypeKind): this
}

/**
 * Factory for keyword type nodes.
 */
export namespace KeywordType {
  /**
   * Creates a keyword type node.
   * @param kind The keyword type category.
   * @returns A new KeywordType node.
   */
  export function create(kind: KeywordTypeKind): KeywordType
}

/**
 * Read-only view of {@link TypeQuery}.
 */
export interface ReadonlyTypeQuery extends ReadonlyTypeNode {
  /**
   * Returns the queried expression.
   */
  getExpression(): ReadonlyExpression
}

/**
 * Type node for a typeof type query.
 */
export interface TypeQuery extends TypeNode, ReadonlyTypeQuery {
  /**
   * Returns the queried expression.
   */
  getExpression(): Expression

  /**
   * Replaces the queried expression.
   * @param expression The new queried expression.
   * @returns This node for chaining.
   */
  setExpression(expression: Expression): this
}

/**
 * Factory for type query nodes.
 */
export namespace TypeQuery {
  /**
   * Creates a typeof type query node.
   * @param expression The queried expression.
   * @returns A new TypeQuery node.
   */
  export function create(expression: Expression): TypeQuery
}

/**
 * Read-only view of {@link IndexedAccessType}.
 */
export interface ReadonlyIndexedAccessType extends ReadonlyTypeNode {
  /**
   * Returns the indexed object type.
   */
  getObjectType(): ReadonlyTypeNode
  /**
   * Returns the index type.
   */
  getIndexType(): ReadonlyTypeNode
}

/**
 * Type node for an indexed access type.
 */
export interface IndexedAccessType extends TypeNode, ReadonlyIndexedAccessType {
  /**
   * Returns the indexed object type.
   */
  getObjectType(): TypeNode

  /**
   * Replaces the indexed object type.
   * @param objectType The new object type.
   * @returns This node for chaining.
   */
  setObjectType(objectType: TypeNode): this

  /**
   * Returns the index type.
   */
  getIndexType(): TypeNode

  /**
   * Replaces the index type.
   * @param indexType The new index type.
   * @returns This node for chaining.
   */
  setIndexType(indexType: TypeNode): this
}

/**
 * Factory for indexed access type nodes.
 */
export namespace IndexedAccessType {
  /**
   * Creates an indexed access type node.
   * @param objectType The indexed object type.
   * @param indexType The index type.
   * @returns A new IndexedAccessType node.
   */
  export function create(objectType: TypeNode, indexType: TypeNode): IndexedAccessType
}

/**
 * Read-only view of {@link InferType}.
 */
export interface ReadonlyInferType extends ReadonlyTypeNode {
  /**
   * Returns the inferred type parameter identifier.
   */
  getIdentifier(): ReadonlyIdentifier
  /**
   * Returns the optional inferred type constraint.
   */
  getConstraint(): Optional<ReadonlyTypeNode>
}

/**
 * Type node for an inferred type parameter.
 */
export interface InferType extends TypeNode, ReadonlyInferType {
  /**
   * Returns the inferred type parameter identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the inferred type parameter identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this

  /**
   * Returns the optional inferred type constraint.
   */
  getConstraint(): Optional<TypeNode>

  /**
   * Replaces the inferred type constraint.
   * @param constraint The new constraint, or undefined to remove it.
   * @returns This node for chaining.
   */
  setConstraint(constraint?: TypeNode): this
}

/**
 * Factory for infer type nodes.
 */
export namespace InferType {
  /**
   * Creates an infer type node.
   * @param identifier The inferred type parameter identifier.
   * @param constraint The optional constraint type.
   * @returns A new InferType node.
   */
  export function create(identifier: Identifier, constraint?: TypeNode): InferType
}

/**
 * Read-only view of {@link TypeMatch}.
 */
export interface ReadonlyTypeMatch extends ReadonlyTypeNode {
  /**
   * Returns the matched subject type.
   */
  getSubject(): ReadonlyTypeNode
  /**
   * Type match arms in source order.
   */
  readonly arms: ReadonlyArray<ReadonlyTypeMatchArm>
}

/**
 * Type node for a type level pattern match.
 */
export interface TypeMatch extends TypeNode, ReadonlyTypeMatch {
  /**
   * Returns the matched subject type.
   */
  getSubject(): TypeNode

  /**
   * Replaces the matched subject type.
   * @param subject The new subject type.
   * @returns This node for chaining.
   */
  setSubject(subject: TypeNode): this

  /**
   * Type match arms in source order.
   */
  readonly arms: TypeMatchArm[]
}

/**
 * Factory for type match nodes.
 */
export namespace TypeMatch {
  /**
   * Creates a type level match node.
   * @param subject The matched subject type.
   * @param arms The type match arms.
   * @returns A new TypeMatch node.
   */
  export function create(subject: TypeNode, arms?: TypeMatchArm[]): TypeMatch
}

/**
 * Read-only view of {@link TypeMatchArm}.
 */
export interface ReadonlyTypeMatchArm extends ReadonlyNode {
  /**
   * Returns the arm pattern type.
   */
  getPattern(): ReadonlyTypeNode
  /**
   * Returns the optional arm guard type.
   */
  getGuard(): Optional<ReadonlyTypeNode>
  /**
   * Returns the computed type or type computation block body.
   */
  getBody(): ReadonlyTypeNode | ReadonlyBlockStatement
}

/**
 * Node representing one arm of a type level match.
 */
export interface TypeMatchArm extends Node, ReadonlyTypeMatchArm {
  /**
   * Returns the arm pattern type.
   */
  getPattern(): TypeNode

  /**
   * Replaces the arm pattern type.
   * @param pattern The new pattern type.
   * @returns This node for chaining.
   */
  setPattern(pattern: TypeNode): this

  /**
   * Returns the optional arm guard type.
   */
  getGuard(): Optional<TypeNode>

  /**
   * Replaces the arm guard type.
   * @param guard The new guard type, or undefined to remove it.
   * @returns This node for chaining.
   */
  setGuard(guard?: TypeNode): this

  /**
   * Returns the computed type or type computation block body.
   */
  getBody(): TypeNode | BlockStatement

  /**
   * Replaces the arm body.
   * @param body The new type or block body.
   * @returns This node for chaining.
   */
  setBody(body: TypeNode | BlockStatement): this
}

/**
 * Factory for type match arm nodes.
 */
export namespace TypeMatchArm {
  /**
   * Creates a type match arm node.
   * @param pattern The arm pattern type.
   * @param body The computed type or block body.
   * @param guard The optional guard type.
   * @returns A new TypeMatchArm node.
   */
  export function create(pattern: TypeNode, body: TypeNode | BlockStatement, guard?: TypeNode): TypeMatchArm
}

/**
 * Read-only view of {@link ConditionalType}.
 */
export interface ReadonlyConditionalType extends ReadonlyTypeNode {
  /**
   * Returns the checked type.
   */
  getCheckType(): ReadonlyTypeNode
  /**
   * Returns the extends target type.
   */
  getExtendsType(): ReadonlyTypeNode
  /**
   * Returns the type selected when the check succeeds.
   */
  getThenType(): ReadonlyTypeNode
  /**
   * Returns the type selected when the check fails.
   */
  getElseType(): ReadonlyTypeNode
}

/**
 * Type node for a conditional type.
 */
export interface ConditionalType extends TypeNode, ReadonlyConditionalType {
  /**
   * Returns the checked type.
   */
  getCheckType(): TypeNode

  /**
   * Replaces the checked type.
   * @param checkType The new checked type.
   * @returns This node for chaining.
   */
  setCheckType(checkType: TypeNode): this

  /**
   * Returns the extends target type.
   */
  getExtendsType(): TypeNode

  /**
   * Replaces the extends target type.
   * @param extendsType The new extends type.
   * @returns This node for chaining.
   */
  setExtendsType(extendsType: TypeNode): this

  /**
   * Returns the type selected when the check succeeds.
   */
  getThenType(): TypeNode

  /**
   * Replaces the type selected when the check succeeds.
   * @param thenType The new then type.
   * @returns This node for chaining.
   */
  setThenType(thenType: TypeNode): this

  /**
   * Returns the type selected when the check fails.
   */
  getElseType(): TypeNode

  /**
   * Replaces the type selected when the check fails.
   * @param elseType The new else type.
   * @returns This node for chaining.
   */
  setElseType(elseType: TypeNode): this
}

/**
 * Factory for conditional type nodes.
 */
export namespace ConditionalType {
  /**
   * Creates a conditional type node.
   * @param checkType The checked type.
   * @param extendsType The extends target type.
   * @param thenType The type selected when the check succeeds.
   * @param elseType The type selected when the check fails.
   * @returns A new ConditionalType node.
   */
  export function create(checkType: TypeNode, extendsType: TypeNode, thenType: TypeNode, elseType: TypeNode): ConditionalType
}

/**
 * Read-only view of {@link ParenthesizedType}.
 */
export interface ReadonlyParenthesizedType extends ReadonlyTypeNode {
  /**
   * Returns the inner type.
   */
  getType(): ReadonlyTypeNode
}

/**
 * Type node for a parenthesized type.
 */
export interface ParenthesizedType extends TypeNode, ReadonlyParenthesizedType {
  /**
   * Returns the inner type.
   */
  getType(): TypeNode

  /**
   * Replaces the inner type.
   * @param typeNode The new inner type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this
}

/**
 * Factory for parenthesized type nodes.
 */
export namespace ParenthesizedType {
  /**
   * Creates a parenthesized type node.
   * @param typeNode The inner type.
   * @returns A new ParenthesizedType node.
   */
  export function create(typeNode: TypeNode): ParenthesizedType
}

/**
 * Read-only view of {@link Pattern}.
 */
export interface ReadonlyPattern extends ReadonlyNode {}

/**
 * Root interface for match and destructuring patterns.
 */
export interface Pattern extends Node, ReadonlyPattern {}

/**
 * Read-only view of {@link BindingPattern}.
 */
export interface ReadonlyBindingPattern extends ReadonlyPattern {}

/**
 * Pattern category that introduces a binding for a matched value.
 */
export interface BindingPattern extends Pattern, ReadonlyBindingPattern {}

/**
 * Read-only view of {@link IdentifierPattern}.
 */
export interface ReadonlyIdentifierPattern extends ReadonlyBindingPattern {
  /**
   * Whether the bound identifier is mutable.
   */
  readonly isMutable: Boolean
  /**
   * Returns the bound identifier.
   */
  getIdentifier(): ReadonlyIdentifier
}

/**
 * Pattern that binds a matched value to a mutable or immutable identifier.
 */
export interface IdentifierPattern extends BindingPattern, ReadonlyIdentifierPattern {
  /**
   * Whether the bound identifier is mutable.
   */
  isMutable: Boolean

  /**
   * Returns the bound identifier.
   */
  getIdentifier(): Identifier

  /**
   * Replaces the bound identifier.
   * @param identifier The new identifier.
   * @returns This node for chaining.
   */
  setIdentifier(identifier: Identifier): this
}

/**
 * Factory for identifier pattern nodes.
 */
export namespace IdentifierPattern {
  /**
   * Creates an identifier binding pattern node.
   * @param identifier The bound identifier.
   * @param isMutable Whether the binding is mutable.
   * @returns A new IdentifierPattern node.
   */
  export function create(identifier: Identifier, isMutable?: Boolean): IdentifierPattern
}

/**
 * Read-only view of {@link WildcardPattern}.
 */
export interface ReadonlyWildcardPattern extends ReadonlyPattern {}

/**
 * Pattern that accepts any value without binding it.
 */
export interface WildcardPattern extends Pattern, ReadonlyWildcardPattern {}

/**
 * Factory for wildcard pattern nodes.
 */
export namespace WildcardPattern {
  /**
   * Creates a wildcard pattern node.
   * @returns A new WildcardPattern node.
   */
  export function create(): WildcardPattern
}

/**
 * Read-only view of {@link LiteralPattern}.
 */
export interface ReadonlyLiteralPattern extends ReadonlyPattern {
  /**
   * Returns the matched literal.
   */
  getLiteral(): ReadonlyLiteral
}

/**
 * Pattern that matches a literal value.
 */
export interface LiteralPattern extends Pattern, ReadonlyLiteralPattern {
  /**
   * Returns the matched literal.
   */
  getLiteral(): Literal

  /**
   * Replaces the matched literal.
   * @param literal The new literal.
   * @returns This node for chaining.
   */
  setLiteral(literal: Literal): this
}

/**
 * Factory for literal pattern nodes.
 */
export namespace LiteralPattern {
  /**
   * Creates a literal pattern node.
   * @param literal The matched literal.
   * @returns A new LiteralPattern node.
   */
  export function create(literal: Literal): LiteralPattern
}

/**
 * Floating-point constant category matched by a floating-point constant pattern.
 */
export enum FloatConstantKind {
  /**
   * The NaN constant.
   */
  NaN = 0,
  /**
   * Positive infinity.
   */
  Infinity = 1,
  /**
   * Negative infinity.
   */
  NegativeInfinity = 2
}

/**
 * Read-only view of {@link FloatConstantPattern}.
 */
export interface ReadonlyFloatConstantPattern extends ReadonlyPattern {
  /**
   * Returns the matched floating-point constant category.
   */
  getKind(): FloatConstantKind
}

/**
 * Pattern that matches a special floating-point constant.
 */
export interface FloatConstantPattern extends Pattern, ReadonlyFloatConstantPattern {
  /**
   * Returns the matched floating-point constant category.
   */
  getKind(): FloatConstantKind

  /**
   * Replaces the matched floating-point constant category.
   * @param kind The new floating-point constant category.
   * @returns This node for chaining.
   */
  setKind(kind: FloatConstantKind): this
}

/**
 * Factory for floating-point constant pattern nodes.
 */
export namespace FloatConstantPattern {
  /**
   * Creates a floating-point constant pattern node.
   * @param kind The matched floating-point constant category.
   * @returns A new FloatConstantPattern node.
   */
  export function create(kind: FloatConstantKind): FloatConstantPattern
}

/**
 * Read-only view of {@link TypePattern}.
 */
export interface ReadonlyTypePattern extends ReadonlyPattern {
  /**
   * Whether a bound identifier is mutable.
   */
  readonly isMutable: Boolean
  /**
   * Returns the optional bound identifier.
   */
  getIdentifier(): Optional<ReadonlyIdentifier>
  /**
   * Returns the matched type.
   */
  getType(): ReadonlyTypeNode
}

/**
 * Pattern that matches values by type, optionally binding the narrowed value.
 */
export interface TypePattern extends Pattern, ReadonlyTypePattern {
  /**
   * Whether a bound identifier is mutable.
   */
  isMutable: Boolean

  /**
   * Returns the optional bound identifier.
   */
  getIdentifier(): Optional<Identifier>

  /**
   * Replaces the bound identifier.
   * @param identifier The new bound identifier, or undefined to remove it.
   * @returns This node for chaining.
   */
  setIdentifier(identifier?: Identifier): this

  /**
   * Returns the matched type.
   */
  getType(): TypeNode

  /**
   * Replaces the matched type.
   * @param typeNode The new matched type.
   * @returns This node for chaining.
   */
  setType(typeNode: TypeNode): this
}

/**
 * Factory for type pattern nodes.
 */
export namespace TypePattern {
  /**
   * Creates a type pattern node.
   * @param typeNode The matched type.
   * @param identifier The optional bound identifier.
   * @param isMutable Whether the bound identifier is mutable.
   * @returns A new TypePattern node.
   */
  export function create(typeNode: TypeNode, identifier?: Identifier, isMutable?: Boolean): TypePattern
}

/**
 * Read-only view of {@link OrPattern}.
 */
export interface ReadonlyOrPattern extends ReadonlyPattern {
  /**
   * Alternative patterns in source order.
   */
  readonly patterns: ReadonlyArray<ReadonlyPattern>
}

/**
 * Pattern that matches any one of several alternatives.
 */
export interface OrPattern extends Pattern, ReadonlyOrPattern {
  /**
   * Alternative patterns in source order.
   */
  readonly patterns: Pattern[]
}

/**
 * Factory for or pattern nodes.
 */
export namespace OrPattern {
  /**
   * Creates an or pattern node.
   * @param patterns The alternative patterns.
   * @returns A new OrPattern node.
   */
  export function create(patterns?: Pattern[]): OrPattern
}

/**
 * Read-only view of {@link ArrayPattern}.
 */
export interface ReadonlyArrayPattern extends ReadonlyBindingPattern {
  /**
   * Element patterns in source order; omitted positions are undefined holes.
   */
  readonly elements: ReadonlyArray<Optional<ReadonlyPattern>>
  /**
   * Returns the optional rest pattern collecting remaining elements.
   */
  getRest(): Optional<ReadonlyPattern>
}

/**
 * Pattern for matching or destructuring an ordered sequence.
 */
export interface ArrayPattern extends BindingPattern, ReadonlyArrayPattern {
  /**
   * Element patterns in source order; omitted positions are undefined holes.
   */
  readonly elements: Optional<Pattern>[]

  /**
   * Returns the optional rest pattern collecting remaining elements.
   */
  getRest(): Optional<Pattern>

  /**
   * Replaces the rest pattern.
   * @param rest The new rest pattern, or undefined to remove it.
   * @returns This node for chaining.
   */
  setRest(rest?: Pattern): this
}

/**
 * Factory for array pattern nodes.
 */
export namespace ArrayPattern {
  /**
   * Creates an array pattern node.
   * @param elements The element patterns.
   * @param rest The optional rest pattern.
   * @returns A new ArrayPattern node.
   */
  export function create(elements?: Optional<Pattern>[], rest?: Pattern): ArrayPattern
}

/**
 * Read-only view of {@link EnumPattern}.
 */
export interface ReadonlyEnumPattern extends ReadonlyPattern {
  /**
   * Returns the enum expression being matched.
   */
  getEnumExpression(): ReadonlyExpression
  /**
   * Whether this matches a tagged enum variant with payload arguments.
   */
  readonly isTagged: Boolean
  /**
   * Payload patterns in source order.
   */
  readonly arguments: ReadonlyArray<ReadonlyPattern>
}

/**
 * Pattern that matches an enum variant and its payload.
 */
export interface EnumPattern extends Pattern, ReadonlyEnumPattern {
  /**
   * Returns the enum expression being matched.
   */
  getEnumExpression(): Expression

  /**
   * Replaces the enum expression being matched.
   * @param enumExpression The new enum expression.
   * @returns This node for chaining.
   */
  setEnumExpression(enumExpression: Expression): this

  /**
   * Whether this matches a tagged enum variant with payload arguments.
   */
  isTagged: Boolean

  /**
   * Payload patterns in source order.
   */
  readonly arguments: Pattern[]
}

/**
 * Factory for enum pattern nodes.
 */
export namespace EnumPattern {
  /**
   * Creates an enum pattern node.
   * @param enumExpression The enum expression being matched.
   * @param arguments The payload patterns.
   * @param isTagged Whether this matches a tagged enum variant.
   * @returns A new EnumPattern node.
   */
  export function create(enumExpression: Expression, arguments?: Pattern[], isTagged?: Boolean): EnumPattern
}

/**
 * Compile-time context available during macro execution.
 */
export interface MacroContext {
  /**
   * Returns the semantic type checker for read-only queries.
   */
  getTypeChecker(): TypeChecker

  /**
   * Returns the source file containing the current macro invocation.
   */
  getSourceFile(): SourceFile

  /**
   * Returns the active compilation platform target.
   */
  getPlatformTarget(): PlatformTarget

  /**
   * Returns the active compilation architecture target.
   */
  getArchitectureTarget(): ArchitectureTarget

  /**
   * Reports a diagnostic through the compiler diagnostics channel.
   * @param diagnostic The diagnostic to report.
   */
  report(diagnostic: Diagnostic): void
}

/**
 * Returns the context for the macro expansion currently being executed.
 * @returns The context associated with the active macro expansion.
 */
export function useMacroContext(): MacroContext

/**
 * Severity level of a compiler diagnostic.
 */
export enum DiagnosticSeverity {
  /**
   * Informational diagnostic.
   */
  Info = 0,
  /**
   * Error diagnostic.
   */
  Error = 1,
  /**
   * Warning diagnostic.
   */
  Warning = 2
}

/**
 * Compiler diagnostic value accepted by MacroContext.report().
 */
export interface Diagnostic {
  /**
   * Returns the diagnostic message text.
   */
  getMessage(): String

  /**
   * Replaces the diagnostic message text.
   * @param message The new message text.
   * @returns This diagnostic for chaining.
   */
  setMessage(message: String): this

  /**
   * Returns the diagnostic severity.
   */
  getSeverity(): DiagnosticSeverity

  /**
   * Replaces the diagnostic severity.
   * @param severity The new severity.
   * @returns This diagnostic for chaining.
   */
  setSeverity(severity: DiagnosticSeverity): this

  /**
   * Returns the optional diagnostic code.
   */
  getCode(): Optional<String>

  /**
   * Replaces the diagnostic code.
   * @param code The new code, or undefined to remove it.
   * @returns This diagnostic for chaining.
   */
  setCode(code?: String): this

  /**
   * Returns the optional node associated with the diagnostic.
   */
  getNode(): Optional<Node>

  /**
   * Replaces the associated node.
   * @param node The new node, or undefined to remove it.
   * @returns This diagnostic for chaining.
   */
  setNode(node?: Node): this
}

/**
 * Factory for diagnostic values.
 */
export namespace Diagnostic {
  /**
   * Creates a diagnostic value.
   * @param message The diagnostic message text.
   * @param severity The optional severity, defaulting to Error.
   * @param code The optional diagnostic code.
   * @param node The optional associated node.
   * @returns A new Diagnostic value.
   */
  export function create(message: String, severity?: DiagnosticSeverity, code?: String, node?: Node): Diagnostic
}

/**
 * Read-only semantic type query object.
 */
export interface Type extends Equatable<Type>, Comparable<Type> {
  /**
   * Formats this semantic type as human-readable text.
   */
  toString(): String
}

/**
 * Semantic type category interfaces and query helpers.
 */
export namespace Type {
  /**
   * Semantic description of a class or interface member.
   */
  export interface Member {
    /**
     * Returns the member name.
     */
    getName(): String

    /**
     * Returns the member semantic type.
     */
    getType(): Type

    /**
     * Returns the member access modifier.
     */
    getAccessModifier(): AccessModifier

    /**
     * Whether the member is static.
     */
    readonly isStatic: Boolean

    /**
     * Whether the member is readonly.
     */
    readonly isReadonly: Boolean

    /**
     * Whether the member is optional.
     */
    readonly isOptional: Boolean

    /**
     * Whether the member is a method.
     */
    readonly isMethod: Boolean

    /**
     * Returns the member declaration node, or undefined when synthesized.
     */
    getDeclaration(): Optional<ReadonlyNode>
  }

  /**
   * Semantic representation of a keyword type.
   */
  export interface Keyword extends Type {
    /**
     * Returns the keyword type name.
     */
    getName(): String
  }

  /**
   * Semantic representation of a literal type.
   */
  export interface Literal extends Type {
    /**
     * Returns the literal type value.
     */
    getValue(): Int | Float | String | Boolean
  }

  /**
   * Semantic representation of a class type.
   */
  export interface Class extends Type {
    /**
     * Returns the class declaration node.
     */
    getDeclaration(): ReadonlyClassDeclaration

    /**
     * Type arguments in source order.
     */
    readonly typeArguments: Type[]

    /**
     * Returns the base class type, or undefined when absent.
     */
    getBaseType(): Optional<Type.Class>

    /**
     * Returns the implemented interface types.
     */
    getInterfaces(): Type.Interface[]

    /**
     * Returns all class members.
     */
    getMembers(): Type.Member[]

    /**
     * Returns the named class member, or undefined when absent.
     * @param name The member name.
     */
    getMember(name: String): Optional<Type.Member>
  }

  /**
   * Semantic representation of an interface type.
   */
  export interface Interface extends Type {
    /**
     * Returns the interface declaration node.
     */
    getDeclaration(): ReadonlyInterfaceDeclaration

    /**
     * Type arguments in source order.
     */
    readonly typeArguments: Type[]

    /**
     * Returns the extended interface types.
     */
    getBaseInterfaces(): Type.Interface[]

    /**
     * Returns all interface members.
     */
    getMembers(): Type.Member[]

    /**
     * Returns the named interface member, or undefined when absent.
     * @param name The member name.
     */
    getMember(name: String): Optional<Type.Member>
  }

  /**
   * Semantic representation of an enum type.
   */
  export interface Enum extends Type {
    /**
     * Returns the enum declaration node.
     */
    getDeclaration(): ReadonlyEnumDeclaration

    /**
     * Whether the enum is a tagged enum.
     */
    readonly isTagged: Boolean

    /**
     * Type arguments in source order.
     */
    readonly typeArguments: Type[]
  }

  /**
   * Semantic representation of a function or callable type.
   */
  export interface Function extends Type {
    /**
     * Whether the function is asynchronous.
     */
    readonly isAsync: Boolean

    /**
     * Parameter semantic types in declaration order.
     */
    readonly parameters: Type[]

    /**
     * Returns the function return type.
     */
    getReturnType(): Type
  }

  /**
   * Semantic representation of a union type.
   */
  export interface Union extends Type {
    /**
     * Union member types in source order.
     */
    readonly members: Type[]
  }

  /**
   * Semantic representation of an intersection type.
   */
  export interface Intersection extends Type {
    /**
     * Intersection member types in source order.
     */
    readonly members: Type[]
  }

  /**
   * Semantic representation of a tuple type.
   */
  export interface Tuple extends Type {
    /**
     * Whether the tuple is readonly.
     */
    readonly isReadonly: Boolean

    /**
     * Tuple element types in source order.
     */
    readonly elements: Type[]
  }

  /**
   * Semantic representation of a generic type parameter.
   */
  export interface TypeParameter extends Type {
    /**
     * Returns the type parameter name.
     */
    getName(): String

    /**
     * Returns the optional constraint type.
     */
    getConstraint(): Optional<Type>
  }
}

/**
 * Read-only semantic type checker for cross-module queries.
 */
export interface TypeChecker {
  /**
   * Returns the semantic type of an expression, or undefined when unknown.
   * @param expression The expression to inspect.
   */
  typeOf(expression: ReadonlyExpression): Optional<Type>

  /**
   * Returns the semantic type of a type node, or undefined when unknown.
   * @param typeNode The type node to inspect.
   */
  typeOf(typeNode: ReadonlyTypeNode): Optional<Type>

  /**
   * Returns the semantic type introduced by a declaration or member, or undefined when none.
   * @param target The declaration, type statement, variable statement, member, or parameter to inspect.
   */
  typeOf(
    target:
      | ReadonlyDeclaration
      | ReadonlyTypeStatement
      | ReadonlyVariableStatement
      | ReadonlyClassMember
      | ReadonlyInterfaceMember
      | ReadonlyParameter
  ): Optional<Type>

  /**
   * Resolves an identifier through import and export chains, or undefined when unresolved.
   * @param identifier The identifier to resolve.
   */
  resolveDeclaration(identifier: ReadonlyIdentifier): Optional<ReadonlyNode>

  /**
   * Resolves a qualified name through import and export chains, or undefined when unresolved.
   * @param qualifiedName The qualified name to resolve.
   */
  resolveDeclaration(qualifiedName: ReadonlyQualifiedName): Optional<ReadonlyNode>

  /**
   * Resolves a type reference through import and export chains, or undefined when unresolved.
   * @param typeReference The type reference to resolve.
   */
  resolveDeclaration(typeReference: ReadonlyTypeReference): Optional<ReadonlyNode>

  /**
   * Returns an imported source file by module specifier, or undefined when outside the static dependency graph.
   * @param from The module specifier string.
   * @param relativeTo The optional source file used as the resolution origin.
   */
  getImportedSourceFile(
    from: String,
    relativeTo?: ReadonlySourceFile
  ): Optional<ReadonlySourceFile>

  /**
   * Returns effective annotations applied to the given target, including inherited ones.
   * @param target The annotated declaration, member, or parameter.
   */
  getAnnotations(
    target:
      | ReadonlyDeclaration
      | ReadonlyClassMember
      | ReadonlyInterfaceMember
      | ReadonlyParameter
  ): ReadonlyArray<ReadonlyAnnotation>
}
