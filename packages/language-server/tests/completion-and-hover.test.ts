import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vite-plus/test'
import { afterText, LspSession, positionOf } from './lsp-harness'

const AST = 'std/ast'
const TYPE_MEMBERS = [
  'Class',
  'Enum',
  'Function',
  'Interface',
  'Intersection',
  'Keyword',
  'Literal',
  'Member',
  'Tuple',
  'TypeParameter',
  'Union',
]

describe('completion namespaces', () => {
  it('completes namespace exports in value position and instance members on instances', async () => {
    const session = new LspSession()
    await session.initialize()
    const valueUri = 'file:///value-namespace.tsp'
    const instanceUri = 'file:///instance.tsp'
    const readonlyUri = 'file:///readonly-instance.tsp'
    const typeUri = 'file:///type-namespace.tsp'
    const valueSource = [
      `import { Identifier } from "${AST}"`,
      'const id = Identifier.',
    ].join('\n')
    const instanceSource = [
      `import { Identifier } from "${AST}"`,
      'const id: Identifier = Identifier.create("test")',
      'id.',
    ].join('\n')
    const readonlySource = [
      `import { ReadonlyIdentifier } from "${AST}"`,
      'function read(node: ReadonlyIdentifier) {',
      '  node.',
      '}',
    ].join('\n')
    const typeSource = [
      `import { Type } from "${AST}"`,
      'type Alias = Type.',
    ].join('\n')
    session.open(valueUri, valueSource)
    session.open(instanceUri, instanceSource)
    session.open(readonlyUri, readonlySource)
    session.open(typeUri, typeSource)

    const valueLabels = (await session.completion(
      valueUri,
      afterText(valueSource, 'Identifier.', 0),
    )).map(item => item.label)
    expect(valueLabels).toContain('create')
    for (const member of [
      'clone',
      'getName',
      'getSourcePosition',
      'setName',
      'toString',
    ]) {
      expect(valueLabels).not.toContain(member)
    }

    const instanceLabels = (await session.completion(
      instanceUri,
      afterText(instanceSource, 'id.', 0),
    )).map(item => item.label)
    for (const member of [
      'clone',
      'getName',
      'getSourcePosition',
      'setName',
      'toString',
    ]) {
      expect(instanceLabels).toContain(member)
    }
    expect(instanceLabels).not.toContain('create')

    const readonlyLabels = (await session.completion(
      readonlyUri,
      afterText(readonlySource, 'node.', 0),
    )).map(item => item.label)
    expect(readonlyLabels).toContain('getName')
    expect(readonlyLabels).toContain('toString')
    expect(readonlyLabels).not.toContain('setName')
    expect(readonlyLabels).not.toContain('create')

    const typeLabels = (await session.completion(
      typeUri,
      afterText(typeSource, 'Type.', 0),
    )).map(item => item.label)
    for (const member of TYPE_MEMBERS) {
      expect(typeLabels).toContain(member)
    }
    expect(typeLabels).not.toContain('create')

    await session.close()
  })

  it('completes namespace members for every merged standard library namespace', async () => {
    const session = new LspSession()
    await session.initialize()
    const cases: Array<[string, string, string, string[]]> = [
      ['diagnostic', 'std/ast', 'Diagnostic', ['create']],
      ['call-expression', 'std/ast', 'CallExpression', ['create']],
      ['console', 'std/process', 'Console', ['log']],
      ['math', 'std/utils', 'Math', ['sqrt', 'floor', 'pow']],
      ['json', 'std/utils', 'JSON', ['parse', 'stringify']],
    ]
    for (const [name, specifier, owner, expected] of cases) {
      const uri = `file:///${name}.tsp`
      const source = [
        `import { ${owner} } from "${specifier}"`,
        `${owner}.`,
      ].join('\n')
      session.open(uri, source)
      const labels = (await session.completion(
        uri,
        afterText(source, `${owner}.`, 0),
      )).map(item => item.label)
      for (const label of expected) {
        expect(labels, name).toContain(label)
      }
      expect(labels, name).not.toContain('getName')
    }
    await session.close()
  })

  it('completes static members, imports, module paths, annotations and locals', async () => {
    const session = new LspSession()
    await session.initialize()
    const staticUri = 'file:///static.tsp'
    const staticSource = 'Int.'
    session.open(staticUri, staticSource)
    const staticLabels = (await session.completion(
      staticUri,
      afterText(staticSource, 'Int.', 0),
    )).map(item => item.label)
    expect(staticLabels).toContain('getMinValue')
    expect(staticLabels).toContain('getMaxValue')
    expect(staticLabels).toContain('parse')

    const importUri = 'file:///imports.tsp'
    const importSource = 'import { Identif } from "std/ast"'
    session.open(importUri, importSource)
    const importLabels = (await session.completion(
      importUri,
      afterText(importSource, 'Identif', 0),
    )).map(item => item.label)
    expect(importLabels).toContain('Identifier')

    const typesImportUri = 'file:///types-import.tsp'
    const typesImportSource = 'import { Option } from "std/types"'
    session.open(typesImportUri, typesImportSource)
    const typesImportLabels = (await session.completion(
      typesImportUri,
      afterText(typesImportSource, 'Option', 0),
    )).map(item => item.label)
    expect(typesImportLabels).toContain('Optional')

    const moduleUri = 'file:///module-path.tsp'
    const moduleSource = 'import { } from "std/"'
    session.open(moduleUri, moduleSource)
    const moduleLabels = (await session.completion(
      moduleUri,
      afterText(moduleSource, '"std/', 0),
    )).map(item => item.label)
    expect(moduleLabels).toContain('std/ast')
    expect(moduleLabels).toContain('std/types')

    const annotationUri = 'file:///annotations.tsp'
    const annotationSource = '@Tar'
    session.open(annotationUri, annotationSource)
    const annotationLabels = (await session.completion(
      annotationUri,
      afterText(annotationSource, '@Tar', 0),
    )).map(item => item.label)
    expect(annotationLabels).toContain('Target')

    const localUri = 'file:///locals.tsp'
    const localSource = [
      'function greet(name: String) {',
      '  const greeting = "hi"',
      '  gre',
    ].join('\n')
    session.open(localUri, localSource)
    const localLabels = (await session.completion(
      localUri,
      afterText(localSource, 'gre', 2),
    )).map(item => item.label)
    expect(localLabels).toContain('greeting')
    expect(localLabels).toContain('greet')

    await session.close()
  })
})

