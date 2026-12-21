const assert = require('node:assert/strict')
const path = require('node:path')
const process = require('node:process')
const vscode = require('vscode')

const EXTENSION_ID = 'naily.tsp-vscode'
const DIAGNOSTIC_CODE = 'initializer-type-mismatch'
const FIXTURE_FILE = 'e2e.tsp'
const TIMEOUT_MS = 20_000
const POLL_INTERVAL_MS = 100

async function run() {
  const extension = vscode.extensions.getExtension(EXTENSION_ID)
  assert.ok(
    extension,
    `Extension ${EXTENSION_ID} is not present in the development host.`,
  )

  const workspaceFolder = vscode.workspace.workspaceFolders?.[0]
  if (process.env.TSP_E2E_INSTALLED_DIR) {
    assert.equal(path.dirname(extension.extensionPath), process.env.TSP_E2E_INSTALLED_DIR)
    log(`installed extension: ${extension.extensionPath}`)
  }
  assert.ok(workspaceFolder, 'The E2E workspace folder was not opened.')

  const fixtureUri = vscode.Uri.joinPath(workspaceFolder.uri, FIXTURE_FILE)
  const fixtureDocument = await withTimeout(
    vscode.workspace.openTextDocument(fixtureUri),
    `opening ${FIXTURE_FILE} to trigger TSP activation`,
  )
  await withTimeout(
    vscode.window.showTextDocument(fixtureDocument),
    `showing ${FIXTURE_FILE} to trigger TSP activation`,
  )
  const api = await waitForExtensionActivation(extension)
  assert.equal(extension.isActive, true, 'Extension did not stay active.')
  assert.ok(api, 'Extension activation did not return its API.')

  const status = api.getLanguageServerStatus()
  assert.equal(
    status.state,
    'running',
    `Language server did not reach the running state: ${status.error ?? 'no error reported'}`,
  )
  log('extension active; language server running')
  assert.equal(fixtureDocument.languageId, 'tsp')
  const syntaxTokens = await withTimeout(
    vscode.commands.executeCommand('_workbench.captureSyntaxTokens', fixtureUri),
    'capturing TextMate tokens',
  )
  assert.ok(syntaxTokens.some(token => token.c === 'const' && token.t.split(' ').includes('storage.type.variable.tsp')))
  log('TextMate grammar classified `const` as storage.type.variable.tsp')

  await verifyDocumentationCommentEditing()
  await verifySingleFileLanguageFeatures(workspaceFolder, extension.extensionUri)
  await verifyEnumMembers(workspaceFolder, extension.extensionUri)
  await verifyRelativeNamespaceMembers(workspaceFolder)
  await verifyWorkspaceSymbolsAcrossFiles(workspaceFolder)
  await verifyEditorAssistance(workspaceFolder)
  await verifyCrossFileSemanticTokens(workspaceFolder)
  await verifyModuleImportQuickFix(workspaceFolder)
  await verifyObjectLiteralDiagnostic(workspaceFolder)
}

