import fs from 'node:fs'
import path from 'node:path'
import { analyze } from 'tsp-native'
import { describe, expect, it } from 'vite-plus/test'
import {
  completions,
  stdContractMemberReferenceAtWord,
  wordAt,
} from '../src/analysis'
import {
  STD_MEMBER_CONTRACTS,
  stdAstTypeContract,
  stdContractMember,
  stdContractMemberHoverMarkdown,
  stdEnumMembers,
  stdExport,
  stdExportSemanticTokenType,
  stdTypeContract,
  usesStdMemberDeclarations,
} from '../src/stdlib'

const RUST_SOURCE = fs.readFileSync(
  path.resolve(__dirname, '../../../crates/tsp-core/src/stdlib.rs'),
  'utf8',
)

const CONTRACT_CONSTANTS: Readonly<Record<string, string>> = {
  Array: 'ARRAY_CONTRACT',
  Map: 'MAP_CONTRACT',
  Set: 'SET_CONTRACT',
  WeakRef: 'WEAK_REF_CONTRACT',
  SuppressedError: 'SUPPRESSED_ERROR_CONTRACT',
  AbortSignal: 'ABORT_SIGNAL_CONTRACT',
  AbortController: 'ABORT_CONTROLLER_CONTRACT',
  Promise: 'PROMISE_CONTRACT',
  Iterator: 'ITERATOR_CONTRACT',
  Iterable: 'ITERABLE_CONTRACT',
  Generator: 'GENERATOR_CONTRACT',
  Disposable: 'DISPOSABLE_CONTRACT',
  Hashable: 'HASHABLE_CONTRACT',
  Cloneable: 'CLONEABLE_CONTRACT',
  Constructor: 'CONSTRUCTOR_CONTRACT',
  Addition: 'ADDITION_CONTRACT',
  Subtraction: 'SUBTRACTION_CONTRACT',
  Multiplication: 'MULTIPLICATION_CONTRACT',
  Division: 'DIVISION_CONTRACT',
  Remainder: 'REMAINDER_CONTRACT',
  Exponentiation: 'EXPONENTIATION_CONTRACT',
  BitwiseAnd: 'BITWISE_AND_CONTRACT',
  BitwiseOr: 'BITWISE_OR_CONTRACT',
  BitwiseXor: 'BITWISE_XOR_CONTRACT',
  LeftShift: 'LEFT_SHIFT_CONTRACT',
  RightShift: 'RIGHT_SHIFT_CONTRACT',
  UnsignedRightShift: 'UNSIGNED_RIGHT_SHIFT_CONTRACT',
  Positive: 'POSITIVE_CONTRACT',
  Negation: 'NEGATION_CONTRACT',
  LogicalNot: 'LOGICAL_NOT_CONTRACT',
  BitwiseNot: 'BITWISE_NOT_CONTRACT',
  Equatable: 'EQUATABLE_CONTRACT',
  Comparable: 'COMPARABLE_CONTRACT',
  IndexReadable: 'INDEX_READABLE_CONTRACT',
  IndexWritable: 'INDEX_WRITABLE_CONTRACT',
}

