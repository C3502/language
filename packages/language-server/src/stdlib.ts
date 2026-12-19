export type StdExportKind = 'type' | 'value' | 'type-and-value' | 'builtin-macro' | 'meta-annotation'

export type StdEnumMemberKind = 'constant' | 'tagged'

export interface StdEnumField {
  name: string
  typeName: string
}

export interface StdEnumMember {
  name: string
  kind: StdEnumMemberKind
  value?: number | string
  typeName?: string
  fields?: readonly StdEnumField[]
}

export type StdMemberKind = 'method' | 'property' | 'constructor'

export type StdMemberVisibility = 'public' | 'protected' | 'private'

export interface StdMember {
  name: string
  kind: StdMemberKind
  isStatic: boolean
  visibility: StdMemberVisibility
  signature: string
  parameters: readonly string[]
  returnType?: string
  readonly: boolean
}

export interface StdTypeContract {
  specifier: string
  name: string
  typeParameters: readonly string[]
  indexRead?: string
  bases: readonly string[]
  members: readonly StdMember[]
}

export interface StdExport {
  name: string
  kind: StdExportKind
  namespace?: boolean
  constructible?: boolean
  typeParameters?: readonly [required: number, total: number]
  enumMembers?: readonly StdEnumMember[]
}

export interface StdModule {
  specifier: string
  exports: readonly StdExport[]
}

export interface StdCompletion {
  label: string
  kind: number
  detail: string
}

const ORDERING_MEMBERS: readonly StdEnumMember[] = [
  constantNumberMember('Less', 0),
  constantNumberMember('Equal', 1),
  constantNumberMember('Greater', 2),
  constantNumberMember('Unordered', 3),
]

const ITERATOR_RESULT_MEMBERS: readonly StdEnumMember[] = [
  taggedMember('Yield', [{ name: 'value', typeName: 'T' }]),
  taggedMember('Done', [{ name: 'value', typeName: 'R' }]),
]

const EVALUATION_TARGET_MEMBERS: readonly StdEnumMember[] = [
  constantStringMember('CompileTime', 'compile-time'),
  constantStringMember('Runtime', 'runtime'),
]

const PLATFORM_TARGET_MEMBERS: readonly StdEnumMember[] = [
  constantStringMember('Windows', 'windows'),
  constantStringMember('MacOS', 'macos'),
  constantStringMember('Linux', 'linux'),
  constantStringMember('Android', 'android'),
  constantStringMember('IOS', 'ios'),
  constantStringMember('HarmonyOS', 'harmonyos'),
  constantStringMember('OpenHarmony', 'openharmony'),
  constantStringMember('FreeBSD', 'freebsd'),
]

const ARCHITECTURE_TARGET_MEMBERS: readonly StdEnumMember[] = [
  constantStringMember('X64', 'x64'),
  constantStringMember('ARM64', 'arm64'),
  constantStringMember('X86', 'x86'),
  constantStringMember('ARM', 'arm'),
  constantStringMember('RISCV64', 'riscv64'),
  constantStringMember('WASM32', 'wasm32'),
  constantStringMember('WASM64', 'wasm64'),
]

const ANNOTATION_TARGET_MEMBERS: readonly StdEnumMember[] = [
  constantNumberMember('ClassDeclaration', 0),
  constantNumberMember('ClassMethodDeclaration', 1),
  constantNumberMember('ClassMethodParameterDeclaration', 2),
  constantNumberMember('ClassGetterDeclaration', 3),
  constantNumberMember('ClassSetterDeclaration', 4),
  constantNumberMember('ClassFieldDeclaration', 5),
  constantNumberMember('InterfaceDeclaration', 6),
  constantNumberMember('InterfaceMethodDeclaration', 7),
  constantNumberMember('InterfaceMethodParameterDeclaration', 8),
  constantNumberMember('InterfaceGetterDeclaration', 9),
  constantNumberMember('InterfaceSetterDeclaration', 10),
  constantNumberMember('InterfaceFieldDeclaration', 11),
  constantNumberMember('EnumDeclaration', 12),
  constantNumberMember('FunctionDeclaration', 13),
  constantNumberMember('FunctionParameterDeclaration', 14),
]

const RETENTION_POLICY_MEMBERS: readonly StdEnumMember[] = [
  constantStringMember('Source', 'source'),
  constantStringMember('Binary', 'binary'),
  constantStringMember('Runtime', 'runtime'),
]

const PROMISE_SETTLED_RESULT_MEMBERS: readonly StdEnumMember[] = [
  taggedMember('Fulfilled', [{ name: 'value', typeName: 'T' }]),
  taggedMember('Rejected', [{ name: 'reason', typeName: 'E' }]),
]

const ARRAY_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Array',
  typeParameters: ['T'],
  indexRead: 'T',
  bases: ['IndexReadable', 'IndexWritable'],
  members: [
    method(
      'at',
      'at(index: Int): Optional<T>',
      ['index: Int'],
      'Optional<T>',
    ),
    readonlyProperty('length', 'readonly length: Int', 'Int'),
    method(
      'iterator',
      'iterator(): Iterator<T>',
      [],
      'Iterator<T>',
    ),
    method('pop', 'pop(): Optional<T>', [], 'Optional<T>'),
    method(
      'push',
      'push(...items: T[]): Int',
      ['...items: T[]'],
      'Int',
    ),
  ],
}

const MAP_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Map',
  typeParameters: ['K', 'V'],
  indexRead: 'Optional<V>',
  bases: [],
  members: [
    constructorMember(
      'constructor<R = void>(iterable?: Nullable<Iterable<readonly [K, V], R>>)',
      ['iterable?: Nullable<Iterable<readonly [K, V], R>>'],
    ),
    readonlyProperty('size', 'readonly size: Int', 'Int'),
    method('clear', 'clear(): void', [], 'void'),
    method('delete', 'delete(key: K): Boolean', ['key: K'], 'Boolean'),
    method('get', 'get(key: K): Optional<V>', ['key: K'], 'Optional<V>'),
    method('has', 'has(key: K): Boolean', ['key: K'], 'Boolean'),
    method(
      'set',
      'set(key: K, value: V): Map<K, V>',
      ['key: K', 'value: V'],
      'Map<K, V>',
    ),
  ],
}

const SET_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Set',
  typeParameters: ['T'],
  bases: [],
  members: [
    constructorMember(
      'constructor<R = void>(iterable?: Nullable<Iterable<T, R>>)',
      ['iterable?: Nullable<Iterable<T, R>>'],
    ),
    readonlyProperty('size', 'readonly size: Int', 'Int'),
    method('add', 'add(value: T): Set<T>', ['value: T'], 'Set<T>'),
    method('clear', 'clear(): void', [], 'void'),
    method(
      'delete',
      'delete(value: T): Boolean',
      ['value: T'],
      'Boolean',
    ),
    method('has', 'has(value: T): Boolean', ['value: T'], 'Boolean'),
  ],
}