async function verifyDocumentationCommentEditing() {
  const document = await vscode.workspace.openTextDocument({
    language: 'tsp',
    content: 'class Example {\n    \n    method() {}\n}',
  })
  const editor = await vscode.window.showTextDocument(document)
  editor.options = { insertSpaces: true, tabSize: 4 }
  const moveTo = (line, character) => {
    editor.selection = new vscode.Selection(line, character, line, character)
  }
  const type = text => vscode.commands.executeCommand('default:type', { text })
  const enter = async () => {
    // The editor skips on-enter rules on lines awaiting background tokenization.
    await vscode.commands.executeCommand('editor.action.forceRetokenize')
    await type('\n')
  }
  const expectCursor = (line, character) => {
    assert.deepEqual([editor.selection.active.line, editor.selection.active.character], [line, character])
  }
  try {
    moveTo(1, 4)
    await type('/')
    await type('*')
    assert.equal(document.lineAt(1).text, '    /*')
    await type('*')
    assert.equal(document.lineAt(1).text, '    /** */')
    expectCursor(1, 7)
    await enter()
    assert.deepEqual([1, 2, 3].map(line => document.lineAt(line).text), ['    /**', '     * ', '     */'])
    expectCursor(2, 7)
    await type('Description')
    assert.equal(document.lineAt(2).text, '     * Description')
    expectCursor(2, 18)
    await enter()
    assert.equal(document.lineAt(3).text, '     * ')
    expectCursor(3, 7)
    await enter()
    assert.equal(document.lineAt(4).text, '     * ')
    expectCursor(4, 7)
    assert.equal(document.lineAt(5).text, '     */')
    moveTo(5, document.lineAt(5).text.length)
    await enter()
    expectCursor(6, 4)
  }
  finally {
    await vscode.commands.executeCommand('workbench.action.revertAndCloseActiveEditor')
  }
  log('documentation comment auto-closing, Enter, and indentation verified')
}

async function waitForExtensionActivation(extension) {
  return waitForResult(
    () => (extension.isActive ? extension.exports : undefined),
    value => Boolean(value),
    `automatic activation of ${EXTENSION_ID} for a TSP document`,
  )
}

async function verifyEditorAssistance(workspaceFolder) {
  const { uri, document } = await openFixture(workspaceFolder, 'editor-assistance.tsp')
  const name = 'CrossFileWorkspaceSymbol'
  const diagnostic = await waitForDiagnostic(uri, issue => issue.message.includes(name), 'unresolved function before auto import')
  const completionsAt = position => vscode.commands.executeCommand('vscode.executeCompletionItemProvider', uri, position)
  const hoversAt = text => vscode.commands.executeCommand('vscode.executeHoverProvider', uri, positionOfText(document, text))
  const members = await completionsAt(positionAfterText(document, 'choose(true).'))
  assert.ok(completionLabels(members).includes('count'))
  assert.ok((await hoversAt('function')).some(hover => hoverText(hover).includes('声明函数')))
  assert.ok((await hoversAt('choose')).some(hover => hoverText(hover).includes('): Box')))
  const macroSignature = 'Describe(target: NamespaceDeclaration)'
  const macroEnd = positionAfterText(document, macroSignature)
  const macroHints = await vscode.commands.executeCommand('vscode.executeInlayHintProvider', uri, document.lineAt(macroEnd.line).range)
  assert.ok(macroHints.some(hint => hint.position.isEqual(macroEnd) && hint.label === ': NamespaceDeclaration'))
  const macroHover = await vscode.commands.executeCommand('vscode.executeHoverProvider', uri, positionAfterText(document, '@Des'))
  assert.ok(macroHover.some(hover => hoverText(hover).includes(`${macroSignature}: NamespaceDeclaration`)))
  const callbackEnd = positionAfterText(document, 'then((value)')
  const bindingEnd = positionAfterText(document, 'const pending')
  const promiseHints = await vscode.commands.executeCommand('vscode.executeInlayHintProvider', uri, document.lineAt(callbackEnd.line).range)
  assert.ok(promiseHints.some(hint => hint.position.isEqual(callbackEnd) && hint.label === ': void'))
  assert.ok(promiseHints.some(hint => hint.position.isEqual(bindingEnd) && hint.label === ': Promise<void, never>'))
  const completions = await completionsAt(diagnostic.range.end)
  const item = completions.items.find(candidate => candidate.additionalTextEdits?.some(edit => edit.newText.includes('workspace-symbol-source')))
  assert.ok(item, 'Workspace function completion must include its import edit')
  const edit = new vscode.WorkspaceEdit()
  edit.set(uri, item.additionalTextEdits)
  try {
    assert.ok(await vscode.workspace.applyEdit(edit))
    await waitForResult(
      () => vscode.languages.getDiagnostics(uri),
      issues => issues.every(issue => !issue.message.includes(name)),
      'missing-name diagnostic to clear after applying auto import',
    )
    const hovers = await vscode.commands.executeCommand(
      'vscode.executeHoverProvider',
      uri,
      positionOfText(document, `${name}()`),
    )
    assert.ok(hovers.some(hover => hoverText(hover).includes('**workspace**')))
  }
  finally {
    await vscode.commands.executeCommand('workbench.action.files.revert')
  }
  log('workspace auto import, Markdown hover, keyword docs and inferred member completion verified')
}