describe('standard library member contracts', () => {
  it('completes implicit classes from the standard declarations in the analysis API', () => {
    expect(completions(undefined, 'Str', 3)).toContainEqual({
      label: 'String',
      kind: 7,
      detail: 'class String',
    })

    const source = 'const String = 1;\nStr'
    const matches = completions(analyze(source), source, source.length)
      .filter(completion => completion.label === 'String')
    expect(matches).toHaveLength(1)
    expect(matches[0]?.detail).not.toBe('class String')
  })

  it('mirrors the Rust contracts that are not read from declarations', () => {
    const rustNames = rustContractConstantNames()
      .map(constant => rustContract(constant).name)
      .filter(name => !usesStdMemberDeclarations(name))
    expect(rustNames).toHaveLength(new Set(rustNames).size)
    expect(new Set(rustNames)).toEqual(
      new Set(STD_MEMBER_CONTRACTS.map(contract => contract.name)),
    )
  })

  it('keeps every TypeScript contract mirrored by the Rust table', () => {
    expect(STD_MEMBER_CONTRACTS).toHaveLength(
      Object.keys(CONTRACT_CONSTANTS).length,
    )
    expect(new Set(STD_MEMBER_CONTRACTS.map(contract => contract.name)).size)
      .toBe(STD_MEMBER_CONTRACTS.length)

    for (const contract of STD_MEMBER_CONTRACTS) {
      const constant = CONTRACT_CONSTANTS[contract.name]
      expect(constant, `missing Rust constant mapping for ${contract.name}`)
        .toBeDefined()
      expect(
        rustContract(constant!),
        `${contract.name} member table differs between Rust and TypeScript`,
      ).toEqual({
        specifier: contract.specifier,
        name: contract.name,
        typeParameters: [...contract.typeParameters],
        ...(contract.indexRead === undefined
          ? {}
          : { indexRead: contract.indexRead }),
        bases: [...contract.bases],
        members: contract.members.map(member => canonicalMember({
          name: member.name,
          kind: member.kind,
          isStatic: member.isStatic,
          visibility: member.visibility,
          signature: member.signature,
          parameters: member.parameters,
          returnType: member.returnType,
          readonly: member.readonly,
        })),
      })
    }
  })

  it('contains the confirmed v0.1.57 member signatures', () => {
    expect(contract('Array').members.filter(member => member.isStatic)).toEqual([])
    expect(stdContractMember(contract('Array'), 'at', false)?.member.signature)
      .toBe('at(index: Number): Optional<T>')
    expect(stdTypeContract('Array')?.indexRead).toBe('T')
    expect(contract('Array').bases).toEqual([
      'IndexReadable',
      'IndexWritable',
    ])
    expect(
      stdContractMember(contract('Array'), 'length', false)?.member.readonly,
    ).toBe(true)
    expect(stdContractMember(contract('WeakRef'), 'constructor', false)?.member.parameters)
      .toEqual(['target: T'])
    expect(stdContractMember(contract('WeakRef'), 'deref', false)?.member.signature)
      .toBe('deref(): Optional<T>')

    const suppressed = contract('SuppressedError')
    expect(suppressed.typeParameters).toEqual([
      'E extends Error = Error',
      'S extends Error = Error',
    ])
    expect(stdContractMember(suppressed, 'error', false)?.member.readonly)
      .toBe(true)
    expect(stdContractMember(suppressed, 'suppressed', false)?.member.readonly)
      .toBe(true)
  })

  it('models MacroContext and standard-library token identities', () => {
    expect(stdAstTypeContract('MacroContext')).toMatchObject({
      specifier: 'std/ast',
      name: 'MacroContext',
    })
    expect(stdContractMember(contract('MacroContext'), 'getTypeChecker', false)?.member.signature)
      .toBe('getTypeChecker(): TypeChecker')
    expect(stdContractMember(contract('MacroContext'), 'getSourceFile', false)?.member.signature)
      .toBe('getSourceFile(): SourceFile')
    expect(stdContractMember(contract('MacroContext'), 'report', false)?.member.signature)
      .toBe('report(diagnostic: Diagnostic): void')

    expect(stdAstTypeContract('TypeChecker')).toMatchObject({
      specifier: 'std/ast',
      name: 'TypeChecker',
    })
    expect(stdContractMember(contract('TypeChecker'), 'getTypeOf', false)?.member.signature)
      .toBe('getTypeOf(value: unknown): Type')
    expect(stdContractMember(contract('TypeChecker'), 'getTypeOfName', false)?.member.signature)
      .toBe('getTypeOfName(name: String): Type')

    expect(stdExportSemanticTokenType('std/async', 'Promise')).toBe('class')
    expect(stdExportSemanticTokenType('std/collections', 'Array')).toBe('class')
    expect(stdExportSemanticTokenType('std', 'Platform')).toBe('macro')
    expect(stdExport('std', 'Intersection')).toMatchObject({
      kind: 'type-and-value',
      typeParameters: [2, 2],
    })
    expect(stdExportSemanticTokenType('std', 'Intersection')).toBe('interface')
    expect(stdExportSemanticTokenType('std/ast', 'MacroContext')).toBe(
      'interface',
    )
    expect(stdExportSemanticTokenType('std/ast', 'SyntaxKind')).toBe('interface')
    expect(stdExportSemanticTokenType('std/ast', 'Type')).toBe('interface')
    expect(stdExportSemanticTokenType('std', 'AnnotationTarget')).toBe('enum')
    expect(stdExportSemanticTokenType('std', 'RetentionPolicy')).toBe('enum')
    expect(stdEnumMembers('std', 'RetentionPolicy')).toEqual([
      { name: 'Source', kind: 'constant', value: 'source' },
      { name: 'Binary', kind: 'constant', value: 'binary' },
      { name: 'Runtime', kind: 'constant', value: 'runtime' },
    ])
    expect(stdExportSemanticTokenType('std', 'AnnotationRetention')).toBe('enum')
    expect(stdEnumMembers('std', 'AnnotationRetention')).toEqual([
      { name: 'Source', kind: 'constant', value: 'source' },
      { name: 'Binary', kind: 'constant', value: 'binary' },
      { name: 'Runtime', kind: 'constant', value: 'runtime' },
    ])
  })

  it('models Promise errors and settled results without removed syntax', () => {
    const promise = contract('Promise')
    expect(promise.specifier).toBe('std/async')
    expect(promise.typeParameters).toContain('E extends Error = never')
    for (const name of ['resolve', 'reject', 'all', 'allSettled', 'any', 'race']) {
      const member = stdContractMember(promise, name, true)?.member
      expect(member, `missing Promise.${name}`).toBeDefined()
      expect(member?.signature).toContain('E extends Error = never')
      expect(member?.signature).not.toContain(' | ')
    }
    expect(stdContractMember(promise, 'allSettled', true)?.member.returnType)
      .toBe('Promise<Array<PromiseSettledResult<T, E>>, never>')
    for (const name of ['then', 'catch', 'finally']) {
      expect(stdContractMember(promise, name, false)?.member.name).toBe(name)
    }
    expect(stdContractMember(promise, 'then', false)?.member.returnType)
      .toBe('Promise<U, Union<E, F>>')
    expect(stdContractMember(promise, 'catch', false)?.member.returnType)
      .toBe('Promise<U, F>')
    expect(stdContractMember(promise, 'finally', false)?.member.returnType)
      .toBe('Promise<T, Union<E, F>>')

    const settled = stdExport('std/async', 'PromiseSettledResult')
    expect(settled).toMatchObject({
      kind: 'type-and-value',
    })
    expect(stdEnumMembers('std/async', 'PromiseSettledResult')).toEqual([
      {
        name: 'Fulfilled',
        kind: 'tagged',
        fields: [{ name: 'value', typeName: 'T' }],
      },
      {
        name: 'Rejected',
        kind: 'tagged',
        fields: [{ name: 'reason', typeName: 'E' }],
      },
    ])
  })

  it('covers iteration, disposal, hashing, cloning, and operator protocols', () => {
    expect(stdContractMember(contract('Iterator'), 'next', false))
      .toBeDefined()
    expect(stdContractMember(contract('Iterable'), 'iterator', false))
      .toBeDefined()
    expect(contract('Generator').typeParameters).toEqual(
      contract('Iterator').typeParameters,
    )
    expect(contract('Generator').members.map(member => member.name)).toEqual([
      'dispose',
    ])
    expect(stdContractMember(contract('Generator'), 'next', false)?.contract.name)
      .toBe('Iterator')
    expect(stdContractMember(contract('Generator'), 'iterator', false)?.contract.name)
      .toBe('Iterable')
    expect(stdContractMember(contract('Generator'), 'dispose', false)?.member.signature)
      .toBe('dispose(): void')
    expect(stdContractMember(contract('Disposable'), 'dispose', false)?.member.signature)
      .toBe('dispose(): R')
    expect(stdContractMember(contract('Hashable'), 'hashCode', false)?.member.signature)
      .toBe('hashCode(): Number')
    expect(stdContractMember(contract('Hashable'), 'equals', false)?.contract.name)
      .toBe('Equatable')
    expect(stdContractMember(contract('Cloneable'), 'clone', false)?.member.signature)
      .toBe('clone(): Output')

    const operatorMembers = [
      ['Addition', 'add'],
      ['Subtraction', 'subtract'],
      ['Multiplication', 'multiply'],
      ['Division', 'divide'],
      ['Remainder', 'remainder'],
      ['Exponentiation', 'exponentiate'],
      ['BitwiseAnd', 'bitwiseAnd'],
      ['BitwiseOr', 'bitwiseOr'],
      ['BitwiseXor', 'bitwiseXor'],
      ['LeftShift', 'leftShift'],
      ['RightShift', 'rightShift'],
      ['UnsignedRightShift', 'unsignedRightShift'],
      ['Positive', 'positive'],
      ['Negation', 'negate'],
      ['LogicalNot', 'not'],
      ['BitwiseNot', 'bitwiseNot'],
      ['Equatable', 'equals'],
      ['Comparable', 'compareTo'],
      ['IndexReadable', 'get'],
      ['IndexWritable', 'set'],
    ] as const
    for (const [owner, memberName] of operatorMembers) {
      expect(contract(owner).specifier).toBe('std/operator')
      expect(stdExportSemanticTokenType('std/operator', owner)).toBe('interface')
      expect(stdExport('std', owner)).toBeUndefined()
      expect(
        stdContractMember(contract(owner), memberName, false),
        `missing ${owner}.${memberName}`,
      ).toBeDefined()
    }
  })

  it('keeps AbortSignal aligned and excludes removed helpers', () => {
    const signal = contract('AbortSignal')
    expect(stdContractMember(signal, 'aborted', false)?.member.signature)
      .toBe('readonly aborted: Boolean')
    expect(stdContractMember(signal, 'reason', false)?.member.signature)
      .toBe('readonly reason: Optional<Error>')
    expect(stdContractMember(signal, 'throwIfAborted', false)).toBeUndefined()
    const controller = contract('AbortController')
    expect(controller.bases).toEqual(['Disposable'])
    expect(stdContractMember(controller, 'signal', false)?.member.signature)
      .toBe('readonly signal: AbortSignal')
    expect(stdContractMember(controller, 'abort', false)?.member.signature)
      .toBe('abort(reason?: Error): void')
    expect(stdContractMember(controller, 'dispose', false)?.member.signature)
      .toBe('dispose(): void')
  })

  it('assigns required contracts to their standard modules', () => {
    const expected = [
      ['Array', 'std/collections'],
      ['Map', 'std/collections'],
      ['Set', 'std/collections'],
      ['WeakRef', 'std'],
      ['SuppressedError', 'std'],
      ['AbortSignal', 'std/async'],
      ['AbortController', 'std/async'],
      ['Promise', 'std/async'],
      ['Iterator', 'std/collections'],
      ['Iterable', 'std/collections'],
      ['Generator', 'std/collections'],
      ['Disposable', 'std'],
      ['Hashable', 'std'],
      ['Cloneable', 'std'],
    ] as const
    for (const [name, specifier] of expected) {
      expect(contract(name).specifier, `${name} module ownership`).toBe(specifier)
      expect(stdExport(specifier, name), `${name} export`).toBeDefined()
    }
    expect(stdExport('std/async', 'PromiseSettledResult')).toBeDefined()
  })

  it('keeps confirmed error and object constraints', () => {
    expect(contract('Promise').typeParameters)
      .toContain('E extends Error = never')
    expect(contract('SuppressedError').typeParameters).toEqual([
      'E extends Error = Error',
      'S extends Error = Error',
    ])
    expect(contract('Disposable').typeParameters).toEqual([
      'R extends Awaitable<void, Error> = Awaitable<void, Error>',
    ])
    expect(contract('WeakRef').typeParameters)
      .toEqual(['T extends Object'])
    for (const value of STD_MEMBER_CONTRACTS.flatMap(contract => [
      contract.specifier,
      contract.name,
      ...contract.typeParameters,
      ...(contract.indexRead === undefined ? [] : [contract.indexRead]),
      ...contract.bases,
      ...contract.members.flatMap(member => [
        member.name,
        member.signature,
        ...member.parameters,
        ...(member.returnType === undefined ? [] : [member.returnType]),
      ]),
    ])) {
      expect(value).not.toContain(' | ')
    }
    for (const value of STD_MEMBER_CONTRACTS) {
      for (const member of value.members) {
        expect(member.visibility).toBe('public')
      }
    }
  })

  it('requires the matching standard module identity', () => {
    const labelsAt = (source: string, receiver: string): string[] => {
      const analysis = analyze(source)
      const marker = `${receiver}.`
      const offset = source.lastIndexOf(marker) + marker.length
      return completions(analysis, source, offset).map(completion => completion.label)
    }

    expect(labelsAt([
      'import { Array as List } from "std/collections";',
      'const values: List<Number> = [];',
      'values.at',
      '',
    ].join('\n'), 'values')).toContain('at')

    expect(labelsAt([
      'import * as std from "std/collections";',
      'const values: std.Array<Number> = [];',
      'values.at',
      '',
    ].join('\n'), 'values')).toContain('at')

    expect(labelsAt([
      'import { Array } from "std";',
      'const values: Array<Number> = [];',
      'values.at',
      '',
    ].join('\n'), 'values')).not.toContain('at')

    expect(labelsAt([
      'const pending: Promise<Number> = null as Promise<Number>;',
      'pending.then',
      '',
    ].join('\n'), 'pending')).not.toContain('then')

    const source = [
      'import { Promise } from "std/async";',
      'const pending: Promise<Number> = Promise.resolve(1);',
      'pending.then',
      '',
    ].join('\n')
    const analysis = analyze(source)
    const offset = source.lastIndexOf('pending.then') + 'pending.'.length
    const word = wordAt(analysis, offset + 1)
    expect(word).toBeDefined()
    expect(
      word
        ? stdContractMemberReferenceAtWord(analysis, word)?.contract.name
        : undefined,
    ).toBe('Promise')
  })

  it('drives standard receiver completions and hover references', () => {
    const source = [
      'import { Array } from "std/collections";',
      'import { Generator } from "std/collections";',
      'import { AbortSignal, Promise } from "std/async";',
      'import { Cloneable, Disposable, Hashable, SuppressedError, WeakRef } from "std";',
      'const values: Array<Number> = [];',
      'const pending: Promise<Number> = Promise.resolve(1);',
      'const weak: WeakRef<Resource> = new WeakRef(resource);',
      'const signal: AbortSignal = controller.signal;',
      'const generator: Generator<Number> = createGenerator();',
      'const resource: Disposable = acquire();',
      'const hashable: Hashable = key;',
      'const cloneable: Cloneable = value;',
      'const error: SuppressedError = new SuppressedError(cause, previous);',
      'const selected = [values.at, pending.then];',
      'const deref = weak.deref;',
      'const state = [signal.aborted, signal.reason];',
      'const iteration = [generator.next, generator.iterator, generator.dispose];',
      'const disposals = [resource.dispose];',
      'const hashes = [hashable.hashCode, hashable.equals];',
      'const clones = [cloneable.clone];',
      'const settled = Promise.allSettled;',
      'const failure = [error.error, error.suppressed];',
      '',
    ].join('\n')
    const analysis = analyze(source)
    const labelsAt = (receiver: string): string[] => {
      const marker = `${receiver}.`
      const offset = source.lastIndexOf(marker) + marker.length
      return completions(analysis, source, offset)
        .map(completion => completion.label)
    }

    expect(labelsAt('values')).toEqual(expect.arrayContaining([
      'at',
      'length',
      'iterator',
    ]))
    expect(labelsAt('pending')).toEqual(expect.arrayContaining([
      'then',
      'catch',
      'finally',
    ]))
    expect(labelsAt('weak')).toContain('deref')
    expect(labelsAt('signal')).toEqual(expect.arrayContaining([
      'aborted',
      'reason',
    ]))
    expect(labelsAt('generator')).toEqual(expect.arrayContaining([
      'next',
      'iterator',
      'dispose',
    ]))
    expect(labelsAt('resource')).toContain('dispose')
    expect(labelsAt('hashable')).toEqual(expect.arrayContaining([
      'hashCode',
      'equals',
    ]))
    expect(labelsAt('cloneable')).toContain('clone')
    expect(labelsAt('Promise')).toContain('allSettled')

    for (const [needle, owner, signature] of [
      ['values.at', 'Array', 'at(index: Number): Optional<T>'],
      [
        'pending.then',
        'Promise',
        'then<U = T, F extends Error = never>(onFulfilled?: (value: T) => Awaitable<U, F>, onRejected?: (reason: E) => Awaitable<U, F>): Promise<U, Union<E, F>>',
      ],
      ['weak.deref', 'WeakRef', 'deref(): Optional<T>'],
      ['signal.aborted', 'AbortSignal', 'readonly aborted: Boolean'],
      ['generator.next', 'Iterator', 'next(): Output'],
      [
        'generator.iterator',
        'Iterable',
        'iterator(): Iterator<T, R, Output>',
      ],
      ['generator.dispose', 'Generator', 'dispose(): void'],
      ['resource.dispose', 'Disposable', 'dispose(): R'],
      ['hashable.hashCode', 'Hashable', 'hashCode(): Number'],
      ['cloneable.clone', 'Cloneable', 'clone(): Output'],
      [
        'Promise.allSettled',
        'Promise',
        'allSettled<T, E extends Error = never>(values: Array<Promise<T, E>>): Promise<Array<PromiseSettledResult<T, E>>, never>',
      ],
    ] as const) {
      const offset = source.lastIndexOf(needle)
        + needle.lastIndexOf('.')
        + 1
      const word = wordAt(analysis, offset)
      expect(word, `missing word at ${needle}`).toBeDefined()
      const reference = word
        ? stdContractMemberReferenceAtWord(analysis, word)
        : undefined
      expect(reference?.contract.name).toBe(owner)
      expect(reference?.member.signature).toBe(signature)
      const hover = reference
        ? stdContractMemberHoverMarkdown(
            reference.contract,
            reference.member,
            reference.isStatic,
          )
        : ''
      expect(hover).toContain(`\`${owner}.${signature}\``)
      expect(hover).toContain(`Module: \`${contract(owner).specifier}\``)
    }
  })
})

