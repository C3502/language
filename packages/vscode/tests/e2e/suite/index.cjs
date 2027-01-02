const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const process = require('node:process')
const vscode = require('vscode')

const EXTENSION_ID = 'naily.tsp-vscode'
const FIXTURE_FILE = 'e2e.tsp'
const TYPE_MISMATCH_CODE = 'E3055'
const UNRESOLVED_TYPE_CODE = 'E2009'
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
  const syntaxTokens = await waitForResult(
    () => vscode.commands.executeCommand('_workbench.captureSyntaxTokens', fixtureUri),
    result =>
      Array.isArray(result)
      && result.some(token => token.c === 'const' && token.t.split(' ').includes('storage.type.variable.tsp')),
    'capturing TextMate tokens for `const`',
  )
  assert.ok(syntaxTokens.some(token => token.c === 'const' && token.t.split(' ').includes('storage.type.variable.tsp')))
  log('TextMate grammar classified `const` as storage.type.variable.tsp')

  await verifyDocumentationCommentEditing()
  await verifySingleFileLanguageFeatures(workspaceFolder, extension.extensionUri)
  await verifyEnumMembers(workspaceFolder, extension.extensionUri)
  await verifyRelativeNamespaceMembers(workspaceFolder)
  await verifyEditorAssistance(workspaceFolder)
  await verifyCrossFileSemanticTokens(workspaceFolder)
  await verifyObjectLiteralDiagnostic(workspaceFolder)
  await verifyModernLanguageFeatures(workspaceFolder)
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

async function verifySingleFileLanguageFeatures(workspaceFolder, extensionUri) {
  const { uri: fixtureUri, document: fixtureDocument } = await openFixture(
    workspaceFolder,
    FIXTURE_FILE,
  )

  const diagnostic = await waitForDiagnostic(
    fixtureUri,
    candidate =>
      String(candidate.code) === TYPE_MISMATCH_CODE
      && candidate.range.start.line === 1,
    `TSP diagnostic ${TYPE_MISMATCH_CODE} on line 2`,
  )
  assert.equal(diagnostic.message, 'type mismatch: expected `String`, found `1`')
  assert.equal(fixtureDocument.getText(diagnostic.range), '1')
  log(
    `diagnostic received: ${diagnostic.code} (${diagnostic.message})`,
  )

  const completionResult = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeCompletionItemProvider',
      fixtureUri,
      new vscode.Position(2, 'titl'.length),
    ),
    result => completionLabels(result).includes('title'),
    'TSP completion for "titl" to include "title"',
  )
  const labels = completionLabels(completionResult)
  assert.ok(
    labels.includes('title'),
    `Completion for "titl" did not include "title"; received: ${labels.join(', ')}`,
  )
  log('completion received: title')

  const coreDeclaration = stdlibUri(extensionUri, 'index.d.tsp')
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
  assert.ok(classDefinition, 'String definition in index.d.tsp was not returned.')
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
  await withTimeout(
    vscode.window.showTextDocument(quickFixDocument),
    'showing the quick fix fixture',
  )
  const unresolved = await waitForDiagnostic(
    quickFixUri,
    candidate => String(candidate.code) === UNRESOLVED_TYPE_CODE,
    `TSP ${UNRESOLVED_TYPE_CODE} unresolved type diagnostic`,
  )
  assert.equal(unresolved.message, 'cannot find type `TypeNode`')
  assert.equal(quickFixDocument.getText(unresolved.range), 'TypeNode')

  const codeActions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeCodeActionProvider',
      quickFixUri,
      unresolved.range,
      vscode.CodeActionKind.QuickFix.value,
    ),
    result =>
      Array.isArray(result)
      && result.some(action => action.title === 'Import \'TypeNode\' from "std/ast"'),
    'TSP quick fix for TypeNode',
  )
  const quickFix = codeActions.find(action =>
    action.title === 'Import \'TypeNode\' from "std/ast"',
  )
  assert.ok(
    quickFix,
    `Expected an import quick fix for TypeNode; received: ${
      codeActions.map(action => action.title).join(', ')
    }`,
  )
  assert.ok(quickFix.edit, 'Quick fix did not include a WorkspaceEdit.')
  log('quick fix received: Import \'TypeNode\' from "std/ast"')

  const originalQuickFixText = quickFixDocument.getText()
  try {
    assert.ok(await vscode.workspace.applyEdit(quickFix.edit), 'Applying the import quick fix failed.')
    await waitForResult(
      () => vscode.languages
        .getDiagnostics(quickFixUri)
        .filter(candidate =>
          candidate.source === 'tsp'
          && candidate.severity !== vscode.DiagnosticSeverity.Hint,
        ),
      diagnostics => diagnostics.length === 0,
      'unresolved type diagnostic to clear after applying the import quick fix',
    )
    assert.equal(
      quickFixDocument.lineAt(0).text,
      'import type { TypeNode } from "std/ast"',
    )

    const astDeclaration = stdlibUri(extensionUri, 'ast.d.tsp')
    const definitions = await waitForResult(
      () => vscode.commands.executeCommand(
        'vscode.executeDefinitionProvider',
        quickFixUri,
        positionAfterText(quickFixDocument, 'node: '),
      ),
      result => definitionLocations(result).some(location =>
        uriEquals(location.uri, astDeclaration),
      ),
      'TypeNode definition in the bundled declaration file',
    )
    const definition = definitionLocations(definitions).find(location =>
      uriEquals(location.uri, astDeclaration),
    )
    assert.ok(definition, 'TypeNode definition in ast.d.tsp was not returned.')
    const declarationDocument = await withTimeout(
      vscode.workspace.openTextDocument(astDeclaration),
      'opening the bundled declaration file',
    )
    assert.equal(declarationDocument.languageId, 'tsp')
    assert.equal(declarationDocument.getText(definition.range), 'TypeNode')
    assert.match(declarationDocument.lineAt(definition.range.start.line).text, /interface TypeNode\b/)
    log('standard library definition received: TypeNode in ast.d.tsp')
  }
  finally {
    const revert = new vscode.WorkspaceEdit()
    revert.replace(
      quickFixUri,
      new vscode.Range(
        quickFixDocument.positionAt(0),
        quickFixDocument.positionAt(quickFixDocument.getText().length),
      ),
      originalQuickFixText,
    )
    assert.ok(await vscode.workspace.applyEdit(revert), 'Reverting the quick fix fixture failed.')
    await waitForResult(
      () => quickFixDocument.getText(),
      text => text === originalQuickFixText,
      'quick fix fixture to revert',
    )
  }
}

