import type { LanguageClientOptions, ServerOptions } from 'vscode-languageclient/node'
import type { ResolvedCompilationTarget } from './config'
import fs from 'node:fs'
import * as path from 'node:path'
import process from 'node:process'
import * as vscode from 'vscode'
import { Trace } from 'vscode-jsonrpc/node'
import {
  LanguageClient,

  TransportKind,
} from 'vscode-languageclient/node'
import {
  findCompilationTarget,
  mergeCompilationTargets,
} from './config'

let activeClient: LanguageClient | undefined
let outputChannel: vscode.LogOutputChannel | undefined
let traceOutputChannel: vscode.LogOutputChannel | undefined
let statusBarItem: vscode.StatusBarItem | undefined
let restarting = false
let languageServerState: LanguageServerState = 'stopped'
let languageServerError: string | undefined

const WATCHED_FILE_PATTERNS = [
  '**/*.tsp',
  '**/tspconfig.json',
  '**/tspconfig.jsonc',
] as const

export type LanguageServerState = 'stopped' | 'starting' | 'running' | 'failed'

export interface TspExtensionApi {
  getLanguageServerStatus(): LanguageServerStatus
}

export interface LanguageServerStatus {
  state: LanguageServerState
  error?: string
}

export async function activate(
  context: vscode.ExtensionContext,
): Promise<TspExtensionApi> {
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
      if (event.affectsConfiguration('tsp.server')) {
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
      notifyWatchedFile(uri, vscode.FileChangeType.Created))
    watcher.onDidChange(uri =>
      notifyWatchedFile(uri, vscode.FileChangeType.Changed))
    watcher.onDidDelete(uri =>
      notifyWatchedFile(uri, vscode.FileChangeType.Deleted))
    return watcher
  })
}

function notifyWatchedFile(
  uri: vscode.Uri,
  type: vscode.FileChangeType,
): void {
  const client = activeClient
  if (!client || languageServerState !== 'running') {
    return
  }
  void client.sendNotification(
    'workspace/didChangeWatchedFiles',
    {
      changes: [{
        uri: uri.toString(),
        type,
      }],
    },
  ).catch((error: unknown) => {
    log(`Failed to forward watched file ${uri.fsPath}: ${formatError(error)}`)
  })
  if (isTspConfig(uri)) {
    void refreshConfiguration(client)
  }
}

export async function deactivate(): Promise<void> {
  languageServerState = 'stopped'
  languageServerError = undefined
  const client = activeClient
  activeClient = undefined
  if (client) {
    await client.stop()
  }
}

async function startServer(context: vscode.ExtensionContext): Promise<void> {
  const server = resolveServer(context)
  if (!server) {
    languageServerState = 'failed'
    languageServerError = 'The bundled TSP language server was not found.'
    showServerNotFound()
    return
  }

  languageServerState = 'starting'
  languageServerError = undefined
  setStatus('$(sync~spin) TSP', `Starting ${server.command}`)
  log(`Starting TSP language server: ${server.command} ${server.args.join(' ')}`)

  const environment = { ...process.env }
  if (process.versions.electron) {
    environment.ELECTRON_RUN_AS_NODE = '1'
  }

  const serverOptions: ServerOptions = {
    command: server.command,
    args: server.args,
    transport: TransportKind.stdio,
    options: {
      cwd: server.cwd,
      env: environment,
    },
  }
  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: 'file', language: 'tsp' },
      { scheme: 'untitled', language: 'tsp' },
    ],
    initializationOptions: readCompilationTarget(),
    outputChannel,
    traceOutputChannel,
    synchronize: {
      configurationSection: 'tsp',
    },
  }
  const client = new LanguageClient(
    'tsp',
    'TSP Language Server',
    serverOptions,
    clientOptions,
  )
  activeClient = client

  try {
    await client.start()
    languageServerState = 'running'
    await updateTraceLevel(client)
    setStatus('$(check) TSP', 'TSP language server is running')
    log('TSP language server started')
  }
  catch (error) {
    if (activeClient === client) {
      activeClient = undefined
    }
    const message = formatError(error)
    languageServerState = 'failed'
    languageServerError = message
    setStatus('$(error) TSP', 'TSP language server failed to start')
    log(`Failed to start TSP language server: ${message}`)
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
  }
}

async function restartServer(
  context: vscode.ExtensionContext,
): Promise<void> {
  if (restarting) {
    return
  }
  restarting = true
  try {
    const client = activeClient
    activeClient = undefined
    if (client) {
      log('Stopping TSP language server')
      await client.stop()
    }
    await startServer(context)
  }
  catch (error) {
    log(`Failed to restart TSP language server: ${formatError(error)}`)
  }
  finally {
    restarting = false
  }
}

interface ResolvedServer {
  command: string
  args: string[]
  cwd: string
}

function stdlibArgs(context: vscode.ExtensionContext): string[] {
  const bundled = path.join(
    context.extensionPath,
    'server',
    'language-server',
    'stdlib',
  )
  if (isFile(path.join(bundled, 'std', 'index.d.tsp'))) {
    return ['--stdlib-dir', bundled]
  }
  const development = path.resolve(
    context.extensionPath,
    '..',
    '..',
    'stdlib',
  )
  return isFile(path.join(development, 'std', 'index.d.tsp'))
    ? ['--stdlib-dir', development]
    : []
}

