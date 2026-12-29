import type { ResolvedCompilationTarget } from './config'
import * as vscode from 'vscode'

export interface LanguageClientLike {
  start(): Promise<void>
  stop(): Promise<void>
  setTrace(trace: number): Promise<void>
  sendNotification(method: string, params?: unknown): Promise<void>
  onDidChangeState?(listener: (event: { newState: number }) => void): { dispose(): void }
}

export interface CreatedLanguageClient {
  client: LanguageClientLike
  description: string
  dispose?(): void
}

export interface ExtensionPlatform {
  createClient(
    context: vscode.ExtensionContext,
    initializationOptions: ResolvedCompilationTarget,
    outputChannel: vscode.LogOutputChannel,
    traceOutputChannel: vscode.LogOutputChannel,
  ): Promise<CreatedLanguageClient>
  readCompilationTarget(): Promise<ResolvedCompilationTarget>
  notifyWatchedFile(
    uri: vscode.Uri,
    type: vscode.FileChangeType,
  ): Promise<{ uri: string }>
  isTspConfig(uri: vscode.Uri): boolean
  shouldRestartForConfiguration(event: vscode.ConfigurationChangeEvent): boolean
}

let activeClient: LanguageClientLike | undefined
let activeClientDisposer: (() => void) | undefined
let outputChannel: vscode.LogOutputChannel | undefined
let traceOutputChannel: vscode.LogOutputChannel | undefined
let statusBarItem: vscode.StatusBarItem | undefined
let platform: ExtensionPlatform | undefined
let restartWorkerPromise: Promise<void> | undefined
let restartRequested = false
let deactivated = false
let consecutiveStartFailures = 0
let languageServerState: LanguageServerState = 'stopped'
let languageServerError: string | undefined

const WATCHED_FILE_PATTERNS = [
  '**/*.tsp',
  '**/tspconfig.json',
  '**/tspconfig.jsonc',
] as const
const MAX_CONSECUTIVE_START_FAILURES = 10
const WATCHED_FILE_DEBOUNCE_MS = 75
const MAX_CRASH_RESTARTS = 3
const CRASH_RESTART_WINDOW_MS = 60_000
const CRASH_RESTART_BASE_DELAY_MS = 250

type TimerHandle = ReturnType<typeof setTimeout>
let crashRestartTimestamps: number[] = []
let crashRestartTimer: TimerHandle | undefined
let crashStateDisposer: (() => void) | undefined
let trustGrantDisposable: { dispose(): void } | undefined
let sessionGeneration = 0
let watchedFileBatcher: WatchedFileBatcher | undefined

export function crashRestartDelay(
  timestamps: number[],
  now = Date.now(),
): number | undefined {
  const recent = timestamps.filter(time => now - time < CRASH_RESTART_WINDOW_MS)
  if (recent.length >= MAX_CRASH_RESTARTS) return undefined
  const attempt = recent.length
  recent.push(now)
  timestamps.splice(0, timestamps.length, ...recent)
  return CRASH_RESTART_BASE_DELAY_MS * (2 ** attempt)
}

export interface WatchedFileBatcher {
  add(uri: vscode.Uri, type: vscode.FileChangeType): void
  flush(): Promise<void>
  dispose(): void
}

export function createWatchedFileBatcher(options: {
  delay?: number
  notify(uri: vscode.Uri, type: vscode.FileChangeType): Promise<{ uri: string }>
  send(changes: { uri: string, type: vscode.FileChangeType }[],): Promise<void>
  refresh(): Promise<void>
  isConfig(uri: vscode.Uri): boolean
  log(message: string): void
}): WatchedFileBatcher {
  const pending = new Map<string, { uri: vscode.Uri, type: vscode.FileChangeType }>()
  let refreshConfiguration = false
  let timer: TimerHandle | undefined
  let disposed = false
  let inFlight: Promise<void> = Promise.resolve()

  const flush = (): Promise<void> => {
    if (timer) clearTimeout(timer)
    timer = undefined
    inFlight = inFlight.then(async () => {
      if (disposed || pending.size === 0) return
      const entries = [...pending.values()]
      pending.clear()
      const refresh = refreshConfiguration
      refreshConfiguration = false
      try {
        const changes = await Promise.all(entries.map(async ({ uri, type }) => ({
          uri: (await options.notify(uri, type)).uri,
          type,
        })))
        if (disposed) return
        await options.send(changes)
        if (!disposed && refresh) await options.refresh()
      }
      catch (error) {
        if (!disposed) options.log(`Failed to forward watched file changes: ${formatError(error)}`)
      }
    })
    return inFlight
  }

  return {
    add(uri, type) {
      if (disposed) return
      const key = uri.toString()
      pending.set(key, { uri, type })
      if (options.isConfig(uri)) refreshConfiguration = true
      if (timer) clearTimeout(timer)
      timer = setTimeout(() => {
        timer = undefined
        void flush()
      }, options.delay ?? WATCHED_FILE_DEBOUNCE_MS)
    },
    flush,
    dispose() {
      disposed = true
      if (timer) clearTimeout(timer)
      timer = undefined
      pending.clear()
      refreshConfiguration = false
    },
  }
}

