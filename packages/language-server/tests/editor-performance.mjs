import assert from 'node:assert/strict'
import childProcess from 'node:child_process'
import fs from 'node:fs'
import moduleModule from 'node:module'
import os from 'node:os'
import path from 'node:path'
import perfHooks from 'node:perf_hooks'
import process from 'node:process'
import url from 'node:url'

const { fileURLToPath, pathToFileURL } = url
const { performance } = perfHooks
const require = moduleModule.createRequire(import.meta.url)
const { createMessageConnection, StreamMessageReader, StreamMessageWriter } = require('vscode-languageserver/node')

const server = fileURLToPath(new URL('../dist/bin.cjs', import.meta.url))
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-editor-perf-'))
const child = childProcess.spawn(process.execPath, [server], { stdio: ['pipe', 'pipe', 'inherit'] })
const connection = createMessageConnection(new StreamMessageReader(child.stdout), new StreamMessageWriter(child.stdin))
const uri = pathToFileURL(path.join(root, 'main.tsp')).href
const reports = new Map()
const times = {}
let version = 1
let wake
connection.onNotification('textDocument/publishDiagnostics', (report) => {
  if (report.uri === uri) {
    reports.set(report.version, report)
    wake?.()
  }
})
connection.listen()

async function diagnostics(wanted) {
  if (!reports.has(wanted)) {
    await new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`missing diagnostics for version ${wanted}`)), 60_000)
      wake = () => {
        if (reports.has(wanted)) {
          clearTimeout(timeout)
          wake = undefined
          resolve()
        }
      }
    })
  }
  return reports.get(wanted)
}

async function timed(label, work) {
  const start = performance.now()
  const result = await work()
  ;(times[label] ??= []).push(Math.round((performance.now() - start) * 10) / 10)
  return result
}

async function run() {
  for (let index = 0; index < 96; index++) {
    const fields = Array.from({ length: 16 }, (_, field) => `  field${field}: String = "📦"`).join('\n')
    fs.writeFileSync(path.join(root, `entry${index}.tsp`), `export class Entry${index} {\n${fields}\n}\n`)
  }
  const lines = [
    'import { Entry0 } from "./entry0"',
    'const model = new Entry0()',
    ...Array.from({ length: 320 }, (_, index) => `const name${index} = "📦${index}"`),
    'const use = model.field0',
    'type Wanted = Entr',
  ]
  const member = { line: lines.length - 2, character: 'const use = model.'.length }
  const prefix = { line: lines.length - 1, character: lines.at(-1).length }
  const query = (method, position) => connection.sendRequest(`textDocument/${method}`, { textDocument: { uri }, position })
  const edit = text => connection.sendNotification('textDocument/didChange', { textDocument: { uri, version: ++version }, contentChanges: [{ text }] })
  await connection.sendRequest('initialize', { capabilities: {}, rootUri: pathToFileURL(root).href })
  await connection.sendNotification('initialized', {})
  for (let index = 0; index < 8; index++) {
    const file = path.join(root, `entry${index}.tsp`)
    await connection.sendNotification('textDocument/didOpen', { textDocument: { uri: pathToFileURL(file).href, languageId: 'tsp', version: 1, text: fs.readFileSync(file, 'utf8') } })
  }
  await timed('openToDiagnosticsMs', async () => {
    await connection.sendNotification('textDocument/didOpen', { textDocument: { uri, languageId: 'tsp', version, text: lines.join('\n') } })
    await diagnostics(version)
  })
  for (let index = 0; index < 5; index++) {
    const items = await timed(index ? 'warmImportMs' : 'coldImportMs', () => query('completion', prefix))
    assert(items.items.some(item => item.label === 'Entry95'))
    const members = await timed('memberMs', () => query('completion', member))
    assert(members.items.some(item => item.label === 'field0'))
    const definition = await timed('definitionMs', () => query('definition', { ...member, character: member.character + 2 }))
    assert(definition && JSON.stringify(definition).includes('entry0.tsp'))
  }
  for (let burst = 0; burst < 3; burst++) {
    const started = performance.now()
    await timed('eightEditsToCompletionMs', async () => {
      for (let index = 0; index < 8; index++) {
        await edit(`${lines.join('\n')}\nconst latest${version}: Number = "wrong"`)
      }
      const items = await query('completion', member)
      assert(items.items.some(item => item.label === 'field0'))
    })
    const report = await diagnostics(version)
    assert(report.diagnostics.some(issue => issue.code === 'initializer-type-mismatch'))
    ;(times.eightEditsToDiagnosticsMs ??= []).push(Math.round(performance.now() - started))
  }
  process.stdout.write(`${JSON.stringify(times)}\n`)
  await connection.sendRequest('shutdown')
  await connection.sendNotification('exit')
}

void run().catch((error) => {
  console.error(error)
  process.exitCode = 1
}).finally(() => {
  connection.dispose()
  child.kill()
  fs.rmSync(root, { recursive: true, force: true })
})