const ERROR_CONTRACT: StdTypeContract = {
  specifier: 'std',
  name: 'Error',
  typeParameters: [],
  bases: [],
  members: [
    member('name', 'property', false, 'name: String', [], 'String'),
    member('message', 'property', false, 'message: String', [], 'String'),
    member('cause', 'property', false, 'cause?: Optional<Error>', [], 'Optional<Error>'),
    member('stack', 'property', false, 'stack?: Optional<String>', [], 'Optional<String>'),
    constructorMember('constructor(message?: String, cause?: Error)', ['message?: String', 'cause?: Error']),
  ],
}

const ABORT_SIGNAL_CONTRACT: StdTypeContract = {
  specifier: 'std/async',
  name: 'AbortSignal',
  typeParameters: [],
  bases: [],
  members: [
    readonlyProperty('aborted', 'readonly aborted: Boolean', 'Boolean'),
    readonlyProperty(
      'reason',
      'readonly reason: Optional<Error>',
      'Optional<Error>',
    ),
  ],
}

const ABORT_CONTROLLER_CONTRACT: StdTypeContract = {
  specifier: 'std/async',
  name: 'AbortController',
  typeParameters: [],
  bases: ['Disposable'],
  members: [
    constructorMember('constructor()', []),
    readonlyProperty('signal', 'readonly signal: AbortSignal', 'AbortSignal'),
    method(
      'abort',
      'abort(reason?: Error): void',
      ['reason?: Error'],
      'void',
    ),
    method('dispose', 'dispose(): void', [], 'void'),
  ],
}

const MACRO_CONTEXT_CONTRACT: StdTypeContract = {
  specifier: 'std/ast',
  name: 'MacroContext',
  typeParameters: [],
  bases: [],
  members: [
    method(
      'getTypeChecker',
      'getTypeChecker(): TypeChecker',
      [],
      'TypeChecker',
    ),
    method(
      'getSourceFile',
      'getSourceFile(): SourceFile',
      [],
      'SourceFile',
    ),
    method(
      'report',
      'report(diagnostic: Diagnostic): void',
      ['diagnostic: Diagnostic'],
      'void',
    ),
  ],
}

const TYPE_CHECKER_CONTRACT: StdTypeContract = {
  specifier: 'std/ast',
  name: 'TypeChecker',
  typeParameters: [],
  bases: [],
  members: [
    method(
      'typeOf',
      'typeOf(expression: ReadonlyExpression): Optional<Type>',
      ['expression: ReadonlyExpression'],
      'Optional<Type>',
    ),
    method(
      'resolveDeclaration',
      'resolveDeclaration(identifier: ReadonlyIdentifier): Optional<ReadonlyNode>',
      ['identifier: ReadonlyIdentifier'],
      'Optional<ReadonlyNode>',
    ),
    method(
      'getImportedSourceFile',
      'getImportedSourceFile(from: String, relativeTo?: ReadonlySourceFile): Optional<ReadonlySourceFile>',
      ['from: String', 'relativeTo?: ReadonlySourceFile'],
      'Optional<ReadonlySourceFile>',
    ),
    method(
      'getAnnotations',
      'getAnnotations(target: ReadonlyDeclaration): ReadonlyArray<ReadonlyAnnotation>',
      ['target: ReadonlyDeclaration'],
      'ReadonlyArray<ReadonlyAnnotation>',
    ),
  ],
}

const PROMISE_CONTRACT: StdTypeContract = {
  specifier: 'std/async',
  name: 'Promise',
  typeParameters: ['T', 'E extends Error = never'],
  bases: [],
  members: [
    staticMethod(
      'resolve',
      'resolve<T = void, E extends Error = never>(value?: Awaitable<T, E>): Promise<T, E>',
      ['value?: Awaitable<T, E>'],
      'Promise<T, E>',
    ),
    staticMethod(
      'reject',
      'reject<T = never, E extends Error = never>(reason: E): Promise<T, E>',
      ['reason: E'],
      'Promise<T, E>',
    ),
    staticMethod(
      'all',
      'all<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<T>, E>',
      ['values: Array<Promise<T, E>>'],
      'Promise<Array<T>, E>',
    ),
    staticMethod(
      'allSettled',
      'allSettled<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<PromiseSettledResult<T, E>>, never>',
      ['values: Array<Promise<T, E>>'],
      'Promise<Array<PromiseSettledResult<T, E>>, never>',
    ),
    staticMethod(
      'any',
      'any<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>',
      ['values: Array<Promise<T, E>>'],
      'Promise<T, E>',
    ),
    staticMethod(
      'race',
      'race<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<T, E>',
      ['values: Array<Promise<T, E>>'],
      'Promise<T, E>',
    ),
    method(
      'then',
      'then<U = T, F extends Error = never>(onFulfilled?: (value: T) => Awaitable<U, F>, onRejected?: (reason: E) => Awaitable<U, F>): Promise<U, E | F>',
      [
        'onFulfilled?: (value: T) => Awaitable<U, F>',
        'onRejected?: (reason: E) => Awaitable<U, F>',
      ],
      'Promise<U, E | F>',
    ),
    method(
      'catch',
      'catch<U = T, F extends Error = never>(onRejected: (reason: E) => Awaitable<U, F>): Promise<U, F>',
      ['onRejected: (reason: E) => Awaitable<U, F>'],
      'Promise<U, F>',
    ),
    method(
      'finally',
      'finally<F extends Error = never>(onFinally?: () => Awaitable<void, F>): Promise<T, E | F>',
      ['onFinally?: () => Awaitable<void, F>'],
      'Promise<T, E | F>',
    ),
  ],
}

const ITERATOR_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Iterator',
  typeParameters: [
    'T',
    'R = void',
    'Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>',
  ],
  bases: [],
  members: [method('next', 'next(): Output', [], 'Output')],
}

const ITERABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Iterable',
  typeParameters: [
    'T',
    'R = void',
    'Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>',
  ],
  bases: [],
  members: [
    method(
      'iterator',
      'iterator(): Iterator<T, R, Output>',
      [],
      'Iterator<T, R, Output>',
    ),
  ],
}

const GENERATOR_CONTRACT: StdTypeContract = {
  specifier: 'std/collections',
  name: 'Generator',
  typeParameters: [
    'T',
    'R = void',
    'Output extends Awaitable<IteratorResult<T, R>, Error> = IteratorResult<T, R>',
  ],
  bases: ['Iterator', 'Iterable', 'Disposable'],
  members: [method('dispose', 'dispose(): void', [], 'void')],
}