export type LanguageServerState = 'stopped' | 'starting' | 'running' | 'failed'

export interface TspExtensionApi {
  getLanguageServerStatus(): LanguageServerStatus
}

export interface LanguageServerStatus {
  state: LanguageServerState
  error?: string
}

export async function activateExtension(
  context: vscode.ExtensionContext,
  extensionPlatform: ExtensionPlatform,
): Promise<TspExtensionApi> {
  deactivated = false
  crashRestartTimestamps = []
  if (crashRestartTimer) clearTimeout(crashRestartTimer)
  crashRestartTimer = undefined
  platform = extensionPlatform
  outputChannel = vscode.window.createOutputChannel('TSP Language Server', {
    log: true,
  })
  const trust = (vscode.workspace as typeof vscode.workspace & {
    onDidGrantWorkspaceTrust?(listener: () => void): { dispose(): void }
  }).onDidGrantWorkspaceTrust
  trustGrantDisposable = trust?.(() => {
    if (!deactivated) {
      void restartServer(context)
    }
  })
  traceOutputChannel = vscode.window.createOutputChannel(
    'TSP Language Server Trace',
    { log: true },
  )
  statusBarItem = vscode.window.createStatusBarItem(
    vscode.StatusBarAlignment.Right,
    90,
  )
  statusBarItem.command = 'tsp.showServerOutput'
  statusBarItem.show()
  watchedFileBatcher = createWatchedFileBatcher({
    notify: async (uri, type) => {
      if (!platform) throw new Error('TSP platform is not initialized')
      return platform.notifyWatchedFile(uri, type)
    },
    send: async (changes) => {
      if (activeClient) await activeClient.sendNotification('workspace/didChangeWatchedFiles', { changes })
    },
    refresh: async () => {
      if (activeClient) await refreshConfiguration(activeClient)
    },
    isConfig: uri => platform?.isTspConfig(uri) ?? false,
    log,
  })

  context.subscriptions.push(
    outputChannel,
    traceOutputChannel,
    statusBarItem,
    { dispose: () => watchedFileBatcher?.dispose() },
    ...watchProjectFiles(),
    vscode.commands.registerCommand('tsp.restartServer', () =>
      restartServer(context)),
    vscode.commands.registerCommand('tsp.showServerOutput', () =>
      outputChannel?.show(true)),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (platform?.shouldRestartForConfiguration(event)) {
        void restartServer(context)
      }
      if (
        event.affectsConfiguration('tsp.platform')
        || event.affectsConfiguration('tsp.architecture')
        || event.affectsConfiguration('tsp.evaluation')
      ) {
        if (activeClient) void refreshConfiguration(activeClient)
      }
      if (event.affectsConfiguration('tsp.trace.server')) {
        void updateTraceLevel(activeClient)
      }
    }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      void restartServer(context)
    }),
  )

  await restartServer(context)

  return {
    getLanguageServerStatus: () => ({
      state: languageServerState,
      ...(languageServerError ? { error: languageServerError } : {}),
    }),
  }
}

function watchProjectFiles(): vscode.Disposable[] {
  return WATCHED_FILE_PATTERNS.map((pattern) => {
    const watcher = vscode.workspace.createFileSystemWatcher(pattern)
    watcher.onDidCreate(uri =>
      enqueueWatchedFile(uri, vscode.FileChangeType.Created))
    watcher.onDidChange(uri =>
      enqueueWatchedFile(uri, vscode.FileChangeType.Changed))
    watcher.onDidDelete(uri =>
      enqueueWatchedFile(uri, vscode.FileChangeType.Deleted))
    return watcher
  })
}