async function verifyEnumMembers(workspaceFolder, extensionUri) {
  const { uri, document } = await openFixture(workspaceFolder, 'enums.tsp')
  const operatorUri = stdlibUri(extensionUri, 'operator.d.tsp')

  const cases = [
    { owner: 'Ordering', member: 'Less', targetUri: operatorUri, targetLine: 299 },
    { owner: 'Code', member: 'Ready', targetUri: uri, targetLine: 4 },
    { owner: 'Reply', member: 'Empty', targetUri: uri, targetLine: 6 },
  ].map((entry) => {
    const expression = `${entry.owner}.${entry.member}`
    return {
      ...entry,
      expression,
      ownerPosition: positionOfText(document, expression),
      memberPosition: positionAfterText(document, `${entry.owner}.`),
    }
  })

  const tokens = await waitForResult(
    async () => {
      const [legend, encoded] = await Promise.all([
        vscode.commands.executeCommand('vscode.provideDocumentSemanticTokensLegend', uri),
        vscode.commands.executeCommand('vscode.provideDocumentSemanticTokens', uri),
      ])
      return decodeSemanticTokens(legend, encoded)
    },
    result => cases.every(
      ({ owner, member, ownerPosition, memberPosition }) =>
        hasSemanticToken(result, ownerPosition, owner.length, 'enum')
        && hasSemanticToken(result, memberPosition, member.length, 'enumMember'),
    ),
    'enum owner and enumMember semantic tokens',
  )

  for (const {
    owner,
    member,
    targetUri,
    targetLine,
    expression,
    ownerPosition,
    memberPosition,
  } of cases) {
    const [completions, definitions] = await waitForResult(
      () => Promise.all([
        vscode.commands.executeCommand('vscode.executeCompletionItemProvider', uri, memberPosition, '.'),
        vscode.commands.executeCommand('vscode.executeDefinitionProvider', uri, memberPosition),
      ]),
      ([completionResult, definitionResult]) =>
        completionLabels(completionResult).includes(member)
        && definitionLocations(definitionResult).length > 0,
      `${expression} completions and definition`,
    )

    const labels = completionLabels(completions)
    assert.ok(
      labels.includes(member),
      `${expression} completion did not include ${member}; received: ${labels.join(', ')}`,
    )
    assert.ok(
      hasSemanticToken(tokens, ownerPosition, owner.length, 'enum'),
      `${expression} owner was not highlighted as an enum`,
    )
    assert.ok(
      hasSemanticToken(tokens, memberPosition, member.length, 'enumMember'),
      `${expression} member was not highlighted as an enumMember`,
    )

    const locations = definitionLocations(definitions)
    assert.equal(locations.length, 1, `${expression} definition count`)
    assert.ok(uriEquals(locations[0].uri, targetUri), `${expression} definition file`)
    assert.equal(locations[0].range.start.line, targetLine, `${expression} definition line`)
    const declaration = await vscode.workspace.openTextDocument(targetUri)
    assert.equal(declaration.getText(locations[0].range), member, `${expression} definition range text`)
  }
  log('enum completions, definitions, and enumMember semantic tokens verified')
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
  const expectedHover = '```tsp\n(method) Models.make(): User\n```'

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
      && result.some(hover => hoverText(hover).includes(expectedHover)),
    'namespace member hover for `make`',
  )
  const hover = hovers.find(candidate =>
    hoverText(candidate).includes(expectedHover),
  )
  assert.ok(hover, 'Namespace member hover was not returned.')
  log('namespace hover received: (method) Models.make(): User')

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
  assert.equal(modelsDocument.getText(definition.range), 'make')
  log(
    `namespace definition received: ${definition.uri.toString()}:${definition.range.start.line + 1}`,
  )

  const specifierLinks = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeDefinitionProvider',
          uri,
          positionAfterText(document, './namespace-models'),
        ),
        'querying namespace module specifier definition',
      ),
    result =>
      Array.isArray(result)
      && result.some(link => link.targetUri && link.originSelectionRange),
    'whole-specifier LocationLink for "./namespace-models"',
  )
  const specifierLink = specifierLinks.find(
    link => link.targetUri && link.originSelectionRange,
  )
  assert.ok(specifierLink, 'Module specifier definition did not return a LocationLink.')
  assert.ok(
    uriEquals(specifierLink.targetUri, modelsUri),
    `Module specifier definition targeted ${specifierLink.targetUri.toString()} instead of ${modelsUri.toString()}`,
  )
  assert.equal(
    document.getText(specifierLink.originSelectionRange),
    '"./namespace-models"',
    'originSelectionRange must cover the entire module specifier literal.',
  )
  log('module specifier definition received: LocationLink for "./namespace-models"')

  const completionPosition = positionAfterText(document, 'Models.', 1)
  const completions = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeCompletionItemProvider',
          uri,
          completionPosition,
          '.',
        ),
        'querying namespace member completions',
      ),
    result => completionLabels(result).includes('make'),
    'namespace member completion for `make`',
  )
  const names = completionLabels(completions)
  for (const member of ['User', 'UserImpl', 'make']) {
    assert.ok(
      names.includes(member),
      `Namespace member completion did not include \`${member}\`; received: ${names.join(', ')}`,
    )
  }
  log('namespace completion received: User, UserImpl, make')
}