function contract(name: string) {
  const value = stdTypeContract(name)
  if (!value) {
    throw new Error(`missing standard contract ${name}`)
  }
  return value
}

interface MirroredMember {
  name: string
  kind: string
  isStatic: boolean
  visibility: string
  signature: string
  parameters: readonly string[]
  returnType?: string
  readonly: boolean
}

interface MirroredContract {
  specifier: string
  name: string
  typeParameters: string[]
  indexRead?: string
  bases: string[]
  members: MirroredMember[]
}

function canonicalMember(member: MirroredMember) {
  return {
    name: member.name,
    kind: member.kind,
    isStatic: member.isStatic,
    visibility: member.visibility,
    signature: member.signature,
    parameters: [...member.parameters],
    ...(member.returnType === undefined
      ? {}
      : { returnType: member.returnType }),
    readonly: member.readonly,
  }
}

function rustContract(constantName: string): MirroredContract {
  const body = rustContractBody(constantName)
  const memberSource = rustMemberSource(body)
  const calls = [...memberSource.matchAll(
    /StdMember::(?:method|static_method|property|constructor)\(/g,
  )]
  return {
    specifier: rustStringField(body, 'specifier'),
    name: rustStringField(body, 'name'),
    typeParameters: rustStringArrayField(body, 'type_parameters'),
    ...(body.includes('index_read: Some(')
      ? { indexRead: rustIndexRead(body) }
      : {}),
    bases: rustStringArrayField(body, 'bases'),
    members: calls.map(call =>
      rustMember(call[0], memberSource, call.index!),
    ),
  }
}

function rustContractConstantNames(): string[] {
  const table = /pub const STD_MEMBER_CONTRACTS: &\[StdTypeContract\] = &\[([\s\S]*?)\];/u
    .exec(RUST_SOURCE)?.[1]
  if (table === undefined) {
    throw new Error('missing Rust STD_MEMBER_CONTRACTS')
  }
  return [...table.matchAll(/\b[A-Z][A-Z0-9_]+\b/g)]
    .map(match => match[0])
}

function rustStringField(source: string, field: string): string {
  const captured = new RegExp(`\\b${field}:\\s*"([^"]*)"`, 'u')
    .exec(source)?.[1]
  if (captured === undefined) {
    throw new Error(`missing Rust field ${field}`)
  }
  return captured
}

function rustStringArrayField(source: string, field: string): string[] {
  const array = new RegExp(`\\b${field}:\\s*&\\[((?:\\s*"[^"]*"\\s*,?\\s*)*)\\]`, 'u')
    .exec(source)?.[1]
  if (array === undefined) {
    throw new Error(`missing Rust field ${field}`)
  }
  return rustStrings(array)
}

function rustIndexRead(source: string): string {
  const captured = /index_read:\s*Some\("([^"]*)"\)/u.exec(source)?.[1]
  if (captured === undefined) {
    throw new Error('missing Rust index_read')
  }
  return captured
}

