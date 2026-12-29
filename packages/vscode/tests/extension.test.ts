import type * as vscode from 'vscode'
import type {
  CreatedLanguageClient,
  ExtensionPlatform,
  LanguageClientLike,
} from '../src/extension-shared'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import process from 'node:process'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test'
import { RUST_SERVER_ENVIRONMENT_VARIABLES } from '../../language-server/src/rust-server'
import {
  activateExtension,
  crashRestartDelay,
  createWatchedFileBatcher,
  deactivateExtension,
} from '../src/extension-shared'
import {
  createNodePlatform,
  LANGUAGE_SERVER_ENVIRONMENT_VARIABLES,
  resolveServer,
} from '../src/node-platform'

const mocks = vi.hoisted(() => {
  const disposable = () => ({ dispose: vi.fn() })
  return {
    createOutputChannel: vi.fn(() => ({
      appendLine: vi.fn(),
      show: vi.fn(),
      dispose: vi.fn(),
    })),
    createStatusBarItem: vi.fn(() => ({
      text: '',
      tooltip: '',
      command: '',
      show: vi.fn(),
      dispose: vi.fn(),
    })),
    showErrorMessage: vi.fn(),
    registerCommand: vi.fn((_command: string, _handler: () => void | Promise<void>) => disposable()),
    executeCommand: vi.fn(),
    onDidChangeConfiguration: vi.fn(disposable),
    onDidChangeWorkspaceFolders: vi.fn(disposable),
    onDidGrantWorkspaceTrust: vi.fn((_listener: () => void) => disposable()),
    createFileSystemWatcher: vi.fn(() => ({
      onDidCreate: vi.fn(disposable),
      onDidChange: vi.fn(disposable),
      onDidDelete: vi.fn(disposable),
      dispose: vi.fn(),
    })),
    languageClientArgs: [] as unknown[],
    workspace: {
      isTrusted: true,
      workspaceFolders: [] as Array<{ uri: { fsPath: string } }> | undefined,
      getConfiguration: vi.fn(),
    },
  }
})

vi.mock('vscode', () => ({
  commands: {
    executeCommand: mocks.executeCommand,
    registerCommand: mocks.registerCommand,
  },
  FileChangeType: {
    Changed: 2,
    Created: 1,
    Deleted: 3,
  },
  StatusBarAlignment: { Right: 2 },
  window: {
    createOutputChannel: mocks.createOutputChannel,
    createStatusBarItem: mocks.createStatusBarItem,
    showErrorMessage: mocks.showErrorMessage,
  },
  workspace: {
    createFileSystemWatcher: mocks.createFileSystemWatcher,
    getConfiguration: mocks.workspace.getConfiguration,
    get isTrusted() {
      return mocks.workspace.isTrusted
    },
    onDidChangeConfiguration: mocks.onDidChangeConfiguration,
    onDidChangeWorkspaceFolders: mocks.onDidChangeWorkspaceFolders,
    onDidGrantWorkspaceTrust: mocks.onDidGrantWorkspaceTrust,
    get workspaceFolders() {
      return mocks.workspace.workspaceFolders
    },
  },
}))

vi.mock('vscode-languageclient/node', () => ({
  LanguageClient: class {
    constructor(...args: unknown[]) {
      mocks.languageClientArgs.push(args)
    }
  },
  TransportKind: { stdio: 0 },
}))

const SERVER_ENVIRONMENT_VARIABLES = [
  'TSP_LANGUAGE_SERVER_PATH',
  'TSP_LSP_PATH',
  'TSP_RUST_LSP_PATH',
] as const