describe('typescript style hover', () => {
  it('separates value and type positions and renders declarations as tsp code blocks', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///hover.tsp'
    const source = [
      `import { Identifier } from "${AST}"`,
      'const id = Identifier.create("test")',
      'type Alias = Identifier',
      'const other: Identifier = id',
    ].join('\n')
    session.open(uri, source)

    const valueHover = await session.hover(
      uri,
      positionOf(source, 'Identifier', 1),
    )
    expect(valueHover).toContain('```tsp\nnamespace Identifier\n```')
    expect(valueHover).not.toContain('interface Identifier')
    expect(valueHover).not.toContain('standard type and value export')
    expect(valueHover).not.toContain('standard type export')
    expect(valueHover).not.toContain('standard value export')
    expect(
      valueHover?.match(/Factory for identifier expression nodes\./g)?.length,
    ).toBe(1)

    const typeHover = await session.hover(
      uri,
      positionOf(source, 'Identifier', 2),
    )
    expect(typeHover).toContain('```tsp\ninterface Identifier\n```')
    expect(typeHover).not.toContain('namespace Identifier')

    const annotationHover = await session.hover(
      uri,
      positionOf(source, 'Identifier', 3),
    )
    expect(annotationHover).toContain('```tsp\ninterface Identifier\n```')

    const importHover = await session.hover(
      uri,
      positionOf(source, 'Identifier', 0),
    )
    expect(importHover).toContain('(alias) interface Identifier')
    expect(importHover).toContain('(alias) namespace Identifier')
    expect(importHover).not.toContain('standard type and value export')

    const memberHover = await session.hover(
      uri,
      positionOf(source, 'create', 0),
    )
    expect(memberHover).toContain(
      '```tsp\nfunction Identifier.create(name: String, unique?: Boolean): Identifier\n```',
    )
    expect(
      memberHover?.match(/Creates an identifier node\./g)?.length,
    ).toBe(1)
    expect(memberHover).not.toContain('standard type and value export')

    await session.close()
  })
})