function rustStrings(source: string): string[] {
  return [...source.matchAll(/"(?:[^"\\]|\\.)*"/g)].map(match =>
    JSON.parse(match[0]) as string,
  )
}

function rustMember(
  kind: string,
  source: string,
  start: number,
): MirroredMember {
  const open = source.indexOf('(', start)
  const end = rustBalancedEnd(source, open)
  const call = source.slice(start, end + 1)
  const token = /^StdMember::(method|static_method|property|constructor)/u
    .exec(call)?.[1]
  const arguments_ = /^[^(]*\(([\s\S]*)\)$/u.exec(call)?.[1]
  if (!token || arguments_ === undefined) {
    throw new Error(`unparsed Rust member ${kind}`)
  }

  if (token === 'constructor') {
    const match = /^\s*"([^"]+)",\s*&\[([\s\S]*?)\],?\s*$/u
      .exec(arguments_)
    if (!match) {
      throw new Error(`unparsed Rust constructor ${call}`)
    }
    const overrides = /StdMember\s*\{([^{}]*)\.\.$/u.exec(source.slice(0, start))?.[1] ?? ''
    return canonicalMember({
      name: /\bname:\s*"([^"]+)"/u.exec(overrides)?.[1] ?? 'constructor',
      kind: 'constructor',
      isStatic: false,
      visibility: 'public',
      signature: match[1]!,
      parameters: rustStrings(match[2]!),
      returnType: /\breturn_type:\s*Some\("([^"]+)"\)/u.exec(overrides)?.[1],
      readonly: false,
    })
  }

  if (token === 'property') {
    const match = /^\s*"([^"]+)",\s*"([^"]+)",\s*"([^"]+)",\s*(true|false),?\s*$/u
      .exec(arguments_)
    if (!match) {
      throw new Error(`unparsed Rust property ${call}`)
    }
    return canonicalMember({
      name: match[1]!,
      kind: 'property',
      isStatic: false,
      visibility: 'public',
      signature: match[2]!,
      parameters: [],
      returnType: match[3]!,
      readonly: match[4] === 'true',
    })
  }

  const match = /^\s*"([^"]+)",\s*"([^"]+)",\s*&\[([\s\S]*?)\],\s*"([^"]+)",?\s*$/u
    .exec(arguments_)
  if (!match) {
    throw new Error(`unparsed Rust method ${call}`)
  }
  return canonicalMember({
    name: match[1]!,
    kind: 'method',
    isStatic: token === 'static_method',
    visibility: 'public',
    signature: match[2]!,
    parameters: rustStrings(match[3]!),
    returnType: match[4]!,
    readonly: false,
  })
}

