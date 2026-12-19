import fs from 'node:fs'
import path from 'node:path'
import { describe, expect, it } from 'vite-plus/test'
import { afterText, LspSession } from './lsp-harness'

const EXAMPLE = path.resolve(__dirname, '../../../crates/tsp-core/examples/test.tsp')
const AST = path.resolve(__dirname, '../../../stdlib/std/ast.d.tsp')

function median(values: number[]): number {
  const sorted = [...values].sort((left, right) => left - right)
  return sorted[Math.floor(sorted.length / 2)] ?? 0
}

describe('completion performance', () => {
  it('keeps member, top level and import completion within the millisecond budget', async () => {
    const session = new LspSession()
    await session.initialize()
    const documents: Array<[string, string]> = [
      ['file:///perf-example.tsp', fs.readFileSync(EXAMPLE, 'utf8')],
      ['file:///perf-ast.tsp', fs.readFileSync(AST, 'utf8')],
    ]
    for (const [uri, text] of documents) {
      session.open(uri, text)
    }

    const example = documents[0]![1]
    const ast = documents[1]![1]

    const memberSource = [
      'import { Identifier } from "std/ast"',
      'const id = Identifier.create("test")',
      'id.get',
    ].join('\n')
    const memberUri = 'file:///perf-member.tsp'
    session.open(memberUri, memberSource)
    const topLevelSource = 'const value = 1\nval'
    const topLevelUri = 'file:///perf-top-level.tsp'
    session.open(topLevelUri, topLevelSource)
    const importSource = 'import { Identif } from "std/ast"'
    const importUri = 'file:///perf-import.tsp'
    session.open(importUri, importSource)

    const measure = async (
      uri: string,
      position: { line: number, character: number },
      samples = 5,
    ): Promise<number> => {
      await session.completion(uri, position)
      const timings: number[] = []
      for (let index = 0; index < samples; index += 1) {
        const started = performance.now()
        await session.completion(uri, position)
        timings.push(performance.now() - started)
      }
      return median(timings)
    }

    const memberBudget = 250
    const topLevelBudget = 250
    const importBudget = 250

    const member = await measure(
      memberUri,
      afterText(memberSource, 'id.get', 0),
    )
    const topLevel = await measure(
      topLevelUri,
      afterText(topLevelSource, 'val', 0),
    )
    const importTiming = await measure(
      importUri,
      afterText(importSource, 'Identif', 0),
    )

    expect(example.length).toBeGreaterThan(0)
    expect(ast.length).toBeGreaterThan(0)
    expect(member, 'member completion').toBeLessThan(memberBudget)
    expect(topLevel, 'top level completion').toBeLessThan(topLevelBudget)
    expect(importTiming, 'import completion').toBeLessThan(importBudget)

    await session.close()
  }, 60_000)

  it('completes on the large standard library declaration file within budget', async () => {
    const session = new LspSession()
    await session.initialize()
    const uri = 'file:///perf-ast-member.tsp'
    const source = [
      'import { Identifier } from "std/ast"',
      'const id = Identifier.create("test")',
      'id.',
    ].join('\n')
    session.open(uri, source)
    await session.completion(uri, afterText(source, 'id.', 0))
    const timings: number[] = []
    for (let index = 0; index < 5; index += 1) {
      const started = performance.now()
      await session.completion(uri, afterText(source, 'id.', 0))
      timings.push(performance.now() - started)
    }
    expect(median(timings), 'ast member completion').toBeLessThan(250)
    await session.close()
  }, 60_000)
})