const CONSTRUCTOR_CONTRACT: StdTypeContract = {
  specifier: 'std/types',
  name: 'Constructor',
  typeParameters: ['T', 'P extends unknown[] = []'],
  bases: [],
  members: [member('new', 'constructor', false, 'new (...args: P): T', ['...args: P'], 'T')],
}

const DISPOSABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/types',
  name: 'Disposable',
  typeParameters: [
    'R extends Awaitable<void, Error> = Awaitable<void, Error>',
  ],
  bases: [],
  members: [method('dispose', 'dispose(): R', [], 'R')],
}

const HASHABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/types',
  name: 'Hashable',
  typeParameters: [],
  bases: ['Equatable'],
  members: [method('hashCode', 'hashCode(): Int', [], 'Int')],
}

const CLONEABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/types',
  name: 'Cloneable',
  typeParameters: ['Output = this'],
  bases: [],
  members: [method('clone', 'clone(): Output', [], 'Output')],
}

const ADDITION_CONTRACT: StdTypeContract = operatorContract(
  'Addition',
  'add',
  ['Operand = this', 'Output = this'],
)
const SUBTRACTION_CONTRACT: StdTypeContract = operatorContract(
  'Subtraction',
  'subtract',
  ['Operand = this', 'Output = this'],
)
const MULTIPLICATION_CONTRACT: StdTypeContract = operatorContract(
  'Multiplication',
  'multiply',
  ['Operand = this', 'Output = this'],
)
const DIVISION_CONTRACT: StdTypeContract = operatorContract(
  'Division',
  'divide',
  ['Operand = this', 'Output = this'],
)
const REMAINDER_CONTRACT: StdTypeContract = operatorContract(
  'Remainder',
  'remainder',
  ['Operand = this', 'Output = this'],
)
const EXPONENTIATION_CONTRACT: StdTypeContract = operatorContract(
  'Exponentiation',
  'exponentiate',
  ['Operand = this', 'Output = this'],
)
const BITWISE_AND_CONTRACT: StdTypeContract = operatorContract(
  'BitwiseAnd',
  'bitwiseAnd',
  ['Operand = this', 'Output = this'],
)
const BITWISE_OR_CONTRACT: StdTypeContract = operatorContract(
  'BitwiseOr',
  'bitwiseOr',
  ['Operand = this', 'Output = this'],
)
const BITWISE_XOR_CONTRACT: StdTypeContract = operatorContract(
  'BitwiseXor',
  'bitwiseXor',
  ['Operand = this', 'Output = this'],
)
const LEFT_SHIFT_CONTRACT: StdTypeContract = operatorContract(
  'LeftShift',
  'leftShift',
  ['Operand = Int', 'Output = this'],
)
const RIGHT_SHIFT_CONTRACT: StdTypeContract = operatorContract(
  'RightShift',
  'rightShift',
  ['Operand = Int', 'Output = this'],
)
const UNSIGNED_RIGHT_SHIFT_CONTRACT: StdTypeContract = operatorContract(
  'UnsignedRightShift',
  'unsignedRightShift',
  ['Operand = Int', 'Output = this'],
)
const POSITIVE_CONTRACT: StdTypeContract = unaryOperatorContract(
  'Positive',
  'positive',
  'Output = this',
)
const NEGATION_CONTRACT: StdTypeContract = unaryOperatorContract(
  'Negation',
  'negate',
  'Output = this',
)
const LOGICAL_NOT_CONTRACT: StdTypeContract = unaryOperatorContract(
  'LogicalNot',
  'not',
)
const BITWISE_NOT_CONTRACT: StdTypeContract = unaryOperatorContract(
  'BitwiseNot',
  'bitwiseNot',
  'Output = this',
)
const EQUATABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/operator',
  name: 'Equatable',
  typeParameters: ['Operand = this'],
  bases: [],
  members: [
    method(
      'equals',
      'equals(operand: Operand): Boolean',
      ['operand: Operand'],
      'Boolean',
    ),
  ],
}
const COMPARABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/operator',
  name: 'Comparable',
  typeParameters: ['Operand = this'],
  bases: [],
  members: [
    method(
      'compareTo',
      'compareTo(operand: Operand): Ordering',
      ['operand: Operand'],
      'Ordering',
    ),
  ],
}
const INDEX_READABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/operator',
  name: 'IndexReadable',
  typeParameters: ['Index', 'Output'],
  bases: [],
  members: [
    method(
      'get',
      'get(index: Index): Output',
      ['index: Index'],
      'Output',
    ),
  ],
}
const INDEX_WRITABLE_CONTRACT: StdTypeContract = {
  specifier: 'std/operator',
  name: 'IndexWritable',
  typeParameters: ['Index', 'Value'],
  bases: [],
  members: [
    method(
      'set',
      'set(index: Index, value: Value): void',
      ['index: Index', 'value: Value'],
      'void',
    ),
  ],
}

export const STD_MEMBER_CONTRACTS: readonly StdTypeContract[] = [
  ARRAY_CONTRACT,
  MAP_CONTRACT,
  SET_CONTRACT,
  ERROR_CONTRACT,
  ABORT_SIGNAL_CONTRACT,
  ABORT_CONTROLLER_CONTRACT,
  PROMISE_CONTRACT,
  ITERATOR_CONTRACT,
  ITERABLE_CONTRACT,
  GENERATOR_CONTRACT,
  CONSTRUCTOR_CONTRACT,
  DISPOSABLE_CONTRACT,
  HASHABLE_CONTRACT,
  CLONEABLE_CONTRACT,
  ADDITION_CONTRACT,
  SUBTRACTION_CONTRACT,
  MULTIPLICATION_CONTRACT,
  DIVISION_CONTRACT,
  REMAINDER_CONTRACT,
  EXPONENTIATION_CONTRACT,
  BITWISE_AND_CONTRACT,
  BITWISE_OR_CONTRACT,
  BITWISE_XOR_CONTRACT,
  LEFT_SHIFT_CONTRACT,
  RIGHT_SHIFT_CONTRACT,
  UNSIGNED_RIGHT_SHIFT_CONTRACT,
  POSITIVE_CONTRACT,
  NEGATION_CONTRACT,
  LOGICAL_NOT_CONTRACT,
  BITWISE_NOT_CONTRACT,
  EQUATABLE_CONTRACT,
  COMPARABLE_CONTRACT,
  INDEX_READABLE_CONTRACT,
  INDEX_WRITABLE_CONTRACT,
]

const AST_MEMBER_CONTRACTS: readonly StdTypeContract[] = [
  TYPE_CHECKER_CONTRACT,
  MACRO_CONTEXT_CONTRACT,
]

const MEMBER_CONTRACTS: readonly StdTypeContract[] = [
  ...STD_MEMBER_CONTRACTS,
  ...AST_MEMBER_CONTRACTS,
]

