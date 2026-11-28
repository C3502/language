import bufferModule from 'node:buffer'

import child_process from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import url from 'node:url'
import { describe, expect, it } from 'vite-plus/test'

const SERVER_PATH = path.resolve(__dirname, '../dist/bin.cjs')
const URI = 'file:///language-server-test.tsp'

describe('tsp language server', () => {
  it('serves diagnostics and queries over stdio', async () => {
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: 'const value = ;',
        },
      }),
      notification('textDocument/didChange', {
        textDocument: {
          uri: URI,
          version: 2,
        },
        contentChanges: [
          {
            range: {
              start: { line: 0, character: 14 },
              end: { line: 0, character: 15 },
            },
            text: '1;\nconst copy = value;\n',
          },
        ],
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: { line: 1, character: 14 },
      }),
      request(3, 'textDocument/references', {
        textDocument: { uri: URI },
        position: { line: 0, character: 7 },
        context: { includeDeclaration: true },
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.textDocumentSync?.change,
    ).toBe(2)
    expect(initialize?.result?.serverInfo?.name).toBe(
      'tsp-language-server',
    )

    const diagnostics = output.filter(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics).toHaveLength(2)
    expect(diagnostics[0]?.params?.diagnostics?.length).toBeGreaterThan(0)
    expect(
      diagnostics[0]?.params?.diagnostics?.[0]?.data?.phase,
    ).toBe('parse')
    expect(diagnostics[0]?.params?.diagnostics?.[0]?.code).toBe(
      'parse-error',
    )
    expect(diagnostics[1]?.params?.diagnostics).toEqual([])

    const hover = output.find(message => message.id === 2)
    expect(hover?.result?.contents?.value).toContain('value')

    const references = output.find(message => message.id === 3)
    expect(references?.result).toHaveLength(2)

    const shutdown = output.find(message => message.id === 4)
    expect(shutdown?.result).toBeNull()
  }, 15_000)

  it('publishes stable diagnostic codes and phases', async () => {
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text: 'const value = maybe!;\n',
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.code).toBe(
      'removed-syntax',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.data?.phase).toBe(
      'parse',
    )
  }, 15_000)

  it('keeps analysis available for validation errors', async () => {
    const text = [
      'class Box {',
      '  value: Number;',
      '  value: String;',
      '}',
      'const box = new Box();',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(3, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Box'),
      }),
      request(4, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.code).toBe(
      'duplicate-member',
    )
    expect(diagnostics?.params?.diagnostics?.[0]?.data?.phase).toBe(
      'validate',
    )

    const symbols = output.find(message => message.id === 2)
    expect(symbols?.result?.[0]?.name).toBe('Box')
    const hover = output.find(message => message.id === 3)
    expect(hover?.result?.contents?.value).toContain('Box')
  }, 15_000)

  it('resolves type aliases and document highlights', async () => {
    const text = [
      'type Value = Number;',
      'const first: Value = 1;',
      'const copy: Value = first;',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/hover', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 1),
      }),
      request(3, 'textDocument/definition', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 2),
      }),
      request(4, 'textDocument/documentHighlight', {
        textDocument: { uri: URI },
        position: positionOf(text, 'Value', 2),
      }),
      request(5, 'textDocument/documentSymbol', {
        textDocument: { uri: URI },
      }),
      request(6, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.documentHighlightProvider,
    ).toBe(true)

    const hover = output.find(message => message.id === 2)
    expect(hover?.result?.contents?.value).toContain('type alias `Value`')

    const definition = output.find(message => message.id === 3)
    expect(definition?.result?.range?.start).toEqual({
      line: 0,
      character: 5,
    })

    const highlights = output.find(message => message.id === 4)
    expect(highlights?.result).toHaveLength(3)
    expect(highlights?.result?.every(
      (highlight: { kind?: number }) => highlight.kind === 1,
    )).toBe(true)

    const symbols = output.find(message => message.id === 5)
    expect(symbols?.result?.[0]?.name).toBe('Value')
    expect(symbols?.result?.[0]?.kind).toBe(11)
  }, 15_000)

  it('resolves definitions across imported files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-'))
    const modelsPath = path.join(directory, 'models.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    fs.writeFileSync(modelsPath, 'export const answer = 42;\n')
    fs.writeFileSync(
      mainPath,
      'import { answer } from "./models";\nconst copy = answer;\n',
    )

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: fs.readFileSync(mainPath, 'utf8'),
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: { line: 1, character: 14 },
        }),
        request(3, 'shutdown'),
        notification('exit', {}),
      ])

      const definition = output.find(message => message.id === 2)
      expect(definition?.result?.uri).toBe(url.pathToFileURL(modelsPath).href)
      expect(definition?.result?.range?.start?.line).toBe(0)
      expect(definition?.result?.range?.start?.character).toBe(13)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('resolves imported type aliases across files', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-types-'))
    const typesPath = path.join(directory, 'types.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import type { Value } from "./types";',
      'const list: Value<String> = [];',
      '',
    ].join('\n')
    fs.writeFileSync(typesPath, 'export type Value<T> = Array<T>;\n')
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'Value', 1),
        }),
        request(3, 'textDocument/hover', {
          textDocument: { uri: mainUri },
          position: positionOf(text, 'Value', 1),
        }),
        request(4, 'shutdown'),
        notification('exit', {}),
      ])

      const definition = output.find(message => message.id === 2)
      expect(definition?.result?.uri).toBe(url.pathToFileURL(typesPath).href)
      expect(definition?.result?.range?.start).toEqual({
        line: 0,
        character: 12,
      })

      const hover = output.find(message => message.id === 3)
      expect(hover?.result?.contents?.value).toContain('type alias `Value`')
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('follows default, renamed, and star re-exports', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-reexport-'))
    const basePath = path.join(directory, 'base.tsp')
    const barrelPath = path.join(directory, 'barrel.tsp')
    const starPath = path.join(directory, 'star.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const baseUri = url.pathToFileURL(basePath).href
    const mainText = [
      'import make from "./base";',
      'import { create, renamed } from "./barrel";',
      'import { answer as starred } from "./star";',
      'const values = [renamed, starred];',
      'const created = create;',
      'const direct = make;',
      '',
    ].join('\n')
    fs.writeFileSync(
      basePath,
      'export const answer = 42;\nexport default function create(): Number { return answer; }\n',
    )
    fs.writeFileSync(
      barrelPath,
      'export { answer as renamed } from "./base";\nexport { default as create } from "./base";\n',
    )
    fs.writeFileSync(starPath, 'export * from "./base";\n')
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: mainText,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'renamed'),
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'starred'),
        }),
        request(4, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'create'),
        }),
        request(5, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'make'),
        }),
        request(6, 'shutdown'),
        notification('exit', {}),
      ])

      const renamed = output.find(message => message.id === 2)
      expect(renamed?.result?.uri).toBe(baseUri)
      expect(renamed?.result?.range?.start?.line).toBe(0)

      const starred = output.find(message => message.id === 3)
      expect(starred?.result?.uri).toBe(baseUri)
      expect(starred?.result?.range?.start?.line).toBe(0)

      const reexportedDefault = output.find(message => message.id === 4)
      expect(reexportedDefault?.result?.uri).toBe(baseUri)
      expect(reexportedDefault?.result?.range?.start?.line).toBe(1)

      const defaultImport = output.find(message => message.id === 5)
      expect(defaultImport?.result?.uri).toBe(baseUri)
      expect(defaultImport?.result?.range?.start?.line).toBe(1)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('keeps star re-exports free of defaults and ambiguity', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-star-'))
    const firstPath = path.join(directory, 'first.tsp')
    const secondPath = path.join(directory, 'second.tsp')
    const starPath = path.join(directory, 'star.tsp')
    const conflictPath = path.join(directory, 'conflict.tsp')
    const resolvedPath = path.join(directory, 'resolved.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const firstUri = url.pathToFileURL(firstPath).href
    const mainText = [
      'import starDefault from "./star";',
      'import { shared as conflictShared } from "./conflict";',
      'import { shared as resolvedShared } from "./resolved";',
      'const values = [starDefault, conflictShared, resolvedShared];',
      '',
    ].join('\n')
    fs.writeFileSync(
      firstPath,
      'export const shared = 1;\nexport default function first(): Number { return shared; }\n',
    )
    fs.writeFileSync(secondPath, 'export const shared = 2;\n')
    fs.writeFileSync(starPath, 'export * from "./first";\n')
    fs.writeFileSync(
      conflictPath,
      'export * from "./first";\nexport * from "./second";\n',
    )
    fs.writeFileSync(
      resolvedPath,
      'export * from "./first";\nexport * from "./second";\nexport { shared } from "./first";\n',
    )
    fs.writeFileSync(mainPath, mainText)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text: mainText,
          },
        }),
        request(2, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'starDefault'),
        }),
        request(3, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'conflictShared'),
        }),
        request(4, 'textDocument/definition', {
          textDocument: { uri: mainUri },
          position: positionOf(mainText, 'resolvedShared'),
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      expect(output.find(message => message.id === 2)?.result).toBeNull()
      expect(output.find(message => message.id === 3)?.result).toBeNull()
      const resolved = output.find(message => message.id === 4)
      expect(resolved?.result?.uri).toBe(firstUri)
      expect(resolved?.result?.range?.start?.line).toBe(0)
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('provides folding ranges and module document links', async () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-lsp-links-'))
    const modulePath = path.join(directory, 'module.tsp')
    const mainPath = path.join(directory, 'main.tsp')
    const mainUri = url.pathToFileURL(mainPath).href
    const text = [
      'import { value } from "./module";',
      '',
      'class Box {',
      '  method(): Number {',
      '    return value;',
      '  }',
      '}',
      '',
    ].join('\n')
    fs.writeFileSync(modulePath, 'export const value = 1;\n')
    fs.writeFileSync(mainPath, text)

    try {
      const output = await runSession([
        request(1, 'initialize', {
          processId: null,
          rootUri: null,
          capabilities: {},
          workspaceFolders: null,
        }),
        notification('initialized', {}),
        notification('textDocument/didOpen', {
          textDocument: {
            uri: mainUri,
            version: 1,
            languageId: 'tsp',
            text,
          },
        }),
        request(2, 'textDocument/foldingRange', {
          textDocument: { uri: mainUri },
        }),
        request(3, 'textDocument/documentLink', {
          textDocument: { uri: mainUri },
        }),
        request(4, 'textDocument/selectionRange', {
          textDocument: { uri: mainUri },
          positions: [{ line: 4, character: 12 }],
        }),
        request(5, 'shutdown'),
        notification('exit', {}),
      ])

      const initialize = output.find(message => message.id === 1)
      expect(initialize?.result?.capabilities?.foldingRangeProvider).toBe(true)
      expect(initialize?.result?.capabilities?.selectionRangeProvider).toBe(true)
      expect(
        initialize?.result?.capabilities?.documentLinkProvider,
      ).toEqual({ resolveProvider: false })

      const folding = output.find(message => message.id === 2)
      expect(folding?.result).toContainEqual({
        startLine: 2,
        endLine: 6,
        kind: 'region',
      })
      expect(folding?.result).toContainEqual({
        startLine: 3,
        endLine: 5,
        kind: 'region',
      })

      const links = output.find(message => message.id === 3)
      expect(links?.result?.[0]?.target).toBe(
        url.pathToFileURL(modulePath).href,
      )
      expect(links?.result?.[0]?.range?.start).toEqual(
        positionOf(text, '"./module"'),
      )

      const selection = output.find(message => message.id === 4)
      expect(selection?.result?.[0]?.range?.start).toEqual({
        line: 4,
        character: 11,
      })
      expect(selection?.result?.[0]?.parent?.range).toBeDefined()
    }
    finally {
      fs.rmSync(directory, { recursive: true, force: true })
    }
  }, 15_000)

  it('provides signature help for unfinished calls', async () => {
    const text = [
      'function greet(name: String, times?: Number): void {}',
      'greet(',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: { line: 1, character: 6 },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const initialize = output.find(message => message.id === 1)
    expect(
      initialize?.result?.capabilities?.signatureHelpProvider
        ?.triggerCharacters,
    ).toEqual(['(', ','])

    const signature = output.find(message => message.id === 2)
    expect(signature?.result?.activeSignature).toBe(0)
    expect(signature?.result?.activeParameter).toBe(0)
    expect(signature?.result?.signatures?.[0]?.label).toContain(
      'greet(name: String',
    )
  }, 15_000)

  it('selects the overload that accepts the active parameter', async () => {
    const text = [
      'function format(value: String): String { return value }',
      'function format(value: String, width: Number): String { return value }',
      'format("x", ',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'textDocument/signatureHelp', {
        textDocument: { uri: URI },
        position: { line: 2, character: 'format("x", '.length },
      }),
      request(3, 'shutdown'),
      notification('exit', {}),
    ])

    const signature = output.find(message => message.id === 2)
    expect(signature?.result?.signatures).toHaveLength(2)
    expect(signature?.result?.activeSignature).toBe(1)
    expect(signature?.result?.activeParameter).toBe(1)
  }, 15_000)

  it('publishes interface contract diagnostics', async () => {
    const text = [
      'interface Entity { id: Number }',
      'class User implements Entity {}',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    expect(
      diagnostics?.params?.diagnostics?.[0]?.code,
    ).toBe('implements-member-missing')
  }, 15_000)

  it('publishes access-control and exhaustiveness diagnostics', async () => {
    const text = [
      'class Vault {',
      '  private secret: Number = 1',
      '}',
      'const vault = new Vault()',
      'vault.secret',
      'enum Direction { Up = 0, Down = 1 }',
      'function pick(direction: Direction): Number {',
      '  return match (direction) { Direction.Up => 1 }',
      '}',
      '',
    ].join('\n')
    const output = await runSession([
      request(1, 'initialize', {
        processId: null,
        rootUri: null,
        capabilities: {},
        workspaceFolders: null,
      }),
      notification('initialized', {}),
      notification('textDocument/didOpen', {
        textDocument: {
          uri: URI,
          version: 1,
          languageId: 'tsp',
          text,
        },
      }),
      request(2, 'shutdown'),
      notification('exit', {}),
    ])

    const diagnostics = output.find(
      message =>
        message.method === 'textDocument/publishDiagnostics',
    )
    const codes = diagnostics?.params?.diagnostics?.map(
      (diagnostic: { code?: string }) => diagnostic.code,
    )
    expect(codes).toContain('private-member-access')
    expect(codes).toContain('non-exhaustive-match')
  }, 15_000)
})

