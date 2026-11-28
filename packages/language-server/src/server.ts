import type {
  AnalyzeResult,
  Declaration,
  SemanticToken as NativeSemanticToken,
  SignatureHelp as NativeSignatureHelp,
  OutlineSymbol,
  ProjectDiagnostic,
  SourceSpan,
  Diagnostic as TspDiagnostic,
  Word,
} from 'tsp-native'
import type {
  CodeAction,
  CompletionItem,
  CompletionItemKind,
  DocumentLink,
  DocumentSymbol,
  Hover,
  InitializeResult,
  InlayHint,
  Location,
  Diagnostic as LspDiagnostic,
  FoldingRange as LspFoldingRange,
  Position,
  Range,
  SelectionRange,
  SemanticTokens,
  SignatureHelp,
  SymbolInformation,
  SymbolKind,
  WorkspaceEdit,
} from 'vscode-languageserver/node'
import type { Completion, ParsedTypeReference } from './analysis'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { TextDocument } from 'vscode-languageserver-textdocument'
import {
  CodeActionKind,
  createConnection,
  MarkupKind,
  PositionEncodingKind,
  ProposedFeatures,
  TextDocuments,
  TextEdit,

} from 'vscode-languageserver/node'
import {
  completionReceiver,
  completions,
  declarationForWord,
  declaredTypeFor,
  flattenOutline,
  isIdentifier,
  isReservedWord,
  isTypeDeclaration,
  isUsableAnalysis,
  moduleSpecifierContextAt,
  parseTypeReference,
  references,
  renderTypeReference,
  resolveName,
  resolveWord,
  splitTopLevelTypeParts,
  stdEnumMemberReferenceAtWord,
  stdMemberReferenceAtWord,
  substituteTypeParameters,
  targetAt,
  wordAt,
  wordPrefixStart,
} from './analysis'
import { loadBinding } from './binding'
import { moduleReferencesForAnalysis } from './module-references'
import {
  stdEnumMemberHoverMarkdown,
  stdExport,
  stdExportHoverMarkdown,
  stdModule,
  stdModuleHoverMarkdown,
} from './stdlib'

interface CompilationTargetOptions {
  platform?: string
  architecture?: string
  evaluation?: string
}

function compilationTargetFrom(
  value: unknown,
): CompilationTargetOptions | undefined {
  const object = asObject(value)
  if (!object) {
    return undefined
  }
  const candidates = [
    object,
    asObject(object.tsp),
    asObject(object.compilationTarget),
    asObject(object.target),
  ]
  const config = candidates.find(
    candidate => candidate && hasTargetKeys(candidate),
  )
  if (!config) {
    return undefined
  }
  return {
    platform: targetString(config.platform),
    architecture: targetString(config.architecture),
    evaluation: targetString(config.evaluation),
  }
}

function asObject(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined
}

function hasTargetKeys(object: Record<string, unknown>): boolean {
  return Object.hasOwn(object, 'platform')
    || Object.hasOwn(object, 'architecture')
    || Object.hasOwn(object, 'evaluation')
}

function targetString(value: unknown): string | undefined {
  if (typeof value !== 'string') {
    return undefined
  }
  const normalized = value.trim()
  return normalized || undefined
}