const STD_EXPORTS: readonly StdExport[] = [
  typeAndValue('Int'),
  typeAndValue('Float'),
  typeAndValue('String'),
  typeAndValue('Boolean'),
  typeAndValue('Object'),
  classExport('Error'),
  typeAndValue('RegExp'),
  enumExport('AnnotationTarget', 0, 0, ANNOTATION_TARGET_MEMBERS),
  enumExport('AnnotationRetention', 0, 0, RETENTION_POLICY_MEMBERS),
  enumExport('EvaluationTarget', 0, 0, EVALUATION_TARGET_MEMBERS),
  enumExport('PlatformTarget', 0, 0, PLATFORM_TARGET_MEMBERS),
  enumExport('ArchitectureTarget', 0, 0, ARCHITECTURE_TARGET_MEMBERS),
  { name: 'Target', kind: 'meta-annotation' },
  { name: 'Retention', kind: 'meta-annotation' },
  { name: 'Repeatable', kind: 'meta-annotation' },
  { name: 'Inherited', kind: 'meta-annotation' },
  builtinMacroExport('Evaluation'),
  builtinMacroExport('Platform'),
  builtinMacroExport('Architecture'),
]

const TYPES_EXPORTS: readonly StdExport[] = [
  { name: 'Optional', kind: 'type-and-value', typeParameters: [1, 1] },
  { name: 'Nullable', kind: 'type-and-value', typeParameters: [1, 1] },
  { name: 'Nullish', kind: 'type-and-value', typeParameters: [1, 1] },
  typeExport('NonNullable', 1, 1),
  typeExport('Exclude', 2, 2),
  typeExport('Extract', 2, 2),
  typeExport('Callable', 2, 2),
  typeExport('Parameters', 1, 1),
  typeExport('ReturnType', 1, 1),
  typeExport('Constructor', 1, 2),
  typeExport('InstanceType', 1, 1),
  typeExport('ConstructorParameters', 1, 1),
  { name: 'Awaitable', kind: 'type-and-value', typeParameters: [1, 2] },
  typeExport('Awaited', 1, 1),
  typeExport('AwaitedError', 1, 1),
  typeExport('Disposable', 0, 1),
  typeExport('Cloneable', 0, 1),
  typeExport('Hashable'),
]

const OPERATOR_EXPORTS: readonly StdExport[] = [
  ...STD_MEMBER_CONTRACTS.filter(contract => contract.specifier === 'std/operator').map(contract =>
    typeExport(
      contract.name,
      contract.typeParameters.filter(parameter => !parameter.includes('=')).length,
      contract.typeParameters.length,
    ),
  ),
  enumExport('Ordering', 0, 0, ORDERING_MEMBERS),
]

const COLLECTION_EXPORTS: readonly StdExport[] = [
  classExport('Array', 1, 1),
  typeExport('IndexedArraySource', 1, 1),
  typeExport('ReadonlyArray', 1, 1),
  classExport('Map', 2, 2),
  typeExport('ReadonlyMap', 2, 2),
  classExport('Set', 1, 1),
  typeExport('ReadonlySet', 1, 1),
  { name: 'Iterator', kind: 'type-and-value', typeParameters: [1, 3] },
  typeExport('Iterable', 1, 3),
  typeExport('Generator', 1, 3),
  typeExport('ReadonlySetLike', 1, 1),
  typeExport('IteratorObject', 1, 2),
  enumExport('IteratorResult', 1, 2, ITERATOR_RESULT_MEMBERS),
]

const ASYNC_EXPORTS: readonly StdExport[] = [
  classExport('Promise', 1, 2),
  typeExport('PromiseCallback', 1, 2),
  typeExport('PromiseResolve', 1, 2),
  typeExport('PromiseReject', 1, 1),
  typeExport('PromiseExecutor', 1, 2),
  typeExport('PromiseWithResolvers', 1, 2),
  enumExport(
    'PromiseSettledResult',
    1,
    2,
    PROMISE_SETTLED_RESULT_MEMBERS,
  ),
  classExport('AbortController'),
  typeAndValue('AbortSignal'),
  typeExport('TimerCallback', 0, 1),
  valueExport('setTimeout'),
  valueExport('clearTimeout'),
  valueExport('setInterval'),
  valueExport('clearInterval'),
]

const BINARY_EXPORTS: readonly StdExport[] = [
  typeExport('ArrayBufferLike'),
  classExport('ArrayBufferOptions'),
  classExport('ArrayBuffer'),
  classExport('SharedArrayBuffer'),
  typeExport('ArrayBufferView'),
  classExport('DataView'),
  typeExport('TypedArrayElement'),
  typeExport('ArrayLike', 1, 1),
  typeExport('TypedArraySetSource', 1, 1),
  typeExport('TypedArraySource', 1, 1),
  typeExport('TypedArrayFromMapper', 2, 2),
  typeExport('TypedArrayCallback', 3, 3),
  typeExport('TypedArrayReducer', 3, 3),
  typeExport('TypedArrayComparator', 1, 1),
  typeExport('TypedArrayIterator', 1, 1),
  typeExport('TypedArray', 2, 2),
  classExport('Int8Array'),
  classExport('Uint8Array'),
  classExport('Uint8ClampedArray'),
  classExport('Int16Array'),
  classExport('Uint16Array'),
  classExport('Int32Array'),
  classExport('Uint32Array'),
  classExport('Float16Array'),
  classExport('Float32Array'),
  classExport('Float64Array'),
  typeExport('Base64Alphabet'),
  typeExport('Base64LastChunkHandling'),
  classExport('Uint8ArrayFromBase64Options'),
  classExport('Uint8ArrayToBase64Options'),
  typeExport('Uint8ArrayDecodeResult'),
  typeExport('AtomicNumberArray'),
  valueExport('Atomics'),
  typeExport('AllowSharedBufferSource'),
  typeExport('TextEncoderEncodeIntoResult'),
  classExport('TextEncoder'),
  classExport('TextDecoderOptions'),
  classExport('TextDecoder'),
  valueExport('Base64'),
]

const UTILS_EXPORTS: readonly StdExport[] = [
  namespaceExport('Math'),
  classExport('Date'),
  namespaceExport('JSON'),
]

const PROCESS_EXPORTS: readonly StdExport[] = [namespaceExport('Console')]