function rustBalancedEnd(source: string, open: number): number {
  let depth = 0
  let quote: string | undefined
  let escaped = false
  for (let index = open; index < source.length; index += 1) {
    const character = source[index]!
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '"') {
      quote = character
    }
    else if (character === '(') {
      depth += 1
    }
    else if (character === ')') {
      depth -= 1
      if (depth === 0) {
        return index
      }
    }
  }
  throw new Error('unclosed Rust member call')
}

function rustContractBody(constantName: string): string {
  const marker = `const ${constantName}: StdTypeContract = StdTypeContract {`
  const start = RUST_SOURCE.indexOf(marker)
  if (start < 0) {
    throw new Error(`missing Rust contract ${constantName}`)
  }
  const open = RUST_SOURCE.indexOf('{', start + marker.indexOf('StdTypeContract'))
  let depth = 0
  let quote: string | undefined
  let escaped = false
  for (let index = open; index < RUST_SOURCE.length; index += 1) {
    const character = RUST_SOURCE[index]!
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '"') {
      quote = character
      continue
    }
    if (character === '{') {
      depth += 1
    }
    else if (character === '}') {
      depth -= 1
      if (depth === 0) {
        return RUST_SOURCE.slice(start, index + 1)
      }
    }
  }
  throw new Error(`unclosed Rust contract ${constantName}`)
}

function rustMemberSource(contractBody: string): string {
  const table = /members:\s*([A-Z][A-Z0-9_]*)\s*,/.exec(contractBody)?.[1]
  if (!table) {
    return contractBody
  }
  const marker = `const ${table}: &[StdMember] = &[`
  const start = RUST_SOURCE.indexOf(marker)
  if (start < 0) {
    throw new Error(`missing Rust member table ${table}`)
  }
  const open = RUST_SOURCE.indexOf('[', start + marker.length - 1)
  let depth = 0
  let quote: string | undefined
  let escaped = false
  for (let index = open; index < RUST_SOURCE.length; index += 1) {
    const character = RUST_SOURCE[index]!
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '"') {
      quote = character
    }
    else if (character === '[') {
      depth += 1
    }
    else if (character === ']') {
      depth -= 1
      if (depth === 0) {
        return RUST_SOURCE.slice(start, index + 1)
      }
    }
  }
  throw new Error(`unclosed Rust member table ${table}`)
}