export function startServer(): void {
  const binding = loadBinding()
  const connection = createConnection(
    ProposedFeatures.all,
    process.stdin,
    process.stdout,
  )
  const documents = new TextDocuments(TextDocument)
  const semanticTokenTypes = binding.semanticTokenTypes()
  const semanticTokenTypeIndex = new Map(
    semanticTokenTypes.map((type, index) => [type, index]),
  )
  const analyses = new Map<string, AnalyzeResult>()
  const documentAnalyses = new Map<string, AnalyzeResult>()
  const projectDiagnostics = new Map<string, ProjectDiagnostic[]>()
  const externalDocuments = new Map<string, OpenDocument>()
  let compilationTarget: CompilationTargetOptions = {}
  const symbols = createCrossFileSymbols(
    documents,
    analyses,
    externalDocuments,
    analyzeSource,
    binding.signatureHelp,
  )

  process.stderr.write(
    `[tsp-language-server] native backend: ${binding.getBackend()}\n`,
  )

  connection.onInitialize(
    (params): InitializeResult => {
      const initializedTarget = compilationTargetFrom(
        params.initializationOptions,
      )
      if (initializedTarget) {
        compilationTarget = initializedTarget
      }
      return {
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
          typeDefinitionProvider: true,
          referencesProvider: true,
          documentHighlightProvider: true,
          foldingRangeProvider: true,
          selectionRangeProvider: true,
          documentLinkProvider: {
            resolveProvider: false,
          },
          codeActionProvider: {
            codeActionKinds: [CodeActionKind.QuickFix],
          },
          completionProvider: {
            triggerCharacters: ['.', '?'],
          },
          signatureHelpProvider: {
            triggerCharacters: ['(', ','],
          },
          inlayHintProvider: true,
          renameProvider: {
            prepareProvider: true,
          },
          documentSymbolProvider: true,
          workspaceSymbolProvider: true,
          semanticTokensProvider: {
            legend: {
              tokenTypes: semanticTokenTypes,
              tokenModifiers: [],
            },
            full: true,
            range: false,
          },
        },
        serverInfo: {
          name: 'tsp-language-server',
          version: binding.version(),
        },
      }
    },
  )

  connection.onDidChangeConfiguration((params) => {
    const nextTarget = compilationTargetFrom(params.settings)
    if (!nextTarget) {
      return
    }
    compilationTarget = nextTarget
    externalDocuments.clear()
    for (const openDocument of documents.all()) {
      analyzeDocument(openDocument)
    }
    publishAllDiagnostics()
  })

  documents.onDidChangeContent(({ document }) => {
    analyzeAndPublish(document)
  })

  documents.onDidOpen(({ document }) => {
    externalDocuments.delete(document.uri)
    symbols.clearOccurrenceCache()
  })

  documents.onDidSave(({ document }) => {
    analyzeAndPublish(document)
  })

  documents.onDidClose(({ document }) => {
    analyses.delete(document.uri)
    documentAnalyses.delete(document.uri)
    projectDiagnostics.delete(document.uri)
    externalDocuments.delete(document.uri)
    symbols.clearOccurrenceCache()
    void connection.sendDiagnostics({
      uri: document.uri,
      diagnostics: [],
    })
    refreshProjectDiagnostics()
    for (const openDocument of documents.all()) {
      publishDocumentDiagnostics(openDocument)
    }
  })

  connection.onDidChangeWatchedFiles(() => {
    externalDocuments.clear()
    symbols.clearOccurrenceCache()
    for (const openDocument of documents.all()) {
      analyzeDocument(openDocument)
    }
    publishAllDiagnostics()
  })

  connection.onHover((params): Hover | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const moduleContext = moduleSpecifierContextAt(
      document.getText(),
      offset,
    )
    if (moduleContext && stdModule(moduleContext.specifier)) {
      return {
        contents: {
          kind: MarkupKind.Markdown,
          value: stdModuleHoverMarkdown(moduleContext.specifier),
        },
        range: spanRange(document, {
          start: moduleContext.start,
          end: moduleContext.end,
        }),
      }
    }

    const word = wordAt(analysis, offset)
    const standardEnumMember = word
      ? stdEnumMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && standardEnumMember) {
      return {
        contents: {
          kind: MarkupKind.Markdown,
          value: stdEnumMemberHoverMarkdown(
            standardEnumMember.specifier,
            standardEnumMember.enumName,
            standardEnumMember.memberName,
          ),
        },
        range: spanRange(document, word.span),
      }
    }
    const standardMember = word
      ? stdMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && standardMember) {
      const exportInfo = stdExport(
        standardMember.specifier,
        standardMember.exportName,
      )
      if (exportInfo) {
        return {
          contents: {
            kind: MarkupKind.Markdown,
            value: stdExportHoverMarkdown(
              standardMember.specifier,
              exportInfo,
            ),
          },
          range: spanRange(document, word.span),
        }
      }
    }

    const namespaceMember = symbols.namespaceMemberAt(
      { document, analysis },
      offset,
    )
    if (namespaceMember) {
      return {
        contents: {
          kind: MarkupKind.Markdown,
          value: `${namespaceMember.declaration.kind} \`${namespaceMember.declaration.name}\`\n\n\`\`\`tsp\n${namespaceMember.declaration.detail}\n\`\`\``,
        },
        range: spanRange(document, namespaceMember.word.span),
      }
    }

    const crossDeclaration = word?.member
      ? symbols.declarationAt({ document, analysis }, offset)
      : undefined
    if (crossDeclaration) {
      return {
        contents: {
          kind: MarkupKind.Markdown,
          value: `${crossDeclaration.declaration.kind} \`${crossDeclaration.declaration.name}\`\n\n\`\`\`tsp\n${crossDeclaration.declaration.detail}\n\`\`\``,
        },
        range: spanRange(
          document,
          word?.span ?? crossDeclaration.declaration.span,
        ),
      }
    }

    const declaration = word
      ? declarationForWord(analysis, word)
      : undefined
    if (!word || !declaration) {
      return null
    }
    if (declaration.importSource) {
      const module = stdModule(declaration.importSource)
      if (module) {
        const exportInfo
          = declaration.importKind === 'namespace'
            ? undefined
            : stdExport(
                module.specifier,
                declaration.importedName ?? declaration.name,
              )
        return {
          contents: {
            kind: MarkupKind.Markdown,
            value: exportInfo
              ? stdExportHoverMarkdown(module.specifier, exportInfo)
              : stdModuleHoverMarkdown(module.specifier),
          },
          range: spanRange(document, word.span),
        }
      }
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
    const moduleContext = moduleSpecifierContextAt(
      document.getText(),
      offset,
    )
    if (moduleContext) {
      const target = symbols.resolveModuleUri(
        document.uri,
        moduleContext.specifier,
      )
      return target
        ? {
            uri: target,
            range: {
              start: { line: 0, character: 0 },
              end: { line: 0, character: 0 },
            },
          }
        : null
    }
    const crossFile = symbols.definitionAt(
      { document, analysis },
      offset,
    )
    if (crossFile) {
      return crossFile
    }
    const namespaceMember = symbols.namespaceMemberAt(
      { document, analysis },
      offset,
    )
    if (namespaceMember) {
      return {
        uri: namespaceMember.document.uri,
        range: spanRange(
          namespaceMember.document,
          namespaceMember.declaration.span,
        ),
      }
    }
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

  connection.onTypeDefinition((params): Location | Location[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const crossFile = symbols.typeDefinitionAt(
      { document, analysis },
      offset,
    )
    if (crossFile) {
      return crossFile
    }
    const word = wordAt(analysis, offset)
    const declaration = word
      ? declarationForWord(analysis, word)
      : undefined
    if (!declaration || declaration.importSource) {
      return crossFile
    }
    const typeDeclaration = declaredTypeFor(analysis, declaration)
    if (!typeDeclaration || !isTypeDeclaration(typeDeclaration)) {
      return crossFile
    }
    return {
      uri: document.uri,
      range: spanRange(document, typeDeclaration.span),
    }
  })

  connection.onReferences((params): Location[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const crossFile = symbols.referencesAt(
      { document, analysis },
      document.offsetAt(params.position),
      params.context.includeDeclaration,
    )
    if (crossFile) {
      return crossFile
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
    const namespaceMember = symbols.namespaceMemberHighlightsAt(
      { document, analysis },
      document.offsetAt(params.position),
    )
    if (namespaceMember !== undefined) {
      return namespaceMember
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

  connection.languages.semanticTokens.on((params): SemanticTokens => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return { data: [] }
    }
    return semanticTokens(
      document,
      binding.semanticTokens(
        document.getText(),
        compilationTarget.platform,
        compilationTarget.architecture,
        compilationTarget.evaluation,
      ),
      semanticTokenTypeIndex,
    )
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
    return moduleReferencesForAnalysis(
      analysis,
      document.getText(),
    ).map((reference) => {
      const link: DocumentLink = {
        range: spanRange(document, reference.span),
      }
      const target = symbols.resolveModuleUri(
        document.uri,
        reference.source,
      )
      if (target) {
        link.target = target
      }
      if (reference.isTypeOnly) {
        link.tooltip = 'Type-only module reference'
      }
      else if (reference.isDynamic) {
        link.tooltip = 'Dynamic module reference'
      }
      return link
    })
  })

  connection.onCodeAction((params): CodeAction[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return stdImportCodeActions(
      document,
      analysis,
      params.context.diagnostics,
    )
  })

  connection.onCompletion((params) => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return { isIncomplete: false, items: [] }
    }
    const offset = document.offsetAt(params.position)
    const text = document.getText()
    let analysis = analyses.get(params.textDocument.uri)
    if (!analysis || analysis.declarations.length === 0) {
      analysis = analyzeForCompletion(text, offset) ?? analysis
    }
    const localCompletions = completions(analysis, text, offset)
    const crossFile = analysis
      ? symbols.memberCompletions(
          { document, analysis },
          text,
          offset,
        )
      : undefined
    const merged = mergeCompletions(localCompletions, crossFile).map(
      (completion): CompletionItem => {
        const item: CompletionItem = {
          label: completion.label,
          kind: completion.kind as CompletionItemKind,
          detail: completion.detail,
        }
        if (completion.replacementSpan) {
          item.textEdit = TextEdit.replace(
            {
              start: document.positionAt(completion.replacementSpan.start),
              end: document.positionAt(completion.replacementSpan.end),
            },
            completion.label,
          )
        }
        return item
      },
    )
    return { isIncomplete: false, items: merged }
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
      const analysis = analyses.get(params.textDocument.uri)
      const crossFile = analysis
        ? symbols.signatureHelp(
            { document, analysis },
            document.getText(),
            document.offsetAt(params.position),
          )
        : undefined
      return crossFile
        ? {
            signatures: crossFile.signatures.map(signature => ({
              label: signature.label,
              parameters: signature.parameters.map(parameter => ({
                label: parameter.label,
              })),
            })),
            activeSignature: crossFile.activeSignature,
            activeParameter: crossFile.activeParameter,
          }
        : null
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

  connection.languages.inlayHint.on((params): InlayHint[] => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return []
    }
    const text = document.getText()
    const start = document.offsetAt(params.range.start)
    const end = document.offsetAt(params.range.end)
    if (end < start) {
      return []
    }
    const seenPositions = new Set<number>()
    return analysis.declarations
      .filter(declaration =>
        start <= declaration.span.end
        && declaration.span.end <= end
        && isUnannotatedLetOrConst(text, declaration),
      )
      .flatMap((declaration): InlayHint[] => {
        const typeName = declaration.typeName?.trim()
        if (!typeName || !seenPositions.add(declaration.span.end)) {
          return []
        }
        return [{
          position: document.positionAt(declaration.span.end),
          label: `: ${typeName}`,
          kind: 1,
        }]
      })
      .sort((left, right) =>
        left.position.line - right.position.line
        || left.position.character - right.position.character,
      )
  })

  connection.onPrepareRename((params) => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const crossFile = symbols.prepareRenameAt(
      { document, analysis },
      offset,
    )
    if (crossFile !== undefined) {
      return crossFile
    }
    const word = wordAt(analysis, offset)
    const target = targetAt(analysis, offset)
    if (!word || target === undefined) {
      return null
    }
    const declaration = analysis.declarations[target]
    if (!declaration || isReservedWord(declaration.name)) {
      return null
    }
    return {
      range: spanRange(document, word.span),
      placeholder: declaration.name,
    }
  })

  connection.onRenameRequest((params): WorkspaceEdit | null => {
    if (!isIdentifier(params.newName)) {
      throw new Error(`\`${params.newName}\` is not a valid TSP identifier`)
    }
    if (isReservedWord(params.newName)) {
      throw new Error(`\`${params.newName}\` is a reserved TSP keyword`)
    }
    const document = documents.get(params.textDocument.uri)
    const analysis = analyses.get(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const crossFile = symbols.renameAt(
      { document, analysis },
      document.offsetAt(params.position),
      params.newName,
    )
    if (crossFile !== undefined) {
      return crossFile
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
    if (!document) {
      return null
    }
    if (!analysis) {
      return []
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

  function analyzeSource(text: string): AnalyzeResult {
    return binding.analyze(
      text,
      compilationTarget.platform,
      compilationTarget.architecture,
      compilationTarget.evaluation,
    )
  }

  function analyzeAndPublish(document: TextDocument): void {
    analyzeDocument(document)
    publishAllDiagnostics()
  }

  function analyzeDocument(document: TextDocument): void {
    const analysis = analyzeSource(document.getText())
    documentAnalyses.set(document.uri, analysis)
    if (isUsableAnalysis(analysis)) {
      analyses.set(document.uri, analysis)
    }
    else {
      analyses.delete(document.uri)
    }
  }

  function publishAllDiagnostics(): void {
    refreshProjectDiagnostics()
    for (const openDocument of documents.all()) {
      publishDocumentDiagnostics(openDocument)
    }
  }

  function publishDocumentDiagnostics(document: TextDocument): void {
    const diagnostics = [
      ...(documentAnalyses.get(document.uri)?.diagnostics ?? []),
      ...(projectDiagnostics.get(document.uri) ?? []),
    ]
    void connection.sendDiagnostics({
      uri: document.uri,
      version: document.version,
      diagnostics: diagnostics.map(diagnostic =>
        lspDiagnostic(document, diagnostic),
      ),
    })
  }

  function refreshProjectDiagnostics(): void {
    const collection = collectProjectSources()
    const result = binding.checkProject(
      JSON.stringify(
        collection.sources.map(source => ({
          path: source.path,
          source: source.source,
        })),
      ),
      compilationTarget.platform,
      compilationTarget.architecture,
      compilationTarget.evaluation,
    )
    const diagnostics = [...result, ...collection.diagnostics]
    const byPath = new Map<string, ProjectDiagnostic[]>()
    for (const diagnostic of diagnostics) {
      const key = normalizeProjectPath(diagnostic.path)
      const fileDiagnostics = byPath.get(key) ?? []
      fileDiagnostics.push(diagnostic)
      byPath.set(key, fileDiagnostics)
    }

    projectDiagnostics.clear()
    for (const document of documents.all()) {
      const path = fileUriPath(document.uri)
      projectDiagnostics.set(
        document.uri,
        path
          ? byPath.get(normalizeProjectPath(path)) ?? []
          : [],
      )
    }
  }

  function collectProjectSources(): {
    sources: Array<{
      path: string
      source: string
      uri: string
    }>
    diagnostics: ProjectDiagnostic[]
  } {
    const sources = new Map<string, {
      path: string
      source: string
      uri: string
    }>()
    const openByPath = new Map<string, {
      path: string
      source: string
      uri: string
    }>()
    const pending: Array<{
      path: string
      source: string
      uri: string
    }> = []
    const diagnostics: ProjectDiagnostic[] = []
    const diagnosedMissing = new Set<string>()

    for (const document of documents.all()) {
      const path = fileUriPath(document.uri)
      if (!path) {
        continue
      }
      const entry = {
        path,
        source: document.getText(),
        uri: document.uri,
      }
      openByPath.set(normalizeProjectPath(path), entry)
      pending.push(entry)
    }

    const visited = new Set<string>()
    while (pending.length > 0) {
      const current = pending.pop()!
      const currentPath = normalizeProjectPath(current.path)
      if (!visited.add(currentPath)) {
        continue
      }
      sources.set(currentPath, current)
      const analysis = documentAnalyses.get(current.uri)
        ?? analyzeSource(current.source)
      for (const reference of moduleReferencesForAnalysis(
        analysis,
        current.source,
      )) {
        const candidates = relativeModuleCandidates(
          current.uri,
          reference.source,
        )
        let found = false
        for (const candidate of candidates) {
          const candidatePath = fileUriPath(candidate)
          if (!candidatePath) {
            continue
          }
          const candidateKey = normalizeProjectPath(candidatePath)
          if (visited.has(candidateKey) || sources.has(candidateKey)) {
            found = true
            continue
          }
          const open = openByPath.get(candidateKey)
          if (open) {
            found = true
            pending.push(open)
            continue
          }
          try {
            if (fs.statSync(candidatePath).isFile()) {
              found = true
              pending.push({
                path: candidatePath,
                source: fs.readFileSync(candidatePath, 'utf8'),
                uri: candidate,
              })
            }
          }
          catch {
            // A missing dependency is diagnosed by checkProject.
          }
        }
        if (
          reference.isDynamic
          && !found
          && candidates.length > 0
          && !diagnosedMissing.has(
            `${current.path}:${reference.span.start}:${reference.span.end}`,
          )
        ) {
          diagnosedMissing.add(
            `${current.path}:${reference.span.start}:${reference.span.end}`,
          )
          diagnostics.push({
            path: current.path,
            message: `cannot resolve module \`${reference.source}\` from \`${current.path}\``,
            span: reference.span,
            code: 'module-not-found',
            phase: 'project',
          })
        }
      }
    }

    return {
      sources: [...sources.values()],
      diagnostics,
    }
  }

  function analyzeForCompletion(
    text: string,
    offset: number,
  ): AnalyzeResult | undefined {
    const analysis = analyzeSource(text)
    if (analysis.ok || analysis.declarations.length > 0) {
      return analysis
    }
    const marker = '__tspCompletion'
    const recovered = analyzeSource(
      `${text.slice(0, offset)}${marker}${text.slice(offset)}`,
    )
    return recovered.declarations.length > 0 ? recovered : analysis
  }

  function followDefinition(
    fromUri: string,
    declaration: Declaration,
    seen: Set<string>,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    if (!declaration.importSource) {
      return undefined
    }
    const moduleUri = symbols.resolveModuleUri(
      fromUri,
      declaration.importSource,
    )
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
        const moduleUri = symbols.resolveModuleUri(uri, direct.moduleSource)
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
      const moduleUri = symbols.resolveModuleUri(uri, binding.moduleSource)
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
    return symbols.documentForUri(uri)
  }
}

interface OpenDocument {
  document: TextDocument
  analysis: AnalyzeResult
}

interface DeclarationTarget {
  kind: 'declaration'
  key: string
  uri: string
  name: string
  declaration: Declaration
  declarationIndex: number
}

interface ModuleTarget {
  kind: 'module'
  key: string
  uri: string
  name: string
}

type GlobalTarget = DeclarationTarget | ModuleTarget

interface LocalBinding {
  key: string
  uri: string
  name: string
  declaration: Declaration
  declarationIndex: number
}

interface SemanticOccurrence {
  uri: string
  document: TextDocument
  analysis: AnalyzeResult
  word: Word
  logical?: GlobalTarget
  binding?: LocalBinding
  localAlias: boolean
  renamable: boolean
  role:
    | 'source'
    | 'import-alias'
    | 'import-source'
    | 'export-alias'
    | 'export-source'
    | 'namespace-alias'
    | 'namespace-member'
}

interface ImportSpecifierInfo {
  declarationIndex: number
  localSpan: SourceSpan
  sourceSpan?: SourceSpan
}

interface ExportSpecifierInfo {
  exportIndex: number
  exportedSpan: SourceSpan
  sourceSpan?: SourceSpan
}

interface NamedSpecifierPair {
  source: SourceSpan
  exported: SourceSpan
}

interface ExportResolution {
  target?: GlobalTarget
  ambiguous: boolean
}

interface TypeTarget {
  uri: string
  declarationIndex: number
  substitutions: ReadonlyMap<string, string>
}

type ReceiverTarget
  = | { kind: 'type', target: TypeTarget, related: TypeTarget[], side: 'instance' | 'static' }
    | { kind: 'namespace', uri: string, path: string }

interface WorkspaceMember {
  declaringType: TypeTarget
  declarationIndex: number
  name: string
  kind: string
  completionKind: number
  detail: string
  typeName: string | null
  span: SourceSpan
  isStatic: boolean
}

interface CallContext {
  open: number
  name: string
  receiver?: string
  isConstructor: boolean
  argumentsText: string
  activeParameter: number
}

interface SignaturePlan {
  snapshot: OpenDocument
  expression: string
  instanceType?: string
  declarations: Declaration[]
}

function createCrossFileSymbols(
  documents: TextDocuments<TextDocument>,
  analyses: Map<string, AnalyzeResult>,
  externalDocuments: Map<string, OpenDocument>,
  analyzeSource: (text: string) => AnalyzeResult,
  nativeSignatureHelp: (source: string, offset: number) => NativeSignatureHelp | null,
) {
  const importInfoCache = new WeakMap<AnalyzeResult, ImportSpecifierInfo[]>()
  const exportInfoCache = new WeakMap<AnalyzeResult, ExportSpecifierInfo[]>()
  let occurrenceCache = new WeakMap<
    AnalyzeResult,
    Map<string, SemanticOccurrence | undefined>
  >()

  function clearOccurrenceCache(): void {
    occurrenceCache = new WeakMap()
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
    if (!uri.startsWith('file:')) {
      return undefined
    }
    try {
      const text = fs.readFileSync(url.fileURLToPath(uri), 'utf8')
      const cached = externalDocuments.get(uri)
      if (cached?.document.getText() === text) {
        return cached
      }
      externalDocuments.delete(uri)
      clearOccurrenceCache()
      const result = analyzeSource(text)
      if (!isUsableAnalysis(result)) {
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
      externalDocuments.delete(uri)
      return undefined
    }
  }

  function resolveDocumentUri(
    fromUri: string,
    specifier: string,
  ): string | undefined {
    return resolveModuleUri(
      fromUri,
      specifier,
      uri => documents.get(uri) !== undefined,
    )
  }

  function allKnownSnapshots(): OpenDocument[] {
    const snapshots = new Map<string, OpenDocument>()
    const openUris = new Set<string>()
    for (const document of documents.all()) {
      openUris.add(document.uri)
      const analysis = analyses.get(document.uri)
      if (analysis) {
        snapshots.set(document.uri, { document, analysis })
      }
    }
    for (const uri of [...externalDocuments.keys()]) {
      if (!openUris.has(uri)) {
        const snapshot = documentForUri(uri)
        if (snapshot) {
          snapshots.set(uri, snapshot)
        }
      }
    }
    return [...snapshots.values()]
  }

  function referencesAt(
    snapshot: OpenDocument,
    offset: number,
    includeDeclaration: boolean,
  ): Location[] | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (!occurrence) {
      return undefined
    }
    const selected = collectOccurrences(snapshot, occurrence, true)
    if (!selected) {
      return undefined
    }
    const locations = selected
      .filter(
        candidate =>
          includeDeclaration
          || !isDefinitionOccurrence(candidate, occurrence),
      )
      .map(candidate => ({
        uri: candidate.uri,
        range: spanRange(candidate.document, candidate.word.span),
      }))
      .sort(compareLocations)
    return dedupeLocations(locations)
  }

  function namespaceMemberAt(
    snapshot: OpenDocument,
    offset: number,
  ): {
    document: TextDocument
    declaration: Declaration
    word: Word
  } | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (
      !word
      || occurrence?.role !== 'namespace-member'
      || occurrence.logical?.kind !== 'declaration'
    ) {
      return undefined
    }
    const target = documentForUri(occurrence.logical.uri)
    if (!target) {
      return undefined
    }
    return {
      document: target.document,
      declaration:
        target.analysis.declarations[
          occurrence.logical.declarationIndex
        ] ?? occurrence.logical.declaration,
      word,
    }
  }

  function typeDefinitionAt(
    snapshot: OpenDocument,
    offset: number,
  ): Location | null {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (!word || !occurrence) {
      return null
    }
    const declaration = declarationForOccurrence(occurrence)
    if (!declaration) {
      return null
    }
    const target = resolveTypeDefinition(
      declaration.uri,
      declaration.declaration,
      new Set(),
    )
    return target
      ? {
          uri: target.document.uri,
          range: spanRange(target.document, target.declaration.span),
        }
      : null
  }

  function resolveTypeDefinition(
    uri: string,
    declaration: Declaration,
    seen: Set<string>,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    const key = `${uri}:${declaration.span.start}:${declaration.span.end}`
    if (seen.has(key)) {
      return undefined
    }
    seen.add(key)
    const result = (() => {
      const snapshot = documentForUri(uri)
      if (!snapshot) {
        return undefined
      }
      if (declaration.importSource) {
        return followImportedType(
          snapshot,
          declaration,
          seen,
        )
      }
      const declared = declaredTypeFor(snapshot.analysis, declaration)
      if (!declared) {
        return undefined
      }
      if (declared.importSource) {
        return followImportedType(
          snapshot,
          declared,
          seen,
        )
      }
      return isTypeDeclaration(declared)
        ? {
            document: snapshot.document,
            declaration: declared,
          }
        : undefined
    })()
    seen.delete(key)
    return result
  }

  function followImportedType(
    snapshot: OpenDocument,
    declaration: Declaration,
    seen: Set<string>,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    const resolution = resolveImportTarget(snapshot, declaration)
    if (
      resolution.ambiguous
      || resolution.target?.kind !== 'declaration'
    ) {
      return undefined
    }
    const target = documentForUri(resolution.target.uri)
    const targetDeclaration
      = target?.analysis.declarations[resolution.target.declarationIndex]
    if (!target || !targetDeclaration) {
      return undefined
    }
    return resolveTypeDefinition(
      resolution.target.uri,
      targetDeclaration,
      seen,
    )
  }

  function namespaceMemberHighlightsAt(
    snapshot: OpenDocument,
    offset: number,
  ): Array<{ range: Range, kind: 1 }> | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (!word || occurrence?.role !== 'namespace-member') {
      return undefined
    }
    const selected = collectOccurrences(snapshot, occurrence, true)
    if (!selected) {
      return undefined
    }
    const locations = selected
      .filter(candidate => candidate.uri === snapshot.document.uri)
      .map(candidate => ({
        uri: candidate.uri,
        range: spanRange(candidate.document, candidate.word.span),
      }))
      .sort(compareLocations)
    return dedupeLocations(locations).map(({ range }) => ({
      range,
      kind: 1,
    }))
  }

  function prepareRenameAt(
    snapshot: OpenDocument,
    offset: number,
  ): { range: Range, placeholder: string } | null | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (!word || !occurrence) {
      return undefined
    }
    const placeholder = occurrence.localAlias
      ? occurrence.binding?.name
      : occurrence.logical?.kind === 'declaration'
        ? occurrence.logical.name
        : word.text
    if (
      !placeholder
      || !occurrence.renamable
      || !isIdentifier(placeholder)
      || isReservedWord(placeholder)
    ) {
      return null
    }
    return {
      range: spanRange(snapshot.document, word.span),
      placeholder,
    }
  }

  function renameAt(
    snapshot: OpenDocument,
    offset: number,
    newName: string,
  ): WorkspaceEdit | null | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (!word || !occurrence || !occurrence.renamable) {
      return undefined
    }
    const selected = collectOccurrences(snapshot, occurrence)
    if (!selected) {
      return undefined
    }
    const edits = selected.filter(candidate => candidate.renamable)
    if (edits.length === 0) {
      return null
    }
    const oldName = occurrence.localAlias
      ? occurrence.binding?.name
      : occurrence.logical?.kind === 'declaration'
        ? occurrence.logical.name
        : word.text
    if (oldName === newName) {
      return null
    }
    assertNoRenameConflicts(edits, newName)

    const changes: Record<string, TextEdit[]> = {}
    for (const candidate of edits) {
      const fileEdits = changes[candidate.uri] ?? []
      fileEdits.push(
        TextEdit.replace(
          spanRange(candidate.document, candidate.word.span),
          newName,
        ),
      )
      changes[candidate.uri] = fileEdits
    }
    for (const fileEdits of Object.values(changes)) {
      fileEdits.sort((left, right) =>
        comparePositions(left.range.start, right.range.start),
      )
    }
    return { changes }
  }

  function collectOccurrences(
    snapshot: OpenDocument,
    occurrence: SemanticOccurrence,
    preferLogical = false,
  ): SemanticOccurrence[] | undefined {
    if (
      occurrence.localAlias
      && occurrence.binding
      && (!preferLogical || occurrence.role === 'namespace-alias')
    ) {
      const key = occurrence.binding.key
      return snapshot.analysis.words.flatMap((word) => {
        const candidate = occurrenceForWord(snapshot, word)
        return candidate?.binding?.key === key ? [candidate] : []
      })
    }
    if (!occurrence.logical) {
      return undefined
    }
    const key = occurrence.logical.key
    const result: SemanticOccurrence[] = []
    const processed = new Set<string>()
    while (true) {
      const pending = allKnownSnapshots().filter(
        candidate => !processed.has(candidate.document.uri),
      )
      if (pending.length === 0) {
        break
      }
      for (const known of pending) {
        processed.add(known.document.uri)
        for (const word of known.analysis.words) {
          const candidate = occurrenceForWord(known, word)
          if (candidate?.logical?.key === key) {
            result.push(candidate)
          }
        }
      }
    }
    return result
  }

  function isDefinitionOccurrence(
    candidate: SemanticOccurrence,
    target: SemanticOccurrence,
  ): boolean {
    if (target.localAlias && target.binding) {
      return (
        candidate.uri === target.binding.uri
        && sameSpan(candidate.word.span, target.binding.declaration.span)
      )
    }
    if (target.logical?.kind !== 'declaration') {
      return false
    }
    return (
      candidate.uri === target.logical.uri
      && sameSpan(candidate.word.span, target.logical.declaration.span)
    )
  }

  function assertNoRenameConflicts(
    occurrences: SemanticOccurrence[],
    newName: string,
  ): void {
    const byUri = new Map<string, SemanticOccurrence[]>()
    for (const occurrence of occurrences) {
      const fileOccurrences = byUri.get(occurrence.uri) ?? []
      fileOccurrences.push(occurrence)
      byUri.set(occurrence.uri, fileOccurrences)
    }
    for (const [uri, fileOccurrences] of byUri) {
      const snapshot = documentForUri(uri)
      if (!snapshot) {
        throw new Error(`Cannot verify rename safety for ${uri}`)
      }
      for (const occurrence of fileOccurrences) {
        const target = declarationForOccurrence(occurrence)
        const conflict = snapshot.analysis.declarations.find(
          declaration =>
            declaration.lexical
            && !declaration.member
            && declaration.name === newName
            && (
              spanContains(
                declaration.scope,
                occurrence.word.span.start,
              )
              || (
                target?.uri === uri
                && target.declaration.lexical
                && !target.declaration.member
                && sameSpan(declaration.scope, target.declaration.scope)
              )
            ),
        )
        if (conflict) {
          throw new Error(
            `Renaming to \`${newName}\` conflicts with \`${newName}\` in ${uri}`,
          )
        }
        if (target?.uri === uri) {
          const memberConflict = snapshot.analysis.declarations.find(
            declaration =>
              declaration.name === newName
              && sameMemberContainer(
                declaration,
                target.declaration,
              ),
          )
          if (memberConflict) {
            throw new Error(
              `Renaming to \`${newName}\` conflicts with an existing member in ${uri}`,
            )
          }
        }
      }
      const touchingExports = fileOccurrences.some(
        occurrence =>
          occurrence.role === 'export-alias'
          || occurrence.role === 'export-source',
      )
      if (
        touchingExports
        && snapshot.analysis.exports.some(
          exportBinding => exportBinding.name === newName,
        )
      ) {
        throw new Error(
          `Renaming to \`${newName}\` conflicts with an existing export in ${uri}`,
        )
      }
    }
  }

  function declarationForOccurrence(
    occurrence: SemanticOccurrence,
  ): { uri: string, declaration: Declaration } | undefined {
    if (occurrence.logical?.kind === 'declaration') {
      return {
        uri: occurrence.logical.uri,
        declaration: occurrence.logical.declaration,
      }
    }
    if (occurrence.localAlias && occurrence.binding) {
      return {
        uri: occurrence.binding.uri,
        declaration: occurrence.binding.declaration,
      }
    }
    return undefined
  }

  function occurrenceForWord(
    snapshot: OpenDocument,
    word: Word,
  ): SemanticOccurrence | undefined {
    let cache = occurrenceCache.get(snapshot.analysis)
    if (!cache) {
      cache = new Map()
      occurrenceCache.set(snapshot.analysis, cache)
    }
    const key = `${word.span.start}:${word.span.end}`
    if (cache.has(key)) {
      return cache.get(key)
    }
    const occurrence = classifyWord(snapshot, word)
    cache.set(key, occurrence)
    return occurrence
  }

  function classifyWord(
    snapshot: OpenDocument,
    word: Word,
  ): SemanticOccurrence | undefined {
    const imports = importSpecifiers(snapshot)
    const localImport = imports.find(
      info => sameSpan(info.localSpan, word.span),
    )
    if (localImport) {
      return importOccurrence(snapshot, localImport, word)
    }
    const sourceImport = imports.find(
      info =>
        info.sourceSpan !== undefined
        && sameSpan(info.sourceSpan, word.span),
    )
    if (sourceImport) {
      return importSourceOccurrence(snapshot, sourceImport, word)
    }

    const exports = exportSpecifiers(snapshot)
    const exportInfo = exports.find(
      info =>
        sameSpan(info.exportedSpan, word.span)
        || (
          info.sourceSpan !== undefined
          && sameSpan(info.sourceSpan, word.span)
        ),
    )
    if (exportInfo) {
      return exportOccurrence(snapshot, exportInfo, word)
    }

    const memberTarget = namespaceMemberTarget(snapshot, word)
    if (memberTarget) {
      return {
        uri: snapshot.document.uri,
        document: snapshot.document,
        analysis: snapshot.analysis,
        word,
        logical: memberTarget,
        localAlias: false,
        renamable: !isReservedWord(word.text),
        role: 'namespace-member',
      }
    }

    const typeMemberTarget = memberTargetForWord(
      snapshot,
      word,
      word.span.start,
    )
    if (typeMemberTarget) {
      return {
        uri: snapshot.document.uri,
        document: snapshot.document,
        analysis: snapshot.analysis,
        word,
        logical: typeMemberTarget,
        localAlias: false,
        renamable: !isReservedWord(word.text),
        role: 'source',
      }
    }

    const declarationIndex = resolveWord(snapshot.analysis, word)
    if (declarationIndex === undefined) {
      return undefined
    }
    const declaration = snapshot.analysis.declarations[declarationIndex]
    if (!declaration) {
      return undefined
    }
    if (declaration.importSource) {
      return importDeclarationOccurrence(
        snapshot,
        declarationIndex,
        word,
      )
    }
    return {
      uri: snapshot.document.uri,
      document: snapshot.document,
      analysis: snapshot.analysis,
      word,
      logical: declarationTarget(snapshot, declarationIndex),
      binding: {
        key: `declaration:${snapshot.document.uri}:${declaration.span.start}:${declaration.span.end}`,
        uri: snapshot.document.uri,
        name: declaration.name,
        declaration,
        declarationIndex,
      },
      localAlias: false,
      renamable: !isReservedWord(word.text),
      role: 'source',
    }
  }

  function importOccurrence(
    snapshot: OpenDocument,
    info: ImportSpecifierInfo,
    word: Word,
  ): SemanticOccurrence | undefined {
    return importDeclarationOccurrence(
      snapshot,
      info.declarationIndex,
      word,
    )
  }

  function importSourceOccurrence(
    snapshot: OpenDocument,
    info: ImportSpecifierInfo,
    word: Word,
  ): SemanticOccurrence | undefined {
    const declaration
      = snapshot.analysis.declarations[info.declarationIndex]
    if (!declaration) {
      return undefined
    }
    const resolution = resolveImportTarget(snapshot, declaration)
    if (!resolution.target || resolution.ambiguous) {
      return undefined
    }
    return {
      uri: snapshot.document.uri,
      document: snapshot.document,
      analysis: snapshot.analysis,
      word,
      logical: resolution.target,
      localAlias: false,
      renamable: !isReservedWord(word.text),
      role: 'import-source',
    }
  }

  function importDeclarationOccurrence(
    snapshot: OpenDocument,
    declarationIndex: number,
    word: Word,
  ): SemanticOccurrence | undefined {
    const declaration = snapshot.analysis.declarations[declarationIndex]
    if (!declaration?.importSource) {
      return undefined
    }
    const resolution = resolveImportTarget(snapshot, declaration)
    const namespace = declaration.importKind === 'namespace'
    const localAlias
      = namespace
        || declaration.importKind === 'default'
        || declaration.name !== declaration.importedName
        || !resolution.target
        || resolution.ambiguous
    return {
      uri: snapshot.document.uri,
      document: snapshot.document,
      analysis: snapshot.analysis,
      word,
      logical: resolution.target,
      binding: {
        key: `import:${snapshot.document.uri}:${declaration.span.start}:${declaration.span.end}`,
        uri: snapshot.document.uri,
        name: declaration.name,
        declaration,
        declarationIndex,
      },
      localAlias,
      renamable: !isReservedWord(word.text),
      role: namespace
        ? 'namespace-alias'
        : localAlias
          ? 'import-alias'
          : 'import-source',
    }
  }

  function exportOccurrence(
    snapshot: OpenDocument,
    info: ExportSpecifierInfo,
    word: Word,
  ): SemanticOccurrence | undefined {
    const exportBinding = snapshot.analysis.exports[info.exportIndex]
    if (!exportBinding) {
      return undefined
    }
    const source = info.sourceSpan !== undefined
      && sameSpan(info.sourceSpan, word.span)
    const resolution = source
      ? resolveExportSourceTarget(snapshot, exportBinding)
      : lookupExport(snapshot.document.uri, exportBinding.name, new Set())
    if (!resolution.target || resolution.ambiguous) {
      return undefined
    }
    return {
      uri: snapshot.document.uri,
      document: snapshot.document,
      analysis: snapshot.analysis,
      word,
      logical: resolution.target,
      localAlias: false,
      renamable: !isReservedWord(word.text),
      role: source ? 'export-source' : 'export-alias',
    }
  }

  function importSpecifiers(
    snapshot: OpenDocument,
  ): ImportSpecifierInfo[] {
    const cached = importInfoCache.get(snapshot.analysis)
    if (cached) {
      return cached
    }
    const result: ImportSpecifierInfo[] = []
    for (const [index, declaration] of snapshot.analysis.declarations.entries()) {
      if (!declaration.importSource) {
        continue
      }
      if (declaration.importKind !== 'named') {
        result.push({
          declarationIndex: index,
          localSpan: declaration.span,
        })
        continue
      }
      const pair = namedSpecifierPairs(
        snapshot,
        declaration.fullSpan,
        declaration.span,
      ).find(candidate => sameSpan(candidate.exported, declaration.span))
      result.push({
        declarationIndex: index,
        localSpan: declaration.span,
        sourceSpan:
          pair && !sameSpan(pair.source, declaration.span)
            ? pair.source
            : undefined,
      })
    }
    importInfoCache.set(snapshot.analysis, result)
    return result
  }

  function exportSpecifiers(
    snapshot: OpenDocument,
  ): ExportSpecifierInfo[] {
    const cached = exportInfoCache.get(snapshot.analysis)
    if (cached) {
      return cached
    }
    const result: ExportSpecifierInfo[] = []
    for (const [index, exportBinding] of snapshot.analysis.exports.entries()) {
      if (exportBinding.name === '*' && exportBinding.moduleSource) {
        continue
      }
      const pair = namedSpecifierPairs(
        snapshot,
        exportStatementBounds(snapshot, exportBinding.span),
        exportBinding.span,
      ).find(candidate => sameSpan(candidate.exported, exportBinding.span))
      result.push({
        exportIndex: index,
        exportedSpan: exportBinding.span,
        sourceSpan: pair?.source,
      })
    }
    exportInfoCache.set(snapshot.analysis, result)
    return result
  }

  function namedSpecifierPairs(
    snapshot: OpenDocument,
    bounds: SourceSpan,
    marker: SourceSpan,
  ): NamedSpecifierPair[] {
    const text = snapshot.document.getText()
    const braceStart = text.lastIndexOf('{', marker.start)
    if (braceStart < bounds.start) {
      return []
    }
    const braceEnd = text.indexOf('}', marker.end)
    if (braceEnd < 0 || braceEnd > bounds.end) {
      return []
    }
    const words = snapshot.analysis.words.filter(
      word => word.span.start > braceStart && word.span.end < braceEnd,
    )
    const segments: Array<{ start: number, end: number }> = []
    let segmentStart = braceStart + 1
    for (let index = braceStart + 1; index < braceEnd; index += 1) {
      if (text[index] === ',') {
        segments.push({ start: segmentStart, end: index })
        segmentStart = index + 1
      }
    }
    segments.push({ start: segmentStart, end: braceEnd })

    const pairs: NamedSpecifierPair[] = []
    for (const segment of segments) {
      const rawWords = words.filter(
        word =>
          word.span.start >= segment.start
          && word.span.end <= segment.end,
      )
      const hasAs = rawWords.some(word => word.text === 'as')
      let segmentWords = rawWords.filter(word => word.text !== 'as')
      if (
        !hasAs
        && segmentWords[0]?.text === 'type'
        && segmentWords.length > 1
      ) {
        segmentWords = segmentWords.slice(1)
      }
      const first = segmentWords[0]
      const last = segmentWords.at(-1)
      if (first && last) {
        pairs.push({ source: first.span, exported: last.span })
      }
    }
    return pairs
  }

  function exportStatementBounds(
    snapshot: OpenDocument,
    marker: SourceSpan,
  ): SourceSpan {
    const text = snapshot.document.getText()
    const exportWord = [...snapshot.analysis.words]
      .reverse()
      .find(
        word =>
          word.text === 'export'
          && word.span.end <= marker.start
          && !text.slice(word.span.end, marker.start).includes(';'),
      )
    const start = exportWord?.span.start ?? Math.max(0, marker.start - 200)
    const semicolon = text.indexOf(';', marker.end)
    return {
      start,
      end: semicolon < 0 ? text.length : semicolon + 1,
    }
  }

  function namespaceMemberTarget(
    snapshot: OpenDocument,
    word: Word,
  ): GlobalTarget | undefined {
    if (!word.member || !word.receiver) {
      return undefined
    }
    const namespace = resolveNamespaceReceiver(
      snapshot,
      word.span.start,
      word.receiver,
    )
    if (!namespace) {
      return undefined
    }
    const target = documentForUri(namespace.uri)
    if (!target) {
      return undefined
    }
    if (namespace.path) {
      const member = target.analysis.namespaceMembers.find(
        candidate =>
          candidate.namespace === namespace.path
          && candidate.name === word.text,
      )
      if (
        !member
        || (
          !member.exported
          && !isInsideNamespace(target, namespace.path, word.span.start)
        )
      ) {
        return undefined
      }
      return declarationTarget(target, member.declarationIndex)
    }

    const resolution = lookupExport(namespace.uri, word.text, new Set())
    return resolution.ambiguous ? undefined : resolution.target
  }

  function resolveImportTarget(
    snapshot: OpenDocument,
    declaration: Declaration,
    seen = new Set<string>(),
  ): ExportResolution {
    if (!declaration.importSource) {
      return { ambiguous: false }
    }
    const moduleUri = resolveDocumentUri(
      snapshot.document.uri,
      declaration.importSource,
    )
    if (!moduleUri) {
      return { ambiguous: false }
    }
    if (declaration.importKind === 'namespace') {
      return { target: moduleTarget(moduleUri), ambiguous: false }
    }
    return lookupExport(
      moduleUri,
      declaration.importedName ?? 'default',
      seen,
    )
  }

  function resolveExportSourceTarget(
    snapshot: OpenDocument,
    exportBinding: AnalyzeResult['exports'][number],
  ): ExportResolution {
    if (exportBinding.moduleSource) {
      const moduleUri = resolveDocumentUri(
        snapshot.document.uri,
        exportBinding.moduleSource,
      )
      if (!moduleUri) {
        return { ambiguous: false }
      }
      if (exportBinding.importedName) {
        return lookupExport(
          moduleUri,
          exportBinding.importedName,
          new Set(),
        )
      }
      return { target: moduleTarget(moduleUri), ambiguous: false }
    }
    const info = exportSpecifiers(snapshot).find(
      candidate => sameSpan(
        snapshot.analysis.exports[candidate.exportIndex]?.span
        ?? candidate.exportedSpan,
        exportBinding.span,
      ),
    )
    const sourceSpan = info?.sourceSpan
    const sourceWord = sourceSpan
      ? wordAt(snapshot.analysis, sourceSpan.start)
      : undefined
    if (sourceWord && sourceSpan && sameSpan(sourceWord.span, sourceSpan)) {
      return resolveLocalWordTarget(snapshot, sourceWord)
    }
    if (exportBinding.declarationIndex !== null) {
      return resolveDeclarationTarget(
        snapshot,
        exportBinding.declarationIndex,
      )
    }
    return { ambiguous: false }
  }

  function resolveLocalWordTarget(
    snapshot: OpenDocument,
    word: Word,
  ): ExportResolution {
    const index = resolveWord(snapshot.analysis, word)
    if (index === undefined) {
      return { ambiguous: false }
    }
    return resolveDeclarationTarget(snapshot, index)
  }

  function resolveDeclarationTarget(
    snapshot: OpenDocument,
    index: number,
  ): ExportResolution {
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return { ambiguous: false }
    }
    if (declaration.importSource) {
      return resolveImportTarget(snapshot, declaration)
    }
    return {
      target: declarationTarget(snapshot, index),
      ambiguous: false,
    }
  }

  function lookupExport(
    uri: string,
    name: string,
    seen: Set<string>,
  ): ExportResolution {
    const key = `${uri}#${name}`
    if (seen.has(key)) {
      return { ambiguous: false }
    }
    const nextSeen = new Set(seen)
    nextSeen.add(key)
    const snapshot = documentForUri(uri)
    if (!snapshot) {
      return { ambiguous: false }
    }

    const direct = snapshot.analysis.exports.filter(
      exportBinding => exportBinding.name === name,
    )
    if (direct.length > 0) {
      const targets = new Map<string, GlobalTarget>()
      let ambiguous = false
      let unresolved = false
      for (const exportBinding of direct) {
        const resolution = resolveExportBinding(
          snapshot,
          exportBinding,
          nextSeen,
        )
        ambiguous ||= resolution.ambiguous
        if (resolution.target) {
          targets.set(resolution.target.key, resolution.target)
        }
        else {
          unresolved = true
        }
      }
      if (ambiguous || unresolved || targets.size > 1) {
        return { ambiguous: true }
      }
      return {
        target: targets.values().next().value,
        ambiguous: false,
      }
    }

    if (name === '*') {
      return { target: moduleTarget(uri), ambiguous: false }
    }
    if (name === 'default') {
      return { ambiguous: false }
    }

    const targets = new Map<string, GlobalTarget>()
    let ambiguous = false
    for (const exportBinding of snapshot.analysis.exports) {
      if (exportBinding.name !== '*' || !exportBinding.moduleSource) {
        continue
      }
      const moduleUri = resolveDocumentUri(
        uri,
        exportBinding.moduleSource,
      )
      if (!moduleUri) {
        continue
      }
      const resolution = lookupExport(moduleUri, name, nextSeen)
      ambiguous ||= resolution.ambiguous
      if (resolution.target) {
        targets.set(resolution.target.key, resolution.target)
      }
    }
    if (ambiguous || targets.size > 1) {
      return { ambiguous: true }
    }
    return {
      target: targets.values().next().value,
      ambiguous: false,
    }
  }

  function memberCompletions(
    snapshot: OpenDocument,
    source: string,
    offset: number,
  ): Completion[] | undefined {
    const prefixStart = wordPrefixStart(source, offset)
    const prefix = source.slice(prefixStart, offset)
    const [member, receiver] = completionReceiver(source, prefixStart)
    if (!member || !receiver) {
      return undefined
    }

    const namespace = resolveNamespaceReceiver(
      snapshot,
      offset,
      receiver,
    )
    if (namespace) {
      return namespaceCompletions(namespace, prefix, offset)
    }

    const receiverTarget = resolveReceiverTarget(snapshot, offset, receiver)
    if (!receiverTarget || receiverTarget.kind !== 'type') {
      return undefined
    }

    const completions: Completion[] = []
    const seen = new Set<string>()
    for (const target of receiverTargetTargets(receiverTarget)) {
      for (const member of collectMembers(target, new Set())) {
        if (
          !member.name.startsWith(prefix)
          || member.isStatic !== (receiverTarget.side === 'static')
          || seen.has(member.name)
        ) {
          continue
        }
        seen.add(member.name)
        completions.push({
          label: member.name,
          kind: member.completionKind,
          detail: member.detail,
        })
      }
    }
    completions.sort((left, right) => compareText(left.label, right.label))
    return completions
  }

  function namespaceCompletions(
    namespace: { uri: string, path?: string },
    prefix: string,
    offset: number,
  ): Completion[] {
    const result: Completion[] = []
    const seen = new Set<string>()
    if (namespace.path) {
      const snapshot = documentForUri(namespace.uri)
      if (!snapshot) {
        return result
      }
      const insideNamespace = isInsideNamespace(
        snapshot,
        namespace.path,
        offset,
      )
      for (const member of snapshot.analysis.namespaceMembers) {
        if (
          member.namespace !== namespace.path
          || !member.name.startsWith(prefix)
          || (!member.exported && !insideNamespace)
          || seen.has(member.name)
        ) {
          continue
        }
        const declaration
          = snapshot.analysis.declarations[member.declarationIndex]
        if (!declaration) {
          continue
        }
        seen.add(member.name)
        result.push({
          label: member.name,
          kind: declaration.completionKind,
          detail: declaration.detail,
        })
      }
      return result.sort((left, right) => compareText(left.label, right.label))
    }

    const names = moduleExportNames(namespace.uri, new Set())
    for (const name of names) {
      if (!name.startsWith(prefix) || seen.has(name)) {
        continue
      }
      const resolution = lookupExport(namespace.uri, name, new Set())
      if (!resolution.target || resolution.ambiguous) {
        continue
      }
      const target = resolution.target
      seen.add(name)
      if (target.kind === 'module') {
        result.push({
          label: name,
          kind: 9,
          detail: 'module export',
        })
        continue
      }
      const targetSnapshot = documentForUri(target.uri)
      const declaration
        = targetSnapshot?.analysis.declarations[target.declarationIndex]
      if (declaration) {
        result.push({
          label: name,
          kind: declaration.completionKind,
          detail: declaration.detail,
        })
      }
    }
    return result.sort((left, right) => compareText(left.label, right.label))
  }

  function moduleExportNames(uri: string, seen: Set<string>): string[] {
    if (seen.has(uri)) {
      return []
    }
    seen.add(uri)
    const snapshot = documentForUri(uri)
    if (!snapshot) {
      return []
    }
    const names = new Map<string, true>()
    for (const binding of snapshot.analysis.exports) {
      if (binding.name !== '*' && binding.name !== 'default') {
        names.set(binding.name, true)
      }
    }
    for (const binding of snapshot.analysis.exports) {
      if (binding.name !== '*' || !binding.moduleSource) {
        continue
      }
      const moduleUri = resolveDocumentUri(
        uri,
        binding.moduleSource,
      )
      if (!moduleUri) {
        continue
      }
      for (const name of moduleExportNames(moduleUri, seen)) {
        names.set(name, true)
      }
    }
    return [...names.keys()]
  }

  function resolveNamespaceReceiver(
    snapshot: OpenDocument,
    offset: number,
    receiver: string,
  ): { uri: string, path?: string } | undefined {
    const segments = receiver.split('.').filter(Boolean)
    const first = segments[0]
    if (!first) {
      return undefined
    }
    const index = resolveName(snapshot.analysis, first, offset, false)
    if (index === undefined) {
      return undefined
    }
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (
      declaration.importKind === 'namespace'
      && declaration.importSource
    ) {
      const moduleUri = resolveDocumentUri(
        snapshot.document.uri,
        declaration.importSource,
      )
      if (!moduleUri) {
        return undefined
      }
      let current: { uri: string, path?: string } = {
        uri: moduleUri,
        path: undefined,
      }
      for (const segment of segments.slice(1)) {
        const next = namespacePathMember(current, segment)
        if (!next) {
          return undefined
        }
        current = next
      }
      return current
    }
    if (declaration.importSource) {
      const resolution = resolveImportTarget(snapshot, declaration)
      if (
        !resolution.target
        || resolution.ambiguous
        || resolution.target.kind !== 'declaration'
      ) {
        return undefined
      }
      const target = documentForUri(resolution.target.uri)
      const targetDeclaration
        = target?.analysis.declarations[resolution.target.declarationIndex]
      if (
        !target
        || !targetDeclaration
        || targetDeclaration.kind !== 'namespace'
      ) {
        return undefined
      }
      let current: { uri: string, path?: string } = {
        uri: target.document.uri,
        path: namespacePathForDeclaration(
          target,
          resolution.target.declarationIndex,
        ),
      }
      for (const segment of segments.slice(1)) {
        const next = namespacePathMember(current, segment)
        if (!next) {
          return undefined
        }
        current = next
      }
      return current
    }
    if (declaration.kind !== 'namespace') {
      return undefined
    }
    let path = namespacePathForDeclaration(snapshot, index)
    if (!path) {
      return undefined
    }
    for (const segment of segments.slice(1)) {
      const next = namespaceMemberInSnapshot(snapshot, path, segment)
      if (!next || next.declaration.kind !== 'namespace') {
        return undefined
      }
      path = `${path}.${segment}`
    }
    return {
      uri: snapshot.document.uri,
      path,
    }
  }

  function namespacePathMember(
    namespace: { uri: string, path?: string },
    name: string,
  ): { uri: string, path?: string } | undefined {
    const snapshot = documentForUri(namespace.uri)
    if (!snapshot) {
      return undefined
    }
    if (namespace.path) {
      const member = namespaceMemberInSnapshot(
        snapshot,
        namespace.path,
        name,
      )
      if (!member || member.declaration.kind !== 'namespace') {
        return undefined
      }
      return {
        uri: namespace.uri,
        path: `${namespace.path}.${name}`,
      }
    }
    const resolution = lookupExport(namespace.uri, name, new Set())
    if (
      !resolution.target
      || resolution.ambiguous
      || resolution.target.kind !== 'declaration'
    ) {
      if (
        resolution.target
        && !resolution.ambiguous
        && resolution.target.kind === 'module'
      ) {
        return { uri: resolution.target.uri, path: '' }
      }
      return undefined
    }
    const targetSnapshot = documentForUri(resolution.target.uri)
    const declaration
      = targetSnapshot?.analysis.declarations[resolution.target.declarationIndex]
    if (
      !targetSnapshot
      || !declaration
      || declaration.kind !== 'namespace'
    ) {
      return undefined
    }
    return {
      uri: resolution.target.uri,
      path: namespacePathForDeclaration(
        targetSnapshot,
        resolution.target.declarationIndex,
      ),
    }
  }

  function memberTargetForWord(
    snapshot: OpenDocument,
    word: Word,
    offset: number,
  ): GlobalTarget | undefined {
    if (!word.member || !word.receiver) {
      return undefined
    }
    const receiverTarget = resolveReceiverTarget(
      snapshot,
      offset,
      word.receiver,
    )
    if (!receiverTarget || receiverTarget.kind !== 'type') {
      return undefined
    }
    for (const target of receiverTargetTargets(receiverTarget)) {
      const member = membersInReceiver(receiverTarget, word.text).find(
        candidate =>
          candidate.declaringType.uri === target.uri
          && candidate.declaringType.declarationIndex
          === target.declarationIndex,
      )
      if (!member) {
        continue
      }
      const targetSnapshot = documentForUri(member.declaringType.uri)
      if (!targetSnapshot) {
        continue
      }
      return declarationTarget(
        targetSnapshot,
        member.declarationIndex,
      )
    }
    return undefined
  }

  function resolveReceiverTarget(
    snapshot: OpenDocument,
    offset: number,
    receiver: string,
  ): ReceiverTarget | undefined {
    const segments = receiver.split('.').filter(Boolean)
    const first = segments[0]
    if (!first) {
      return undefined
    }

    let current: ReceiverTarget | undefined
    if (first === 'this' || first === 'super') {
      const classIndex = enclosingClassIndex(snapshot, offset)
      if (classIndex === undefined) {
        return undefined
      }
      const classTarget = typeTargetForIndex(
        snapshot.document.uri,
        classIndex,
      )
      if (!classTarget) {
        return undefined
      }
      const declaration = snapshot.analysis.declarations[classIndex]
      const base = first === 'super'
        ? declaration
          ? baseTypesForDeclaration(snapshot, declaration)[0]
          : undefined
        : undefined
      if (first === 'super') {
        if (!base) {
          return undefined
        }
        const targets = resolveTypeTargetsFromName(
          snapshot,
          substituteTypeParameters(base, classTarget.substitutions),
          declaration?.span.start ?? offset,
        )
        current = targetReceiver(targets, 'instance')
      }
      else {
        current = {
          kind: 'type',
          target: classTarget,
          related: [],
          side: 'instance',
        }
      }
    }
    else {
      const index = resolveName(snapshot.analysis, first, offset, false)
      if (index !== undefined) {
        const declaration = snapshot.analysis.declarations[index]
        if (!declaration) {
          return undefined
        }
        if (declaration.kind === 'namespace') {
          const path = namespacePathForDeclaration(snapshot, index)
          if (path) {
            current = {
              kind: 'namespace',
              uri: snapshot.document.uri,
              path,
            }
          }
        }
        else if (
          declaration.importKind === 'namespace'
          && declaration.importSource
        ) {
          const moduleUri = resolveDocumentUri(
            snapshot.document.uri,
            declaration.importSource,
          )
          if (moduleUri) {
            current = {
              kind: 'namespace',
              uri: moduleUri,
              path: '',
            }
          }
        }
        else if (declaration.importSource) {
          const resolution = resolveImportTarget(snapshot, declaration)
          if (
            resolution.target
            && !resolution.ambiguous
            && resolution.target.kind === 'declaration'
          ) {
            const targetSnapshot = documentForUri(resolution.target.uri)
            const targetDeclaration
              = targetSnapshot?.analysis.declarations[
                resolution.target.declarationIndex
              ]
            if (targetSnapshot && targetDeclaration) {
              const target = typeTargetForIndex(
                targetSnapshot.document.uri,
                resolution.target.declarationIndex,
              )
              if (target) {
                current = {
                  kind: 'type',
                  target,
                  related: [],
                  side: targetDeclaration.kind === 'class'
                    || targetDeclaration.kind === 'enum'
                    ? 'static'
                    : 'instance',
                }
              }
            }
          }
        }
        else if (declaration.kind === 'class' || declaration.kind === 'enum') {
          const target = typeTargetForIndex(snapshot.document.uri, index)
          if (target) {
            current = {
              kind: 'type',
              target,
              related: [],
              side: 'static',
            }
          }
        }
        else {
          const targets = declaration.typeName
            ? resolveTypeTargetsFromName(
                snapshot,
                declaration.typeName,
                declaration.span.start,
              )
            : []
          current = targetReceiver(targets, 'instance')
        }
      }
      else {
        const targets = resolveTypeTargetsFromName(
          snapshot,
          first,
          offset,
        )
        current = targetReceiver(targets, 'static')
      }
    }

    if (!current) {
      return undefined
    }
    for (const segment of segments.slice(1)) {
      if (current.kind === 'namespace') {
        const next = resolveNamespaceSegment(
          current,
          segment,
          offset,
        )
        if (!next) {
          return undefined
        }
        current = next
        continue
      }
      if (current.kind !== 'type') {
        return undefined
      }
      const members = membersInReceiver(current, segment)
      if (members.length === 0) {
        return undefined
      }
      const member = members[0]!
      const declaringSnapshot = documentForUri(member.declaringType.uri)
      if (!declaringSnapshot) {
        return undefined
      }
      const typeName = member.typeName
        ? substituteTypeParameters(
            member.typeName,
            member.declaringType.substitutions,
          )
        : undefined
      if (!typeName) {
        return undefined
      }
      const targets = resolveTypeTargetsFromName(
        declaringSnapshot,
        typeName,
        member.span.start,
      )
      current = targetReceiver(targets, 'instance')
      if (!current) {
        return undefined
      }
    }
    return current
  }

  function resolveNamespaceSegment(
    namespace: { uri: string, path: string },
    name: string,
    offset: number,
  ): ReceiverTarget | undefined {
    const snapshot = documentForUri(namespace.uri)
    if (!snapshot) {
      return undefined
    }
    let owner = snapshot
    let declarationIndex: number | undefined
    let declaration: Declaration | undefined
    if (namespace.path) {
      const member = snapshot.analysis.namespaceMembers.find(
        candidate =>
          candidate.namespace === namespace.path
          && candidate.name === name,
      )
      if (
        !member
        || (
          !member.exported
          && !isInsideNamespace(snapshot, namespace.path, offset)
        )
      ) {
        return undefined
      }
      declarationIndex = member.declarationIndex
      declaration = snapshot.analysis.declarations[declarationIndex]
    }
    else {
      const resolution = lookupExport(namespace.uri, name, new Set())
      if (!resolution.target || resolution.ambiguous) {
        return undefined
      }
      if (resolution.target.kind === 'module') {
        return {
          kind: 'namespace',
          uri: resolution.target.uri,
          path: '',
        }
      }
      const targetSnapshot = documentForUri(resolution.target.uri)
      if (!targetSnapshot) {
        return undefined
      }
      owner = targetSnapshot
      declarationIndex = resolution.target.declarationIndex
      declaration = targetSnapshot.analysis.declarations[declarationIndex]
    }
    if (!declaration || declarationIndex === undefined) {
      return undefined
    }
    if (declaration.kind === 'namespace') {
      const path = namespacePathForDeclaration(owner, declarationIndex)
      return path
        ? { kind: 'namespace', uri: owner.document.uri, path }
        : undefined
    }
    const target = typeTargetForIndex(owner.document.uri, declarationIndex)
    return target
      ? {
          kind: 'type',
          target,
          related: [],
          side: 'static',
        }
      : undefined
  }

  function targetReceiver(
    targets: TypeTarget[],
    side: 'instance' | 'static',
  ): ReceiverTarget | undefined {
    const [target, ...related] = dedupeTypeTargets(targets)
    if (!target) {
      return undefined
    }
    return {
      kind: 'type',
      target,
      related,
      side,
    }
  }

  function receiverTargetTargets(
    target: Extract<ReceiverTarget, { kind: 'type' }>,
  ): TypeTarget[] {
    return [target.target, ...target.related]
  }

  function membersInReceiver(
    receiver: Extract<ReceiverTarget, { kind: 'type' }>,
    name: string,
  ): WorkspaceMember[] {
    return receiverTargetTargets(receiver).flatMap(target =>
      collectMembers(target, new Set()).filter(
        member =>
          member.name === name
          && member.isStatic === (receiver.side === 'static'),
      ),
    )
  }

  function collectMembers(
    target: TypeTarget,
    seen: Set<string>,
  ): WorkspaceMember[] {
    const key = `${target.uri}:${target.declarationIndex}`
    if (seen.has(key)) {
      return []
    }
    seen.add(key)
    const snapshot = documentForUri(target.uri)
    if (!snapshot) {
      seen.delete(key)
      return []
    }
    const declaration
      = snapshot.analysis.declarations[target.declarationIndex]
    if (!declaration) {
      seen.delete(key)
      return []
    }
    const result: WorkspaceMember[] = []
    for (const [index, candidate] of snapshot.analysis.declarations.entries()) {
      if (
        !candidate.member
        || candidate.container !== declaration.name
        || candidate.kind === 'constructor'
        || ['constructor', 'new', 'call'].includes(candidate.name)
      ) {
        continue
      }
      const typeName = candidate.typeName
        ? substituteTypeParameters(
            candidate.typeName,
            target.substitutions,
          )
        : null
      result.push({
        declaringType: target,
        declarationIndex: index,
        name: candidate.name,
        kind: candidate.kind,
        completionKind: candidate.completionKind,
        detail: candidate.detail,
        typeName,
        span: candidate.span,
        isStatic:
          declaration.kind === 'enum'
          || candidate.detail.trimStart().startsWith('static '),
      })
    }
    for (const base of baseTypesForDeclaration(snapshot, declaration)) {
      const substituted = substituteTypeParameters(
        base,
        target.substitutions,
      )
      for (const baseTarget of resolveTypeTargetsFromName(
        snapshot,
        substituted,
        declaration.span.start,
      )) {
        result.push(...collectMembers(baseTarget, seen))
      }
    }
    seen.delete(key)
    return result
  }

  function resolveTypeTargetsFromName(
    snapshot: OpenDocument,
    typeText: string,
    offset: number,
    seen = new Set<string>(),
  ): TypeTarget[] {
    const reference = parseTypeReference(typeText)
    if (!reference) {
      return []
    }
    if (reference.name === 'Intersection' || reference.name === 'Union') {
      return dedupeTypeTargets(
        reference.arguments.flatMap(argument =>
          resolveTypeTargetsFromName(
            snapshot,
            renderTypeReference(argument),
            offset,
            seen,
          ),
        ),
      )
    }

    const resolution = resolveTypeDeclarationCross(
      snapshot,
      reference.name,
      offset,
    )
    if (!resolution) {
      return []
    }
    const key = `${resolution.snapshot.document.uri}:${resolution.index}:${typeText}`
    if (seen.has(key)) {
      return []
    }
    seen.add(key)
    const declaration
      = resolution.snapshot.analysis.declarations[resolution.index]
    const target = typeTargetForIndex(
      resolution.snapshot.document.uri,
      resolution.index,
      reference.arguments,
      seen,
    )
    const targets = target ? [target] : []
    if (
      target
      && declaration
      && (declaration.kind === 'interface' || declaration.kind === 'class')
    ) {
      const substitutions = target.substitutions
      for (const base of baseTypesForDeclaration(
        resolution.snapshot,
        declaration,
      )) {
        targets.push(
          ...resolveTypeTargetsFromName(
            resolution.snapshot,
            substituteTypeParameters(base, substitutions),
            declaration.span.start,
            seen,
          ),
        )
      }
    }
    seen.delete(key)
    return dedupeTypeTargets(targets)
  }

  function typeTargetForIndex(
    uri: string,
    index: number,
    arguments_: ParsedTypeReference[] = [],
    seen = new Set<string>(),
  ): TypeTarget | undefined {
    const key = `${uri}:${index}`
    if (seen.has(key)) {
      return undefined
    }
    seen.add(key)
    const snapshot = documentForUri(uri)
    const declaration = snapshot?.analysis.declarations[index]
    if (!snapshot || !declaration) {
      seen.delete(key)
      return undefined
    }

    let result: TypeTarget | undefined
    if (declaration.importSource) {
      const resolution = resolveImportTarget(snapshot, declaration)
      if (
        resolution.target
        && !resolution.ambiguous
        && resolution.target.kind === 'declaration'
      ) {
        result = typeTargetForIndex(
          resolution.target.uri,
          resolution.target.declarationIndex,
          arguments_,
          seen,
        )
      }
    }
    else if (declaration.kind === 'type alias') {
      const alias = aliasTargetText(snapshot, declaration)
      if (alias) {
        const mapped = substituteTypeParameters(
          alias,
          typeArgumentBindings(snapshot, declaration, arguments_),
        )
        result = resolveTypeTargetsFromName(
          snapshot,
          mapped,
          declaration.span.start,
          seen,
        )[0]
      }
    }
    else if (
      declaration.kind === 'class'
      || declaration.kind === 'interface'
      || declaration.kind === 'enum'
    ) {
      result = {
        uri,
        declarationIndex: index,
        substitutions: typeArgumentBindings(
          snapshot,
          declaration,
          arguments_,
        ),
      }
    }
    seen.delete(key)
    return result
  }

  function typeArgumentBindings(
    snapshot: OpenDocument,
    declaration: Declaration,
    arguments_: ParsedTypeReference[],
  ): Map<string, string> {
    const bindings = new Map<string, string>()
    const parameters = typeParameterNames(snapshot, declaration)
    for (const [index, parameter] of parameters.entries()) {
      const argument = arguments_[index]
      if (argument) {
        bindings.set(parameter, renderTypeReference(argument))
      }
    }
    return bindings
  }

  function typeParameterNames(
    snapshot: OpenDocument,
    declaration: Declaration,
  ): string[] {
    return snapshot.analysis.declarations
      .filter(
        candidate =>
          candidate.kind === 'type parameter'
          && sameSpan(candidate.scope, declaration.fullSpan),
      )
      .sort((left, right) => left.span.start - right.span.start)
      .map(candidate => candidate.name)
  }

  function aliasTargetText(
    snapshot: OpenDocument,
    declaration: Declaration,
  ): string | undefined {
    const text = snapshot.document.getText()
    const source = text.slice(
      declaration.fullSpan.start,
      declaration.fullSpan.end,
    )
    const equals = source.indexOf('=')
    if (equals < 0) {
      return undefined
    }
    return source
      .slice(equals + 1)
      .replace(/;\s*$/u, '')
      .trim()
  }

  function baseTypesForDeclaration(
    snapshot: OpenDocument,
    declaration: Declaration,
  ): string[] {
    if (declaration.kind !== 'class' && declaration.kind !== 'interface') {
      return []
    }
    const text = snapshot.document.getText()
    const nameEnd = declaration.span.end
    const brace = text.indexOf('{', nameEnd)
    const end = brace >= 0 && brace <= declaration.fullSpan.end
      ? brace
      : declaration.fullSpan.end
    const header = text.slice(declaration.fullSpan.start, end)
    const extendsMatch = /\bextends\b([\s\S]*)$/u.exec(header)
    if (!extendsMatch?.[1]) {
      return []
    }
    let bases = extendsMatch[1]
    const implementsIndex = /\bimplements\b/u.exec(bases)?.index
    if (implementsIndex !== undefined) {
      bases = bases.slice(0, implementsIndex)
    }
    return splitTopLevelTypeParts(bases, [',', '&'])
      .map(base => base.trim())
      .filter(Boolean)
  }

  function resolveTypeDeclarationCross(
    snapshot: OpenDocument,
    name: string,
    offset: number,
  ): { snapshot: OpenDocument, index: number } | undefined {
    const segments = name.split('.').filter(Boolean)
    const first = segments[0]
    if (!first) {
      return undefined
    }
    const index = resolveName(snapshot.analysis, first, offset, false)
    if (index === undefined) {
      return undefined
    }
    if (segments.length === 1) {
      return { snapshot, index }
    }
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (
      declaration.importKind === 'namespace'
      && declaration.importSource
    ) {
      const uri = resolveDocumentUri(
        snapshot.document.uri,
        declaration.importSource,
      )
      return uri
        ? resolveNamespacePathCross({ uri, path: '' }, segments.slice(1))
        : undefined
    }
    if (declaration.kind === 'namespace') {
      const path = namespacePathForDeclaration(snapshot, index)
      return path
        ? resolveNamespacePathCross(
            { uri: snapshot.document.uri, path },
            segments.slice(1),
          )
        : undefined
    }
    return undefined
  }

  function resolveNamespacePathCross(
    namespace: { uri: string, path: string },
    segments: string[],
  ): { snapshot: OpenDocument, index: number } | undefined {
    let current: { uri: string, path?: string } = namespace
    for (const [position, segment] of segments.entries()) {
      const last = position === segments.length - 1
      const snapshot = documentForUri(current.uri)
      if (!snapshot) {
        return undefined
      }
      if (current.path) {
        const member = namespaceMemberInSnapshot(
          snapshot,
          current.path,
          segment,
        )
        if (!member) {
          return undefined
        }
        if (last) {
          return {
            snapshot,
            index: member.declarationIndex,
          }
        }
        if (member.declaration.kind !== 'namespace') {
          return undefined
        }
        current = {
          uri: current.uri,
          path: `${current.path}.${segment}`,
        }
        continue
      }
      const resolution = lookupExport(current.uri, segment, new Set())
      if (!resolution.target || resolution.ambiguous) {
        return undefined
      }
      if (resolution.target.kind === 'module') {
        current = { uri: resolution.target.uri, path: '' }
        if (last) {
          return undefined
        }
        continue
      }
      const targetSnapshot = documentForUri(resolution.target.uri)
      const declaration
        = targetSnapshot?.analysis.declarations[
          resolution.target.declarationIndex
        ]
      if (!targetSnapshot || !declaration) {
        return undefined
      }
      if (last) {
        return {
          snapshot: targetSnapshot,
          index: resolution.target.declarationIndex,
        }
      }
      if (declaration.kind !== 'namespace') {
        return undefined
      }
      current = {
        uri: resolution.target.uri,
        path: namespacePathForDeclaration(
          targetSnapshot,
          resolution.target.declarationIndex,
        ),
      }
    }
    return undefined
  }

  function namespaceMemberInSnapshot(
    snapshot: OpenDocument,
    namespace: string,
    name: string,
  ): { declaration: Declaration, declarationIndex: number } | undefined {
    const member = snapshot.analysis.namespaceMembers.find(
      candidate =>
        candidate.namespace === namespace
        && candidate.name === name,
    )
    if (!member) {
      return undefined
    }
    const declaration
      = snapshot.analysis.declarations[member.declarationIndex]
    return declaration
      ? { declaration, declarationIndex: member.declarationIndex }
      : undefined
  }

  function namespacePathForDeclaration(
    snapshot: OpenDocument,
    index: number,
  ): string | undefined {
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration || declaration.kind !== 'namespace') {
      return undefined
    }
    return declaration.container
      ? `${declaration.container}.${declaration.name}`
      : declaration.name
  }

  function isInsideNamespace(
    snapshot: OpenDocument,
    namespace: string,
    offset: number,
  ): boolean {
    return snapshot.analysis.declarations.some(
      (declaration, index) =>
        declaration.kind === 'namespace'
        && spanContains(declaration.fullSpan, offset)
        && namespacePathForDeclaration(snapshot, index) === namespace,
    )
  }

  function qualifiedDeclarationName(declaration: Declaration): string {
    return declaration.container
      ? `${declaration.container}.${declaration.name}`
      : declaration.name
  }

  function enclosingClassIndex(
    snapshot: OpenDocument,
    offset: number,
  ): number | undefined {
    let best: number | undefined
    for (const [index, declaration] of snapshot.analysis.declarations.entries()) {
      if (declaration.kind !== 'class' || !spanContains(declaration.fullSpan, offset)) {
        continue
      }
      if (
        best === undefined
        || spanLengthOf(declaration.fullSpan)
        < spanLengthOf(snapshot.analysis.declarations[best]!.fullSpan)
      ) {
        best = index
      }
    }
    return best
  }

  function dedupeTypeTargets(targets: TypeTarget[]): TypeTarget[] {
    const result: TypeTarget[] = []
    for (const target of targets) {
      if (
        !result.some(
          candidate =>
            candidate.uri === target.uri
            && candidate.declarationIndex === target.declarationIndex,
        )
      ) {
        result.push(target)
      }
    }
    return result
  }

  function declarationAt(
    snapshot: OpenDocument,
    offset: number,
  ): { document: TextDocument, declaration: Declaration } | undefined {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    const declaration = occurrence
      ? declarationForOccurrence(occurrence)
      : undefined
    if (!declaration) {
      return undefined
    }
    const document = documentForUri(declaration.uri)
    return document
      ? { document: document.document, declaration: declaration.declaration }
      : undefined
  }

  function definitionAt(
    snapshot: OpenDocument,
    offset: number,
  ): Location | null {
    const word = wordAt(snapshot.analysis, offset)
    const occurrence = word
      ? occurrenceForWord(snapshot, word)
      : undefined
    if (occurrence?.logical?.kind !== 'declaration') {
      return null
    }
    const document = documentForUri(occurrence.logical.uri)
    if (!document) {
      return null
    }
    return {
      uri: document.document.uri,
      range: spanRange(document.document, occurrence.logical.declaration.span),
    }
  }

  function signatureHelp(
    snapshot: OpenDocument,
    source: string,
    offset: number,
  ): NativeSignatureHelp | undefined {
    const call = callContextAt(source, offset)
    if (!call) {
      return undefined
    }
    const plan = signaturePlan(snapshot, call, offset)
    if (!plan) {
      return undefined
    }
    const synthetic = syntheticSignatureHelp(plan, call)
    if (synthetic) {
      return synthetic
    }
    return fallbackSignatureHelp(plan, call)
  }

  function signaturePlan(
    snapshot: OpenDocument,
    call: CallContext,
    offset: number,
  ): SignaturePlan | undefined {
    if (call.isConstructor && !call.receiver) {
      const target = resolveTypeDeclarationCross(
        snapshot,
        call.name,
        offset,
      )
      if (!target) {
        return undefined
      }
      return signaturePlanForDeclaration(
        target.snapshot,
        target.index,
        true,
      )
    }

    if (call.receiver) {
      const namespace = resolveNamespaceReceiver(
        snapshot,
        offset,
        call.receiver,
      )
      if (namespace) {
        const resolution = namespace.path
          ? lookupNamespaceDeclaration(
              namespace.uri,
              namespace.path,
              call.name,
            )
          : lookupExport(namespace.uri, call.name, new Set())
        if (
          !resolution
          || !resolution.target
          || resolution.ambiguous
          || resolution.target.kind !== 'declaration'
        ) {
          return undefined
        }
        const targetSnapshot = documentForUri(resolution.target.uri)
        if (!targetSnapshot) {
          return undefined
        }
        return signaturePlanForDeclaration(
          targetSnapshot,
          resolution.target.declarationIndex,
          false,
        )
      }

      const receiver = resolveReceiverTarget(
        snapshot,
        offset,
        call.receiver,
      )
      if (!receiver || receiver.kind !== 'type') {
        return undefined
      }
      const members = membersInReceiver(receiver, call.name)
      if (members.length === 0) {
        return undefined
      }
      const member = members[0]!
      const targetSnapshot = documentForUri(member.declaringType.uri)
      const declaringDeclaration
        = targetSnapshot?.analysis.declarations[
          member.declaringType.declarationIndex
        ]
      if (!targetSnapshot || !declaringDeclaration) {
        return undefined
      }
      const declarations = members.map(candidate =>
        targetSnapshot.analysis.declarations[candidate.declarationIndex],
      ).filter((candidate): candidate is Declaration => Boolean(candidate))
      if (declaringDeclaration.kind === 'enum') {
        return {
          snapshot: targetSnapshot,
          expression: `${declaringDeclaration.name}.${call.name}`,
          declarations,
        }
      }
      if (member.isStatic) {
        return {
          snapshot: targetSnapshot,
          expression: `${qualifiedDeclarationName(declaringDeclaration)}.${call.name}`,
          declarations,
        }
      }
      return {
        snapshot: targetSnapshot,
        instanceType: declaringDeclaration.name,
        expression: call.name,
        declarations,
      }
    }

    const index = resolveName(
      snapshot.analysis,
      call.name,
      offset,
      false,
    )
    return index === undefined
      ? undefined
      : signaturePlanForDeclaration(snapshot, index, call.isConstructor)
  }

  function signaturePlanForDeclaration(
    snapshot: OpenDocument,
    index: number,
    constructor: boolean,
  ): SignaturePlan | undefined {
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (declaration.importSource) {
      const resolution = resolveImportTarget(snapshot, declaration)
      if (
        resolution.target
        && !resolution.ambiguous
        && resolution.target.kind === 'declaration'
      ) {
        const targetSnapshot = documentForUri(resolution.target.uri)
        return targetSnapshot
          ? signaturePlanForDeclaration(
              targetSnapshot,
              resolution.target.declarationIndex,
              constructor,
            )
          : undefined
      }
      const moduleUri = resolveDocumentUri(
        snapshot.document.uri,
        declaration.importSource,
      )
      const moduleSnapshot = moduleUri
        ? documentForUri(moduleUri)
        : undefined
      if (!moduleSnapshot) {
        return undefined
      }
      const importedName = declaration.importKind === 'namespace'
        ? '*'
        : declaration.importedName ?? 'default'
      for (const binding of moduleSnapshot.analysis.exports) {
        if (binding.name !== importedName) {
          continue
        }
        const candidate = resolveExportBinding(
          moduleSnapshot,
          binding,
          new Set(),
        )
        if (
          candidate.target
          && !candidate.ambiguous
          && candidate.target.kind === 'declaration'
        ) {
          const targetSnapshot = documentForUri(candidate.target.uri)
          if (!targetSnapshot) {
            continue
          }
          return signaturePlanForDeclaration(
            targetSnapshot,
            candidate.target.declarationIndex,
            constructor,
          )
        }
      }
      return undefined
    }
    if (declaration.kind === 'class') {
      const name = qualifiedDeclarationName(declaration)
      return {
        snapshot,
        expression: `new ${name}`,
        declarations: snapshot.analysis.declarations.filter(
          candidate =>
            candidate.kind === 'constructor'
            && candidate.container === declaration.name,
        ),
      }
    }
    if (declaration.kind === 'interface') {
      const name = qualifiedDeclarationName(declaration)
      return {
        snapshot,
        expression: name,
        declarations: snapshot.analysis.declarations.filter(
          candidate =>
            candidate.member
            && candidate.container === declaration.name
            && (constructor ? candidate.name === 'new' : candidate.name === 'call'),
        ),
      }
    }
    if (declaration.kind === 'enum') {
      const name = qualifiedDeclarationName(declaration)
      return {
        snapshot,
        expression: name,
        declarations: snapshot.analysis.declarations.filter(
          candidate =>
            candidate.member
            && candidate.container === declaration.name,
        ),
      }
    }
    if (declaration.kind === 'function') {
      const name = qualifiedDeclarationName(declaration)
      return {
        snapshot,
        expression: name,
        declarations: snapshot.analysis.declarations.filter(
          candidate =>
            candidate.kind === 'function'
            && candidate.name === declaration.name
            && candidate.container === declaration.container,
        ),
      }
    }
    return undefined
  }

  function lookupNamespaceDeclaration(
    uri: string,
    path: string,
    name: string,
  ): ExportResolution | undefined {
    const snapshot = documentForUri(uri)
    if (!snapshot) {
      return undefined
    }
    const member = namespaceMemberInSnapshot(snapshot, path, name)
    return member
      ? {
          target: declarationTarget(snapshot, member.declarationIndex),
          ambiguous: false,
        }
      : undefined
  }

  function syntheticSignatureHelp(
    plan: SignaturePlan,
    call: CallContext,
  ): NativeSignatureHelp | undefined {
    const source = plan.snapshot.document.getText()
    const expression = plan.instanceType
      ? `const __tsp_signature_receiver: ${plan.instanceType} = null as ${plan.instanceType}; __tsp_signature_receiver.${call.name}`
      : plan.expression
    const synthetic = `${source}\n${expression}(${call.argumentsText}`
    const help = nativeSignatureHelp(synthetic, synthetic.length)
    return help ?? undefined
  }

  function fallbackSignatureHelp(
    plan: SignaturePlan,
    call: CallContext,
  ): NativeSignatureHelp | undefined {
    const signatures = plan.declarations
      .map(declaration =>
        signatureFromDeclaration(
          declaration,
          call.name,
          plan.expression.startsWith('new '),
        ),
      )
      .filter((signature): signature is NativeSignatureHelp['signatures'][number] =>
        Boolean(signature),
      )
    if (signatures.length === 0) {
      return undefined
    }
    let activeSignature = 0
    const suppliedParameters = call.activeParameter + 1
    for (const [index, signature] of signatures.entries()) {
      const required = signature.parameters.filter(
        parameter => !parameter.optional && !parameter.isRest,
      ).length
      const maximum = signature.parameters.some(parameter => parameter.isRest)
        ? Number.POSITIVE_INFINITY
        : signature.parameters.length
      if (
        suppliedParameters >= required
        && suppliedParameters <= maximum
      ) {
        activeSignature = index
        break
      }
    }
    return {
      signatures,
      activeSignature,
      activeParameter: call.activeParameter,
    }
  }

  function resolveExportBinding(
    snapshot: OpenDocument,
    exportBinding: AnalyzeResult['exports'][number],
    seen: Set<string>,
  ): ExportResolution {
    if (exportBinding.declarationIndex !== null) {
      return resolveDeclarationTarget(
        snapshot,
        exportBinding.declarationIndex,
      )
    }
    if (exportBinding.moduleSource) {
      const moduleUri = resolveDocumentUri(
        snapshot.document.uri,
        exportBinding.moduleSource,
      )
      if (!moduleUri) {
        return { ambiguous: false }
      }
      if (exportBinding.importedName) {
        return lookupExport(
          moduleUri,
          exportBinding.importedName,
          seen,
        )
      }
      if (exportBinding.name !== '*') {
        return { target: moduleTarget(moduleUri), ambiguous: false }
      }
      return { ambiguous: false }
    }
    return resolveExportSourceTarget(snapshot, exportBinding)
  }

  function declarationTarget(
    snapshot: OpenDocument,
    index: number,
  ): DeclarationTarget | undefined {
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    return {
      kind: 'declaration',
      key: `declaration:${snapshot.document.uri}:${declaration.span.start}:${declaration.span.end}`,
      uri: snapshot.document.uri,
      name: declaration.name,
      declaration,
      declarationIndex: index,
    }
  }

  function moduleTarget(uri: string): ModuleTarget {
    return {
      kind: 'module',
      key: `module:${uri}`,
      uri,
      name: '*',
    }
  }

  return {
    documentForUri,
    resolveModuleUri: resolveDocumentUri,
    referencesAt,
    memberCompletions,
    definitionAt,
    declarationAt,
    signatureHelp,
    clearOccurrenceCache,
    namespaceMemberAt,
    typeDefinitionAt,
    namespaceMemberHighlightsAt,
    prepareRenameAt,
    renameAt,
  }
}