const AST_EXPORTS: readonly StdExport[] = [
  typeExport('Node'),
  typeExport('Statement'),
  typeExport('Declaration'),
  typeAndValue('Identifier'),
  typeAndValue('QualifiedName'),
  typeAndValue('Interpolation'),
  typeAndValue('Annotation'),
  typeAndValue('Parameter'),
  typeAndValue('TypeParameter'),
  typeExport('SourceFile'),
  typeAndValue('ClassDeclaration'),
  typeAndValue('InterfaceDeclaration'),
  typeAndValue('EnumDeclaration'),
  typeAndValue('EnumMember'),
  typeAndValue('TypeDeclaration'),
  typeAndValue('FunctionDeclaration'),
  typeAndValue('NamespaceDeclaration'),
  typeAndValue('AnnotationDeclaration'),
  typeAndValue('MacroDeclaration'),
  typeAndValue('DeclareGlobalDeclaration'),
  typeAndValue('ImportDeclaration'),
  typeAndValue('ImportSpecifier'),
  typeAndValue('ExportDeclaration'),
  typeAndValue('ExportSpecifier'),
  typeAndValue('ExportDefaultDeclaration'),
  typeExport('ClassMember'),
  typeAndValue('ClassFieldDeclaration'),
  typeAndValue('ClassMethodDeclaration'),
  typeAndValue('ClassGetterDeclaration'),
  typeAndValue('ClassSetterDeclaration'),
  typeAndValue('ClassConstructorDeclaration'),
  typeAndValue('StaticBlockDeclaration'),
  typeExport('InterfaceMember'),
  typeAndValue('InterfaceFieldDeclaration'),
  typeAndValue('InterfaceMethodDeclaration'),
  typeAndValue('InterfaceGetterDeclaration'),
  typeAndValue('InterfaceSetterDeclaration'),
  typeAndValue('InterfaceCallSignature'),
  typeAndValue('InterfaceConstructSignature'),
  typeAndValue('BlockStatement'),
  typeAndValue('VariableStatement'),
  typeAndValue('TypeStatement'),
  typeAndValue('IfStatement'),
  typeExport('IterationStatement'),
  typeAndValue('WhileStatement'),
  typeAndValue('DoWhileStatement'),
  typeAndValue('ForStatement'),
  typeAndValue('ForInStatement'),
  typeAndValue('ForOfStatement'),
  typeAndValue('ReturnStatement'),
  typeAndValue('BreakStatement'),
  typeAndValue('ContinueStatement'),
  typeAndValue('TryStatement'),
  typeAndValue('CatchClause'),
  typeAndValue('ExpressionStatement'),
  typeExport('Expression'),
  typeExport('Literal'),
  typeAndValue('IntLiteral'),
  typeAndValue('StringLiteral'),
  typeAndValue('BooleanLiteral'),
  typeAndValue('FloatLiteral'),
  typeAndValue('RegExpLiteral'),
  typeAndValue('NullLiteral'),
  typeAndValue('UndefinedLiteral'),
  typeAndValue('ArrayLiteral'),
  typeAndValue('TemplateLiteral'),
  typeAndValue('SpreadExpression'),
  typeAndValue('ThisExpression'),
  typeAndValue('SuperExpression'),
  typeAndValue('ParenthesizedExpression'),
  typeAndValue('UnaryExpression'),
  typeAndValue('UpdateExpression'),
  typeAndValue('BinaryExpression'),
  typeAndValue('AssignmentExpression'),
  typeAndValue('ConditionalExpression'),
  typeAndValue('InstanceOfExpression'),
  typeAndValue('AsExpression'),
  typeAndValue('MemberExpression'),
  typeAndValue('IndexExpression'),
  typeAndValue('CallExpression'),
  typeAndValue('ArrowFunctionExpression'),
  typeAndValue('GeneratorFunctionExpression'),
  typeAndValue('MatchExpression'),
  typeAndValue('MatchArm'),
  typeAndValue('AwaitExpression'),
  typeAndValue('YieldExpression'),
  typeAndValue('ImportExpression'),
  typeAndValue('QuoteExpression'),
  typeExport('TypeNode'),
  typeAndValue('TypeReference'),
  typeAndValue('UnionType'),
  typeAndValue('IntersectionType'),
  typeAndValue('ArrayType'),
  typeAndValue('TupleElement'),
  typeAndValue('TupleType'),
  typeAndValue('LiteralType'),
  typeAndValue('KeywordType'),
  typeAndValue('TypeQuery'),
  typeAndValue('IndexedAccessType'),
  typeAndValue('InferType'),
  typeAndValue('TypeMatch'),
  typeAndValue('TypeMatchArm'),
  typeAndValue('ConditionalType'),
  typeAndValue('ParenthesizedType'),
  typeExport('Pattern'),
  typeExport('BindingPattern'),
  typeAndValue('IdentifierPattern'),
  typeAndValue('WildcardPattern'),
  typeAndValue('LiteralPattern'),
  typeAndValue('FloatConstantPattern'),
  typeAndValue('TypePattern'),
  typeAndValue('OrPattern'),
  typeAndValue('ArrayPattern'),
  typeAndValue('EnumPattern'),
  typeExport('ReadonlyNode'),
  typeExport('ReadonlySourceFile'),
  typeExport('ReadonlyIdentifier'),
  typeExport('ReadonlyQualifiedName'),
  typeExport('ReadonlyInterpolation'),
  typeExport('ReadonlyAnnotation'),
  typeExport('ReadonlyParameter'),
  typeExport('ReadonlyTypeParameter'),
  typeExport('ReadonlyStatement'),
  typeExport('ReadonlyDeclaration'),
  typeExport('ReadonlyClassDeclaration'),
  typeExport('ReadonlyInterfaceDeclaration'),
  typeExport('ReadonlyEnumDeclaration'),
  typeExport('ReadonlyEnumMember'),
  typeExport('ReadonlyTypeDeclaration'),
  typeExport('ReadonlyFunctionDeclaration'),
  typeExport('ReadonlyNamespaceDeclaration'),
  typeExport('ReadonlyAnnotationDeclaration'),
  typeExport('ReadonlyMacroDeclaration'),
  typeExport('ReadonlyDeclareGlobalDeclaration'),
  typeExport('ReadonlyImportDeclaration'),
  typeExport('ReadonlyImportSpecifier'),
  typeExport('ReadonlyExportDeclaration'),
  typeExport('ReadonlyExportSpecifier'),
  typeExport('ReadonlyExportDefaultDeclaration'),
  typeExport('ReadonlyClassMember'),
  typeExport('ReadonlyClassFieldDeclaration'),
  typeExport('ReadonlyClassMethodDeclaration'),
  typeExport('ReadonlyClassGetterDeclaration'),
  typeExport('ReadonlyClassSetterDeclaration'),
  typeExport('ReadonlyClassConstructorDeclaration'),
  typeExport('ReadonlyStaticBlockDeclaration'),
  typeExport('ReadonlyInterfaceMember'),
  typeExport('ReadonlyInterfaceFieldDeclaration'),
  typeExport('ReadonlyInterfaceMethodDeclaration'),
  typeExport('ReadonlyInterfaceGetterDeclaration'),
  typeExport('ReadonlyInterfaceSetterDeclaration'),
  typeExport('ReadonlyInterfaceCallSignature'),
  typeExport('ReadonlyInterfaceConstructSignature'),
  typeExport('ReadonlyBlockStatement'),
  typeExport('ReadonlyVariableStatement'),
  typeExport('ReadonlyTypeStatement'),
  typeExport('ReadonlyIfStatement'),
  typeExport('ReadonlyIterationStatement'),
  typeExport('ReadonlyWhileStatement'),
  typeExport('ReadonlyDoWhileStatement'),
  typeExport('ReadonlyForStatement'),
  typeExport('ReadonlyForInStatement'),
  typeExport('ReadonlyForOfStatement'),
  typeExport('ReadonlyReturnStatement'),
  typeExport('ReadonlyBreakStatement'),
  typeExport('ReadonlyContinueStatement'),
  typeExport('ReadonlyTryStatement'),
  typeExport('ReadonlyCatchClause'),
  typeExport('ReadonlyExpressionStatement'),
  typeExport('ReadonlyExpression'),
  typeExport('ReadonlyLiteral'),
  typeExport('ReadonlyIntLiteral'),
  typeExport('ReadonlyStringLiteral'),
  typeExport('ReadonlyBooleanLiteral'),
  typeExport('ReadonlyFloatLiteral'),
  typeExport('ReadonlyRegExpLiteral'),
  typeExport('ReadonlyNullLiteral'),
  typeExport('ReadonlyUndefinedLiteral'),
  typeExport('ReadonlyArrayLiteral'),
  typeExport('ReadonlyTemplateLiteral'),
  typeExport('ReadonlySpreadExpression'),
  typeExport('ReadonlyThisExpression'),
  typeExport('ReadonlySuperExpression'),
  typeExport('ReadonlyParenthesizedExpression'),
  typeExport('ReadonlyUnaryExpression'),
  typeExport('ReadonlyUpdateExpression'),
  typeExport('ReadonlyBinaryExpression'),
  typeExport('ReadonlyAssignmentExpression'),
  typeExport('ReadonlyConditionalExpression'),
  typeExport('ReadonlyInstanceOfExpression'),
  typeExport('ReadonlyAsExpression'),
  typeExport('ReadonlyMemberExpression'),
  typeExport('ReadonlyIndexExpression'),
  typeExport('ReadonlyCallExpression'),
  typeExport('ReadonlyArrowFunctionExpression'),
  typeExport('ReadonlyGeneratorFunctionExpression'),
  typeExport('ReadonlyMatchExpression'),
  typeExport('ReadonlyMatchArm'),
  typeExport('ReadonlyAwaitExpression'),
  typeExport('ReadonlyYieldExpression'),
  typeExport('ReadonlyImportExpression'),
  typeExport('ReadonlyQuoteExpression'),
  typeExport('ReadonlyTypeNode'),
  typeExport('ReadonlyTypeReference'),
  typeExport('ReadonlyUnionType'),
  typeExport('ReadonlyIntersectionType'),
  typeExport('ReadonlyArrayType'),
  typeExport('ReadonlyTupleElement'),
  typeExport('ReadonlyTupleType'),
  typeExport('ReadonlyLiteralType'),
  typeExport('ReadonlyKeywordType'),
  typeExport('ReadonlyTypeQuery'),
  typeExport('ReadonlyIndexedAccessType'),
  typeExport('ReadonlyInferType'),
  typeExport('ReadonlyTypeMatch'),
  typeExport('ReadonlyTypeMatchArm'),
  typeExport('ReadonlyConditionalType'),
  typeExport('ReadonlyParenthesizedType'),
  typeExport('ReadonlyPattern'),
  typeExport('ReadonlyBindingPattern'),
  typeExport('ReadonlyIdentifierPattern'),
  typeExport('ReadonlyWildcardPattern'),
  typeExport('ReadonlyLiteralPattern'),
  typeExport('ReadonlyFloatConstantPattern'),
  typeExport('ReadonlyTypePattern'),
  typeExport('ReadonlyOrPattern'),
  typeExport('ReadonlyArrayPattern'),
  typeExport('ReadonlyEnumPattern'),
  typeExport('SourcePosition'),
  typeAndValue('Diagnostic'),
  typeAndValue('DiagnosticSeverity'),
  typeAndValue('Type'),
  typeExport('TypeChecker'),
  typeExport('MacroContext'),
  valueExport('useMacroContext'),
  typeAndValue('AccessModifier'),
  typeAndValue('VariableKind'),
  typeAndValue('UnaryOperator'),
  typeAndValue('UpdateOperator'),
  typeAndValue('BinaryOperator'),
  typeAndValue('AssignmentOperator'),
  typeAndValue('KeywordTypeKind'),
  typeAndValue('FloatConstantKind'),
]