async function verifySingleFileLanguageFeatures(workspaceFolder, extensionUri) {
  const { uri: fixtureUri, document: fixtureDocument } = await openFixture(
    workspaceFolder,
    FIXTURE_FILE,
  )

  const diagnostics = await waitForDiagnostic(
    fixtureUri,
    diagnostic =>
      String(diagnostic.code) === DIAGNOSTIC_CODE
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
  const labels = completionLabels(completionResult)
  assert.ok(
    labels.includes('title'),
    `Completion for "titl" did not include "title"; received: ${labels.join(', ')}`,
  )
  log('completion received: title')

  const coreDeclaration = vscode.Uri.joinPath(
    extensionUri,
    'server',
    'language-server',
    'stdlib',
    'std',
    'index.d.tsp',
  )
  const classDefinitions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeDefinitionProvider',
      fixtureUri,
      positionOfText(fixtureDocument, 'String'),
    ),
    result => definitionLocations(result).some(location =>
      uriEquals(location.uri, coreDeclaration),
    ),
    'implicit String definition in the bundled declaration file',
  )
  const classDefinition = definitionLocations(classDefinitions).find(location =>
    uriEquals(location.uri, coreDeclaration),
  )
  const coreDocument = await withTimeout(
    vscode.workspace.openTextDocument(coreDeclaration),
    'opening the bundled core declaration file',
  )
  assert.equal(coreDocument.getText(classDefinition.range), 'String')
  assert.match(coreDocument.lineAt(classDefinition.range.start.line).text, /class String\b/)
  log('standard library definition received: String class in index.d.tsp')

  const quickFixUri = vscode.Uri.joinPath(workspaceFolder.uri, 'quickfix.tsp')
  const quickFixDocument = await withTimeout(
    vscode.workspace.openTextDocument(quickFixUri),
    'opening the quick fix fixture',
  )
  await vscode.window.showTextDocument(quickFixDocument)
  const quickFixDiagnostic = await waitForDiagnostic(
    quickFixUri,
    diagnostic => String(diagnostic.code) === 'std-type-only-import',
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
    action.title === 'Add `type` to standard library import',
  )
  assert.ok(
    quickFix,
    `Expected an Add \`type\` quick fix; received: ${
      codeActions.map(action => action.title).join(', ')
    }`,
  )
  assert.ok(quickFix.edit, 'Quick fix did not include a WorkspaceEdit.')
  log('quick fix received: Add `type` to standard library import')

  const astDeclaration = vscode.Uri.joinPath(
    extensionUri,
    'server',
    'language-server',
    'stdlib',
    'std',
    'ast.d.tsp',
  )
  const definitions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeDefinitionProvider',
      quickFixUri,
      positionOfText(quickFixDocument, 'TypeNode'),
    ),
    result => definitionLocations(result).some(location =>
      uriEquals(location.uri, astDeclaration),
    ),
    'TypeNode definition in the bundled declaration file',
  )
  const definition = definitionLocations(definitions).find(location =>
    uriEquals(location.uri, astDeclaration),
  )
  const declarationDocument = await withTimeout(
    vscode.workspace.openTextDocument(astDeclaration),
    'opening the bundled declaration file',
  )
  assert.equal(declarationDocument.languageId, 'tsp')
  assert.equal(declarationDocument.getText(definition.range), 'TypeNode')
  log('standard library definition received: TypeNode in ast.d.tsp')
}