function sameSpan(left: SourceSpan, right: SourceSpan): boolean {
  return left.start === right.start && left.end === right.end
}

function spanContains(span: SourceSpan, offset: number): boolean {
  return span.start <= offset && offset < span.end
}

function spanLengthOf(span: SourceSpan): number {
  return span.end - span.start
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0
}

function sameMemberContainer(
  left: Declaration,
  right: Declaration,
): boolean {
  if (
    left.container === null
    || left.container !== right.container
    || left.member !== right.member
  ) {
    return false
  }
  return left.containerSpan && right.containerSpan
    ? sameSpan(left.containerSpan, right.containerSpan)
    : true
}

function comparePositions(left: Position, right: Position): number {
  return left.line - right.line || left.character - right.character
}

function compareLocations(left: Location, right: Location): number {
  return (
    left.uri.localeCompare(right.uri)
    || comparePositions(left.range.start, right.range.start)
    || comparePositions(left.range.end, right.range.end)
  )
}

function dedupeLocations(locations: Location[]): Location[] {
  return locations.filter((location, index) => {
    const previous = locations[index - 1]
    return (
      !previous
      || previous.uri !== location.uri
      || !samePosition(previous.range.start, location.range.start)
      || !samePosition(previous.range.end, location.range.end)
    )
  })
}