export const STD_MODULES: readonly StdModule[] = [
  { specifier: 'std', exports: STD_EXPORTS },
  { specifier: 'std/types', exports: TYPES_EXPORTS },
  { specifier: 'std/operator', exports: OPERATOR_EXPORTS },
  { specifier: 'std/collections', exports: COLLECTION_EXPORTS },
  { specifier: 'std/async', exports: ASYNC_EXPORTS },
  { specifier: 'std/binary', exports: BINARY_EXPORTS },
  { specifier: 'std/utils', exports: UTILS_EXPORTS },
  { specifier: 'std/ast', exports: AST_EXPORTS },
  { specifier: 'std/process', exports: PROCESS_EXPORTS },
]

const MODULES_BY_SPECIFIER = new Map(
  STD_MODULES.map(module => [module.specifier, module]),
)

export function isStdSpecifier(specifier: string): boolean {
  return specifier === 'std' || specifier.startsWith('std/')
}

export const STD_PRELUDE = [
  'Int',
  'Float',
  'String',
  'Boolean',
  'Object',
  'RegExp',
] as readonly string[]

export function usesStdMemberDeclarations(name: string): boolean {
  return STD_PRELUDE.includes(name)
}

export function stdModule(specifier: string): StdModule | undefined {
  return MODULES_BY_SPECIFIER.get(specifier)
}

export function stdExport(
  specifier: string,
  name: string,
): StdExport | undefined {
  return stdModule(specifier)?.exports.find(exportInfo => exportInfo.name === name)
}

export function stdExportKindHasValue(kind: StdExportKind): boolean {
  return kind !== 'type'
}

export function stdExportKindHasType(kind: StdExportKind): boolean {
  return kind === 'type' || kind === 'type-and-value'
}

export function stdExportHasValue(
  exportInfoOrSpecifier: StdExport | string,
  name?: string,
): boolean | undefined {
  const exportInfo = typeof exportInfoOrSpecifier === 'string'
    ? stdExport(exportInfoOrSpecifier, name ?? '')
    : exportInfoOrSpecifier
  return exportInfo
    ? stdExportKindHasValue(exportInfo.kind)
    : undefined
}