async function verifyEnumMembers(workspaceFolder, extensionUri) {
  const uri = vscode.Uri.joinPath(workspaceFolder.uri, 'enums.tsp')
  assert.ok(!vscode.workspace.textDocuments.some(document => uriEquals(document.uri, uri)))
  const symbols = await withTimeout(
    vscode.commands.executeCommand('vscode.executeWorkspaceSymbolProvider', ''),
    'indexing enums in the unopened workspace file',
  )
  const members = symbols.filter(symbol =>
    uriEquals(symbol.location.uri, uri) && symbol.kind === vscode.SymbolKind.EnumMember,
  )
  assert.deepEqual(members.map(symbol => `${symbol.containerName}.${symbol.name}`).sort(), ['Code.Ready', 'Reply.Empty'])

  const { document } = await openFixture(workspaceFolder, 'enums.tsp')
  const operatorUri = vscode.Uri.joinPath(extensionUri, 'server', 'language-server', 'stdlib', 'std', 'operator.d.tsp')
  const addition = definitionLocations(await vscode.commands.executeCommand(
    'vscode.executeDefinitionProvider',
    uri,
    positionOfText(document, '+'),
  ))
  assert.ok(addition[0] && uriEquals(addition[0].uri, operatorUri))
  const operatorDocument = await vscode.workspace.openTextDocument(operatorUri)
  assert.equal(operatorDocument.getText(addition[0].range), 'Addition')
  const [legend, encoded] = await withTimeout(Promise.all([
    vscode.commands.executeCommand('vscode.provideDocumentSemanticTokensLegend', uri),
    vscode.commands.executeCommand('vscode.provideDocumentSemanticTokens', uri),
  ]), 'reading enum semantic tokens')
  const tokens = decodeSemanticTokens(legend, encoded)
  for (const [owner, name, target] of [
    ['Ordering', 'Less', operatorUri],
    ['Code', 'Ready', uri],
    ['Reply', 'Empty', uri],
    ['Optional', 'Undefined', null],
    ['Scalar', 'Number', null],
  ]) {
    const expression = `${owner}.${name}`
    const start = positionAfterText(document, `${owner}.`)
    const [completions, definitions] = await withTimeout(Promise.all([
      vscode.commands.executeCommand('vscode.executeCompletionItemProvider', uri, start, '.'),
      vscode.commands.executeCommand('vscode.executeDefinitionProvider', uri, start.translate(0, 1)),
    ]), `querying ${expression}`)
    assert.equal(completionLabels(completions).includes(name), Boolean(target), `${expression} completion`)
    assert.equal(hasSemanticToken(tokens, start, name.length, 'enumMember'), Boolean(target), `${expression} highlighting`)
    const locations = definitionLocations(definitions)
    if (target) {
      assert.equal(locations.length, 1, `${expression} definition`)
      assert.ok(uriEquals(locations[0].uri, target), `${expression} definition file`)
      const declaration = await vscode.workspace.openTextDocument(target)
      assert.equal(declaration.getText(locations[0].range), name, `${expression} definition range`)
    }
    else {
      assert.deepEqual(locations, [], `${expression} definition`)
    }
  }
  log('enum symbols, completions, definitions and highlighting checked, including bundled std/operator')
}

