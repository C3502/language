import type {
  AnalyzeResult,
  OutlineSymbol,
  SourceSpan,
  Diagnostic as TspDiagnostic,
} from 'tsp-native'
import type {
  CompletionItem,
  CompletionItemKind,
  DocumentSymbol,
  Hover,
  InitializeResult,
  Location,
  Position,
  Range,
  SymbolInformation,
  SymbolKind,
  WorkspaceEdit,
} from 'vscode-languageserver/node'
import process from 'node:process'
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

  process.stderr.write(
    `[tsp-language-server] native backend: ${binding.getBackend()}\n`,
  )

  connection.onInitialize(
    (): InitializeResult => ({
      capabilities: {
        positionEncoding: PositionEncodingKind.UTF16,
        textDocumentSync: {
          openClose: true,
          change: 1,
          save: {
            includeText: true,
          },
        },
        hoverProvider: true,
        definitionProvider: true,
        referencesProvider: true,
        completionProvider: {
          triggerCharacters: ['.', '?'],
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
    return {
      contents: {
        kind: MarkupKind.Markdown,
        value: `${declaration.kind} \`${declaration.name}\`\n\n\`\`\`tsp\n${declaration.detail}\n\`\`\``,
      },
      range: spanRange(document, declaration.span),
    }
  })

  connection.onDefinition((params): Location | null => {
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
    else {
      analyses.delete(document.uri)
    }
    void connection.sendDiagnostics({
      uri: document.uri,
      version: document.version,
      diagnostics: analysis.diagnostics.map(diagnostic =>
        lspDiagnostic(document, diagnostic),
      ),
    })
  }
}

function lspDiagnostic(
  document: TextDocument,
  diagnostic: TspDiagnostic,
) {
  return {
    range: spanRange(document, diagnostic.span),
    severity: 1 as const,
    source: 'tsp',
    message: diagnostic.message,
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