function positionOf(source: string, text: string, occurrence = 0): {
  line: number
  character: number
} {
  let offset = -1
  for (let index = 0; index <= occurrence; index += 1) {
    offset = source.indexOf(text, offset + 1)
  }
  const lines = source.slice(0, offset).split('\n')
  return {
    line: lines.length - 1,
    character: lines.at(-1)?.length ?? 0,
  }
}

interface JsonRpcMessage {
  jsonrpc?: string
  id?: number
  method?: string
  result?: any
  params?: any
}

function request(
  id: number,
  method: string,
  params?: unknown,
): JsonRpcMessage {
  return {
    jsonrpc: '2.0',
    id,
    method,
    ...(params === undefined ? {} : { params }),
  }
}

function notification(
  method: string,
  params?: unknown,
): JsonRpcMessage {
  return {
    jsonrpc: '2.0',
    method,
    ...(params === undefined ? {} : { params }),
  }
}

async function runSession(
  messages: JsonRpcMessage[],
): Promise<JsonRpcMessage[]> {
  const child = child_process.spawn(process.execPath, [SERVER_PATH], {
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  const output = collectMessages(child)
  const stderr: bufferModule.Buffer[] = []
  child.stderr.on('data', (chunk: bufferModule.Buffer) => stderr.push(chunk))

  for (const message of messages) {
    child.stdin.write(encodeMessage(message))
  }

  const exit = await waitForExit(child)
  expect(exit.code, bufferModule.Buffer.concat(stderr).toString()).toBe(0)
  return output
}

function collectMessages(
  child: child_process.ChildProcessWithoutNullStreams,
): Promise<JsonRpcMessage[]> {
  return new Promise((resolve, reject) => {
    const chunks: bufferModule.Buffer[] = []
    child.stdout.on('data', (chunk: bufferModule.Buffer) => chunks.push(chunk))
    child.on('error', reject)
    child.on('close', () => {
      try {
        resolve(parseMessages(bufferModule.Buffer.concat(chunks)))
      }
      catch (error) {
        reject(error)
      }
    })
  })
}

function waitForExit(
  child: child_process.ChildProcessWithoutNullStreams,
): Promise<{ code: number | null }> {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error('language server did not exit within 10 seconds'))
    }, 10_000)
    child.on('error', (error) => {
      clearTimeout(timeout)
      reject(error)
    })
    child.on('close', (code) => {
      clearTimeout(timeout)
      resolve({ code })
    })
  })
}

function encodeMessage(message: JsonRpcMessage): bufferModule.Buffer {
  const body = JSON.stringify(message)
  return bufferModule.Buffer.from(
    `Content-Length: ${bufferModule.Buffer.byteLength(body)}\r\n\r\n${body}`,
  )
}

function parseMessages(buffer: bufferModule.Buffer): JsonRpcMessage[] {
  const messages: JsonRpcMessage[] = []
  let offset = 0
  while (offset < buffer.length) {
    const headerEnd = buffer.indexOf('\r\n\r\n', offset)
    if (headerEnd === -1) {
      throw new Error('missing LSP header terminator')
    }
    const header = buffer.subarray(offset, headerEnd).toString()
    const length = Number(
      /Content-Length:\s*(\d+)/i.exec(header)?.[1],
    )
    if (!Number.isFinite(length)) {
      throw new TypeError(`missing Content-Length in ${header}`)
    }
    const bodyStart = headerEnd + 4
    const bodyEnd = bodyStart + length
    messages.push(
      JSON.parse(buffer.subarray(bodyStart, bodyEnd).toString()),
    )
    offset = bodyEnd
  }
  return messages
}