async function verifyRelativeNamespaceMembers(workspaceFolder) {
  const { uri, document } = await openFixture(
    workspaceFolder,
    'namespace-consumer.tsp',
  )
  const modelsUri = vscode.Uri.joinPath(
    workspaceFolder.uri,
    'namespace-models.tsp',
  )
  const modelsDocument = await withTimeout(
    vscode.workspace.openTextDocument(modelsUri),
    'opening the namespace member fixture',
  )
  const makePosition = positionOfText(document, 'make')

  const hovers = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeHoverProvider',
          uri,
          makePosition,
        ),
        'querying namespace member hover',
      ),
    result =>
      Array.isArray(result)
      && result.some(hover => hoverText(hover).includes('function `make`')),
    'namespace member hover for `make`',
  )
  const hover = hovers.find(candidate =>
    hoverText(candidate).includes('function `make`'),
  )
  assert.ok(hover, 'Namespace member hover was not returned.')
  log(`namespace hover received: ${hoverText(hover).split('\n')[0]}`)

  const makeDefinition = positionOfText(modelsDocument, 'make')
  const definitions = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeDefinitionProvider',
          uri,
          makePosition,
        ),
        'querying namespace member definition',
      ),
    result =>
      definitionLocations(result).some(
        location =>
          uriEquals(location.uri, modelsUri)
          && samePosition(location.range.start, makeDefinition),
      ),
    'namespace member definition for `make`',
  )
  const definition = definitionLocations(definitions).find(
    location =>
      uriEquals(location.uri, modelsUri)
      && samePosition(location.range.start, makeDefinition),
  )
  assert.ok(definition, 'Namespace member definition was not returned.')
  log(
    `namespace definition received: ${definition.uri.toString()}:${definition.range.start.line + 1}`,
  )

  const completionPosition = positionAfterText(document, 'Models.', 1)
  const completions = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeCompletionItemProvider',
          uri,
          completionPosition,
        ),
        'querying namespace member completions',
      ),
    result => completionLabels(result).includes('make'),
    'namespace member completion for `make`',
  )
  assert.ok(
    completionLabels(completions).includes('make'),
    'Namespace member completion did not include `make`.',
  )
  log('namespace completion received: make')
}

async function verifyWorkspaceSymbolsAcrossFiles(workspaceFolder) {
  await openFixture(workspaceFolder, 'workspace-symbol-consumer.tsp')
  const sourceUri = vscode.Uri.joinPath(
    workspaceFolder.uri,
    'workspace-symbol-source.tsp',
  )
  const symbolName = 'CrossFileWorkspaceSymbol'

  const symbols = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeWorkspaceSymbolProvider',
          symbolName,
        ),
        'querying cross-file workspace symbols',
      ),
    result =>
      Array.isArray(result)
      && result.some(
        symbol =>
          symbol.name === symbolName
          && uriEquals(symbol.location?.uri, sourceUri),
      ),
    `workspace symbol ${symbolName} in ${sourceUri.toString()}`,
  )
  const symbol = symbols.find(
    candidate =>
      candidate.name === symbolName
      && uriEquals(candidate.location?.uri, sourceUri),
  )
  assert.ok(symbol, 'Cross-file workspace symbol was not returned.')
  assert.ok(
    symbol.location.range.start.line >= 0,
    'Workspace symbol did not include a source location.',
  )
  log(
    `workspace symbol received: ${symbolName} (${symbol.location.uri.toString()}:${symbol.location.range.start.line + 1})`,
  )
}

async function verifyCrossFileSemanticTokens(workspaceFolder) {
  const { uri, document } = await openFixture(
    workspaceFolder,
    'namespace-consumer.tsp',
  )
  const namespacePosition = positionOfText(document, 'Models', 2)
  const makePosition = positionOfText(document, 'make')

  const tokens = await waitForResult(
    async () => {
      const [legend, semanticTokens] = await Promise.all([
        vscode.commands.executeCommand(
          'vscode.provideDocumentSemanticTokensLegend',
          uri,
        ),
        vscode.commands.executeCommand(
          'vscode.provideDocumentSemanticTokens',
          uri,
        ),
      ])
      return decodeSemanticTokens(legend, semanticTokens)
    },
    result =>
      hasSemanticToken(result, namespacePosition, 'Models'.length, 'namespace')
      && hasSemanticToken(result, makePosition, 'make'.length, 'function'),
    'cross-file semantic tokens for `Models.make`',
  )

  const namespaceToken = tokens.find(
    token =>
      token.line === namespacePosition.line
      && token.character === namespacePosition.character,
  )
  const makeToken = tokens.find(
    token =>
      token.line === makePosition.line
      && token.character === makePosition.character,
  )
  assert.ok(namespaceToken, 'Semantic token for `Models` was not returned.')
  assert.equal(namespaceToken.tokenType, 'namespace')
  assert.ok(makeToken, 'Semantic token for `make` was not returned.')
  assert.equal(makeToken.tokenType, 'function')
  log(
    `cross-file semantic tokens received: Models=${namespaceToken.tokenType}, make=${makeToken.tokenType}`,
  )
}