describe('server resolution security', () => {
  let root: string
  let extensionPath: string
  let workspacePath: string
  let bundled: string

  beforeEach(() => {
    vi.clearAllMocks()
    mocks.languageClientArgs.length = 0
    vi.stubEnv('TSP_LANGUAGE_SERVER_PATH', '')
    vi.stubEnv('TSP_LSP_PATH', '')
    vi.stubEnv('TSP_RUST_LSP_PATH', '')
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-vscode-security-'))
    extensionPath = path.join(root, 'extension')
    workspacePath = path.join(root, 'workspace')
    bundled = path.join(
      extensionPath,
      'server',
      'language-server',
      'bin.cjs',
    )
    fs.mkdirSync(path.dirname(bundled), { recursive: true })
    fs.mkdirSync(workspacePath, { recursive: true })
    fs.writeFileSync(bundled, '')
    mocks.workspace.workspaceFolders = [{ uri: { fsPath: workspacePath } }]
  })

  afterEach(() => {
    vi.unstubAllEnvs()
    fs.rmSync(root, { recursive: true, force: true })
  })

  function context(): vscode.ExtensionContext {
    return { extensionPath } as unknown as vscode.ExtensionContext
  }

  function configure(settings: Record<string, unknown>): void {
    mocks.workspace.getConfiguration.mockReturnValue({
      get: (key: string, fallback: unknown) =>
        Object.hasOwn(settings, key) ? settings[key] : fallback,
    })
  }

  it('ignores configured server path and args in an untrusted workspace', () => {
    const configured = path.join(workspacePath, 'untrusted-server.mjs')
    const environmentServer = path.join(workspacePath, 'environment-server.mjs')
    fs.writeFileSync(configured, '')
    fs.writeFileSync(environmentServer, '')
    vi.stubEnv('TSP_LANGUAGE_SERVER_PATH', environmentServer)
    mocks.workspace.isTrusted = false
    configure({
      'server.args': ['--untrusted-workspace-argument'],
      'server.path': configured,
    })

    const server = resolveServer(context(), false, {
      appendLine: vi.fn(),
    } as unknown as vscode.LogOutputChannel)

    expect(server).toEqual({
      args: [bundled],
      command: process.execPath,
      cwd: workspacePath,
    })
  })

  it('throws for an explicitly configured invalid server path in a trusted workspace', () => {
    const configured = path.join(workspacePath, 'missing-server.mjs')
    mocks.workspace.isTrusted = true
    configure({ 'server.args': [], 'server.path': configured })

    expect(() => resolveServer(context(), true))
      .toThrow(`Configured tsp.server.path could not be resolved: ${configured}`)
  })

  it('strips every Rust override and launches the bundled server in Restricted Mode', async () => {
    vi.stubEnv('TSP_LANGUAGE_SERVER_PATH', path.join(workspacePath, 'host-lsp'))
    vi.stubEnv('TSP_LSP_PATH', path.join(workspacePath, 'host-lsp-2'))
    vi.stubEnv('TSP_RUST_LSP_PATH', path.join(workspacePath, 'host-lsp-3'))
    mocks.workspace.isTrusted = false

    const platform = createNodePlatform()
    await platform.createClient(
      context(),
      { architecture: '', evaluation: '', platform: '' },
      { appendLine: vi.fn() } as unknown as vscode.LogOutputChannel,
      { appendLine: vi.fn() } as unknown as vscode.LogOutputChannel,
    )

    const args = mocks.languageClientArgs[0] as [
      string,
      string,
      { command: string, args: string[], options?: { env?: Record<string, string | undefined> } },
      unknown,
    ]
    const [,, serverOptions] = args
    expect(serverOptions.command).toBe(process.execPath)
    expect(serverOptions.args).toEqual([bundled])
    expect(serverOptions.options?.env?.TSP_BUNDLED_ONLY).toBe('1')
    for (const variable of SERVER_ENVIRONMENT_VARIABLES) {
      expect(serverOptions.options?.env).not.toHaveProperty(variable)
    }
  })
})

