import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import url from 'node:url'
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
  it('completes modules after quote triggers and suppresses ordinary string completions', async () => {
    const session = new LspSession()
    await session.initialize()
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-module-completion-'))
    const uri = `file://${path.join(directory, 'main.tsp')}`
    fs.writeFileSync(
      path.join(directory, 'dep.tsp'),
      '/** Local dependency documentation. */\n\nexport const value = 1\n',
    )
    const source = [
      'import xxx from ""',
      'import {} from \'\'',
      'const msg = ""',
    ].join('\n')
    session.open(uri, source)

    const doubleQuoteItems = await session.completion(uri, {
      line: 0,
      character: 'import xxx from "'.length,
    })
    const doubleQuoteLabels = doubleQuoteItems.map(item => item.label)
    expect(doubleQuoteLabels).toContain('std')
    expect(doubleQuoteLabels).toContain('std/process')
    expect(doubleQuoteLabels).toContain('./dep')
    expect(
      doubleQuoteItems.find(item => item.label === './dep')?.documentation?.value,
    ).toContain('Local dependency documentation.')
    expect(
      doubleQuoteItems.find(item => item.label === 'std/process')?.textEdit?.newText,
    ).toBe('std/process')

    const singleQuoteItems = await session.completion(uri, {
      line: 1,
      character: 'import {} from \''.length,
    })
    const singleQuoteLabels = singleQuoteItems.map(item => item.label)
    expect(singleQuoteLabels).toContain('std')
    expect(singleQuoteLabels).toContain('std/process')
    expect(singleQuoteLabels).toContain('./dep')

    const stringItems = await session.completion(uri, {
      line: 2,
      character: 'const msg = "'.length,
    })
    expect(stringItems).toEqual([])

    await session.close()
    fs.rmSync(directory, { recursive: true, force: true })
  })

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
  it('uses quoted module LocationLinks and excludes annotation markers from navigation', async () => {
    const session = new LspSession()
    await session.initialize({
      textDocument: {
        definition: {
          linkSupport: true,
        },
      },
    })
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-definition-links-'))
    const uri = url.pathToFileURL(path.join(directory, 'main.tsp')).href
    const moduleUri = url.pathToFileURL(path.join(directory, 'cli-smoke.tsp')).href
    fs.writeFileSync(path.join(directory, 'cli-smoke.tsp'), 'export const value = 1\n')
    const source = [
      'import \'./cli-smoke\'',
      'macro Test(target: Int) {}',
      '@Test class Foo {}',
    ].join('\n')
    session.open(uri, source)

    const moduleLiteral = '\'./cli-smoke\''
    const moduleStart = positionOf(source, moduleLiteral)
    const moduleRange = {
      start: moduleStart,
      end: { line: moduleStart.line, character: moduleStart.character + moduleLiteral.length },
    }
    for (let character = 0; character < moduleLiteral.length; character += 1) {
      const position = {
        line: moduleStart.line,
        character: moduleStart.character + character,
      }
      const definition = await session.definition(uri, position)
      expect(definition).toEqual([{
        originSelectionRange: moduleRange,
        targetUri: moduleUri,
        targetRange: {
          start: { line: 0, character: 0 },
          end: { line: 0, character: 0 },
        },
        targetSelectionRange: {
          start: { line: 0, character: 0 },
          end: { line: 0, character: 0 },
        },
      }])
      const hover = await session.hoverResult(uri, position)
      expect(hover?.range).toEqual(moduleRange)
    }

    const annotation = '@Test'
    const annotationStart = positionOf(source, annotation)
    expect(await session.definition(uri, annotationStart)).toBeNull()
    expect(await session.hoverResult(uri, annotationStart)).toBeNull()
    expect((await session.request('textDocument/typeDefinition', {
      textDocument: { uri },
      position: annotationStart,
    })).result).toBeNull()

    const namePosition = {
      line: annotationStart.line,
      character: annotationStart.character + 1,
    }
    const nameDefinition = await session.definition(uri, namePosition)
    expect(nameDefinition).toEqual([{
      originSelectionRange: {
        start: { line: 2, character: 1 },
        end: { line: 2, character: 5 },
      },
      targetUri: uri,
      targetRange: {
        start: { line: 1, character: 6 },
        end: { line: 1, character: 10 },
      },
      targetSelectionRange: {
        start: { line: 1, character: 6 },
        end: { line: 1, character: 10 },
      },
    }])
    const nameHover = await session.hoverResult(uri, namePosition)
    expect(nameHover?.contents).toEqual(expect.objectContaining({
      kind: 'markdown',
    }))

    await session.close()
    fs.rmSync(directory, { recursive: true, force: true })
  })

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