export function stdExportHasType(
  exportInfoOrSpecifier: StdExport | string,
  name?: string,
): boolean | undefined {
  const exportInfo = typeof exportInfoOrSpecifier === 'string'
    ? stdExport(exportInfoOrSpecifier, name ?? '')
    : exportInfoOrSpecifier
  return exportInfo
    ? stdExportKindHasType(exportInfo.kind)
    : undefined
}

const AST_FUNCTIONS = new Set([
  'useMacroContext',
])

const STD_FUNCTIONS = new Set([
  'clearInterval',
  'clearTimeout',
  'setInterval',
  'setTimeout',
])

const STD_INTERFACE_EXPORTS = new Set([
  'Callable',
  'Cloneable',
  'Comparable',
  'Constructor',
  'Disposable',
  'Equatable',
  'Generator',
  'Hashable',
  'IndexedArraySource',
  'IndexReadable',
  'IndexWritable',
  'Iterable',
  'Iterator',
  'Nullable',
  'Nullish',
  'Optional',
  'ReadonlyArray',
  'ReadonlyMap',
  'ReadonlySet',
  'ReadonlySetLike',
  'ArrayLike',
  'TypedArrayFromMapper',
  'TypedArrayCallback',
  'TypedArrayReducer',
  'TypedArrayComparator',
  'TypedArrayIterator',
  'Uint8ArrayDecodeResult',
  'TextEncoderEncodeIntoResult',
  'TypedArray',
])

export function stdExportSemanticTokenType(
  specifier: string,
  name: string,
): string | undefined {
  const exportInfo = stdExport(specifier, name)
  if (!exportInfo) {
    return undefined
  }
  if (exportInfo.kind === 'builtin-macro') {
    return 'macro'
  }
  if (exportInfo.kind === 'meta-annotation') {
    return 'annotation'
  }
  if (exportInfo.namespace) {
    return 'namespace'
  }
  if (exportInfo.enumMembers) {
    return 'enum'
  }
  if (exportInfo.constructible) {
    return 'class'
  }
  if (
    specifier === 'std/ast'
    && exportInfo.kind !== 'value'
  ) {
    return 'interface'
  }
  if (specifier === 'std/operator' || STD_INTERFACE_EXPORTS.has(name)) {
    return 'interface'
  }
  if (AST_FUNCTIONS.has(name) || STD_FUNCTIONS.has(name)) {
    return 'function'
  }
  if (exportInfo.kind === 'type') {
    return 'type'
  }
  if (exportInfo.kind === 'type-and-value') {
    return 'class'
  }
  return 'variable'
}

export function stdEnumMembers(
  specifier: string,
  name: string,
): readonly StdEnumMember[] | undefined {
  return stdExport(specifier, name)?.enumMembers
}

export function stdEnumMember(
  specifier: string,
  name: string,
  memberName: string,
): StdEnumMember | undefined {
  return stdEnumMembers(specifier, name)
    ?.find(member => member.name === memberName)
}

export function stdValueEnumMembers(
  specifier: string,
  name: string,
): readonly StdEnumMember[] | undefined {
  return stdEnumMembers(specifier, name)
}

export function stdHasEnumMember(
  specifier: string,
  name: string,
  memberName: string,
): boolean {
  return stdEnumMember(specifier, name, memberName) !== undefined
}

export function stdEnumMemberCompletions(
  specifier: string,
  name: string,
  prefix: string,
): StdCompletion[] | undefined {
  const members = stdValueEnumMembers(specifier, name)
  if (!members) {
    return undefined
  }
  return members
    .filter(member => member.name.startsWith(prefix))
    .map(member => ({
      label: member.name,
      kind: 20,
      detail: `enum member ${name}.${member.name}`,
    }))
    .sort((left, right) => compareText(left.label, right.label))
}

export function stdEnumMemberHoverMarkdown(
  specifier: string,
  name: string,
  memberName: string,
): string {
  const member = stdValueEnumMembers(specifier, name)
    ?.find(candidate => candidate.name === memberName)
  if (!member) {
    return ''
  }
  const detail = member.kind === 'constant'
    ? ` = ${JSON.stringify(member.value)}`
    : `(${member.fields?.map(field => `${field.name}: ${field.typeName}`).join(', ') ?? ''})`
  return `\`\`\`tsp\n(enum member) ${name}.${member.name}${detail}\n\`\`\``
}

export function stdModuleCompletions(prefix: string): StdCompletion[] {
  return STD_MODULES
    .filter(module => module.specifier.startsWith(prefix))
    .map(module => ({
      label: module.specifier,
      kind: 9,
      detail: 'standard library module',
    }))
    .sort((left, right) => compareText(left.label, right.label))
}

export function stdExportCompletions(
  specifier: string,
  prefix: string,
): StdCompletion[] | undefined {
  const module = stdModule(specifier)
  if (!module) {
    return undefined
  }
  return module.exports
    .filter(exportInfo => exportInfo.name.startsWith(prefix))
    .map(exportInfo => ({
      label: exportInfo.name,
      kind: stdExportCompletionKind(exportInfo),
      detail: stdExportDetail(specifier, exportInfo),
    }))
    .sort((left, right) => compareText(left.label, right.label))
}

export function stdExportHoverMarkdown(
  specifier: string,
  exportInfo: StdExport,
): string {
  const classification = stdExportClassification(exportInfo)
  const parameters = exportInfo.typeParameters
    ? `\n\nType parameters: ${exportInfo.typeParameters[0]} required, ${exportInfo.typeParameters[1]} total`
    : ''
  return `standard ${classification} export \`${exportInfo.name}\`\n\nModule: \`${specifier}\`${parameters}`
}

export function stdModuleHoverMarkdown(specifier: string): string {
  const module = stdModule(specifier)
  if (!module) {
    return ''
  }
  const exports = module.exports
    .map(
      exportInfo =>
        `- \`${exportInfo.name}\` (${stdExportClassification(exportInfo)})`,
    )
    .join('\n')
  return `standard library module \`${specifier}\`\n\n${exports}`
}

function stdExportCompletionKind(exportInfo: StdExport): number {
  if (exportInfo.namespace) {
    return 9
  }
  if (exportInfo.kind === 'type') {
    return 8
  }
  if (exportInfo.kind === 'value') {
    return 6
  }
  if (exportInfo.kind === 'builtin-macro' || exportInfo.kind === 'meta-annotation') {
    return 15
  }
  return 7
}

function stdExportDetail(
  specifier: string,
  exportInfo: StdExport,
): string {
  return `${stdExportClassification(exportInfo)} export from "${specifier}"`
}

function stdExportClassification(exportInfo: StdExport): string {
  if (exportInfo.namespace) {
    return 'namespace'
  }
  const kind = exportInfo.kind
  if (kind === 'type-and-value') {
    return 'type and value'
  }
  if (kind === 'builtin-macro') {
    return 'built-in macro'
  }
  if (kind === 'meta-annotation') {
    return 'built-in meta-annotation'
  }
  return kind
}