describe('language server lifecycle', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mocks.workspace.isTrusted = true
    mocks.workspace.workspaceFolders = []
    mocks.workspace.getConfiguration.mockReturnValue({
      get: (_key: string, fallback: unknown) => fallback,
    })
    mocks.showErrorMessage.mockResolvedValue(undefined)
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('restarts unexpected stops with exponential backoff, then notifies after three retries', async () => {
    vi.useFakeTimers()
    vi.setSystemTime(0)

    const clients: LanguageClientLike[] = []
    const stateListeners: Array<(event: { newState: number }) => void> = []
    const createClient = vi.fn(async (): Promise<CreatedLanguageClient> => {
      const client: LanguageClientLike = {
        sendNotification: vi.fn(async () => {}),
        setTrace: vi.fn(async () => {}),
        start: vi.fn(async () => {}),
        stop: vi.fn(async () => {}),
        onDidChangeState: vi.fn((listener) => {
          stateListeners.push(listener)
          return { dispose: vi.fn() }
        }),
      }
      clients.push(client)
      return { client, description: `test server ${clients.length}` }
    })
    const platform: ExtensionPlatform = {
      createClient,
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({
        architecture: '',
        evaluation: '',
        platform: '',
      })),
      shouldRestartForConfiguration: () => false,
    }
    const context = {
      extensionPath: os.tmpdir(),
      subscriptions: [],
    } as unknown as vscode.ExtensionContext

    const api = await activateExtension(context, platform)
    expect(api.getLanguageServerStatus().state).toBe('running')
    expect(createClient).toHaveBeenCalledTimes(1)

    stateListeners[0]!({ newState: 1 })
    await vi.advanceTimersByTimeAsync(249)
    expect(createClient).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(createClient).toHaveBeenCalledTimes(2)
    expect(clients[0]!.stop).toHaveBeenCalledTimes(1)

    stateListeners[1]!({ newState: 1 })
    await vi.advanceTimersByTimeAsync(500)
    expect(createClient).toHaveBeenCalledTimes(3)

    stateListeners[2]!({ newState: 1 })
    await vi.advanceTimersByTimeAsync(1_000)
    expect(createClient).toHaveBeenCalledTimes(4)

    stateListeners[3]!({ newState: 1 })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(createClient).toHaveBeenCalledTimes(4)
    expect(mocks.showErrorMessage).toHaveBeenCalledTimes(1)
    expect(mocks.showErrorMessage.mock.calls[0]?.[0]).toContain(
      'exited repeatedly (3 crashes within 60 seconds)',
    )
    expect(api.getLanguageServerStatus()).toEqual({
      error: 'TSP language server exited repeatedly (3 crashes within 60 seconds).',
      state: 'failed',
    })

    await deactivateExtension()
  })

  it('computes capped exponential crash restart delays', () => {
    const timestamps: number[] = []
    const now = 1_000

    expect(crashRestartDelay(timestamps, now)).toBe(250)
    expect(crashRestartDelay(timestamps, now + 1)).toBe(500)
    expect(crashRestartDelay(timestamps, now + 2)).toBe(1_000)
    expect(crashRestartDelay(timestamps, now + 3)).toBeUndefined()
  })

  it('restarts when workspace trust is granted', async () => {
    const clients: LanguageClientLike[] = []
    const descriptions: string[] = []
    const customPath = path.join(os.tmpdir(), 'trusted-tsp-server.mjs')
    mocks.workspace.getConfiguration.mockReturnValue({
      get: (key: string, fallback: unknown) =>
        key === 'server.path' ? customPath : fallback,
    })
    const createClient = vi.fn(async (): Promise<CreatedLanguageClient> => {
      const client: LanguageClientLike = {
        sendNotification: vi.fn(async () => {}),
        setTrace: vi.fn(async () => {}),
        start: vi.fn(async () => {}),
        stop: vi.fn(async () => {}),
      }
      clients.push(client)
      const description = clients.length === 1 ? 'bundled' : customPath
      descriptions.push(description)
      return {
        client,
        description,
      }
    })
    const platform: ExtensionPlatform = {
      createClient,
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({
        architecture: '',
        evaluation: '',
        platform: '',
      })),
      shouldRestartForConfiguration: () => false,
    }
    const context = {
      extensionPath: os.tmpdir(),
      subscriptions: [],
    } as unknown as vscode.ExtensionContext

    await activateExtension(context, platform)
    expect(createClient).toHaveBeenCalledTimes(1)
    mocks.workspace.isTrusted = true
    const trustListener = mocks.onDidGrantWorkspaceTrust.mock.calls[0]?.[0]
    expect(trustListener).toBeDefined()
    await trustListener?.()
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(createClient).toHaveBeenCalledTimes(2)
    expect(descriptions[1]).toBe(customPath)
    expect(clients[0]!.stop).toHaveBeenCalledTimes(1)
    await deactivateExtension()
  })

  it('manual restart cancels a pending crash backoff timer', async () => {
    vi.useFakeTimers()
    const stateListeners: Array<(event: { newState: number }) => void> = []
    const clients: LanguageClientLike[] = []
    const createClient = vi.fn(async (): Promise<CreatedLanguageClient> => {
      const client: LanguageClientLike = {
        sendNotification: vi.fn(async () => {}),
        setTrace: vi.fn(async () => {}),
        start: vi.fn(async () => {}),
        stop: vi.fn(async () => {}),
        onDidChangeState: vi.fn((listener) => {
          stateListeners.push(listener)
          return { dispose: vi.fn() }
        }),
      }
      clients.push(client)
      return { client, description: `server-${clients.length}` }
    })
    const platform: ExtensionPlatform = {
      createClient,
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({
        architecture: '',
        evaluation: '',
        platform: '',
      })),
      shouldRestartForConfiguration: () => false,
    }
    const context = {
      extensionPath: os.tmpdir(),
      subscriptions: [],
    } as unknown as vscode.ExtensionContext
    await activateExtension(context, platform)
    stateListeners[0]!({ newState: 1 })
    const restart = mocks.registerCommand.mock.calls
      .find(([command]) => command === 'tsp.restartServer')?.[1]
    await restart?.()
    expect(createClient).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(10_000)
    expect(createClient).toHaveBeenCalledTimes(2)
    await deactivateExtension()
  })

  it('forwards live compilation target changes without restarting the client', async () => {
    const client: LanguageClientLike = {
      sendNotification: vi.fn(async () => {}),
      setTrace: vi.fn(async () => {}),
      start: vi.fn(async () => {}),
      stop: vi.fn(async () => {}),
    }
    let target = {
      architecture: 'x64',
      evaluation: 'runtime',
      platform: 'windows',
    }
    const platform: ExtensionPlatform = {
      createClient: vi.fn(async () => ({
        client,
        description: 'test server',
      })),
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => target),
      shouldRestartForConfiguration: () => false,
    }
    const context = {
      extensionPath: os.tmpdir(),
      subscriptions: [],
    } as unknown as vscode.ExtensionContext

    await activateExtension(context, platform)
    const listener = (mocks.onDidChangeConfiguration.mock.calls[0] as
      | unknown[]
      | undefined)?.[0] as
      | ((event: { affectsConfiguration(section: string): boolean }) => void)
      | undefined
    expect(listener).toBeDefined()

    const changes = [
      {
        section: 'tsp.platform',
        next: { architecture: 'x64', evaluation: 'runtime', platform: 'linux' },
      },
      {
        section: 'tsp.architecture',
        next: { architecture: 'arm64', evaluation: 'runtime', platform: 'linux' },
      },
      {
        section: 'tsp.evaluation',
        next: { architecture: 'arm64', evaluation: '', platform: 'linux' },
      },
    ]
    for (const change of changes) {
      target = change.next
      listener?.({
        affectsConfiguration: section => section === change.section,
      })
      await new Promise(resolve => setTimeout(resolve, 0))
    }

    expect(client.sendNotification).toHaveBeenCalledTimes(3)
    for (const [index, change] of changes.entries()) {
      expect(client.sendNotification).toHaveBeenNthCalledWith(
        index + 1,
        'workspace/didChangeConfiguration',
        { settings: { tsp: change.next } },
      )
    }
    expect(platform.createClient).toHaveBeenCalledTimes(1)
    await deactivateExtension()
  })

  it('does not publish a client when deactivated during an in-flight start', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => {
      release = resolve
    })
    const client: LanguageClientLike = {
      sendNotification: vi.fn(async () => {}),
      setTrace: vi.fn(async () => {}),
      start: vi.fn(async () => {}),
      stop: vi.fn(async () => {}),
    }
    const platform: ExtensionPlatform = {
      createClient: vi.fn(async () => {
        await gate
        return { client, description: 'in-flight' }
      }),
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({
        architecture: '',
        evaluation: '',
        platform: '',
      })),
      shouldRestartForConfiguration: () => false,
    }
    const context = {
      extensionPath: os.tmpdir(),
      subscriptions: [],
    } as unknown as vscode.ExtensionContext
    const activation = activateExtension(context, platform)
    await Promise.resolve()
    await deactivateExtension()
    release()
    await activation
    expect(client.start).not.toHaveBeenCalled()
    expect(client.stop).toHaveBeenCalledTimes(1)
  })
  it('coalesces a restart requested while createClient is pending', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => {
      release = resolve
    })
    const clients: LanguageClientLike[] = []
    const platform: ExtensionPlatform = {
      createClient: vi.fn(async (): Promise<CreatedLanguageClient> => {
        if (clients.length === 0) await gate
        const client: LanguageClientLike = {
          sendNotification: vi.fn(async () => {}),
          setTrace: vi.fn(async () => {}),
          start: vi.fn(async () => {}),
          stop: vi.fn(async () => {}),
        }
        clients.push(client)
        return { client, description: `client-${clients.length}` }
      }),
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({ architecture: '', evaluation: '', platform: '' })),
      shouldRestartForConfiguration: () => false,
    }
    const context = { extensionPath: os.tmpdir(), subscriptions: [] } as unknown as vscode.ExtensionContext
    const activation = activateExtension(context, platform)
    await Promise.resolve()
    const restart = mocks.registerCommand.mock.calls.find(([command]) => command === 'tsp.restartServer')?.[1]
    const pending = restart?.()
    release()
    const api = await activation
    await pending
    expect(clients).toHaveLength(2)
    expect(api.getLanguageServerStatus().state).toBe('running')
    expect(clients[0]!.stop).toHaveBeenCalledTimes(1)
    await deactivateExtension()
  })

  it('coalesces trust grant while client.start is pending', async () => {
    let release!: () => void
    const gate = new Promise<void>((resolve) => {
      release = resolve
    })
    const clients: LanguageClientLike[] = []
    const platform: ExtensionPlatform = {
      createClient: vi.fn(async (): Promise<CreatedLanguageClient> => {
        const client: LanguageClientLike = {
          sendNotification: vi.fn(async () => {}),
          setTrace: vi.fn(async () => {}),
          start: vi.fn(async () => { if (clients.length === 0) await gate }),
          stop: vi.fn(async () => {}),
        }
        clients.push(client)
        return { client, description: `client-${clients.length}` }
      }),
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({ architecture: '', evaluation: '', platform: '' })),
      shouldRestartForConfiguration: () => false,
    }
    const context = { extensionPath: os.tmpdir(), subscriptions: [] } as unknown as vscode.ExtensionContext
    const activation = activateExtension(context, platform)
    await Promise.resolve()
    const trust = mocks.onDidGrantWorkspaceTrust.mock.calls[0]?.[0] as (() => void) | undefined
    trust?.()
    release()
    const api = await activation
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(clients).toHaveLength(2)
    expect(api.getLanguageServerStatus().state).toBe('running')
    await deactivateExtension()
  })

  it('cleans up a client whose start rejects', async () => {
    let count = 0
    let rejected!: LanguageClientLike
    const disposed = vi.fn()
    const platform: ExtensionPlatform = {
      createClient: vi.fn(async (): Promise<CreatedLanguageClient> => {
        count += 1
        const client: LanguageClientLike = {
          sendNotification: vi.fn(async () => {}),
          setTrace: vi.fn(async () => {}),
          start: vi.fn(async () => { if (count === 2) throw new Error('boom') }),
          stop: vi.fn(async () => {}),
        }
        if (count === 2) rejected = client
        return { client, description: `client-${count}`, dispose: count === 2 ? disposed : undefined }
      }),
      isTspConfig: () => false,
      notifyWatchedFile: vi.fn(async uri => ({ uri: uri.toString() })),
      readCompilationTarget: vi.fn(async () => ({ architecture: '', evaluation: '', platform: '' })),
      shouldRestartForConfiguration: () => false,
    }
    const context = { extensionPath: os.tmpdir(), subscriptions: [] } as unknown as vscode.ExtensionContext
    await activateExtension(context, platform)
    const restart = mocks.registerCommand.mock.calls.find(([command]) => command === 'tsp.restartServer')?.[1]
    await restart?.()
    expect(rejected.stop).toHaveBeenCalledTimes(1)
    expect(disposed).toHaveBeenCalledTimes(1)
    await deactivateExtension()
  })
})