async function verifyModuleImportQuickFix(workspaceFolder) {
  const { uri, document } = await openFixture(
    workspaceFolder,
    'quickfix-module.tsp',
  )
  const diagnostic = await waitForDiagnostic(
    uri,
    candidate =>
      String(candidate.code) === 'module-export-kind'
      && candidate.range.start.line === 0,
    'TSP module-export-kind diagnostic',
  )
  const actions = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeCodeActionProvider',
          uri,
          diagnostic.range,
          vscode.CodeActionKind.QuickFix.value,
        ),
        'querying module import quick fixes',
      ),
    result =>
      Array.isArray(result)
      && result.some(action => action.title === 'Add `type` to import'),
    'module import quick fix',
  )
  const quickFix = actions.find(
    action => action.title === 'Add `type` to import',
  )
  assert.ok(quickFix, 'Module import quick fix was not returned.')
  assert.ok(quickFix.edit, 'Module import quick fix did not include an edit.')
  assert.ok(
    hasTypeImportInsertion(quickFix.edit, document),
    'Module import quick fix did not insert `type` at the imported name.',
  )
  log('module quick fix received: Add `type` to import')
}

async function verifyObjectLiteralDiagnostic(workspaceFolder) {
  const dependencyUri = vscode.Uri.joinPath(workspaceFolder.uri, 'invalid-object-literal.tsp')
  const { uri: importer } = await openFixture(workspaceFolder, 'invalid-dependency-consumer.tsp')
  assert.ok(!vscode.workspace.textDocuments.some(doc => doc.uri.toString() === dependencyUri.toString()))
  const onDisk = await waitForDiagnostic(
    dependencyUri,
    candidate => String(candidate.code) === 'parse-error',
    'parse error in the unopened imported file',
  )
  assert.equal(onDisk.message, 'expected an expression, found `{`')
  assert.deepEqual(vscode.languages.getDiagnostics(importer).filter(candidate => candidate.source === 'tsp'), [])
  log('parse error published on the unopened dependency')
  const { uri, document } = await openFixture(workspaceFolder, 'invalid-object-literal.tsp')
  const diagnostic = await waitForDiagnostic(
    uri,
    candidate => String(candidate.code) === 'parse-error',
    'ordinary TSP parse error for an object literal',
  )
  assert.equal(diagnostic.message, 'expected an expression, found `{`')
  assert.equal(document.getText(diagnostic.range), '{')
  assert.deepEqual(
    vscode.languages.getDiagnostics(uri).filter(candidate => candidate.source === 'tsp'),
    [diagnostic],
  )
  log('object literal produced a parse error at the opening brace')
}

async function openFixture(workspaceFolder, fileName) {
  const uri = vscode.Uri.joinPath(workspaceFolder.uri, fileName)
  const document = await withTimeout(
    vscode.workspace.openTextDocument(uri),
    `opening ${fileName}`,
  )
  await withTimeout(
    vscode.window.showTextDocument(document),
    `showing ${fileName}`,
  )
  assert.equal(
    document.languageId,
    'tsp',
    `${fileName} was not recognized as TSP.`,
  )
  return { uri, document }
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
    await delay(POLL_INTERVAL_MS)
  }
  throw new Error(`Timed out waiting for ${description}.`)
}

