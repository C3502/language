import type { ResolvedCompilationTarget } from './config'
import * as vscode from 'vscode'

export interface LanguageClientLike {
  start(): Promise<void>
  stop(): Promise<void>
  setTrace(trace: number): Promise<void>
  sendNotification(method: string, params?: unknown): Promise<void>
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
let restarting = false
let restartPending = false
let deactivated = false
let consecutiveStartFailures = 0
let languageServerState: LanguageServerState = 'stopped'
let languageServerError: string | undefined

const WATCHED_FILE_PATTERNS = [
  '**/*.tsp',
  '**/tspconfig.json',
  '**/tspconfig.jsonc',
] as const
const MAX_RESTART_PASSES = 3
const MAX_CONSECUTIVE_START_FAILURES = 10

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
  platform = extensionPlatform
  outputChannel = vscode.window.createOutputChannel('TSP Language Server', {
    log: true,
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

  context.subscriptions.push(
    outputChannel,
    traceOutputChannel,
    statusBarItem,
    ...watchProjectFiles(),
    vscode.commands.registerCommand('tsp.restartServer', () =>
      restartServer(context)),
    vscode.commands.registerCommand('tsp.showServerOutput', () =>
      outputChannel?.show(true)),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (platform?.shouldRestartForConfiguration(event)) {
        void restartServer(context)
      }
      if (event.affectsConfiguration('tsp.trace.server')) {
        void updateTraceLevel(activeClient)
      }
    }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      void restartServer(context)
    }),
  )

  await startServer(context)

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
      void notifyWatchedFile(uri, vscode.FileChangeType.Created))
    watcher.onDidChange(uri =>
      void notifyWatchedFile(uri, vscode.FileChangeType.Changed))
    watcher.onDidDelete(uri =>
      void notifyWatchedFile(uri, vscode.FileChangeType.Deleted))
    return watcher
  })
}

async function notifyWatchedFile(
  uri: vscode.Uri,
  type: vscode.FileChangeType,
): Promise<void> {
  const currentPlatform = platform
  const client = activeClient
  if (!currentPlatform || !client || languageServerState !== 'running') {
    return
  }

  try {
    const virtualFile = await currentPlatform.notifyWatchedFile(uri, type)
    await client.sendNotification('workspace/didChangeWatchedFiles', {
      changes: [{
        uri: virtualFile.uri,
        type,
      }],
    })
    if (currentPlatform.isTspConfig(uri)) {
      await refreshConfiguration(client)
    }
  }
  catch (error) {
    log(`Failed to forward watched file ${uri.toString()}: ${formatError(error)}`)
  }
}

export async function deactivateExtension(): Promise<void> {
  try {
    await stopActiveClient('deactivate')
  }
  finally {
    // Clear every piece of restart/recovery state so an in-flight restart
    // loop cannot resurrect a client after disposal.
    deactivated = true
    restartPending = false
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

  try {
    const initializationOptions = await currentPlatform.readCompilationTarget()
    const created = await currentPlatform.createClient(
      context,
      initializationOptions,
      outputChannel,
      traceOutputChannel,
    )
    activeClient = created.client
    activeClientDisposer = created.dispose
    log(`Starting TSP language server through ${created.description}`)
    await created.client.start()
    languageServerState = 'running'
    languageServerError = undefined
    consecutiveStartFailures = 0
    await updateTraceLevel(created.client)
    setStatus('$(check) TSP', 'TSP language server is running')
    log('TSP language server started')
    return true
  }
  catch (error) {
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

async function restartServer(context: vscode.ExtensionContext): Promise<void> {
  if (deactivated) {
    return
  }
  if (restarting) {
    restartPending = true
    log('TSP language server restart already in progress; queued another restart')
    return
  }
  restarting = true
  try {
    let passes = 0
    do {
      restartPending = false
      passes += 1
      await stopActiveClient('restart')
      if (deactivated) {
        break
      }
      const started = await startServer(context)
      if (!started) {
        restartPending = false
        break
      }
    } while (restartPending && passes < MAX_RESTART_PASSES)
    if (restartPending) {
      restartPending = false
      log(`Coalesced additional TSP language server restart requests after ${passes} passes`)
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
    restarting = false
    restartPending = false
  }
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