function samePosition(left: Position, right: Position): boolean {
  return left.line === right.line && left.character === right.character
}

function mergeCompletions(
  local: Completion[],
  crossFile: Completion[] | undefined,
): Completion[] {
  if (!crossFile || crossFile.length === 0) {
    return local
  }
  const merged = new Map<string, Completion>()
  for (const completion of [...local, ...crossFile]) {
    if (!merged.has(completion.label)) {
      merged.set(completion.label, completion)
    }
  }
  return [...merged.values()].sort(
    (left, right) => left.label.localeCompare(right.label),
  )
}

function callContextAt(
  source: string,
  offset: number,
): CallContext | undefined {
  const open = unmatchedOpenParen(source, offset)
  if (open === undefined) {
    return undefined
  }
  let start = open
  while (start > 0) {
    const character = source[start - 1]!
    if (
      /[\p{Alphabetic}\p{Number}_$?.]/u.test(character)
      || character === '<'
      || character === '>'
    ) {
      start -= 1
      continue
    }
    break
  }
  let raw = source.slice(start, open).trim()
  if (!raw) {
    return undefined
  }
  const isConstructor = /^new\s+/u.test(raw)
  if (isConstructor) {
    raw = raw.replace(/^new\s+/u, '')
  }
  raw = stripTrailingTypeArguments(raw).replace(/\?\./gu, '.')
  const dot = raw.lastIndexOf('.')
  const name = dot >= 0 ? raw.slice(dot + 1) : raw
  const receiver = dot >= 0 ? raw.slice(0, dot) : undefined
  if (!isIdentifier(name) || !receiverValid(receiver)) {
    return undefined
  }
  const argumentsText = source.slice(open + 1, offset)
  return {
    open,
    name,
    receiver: receiver || undefined,
    isConstructor,
    argumentsText,
    activeParameter: topLevelCommaCount(argumentsText),
  }
}

