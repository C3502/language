import type {
  AnalyzeResult,
  Declaration,
  OutlineSymbol,
  SourceSpan,
  Diagnostic as TspDiagnostic,
} from 'tsp-native'
import type {
  CompletionItem,
  CompletionItemKind,
  DocumentLink,
  DocumentSymbol,
  Hover,
  InitializeResult,
  Location,
  FoldingRange as LspFoldingRange,
  Position,
  Range,
  SelectionRange,
  SignatureHelp,
  SymbolInformation,
  SymbolKind,
  WorkspaceEdit,
} from 'vscode-languageserver/node'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { TextDocument } from 'vscode-languageserver-textdocument'
import {
  createConnection,
  MarkupKind,
  PositionEncodingKind,
  ProposedFeatures,
  TextDocuments,
  TextEdit,

} from 'vscode-languageserver/node'
import {
  completions,
  declarationForWord,
  flattenOutline,
  isIdentifier,
  references,
  targetAt,
  wordAt,
} from './analysis'
import { loadBinding } from './binding'

export function startServer(): void {
  const binding = loadBinding()
  const connection = createConnection(
    ProposedFeatures.all,
    process.stdin,
    process.stdout,
  )
  const documents = new TextDocuments(TextDocument)
  const analyses = new Map<string, AnalyzeResult>()
  const externalDocuments = new Map<string, OpenDocument>()

  process.stderr.write(
    `[tsp-language-server] native backend: ${binding.getBackend()}\n`,
  )

  connection.onInitialize(
    (): InitializeResult => ({
      capabilities: {
        positionEncoding: PositionEncodingKind.UTF16,
        textDocumentSync: {
          openClose: true,
          change: 2,
          save: {
            includeText: true,
          },
        },
        hoverProvider: true,
        definitionProvider: true,
        referencesProvider: true,
        documentHighlightProvider: true,
        foldingRangeProvider: true,
        selectionRangeProvider: true,
        documentLinkProvider: {
          resolveProvider: false,
        },
        completionProvider: {
          triggerCharacters: ['.', '?'],
        },
        signatureHelpProvider: {
          triggerCharacters: ['(', ','],
        },
        renameProvider: {
          prepareProvider: true,
        },
        documentSymbolProvider: true,
        workspaceSymbolProvider: true,
      },
      serverInfo: {
        name: 'tsp-language-server',
        version: binding.version(),
      },
    }),
  )

  documents.onDidChangeContent(({ document }) => {
    analyzeAndPublish(document)
  })

  documents.onDidSave(({ document }) => {
    analyzeAndPublish(document)
  })

  documents.onDidClose(({ document }) => {
    analyses.delete(document.uri)
    void connection.sendDiagnostics({
      uri: document.uri,
      diagnostics: [],
    })
  })

  connection.onHover((params): Hover | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const word = wordAt(analysis, offset)
    const declaration = word
      ? declarationForWord(analysis, word)
      : undefined
    if (!word || !declaration) {
      return null
    }
    const external = declaration.importSource
      ? followDefinition(document.uri, declaration, new Set())
      : undefined
    const target = external
      ? external.declaration
      : declaration
    return {
      contents: {
        kind: MarkupKind.Markdown,
        value: `${target.kind} \`${target.name}\`\n\n\`\`\`tsp\n${target.detail}\n\`\`\``,
      },
      range: spanRange(document, word.span),
    }
  })

  connection.onDefinition((params): Location | Location[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const word = wordAt(analysis, offset)
    const declaration = word
      ? declarationForWord(analysis, word)
      : undefined
    if (!declaration) {
      return null
    }
    if (declaration.importSource) {
      const external = followDefinition(
        document.uri,
        declaration,
        new Set(),
      )
      if (!external) {
        return null
      }
      return {
        uri: external.document.uri,
        range: spanRange(external.document, external.declaration.span),
      }
    }
    return {
      uri: document.uri,
      range: spanRange(document, declaration.span),
    }
  })

  connection.onReferences((params): Location[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const target = targetAt(analysis, document.offsetAt(params.position))
    if (target === undefined) {
      return null
    }
    return references(
      analysis,
      target,
      params.context.includeDeclaration,
    ).map(span => ({
      uri: document.uri,
      range: spanRange(document, span),
    }))
  })

  connection.onDocumentHighlight((params) => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const target = targetAt(analysis, document.offsetAt(params.position))
    if (target === undefined) {
      return null
    }
    return references(analysis, target, true).map(span => ({
      range: spanRange(document, span),
      kind: 1,
    }))
  })

  connection.onFoldingRanges((params): LspFoldingRange[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return analysis.foldingRanges.flatMap(({ span }) => {
      const start = document.positionAt(span.start)
      const end = document.positionAt(Math.max(span.start, span.end - 1))
      return start.line < end.line
        ? [{ startLine: start.line, endLine: end.line, kind: 'region' }]
        : []
    })
  })

  connection.onSelectionRanges((params): SelectionRange[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return params.positions.map((position) => {
      const offset = document.offsetAt(position)
      return selectionRangeAt(document, analysis, offset)
    })
  })

  connection.onDocumentLinks((params): DocumentLink[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return analysis.moduleReferences.map((reference) => {
      const link: DocumentLink = {
        range: spanRange(document, reference.span),
      }
      const target = resolveModuleUri(document.uri, reference.source)
      if (target) {
        link.target = target
      }
      if (reference.isTypeOnly) {
        link.tooltip = 'Type-only module reference'
      }
      return link
    })
  })

  connection.onCompletion((params) => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return { isIncomplete: false, items: [] }
    }
    const offset = document.offsetAt(params.position)
    const items: CompletionItem[] = completions(
      analysis,
      document.getText(),
      offset,
    ).map(completion => ({
      label: completion.label,
      kind: completion.kind as CompletionItemKind,
      detail: completion.detail,
    }))
    return { isIncomplete: false, items }
  })

  connection.onSignatureHelp((params): SignatureHelp | null => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return null
    }
    const help = binding.signatureHelp(
      document.getText(),
      document.offsetAt(params.position),
    )
    if (!help) {
      return null
    }
    return {
      signatures: help.signatures.map(signature => ({
        label: signature.label,
        parameters: signature.parameters.map(parameter => ({
          label: parameter.label,
        })),
      })),
      activeSignature: help.activeSignature,
      activeParameter: help.activeParameter,
    }
  })

  connection.onPrepareRename((params) => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const word = wordAt(analysis, offset)
    const target = targetAt(analysis, offset)
    if (!word || target === undefined) {
      return null
    }
    return {
      range: spanRange(document, word.span),
      placeholder: analysis.declarations[target]!.name,
    }
  })

  connection.onRenameRequest((params): WorkspaceEdit | null => {
    if (!isIdentifier(params.newName)) {
      throw new Error(`\`${params.newName}\` is not a valid TSP identifier`)
    }
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const target = targetAt(
      analysis,
      document.offsetAt(params.position),
    )
    if (target === undefined) {
      return null
    }
    return {
      changes: {
        [document.uri]: references(analysis, target, true).map(span =>
          TextEdit.replace(spanRange(document, span), params.newName),
        ),
      },
    }
  })

  connection.onDocumentSymbol((params): DocumentSymbol[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return analysis.outline.map(symbol =>
      outlineSymbol(document, symbol),
    )
  })

  connection.onWorkspaceSymbol((params): SymbolInformation[] => {
    const query = params.query.toLowerCase()
    const result: SymbolInformation[] = []
    for (const [uri, analysis] of analyses) {
      const document = documents.get(uri)
      if (!document) {
        continue
      }
      for (const { symbol, parent } of flattenOutline(analysis.outline)) {
        if (query && !symbol.name.toLowerCase().includes(query)) {
          continue
        }
        const information: SymbolInformation = {
          name: symbol.name,
          kind: symbol.lspKind as SymbolKind,
          location: {
            uri,
            range: spanRange(document, symbol.span),
          },
        }
        if (parent) {
          information.containerName = parent.name
        }
        result.push(information)
      }
    }
    return result
  })

  documents.listen(connection)
  connection.listen()

  function analyzeAndPublish(document: TextDocument): void {
    const analysis = binding.analyze(document.getText())
    if (analysis.ok) {
      analyses.set(document.uri, analysis)
    }
    void connection.sendDiagnostics({
      uri: document.uri,
      version: document.version,
      diagnostics: analysis.diagnostics.map(diagnostic =>
        lspDiagnostic(document, diagnostic),
      ),
    })
  }

  function followDefinition(
    fromUri: string,
    declaration: Declaration,
    seen: Set<string>,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    if (!declaration.importSource) {
      return undefined
    }
    const moduleUri = resolveModuleUri(fromUri, declaration.importSource)
    if (!moduleUri) {
      return undefined
    }
    const importedName = declaration.importKind === 'namespace'
      ? '*'
      : declaration.importedName ?? 'default'
    return followExport(moduleUri, importedName, seen)
  }

  function followExport(
    uri: string,
    name: string,
    seen: Set<string>,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    const key = `${uri}#${name}`
    if (seen.has(key)) {
      return undefined
    }
    seen.add(key)

    const snapshot = documentForUri(uri)
    if (!snapshot) {
      return undefined
    }
    const direct = snapshot.analysis.exports.find(binding => binding.name === name)
    if (direct) {
      if (direct.declarationIndex !== null) {
        const declaration
          = snapshot.analysis.declarations[direct.declarationIndex]
        if (declaration?.importSource) {
          return followDefinition(uri, declaration, seen)
        }
        if (declaration) {
          return { document: snapshot.document, declaration }
        }
      }
      if (direct.moduleSource && direct.importedName) {
        const moduleUri = resolveModuleUri(uri, direct.moduleSource)
        return moduleUri
          ? followExport(moduleUri, direct.importedName, seen)
          : undefined
      }
      return {
        document: snapshot.document,
        declaration: exportDeclaration(snapshot, direct.span),
      }
    }

    if (name === '*') {
      return {
        document: snapshot.document,
        declaration: exportDeclaration(snapshot, { start: 0, end: 0 }),
      }
    }

    if (name === 'default') {
      return undefined
    }

    const starMatches = new Map<string, {
      document: TextDocument
      declaration: Declaration
    }>()
    for (const binding of snapshot.analysis.exports) {
      if (binding.name !== '*' || !binding.moduleSource) {
        continue
      }
      const moduleUri = resolveModuleUri(uri, binding.moduleSource)
      if (!moduleUri) {
        continue
      }
      const result = followExport(moduleUri, name, seen)
      if (result) {
        const key = `${result.document.uri}:${result.declaration.span.start}:${result.declaration.span.end}`
        starMatches.set(key, result)
      }
    }
    return starMatches.size === 1
      ? starMatches.values().next().value
      : undefined
  }

  function documentForUri(uri: string): OpenDocument | undefined {
    const document = documents.get(uri)
    const analysis = analyses.get(uri)
    if (document && analysis) {
      return { document, analysis }
    }
    if (document) {
      return undefined
    }
    const cached = externalDocuments.get(uri)
    if (cached) {
      return cached
    }
    if (!uri.startsWith('file:')) {
      return undefined
    }
    try {
      const text = fs.readFileSync(url.fileURLToPath(uri), 'utf8')
      const result = binding.analyze(text)
      if (!result.ok) {
        return undefined
      }
      const snapshot = {
        document: TextDocument.create(uri, 'tsp', 0, text),
        analysis: result,
      }
      externalDocuments.set(uri, snapshot)
      return snapshot
    }
    catch {
      return undefined
    }
  }
}