async function verifyEditorAssistance(workspaceFolder) {
  const { uri, document } = await openFixture(workspaceFolder, 'editor-assistance.tsp')
  const choosePosition = positionOfText(document, 'choose')
  const signature = 'function choose(flag: Boolean, count: Int, label: String): String'

  const hovers = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeHoverProvider',
          uri,
          choosePosition,
        ),
        'querying function hover',
      ),
    result =>
      Array.isArray(result)
      && result.some(hover => hoverText(hover).includes(signature)),
    'function hover for `choose`',
  )
  const hover = hovers.find(candidate => hoverText(candidate).includes(signature))
  assert.ok(hover, 'Function hover was not returned.')
  assert.ok(
    hoverText(hover).includes(`\`\`\`tsp\n${signature}\n\`\`\``),
    `Hover did not render the TSP signature; received: ${hoverText(hover)}`,
  )
  log(`function hover received: ${signature}`)

  const signaturePosition = positionAfterText(document, 'choose(true, ')
  const signatureHelp = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeSignatureHelpProvider',
      uri,
      signaturePosition,
      ',',
    ),
    result => result?.signatures?.length === 1,
    'function signature help for `choose`',
  )
  assert.ok(signatureHelp, 'Signature help was not returned.')
  assert.equal(signatureHelp.activeParameter, 1)
  assert.equal(signatureHelp.signatures.length, 1)
  const [activeSignature] = signatureHelp.signatures
  assert.equal(activeSignature.label, signature)
  assert.deepEqual(
    activeSignature.parameters.map(parameter => parameter.label),
    ['flag: Boolean', 'count: Int', 'label: String'],
  )
  log('signature help received: active parameter `count: Int`')

  const references = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeReferenceProvider',
          uri,
          choosePosition,
          { includeDeclaration: true },
        ),
        'querying references for `choose`',
      ),
    result => Array.isArray(result) && result.length === 3,
    'references for `choose`',
  )
  const referenceLines = references
    .map(location => location.range.start.line)
    .sort((left, right) => left - right)
  assert.deepEqual(referenceLines, [0, 4, 5])
  for (const location of references) {
    assert.ok(uriEquals(location.uri, uri))
    assert.equal(document.getText(location.range), 'choose')
  }
  log('references received: declaration and both call sites')

  const renameEdit = await waitForResult(
    () =>
      withTimeout(
        vscode.commands.executeCommand(
          'vscode.executeDocumentRenameProvider',
          uri,
          choosePosition,
          'pick',
        ),
        'querying rename edits for `choose`',
      ),
    result => Boolean(result && typeof result.entries === 'function'),
    'rename edits for `choose`',
  )
  const entries = renameEdit.entries()
  assert.equal(entries.length, 1)
  const [renameUri, renameEdits] = entries[0]
  assert.ok(uriEquals(renameUri, uri))
  assert.equal(renameEdits.length, 3)
  assert.ok(renameEdits.every(edit => edit.newText === 'pick'))
  assert.deepEqual(
    renameEdits.map(edit => edit.range.start.line).sort((left, right) => left - right),
    [0, 4, 5],
  )
  log('rename edits received: declaration and both call sites')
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