describe('watched file notifications', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('debounces and coalesces a burst into one notification', async () => {
    vi.useFakeTimers()
    const notify = vi.fn(async (uri: vscode.Uri) => ({
      uri: uri.toString(),
    }))
    const send = vi.fn(async () => {})
    const refresh = vi.fn(async () => {})
    const batcher = createWatchedFileBatcher({
      delay: 75,
      isConfig: () => false,
      log: vi.fn(),
      notify,
      refresh,
      send,
    })
    const uri = (value: string): vscode.Uri =>
      ({ toString: () => value }) as unknown as vscode.Uri
    const first = uri('file:///workspace/first.tsp')
    const second = uri('file:///workspace/second.tsp')
    const Created = 1 as vscode.FileChangeType
    const Changed = 2 as vscode.FileChangeType

    batcher.add(first, Created)
    await vi.advanceTimersByTimeAsync(40)
    batcher.add(first, Changed)
    batcher.add(second, Created)
    await vi.advanceTimersByTimeAsync(74)
    expect(send).not.toHaveBeenCalled()

    await vi.advanceTimersByTimeAsync(1)
    expect(notify).toHaveBeenCalledTimes(2)
    expect(send).toHaveBeenCalledTimes(1)
    expect(send).toHaveBeenCalledWith([
      { type: Changed, uri: 'file:///workspace/first.tsp' },
      { type: Created, uri: 'file:///workspace/second.tsp' },
    ])
    expect(refresh).not.toHaveBeenCalled()
    batcher.dispose()
  })

  it('drops pending and post-dispose notifications', async () => {
    vi.useFakeTimers()
    const notify = vi.fn(async (uri: vscode.Uri) => ({ uri: uri.toString() }))
    const send = vi.fn(async () => {})
    const batcher = createWatchedFileBatcher({
      delay: 10,
      isConfig: () => false,
      log: vi.fn(),
      notify,
      refresh: vi.fn(async () => {}),
      send,
    })
    const uri = ({ toString: () => 'file:///workspace/disposed.tsp' }) as unknown as vscode.Uri
    batcher.add(uri, 1 as vscode.FileChangeType)
    batcher.dispose()
    await vi.advanceTimersByTimeAsync(20)
    await batcher.flush()
    batcher.add(uri, 2 as vscode.FileChangeType)
    expect(notify).not.toHaveBeenCalled()
    expect(send).not.toHaveBeenCalled()
  })
})

describe('server environment contract', () => {
  it('keeps the VS Code and Rust launcher override priority aligned', () => {
    expect(LANGUAGE_SERVER_ENVIRONMENT_VARIABLES).toEqual(
      SERVER_ENVIRONMENT_VARIABLES,
    )
    expect(RUST_SERVER_ENVIRONMENT_VARIABLES).toEqual(
      LANGUAGE_SERVER_ENVIRONMENT_VARIABLES,
    )
  })
})
