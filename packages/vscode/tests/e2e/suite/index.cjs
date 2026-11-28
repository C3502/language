const assert = require('node:assert/strict')
const process = require('node:process')
const vscode = require('vscode')

const EXTENSION_ID = 'naily.tsp-vscode'
const DIAGNOSTIC_CODE = 'initializer-type-mismatch'
const FIXTURE_FILE = 'e2e.tsp'
const TIMEOUT_MS = 20_000

async function run() {
  const extension = vscode.extensions.getExtension(EXTENSION_ID)
  assert.ok(
    extension,
    `Extension ${EXTENSION_ID} is not present in the development host.`,
  )

  const api = await withTimeout(
    extension.activate(),
    'extension activation',
  )
  assert.equal(extension.isActive, true, 'Extension did not stay active.')
  assert.ok(api, 'Extension activation did not return its API.')

  const status = api.getLanguageServerStatus()
  assert.equal(
    status.state,
    'running',
    `Language server did not reach the running state: ${status.error ?? 'no error reported'}`,
  )
  log('extension active; language server running')

  const workspaceFolder = vscode.workspace.workspaceFolders?.[0]
  assert.ok(workspaceFolder, 'The E2E workspace folder was not opened.')
  const fixtureUri = vscode.Uri.joinPath(workspaceFolder.uri, FIXTURE_FILE)
  const document = await withTimeout(
    vscode.workspace.openTextDocument(fixtureUri),
    'opening the TSP fixture',
  )
  await vscode.window.showTextDocument(document)
  assert.equal(document.languageId, 'tsp', 'Fixture was not recognized as TSP.')

  const diagnostics = await waitFor(
    () => vscode.languages.getDiagnostics(fixtureUri),
    diagnostic =>
      diagnostic.source === 'tsp'
      && String(diagnostic.code) === DIAGNOSTIC_CODE
      && diagnostic.range.start.line === 1,
    `TSP diagnostic ${DIAGNOSTIC_CODE} on line 2`,
  )
  log(
    `diagnostic received: ${diagnostics.code} (${diagnostics.message})`,
  )

  const completionResult = await withTimeout(
    vscode.commands.executeCommand(
      'vscode.executeCompletionItemProvider',
      fixtureUri,
      new vscode.Position(2, 'titl'.length),
    ),
    'querying TSP completions',
  )
  const items = Array.isArray(completionResult)
    ? completionResult
    : completionResult?.items ?? []
  const labels = items.map(item =>
    typeof item.label === 'string' ? item.label : item.label.label,
  )
  assert.ok(
    labels.includes('title'),
    `Completion for "titl" did not include "title"; received: ${labels.join(', ')}`,
  )
  log('completion received: title')

  const quickFixUri = vscode.Uri.joinPath(workspaceFolder.uri, 'quickfix.tsp')
  const quickFixDocument = await withTimeout(
    vscode.workspace.openTextDocument(quickFixUri),
    'opening the quick fix fixture',
  )
  await vscode.window.showTextDocument(quickFixDocument)
  const quickFixDiagnostic = await waitFor(
    () => vscode.languages.getDiagnostics(quickFixUri),
    diagnostic =>
      diagnostic.source === 'tsp'
      && String(diagnostic.code) === 'std-type-only-import',
    'TSP std-type-only-import diagnostic',
  )
  const codeActions = await withTimeout(
    vscode.commands.executeCommand(
      'vscode.executeCodeActionProvider',
      quickFixUri,
      quickFixDiagnostic.range,
      vscode.CodeActionKind.QuickFix.value,
    ),
    'querying TSP quick fixes',
  )
  const quickFix = codeActions.find(action =>
    action.title === 'Add `type` to import',
  )
  assert.ok(
    quickFix,
    `Expected an Add \`type\` quick fix; received: ${
      codeActions.map(action => action.title).join(', ')
    }`,
  )
  assert.ok(quickFix.edit, 'Quick fix did not include a WorkspaceEdit.')
  log('quick fix received: Add `type` to import')
}

function withTimeout(promise, description) {
  let timer
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`Timed out while ${description}.`)),
      TIMEOUT_MS,
    )
  })
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer))
}

async function waitFor(read, predicate, description) {
  const deadline = Date.now() + TIMEOUT_MS
  while (Date.now() < deadline) {
    const value = read().find(predicate)
    if (value) {
      return value
    }
    await new Promise(resolve => setTimeout(resolve, 100))
  }
  throw new Error(`Timed out waiting for ${description}.`)
}

function log(message) {
  process.stdout.write(`[e2e] ${message}\n`)
}

module.exports = { run }