function readCompilationTarget(): ResolvedCompilationTarget {
  const configuration = vscode.workspace.getConfiguration('tsp')
  const configured = {
    platform: (configuration.get<string>('platform') ?? '').trim() || undefined,
    architecture:
      (configuration.get<string>('architecture') ?? '').trim() || undefined,
    evaluation:
      (configuration.get<string>('evaluation') ?? '').trim() || undefined,
  }
  const workspaceFolders = (vscode.workspace.workspaceFolders ?? [])
    .map(folder => folder.uri.fsPath)
  return mergeCompilationTargets(
    configured,
    findCompilationTarget(workspaceFolders),
  )
}

async function refreshConfiguration(client: LanguageClient): Promise<void> {
  try {
    await client.sendNotification('workspace/didChangeConfiguration', {
      settings: {
        tsp: readCompilationTarget(),
      },
    })
  }
  catch (error) {
    log(`Failed to refresh TSP configuration: ${formatError(error)}`)
  }
}

async function updateTraceLevel(
  client: LanguageClient | undefined,
): Promise<void> {
  if (!client) {
    return
  }
  const configured = vscode.workspace
    .getConfiguration('tsp')
    .get<string>('trace.server', 'off')
  const trace = configured === 'verbose'
    ? Trace.Verbose
    : configured === 'messages'
      ? Trace.Messages
      : Trace.Off
  try {
    await client.setTrace(trace)
  }
  catch (error) {
    log(`Failed to update TSP trace level: ${formatError(error)}`)
  }
}

function isTspConfig(uri: vscode.Uri): boolean {
  const name = path.basename(uri.fsPath)
  return name === 'tspconfig.json' || name === 'tspconfig.jsonc'
}

function resolveServer(
  context: vscode.ExtensionContext,
): ResolvedServer | undefined {
  const workspaceFolders = vscode.workspace.workspaceFolders ?? []
  const cwd = workspaceFolders[0]?.uri.fsPath ?? context.extensionPath
  const extraArgs = vscode.workspace
    .getConfiguration('tsp')
    .get<string[]>('server.args', [])
  const configuredPath = vscode.workspace
    .getConfiguration('tsp')
    .get<string | null>('server.path')
    ?.trim()

  if (configuredPath) {
    const configured = resolveConfiguredServer(
      configuredPath,
      cwd,
      context.extensionPath,
      [...extraArgs, ...stdlibArgs(context)],
    )
    if (configured) {
      return configured
    }
    log(`Configured tsp.server.path was not found: ${configuredPath}`)
  }

  const environmentPath = process.env.TSP_LANGUAGE_SERVER_PATH?.trim()
  if (environmentPath) {
    const configured = resolveConfiguredServer(
      environmentPath,
      cwd,
      context.extensionPath,
      [...extraArgs, ...stdlibArgs(context)],
    )
    if (configured) {
      return configured
    }
    log(`TSP_LANGUAGE_SERVER_PATH was not found: ${environmentPath}`)
  }

  const bundled = path.join(
    context.extensionPath,
    'server',
    'language-server',
    'bin.cjs',
  )
  if (isFile(bundled)) {
    return nodeServer(bundled, [...extraArgs, ...stdlibArgs(context)], cwd)
  }

  const development = path.resolve(
    context.extensionPath,
    '..',
    'language-server',
    'dist',
    'bin.cjs',
  )
  if (isFile(development)) {
    return nodeServer(development, [...extraArgs, ...stdlibArgs(context)], cwd)
  }

  return undefined
}

function resolveConfiguredServer(
  configured: string,
  workspaceRoot: string,
  extensionPath: string,
  extraArgs: string[],
): ResolvedServer | undefined {
  const candidates = [
    path.isAbsolute(configured)
      ? configured
      : path.resolve(workspaceRoot, configured),
    path.resolve(extensionPath, configured),
    configured,
  ]
  for (const candidate of candidates) {
    if (!isFile(candidate)) {
      continue
    }
    if (/\.[cm]?js$/i.test(candidate)) {
      return nodeServer(candidate, extraArgs, workspaceRoot)
    }
    return {
      command: candidate,
      args: extraArgs,
      cwd: workspaceRoot,
    }
  }
  return undefined
}

function nodeServer(
  entry: string,
  args: string[],
  cwd: string,
): ResolvedServer {
  return {
    command: process.execPath,
    args: [entry, ...args],
    cwd,
  }
}

function isFile(candidate: string): boolean {
  try {
    return fs.statSync(candidate).isFile()
  }
  catch {
    return false
  }
}

function showServerNotFound(): void {
  setStatus('$(warning) TSP: server not found')
  const message
    = 'The bundled TSP Node language server was not found. Run '
      + '`vp run tsp-vscode#bundle`, or set `tsp.server.path`.'
  log(message)
  void vscode.window
    .showWarningMessage(message, 'Open Settings', 'Show Output')
    .then((selection) => {
      if (selection === 'Open Settings') {
        void vscode.commands.executeCommand(
          'workbench.action.openSettings',
          'tsp.server.path',
        )
      }
      else if (selection === 'Show Output') {
        outputChannel?.show(true)
      }
    })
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