export function stdTypeContract(
  name: string,
): StdTypeContract | undefined {
  return MEMBER_CONTRACTS.find(contract => contract.name === name)
}

export function stdAstTypeContract(
  name: string,
): StdTypeContract | undefined {
  return AST_MEMBER_CONTRACTS.find(contract => contract.name === name)
}

export function stdTypeContractForExport(
  specifier: string,
  name: string,
): StdTypeContract | undefined {
  return MEMBER_CONTRACTS.find(
    contract =>
      contract.name === name && contract.specifier === specifier,
  )
}

export function stdContractAncestors(
  contract: StdTypeContract,
): StdTypeContract[] {
  const output: StdTypeContract[] = []
  const visit = (current: StdTypeContract): void => {
    if (output.includes(current)) {
      return
    }
    output.push(current)
    for (const base of current.bases) {
      const resolved = stdTypeContract(base)
      if (resolved) {
        visit(resolved)
      }
    }
  }
  visit(contract)
  return output
}

export function stdContractMember(
  contract: StdTypeContract,
  name: string,
  isStatic: boolean,
): { contract: StdTypeContract, member: StdMember } | undefined {
  for (const current of stdContractAncestors(contract)) {
    const member = current.members.find(
      candidate =>
        candidate.name === name && candidate.isStatic === isStatic,
    )
    if (member) {
      return { contract: current, member }
    }
  }
  return undefined
}

export function stdContractMemberCompletionKind(
  member: StdMember,
): number {
  if (member.kind === 'method') {
    return 2
  }
  if (member.kind === 'property') {
    return 5
  }
  return 4
}

export function stdContractMemberDetail(
  contract: StdTypeContract,
  member: StdMember,
  isStatic: boolean,
): string {
  if (member.kind === 'method') {
    return `${isStatic ? 'static ' : ''}method ${contract.name}.${member.signature}`
  }
  if (member.kind === 'property') {
    return `${member.readonly ? 'readonly ' : ''}property ${contract.name}.${member.signature}`
  }
  return `constructor ${contract.name}.${member.signature}`
}

export function stdContractMemberCompletions(
  contract: StdTypeContract,
  isStatic: boolean,
  prefix: string,
): StdCompletion[] {
  const completions: StdCompletion[] = []
  const seen = new Set<string>()
  for (const owner of stdContractAncestors(contract)) {
    for (const member of owner.members) {
      if (
        member.isStatic !== isStatic
        || member.visibility !== 'public'
        || member.kind === 'constructor'
        || !member.name.startsWith(prefix)
        || seen.has(member.name)
      ) {
        continue
      }
      seen.add(member.name)
      completions.push({
        label: member.name,
        kind: stdContractMemberCompletionKind(member),
        detail: stdContractMemberDetail(owner, member, isStatic),
      })
    }
  }
  return completions.sort((left, right) =>
    compareText(left.label, right.label),
  )
}

export function stdContractMemberHoverMarkdown(
  contract: StdTypeContract,
  member: StdMember,
  isStatic: boolean,
): string {
  const classification = member.kind === 'method'
    ? `${isStatic ? 'static ' : ''}method`
    : member.kind
  return `\`\`\`tsp\n(${classification}) ${contract.name}.${member.signature}\n\`\`\``
}

function typeExport(
  name: string,
  required?: number,
  total?: number,
): StdExport {
  return {
    name,
    kind: 'type',
    typeParameters: typeParameters(required, total),
  }
}

function valueExport(name: string): StdExport {
  return { name, kind: 'value' }
}

function namespaceExport(name: string): StdExport {
  return { name, kind: 'value', namespace: true }
}

function builtinMacroExport(name: string): StdExport {
  return { name, kind: 'builtin-macro' }
}

function typeAndValue(name: string): StdExport {
  return { name, kind: 'type-and-value' }
}

function enumExport(
  name: string,
  required: number,
  total: number,
  enumMembers: readonly StdEnumMember[],
): StdExport {
  return {
    name,
    kind: 'type-and-value',
    typeParameters: typeParameters(required, total),
    enumMembers,
  }
}

function classExport(
  name: string,
  required?: number,
  total?: number,
): StdExport {
  return {
    name,
    kind: 'type-and-value',
    constructible: true,
    typeParameters: typeParameters(required, total),
  }
}

function typeParameters(
  required?: number,
  total?: number,
): readonly [number, number] {
  return [required ?? 0, total ?? 0]
}

function constantNumberMember(name: string, value: number): StdEnumMember {
  return { name, kind: 'constant', value }
}

function constantStringMember(name: string, value: string): StdEnumMember {
  return { name, kind: 'constant', value }
}

function taggedMember(
  name: string,
  fields: readonly StdEnumField[],
): StdEnumMember {
  return { name, kind: 'tagged', fields }
}

function method(
  name: string,
  signature: string,
  parameters: readonly string[],
  returnType: string,
): StdMember {
  return member(name, 'method', false, signature, parameters, returnType)
}

function staticMethod(
  name: string,
  signature: string,
  parameters: readonly string[],
  returnType: string,
): StdMember {
  return member(name, 'method', true, signature, parameters, returnType)
}

function readonlyProperty(
  name: string,
  signature: string,
  returnType: string,
): StdMember {
  return {
    ...member(name, 'property', false, signature, [], returnType),
    readonly: true,
  }
}

function constructorMember(
  signature: string,
  parameters: readonly string[],
): StdMember {
  return {
    ...member('constructor', 'constructor', false, signature, parameters),
    kind: 'constructor',
    returnType: undefined,
  }
}

function member(
  name: string,
  kind: StdMemberKind,
  isStatic: boolean,
  signature: string,
  parameters: readonly string[],
  returnType?: string,
): StdMember {
  return {
    name,
    kind,
    isStatic,
    visibility: 'public',
    signature,
    parameters,
    returnType,
    readonly: false,
  }
}

function operatorContract(
  name: string,
  methodName: string,
  typeParameters: readonly string[],
): StdTypeContract {
  return {
    specifier: 'std/operator',
    name,
    typeParameters,
    bases: [],
    members: [
      method(
        methodName,
        `${methodName}(operand: Operand): Output`,
        ['operand: Operand'],
        'Output',
      ),
    ],
  }
}

function unaryOperatorContract(
  name: string,
  methodName: string,
  typeParameter?: string,
): StdTypeContract {
  return {
    specifier: 'std/operator',
    name,
    typeParameters: typeParameter ? [typeParameter] : [],
    bases: [],
    members: [
      method(
        methodName,
        `${methodName}(): ${methodName === 'not' ? 'Boolean' : 'Output'}`,
        [],
        methodName === 'not' ? 'Boolean' : 'Output',
      ),
    ],
  }
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}