describe('classes and chained member expressions', () => {
  it('completes inherited members after chained factory calls and separates static members', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-chain.tsp'
    const source = [
      'class Base {',
      '  baseValue: Int',
      '  baseMethod(): String { return "base" }',
      '}',
      'class Value extends Base {',
      '  value: Int',
      '  next(): Value { return this }',
      '}',
      'class Factory {',
      '  static create(): Value { return new Value() }',
      '}',
      'const value = Factory.create().next()',
      'Factory.create().next().',
      'value.baseMethod()',
    ].join('\n')
    session.open(uri, source)

    const labels = (await session.completion(
      uri,
      afterText(source, 'Factory.create().next().'),
    )).map(item => item.label)
    expect(labels).toEqual(expect.arrayContaining([
      'baseMethod',
      'baseValue',
      'next',
      'value',
    ]))
    expect(labels).not.toContain('create')
    expect(labels).not.toContain('constructor')

    const hover = await session.hover(
      uri,
      positionOf(source, 'baseMethod', 1),
    )
    expect(hover).toContain('baseMethod(): String')

    const definition = await session.definition(
      uri,
      positionOf(source, 'baseMethod', 1),
    )
    expect(definition).toEqual(expect.objectContaining({
      uri,
      range: expect.objectContaining({
        start: expect.objectContaining({ line: 2 }),
      }),
    }))

    const signature = await session.request('textDocument/signatureHelp', {
      textDocument: { uri },
      position: afterText(source, 'Factory.create('),
    })
    expect(signature.result?.signatures?.[0]?.label).toContain('create(): Value')

    await session.close()
  })

  it('completes members after chains rooted at this', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-this-chain.tsp'
    const source = [
      'class Nested {',
      '  next(): Nested { return this }',
      '  visible(): String { return "visible" }',
      '}',
      'class Chain {',
      '  field: Nested = new Nested()',
      '  next(): Chain { return this }',
      '  visible(): String { return "visible" }',
      '  read(): String { return this.next(). }',
      '  readField(): String { return this.field.next(). }',
      '}',
    ].join('\n')
    session.open(uri, source)

    for (const marker of ['this.next().', 'this.field.next().']) {
      const labels = (await session.completion(
        uri,
        afterText(source, marker),
      )).map(item => item.label)
      expect(labels).toEqual(expect.arrayContaining(['next', 'visible']))
      expect(labels).not.toContain('constructor')
    }

    await session.close()
  })

  it('completes instance members after a class static parse factory', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-parse-chain.tsp'
    const source = [
      'class MyInt extends Int {',
      '  private constructor() {}',
      '  static parse(value: String): MyInt { return MyInt.parse(value) as MyInt }',
      '}',
      'Console.log(MyInt.parse("1").)',
    ].join('\n')
    session.open(uri, source)

    const labels = (await session.completion(
      uri,
      afterText(source, 'MyInt.parse("1").'),
    )).map(item => item.label)
    expect(labels).toEqual(expect.arrayContaining([
      'toString',
      'toFloat',
      'toInt32',
    ]))
    expect(labels).not.toContain('parse')
    expect(labels).not.toContain('constructor')

    await session.close()
  })

  it('completes members after an imported standard-library factory call', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-imported-factory-chain.tsp'
    const source = [
      `import { Identifier } from "${AST}"`,
      'Identifier.create("name").',
    ].join('\n')
    session.open(uri, source)

    const labels = (await session.completion(
      uri,
      afterText(source, 'Identifier.create("name").'),
    )).map(item => item.label)
    expect(labels).toEqual(expect.arrayContaining([
      'getName',
      'getSourcePosition',
      'toString',
    ]))
    expect(labels).not.toContain('create')
    expect(labels).not.toContain('constructor')

    await session.close()
  })

  it('navigates members after chained class calls and completes super members', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-chain-navigation.tsp'
    const source = [
      'class Base {',
      '  visible(value: String): String { return value }',
      '}',
      'class Value extends Base {',
      '  next(): Value { return this }',
      '  readSuper(): String { return super.visible("super") }',
      '}',
      'class Factory {',
      '  static create(): Value { return new Value() }',
      '}',
      'Factory.create().next().visible("value")',
    ].join('\n')
    session.open(uri, source)

    const visiblePosition = positionOf(source, 'visible(', 1)
    const hover = await session.hover(uri, visiblePosition)
    expect(hover).toContain('visible(value: String): String')

    const definition = await session.definition(uri, visiblePosition)
    expect(definition).toEqual(expect.objectContaining({
      uri,
      range: expect.objectContaining({
        start: expect.objectContaining({ line: 1, character: 2 }),
      }),
    }))

    const signature = await session.request('textDocument/signatureHelp', {
      textDocument: { uri },
      position: afterText(source, 'Factory.create().next().visible('),
    })
    expect(signature.result?.signatures?.[0]?.label).toContain(
      'visible(value: String): String',
    )

    const references = await session.request('textDocument/references', {
      textDocument: { uri },
      position: positionOf(source, 'visible(', 0),
      context: { includeDeclaration: true },
    })
    expect(references.result).toHaveLength(3)

    const rename = await session.request('textDocument/rename', {
      textDocument: { uri },
      position: positionOf(source, 'visible(', 0),
      newName: 'shown',
    })
    expect(rename.result?.changes?.[uri]).toHaveLength(3)

    const superLabels = (await session.completion(
      uri,
      afterText(source, 'super.'),
    )).map(item => item.label)
    expect(superLabels).toContain('visible')
    expect(superLabels).not.toContain('constructor')
    expect(superLabels).not.toContain('next')

    await session.close()
  })

  it('respects class visibility and supports member navigation, references and rename', async () => {
    const session = new LspSession()
    await session.initialize()
    const completionUri = 'file:///class-visibility-completion.tsp'
    const completionSource = [
      'class Base {',
      '  private secret(): String { return "secret" }',
      '  protected inherited(): String { return "inherited" }',
      '  public visible(): String { return "visible" }',
      '}',
      'class Child extends Base {',
      '  read(): String { return this.visible() }',
      '}',
      'const child: Child = new Child()',
      'child.',
    ].join('\n')
    const uri = 'file:///class-visibility-navigation.tsp'
    const source = completionSource.replace('child.', 'child.visible()')
    session.open(completionUri, completionSource)
    session.open(uri, source)

    const insideLabels = (await session.completion(
      completionUri,
      afterText(completionSource, 'this.', 0),
    )).map(item => item.label)
    expect(insideLabels).toContain('inherited')
    expect(insideLabels).toContain('visible')
    expect(insideLabels).not.toContain('secret')

    const outsideLabels = (await session.completion(
      completionUri,
      afterText(completionSource, 'child.', 0),
    )).map(item => item.label)
    expect(outsideLabels).toContain('visible')
    expect(outsideLabels).not.toContain('secret')
    expect(outsideLabels).not.toContain('inherited')

    const visiblePosition = positionOf(source, 'visible', 3)
    const hover = await session.hover(uri, visiblePosition)
    expect(hover).toContain('visible(): String')

    const definition = await session.definition(uri, visiblePosition)
    expect(definition).toEqual(expect.objectContaining({
      uri,
      range: expect.objectContaining({
        start: expect.objectContaining({ line: 3 }),
      }),
    }))

    const signature = await session.request('textDocument/signatureHelp', {
      textDocument: { uri },
      position: afterText(source, 'child.visible('),
    })
    expect(signature.result?.signatures?.[0]?.label).toContain('visible(): String')

    const references = await session.request('textDocument/references', {
      textDocument: { uri },
      position: positionOf(source, 'visible', 0),
      context: { includeDeclaration: true },
    })
    expect(references.result).toEqual(expect.arrayContaining([
      expect.objectContaining({ uri }),
    ]))
    expect(references.result.length).toBeGreaterThanOrEqual(3)

    const rename = await session.request('textDocument/rename', {
      textDocument: { uri },
      position: positionOf(source, 'visible', 0),
      newName: 'shown',
    })
    expect(rename.result?.changes?.[uri]).toEqual(expect.arrayContaining([
      expect.objectContaining({ newText: 'shown' }),
    ]))
    expect(rename.result.changes[uri].length).toBeGreaterThanOrEqual(3)

    const symbols = await session.request('textDocument/documentSymbol', {
      textDocument: { uri },
    })
    const symbolNames = (symbols.result ?? []).map((symbol: { name: string }) => symbol.name)
    expect(symbolNames).toEqual(expect.arrayContaining(['Base', 'Child']))

    await session.close()
  })

  it('provides constructor signature help for class instantiation', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-constructor-signature.tsp'
    const source = [
      'class Point {',
      '  constructor(value: Int, label?: String) {}',
      '}',
      'new Point(',
    ].join('\n')
    session.open(uri, source)

    const signature = await session.request('textDocument/signatureHelp', {
      textDocument: { uri },
      position: afterText(source, 'new Point('),
    })
    expect(signature.result?.signatures?.[0]?.label).toContain(
      'new Point(value: Int, label?: String)',
    )

    await session.close()
  })

  it('publishes inaccessible-constructor diagnostics for derived classes', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-private-constructor.tsp'
    const source = [
      'class Base {',
      '  private constructor() {}',
      '}',
      'class Child extends Base {}',
      'new Child()',
    ].join('\n')
    session.open(uri, source)
    await session.request('textDocument/documentSymbol', {
      textDocument: { uri },
    })

    const diagnostics = session.notifications
      .filter(notification =>
        notification.method === 'textDocument/publishDiagnostics'
        && notification.params?.uri === uri)
      .flatMap(notification => notification.params?.diagnostics ?? [])
    expect(diagnostics).toEqual(expect.arrayContaining([
      expect.objectContaining({
        code: 'inaccessible-constructor',
      }),
    ]))

    await session.close()
  })

  it('covers class type, hierarchy, highlight and call-hierarchy LSP requests', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///class-lsp-matrix.tsp'
    const source = [
      'class Base {',
      '  visible(): String { return "visible" }',
      '}',
      'class Child extends Base {',
      '  read(): String { return this.visible() }',
      '}',
      'const child: Child = new Child()',
      'function run(): String { return child.read() }',
      'run()',
      'child.visible()',
    ].join('\n')
    session.open(uri, source)

    const typeDefinition = await session.request('textDocument/typeDefinition', {
      textDocument: { uri },
      position: positionOf(source, 'child.read()', 0),
    })
    expect(typeDefinition.result).toEqual(expect.objectContaining({
      uri,
      range: expect.objectContaining({
        start: expect.objectContaining({ line: 3 }),
      }),
    }))

    const highlights = await session.request('textDocument/documentHighlight', {
      textDocument: { uri },
      position: positionOf(source, 'visible', 2),
    })
    expect(highlights.result.length).toBeGreaterThanOrEqual(3)

    const preparedRename = await session.request('textDocument/prepareRename', {
      textDocument: { uri },
      position: positionOf(source, 'visible', 0),
    })
    expect(preparedRename.result).toEqual(expect.objectContaining({
      placeholder: 'visible',
      range: expect.any(Object),
    }))

    const implementation = await session.request('textDocument/implementation', {
      textDocument: { uri },
      position: positionOf(source, 'Base', 0),
    })
    expect(implementation.result).toEqual(expect.arrayContaining([
      expect.objectContaining({
        uri,
        range: expect.objectContaining({
          start: expect.objectContaining({ line: 3 }),
        }),
      }),
    ]))

    const preparedTypeHierarchy = await session.request(
      'textDocument/prepareTypeHierarchy',
      {
        textDocument: { uri },
        position: positionOf(source, 'Child', 0),
      },
    )
    const typeHierarchyItem = preparedTypeHierarchy.result?.[0]
    expect(typeHierarchyItem?.name).toBe('Child')
    const supertypes = await session.request('typeHierarchy/supertypes', {
      item: typeHierarchyItem,
    })
    expect(supertypes.result).toEqual(expect.arrayContaining([
      expect.objectContaining({ name: 'Base' }),
    ]))

    const preparedCallHierarchy = await session.request(
      'textDocument/prepareCallHierarchy',
      {
        textDocument: { uri },
        position: positionOf(source, 'read', 0),
      },
    )
    const callHierarchyItem = preparedCallHierarchy.result?.[0]
    expect(callHierarchyItem?.name).toBe('read')
    const outgoingCalls = await session.request('callHierarchy/outgoingCalls', {
      item: callHierarchyItem,
    })
    expect(outgoingCalls.result).toEqual(expect.arrayContaining([
      expect.objectContaining({
        to: expect.objectContaining({ name: 'visible' }),
      }),
    ]))

    const incomingCalls = await session.request('callHierarchy/incomingCalls', {
      item: callHierarchyItem,
    })
    expect(incomingCalls.result).toEqual(expect.arrayContaining([
      expect.objectContaining({
        from: expect.objectContaining({ name: 'run' }),
      }),
    ]))

    const foldingRanges = await session.request('textDocument/foldingRange', {
      textDocument: { uri },
    })
    expect(foldingRanges.result.length).toBeGreaterThanOrEqual(2)

    const semanticTokens = await session.request('textDocument/semanticTokens/full', {
      textDocument: { uri },
    })
    expect(semanticTokens.result?.data?.length).toBeGreaterThan(0)

    await session.close()
  })
})