function receiverValid(receiver: string | undefined): boolean {
  return receiver === undefined
    || receiver === ''
    || /^[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*(?:\.[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*)*$/u.test(
      receiver,
    )
    || receiver === 'this'
    || receiver === 'super'
}

function stripTrailingTypeArguments(value: string): string {
  if (!value.endsWith('>')) {
    return value
  }
  let depth = 0
  for (let index = value.length - 1; index >= 0; index -= 1) {
    if (value[index] === '>') {
      depth += 1
    }
    else if (value[index] === '<') {
      depth -= 1
      if (depth === 0) {
        return value.slice(0, index)
      }
    }
  }
  return value
}

function unmatchedOpenParen(
  source: string,
  offset: number,
): number | undefined {
  const stack: number[] = []
  let quote: string | undefined
  let lineComment = false
  let blockComment = false
  let escaped = false
  for (let index = 0; index < offset; index += 1) {
    const character = source[index]!
    const next = source[index + 1]
    if (lineComment) {
      if (character === '\n' || character === '\r') {
        lineComment = false
      }
      continue
    }
    if (blockComment) {
      if (character === '*' && next === '/') {
        blockComment = false
        index += 1
      }
      continue
    }
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '/' && next === '/') {
      lineComment = true
      index += 1
    }
    else if (character === '/' && next === '*') {
      blockComment = true
      index += 1
    }
    else if (character === '"' || character === '\'') {
      quote = character
    }
    else if (character === '(') {
      stack.push(index)
    }
    else if (character === ')') {
      stack.pop()
    }
  }
  return stack.at(-1)
}

function topLevelCommaCount(text: string): number {
  let depth = 0
  let quote: string | undefined
  let escaped = false
  let count = 0
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!
    if (quote) {
      if (escaped) {
        escaped = false
      }
      else if (character === '\\') {
        escaped = true
      }
      else if (character === quote) {
        quote = undefined
      }
      continue
    }
    if (character === '"' || character === '\'') {
      quote = character
    }
    else if (character === '(' || character === '[' || character === '{') {
      depth += 1
    }
    else if (character === ')' || character === ']' || character === '}') {
      depth = Math.max(0, depth - 1)
    }
    else if (character === ',' && depth === 0) {
      count += 1
    }
  }
  return count
}