async function waitForResult(read, predicate, description) {
  const deadline = Date.now() + TIMEOUT_MS
  let lastError
  while (Date.now() < deadline) {
    try {
      const value = await read()
      if (predicate(value)) {
        return value
      }
    }
    catch (error) {
      lastError = error
    }
    await delay(POLL_INTERVAL_MS)
  }
  const detail = lastError
    ? ` Last error: ${lastError instanceof Error ? lastError.message : lastError}`
    : ''
  throw new Error(`Timed out waiting for ${description}.${detail}`)
}

async function waitForDiagnostic(uri, predicate, description) {
  return waitFor(
    () => vscode.languages.getDiagnostics(uri),
    diagnostic => diagnostic.source === 'tsp' && predicate(diagnostic),
    description,
  )
}

function completionLabels(result) {
  const items = Array.isArray(result) ? result : result?.items ?? []
  return items.map((item) => {
    if (typeof item.label === 'string') {
      return item.label
    }
    return item.label?.label ?? ''
  })
}

function hoverText(hover) {
  const contents = hover?.contents
  const values = Array.isArray(contents) ? contents : [contents]
  return values
    .filter(Boolean)
    .map(value => (typeof value === 'string' ? value : value.value ?? ''))
    .join('\n')
}

function definitionLocations(result) {
  if (!result) {
    return []
  }
  return (Array.isArray(result) ? result : [result]).flatMap((location) => {
    if (!location) {
      return []
    }
    if (location.targetUri) {
      return [{
        uri: location.targetUri,
        range: location.targetSelectionRange ?? location.targetRange,
      }]
    }
    if (location.uri && location.range) {
      return [{ uri: location.uri, range: location.range }]
    }
    return []
  })
}

function decodeSemanticTokens(legend, semanticTokens) {
  const tokenTypes = legend?.tokenTypes ?? []
  const data = Array.from(semanticTokens?.data ?? [])
  const tokens = []
  let line = 0
  let character = 0
  for (let index = 0; index + 4 < data.length; index += 5) {
    const deltaLine = data[index]
    const deltaStart = data[index + 1]
    line += deltaLine
    character = deltaLine === 0 ? character + deltaStart : deltaStart
    tokens.push({
      line,
      character,
      length: data[index + 2],
      tokenType: tokenTypes[data[index + 3]] ?? 'unknown',
    })
  }
  return tokens
}

function hasSemanticToken(tokens, position, length, tokenType) {
  return tokens.some(
    token =>
      token.line === position.line
      && token.character === position.character
      && token.length === length
      && token.tokenType === tokenType,
  )
}

function hasTypeImportInsertion(edit, document) {
  const importedName = positionOfText(document, 'TypeOnlyModel')
  return edit.entries().some(([uri, edits]) =>
    uriEquals(uri, document.uri)
    && edits.some(
      textEdit =>
        textEdit.newText === 'type '
        && samePosition(textEdit.range.start, importedName)
        && samePosition(textEdit.range.end, importedName),
    ),
  )
}

function positionOfText(document, text, occurrence = 0) {
  return document.positionAt(offsetOf(document.getText(), text, occurrence))
}

function positionAfterText(document, text, occurrence = 0) {
  return document.positionAt(
    offsetOf(document.getText(), text, occurrence) + text.length,
  )
}

function offsetOf(source, text, occurrence) {
  let offset = -1
  for (let index = 0; index <= occurrence; index += 1) {
    offset = source.indexOf(text, offset + 1)
  }
  assert.notEqual(
    offset,
    -1,
    `Could not find occurrence ${occurrence} of "${text}" in the fixture.`,
  )
  return offset
}

function samePosition(left, right) {
  return left.line === right.line && left.character === right.character
}

function uriEquals(left, right) {
  return Boolean(left && right) && left.toString() === right.toString()
}

function delay(milliseconds) {
  return new Promise(resolve => setTimeout(resolve, milliseconds))
}

function log(message) {
  process.stdout.write(`[e2e] ${message}\n`)
}

module.exports = { run }