function enqueueWatchedFile(uri: vscode.Uri, type: vscode.FileChangeType): void {
  if (!watchedFileBatcher || languageServerState !== 'running') return
  watchedFileBatcher.add(uri, type)
}

export async function deactivateExtension(): Promise<void> {
  deactivated = true
  sessionGeneration += 1
  try {
    if (crashRestartTimer) clearTimeout(crashRestartTimer)
    crashRestartTimer = undefined
    watchedFileBatcher?.dispose()
    watchedFileBatcher = undefined
    trustGrantDisposable?.dispose()
    trustGrantDisposable = undefined
    restartRequested = false
    await stopActiveClient('deactivate')
  }
  finally {
    // Clear every piece of restart/recovery state so an in-flight restart
    // loop cannot resurrect a client after disposal.
    restartRequested = false
    consecutiveStartFailures = 0
    languageServerState = 'stopped'
    languageServerError = undefined
  }
}

async function stopActiveClient(reason: string): Promise<void> {
  const client = activeClient
  const disposeClient = activeClientDisposer
  activeClient = undefined
  activeClientDisposer = undefined
  crashStateDisposer?.()
  crashStateDisposer = undefined
  if (!client && !disposeClient) {
    return
  }
  if (client) {
    log(`Stopping TSP language server (${reason})`)
  }
  try {
    if (client) {
      await client.stop()
    }
  }
  catch (error) {
    log(`Failed to stop TSP language server: ${formatError(error)}`)
  }
  finally {
    try {
      disposeClient?.()
    }
    catch (error) {
      log(`Failed to dispose TSP language client: ${formatError(error)}`)
    }
  }
}

async function startServer(context: vscode.ExtensionContext): Promise<boolean> {
  if (deactivated) {
    return false
  }
  const currentPlatform = platform
  if (!currentPlatform || !outputChannel || !traceOutputChannel) {
    languageServerState = 'failed'
    languageServerError = 'The TSP language server platform was not initialized.'
    setStatus('$(error) TSP', languageServerError)
    return false
  }

  languageServerState = 'starting'
  languageServerError = undefined
  setStatus('$(sync~spin) TSP', 'Starting TSP language server')
  const generation = sessionGeneration
  let created: CreatedLanguageClient | undefined

  try {
    const initializationOptions = await currentPlatform.readCompilationTarget()
    created = await currentPlatform.createClient(
      context,
      initializationOptions,
      outputChannel,
      traceOutputChannel,
    )
    if (deactivated || generation !== sessionGeneration || restartRequested) {
      await created.client.stop().catch(() => {})
      created.dispose?.()
      return false
    }
    const started = created
    log(`Starting TSP language server through ${started.description}`)
    await started.client.start()
    if (deactivated || generation !== sessionGeneration || restartRequested) {
      await started.client.stop().catch(() => {})
      started.dispose?.()
      return false
    }
    activeClient = started.client
    activeClientDisposer = started.dispose
    crashStateDisposer = started.client.onDidChangeState?.((event) => {
      if (event.newState === 1 && activeClient === started.client && languageServerState === 'running') {
        void handleUnexpectedStop(context)
      }
    })?.dispose
    languageServerState = 'running'
    languageServerError = undefined
    consecutiveStartFailures = 0
    await updateTraceLevel(started.client)
    if (deactivated || generation !== sessionGeneration || restartRequested) {
      await stopActiveClient('stale start')
      return false
    }
    setStatus('$(check) TSP', 'TSP language server is running')
    log('TSP language server started')
    return true
  }
  catch (error) {
    if (created) {
      await created.client.stop().catch(() => {})
      try {
        created.dispose?.()
      }
      catch (disposeError) {
        log(`Failed to dispose rejected TSP language client: ${formatError(disposeError)}`)
      }
    }
    if (deactivated || generation !== sessionGeneration || restartRequested) {
      return false
    }
    await stopActiveClient('start failure')
    const message = formatError(error)
    consecutiveStartFailures = Math.min(
      consecutiveStartFailures + 1,
      MAX_CONSECUTIVE_START_FAILURES,
    )
    languageServerState = 'failed'
    languageServerError = message
    setStatus(
      '$(error) TSP',
      `TSP language server failed to start (consecutive failures: ${consecutiveStartFailures})`,
    )
    log(
      `Failed to start TSP language server (consecutive failure ${consecutiveStartFailures}): ${message}`,
    )
    void vscode.window
      .showErrorMessage(
        `TSP language server failed to start: ${message}`,
        'Show Output',
        'Open Settings',
      )
      .then((selection) => {
        if (selection === 'Show Output') {
          outputChannel?.show(true)
        }
        else if (selection === 'Open Settings') {
          void vscode.commands.executeCommand(
            'workbench.action.openSettings',
            'tsp.server.path',
          )
        }
      })
    return false
  }
}