async function verifyObjectLiteralDiagnostic(workspaceFolder) {
  const { uri, document } = await openFixture(
    workspaceFolder,
    'invalid-object-literal.tsp',
  )
  const bracePosition = document.positionAt('const user = '.length)
  const diagnostics = await waitForResult(
    () => vscode.languages.getDiagnostics(uri).filter(candidate => candidate.source === 'tsp'),
    candidates => candidates.some(candidate =>
      candidate.message === 'object literals were removed from TSP'
      && samePosition(candidate.range.start, bracePosition),
    ),
    'object literal parse diagnostic at the opening brace',
  )
  const parseDiagnostic = diagnostics.find(candidate =>
    candidate.message === 'object literals were removed from TSP',
  )
  assert.ok(parseDiagnostic, 'Object literal parse diagnostic was not published.')
  assert.equal(parseDiagnostic.severity, vscode.DiagnosticSeverity.Error)
  assert.equal(document.getText(parseDiagnostic.range), '{')
  // `tsp-syntax` currently omits diagnostic codes for parser errors; accept
  // either that representation or a dedicated E1xxx parse code.
  const parseCode = parseDiagnostic.code === undefined ? undefined : String(parseDiagnostic.code)
  assert.ok(
    parseCode === undefined || /^E1\d{3}$/.test(parseCode),
    `Parse diagnostic should carry no code or an E1xxx code; received: ${parseDiagnostic.code}`,
  )
  log('object literal produced a parse diagnostic at the opening brace')
}

