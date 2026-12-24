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
      ['process-console', 'std/process', 'Console', ['info', 'warn', 'error']],
      ['process-process', 'std/process', 'Process', ['getCurrentProcess']],
      ['time-date', 'std/time', 'Date', ['now', 'utc', 'fromTimestamp', 'create']],
      ['time-month', 'std/time', 'Month', ['January', 'December']],
      ['time-weekday', 'std/time', 'Weekday', ['Monday', 'Sunday']],
      ['encoding-json', 'std/encoding', 'Json', ['parse', 'stringify']],
      ['encoding-json-value', 'std/encoding', 'JsonValue', ['Null', 'Boolean', 'Number', 'String', 'Array', 'Object']],
      ['encoding-base64', 'std/encoding', 'Base64', ['Alphabet', 'encode', 'decode']],
      ['encoding-text-encoding', 'std/encoding', 'TextEncoding', ['Utf8', 'encode', 'decode']],
      ['collections-array', 'std/collections', 'Array', ['IndexedSource', 'Mapper', 'Predicate']],
      ['collections-iterator', 'std/collections', 'Iterator', ['Object', 'from', 'concat']],
      ['async-promise', 'std/async', 'Promise', ['Handler', 'SettledResult', 'WithResolvers', 'all', 'withResolvers']],
      ['async-settle-mode', 'std/async', 'SettleMode', ['AllSettled', 'FailFast']],
      ['async-abort-signal', 'std/async', 'AbortSignal', ['Listener', 'abort', 'any', 'timeout']],
      ['async-timer', 'std/async', 'Timer', ['Callback', 'interval', 'sleep', 'timeout']],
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
      if (name === 'process-console') {
        expect(labels, name).not.toContain('log')
      }
    }
    await session.close()
  })

  it('completes std/async 1.15.7 exports, qualified namespaces, hover, definition and overloads', async () => {
    const session = new LspSession()
    await session.initialize()
    const importUri = 'file:///async-imports.tsp'
    const importSource = 'import {  } from "std/async"'
    session.open(importUri, importSource)
    const importLabels = (await session.completion(
      importUri,
      afterText(importSource, 'import { ', 0),
    )).map(item => item.label)
    expect([...importLabels].sort()).toEqual([
      'AbortController',
      'AbortSignal',
      'Promise',
      'SettleMode',
      'Timer',
    ])
    for (const removed of [
      'setTimeout',
      'clearTimeout',
      'setInterval',
      'clearInterval',
      'PromiseSettledResult',
      'PromiseCallback',
      'TimerCallback',
    ]) {
      expect(importLabels).not.toContain(removed)
    }

    const namespaceCases: Array<[string, string[], string[]]> = [
      [
        'const value = Promise.',
        [
          'Executor',
          'FinallyHandler',
          'Handler',
          'Reject',
          'Resolve',
          'SettledResult',
          'WithResolvers',
          'all',
          'any',
          'race',
          'reject',
          'resolve',
          'withResolvers',
        ],
        ['allSettled', 'try', 'PromiseSettledResult', 'PromiseCallback'],
      ],
      [
        'type Alias = Promise.',
        ['Executor', 'Handler', 'SettledResult', 'WithResolvers'],
        ['all', 'resolve', 'withResolvers'],
      ],
      [
        'const outcome = Promise.SettledResult.',
        ['Fulfilled', 'Rejected'],
        [],
      ],
      ['const mode = SettleMode.', ['AllSettled', 'FailFast'], []],
      [
        'const signal = AbortSignal.',
        ['Listener', 'abort', 'any', 'timeout'],
        [],
      ],
      [
        'type AliasSignal = AbortSignal.',
        ['Listener'],
        ['abort', 'timeout'],
      ],
      [
        'const timer = Timer.',
        ['Callback', 'interval', 'sleep', 'timeout'],
        [],
      ],
      ['type AliasTimer = Timer.', ['Callback'], ['interval', 'sleep', 'timeout']],
      [
        'const pending = Promise.withResolvers<Int>()\npending.',
        ['promise', 'resolve', 'reject'],
        [],
      ],
      [
        'const resolved = Promise.resolve(1)\nresolved.',
        ['catch', 'finally', 'then'],
        [],
      ],
    ]
    const prefix = 'import { Promise, SettleMode, AbortSignal, Timer } from "std/async"\n'
    for (const [index, [line, expected, removed]] of namespaceCases.entries()) {
      const uri = `file:///async-${index}.tsp`
      const source = `${prefix}${line}`
      session.open(uri, source)
      const labels = (await session.completion(
        uri,
        { line: source.split('\n').length - 1, character: line.split('\n').at(-1)!.length },
      )).map(item => item.label)
      for (const label of expected) {
        expect(labels, `${line} ${label}`).toContain(label)
      }
      for (const label of removed) {
        expect(labels, `${line} ${label}`).not.toContain(label)
      }
    }

    const memberCases: Array<[string, string]> = [
      ['Promise.SettledResult.Fulfilled(1)', 'Fulfilled'],
      ['Promise.SettledResult.Rejected(error)', 'Rejected'],
      ['SettleMode.AllSettled', 'AllSettled'],
      ['AbortSignal.timeout(1000)', 'timeout'],
      ['Timer.sleep(1000)', 'sleep'],
      ['Timer.timeout(1000, () => {})', 'timeout'],
      ['Timer.interval(1000)', 'interval'],
    ]
    for (const [index, [use, memberName]] of memberCases.entries()) {
      const useUri = `file:///async-use-${index}.tsp`
      const useSource = `${prefix}${use}`
      session.open(useUri, useSource)
      const useTarget = positionOf(useSource, memberName)
      const useHover = await session.hover(useUri, useTarget)
      expect(useHover ?? '', use).toContain(memberName)
      const useDefinition = await session.definition(useUri, useTarget)
      expect(useDefinition?.uri, use).toContain('/std/async.d.tsp')
      const useLines = fs.readFileSync(new URL(useDefinition.uri), 'utf8').split('\n')
      expect(useLines[useDefinition.range.start.line], use).toContain(memberName)
    }

    for (const call of ['Promise.all(', 'Timer.sleep(', 'Timer.timeout(', 'Timer.interval(']) {
      const uri = `file:///async-sig-${call.replace(/\W/g, '')}.tsp`
      const source = `${prefix}${call}`
      session.open(uri, source)
      const response = await session.request('textDocument/signatureHelp', {
        textDocument: { uri },
        position: afterText(source, call, 0),
      })
      const signatures = response.result?.signatures ?? []
      expect(signatures.length, call).toBe(2)
      for (const signature of signatures) {
        expect(signature.label, call).toContain(call.slice(0, -1))
      }
    }

    await session.close()
  }, 15_000)

  it('completes std/math, std/time, std/encoding and std/process 1.15.8–1.15.11 exports, hover, definition and overloads', async () => {
    const session = new LspSession()
    await session.initialize()

    const moduleUri = 'file:///spec-modules.tsp'
    const moduleSource = 'import { } from "std/"'
    session.open(moduleUri, moduleSource)
    const moduleLabels = (await session.completion(
      moduleUri,
      afterText(moduleSource, '"std/', 0),
    )).map(item => item.label)
    for (const label of ['std/math', 'std/time', 'std/encoding', 'std/process']) {
      expect(moduleLabels).toContain(label)
    }
    for (const removed of ['std/utils', 'std/binary']) {
      expect(moduleLabels).not.toContain(removed)
      const removedUri = `file:///${removed.replace('/', '-')}.tsp`
      const removedSource = `import {  } from "${removed}"`
      session.open(removedUri, removedSource)
      const removedLabels = (await session.completion(
        removedUri,
        afterText(removedSource, 'import { ', 0),
      )).map(item => item.label)
      expect(removedLabels, removed).toEqual([])
    }

    const mathExports = [
      'absolute',
      'arcCosine',
      'arcSine',
      'arcTangent',
      'arcTangent2',
      'ceiling',
      'clamp',
      'cosine',
      'cubeRoot',
      'exponential',
      'exponentialMinusOne',
      'floor',
      'getEulerNumber',
      'getLogarithm10OfE',
      'getLogarithm2OfE',
      'getNaturalLogarithmOf10',
      'getNaturalLogarithmOf2',
      'getPi',
      'getSquareRootOf2',
      'getSquareRootOfHalf',
      'hyperbolicCosine',
      'hyperbolicSine',
      'hyperbolicTangent',
      'hypotenuse',
      'inverseHyperbolicCosine',
      'inverseHyperbolicSine',
      'inverseHyperbolicTangent',
      'logarithm10',
      'logarithm2',
      'maximum',
      'minimum',
      'naturalLogarithm',
      'naturalLogarithmOnePlus',
      'power',
      'random',
      'round',
      'sign',
      'sine',
      'squareRoot',
      'sumPrecise',
      'tangent',
      'truncate',
    ]
    const mathImportUri = 'file:///math-imports.tsp'
    const mathImportSource = 'import {  } from "std/math"'
    session.open(mathImportUri, mathImportSource)
    const mathLabels = (await session.completion(
      mathImportUri,
      afterText(mathImportSource, 'import { ', 0),
    )).map(item => item.label).sort()
    expect(mathLabels).toEqual([...mathExports].sort())
    for (const removed of ['Math', 'PI', 'E', 'sqrt', 'ceil', 'abs', 'pow']) {
      expect(mathLabels).not.toContain(removed)
    }

    const mathOverloadCases: Array<[string, string, string]> = [
      ['absolute(', 'absolute(value: Int): Int', 'absolute(value: Float): Float'],
      ['random(', 'random(): Float', 'random(minimum: Int, maximum: Int): Int'],
      [
        'minimum(',
        'minimum(first: Int, ...rest: Int[]): Int',
        'minimum(...values: Float[]): Float',
      ],
      [
        'maximum(',
        'maximum(first: Int, ...rest: Int[]): Int',
        'maximum(...values: Float[]): Float',
      ],
      [
        'clamp(',
        'clamp(value: Int, minimum: Int, maximum: Int): Int',
        'clamp(value: Float, minimum: Float, maximum: Float): Float',
      ],
    ]
    for (const [index, [call, first, second]] of mathOverloadCases.entries()) {
      const uri = `file:///math-signature-${index}.tsp`
      const source = `import { absolute, random, minimum, maximum, clamp } from "std/math"\n${call}`
      session.open(uri, source)
      const response = await session.request('textDocument/signatureHelp', {
        textDocument: { uri },
        position: afterText(source, call, 0),
      })
      const signatures: string[] = (response.result?.signatures ?? []).map(
        (signature: any) => signature.label as string,
      )
      expect(signatures.length, call).toBe(2)
      expect(signatures.some(label => label.includes(first)), call).toBe(true)
      expect(signatures.some(label => label.includes(second)), call).toBe(true)
    }

    const mathUseUri = 'file:///math-use.tsp'
    const mathUseSource = [
      'import { absolute, random } from "std/math"',
      'const magnitude = absolute(1)',
      'const sample = random()',
    ].join('\n')
    session.open(mathUseUri, mathUseSource)
    for (const [needle, expected] of [
      ['absolute', 'function absolute(value: Int): Int'],
      ['random', 'function random(): Float'],
    ] as Array<[string, string]>) {
      const target = positionOf(mathUseSource, needle, 1)
      const hover = await session.hover(mathUseUri, target)
      expect(hover ?? '', needle).toContain(expected)
      const definition = await session.definition(mathUseUri, target)
      expect(definition?.uri, needle).toContain('/std/math.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], needle).toContain(needle)
    }

    const timeImportUri = 'file:///time-imports.tsp'
    const timeImportSource = 'import {  } from "std/time"'
    session.open(timeImportUri, timeImportSource)
    const timeImportLabels = (await session.completion(
      timeImportUri,
      afterText(timeImportSource, 'import { ', 0),
    )).map(item => item.label).sort()
    expect(timeImportLabels).toEqual(['Date', 'Month', 'Weekday'])

    const dateStaticUri = 'file:///time-date-static.tsp'
    const dateStaticSource = 'import { Date } from "std/time"\nDate.'
    session.open(dateStaticUri, dateStaticSource)
    const dateStaticLabels = (await session.completion(
      dateStaticUri,
      afterText(dateStaticSource, 'Date.', 0),
    )).map(item => item.label)
    expect(dateStaticLabels).toEqual(expect.arrayContaining([
      'now',
      'utc',
      'timestamp',
      'fromTimestamp',
      'parse',
      'create',
    ]))
    for (const removed of ['getTimestamp', 'addMilliseconds', 'withYear', 'equals', 'toString']) {
      expect(dateStaticLabels).not.toContain(removed)
    }

    const dateInstanceUri = 'file:///time-date-instance.tsp'
    const dateInstanceSource = [
      'import { Date } from "std/time"',
      'const date: Date = Date.fromTimestamp(0)',
      'date.',
    ].join('\n')
    session.open(dateInstanceUri, dateInstanceSource)
    const dateInstanceLabels = (await session.completion(
      dateInstanceUri,
      afterText(dateInstanceSource, 'date.', 0),
    )).map(item => item.label)
    expect(dateInstanceLabels).toEqual(expect.arrayContaining([
      'getTimestamp',
      'getYear',
      'getMonth',
      'getDay',
      'getWeekday',
      'getHour',
      'getMinute',
      'getSecond',
      'getMillisecond',
      'getTimezoneOffsetMinutes',
      'toUtc',
      'toLocal',
      'toIsoString',
      'addMilliseconds',
      'withYear',
      'withMonth',
      'withDay',
      'withHour',
      'withMinute',
      'withSecond',
      'withMillisecond',
      'equals',
      'compareTo',
      'hashCode',
      'toString',
    ]))
    for (const removed of ['now', 'utc', 'timestamp', 'fromTimestamp', 'parse', 'create']) {
      expect(dateInstanceLabels).not.toContain(removed)
    }

    for (const [name, source, expected] of [
      [
        'month',
        'import { Month } from "std/time"\nMonth.',
        ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'],
      ],
      [
        'weekday',
        'import { Weekday } from "std/time"\nWeekday.',
        ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'],
      ],
    ] as Array<[string, string, string[]]>) {
      const uri = `file:///time-${name}.tsp`
      session.open(uri, source)
      const labels = (await session.completion(
        uri,
        afterText(source, `${name === 'month' ? 'Month' : 'Weekday'}.`, 0),
      )).map(item => item.label)
      for (const label of expected) {
        expect(labels, label).toContain(label)
      }
    }

    const timeMemberCases: Array<[string, string, string]> = [
      ['Date.now()', 'now', 'static now(): Date'],
      ['Date.fromTimestamp(0)', 'fromTimestamp', 'static fromTimestamp(milliseconds: Int): Date'],
      ['Date.fromTimestamp(0).getTimestamp()', 'getTimestamp', 'getTimestamp(): Int'],
      ['Month.January', 'January', 'standard enum member `Month.January = 1`'],
      ['Weekday.Monday', 'Monday', 'standard enum member `Weekday.Monday = 1`'],
    ]
    const timePrefix = 'import { Date, Month, Weekday } from "std/time"\n'
    for (const [index, [use, needle, expected]] of timeMemberCases.entries()) {
      const uri = `file:///time-use-${index}.tsp`
      const source = `${timePrefix}${use}`
      session.open(uri, source)
      const target = positionOf(source, needle)
      const hover = await session.hover(uri, target)
      expect(hover ?? '', use).toContain(expected)
      const definition = await session.definition(uri, target)
      expect(definition?.uri, use).toContain('/std/time.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], use).toContain(needle)
    }

    const dateCreateUri = 'file:///time-date-create.tsp'
    const dateCreateSource = 'import { Date } from "std/time"\nDate.create('
    session.open(dateCreateUri, dateCreateSource)
    const dateCreateResponse = await session.request('textDocument/signatureHelp', {
      textDocument: { uri: dateCreateUri },
      position: afterText(dateCreateSource, 'Date.create(', 0),
    })
    const dateCreateSignatures: string[] = (dateCreateResponse.result?.signatures ?? []).map(
      (signature: any) => signature.label as string,
    )
    expect(dateCreateSignatures.length).toBe(1)
    expect(dateCreateSignatures[0]).toContain(
      'Date.create(year: Int, month: Month, day: Int, hour?: Int, minute?: Int, second?: Int, millisecond?: Int, offsetMinutes?: Int): Promise<Date, Error>',
    )

    const encodingImportUri = 'file:///encoding-imports.tsp'
    const encodingImportSource = 'import {  } from "std/encoding"'
    session.open(encodingImportUri, encodingImportSource)
    const encodingImportLabels = (await session.completion(
      encodingImportUri,
      afterText(encodingImportSource, 'import { ', 0),
    )).map(item => item.label).sort()
    expect(encodingImportLabels).toEqual(['Base64', 'Json', 'JsonValue', 'TextEncoding'])

    for (const [name, source, expected, removed] of [
      [
        'json',
        'import { Json } from "std/encoding"\nJson.',
        ['parse', 'stringify'],
        [],
      ],
      [
        'json-value',
        'import { JsonValue } from "std/encoding"\nJsonValue.',
        ['Null', 'Boolean', 'Number', 'String', 'Array', 'Object'],
        [],
      ],
    ] as Array<[string, string, string[], string[]]>) {
      const uri = `file:///encoding-${name}.tsp`
      session.open(uri, source)
      const owner = name === 'json' ? 'Json' : 'JsonValue'
      const labels = (await session.completion(
        uri,
        afterText(source, `${owner}.`, 0),
      )).map(item => item.label)
      for (const label of expected) {
        expect(labels, `${owner}.${label}`).toContain(label)
      }
      for (const label of removed) {
        expect(labels, `${owner}.${label}`).not.toContain(label)
      }
    }

    const encodingUseUri = 'file:///encoding-use.tsp'
    const encodingUseSource = [
      'import { Base64, Json, JsonValue, TextEncoding } from "std/encoding"',
      'const parsed = Json.parse("{}")',
      'const text = Json.stringify(JsonValue.Null())',
      'const number = JsonValue.Number(1.5)',
      'const encoded = Base64.encode([1], Base64.Alphabet.UrlSafe)',
      'const decoded = Base64.decode("AQ==")',
      'const alphabet = Base64.Alphabet.Standard',
      'const bytes = TextEncoding.encode("hi")',
      'const decodedText = TextEncoding.decode(bytes)',
      'const encoding = TextEncoding.Utf8',
    ].join('\n')
    session.open(encodingUseUri, encodingUseSource)
    const memberPosition = (source: string, qualified: string) => {
      const start = positionOf(source, qualified)
      return {
        line: start.line,
        character: start.character + qualified.lastIndexOf('.') + 1,
      }
    }
    for (const [qualified, expected] of [
      ['Json.parse', 'function Json.parse(text: String): Promise<JsonValue, Error>'],
      ['Json.stringify', 'function Json.stringify(value: JsonValue, indent?: Int): Promise<String, Error>'],
      ['JsonValue.Number', 'standard enum member `JsonValue.Number(value: Float)`'],
      ['Base64.encode', 'function Base64.encode('],
      ['Base64.decode', 'function Base64.decode('],
      ['Base64.Alphabet.Standard', 'standard enum member `Base64.Alphabet.Standard`'],
      ['TextEncoding.Utf8', 'standard enum member `TextEncoding.Utf8 = 0`'],
    ] as Array<[string, string]>) {
      const hover = await session.hover(
        encodingUseUri,
        memberPosition(encodingUseSource, qualified),
      )
      expect(hover ?? '', qualified).toContain(expected)
    }
    for (const qualified of [
      'Json.parse',
      'JsonValue.Number',
      'Base64.encode',
      'Base64.decode',
      'Base64.Alphabet.Standard',
    ]) {
      const definition = await session.definition(
        encodingUseUri,
        memberPosition(encodingUseSource, qualified),
      )
      expect(definition?.uri, qualified).toContain('/std/encoding.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], qualified).toContain(
        qualified.slice(qualified.lastIndexOf('.') + 1),
      )
    }

    const base64StaticUri = 'file:///encoding-base64-static.tsp'
    const base64StaticSource = 'import { Base64 } from "std/encoding"\nBase64.'
    session.open(base64StaticUri, base64StaticSource)
    const base64StaticLabels = (await session.completion(
      base64StaticUri,
      afterText(base64StaticSource, 'Base64.', 0),
    )).map(item => item.label)
    for (const label of ['Alphabet', 'encode', 'decode']) {
      expect(base64StaticLabels, label).toContain(label)
    }
    const base64AlphabetUri = 'file:///encoding-base64-alphabet.tsp'
    const base64AlphabetSource = 'import { Base64 } from "std/encoding"\nBase64.Alphabet.'
    session.open(base64AlphabetUri, base64AlphabetSource)
    const base64AlphabetLabels = (await session.completion(
      base64AlphabetUri,
      afterText(base64AlphabetSource, 'Base64.Alphabet.', 0),
    )).map(item => item.label)
    for (const label of ['Standard', 'UrlSafe']) {
      expect(base64AlphabetLabels, label).toContain(label)
    }

    const textEncodingValueUri = 'file:///encoding-text-value.tsp'
    const textEncodingValueSource = 'import { TextEncoding } from "std/encoding"\nTextEncoding.'
    session.open(textEncodingValueUri, textEncodingValueSource)
    const textEncodingValueLabels = (await session.completion(
      textEncodingValueUri,
      afterText(textEncodingValueSource, 'TextEncoding.', 0),
    )).map(item => item.label)
    for (const label of ['Utf8', 'encode', 'decode']) {
      expect(textEncodingValueLabels, label).toContain(label)
    }
    const textEncodingTypeUri = 'file:///encoding-text-type.tsp'
    const textEncodingTypeSource = 'import { TextEncoding } from "std/encoding"\ntype Alias = TextEncoding.'
    session.open(textEncodingTypeUri, textEncodingTypeSource)
    const textEncodingTypeLabels = (await session.completion(
      textEncodingTypeUri,
      afterText(textEncodingTypeSource, 'TextEncoding.', 0),
    )).map(item => item.label)
    expect(textEncodingTypeLabels).toContain('Utf8')
    expect(textEncodingTypeLabels).not.toContain('encode')
    expect(textEncodingTypeLabels).not.toContain('decode')

    const textEncodingUseUri = 'file:///encoding-text-use.tsp'
    const textEncodingUseSource = [
      'import { TextEncoding } from "std/encoding"',
      'const bytes = TextEncoding.encode("hi")',
      'const text = TextEncoding.decode(bytes)',
      'const encoding = TextEncoding.Utf8',
      'let declared: TextEncoding',
    ].join('\n')
    session.open(textEncodingUseUri, textEncodingUseSource)
    const textMemberPosition = (qualified: string) => {
      const start = positionOf(textEncodingUseSource, qualified)
      return {
        line: start.line,
        character: start.character + qualified.lastIndexOf('.') + 1,
      }
    }
    for (const [qualified, expected] of [
      ['TextEncoding.encode', 'function TextEncoding.encode(text: String, encoding?: TextEncoding): Array<Int.UInt8>'],
      ['TextEncoding.decode', 'function TextEncoding.decode('],
      ['TextEncoding.Utf8', 'standard enum member `TextEncoding.Utf8 = 0`'],
    ] as Array<[string, string]>) {
      const hover = await session.hover(textEncodingUseUri, textMemberPosition(qualified))
      expect(hover ?? '', qualified).toContain(expected)
    }
    for (const qualified of [
      'TextEncoding.encode',
      'TextEncoding.decode',
      'TextEncoding.Utf8',
    ]) {
      const definition = await session.definition(
        textEncodingUseUri,
        textMemberPosition(qualified),
      )
      expect(definition?.uri, qualified).toContain('/std/encoding.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], qualified).toContain(
        qualified.slice(qualified.lastIndexOf('.') + 1),
      )
    }
    const textEncodingValueDefinition = await session.definition(
      textEncodingUseUri,
      positionOf(textEncodingUseSource, 'TextEncoding', 3),
    )
    const encodingLines = fs.readFileSync(new URL(textEncodingValueDefinition.uri), 'utf8').split('\n')
    expect(encodingLines[textEncodingValueDefinition.range.start.line]).toContain('export namespace TextEncoding')
    const textEncodingTypeDefinition = await session.definition(
      textEncodingUseUri,
      positionOf(textEncodingUseSource, 'TextEncoding', 4),
    )
    const textEncodingTypeLines = fs.readFileSync(new URL(textEncodingTypeDefinition.uri), 'utf8').split('\n')
    expect(textEncodingTypeLines[textEncodingTypeDefinition.range.start.line]).toContain('export enum TextEncoding')

    const processImportUri = 'file:///process-imports.tsp'
    const processImportSource = 'import {  } from "std/process"'
    session.open(processImportUri, processImportSource)
    const processImportLabels = (await session.completion(
      processImportUri,
      afterText(processImportSource, 'import { ', 0),
    )).map(item => item.label).sort()
    expect(processImportLabels).toEqual(['Console', 'Process'])

    const consoleStaticUri = 'file:///process-console-static.tsp'
    const consoleStaticSource = 'import { Console } from "std/process"\nConsole.'
    session.open(consoleStaticUri, consoleStaticSource)
    const consoleStaticLabels = (await session.completion(
      consoleStaticUri,
      afterText(consoleStaticSource, 'Console.', 0),
    )).map(item => item.label)
    for (const label of ['info', 'warn', 'error']) {
      expect(consoleStaticLabels, label).toContain(label)
    }
    expect(consoleStaticLabels).not.toContain('log')

    const consoleUseUri = 'file:///process-console-use.tsp'
    const consoleUseSource = [
      'import { Console } from "std/process"',
      'Console.info("hi")',
      'Console.warn("careful")',
      'Console.error("broken")',
    ].join('\n')
    session.open(consoleUseUri, consoleUseSource)
    for (const member of ['info', 'warn', 'error']) {
      const target = positionOf(consoleUseSource, member)
      const hover = await session.hover(consoleUseUri, target)
      expect(hover ?? '', member).toContain(`function Console.${member}(message: String): void`)
      const definition = await session.definition(consoleUseUri, target)
      expect(definition?.uri, member).toContain('/std/process.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], member).toContain(member)
    }

    const processStaticUri = 'file:///process-static.tsp'
    const processStaticSource = 'import { Process } from "std/process"\nProcess.'
    session.open(processStaticUri, processStaticSource)
    const processStaticLabels = (await session.completion(
      processStaticUri,
      afterText(processStaticSource, 'Process.', 0),
    )).map(item => item.label)
    expect(processStaticLabels).toContain('getCurrentProcess')
    for (const removed of ['getArguments', 'getEnvironmentVariable', 'getCurrentWorkingDirectory', 'exit']) {
      expect(processStaticLabels).not.toContain(removed)
    }

    const processInstanceUri = 'file:///process-instance.tsp'
    const processInstanceSource = [
      'import { Process } from "std/process"',
      'const current: Process = Process.getCurrentProcess()',
      'current.',
    ].join('\n')
    session.open(processInstanceUri, processInstanceSource)
    const processInstanceLabels = (await session.completion(
      processInstanceUri,
      afterText(processInstanceSource, 'current.', 0),
    )).map(item => item.label)
    for (const label of ['getArguments', 'getEnvironmentVariable', 'getCurrentWorkingDirectory', 'exit']) {
      expect(processInstanceLabels, label).toContain(label)
    }
    expect(processInstanceLabels).not.toContain('getCurrentProcess')

    const processUseUri = 'file:///process-use.tsp'
    const processUseSource = [
      'import { Process } from "std/process"',
      'const current = Process.getCurrentProcess()',
      'const args = current.getArguments()',
      'const home = current.getEnvironmentVariable("HOME")',
      'const directory = current.getCurrentWorkingDirectory()',
      'current.exit(1)',
    ].join('\n')
    session.open(processUseUri, processUseSource)
    for (const [needle, expected] of [
      ['getCurrentProcess', 'static getCurrentProcess(): Process'],
      ['getArguments', 'getArguments(): ReadonlyArray<String>'],
      ['getEnvironmentVariable', 'getEnvironmentVariable(name: String): Optional<String>'],
      ['getCurrentWorkingDirectory', 'getCurrentWorkingDirectory(): String'],
      ['exit', 'exit(code?: Int): never'],
    ] as Array<[string, string]>) {
      const target = positionOf(processUseSource, needle)
      const hover = await session.hover(processUseUri, target)
      expect(hover ?? '', needle).toContain(expected)
      const definition = await session.definition(processUseUri, target)
      expect(definition?.uri, needle).toContain('/std/process.d.tsp')
      const lines = fs.readFileSync(new URL(definition.uri), 'utf8').split('\n')
      expect(lines[definition.range.start.line], needle).toContain(needle)
    }

    const exitUri = 'file:///process-exit-signature.tsp'
    const exitSource = [
      'import { Process } from "std/process"',
      'const current = Process.getCurrentProcess()',
      'current.exit(',
    ].join('\n')
    session.open(exitUri, exitSource)
    const exitResponse = await session.request('textDocument/signatureHelp', {
      textDocument: { uri: exitUri },
      position: afterText(exitSource, 'current.exit(', 0),
    })
    const exitSignatures: string[] = (exitResponse.result?.signatures ?? []).map(
      (signature: any) => signature.label as string,
    )
    expect(exitSignatures.length).toBe(1)
    expect(exitSignatures[0]).toContain('exit(code?: Int): never')

    await session.close()
  }, 30_000)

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
    const initialize = await session.initialize({
      textDocument: {
        definition: {
          linkSupport: true,
        },
      },
    })
    expect(initialize.result?.capabilities?.documentLinkProvider).toBeUndefined()
    expect(initialize.result?.capabilities?.definitionProvider).toBe(true)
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
      'Console.info(MyInt.parse("1").)',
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