async function handleUnexpectedStop(context: vscode.ExtensionContext): Promise<void> {
  if (deactivated) return
  const delay = crashRestartDelay(crashRestartTimestamps)
  log(`TSP language server stopped unexpectedly${delay === undefined ? '; restart budget exhausted' : `; restarting in ${delay}ms`}`)
  if (delay === undefined) {
    languageServerState = 'failed'
    languageServerError = 'TSP language server exited repeatedly (3 crashes within 60 seconds).'
    setStatus('$(error) TSP', languageServerError)
    const selection = await vscode.window.showErrorMessage(
      languageServerError,
      'Restart',
      'Show Output',
    )
    if (selection === 'Restart') {
      crashRestartTimestamps = []
      await restartServer(context)
    }
    else if (selection === 'Show Output') {
      outputChannel?.show(true)
    }
    return
  }
  languageServerState = 'starting'
  languageServerError = 'TSP language server exited unexpectedly.'
  setStatus('$(error) TSP', `TSP language server exited; restarting in ${delay}ms`)
  const generation = sessionGeneration
  crashRestartTimer = setTimeout(() => {
    crashRestartTimer = undefined
    if (!deactivated && generation === sessionGeneration) void restartServer(context)
  }, delay)
}

async function restartServer(context: vscode.ExtensionContext): Promise<void> {
  if (deactivated) {
    return
  }
  sessionGeneration += 1
  restartRequested = true
  if (crashRestartTimer) clearTimeout(crashRestartTimer)
  crashRestartTimer = undefined
  if (!restartWorkerPromise) {
    restartWorkerPromise = (async () => {
      try {
        while (true) {
          if (!restartRequested || deactivated) break
          restartRequested = false
          await stopActiveClient('restart')
          if (deactivated) break
          await startServer(context)
        }
      }
      catch (error) {
        const message = formatError(error)
        languageServerState = 'failed'
        languageServerError = message
        setStatus('$(error) TSP', 'TSP language server failed to restart')
        log(`Failed to restart TSP language server: ${message}`)
      }
      finally {
        restartWorkerPromise = undefined
      }
    })()
  }
  await restartWorkerPromise
}

async function refreshConfiguration(client: LanguageClientLike): Promise<void> {
  const currentPlatform = platform
  if (!currentPlatform) {
    return
  }
  try {
    await client.sendNotification('workspace/didChangeConfiguration', {
      settings: {
        tsp: await currentPlatform.readCompilationTarget(),
      },
    })
  }
  catch (error) {
    log(`Failed to refresh TSP configuration: ${formatError(error)}`)
  }
}

async function updateTraceLevel(
  client: LanguageClientLike | undefined,
): Promise<void> {
  if (!client) {
    return
  }
  const configured = vscode.workspace
    .getConfiguration('tsp')
    .get<string>('trace.server', 'off')
  const trace = configured === 'verbose'
    ? 2
    : configured === 'messages'
      ? 1
      : 0
  try {
    await client.setTrace(trace)
  }
  catch (error) {
    log(`Failed to update TSP trace level: ${formatError(error)}`)
  }
}

function setStatus(text: string, tooltip?: string): void {
  if (!statusBarItem) {
    return
  }
  statusBarItem.text = text
  statusBarItem.tooltip = tooltip ?? 'TSP language server'
}

function log(message: string): void {
  outputChannel?.appendLine(`[${new Date().toISOString()}] ${message}`)
}

function formatError(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