function signatureFromDeclaration(
  declaration: Declaration,
  name: string,
  constructor: boolean,
): NativeSignatureHelp['signatures'][number] | undefined {
  const detail = declaration.detail.trim()
  const open = detail.indexOf('(')
  if (open < 0) {
    return undefined
  }
  const close = matchingCloseParen(detail, open)
  const parametersText = detail.slice(open + 1, close ?? detail.length)
  const parameters = splitTopLevelTypeParts(parametersText, [','])
    .filter(Boolean)
    .map((parameter) => {
      const label = parameter.trim()
      return {
        label,
        optional: /\?\s*:/u.test(label),
        isRest: label.startsWith('...'),
      }
    })
  const suffix = close === undefined ? '' : detail.slice(close + 1)
  const returnType = suffix
    .trim()
    .replace(/^:\s*/u, '')
    .replace(/;\s*$/u, '')
    .trim() || null
  return {
    label: detail,
    parameters,
    returnType,
    isConstructor: constructor
      || /^(?:new|constructor)\b/u.test(detail)
      || name === 'constructor',
  }
}

function matchingCloseParen(text: string, open: number): number | undefined {
  let depth = 0
  for (let index = open; index < text.length; index += 1) {
    if (text[index] === '(') {
      depth += 1
    }
    else if (text[index] === ')') {
      depth -= 1
      if (depth === 0) {
        return index
      }
    }
  }
  return undefined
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

function fileUriPath(uri: string): string | undefined {
  if (!uri.startsWith('file:')) {
    return undefined
  }
  try {
    return path.normalize(url.fileURLToPath(uri))
  }
  catch {
    return undefined
  }
}

function normalizeProjectPath(filePath: string): string {
  return path.normalize(path.resolve(filePath))
}

function relativeModuleCandidates(
  fromUri: string,
  specifier: string,
): string[] {
  if (
    !fromUri.startsWith('file:')
    || !(
      specifier.startsWith('./')
      || specifier.startsWith('../')
      || specifier.startsWith('/')
    )
  ) {
    return []
  }
  try {
    const pathname = url.fileURLToPath(new URL(specifier, fromUri))
    return [
      pathname,
      `${pathname}.tsp`,
      path.join(pathname, 'index.tsp'),
    ].map(candidate => url.pathToFileURL(candidate).href)
  }
  catch {
    return []
  }
}

function resolveModuleUri(
  fromUri: string,
  specifier: string,
  isAvailable?: (uri: string) => boolean,
): string | undefined {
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
      const candidateUri = url.pathToFileURL(candidate).href
      if (isAvailable?.(candidateUri)) {
        return candidateUri
      }
      try {
        if (fs.statSync(candidate).isFile()) {
          return candidateUri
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
  diagnostic: TspDiagnostic | ProjectDiagnostic,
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

interface ImportSpecifierRange {
  typeStart?: number
  typeEnd?: number
  importedStart: number
  importedEnd: number
}

function stdImportCodeActions(
  document: TextDocument,
  analysis: AnalyzeResult,
  diagnostics: LspDiagnostic[],
): CodeAction[] {
  const source = document.getText()
  const actions: CodeAction[] = []
  for (const diagnostic of diagnostics) {
    const code = typeof diagnostic.code === 'string'
      ? diagnostic.code
      : undefined
    if (
      code !== 'std-type-only-import'
      && code !== 'std-value-only-type-import'
      && code !== 'unknown-std-export'
    ) {
      continue
    }
    const start = document.offsetAt(diagnostic.range.start)
    const end = document.offsetAt(diagnostic.range.end)
    const declaration = analysis.declarations.find(
      candidate =>
        candidate.importSource !== null
        && candidate.fullSpan.start <= start
        && end <= candidate.fullSpan.end,
    )
    if (!declaration?.importSource) {
      continue
    }
    const specifier = declaration.importKind === 'named'
      ? importSpecifierAt(
          source,
          analysis,
          declaration,
          start,
          end,
        )
      : undefined
    const action = code === 'std-type-only-import'
      ? typeOnlyImportAction(
          document,
          diagnostic,
          specifier,
        )
      : code === 'std-value-only-type-import'
        ? valueImportAction(
            document,
            diagnostic,
            declaration,
            source,
            specifier,
          )
        : unknownStdExportAction(
            document,
            diagnostic,
            declaration,
            source,
            specifier,
          )
    if (action) {
      actions.push(action)
    }
  }
  return actions
}

function typeOnlyImportAction(
  document: TextDocument,
  diagnostic: LspDiagnostic,
  specifier: ImportSpecifierRange | undefined,
): CodeAction | undefined {
  if (!specifier || specifier.typeStart !== undefined) {
    return undefined
  }
  return {
    title: 'Add `type` to import',
    kind: CodeActionKind.QuickFix,
    diagnostics: [diagnostic],
    isPreferred: true,
    edit: {
      changes: {
        [document.uri]: [
          TextEdit.insert(
            document.positionAt(specifier.importedStart),
            'type ',
          ),
        ],
      },
    },
  }
}

function valueImportAction(
  document: TextDocument,
  diagnostic: LspDiagnostic,
  declaration: Declaration,
  source: string,
  specifier: ImportSpecifierRange | undefined,
): CodeAction | undefined {
  let typeStart = specifier?.typeStart
  let typeEnd = specifier?.typeEnd
  if (typeStart === undefined || typeEnd === undefined) {
    const braces = source.indexOf('{', declaration.fullSpan.start)
    const boundary = braces < 0 || braces > declaration.fullSpan.end
      ? declaration.fullSpan.end
      : braces
    const typeWord = analysisTypeWord(
      source,
      declaration,
      boundary,
    )
    typeStart = typeWord?.start
    typeEnd = typeWord?.end
  }
  if (typeStart === undefined || typeEnd === undefined) {
    return undefined
  }
  const removeEnd = skipHorizontalWhitespace(source, typeEnd)
  return {
    title: 'Remove `type` from import',
    kind: CodeActionKind.QuickFix,
    diagnostics: [diagnostic],
    isPreferred: true,
    edit: {
      changes: {
        [document.uri]: [
          TextEdit.replace(
            {
              start: document.positionAt(typeStart),
              end: document.positionAt(removeEnd),
            },
            '',
          ),
        ],
      },
    },
  }
}

function unknownStdExportAction(
  document: TextDocument,
  diagnostic: LspDiagnostic,
  declaration: Declaration,
  source: string,
  specifier: ImportSpecifierRange | undefined,
): CodeAction | undefined {
  if (!specifier || !declaration.importSource) {
    return undefined
  }
  const imported = source.slice(
    specifier.importedStart,
    specifier.importedEnd,
  )
  const suggestion = uniqueStdExportSuggestion(
    declaration.importSource,
    imported,
  )
  if (!suggestion) {
    return undefined
  }
  return {
    title: `Replace with \`${suggestion}\``,
    kind: CodeActionKind.QuickFix,
    diagnostics: [diagnostic],
    isPreferred: true,
    edit: {
      changes: {
        [document.uri]: [
          TextEdit.replace(
            {
              start: document.positionAt(specifier.importedStart),
              end: document.positionAt(specifier.importedEnd),
            },
            suggestion,
          ),
        ],
      },
    },
  }
}

function importSpecifierAt(
  source: string,
  analysis: AnalyzeResult,
  declaration: Declaration,
  diagnosticStart: number,
  diagnosticEnd: number,
): ImportSpecifierRange | undefined {
  const braces = namedImportBounds(source, declaration)
  if (!braces) {
    return undefined
  }
  let segmentStart = braces.start
  for (let cursor = braces.start; cursor <= braces.end; cursor += 1) {
    if (cursor < braces.end && source[cursor] !== ',') {
      continue
    }
    const segmentEnd = cursor
    if (
      segmentStart <= diagnosticStart
      && diagnosticEnd <= segmentEnd
    ) {
      return importSpecifierRange(
        source,
        analysis,
        segmentStart,
        segmentEnd,
      )
    }
    segmentStart = cursor + 1
  }
  return undefined
}

function namedImportBounds(
  source: string,
  declaration: Declaration,
): { start: number, end: number } | undefined {
  const open = source.indexOf('{', declaration.fullSpan.start)
  if (open < 0 || open >= declaration.fullSpan.end) {
    return undefined
  }
  const close = source.indexOf('}', open + 1)
  if (close < 0 || close > declaration.fullSpan.end) {
    return undefined
  }
  return { start: open + 1, end: close }
}

function importSpecifierRange(
  source: string,
  analysis: AnalyzeResult,
  rawStart: number,
  rawEnd: number,
): ImportSpecifierRange | undefined {
  const start = skipHorizontalWhitespace(source, rawStart)
  let end = rawEnd
  while (end > start && /[ \t]/u.test(source[end - 1]!)) {
    end -= 1
  }
  const words = analysis.words.filter(
    word => start <= word.span.start && word.span.end <= end,
  )
  const typeWord = words.find(word => word.text === 'type')
  const names = words.filter(
    word => word.text !== 'type' && word.text !== 'as',
  )
  const imported = names[0]
  if (!imported) {
    return undefined
  }
  return {
    typeStart: typeWord?.span.start,
    typeEnd: typeWord?.span.end,
    importedStart: imported.span.start,
    importedEnd: imported.span.end,
  }
}

function analysisTypeWord(
  source: string,
  declaration: Declaration,
  boundary: number,
): { start: number, end: number } | undefined {
  const importWord = /\bimport\b/u.exec(
    source.slice(declaration.fullSpan.start, boundary),
  )
  if (!importWord) {
    return undefined
  }
  const importEnd = declaration.fullSpan.start + importWord.index
    + importWord[0].length
  const match = /\btype\b/u.exec(
    source.slice(importEnd, boundary),
  )
  return match
    ? {
        start: importEnd + match.index,
        end: importEnd + match.index + match[0].length,
      }
    : undefined
}

function skipHorizontalWhitespace(source: string, start: number): number {
  let cursor = start
  while (cursor < source.length && /[ \t]/u.test(source[cursor]!)) {
    cursor += 1
  }
  return cursor
}

function uniqueStdExportSuggestion(
  moduleSpecifier: string,
  imported: string,
): string | undefined {
  const module = stdModule(moduleSpecifier)
  if (!module) {
    return undefined
  }
  const normalized = imported.toLowerCase()
  const threshold = Math.max(2, Math.floor(imported.length / 3))
  const candidates = module.exports
    .map(candidate => ({
      name: candidate.name,
      distance: levenshtein(
        normalized,
        candidate.name.toLowerCase(),
      ),
    }))
    .filter(candidate => candidate.distance <= threshold)
  return candidates.length === 1 ? candidates[0]!.name : undefined
}

function levenshtein(left: string, right: string): number {
  let previous = Array.from({ length: right.length + 1 }, (_, index) => index)
  for (let leftIndex = 1; leftIndex <= left.length; leftIndex += 1) {
    const current = [leftIndex]
    for (let rightIndex = 1; rightIndex <= right.length; rightIndex += 1) {
      const substitution = previous[rightIndex - 1]!
        + (left[leftIndex - 1] === right[rightIndex - 1] ? 0 : 1)
      current[rightIndex] = Math.min(
        previous[rightIndex]! + 1,
        current[rightIndex - 1]! + 1,
        substitution,
      )
    }
    previous = current
  }
  return previous[right.length]!
}

function semanticTokens(
  document: TextDocument,
  nativeTokens: NativeSemanticToken[],
  tokenTypeIndex: ReadonlyMap<string, number>,
): SemanticTokens {
  const textLength = document.getText().length
  const data: number[] = []
  let previousLine = 0
  let previousCharacter = 0
  let previousEndLine = -1
  let previousEndCharacter = -1

  for (const token of nativeTokens) {
    const { span } = token
    if (
      span.start < 0
      || span.end <= span.start
      || span.end > textLength
    ) {
      continue
    }
    const start = document.positionAt(span.start)
    const end = document.positionAt(span.end)
    if (start.line !== end.line || end.character <= start.character) {
      continue
    }
    if (
      start.line < previousEndLine
      || (
        start.line === previousEndLine
        && start.character < previousEndCharacter
      )
    ) {
      continue
    }
    const tokenType = tokenTypeIndex.get(token.tokenType)
    if (tokenType === undefined) {
      continue
    }
    const deltaLine = start.line - previousLine
    const deltaStart = deltaLine === 0
      ? start.character - previousCharacter
      : start.character
    data.push(
      deltaLine,
      deltaStart,
      end.character - start.character,
      tokenType,
      0,
    )
    previousLine = start.line
    previousCharacter = start.character
    previousEndLine = end.line
    previousEndCharacter = end.character
  }

  return { data }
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

function isUnannotatedLetOrConst(
  text: string,
  declaration: Declaration,
): boolean {
  if (
    !declaration.lexical
    || declaration.member
    || (declaration.kind !== 'variable' && declaration.kind !== 'constant')
    || (
      !declaration.detail.startsWith('let ')
      && !declaration.detail.startsWith('const ')
    )
  ) {
    return false
  }
  const rest = text.slice(declaration.span.end).trimStart()
  return (
    rest.startsWith('=')
    || rest.startsWith('of ')
    || rest.startsWith('of\n')
    || rest.startsWith('in ')
    || rest.startsWith('in\n')
  )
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