async function verifyModernLanguageFeatures(workspaceFolder) {
  const { uri, document } = await openFixture(
    workspaceFolder,
    'modern-providers.tsp',
  )

  const countPosition = positionOfText(document, 'count = count + 1')
  const highlights = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeDocumentHighlights',
      uri,
      countPosition,
    ),
    result => Array.isArray(result) && result.length >= 3,
    'document highlights for `count`',
  )
  assert.ok(
    highlights.every(highlight => document.getText(highlight.range) === 'count'),
    'Every document highlight should cover `count`.',
  )
  assert.ok(
    highlights.some(highlight =>
      highlight.kind === vscode.DocumentHighlightKind.Write,
    ),
    'Expected a Write highlight for `count`.',
  )
  assert.ok(
    highlights.some(highlight =>
      highlight.kind === vscode.DocumentHighlightKind.Read,
    ),
    'Expected a Read highlight for `count`.',
  )
  log(`document highlights received: ${highlights.length} occurrences of \`count\``)

  const foldingRanges = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeFoldingRangeProvider',
      uri,
    ),
    result => Array.isArray(result) && result.length > 0,
    'folding ranges',
  )
  const commentStart = positionOfText(document, '/**').line
  const commentEnd = positionOfText(document, '*/').line
  assert.ok(
    foldingRanges.some(range =>
      range.start === commentStart
      && range.end === commentEnd
      && (range.kind === undefined
        || range.kind === vscode.FoldingRangeKind.Comment
        || range.kind === 'comment'),
    ),
    `Expected a comment folding range over lines ${commentStart}-${commentEnd}.`,
  )
  const bumpLine = positionOfText(document, 'function bump').line
  const ifLine = positionOfText(document, 'if (count < 10)').line
  assert.ok(
    foldingRanges.some(range => range.start === bumpLine && range.end > bumpLine),
    'Expected a folding range for `function bump`.',
  )
  assert.ok(
    foldingRanges.some(range => range.start === ifLine && range.end > ifLine),
    'Expected a folding range for the nested `if` block.',
  )
  log(
    `folding ranges received: comment, function, nested block (${
      foldingRanges.length
    } total)`,
  )

  const selectionPosition = positionOfText(document, 'left + right')
  const selection = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeSelectionRangeProvider',
      uri,
      [selectionPosition],
    ),
    result => Array.isArray(result) && result.length === 1 && result[0]?.range,
    'selection range chain for `left`',
  )
  const chain = []
  let current = selection[0]
  while (current) {
    chain.push(current.range)
    current = current.parent
  }
  assert.ok(
    chain.length >= 3,
    `Expected a nested selection chain; received ${chain.length} ranges.`,
  )
  assert.ok(
    chain[0].contains(selectionPosition),
    'Innermost selection should contain the cursor.',
  )
  for (let index = 1; index < chain.length; index += 1) {
    const child = chain[index - 1]
    const parent = chain[index]
    assert.ok(
      parent.contains(child.start)
      && parent.contains(child.end)
      && !parent.isEqual(child),
      'Each selection parent should strictly contain its child.',
    )
  }
  log(`selection range chain received: ${chain.length} nested ranges`)

  const relativeImportPosition = positionOfText(document, './modern-providers-dep.tsp')
  const relativeDefinitions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeDefinitionProvider',
      uri,
      relativeImportPosition,
    ),
    result =>
      definitionLocations(result).some(location =>
        path.basename(location.uri.fsPath) === 'modern-providers-dep.tsp',
      ),
    'definition for relative import specifier',
  )
  assert.ok(
    definitionLocations(relativeDefinitions).some(location =>
      path.basename(location.uri.fsPath) === 'modern-providers-dep.tsp',
    ),
    'Relative module definition was not returned.',
  )
  const stdlibImportPosition = positionOfText(document, 'std/process')
  const stdlibDefinitions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeDefinitionProvider',
      uri,
      stdlibImportPosition,
    ),
    result =>
      definitionLocations(result).some(location =>
        location.uri.fsPath.endsWith(path.join('stdlib', 'std', 'process.d.tsp')),
      ),
    'definition for stdlib import specifier',
  )
  assert.ok(
    definitionLocations(stdlibDefinitions).some(location =>
      location.uri.fsPath.endsWith(path.join('stdlib', 'std', 'process.d.tsp')),
    ),
    'Standard library module definition was not returned.',
  )
  log('module specifier definitions received: ./modern-providers-dep.tsp and std/process')

  const shapeParameter = positionOfText(document, 'shape: Shape')
  const typeDefinitions = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeTypeDefinitionProvider',
      uri,
      shapeParameter,
    ),
    result => definitionLocations(result).length > 0,
    'type definition for `shape: Shape`',
  )
  const shapeDeclarationLine = positionOfText(document, 'interface Shape').line
  const shapeDefinition = definitionLocations(typeDefinitions).find(location =>
    uriEquals(location.uri, uri)
    && location.range.start.line === shapeDeclarationLine
    && document.getText(location.range) === 'Shape',
  )
  assert.ok(
    shapeDefinition,
    'Type definition did not resolve to the `Shape` interface.',
  )
  log('type definition received: `shape` -> `interface Shape`')

  const symbols = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeWorkspaceSymbolProvider',
      'providerprobe',
    ),
    result =>
      Array.isArray(result)
      && result.some(symbol => symbol.name === 'ProviderProbe'),
    'workspace symbol for `ProviderProbe`',
  )
  const probeSymbol = symbols.find(symbol => symbol.name === 'ProviderProbe')
  assert.ok(
    probeSymbol,
    'Workspace symbol for `ProviderProbe` was not returned.',
  )
  assert.equal(probeSymbol.kind, vscode.SymbolKind.Class)
  const symbolUri = symbolLocationUri(probeSymbol)
  assert.ok(
    symbolUri && uriEquals(symbolUri, uri),
    '`ProviderProbe` should point at the `modern-providers.tsp` fixture.',
  )
  log('workspace symbol received: ProviderProbe (Class)')

  const inlayRange = new vscode.Range(
    new vscode.Position(0, 0),
    document.positionAt(document.getText().length),
  )
  const hints = await waitForResult(
    () => vscode.commands.executeCommand(
      'vscode.executeInlayHintProvider',
      uri,
      inlayRange,
    ),
    result => Array.isArray(result) && result.length > 0,
    'inlay hints for inferred types and call parameters',
  )
  const totalEnd = positionAfterText(document, 'let total')
  assert.ok(
    hints.some(hint =>
      inlayHintLabel(hint) === ': Int'
      && samePosition(hint.position, totalEnd),
    ),
    'Expected an inferred `: Int` inlay hint after `total`.',
  )
  assert.ok(
    hints.some(hint =>
      inlayHintLabel(hint) === 'left:'
      && hint.kind === vscode.InlayHintKind.Parameter,
    ),
    'Expected a `left:` parameter inlay hint for `add`.',
  )
  assert.ok(
    hints.some(hint =>
      inlayHintLabel(hint) === 'right:'
      && hint.kind === vscode.InlayHintKind.Parameter,
    ),
    'Expected a `right:` parameter inlay hint for `add`.',
  )
  log(
    `inlay hints received: ${hints.length} hints including \`: Int\`, `
    + '`left:`, `right:`',
  )

  const circleLine = positionOfText(document, 'class Circle').line
  const tokenRange = new vscode.Range(
    new vscode.Position(circleLine, 0),
    new vscode.Position(circleLine + 1, 0),
  )
  const rangeTokens = await waitForResult(
    async () => {
      const [legend, tokens] = await Promise.all([
        vscode.commands.executeCommand(
          'vscode.provideDocumentSemanticTokensLegend',
          uri,
        ),
        vscode.commands.executeCommand(
          'vscode.provideDocumentRangeSemanticTokens',
          uri,
          tokenRange,
        ),
      ])
      return decodeSemanticTokens(legend, tokens)
    },
    tokens =>
      tokens.some(token => token.tokenType === 'class')
      && tokens.every(token =>
        token.line >= circleLine && token.line < circleLine + 1,
      ),
    'range semantic tokens for `class Circle`',
  )
  const classToken = rangeTokens.find(token =>
    token.line === circleLine && token.tokenType === 'class',
  )
  assert.ok(classToken, 'Expected a `class` semantic token for `Circle`.')
  log(
    'range semantic tokens received: `Circle` classified as class within the requested range',
  )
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

function stdlibUri(extensionUri, fileName) {
  return vscode.Uri.joinPath(
    extensionUri,
    'server',
    'language-server',
    'stdlib',
    'std',
    fileName,
  )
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

function symbolLocationUri(symbol) {
  const location = symbol?.location
  if (!location) {
    return undefined
  }
  if (location.uri) {
    return location.uri
  }
  return location.fsPath ? location : undefined
}

function inlayHintLabel(hint) {
  if (typeof hint.label === 'string') {
    return hint.label
  }
  return Array.isArray(hint.label)
    ? hint.label.map(part => part.value ?? '').join('')
    : ''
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
  if (!left || !right) {
    return false
  }
  if (left.toString() === right.toString()) {
    return true
  }
  return left.scheme === 'file'
    && right.scheme === 'file'
    && canonicalPath(left.fsPath) === canonicalPath(right.fsPath)
}

function canonicalPath(filePath) {
  try {
    return fs.realpathSync.native(filePath)
  }
  catch {
    return path.normalize(filePath)
  }
}

function delay(milliseconds) {
  return new Promise(resolve => setTimeout(resolve, milliseconds))
}

function log(message) {
  process.stdout.write(`[e2e] ${message}\n`)
}

module.exports = { run }