interface OpenDocument {
  document: TextDocument
  analysis: AnalyzeResult
}

function exportDeclaration(
  snapshot: OpenDocument,
  span: SourceSpan,
): Declaration {
  return {
    name: 'module export',
    span,
    fullSpan: span,
    kind: 'module',
    lspKind: 2,
    completionKind: 9,
    detail: 'module export',
    scope: { start: 0, end: snapshot.document.getText().length },
    lexical: true,
    member: false,
    container: null,
    containerSpan: null,
    typeName: null,
    importSource: null,
    importedName: null,
    importKind: null,
  }
}

function resolveModuleUri(fromUri: string, specifier: string): string | undefined {
  if (
    !fromUri.startsWith('file:')
    || !(
      specifier.startsWith('./')
      || specifier.startsWith('../')
      || specifier.startsWith('/')
    )
  ) {
    return undefined
  }
  try {
    const base = new URL(specifier, fromUri)
    const pathname = url.fileURLToPath(base)
    const candidates = [
      pathname,
      `${pathname}.tsp`,
      path.join(pathname, 'index.tsp'),
    ]
    for (const candidate of candidates) {
      try {
        if (fs.statSync(candidate).isFile()) {
          return url.pathToFileURL(candidate).href
        }
      }
      catch {
        // Continue with the next extension candidate.
      }
    }
  }
  catch {
    return undefined
  }
  return undefined
}