describe('typescript style goto definition', () => {
  it('jumps to the namespace in value position and to the interface in type position', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///definition.tsp'
    const source = [
      `import { Identifier } from "${AST}"`,
      'const id = Identifier.create("test")',
      'type Alias = Identifier',
      'const other: Identifier = id',
    ].join('\n')
    session.open(uri, source)

    const stdlibPath = path.resolve(__dirname, '../../../stdlib/std/ast.d.tsp')
    const stdlib = fs.readFileSync(stdlibPath, 'utf8').split('\n')

    const valueTarget = await session.definition(
      uri,
      positionOf(source, 'Identifier', 1),
    )
    const valueLine = stdlib[(valueTarget as any).range.start.line]
    expect(valueLine).toContain('export namespace Identifier')

    for (const occurrence of [2, 3]) {
      const typeTarget = await session.definition(
        uri,
        positionOf(source, 'Identifier', occurrence),
      )
      const typeLine = stdlib[(typeTarget as any).range.start.line]
      expect(typeLine).toContain('export interface Identifier')
    }

    await session.close()
  })
})

describe('numeric and regexp prelude members', () => {
  it('completes, hovers and jumps through Int, Float and RegExp declarations', async () => {
    const session = new LspSession()
    await session.initialize()
    const completionUri = 'file:///numeric-prelude-completion.tsp'
    const completionSource = [
      'const integer: Int = 1',
      'const floating: Float = 1.25',
      'const expression: RegExp = null as RegExp',
      'Int.',
      'Float.',
      'RegExp.',
      'type Match = RegExp.',
      'integer.',
      'floating.',
      'expression.',
      'const minimum = Int.getMinValue()',
      'const fixed = floating.toFixed(2)',
    ].join('\n')
    session.open(completionUri, completionSource)

    const staticCases = [
      ['Int.', ['getMinValue', 'getMaxValue', 'parse']],
      ['Float.', ['getEpsilon', 'getNaN', 'parse']],
      ['RegExp.', ['parse', 'escape']],
      ['type Match = RegExp.', ['Match']],
    ] as const
    for (const [receiver, expected] of staticCases) {
      const labels = (await session.completion(
        completionUri,
        afterText(completionSource, receiver),
      )).map(item => item.label)
      for (const member of expected) {
        expect(labels, receiver).toContain(member)
      }
    }

    const instanceCases = [
      ['integer.', ['toFloat', 'toInt32', 'toString']],
      ['floating.', ['isFinite', 'toFixed', 'toInt']],
      ['expression.', ['exec', 'test', 'source']],
    ] as const
    for (const [receiver, expected] of instanceCases) {
      const labels = (await session.completion(
        completionUri,
        afterText(completionSource, receiver),
      )).map(item => item.label)
      for (const member of expected) {
        expect(labels, receiver).toContain(member)
      }
    }

    const referenceUri = 'file:///numeric-prelude-reference.tsp'
    const referenceSource = [
      'const integer: Int = 1',
      'const floating: Float = 1.25',
      'const expression: RegExp = null as RegExp',
      'const minimum = Int.getMinValue()',
      'const fixed = floating.toFixed(2)',
      'const escaped = RegExp.escape("x")',
    ].join('\n')
    session.open(referenceUri, referenceSource)

    const hover = await session.hover(
      referenceUri,
      positionOf(referenceSource, 'getMinValue'),
    )
    expect(hover).toContain('static getMinValue(): Int')
    expect(hover).toContain('```tsp')

    const definition = await session.definition(
      referenceUri,
      positionOf(referenceSource, 'toFixed'),
    )
    const stdlib = fs.readFileSync(
      path.resolve(__dirname, '../../../stdlib/std/index.d.tsp'),
      'utf8',
    )
    const line = stdlib.split('\n')[(definition as any).range.start.line]
    expect(line).toContain('toFixed')
    expect(line).toContain('Int')

    await session.close()
  })
})