function lspDiagnostic(
  document: TextDocument,
  diagnostic: TspDiagnostic,
) {
  return {
    range: spanRange(document, diagnostic.span),
    severity: 1 as const,
    source: 'tsp',
    code: diagnostic.code,
    message: diagnostic.message,
    data: {
      phase: diagnostic.phase,
    },
  }
}

function spanRange(document: TextDocument, span: SourceSpan): Range {
  const start: Position = document.positionAt(span.start)
  let end: Position = document.positionAt(span.end)
  if (
    start.line === end.line
    && start.character === end.character
    && span.start < document.getText().length
  ) {
    end = document.positionAt(span.start + 1)
  }
  return { start, end }
}

function outlineSymbol(
  document: TextDocument,
  symbol: OutlineSymbol,
): DocumentSymbol {
  return {
    name: symbol.name,
    detail: symbol.detail,
    kind: symbol.lspKind as SymbolKind,
    range: spanRange(document, symbol.span),
    selectionRange: spanRange(document, symbol.selectionSpan),
    children: symbol.children.map(child =>
      outlineSymbol(document, child),
    ),
  }
}

function selectionRangeAt(
  document: TextDocument,
  analysis: AnalyzeResult,
  offset: number,
): SelectionRange {
  const spans = new Map<string, SourceSpan>()
  const word = wordAt(analysis, offset)
  if (word) {
    spans.set(`${word.span.start}:${word.span.end}`, word.span)
  }
  for (const { symbol } of flattenOutline(analysis.outline)) {
    for (const span of [symbol.span, symbol.selectionSpan]) {
      if (span.start <= offset && offset <= span.end) {
        spans.set(`${span.start}:${span.end}`, span)
      }
    }
  }

  const containing = [...spans.values()].sort(
    (left, right) => right.end - right.start - (left.end - left.start),
  )
  let result: SelectionRange | undefined
  for (const span of containing) {
    result = {
      range: spanRange(document, span),
      parent: result,
    }
  }
  return result ?? {
    range: {
      start: document.positionAt(offset),
      end: document.positionAt(offset),
    },
  }
}
