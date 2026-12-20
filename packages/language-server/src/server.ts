import type {
  AnalyzeResult,
  Declaration,
  SemanticToken as NativeSemanticToken,
  SignatureHelp as NativeSignatureHelp,
  OutlineSymbol,
  SourceSpan,
  Word,
} from 'tsp-native'
import type {
  CallHierarchyItem,
  CodeAction,
  CompletionItem,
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
  TextDocumentPositionParams,
  WorkspaceEdit,
} from 'vscode-languageserver/node'
import type { Completion, ParsedTypeReference } from './analysis'
import type { CompilationTargetOptions } from './diagnostics'
import type { StdDeclarationRecord, StdDefinitionResolver } from './stdlib-definitions'
import fs from 'node:fs'
import path from 'node:path'
import process from 'node:process'
import url from 'node:url'
import { TextDocument } from 'vscode-languageserver-textdocument'
import {
  CodeActionKind,
  CompletionItemKind,
  CompletionTriggerKind,
  createConnection,
  DocumentHighlightKind,
  MarkupKind,
  PositionEncodingKind,
  ProposedFeatures,
  TextDocuments,
  TextEdit,

} from 'vscode-languageserver/node'
import {
  annotationCompletionContextAt,
  completionReceiver,
  completions,
  declarationForWord,
  declarationsEndingInRange,
  declaredTypeFor,
  flattenOutline,
  isIdentifier,
  isReservedWord,
  isTypeDeclaration,
  isUsableAnalysis,
  moduleSpecifierContextAt,
  namedSpecifierSourceAt,
  offsetInsideStringOrComment,
  parseTypeReference,
  quoteScopeAt,
  references,
  renderTypeReference,
  resolveName,
  resolveWord,
  splitTopLevelTypeParts,
  stdContractMemberReferenceAtWord,
  stdDefinitionMemberReferenceAtWord,
  stdEnumMemberReferenceAtWord,
  stdMemberReferenceAtWord,
  stdValueAtReceiver,
  substituteTypeParameters,
  targetAt,
  wordAt,
  wordPrefixStart,
  wordsWithText,
} from './analysis'
import { loadBinding } from './binding'
import { diagnosticScheduler } from './diagnostics'
import { declarationMarkdown, keywordDocs, reservedDocs } from './documentation'
import { moduleReferencesForAnalysis } from './module-references'
import {
  isStdSpecifier,
  STD_MODULES,
  STD_PRELUDE,
  stdContractMemberHoverMarkdown,
  stdEnumMemberHoverMarkdown,
  stdExport,
  stdExportCompletions,
  stdExportHasType,
  stdExportHasValue,
  stdExportSemanticTokenType,
  stdModule,
  usesStdMemberDeclarations,
} from './stdlib'
import {
  createStdDefinitionResolver,

} from './stdlib-definitions'
import { compilationTargetFrom as defaultCompilationTargetFrom } from './target'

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

const typeKeywords = new Set(['false', 'match', 'never', 'null', 'readonly', 'this', 'true', 'typeof', 'undefined', 'unknown', 'void'])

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
  const documentAnalyses = new Map<string, AnalyzeResult>()
  const inlayHintCache = new Map<string, { analysis: AnalyzeResult, hints: InlayHint[] }>()
  const inlayReturnsCache = new WeakMap<AnalyzeResult, Array<{ offset: number, type: string }>>()
  const semanticTokensCache = new Map<string, {
    version: number
    analysis: AnalyzeResult | undefined
    platform: string | undefined
    architecture: string | undefined
    evaluation: string | undefined
    tokens: NativeSemanticToken[]
  }>()
  let projectAnalyses = new Map<string, AnalyzeResult>()
  const exportIndex = new Map<string, { text: string, symbols: ImportableSymbol[] | null }>()
  let publishedDiagnosticUris = new Set<string>()
  const externalDocuments = new Map<string, OpenDocument>()
  const workspaceRoots = new Set<string>()
  let supportsFolderChanges = false
  let compilationTarget: CompilationTargetOptions = defaultCompilationTargetFrom(
    undefined,
    undefined,
  )
  const stdDefinitions: StdDefinitionResolver = createStdDefinitionResolver()
  const hoversWithDocumentation = new WeakSet<object>()
  const symbols = createCrossFileSymbols(
    documents,
    analysisForUri,
    externalDocuments,
    workspaceRoots,
    analyzeSource,
    binding.signatureHelp,
    stdDefinitions,
  )
  const diagnostics = diagnosticScheduler(
    () => ({
      target: compilationTarget,
      documents: documents.all().map(doc => ({ uri: doc.uri, filePath: fileUriPath(doc.uri), source: doc.getText(), version: doc.version })),
    }),
    ({ reports, analyses }) => {
      projectAnalyses = analyses
      symbols.clearOccurrenceCache()
      const published = new Set(reports.map(report => report.uri))
      for (const report of reports) {
        void connection.sendDiagnostics(report)
      }
      for (const uri of publishedDiagnosticUris) {
        if (!published.has(uri)) {
          void connection.sendDiagnostics({ uri, diagnostics: [] })
        }
      }
      publishedDiagnosticUris = published
    },
    message => connection.console.error(message),
  )
  process.stderr.write(
    `[tsp-language-server] native backend: ${binding.getBackend()}\n`,
  )

  connection.onInitialize(
    (params): InitializeResult => {
      supportsFolderChanges = params.capabilities.workspace?.workspaceFolders === true
      const roots = params.workspaceFolders?.map(folder => folder.uri) ?? (params.rootUri ? [params.rootUri] : [])
      for (const uri of roots) {
        workspaceRoots.add(uri)
      }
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
          callHierarchyProvider: true,
          typeHierarchyProvider: true,
          implementationProvider: true,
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
            triggerCharacters: ['@', '.', '?', '/'],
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
          workspace: { workspaceFolders: { supported: true, changeNotifications: true } },
          semanticTokensProvider: {
            legend: {
              tokenTypes: semanticTokenTypes,
              tokenModifiers: [],
            },
            full: true,
            range: true,
          },
        },
        serverInfo: {
          name: 'tsp-language-server',
          version: binding.version(),
        },
        stdlibDirectory: stdDefinitions.rootDirectory,
      }
    },
  )

  connection.onInitialized(() => {
    if (supportsFolderChanges) {
      connection.workspace.onDidChangeWorkspaceFolders(({ added, removed }) => {
        for (const folder of removed) {
          workspaceRoots.delete(folder.uri)
        }
        for (const folder of added) {
          workspaceRoots.add(folder.uri)
        }
        symbols.clearWorkspaceFiles()
        exportIndex.clear()
        externalDocuments.clear()
        symbols.clearOccurrenceCache()
      })
    }
  })

  connection.onDidChangeConfiguration((params) => {
    const nextTarget = compilationTargetFrom(params.settings)
    if (!nextTarget) {
      return
    }
    compilationTarget = nextTarget
    externalDocuments.clear()
    documentAnalyses.clear()
    projectAnalyses.clear()
    semanticTokensCache.clear()
    inlayHintCache.clear()
    exportIndex.clear()
    symbols.clearOccurrenceCache()
    scheduleDiagnostics()
  })

  documents.onDidChangeContent(({ document }) => {
    documentAnalyses.delete(document.uri)
    projectAnalyses.delete(document.uri)
    inlayHintCache.clear()
    exportIndex.delete(document.uri)
    symbols.clearOccurrenceCache()
    scheduleDiagnostics()
  })

  documents.onDidOpen(({ document }) => {
    projectAnalyses.delete(document.uri)
    inlayHintCache.clear()
    externalDocuments.delete(document.uri)
    symbols.clearOccurrenceCache()
  })

  documents.onDidSave(scheduleDiagnostics)

  documents.onDidClose(({ document }) => {
    documentAnalyses.delete(document.uri)
    projectAnalyses.delete(document.uri)
    semanticTokensCache.delete(document.uri)
    inlayHintCache.clear()
    exportIndex.delete(document.uri)
    externalDocuments.delete(document.uri)
    symbols.clearOccurrenceCache()
    publishedDiagnosticUris.delete(document.uri)
    void connection.sendDiagnostics({ uri: document.uri, diagnostics: [] })
    scheduleDiagnostics()
  })

  connection.onDidChangeWatchedFiles(() => {
    symbols.clearWorkspaceFiles()
    exportIndex.clear()
    externalDocuments.clear()
    projectAnalyses.clear()
    semanticTokensCache.clear()
    inlayHintCache.clear()
    symbols.clearOccurrenceCache()
    scheduleDiagnostics()
  })
  connection.onShutdown(() => diagnostics.dispose())

  connection.onHover((params): Hover | null => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return null
    }
    const text = document.getText()
    const offset = document.offsetAt(params.position)
    const moduleContext = moduleSpecifierContextAtAtPosition(document, offset)
    if (moduleContext) {
      return moduleHover(
        document,
        moduleContext.specifier,
        moduleContext.start,
        moduleContext.end,
      )
    }
    const analysis = analysisAt(document, offset)
    if (!analysis) {
      const start = wordPrefixStart(text, offset)
      const label = /^[\w$]+/.exec(text.slice(start))?.[0]
      const docs = label && offset < start + label.length && !offsetInsideStringOrComment(text, start) && (keywordDocs.get(label) ?? reservedDocs.get(label))
      return docs ? { contents: { kind: MarkupKind.Markdown, value: `\`${label}\`\n\n${docs}` }, range: spanRange(document, { start, end: start + label.length }) } : null
    }
    const word = wordAt(analysis, offset)
    const crossDeclaration = word
      ? symbols.declarationAt({ document, analysis }, offset)
      : undefined
    const hover = symbolHoverAt(
      document,
      analysis,
      offset,
      word,
      crossDeclaration,
    )
    if (!word || word.span.start > offset || offset >= word.span.end) {
      return hover
    }
    if (!hover) {
      const docs = !word.member && (keywordDocs.get(word.text) ?? reservedDocs.get(word.text))
      return docs ? { contents: { kind: MarkupKind.Markdown, value: `\`${word.text}\`\n\n${docs}` }, range: spanRange(document, word.span) } : null
    }
    if (!Array.isArray(hover.contents) && typeof hover.contents === 'object' && 'kind' in hover.contents) {
      const target = symbols.stdDefinitionAt(analysis, word, offset, document)
      const cross = target ? undefined : crossDeclaration
      const origin = target ? stdDefinitions.documentForUri(target.uri) : cross?.document ?? document
      const start = target && origin ? origin.offsetAt(target.range.start) : (cross?.declaration ?? declarationForWord(analysis, word))?.fullSpan.start
      const docs = origin && start !== undefined ? declarationMarkdown(origin.getText(), start) : undefined
      if (docs && !hoversWithDocumentation.has(hover.contents) && !hover.contents.value.includes(docs)) {
        hover.contents.value += `\n\n${docs}`
      }
    }
    return hover
  })

  function symbolHoverAt(
    document: TextDocument,
    analysis: AnalyzeResult,
    offset: number,
    word: Word | undefined,
    crossDeclaration: { document: TextDocument, declaration: Declaration, detail: string, isStdPreludeClass: boolean } | undefined,
  ): Hover | null {
    if (word && crossDeclaration?.isStdPreludeClass) {
      return hoverForDeclaration(
        document,
        word,
        crossDeclaration.declaration,
        crossDeclaration.detail,
      )
    }
    const standardEnumMember = word
      ? stdEnumMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && standardEnumMember) {
      return hoverResult(
        document,
        word,
        stdEnumMemberHoverMarkdown(
          standardEnumMember.specifier,
          standardEnumMember.enumName,
          standardEnumMember.memberName,
        ),
      )
    }
    const standardMember = word
      ? stdMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && standardMember) {
      const value = stdSymbolHoverMarkdown(
        standardMember.specifier,
        standardMember.exportName,
        'value',
      )
      if (value) {
        return hoverResult(document, word, value)
      }
    }
    const contractMember = word
      ? stdContractMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && contractMember) {
      return hoverResult(
        document,
        word,
        stdContractMemberHoverMarkdown(
          contractMember.contract,
          contractMember.member,
          contractMember.isStatic,
        ),
      )
    }
    const stdDefinitionMember = word
      ? stdDefinitionMemberReferenceAtWord(analysis, word)
      : undefined
    if (word && stdDefinitionMember) {
      const value = stdMemberHoverMarkdown(
        stdDefinitionMember.specifier,
        stdDefinitionMember.owner,
        stdDefinitionMember.member,
      )
      if (value) {
        return hoverResult(document, word, value)
      }
    }
    const stdValueMember = word?.member && word.receiver
      ? stdValueAtReceiver(analysis, word.receiver, offset)
      : undefined
    if (word && stdValueMember) {
      const value = stdMemberHoverMarkdown(
        stdValueMember.specifier,
        stdValueMember.exportName,
        word.text,
      )
      if (value) {
        return hoverResult(document, word, value)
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

    if (word?.member && crossDeclaration) {
      return hoverForDeclaration(
        document,
        word,
        crossDeclaration.declaration,
        crossDeclaration.detail,
      )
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
        if (declaration.importKind === 'namespace') {
          return hoverResult(
            document,
            word,
            stdHoverMarkdown(
              [`module "${module.specifier}"`],
              [],
            ),
          )
        }
        const importedName = declaration.importedName ?? declaration.name
        const value = stdSymbolHoverMarkdown(
          module.specifier,
          importedName,
          stdSymbolPositionAt(document, analysis, word),
        )
        return hoverResult(
          document,
          word,
          value ?? stdHoverMarkdown([`module "${module.specifier}"`], []),
        )
      }
    }
    const external = declaration.importSource
      ? followDefinition(document.uri, declaration, new Set())
      : undefined
    return hoverForDeclaration(document, word, external?.declaration ?? declaration)
  }

  function moduleHover(
    document: TextDocument,
    specifier: string,
    start: number,
    end: number,
  ): Hover {
    const target = isStdSpecifier(specifier)
      ? stdDefinitions.resolveModuleUri(specifier)
      : symbols.resolveModuleUri(document.uri, specifier)
    const source = target
      ? isStdSpecifier(specifier)
        ? stdDefinitions.documentForSpecifier(specifier)?.getText()
        : documents.get(target)?.getText() ?? symbols.sourceForUri(target)
      : undefined
    const docs = source
      ? analyzeSource(source, target ?? document.uri).moduleDocComment
      : undefined
    const code = `\`\`\`tsp\nmodule "${specifier}"\n\`\`\``
    return {
      contents: {
        kind: MarkupKind.Markdown,
        value: docs ? `${code}\n\n${docs}` : code,
      },
      range: spanRange(document, { start, end }),
    }
  }

  function moduleSpecifierContextAtAtPosition(
    document: TextDocument,
    offset: number,
  ) {
    const text = document.getText()
    return moduleSpecifierContextAt(text, offset)
      ?? (
        text[offset] === '"' || text[offset] === '\''
          ? moduleSpecifierContextAt(text, offset + 1)
          : undefined
      )
  }

  connection.onDefinition((params): Location | Location[] | null => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const moduleContext = moduleSpecifierContextAtAtPosition(document, offset)
    if (moduleContext) {
      if (isStdSpecifier(moduleContext.specifier)) {
        const target = stdDefinitions.resolveModuleUri(moduleContext.specifier)
        return target
          ? {
              uri: target,
              range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } },
            }
          : null
      }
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
    const analysis = analysisAt(document, offset)
    if (!analysis) {
      return null
    }
    const operatorTargets = analysis.operators?.filter(site => site.span.start <= offset && offset < site.span.end)
      .flatMap(({ protocol }) => {
        const target = stdDefinitions.resolve('std/operator', protocol)
        return target ? [symbols.locationFromStdTarget(target)] : []
      })
    if (operatorTargets?.length) {
      return operatorTargets.length === 1 ? operatorTargets[0]! : operatorTargets
    }
    const word = wordAt(analysis, offset)
    const stdTarget = symbols.stdDefinitionAt(analysis, word, offset, document)
    if (stdTarget) {
      return stdTarget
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
    const analysis = analysisForUri(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    const offset = document.offsetAt(params.position)
    const word = wordAt(analysis, offset)
    const crossFile = symbols.typeDefinitionAt(
      { document, analysis },
      offset,
    )
    if (crossFile) {
      return crossFile
    }
    const stdTarget = symbols.stdDefinitionAt(analysis, word, offset, document)
    if (stdTarget) {
      return stdTarget
    }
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
    const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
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
      kind: documentHighlightKind(
        document,
        analysis,
        target,
        span,
      ),
    }))
  })

  connection.languages.callHierarchy.onPrepare(params => symbols.prepareHierarchy(params, 'call'))
  connection.languages.callHierarchy.onIncomingCalls(({ item }) =>
    symbols.relatedCalls(item, 'incoming').map(({ target, fromRanges }) => ({ from: target, fromRanges })),
  )
  connection.languages.callHierarchy.onOutgoingCalls(({ item }) =>
    symbols.relatedCalls(item, 'outgoing').map(({ target, fromRanges }) => ({ to: target, fromRanges })),
  )
  connection.languages.typeHierarchy.onPrepare(params => symbols.prepareHierarchy(params, 'type'))
  connection.onImplementation(params => symbols.implementations(params))
  connection.languages.typeHierarchy.onSupertypes(({ item }) => symbols.relatedTypes(item, 'super'))
  connection.languages.typeHierarchy.onSubtypes(({ item }) => symbols.relatedTypes(item, 'sub'))
  connection.languages.semanticTokens.on(params => documentTokens(params.textDocument.uri))
  connection.languages.semanticTokens.onRange(params => documentTokens(params.textDocument.uri, params.range))

  function documentTokens(uri: string, range?: Range): SemanticTokens {
    const document = documents.get(uri)
    if (!document) {
      return { data: [] }
    }
    const analysis = analysisForUri(uri)
    const bounds = range && {
      start: document.offsetAt(range.start),
      end: document.offsetAt(range.end),
    }
    const cached = semanticTokensCache.get(uri)
    let tokens: NativeSemanticToken[]
    if (
      cached
      && cached.version === document.version
      && cached.analysis === analysis
      && cached.platform === compilationTarget.platform
      && cached.architecture === compilationTarget.architecture
      && cached.evaluation === compilationTarget.evaluation
    ) {
      tokens = cached.tokens
    }
    else {
      const nativeTokens = binding.semanticTokens(
        document.getText(),
        compilationTarget.platform,
        compilationTarget.architecture,
        compilationTarget.evaluation,
        fileUriPath(uri),
      )
      if (!analysis || !isUsableAnalysis(analysis)) {
        tokens = nativeTokens
      }
      else {
        const nativeTypes = new Map(
          nativeTokens.map(token => [
            semanticTokenSpanKey(token.span),
            token.tokenType,
          ]),
        )
        const crossFileTokens: NativeSemanticToken[] = []
        for (const word of analysis.words) {
          const nativeType = nativeTypes.get(
            semanticTokenSpanKey(word.span),
          )
          if (nativeType !== undefined && nativeType !== 'variable') {
            continue
          }
          const standardType = standardSemanticTokenType(analysis, word)
          if (standardType) {
            crossFileTokens.push({ span: word.span, tokenType: standardType })
            continue
          }
          const tokenType = symbols.crossFileSemanticTokenType(
            { document, analysis },
            word,
          )
          if (tokenType) {
            crossFileTokens.push({ span: word.span, tokenType })
          }
        }
        tokens = mergeSemanticTokens(
          nativeTokens,
          crossFileTokens,
        )
      }
      semanticTokensCache.set(uri, {
        version: document.version,
        analysis,
        platform: compilationTarget.platform,
        architecture: compilationTarget.architecture,
        evaluation: compilationTarget.evaluation,
        tokens,
      })
    }
    return semanticTokens(
      document,
      tokens,
      semanticTokenTypeIndex,
      bounds,
    )
  }

  connection.onFoldingRanges((params): LspFoldingRange[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return moduleReferencesForAnalysis(analysis)
      .filter(reference => reference.isDynamic)
      .map((reference) => {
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
        link.tooltip = reference.isTypeOnly
          ? 'Type-only module reference'
          : 'Dynamic module reference'
        return link
      })
  })

  connection.onCodeAction((params): CodeAction[] | null => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analysisForUri(params.textDocument.uri)
    if (!document || !analysis) {
      return null
    }
    return [
      ...params.context.diagnostics.flatMap((diagnostic) => {
        if (!['unknown-type', 'unknown-name', 'unknown-annotation'].includes(String(diagnostic.code))
          && !(diagnostic.code === 'semantic-error' && typeof diagnostic.message === 'string' && diagnostic.message.startsWith('cannot find name `'))) {
          return []
        }
        const token = document.getText(diagnostic.range)
        const name = token.replace(/^@/u, '')
        return importCandidates(document, analysis, name, document.offsetAt(diagnostic.range.start) + token.length - name.length)
          .filter(candidate => candidate.label === name)
          .map(candidate => ({
            title: `Import ${name} from "${candidate.source}"`,
            kind: CodeActionKind.QuickFix,
            diagnostics: [diagnostic],
            edit: { changes: { [document.uri]: [candidate.edit] } },
          }))
      }),
      ...stdImportCodeActions(
        document,
        analysis,
        params.context.diagnostics,
      ),
      ...symbols.moduleImportCodeActions(
        document,
        analysis,
        params.context.diagnostics,
      ),
      ...usingAwaitCodeActions(
        document,
        analysis,
        params.context.diagnostics,
      ),
      ...overrideMemberCodeActions(
        document,
        analysis,
        params.context.diagnostics,
      ),
      ...nonExhaustiveMatchCodeActions(
        document,
        params.context.diagnostics,
      ),
    ]
  })

  function stdNamespaceReferenceAt(
    analysis: AnalyzeResult,
    source: string,
    offset: number,
    receiver: string,
  ): { specifier: string, owner: string } | undefined {
    const segments = receiver.split('.').filter(Boolean)
    const first = segments[0]
    if (!first) {
      return undefined
    }
    if (STD_PRELUDE.includes(first)) {
      if (segments.length === 1) {
        return { specifier: 'std', owner: receiver }
      }
      const parent = segments.slice(0, -1).join('.')
      const member = segments.at(-1)!
      return stdDefinitions.resolve('std', parent, member)
        ? { specifier: 'std', owner: receiver }
        : undefined
    }
    const index = resolveName(analysis, first, offset, false)
    const declaration = index === undefined ? undefined : analysis.declarations[index]
    if (
      !declaration?.importSource
      || !isStdSpecifier(declaration.importSource)
    ) {
      return undefined
    }
    const specifier = declaration.importSource
    if (declaration.importKind === 'namespace') {
      if (segments.length !== 2) {
        return undefined
      }
      const owner = segments[1]!
      return stdDefinitions.hasNamespace(specifier, owner)
        ? { specifier, owner }
        : undefined
    }
    if (declaration.importKind !== 'named' || segments.length !== 1) {
      return undefined
    }
    const owner = declaration.importedName ?? declaration.name
    return stdDefinitions.hasNamespace(specifier, owner)
      ? { specifier, owner }
      : undefined
  }

  function isStdPreludeOwner(receiver: string): boolean {
    const segments = receiver.split('.').filter(Boolean)
    const first = segments[0]
    if (!first || !STD_PRELUDE.includes(first)) {
      return false
    }
    if (segments.length === 1) {
      return true
    }
    const parent = segments.slice(0, -1).join('.')
    const member = segments.at(-1)!
    return Boolean(stdDefinitions.resolve('std', parent, member))
  }

  function stdNamespaceMemberCompletions(
    specifier: string,
    owner: string,
    prefix: string,
    typePosition: boolean,
  ): Completion[] {
    const typeKinds = new Set(['interface', 'type', 'enum', 'class', 'annotation'])
    const valueKinds = new Set(['function', 'const', 'let', 'var', 'class', 'enum', 'namespace', 'macro', 'method'])
    const allowed = typePosition ? typeKinds : valueKinds
    return stdDefinitions.namespaceMembers(specifier, owner)
      .filter(member =>
        member.name.startsWith(prefix)
        && allowed.has(member.kind)
        && member.isStatic !== false,
      )
      .map(member => ({
        label: member.name,
        kind: stdNamespaceMemberCompletionKind(member.kind),
        detail: stdNamespaceMemberHeader(specifier, owner, member.name, member.kind, member.start),
      }))
      .sort((left, right) => compareText(left.label, right.label))
  }

  function stdNamespaceMemberCompletionKind(kind: string): number {
    switch (kind) {
      case 'function':
      case 'macro':
        return 3
      case 'method':
        return 2
      case 'class':
        return 7
      case 'interface':
      case 'type':
        return 8
      case 'namespace':
        return 9
      case 'enum':
        return 13
      default:
        return 6
    }
  }

  function stdSourceText(specifier: string): { source: string, uri: string } | undefined {
    const uri = stdDefinitions.resolveModuleUri(specifier)
    const document = uri ? stdDefinitions.documentForUri(uri) : undefined
    return uri && document ? { source: document.getText(), uri } : undefined
  }

  function stdDeclarationLine(source: string, offset: number): { line: string, lineStart: number } {
    const lineStart = source.lastIndexOf('\n', offset - 1) + 1
    const lineEnd = source.indexOf('\n', offset)
    return { line: source.slice(lineStart, lineEnd < 0 ? undefined : lineEnd).trim(), lineStart }
  }

  function stdStripDeclarationPrefix(line: string): string {
    return line.replace(/^(?:export\s+)?(?:declare\s+)?(?:abstract\s+)?/, '').replace(/\s*\{$/, '').trim()
  }

  function stdTypeParameters(source: string, name: string): string {
    const match = new RegExp(`(?:interface|class|type|enum)\s+${escapeRegExp(name)}(<[^>{]*>)`).exec(source)
    return match?.[1] ?? ''
  }

  function stdDeclarationHeader(specifier: string, name: string, kind: string, offset: number): string {
    const sourceInfo = stdSourceText(specifier)
    if (!sourceInfo) {
      return `${kind} ${name}`
    }
    const { source } = sourceInfo
    const { line } = stdDeclarationLine(source, offset)
    if (kind === 'namespace') {
      return `namespace ${name}`
    }
    if (kind === 'interface' || kind === 'class') {
      const params = stdTypeParameters(line, name)
      return `${kind} ${name}${params}`
    }
    if (kind === 'enum') {
      return `enum ${name}`
    }
    if (kind === 'annotation') {
      return `annotation ${name}`
    }
    if (kind === 'type') {
      const stripped = stdStripDeclarationPrefix(line).replace(/\s*\{$/, '').trim()
      const equals = stripped.indexOf('=')
      if (equals >= 0) {
        return stripped.slice(0, stripped.includes('{', equals) ? stripped.indexOf('{', equals) : undefined).trim()
      }
      return stripped
    }
    const stripped = stdStripDeclarationPrefix(line).replace(/\s*\{$/, '').trim()
    if (/^(?:async\s+)?(?:function|macro|annotation|const|let|var|class|interface|enum|type|namespace)\b/.test(stripped)) {
      return stripped
    }
    return `${kind} ${name}`
  }

  function stdNamespaceMemberHeader(
    specifier: string,
    owner: string,
    member: string,
    kind: string,
    offset: number,
  ): string {
    const sourceInfo = stdSourceText(specifier)
    if (!sourceInfo) {
      return `${kind} ${owner}.${member}`
    }
    const { source } = sourceInfo
    const { line } = stdDeclarationLine(source, offset)
    if (kind === 'interface' || kind === 'type' || kind === 'class' || kind === 'enum' || kind === 'annotation') {
      return stdDeclarationHeader(specifier, member, kind, offset)
    }
    const stripped = stdStripDeclarationPrefix(line).replace(/\s*\{$/, '').trim()
    if (kind === 'function') {
      return stripped.replace(/^(async\s+)?function\s+[\w$]+/, `$1function ${owner}.${member}`)
    }
    if (kind === 'const' || kind === 'let' || kind === 'var') {
      return stripped.replace(/^(const|let|var)\s+[\w$]+/, `$1 ${owner}.${member}`)
    }
    return stripped
  }

  function stdCodeBlock(text: string): string {
    return `\`\`\`tsp\n${text}\n\`\`\``
  }

  function stdHoverMarkdown(texts: readonly string[], docs: readonly (string | undefined)[]): string {
    const uniqueDocs = [...new Set(docs.filter((doc): doc is string => Boolean(doc)))]
    const block = stdCodeBlock(texts.join('\n'))
    return uniqueDocs.length ? `${block}\n\n${uniqueDocs.join('\n\n')}` : block
  }

  type StdSymbolPosition = 'value' | 'type' | 'declaration'

  const STD_VALUE_DECLARATION_KINDS = [
    'namespace',
    'function',
    'class',
    'enum',
    'macro',
    'annotation',
    'const',
    'let',
    'var',
  ] as const
  const STD_TYPE_DECLARATION_KINDS = [
    'interface',
    'class',
    'enum',
    'type',
    'namespace',
  ] as const

  function stdDeclarationKindPriority(
    kind: string,
    position: StdSymbolPosition,
  ): number {
    const order = position === 'type'
      ? STD_TYPE_DECLARATION_KINDS
      : STD_VALUE_DECLARATION_KINDS
    const index = (order as readonly string[]).indexOf(kind)
    return index === -1 ? order.length : index
  }

  function stdDeclarationText(
    specifier: string,
    record: StdDeclarationRecord,
  ): string {
    const kind = record.kind
    if (kind === 'interface' || kind === 'class' || kind === 'enum' || kind === 'namespace') {
      return `${kind} ${record.name}`
    }
    const sourceInfo = stdSourceText(specifier)
    if (!sourceInfo) {
      return `${kind} ${record.name}`
    }
    const { line } = stdDeclarationLine(sourceInfo.source, record.start)
    const stripped = stdStripDeclarationPrefix(line).replace(/\s*\{$/, '').trim()
    if (kind === 'type') {
      return stripped || `type ${record.name}`
    }
    if (kind === 'function' || kind === 'macro' || kind === 'annotation') {
      return stripped || `${kind} ${record.name}`
    }
    return `${kind} ${record.name}`
  }

  function hoverResult(
    document: TextDocument,
    word: Word,
    value: string,
  ): Hover {
    const contents = { kind: MarkupKind.Markdown, value }
    hoversWithDocumentation.add(contents)
    return {
      contents,
      range: spanRange(document, word.span),
    }
  }

  function stdMemberDeclarationText(
    specifier: string,
    owner: string,
    member: string,
    span: SourceSpan,
  ): string {
    const sourceInfo = stdSourceText(specifier)
    if (!sourceInfo) {
      return `${owner}.${member}`
    }
    const { line } = stdDeclarationLine(sourceInfo.source, span.start)
    const stripped = stdStripDeclarationPrefix(line).replace(/\s*\{$/, '').trim()
    return stripped.replace(
      /^(async\s+)?(function|macro|annotation|const|let|var)\s+([\w$]+)/,
      (_match, async: string | undefined, keyword: string, name: string) =>
        `${async ?? ''}${keyword} ${owner}.${name}`,
    )
  }

  function stdMemberHoverMarkdown(
    specifier: string,
    owner: string,
    member: string,
  ): string | undefined {
    const target = stdDefinitions.resolve(specifier, owner, member)
    const sourceInfo = stdSourceText(specifier)
    if (!target || !sourceInfo) {
      return undefined
    }
    const text = stdMemberDeclarationText(
      specifier,
      owner,
      member,
      target.span,
    )
    const { lineStart } = stdDeclarationLine(sourceInfo.source, target.span.start)
    const docs = declarationMarkdown(sourceInfo.source, lineStart)
    return stdHoverMarkdown([text], [docs])
  }

  /**
   * TypeScript-style quick info for a standard library symbol: the exact
   * declaration is rendered inside a ```tsp``` code block and the matching
   * JSDoc is attached exactly once.
   */
  function stdSymbolHoverMarkdown(
    specifier: string,
    name: string,
    position: StdSymbolPosition,
  ): string | undefined {
    const records = stdDefinitions.declarations(specifier, name)
    if (!records.length) {
      return undefined
    }
    const source = stdSourceText(specifier)?.source
    const views = records.map(record => ({
      kind: record.kind,
      text: stdDeclarationText(specifier, record),
      docs: source ? declarationMarkdown(source, record.start) : undefined,
    }))
    let selected = views
    if (position !== 'declaration') {
      const allowed = position === 'type'
        ? (STD_TYPE_DECLARATION_KINDS as readonly string[])
        : (STD_VALUE_DECLARATION_KINDS as readonly string[])
      const filtered = views.filter(view => allowed.includes(view.kind))
      const pool = filtered.length ? filtered : views
      selected = [
        pool.reduce((best, view) =>
          stdDeclarationKindPriority(view.kind, position)
          < stdDeclarationKindPriority(best.kind, position)
            ? view
            : best,
        ),
      ]
    }
    const texts = selected.map(view =>
      position === 'declaration' ? `(alias) ${view.text}` : view.text,
    )
    return stdHoverMarkdown(texts, selected.slice(0, 1).map(view => view.docs))
  }

  connection.onCompletion((params) => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return { isIncomplete: false, items: [] }
    }
    const offset = document.offsetAt(params.position)
    const text = document.getText()
    const moduleContext = moduleSpecifierContextAt(text, offset)
    if (
      !moduleContext
      && params.context?.triggerKind === CompletionTriggerKind.TriggerCharacter
      && params.context.triggerCharacter === '/'
    ) {
      return { isIncomplete: false, items: [] }
    }
    if (moduleContext) {
      const relative = moduleContext.prefix.startsWith('.')
      const candidates = relative
        ? relativeModuleCompletions(document.uri, moduleContext.prefix, documents.keys())
        : completions(undefined, text, offset)
      return {
        isIncomplete: relative,
        items: candidates.map(item => ({
          label: item.label,
          kind: item.kind as CompletionItemKind,
          detail: item.detail,
          textEdit: TextEdit.replace(spanRange(document, moduleContext), item.label),
        })),
      }
    }
    let analysis = analysisForUri(params.textDocument.uri)
    if (!analysis || analysis.recovered || analysis.declarations.length === 0) {
      analysis = analyzeForCompletion(text, document.uri, offset) ?? analysis
    }
    const namedClause = namedSpecifierSourceAt(text, offset)
    const sourceUri = namedClause && !isStdSpecifier(namedClause.specifier)
      ? symbols.resolveModuleUri(document.uri, namedClause.specifier)
      : undefined
    const start = wordPrefixStart(text, offset)
    const prefix = text.slice(start, offset)
    const [memberContext, receiverContext] = completionReceiver(text, start)
    const lexicalContext = !namedClause && !memberContext
      && !offsetInsideStringOrComment(text, start)
    let crossFile = sourceUri && namedClause
      ? workspaceExports(sourceUri, prefix, false)
          .filter(item => namedClause.isTypeOnly ? item.hasType : !item.typeOnly)
          .map(item => ({ label: item.label, kind: item.kind, detail: item.detail }))
      : analysis
        ? symbols.memberCompletions({ document, analysis }, text, offset)
        : undefined
    if (memberContext && receiverContext && isStdPreludeOwner(receiverContext)) {
      const receiverStart = text.lastIndexOf(receiverContext, start)
      const lineStart = text.lastIndexOf('\n', receiverStart - 1) + 1
      const typeContext = /\b(?:type|interface|class|extends|implements)\b[^=\n]*=\s*$/u.test(
        text.slice(lineStart, start),
      )
      const preludeCompletions = stdNamespaceMemberCompletions(
        'std',
        receiverContext,
        prefix,
        typeContext || (
          receiverStart >= 0
          && Boolean(analysis)
          && isTypePosition(analysis!, text, receiverStart)
        ),
      )
      if (preludeCompletions.length) {
        crossFile = preludeCompletions
      }
    }
    if (
      analysis
      && memberContext
      && receiverContext
      && !isStdPreludeOwner(receiverContext)
      && !(sourceUri && namedClause)
    ) {
      const stdNamespace = stdNamespaceReferenceAt(analysis, text, start, receiverContext)
      if (stdNamespace) {
        const receiverStart = text.lastIndexOf(receiverContext, start)
        const typePosition = receiverStart >= 0
          && !STD_PRELUDE.includes(receiverContext.split('.')[0] as typeof STD_PRELUDE[number])
          && isTypePosition(analysis, text, receiverStart)
        const namespaceCompletions = stdNamespaceMemberCompletions(stdNamespace.specifier, stdNamespace.owner, prefix, typePosition)
        // A merged class/namespace keeps its static members reachable through the
        // class value, so only replace the receiver completions when the
        // namespace actually exports something for this position.
        const hasClassValue = stdDefinitions
          .declarations(stdNamespace.specifier, stdNamespace.owner)
          .some(record => record.kind === 'class' || record.kind === 'enum')
        if (namespaceCompletions.length || !hasClassValue) {
          crossFile = namespaceCompletions
        }
      }
    }
    let candidates: Completion[] = crossFile ?? completions(analysis, text, offset, symbols.preludeCompletions)
    candidates = candidates.filter(item => !item.label.includes('__tspCompletion'))
    if (lexicalContext && analysis && isTypePosition(analysis, text, start)) {
      const scope = analysis
      candidates = candidates.filter((item) => {
        if (item.kind === CompletionItemKind.Keyword) {
          return typeKeywords.has(item.label)
        }
        const index = resolveName(scope, item.label, start, false)
        const declaration = index === undefined ? undefined : scope.declarations[index]
        if (declaration?.importSource) {
          const imported = declaration.importedName ?? declaration.name
          if (declaration.importKind === 'namespace') {
            return true
          }
          if (isStdSpecifier(declaration.importSource)) {
            return stdExportHasType(declaration.importSource, imported)
          }
          const target = followDefinition(document.uri, declaration, new Set())
          return target && (isTypeDeclaration(target.declaration) || target.declaration.kind === 'namespace')
        }
        return !declaration || isTypeDeclaration(declaration) || ['type parameter', 'namespace'].includes(declaration.kind)
      })
    }
    const merged = candidates.map(
      (completion): CompletionItem => {
        const item: CompletionItem = {
          label: completion.label,
          kind: completion.kind as CompletionItemKind,
          detail: completion.detail,
        }
        const docs = completion.kind === CompletionItemKind.Keyword && keywordDocs.get(completion.label)
        if (docs) {
          item.documentation = { kind: MarkupKind.Markdown, value: docs }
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
    if (analysis && prefix && lexicalContext) {
      const localNames = new Set(merged.map(item => item.label))
      for (const candidate of importCandidates(document, analysis, prefix, start)) {
        if (localNames.has(candidate.label)) {
          continue
        }
        const atInsertion = document.offsetAt(candidate.edit.range.start) === start
        merged.push({
          label: candidate.label,
          kind: candidate.kind as CompletionItemKind,
          detail: `Auto import from "${candidate.source}"`,
          sortText: `z${candidate.label}`,
          ...(atInsertion
            ? { textEdit: TextEdit.replace(spanRange(document, { start, end: offset }), candidate.edit.newText + candidate.label) }
            : { additionalTextEdits: [candidate.edit] }),
        })
      }
    }
    return { isIncomplete: !prefix && lexicalContext, items: merged }
  })

  function importCandidates(document: TextDocument, analysis: AnalyzeResult, prefix: string, offset: number) {
    const candidates: { label: string, kind: number, source: string, edit: TextEdit }[] = []
    if (!prefix || !isIdentifier(prefix)) {
      return candidates
    }
    const text = document.getText()
    const newline = text.includes('\r\n') ? '\r\n' : '\n'
    const typePosition = isTypePosition(analysis, text, offset)
    const annotation = Boolean(annotationCompletionContextAt(text, offset + prefix.length))
    function add(symbol: ImportableSymbol, source: string) {
      const { label, kind, typeOnly, hasType, isAnnotation, isDefault } = symbol
      if (!label.startsWith(prefix) || !isIdentifier(label) || STD_PRELUDE.includes(label as typeof STD_PRELUDE[number])
        || annotation !== isAnnotation || (typePosition ? !hasType : typeOnly)
        || resolveName(analysis, label, offset, false) !== undefined) {
        return
      }
      const onlyType = typeOnly || typePosition
      const existing = !isDefault && analysis.declarations.find(decl => decl.importKind === 'named' && decl.importSource === source
        && (!/^import\s+type\b/.test(text.slice(decl.fullSpan.start)) || onlyType))
      const bounds = existing && namedImportBounds(text, existing)
      const clause = isDefault ? label : `{ ${label} }`
      const edit = bounds && existing
        ? TextEdit.insert(document.positionAt(bounds.start), ` ${onlyType && !/^import\s+type\b/.test(text.slice(existing.fullSpan.start)) ? 'type ' : ''}${label},`)
        : TextEdit.insert(document.positionAt(0), `import ${onlyType ? 'type ' : ''}${clause} from ${JSON.stringify(source)}${newline}`)
      candidates.push({ label, source, kind, edit })
    }
    for (const module of STD_MODULES) {
      for (const item of stdExportCompletions(module.specifier, prefix) ?? []) {
        const info = stdExport(module.specifier, item.label)!
        add({
          ...item,
          typeOnly: !stdExportHasValue(info),
          hasType: !!stdExportHasType(info),
          isAnnotation: info.kind === 'builtin-macro' || info.kind === 'meta-annotation',
        }, module.specifier)
      }
    }
    const from = fileUriPath(document.uri)
    if (from) {
      for (const [uri, text] of symbols.workspaceSources(prefix)) {
        const file = fileUriPath(uri)
        if (!file || uri === document.uri) {
          continue
        }
        const fileRelative = path.relative(path.dirname(from), file)
        if (path.isAbsolute(fileRelative)) {
          continue
        }
        const relative = fileRelative.split(path.sep).join('/').replace(/(?:\.d)?\.tsp$/, '')
        const source = relative.startsWith('../') ? relative : `./${relative}`
        for (const item of workspaceExports(uri, prefix, true, text)) {
          add(item, source)
        }
      }
    }
    return candidates
  }

  function workspaceExports(uri: string, prefix: string, includeDefault: boolean, text = symbols.sourceForUri(uri)): ImportableSymbol[] {
    if (text !== undefined) {
      let entry = exportIndex.get(uri)
      if (!entry || entry.text !== text) {
        const { platform, architecture, evaluation } = compilationTarget
        entry = { text, symbols: binding.indexExports(text, platform, architecture, evaluation, fileUriPath(uri)) }
        exportIndex.set(uri, entry)
      }
      if (entry.symbols) {
        return entry.symbols.filter(item => (includeDefault || !item.isDefault) && item.label.startsWith(prefix))
      }
    }
    const names = symbols.moduleExportNames(uri, new Set())
    if (includeDefault) {
      names.push('default')
    }
    return names.flatMap((name) => {
      const isDefault = name === 'default'
      if (!isDefault && !name.startsWith(prefix)) {
        return []
      }
      const target = followExport(uri, name, new Set())
      if (!target) {
        return []
      }
      const declaration = target.declaration
      const label = isDefault ? declaration.name : name
      if (!label.startsWith(prefix) || (isDefault && !isIdentifier(label))) {
        return []
      }
      return [{
        label,
        kind: declaration.completionKind,
        detail: declaration.detail,
        typeOnly: !!target.typeOnly || ['interface', 'type alias'].includes(declaration.kind),
        hasType: isTypeDeclaration(declaration) || declaration.kind === 'namespace' || declaration.kind === 'module',
        isAnnotation: ['macro', 'annotation'].includes(declaration.kind),
        isDefault,
      }]
    })
  }

  connection.onSignatureHelp((params): SignatureHelp | null => {
    const document = documents.get(params.textDocument.uri)
    if (!document) {
      return null
    }
    const help = binding.signatureHelp(
      document.getText(),
      document.offsetAt(params.position),
      fileUriPath(document.uri),
    )
    if (!help) {
      const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
    if (!document || !analysis) {
      return []
    }
    const start = document.offsetAt(params.range.start)
    const end = document.offsetAt(params.range.end)
    if (end < start) {
      return []
    }
    const cacheKey = `${params.textDocument.uri}\u0000${document.version}\u0000${start}:${end}`
    const cached = inlayHintCache.get(cacheKey)
    if (cached && cached.analysis === analysis) {
      return cached.hints
    }
    const text = document.getText()
    const seenPositions = new Set<number>()
    const hints: InlayHint[] = []
    let returns = inlayReturnsCache.get(analysis)
    if (!returns) {
      returns = [
        ...analysis.arrowReturns ?? [],
        ...analysis.macroReturns ?? [],
      ].sort((left, right) => left.offset - right.offset)
      inlayReturnsCache.set(analysis, returns)
    }
    let low = 0
    let high = returns.length
    while (low < high) {
      const middle = (low + high) >> 1
      if (returns[middle]!.offset < start) {
        low = middle + 1
      }
      else {
        high = middle
      }
    }
    for (let position = low; position < returns.length; position += 1) {
      const item = returns[position]!
      if (item.offset > end) {
        break
      }
      if (seenPositions.has(item.offset)) {
        continue
      }
      seenPositions.add(item.offset)
      hints.push({ position: document.positionAt(item.offset), label: `: ${item.type}`, kind: 1 })
    }
    for (const declaration of declarationsEndingInRange(analysis, start, end)) {
      if (!isUnannotatedLetOrConst(text, declaration)) {
        continue
      }
      const typeName = declaration.typeName?.trim()
      if (!typeName || seenPositions.has(declaration.span.end)) {
        continue
      }
      seenPositions.add(declaration.span.end)
      hints.push({
        position: document.positionAt(declaration.span.end),
        label: `: ${typeName}`,
        kind: 1,
      })
    }

    if (!params.textDocument.uri.endsWith('.d.tsp')) {
      for (const call of callSitesInRange(text, analysis, start, end)) {
        if (!call.arguments.length) {
          continue
        }
        const argumentsInRange = call.arguments.filter(
          argument =>
            !argument.isSpread
            && argument.span.start >= start
            && argument.span.end <= end
            && !argumentHasExplicitName(text, argument.span.start),
        )
        if (argumentsInRange.length === 0) {
          continue
        }
        const help = callSignatureHelp(
          document,
          analysis,
          text,
          call,
        )
        if (!help) {
          continue
        }
        const signature
          = help.signatures[help.activeSignature]
            ?? help.signatures[0]
        if (!signature) {
          continue
        }
        for (const argument of argumentsInRange) {
          const name = signatureArgumentName(signature, argument.index)
          if (!name || seenPositions.has(argument.span.start)) {
            continue
          }
          seenPositions.add(argument.span.start)
          hints.push({
            position: document.positionAt(argument.span.start),
            label: `${name}:`,
            kind: 2,
            paddingRight: true,
          })
        }
      }
    }
    const sorted = hints.sort((left, right) =>
      left.position.line - right.position.line
      || left.position.character - right.position.character,
    )
    if (inlayHintCache.size >= 256) {
      inlayHintCache.clear()
    }
    inlayHintCache.set(cacheKey, { analysis, hints: sorted })
    return sorted
  })

  function callSignatureHelp(
    document: TextDocument,
    analysis: AnalyzeResult,
    text: string,
    call: InlayCallSite,
  ): NativeSignatureHelp | undefined {
    if (call.open !== undefined && call.close !== undefined) {
      const offsets = [
        Math.max(call.open + 1, call.close - 1),
        ...call.arguments
          .map(argument => argument.span.start)
          .reverse(),
      ]
      for (const offset of offsets) {
        const native = binding.signatureHelp(
          text,
          offset,
          fileUriPath(document.uri),
        ) ?? undefined
        if (native?.signatures.length) {
          return native
        }
        const help = symbols.signatureHelp(
          { document, analysis },
          text,
          offset,
        )
        if (help?.signatures.length) {
          return help
        }
      }
    }
    if (call.trailingClosure) {
      const trailingHelp = symbols.signatureHelp(
        { document, analysis },
        text,
        call.trailingClosure.start + 1,
      )
      if (trailingHelp?.signatures.length) {
        return trailingHelp
      }
      const native = binding.signatureHelp(
        text,
        call.trailingClosure.start + 1,
        fileUriPath(document.uri),
      ) ?? undefined
      if (native) {
        return native
      }
      const declaration = analysis.declarations
        .filter(
          candidate =>
            candidate.lexical
            && candidate.kind === 'function'
            && candidate.name === call.name
            && spanContains(candidate.scope, call.trailingClosure!.start),
        )
        .sort(
          (left, right) =>
            spanLengthOf(left.scope) - spanLengthOf(right.scope),
        )[0]
      const signature = declaration
        ? signatureFromDeclaration(declaration, call.name, false)
        : undefined
      return signature
        ? {
            signatures: [signature],
            activeSignature: 0,
            activeParameter: 0,
          }
        : undefined
    }
    return undefined
  }

  connection.onPrepareRename((params) => {
    const document = documents.get(params.textDocument.uri)
    const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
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
    const analysis = analysisForUri(params.textDocument.uri)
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
    const byIdentity = new Map<string, {
      information: SymbolInformation
      direct: boolean
    }>()
    for (const snapshot of symbols.workspaceSnapshots()) {
      const { document, analysis } = snapshot
      for (const { symbol, parent } of flattenOutline(analysis.outline)) {
        if (query && !symbol.name.toLowerCase().includes(query)) {
          continue
        }
        const definition = symbols.declarationAt(
          snapshot,
          symbol.selectionSpan.start,
        )
        const definitionDocument = definition?.document ?? document
        const declaration = definition?.declaration
        const span = declaration?.span ?? symbol.selectionSpan
        const information: SymbolInformation = {
          name: declaration?.name ?? symbol.name,
          kind: (declaration?.lspKind ?? symbol.lspKind) as SymbolKind,
          location: {
            uri: definitionDocument.uri,
            range: spanRange(definitionDocument, span),
          },
        }
        if (parent) {
          information.containerName = parent.name
        }
        const identity = workspaceSymbolIdentity(
          definitionDocument.uri,
          span,
        )
        const direct = !definition
          || (
            definition.document.uri === document.uri
            && sameSpan(span, symbol.selectionSpan)
          )
        const existing = byIdentity.get(identity)
        if (!existing || (direct && !existing.direct)) {
          byIdentity.set(identity, { information, direct })
        }
      }
    }
    return [...byIdentity.values()]
      .map(({ information }) => information)
      .sort(
        (left, right) =>
          compareLocations(left.location, right.location)
          || left.name.localeCompare(right.name)
          || left.kind - right.kind,
      )
  })

  documents.listen(connection)
  connection.listen()

  function analyzeSource(text: string, uri: string): AnalyzeResult {
    return binding.analyze(
      text,
      compilationTarget.platform,
      compilationTarget.architecture,
      compilationTarget.evaluation,
      fileUriPath(uri),
    )
  }

  function analysisForUri(uri: string): AnalyzeResult | undefined {
    const project = projectAnalyses.get(uri)
    if (project) {
      return project
    }
    const document = documents.get(uri)
    if (!document) {
      return undefined
    }
    let analysis = documentAnalyses.get(uri)
    if (!analysis) {
      analysis = analyzeSource(document.getText(), uri)
      documentAnalyses.set(uri, analysis)
    }
    return isUsableAnalysis(analysis) ? analysis : undefined
  }

  function scheduleDiagnostics() {
    diagnostics.schedule()
  }

  function analysisAt(document: TextDocument, offset: number): AnalyzeResult | undefined {
    const analysis = analysisForUri(document.uri)
    if (analysis) {
      return analysis
    }
    const text = document.getText()
    const start = wordPrefixStart(text, offset)
    if (!completionReceiver(text, start)[0] || offsetInsideStringOrComment(text, start)) {
      return undefined
    }
    const recovered = documentAnalyses.get(document.uri)
    if (recovered && wordAt(recovered, offset)?.member) {
      return recovered
    }
    const end = text.indexOf('\n', offset)
    if (end < 0) {
      return undefined
    }
    const prefix = analyzeSource(text.slice(0, end), document.uri)
    return wordAt(prefix, offset)?.member ? prefix : undefined
  }

  function analyzeForCompletion(
    text: string,
    uri: string,
    offset: number,
  ): AnalyzeResult | undefined {
    const annotationContext = annotationCompletionContextAt(text, offset)
    if (annotationContext) {
      const recovered = analyzeSource(text.slice(0, annotationContext.at), uri)
      if (recovered.declarations.length > 0) {
        return recovered
      }
    }
    const analysis = documentAnalyses.get(uri) ?? analyzeSource(text, uri)
    if (!analysis.recovered && (analysis.ok || analysis.declarations.length > 0)) {
      return analysis
    }
    const marker = '__tspCompletion'
    const recovered = analyzeSource(
      `${text.slice(0, offset)}${marker}${text.slice(offset)}`,
      uri,
    )
    if (recovered.declarations.length > 0) {
      return recovered
    }
    if (offset < text.length) {
      const prefix = analyzeSource(`${text.slice(0, offset)}${marker}`, uri)
      if (prefix.declarations.length > 0) {
        return prefix
      }
    }
    return analysis
  }

  function followDefinition(
    fromUri: string,
    declaration: Declaration,
    seen: Set<string>,
  ): ExportedDeclaration | undefined {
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
    const target = followExport(moduleUri, importedName, seen)
    const clause = target && documentForUri(fromUri)?.document.getText().slice(declaration.fullSpan.start, declaration.span.start)
    return target && clause && (/^import\s+type\b/u.test(clause) || /[{,]\s*type\s+(?:[\w$]+\s+as\s+)?$/u.test(clause))
      ? { ...target, typeOnly: true }
      : target
  }

  function followExport(
    uri: string,
    name: string,
    seen: Set<string>,
  ): ExportedDeclaration | undefined {
    const key = `${uri}#${name}`
    if (seen.has(key)) {
      return undefined
    }
    const nextSeen = new Set(seen).add(key)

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
          const target = followDefinition(uri, declaration, nextSeen)
          return direct.isTypeOnly && target ? { ...target, typeOnly: true } : target
        }
        if (declaration) {
          return { document: snapshot.document, declaration, typeOnly: direct.isTypeOnly }
        }
      }
      if (direct.moduleSource && direct.importedName) {
        const moduleUri = symbols.resolveModuleUri(uri, direct.moduleSource)
        const target = moduleUri
          ? followExport(moduleUri, direct.importedName, nextSeen)
          : undefined
        return direct.isTypeOnly && target ? { ...target, typeOnly: true } : target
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

    const starMatches = new Map<string, ExportedDeclaration>()
    for (const binding of snapshot.analysis.exports) {
      if (binding.name !== '*' || !binding.moduleSource) {
        continue
      }
      const moduleUri = symbols.resolveModuleUri(uri, binding.moduleSource)
      if (!moduleUri) {
        continue
      }
      const result = followExport(moduleUri, name, nextSeen)
      if (result) {
        const key = `${result.document.uri}:${result.declaration.span.start}:${result.declaration.span.end}`
        if (!starMatches.has(key) || starMatches.get(key)?.typeOnly) {
          starMatches.set(key, binding.isTypeOnly ? { ...result, typeOnly: true } : result)
        }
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

interface ExportedDeclaration {
  document: TextDocument
  declaration: Declaration
  typeOnly?: boolean
}

interface ImportableSymbol extends Completion {
  typeOnly: boolean
  hasType: boolean
  isAnnotation: boolean
  isDefault?: boolean
}

interface DeclarationTarget {
  kind: 'declaration'
  snapshot: OpenDocument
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

interface TypeReceiver {
  kind: 'type'
  target: TypeTarget
  related: TypeTarget[]
  side: 'instance' | 'static'
  alternatives?: TypeTarget[][]
}

type ReceiverTarget
  = | TypeReceiver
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
  access: Declaration['access']
}

interface CallContext {
  open: number
  name: string
  receiver?: string
  isConstructor: boolean
  argumentsText: string
  activeParameter: number
  isTrailingClosure?: boolean
}

interface SignaturePlan {
  snapshot: OpenDocument
  expression: string
  instanceType?: string
  declarations: Declaration[]
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function createCrossFileSymbols(
  documents: TextDocuments<TextDocument>,
  analysisForUri: (uri: string) => AnalyzeResult | undefined,
  externalDocuments: Map<string, OpenDocument>,
  workspaceRoots: ReadonlySet<string>,
  analyzeSource: (text: string, uri: string) => AnalyzeResult,
  nativeSignatureHelp: (source: string, offset: number) => NativeSignatureHelp | null,
  stdDefinitions: StdDefinitionResolver,
) {
  const importInfoCache = new WeakMap<AnalyzeResult, ImportSpecifierInfo[]>()
  const exportInfoCache = new WeakMap<AnalyzeResult, ExportSpecifierInfo[]>()
  const resolvingInitializers = new Set<Declaration>()
  let workspaceFiles: string[] | undefined
  let requestSnapshot: OpenDocument | undefined
  const diskSources = new Map<string, { text: string, modified: number, changed: number, size: number }>()
  let occurrenceCache = new WeakMap<
    AnalyzeResult,
    Map<string, SemanticOccurrence | undefined>
  >()

  function clearOccurrenceCache(): void {
    occurrenceCache = new WeakMap()
  }

  function sourceForUri(uri: string): string | undefined {
    const open = documents.get(uri)
    if (open) {
      return open.getText()
    }
    const file = fileUriPath(uri)
    if (!file) {
      return undefined
    }
    try {
      const stat = fs.statSync(file)
      const cached = diskSources.get(uri)
      if (cached && cached.modified === stat.mtimeMs && cached.changed === stat.ctimeMs && cached.size === stat.size) {
        return cached.text
      }
      const text = fs.readFileSync(file, 'utf8')
      diskSources.set(uri, { text, modified: stat.mtimeMs, changed: stat.ctimeMs, size: stat.size })
      return text
    }
    catch {
      diskSources.delete(uri)
      return undefined
    }
  }

  function documentForUri(uri: string): OpenDocument | undefined {
    if (requestSnapshot?.document.uri === uri) {
      return requestSnapshot
    }
    const document = documents.get(uri)
    const analysis = analysisForUri(uri)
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
      const text = sourceForUri(uri)
      if (text === undefined) {
        externalDocuments.delete(uri)
        return undefined
      }
      const cached = externalDocuments.get(uri)
      if (cached?.document.getText() === text) {
        return cached
      }
      externalDocuments.delete(uri)
      clearOccurrenceCache()
      const result = analyzeSource(text, uri)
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
    if (isStdSpecifier(specifier)) {
      return stdDefinitions.resolveModuleUri(specifier)
    }
    return resolveModuleUri(
      fromUri,
      specifier,
      uri => documents.get(uri) !== undefined,
    )
  }

  function stdDefinitionAt(
    analysis: AnalyzeResult,
    word: Word | undefined,
    offset: number,
    document: TextDocument,
  ): Location | null {
    if (!word) {
      return null
    }
    const standardMember = stdMemberReferenceAtWord(analysis, word)
    if (standardMember) {
      const target = stdDefinitions.resolve(
        standardMember.specifier,
        standardMember.exportName,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const standardEnumMember = stdEnumMemberReferenceAtWord(analysis, word)
    if (standardEnumMember) {
      const target = stdDefinitions.resolve(
        standardEnumMember.specifier,
        standardEnumMember.enumName,
        standardEnumMember.memberName,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const contractMember = stdContractMemberReferenceAtWord(analysis, word)
    if (contractMember) {
      const target = stdDefinitions.resolve(
        contractMember.contract.specifier,
        contractMember.contract.name,
        contractMember.member.name,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const stdDefinitionMember = stdDefinitionMemberReferenceAtWord(analysis, word)
    if (stdDefinitionMember) {
      const target = stdDefinitions.resolve(
        stdDefinitionMember.specifier,
        stdDefinitionMember.owner,
        stdDefinitionMember.member,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const localImport = importSpecifiersForStdDefinition(analysis, word)
    if (localImport) {
      const target = stdDefinitions.resolveDeclaration(
        localImport.specifier,
        localImport.name,
        stdDeclarationKindsForPosition(
          stdSymbolPositionAt(document, analysis, word),
        ),
      ) ?? stdDefinitions.resolve(
        localImport.specifier,
        localImport.name,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const namespaceMember = stdNamespaceMemberReferenceAt(analysis, word, offset, document)
    if (namespaceMember) {
      const target = stdDefinitions.resolve(
        namespaceMember.specifier,
        namespaceMember.name,
        namespaceMember.member,
      )
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    const declaration = word
      ? declarationForWord(analysis, word)
      : undefined
    if (declaration?.importSource && isStdSpecifier(declaration.importSource)) {
      const importedName = declaration.importedName ?? declaration.name
      const target = stdDefinitions.resolveDeclaration(
        declaration.importSource,
        importedName,
        stdDeclarationKindsForPosition(
          stdSymbolPositionAt(document, analysis, word),
        ),
      ) ?? stdDefinitions.resolve(declaration.importSource, importedName)
      if (target) {
        return locationFromStdTarget(target)
      }
    }
    return null
  }

  function importSpecifiersForStdDefinition(
    analysis: AnalyzeResult,
    word: Word,
  ): { specifier: string, name: string } | undefined {
    const index = resolveWord(analysis, word)
    if (index === undefined) {
      return undefined
    }
    const declaration = analysis.declarations[index]
    if (
      !declaration?.importSource
      || !isStdSpecifier(declaration.importSource)
      || declaration.importKind === 'namespace'
    ) {
      return undefined
    }
    return {
      specifier: declaration.importSource,
      name: declaration.importedName ?? declaration.name,
    }
  }

  function stdNamespaceMemberReferenceAt(
    analysis: AnalyzeResult,
    word: Word,
    offset: number,
    document: TextDocument,
  ): { specifier: string, name: string, member: string } | undefined {
    if (!word.member || !word.receiver) {
      return undefined
    }
    const namespace = resolveNamespaceReceiver(
      { document, analysis },
      offset,
      word.receiver,
    )
    if (!namespace) {
      const stdValue = stdValueAtReceiver(analysis, word.receiver, offset)
      return stdValue
        ? { specifier: stdValue.specifier, name: stdValue.exportName, member: word.text }
        : undefined
    }
    const specifier = stdSpecifierForUri(namespace.uri)
    if (!specifier) {
      return undefined
    }
    const segments = word.receiver.split('.').filter(Boolean)
    if (segments.length > 1) {
      return {
        specifier,
        name: segments.at(-1)!,
        member: word.text,
      }
    }
    return namespace.path
      ? undefined
      : { specifier, name: word.text, member: word.text }
  }

  function stdSpecifierForUri(uri: string): string | undefined {
    for (const { specifier } of STD_MODULES) {
      if (stdDefinitions.resolveModuleUri(specifier) === uri) {
        return specifier
      }
    }
    return undefined
  }

  function locationFromStdTarget(target: { uri: string, span: SourceSpan }): Location {
    const document = stdDefinitions.documentForUri(target.uri) ?? documentForUri(target.uri)?.document
    return {
      uri: target.uri,
      range: document ? spanRange(document, target.span) : { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } },
    }
  }

  function allKnownSnapshots(requiredText?: string): OpenDocument[] {
    const snapshots = new Map<string, OpenDocument>()
    const openUris = new Set<string>()
    const maybeContainsReferences = (text: string): boolean =>
      !requiredText
      || text.includes(requiredText)
      || text.includes('import')
      || text.includes('export')
    for (const document of documents.all()) {
      openUris.add(document.uri)
      if (!maybeContainsReferences(document.getText())) {
        continue
      }
      const analysis = analysisForUri(document.uri)
      if (analysis) {
        snapshots.set(document.uri, { document, analysis })
      }
    }
    for (const [uri, known] of [...externalDocuments.entries()]) {
      if (openUris.has(uri)) {
        continue
      }
      if (!maybeContainsReferences(known.document.getText())) {
        continue
      }
      const snapshot = documentForUri(uri)
      if (snapshot) {
        snapshots.set(uri, snapshot)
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

  function crossFileSemanticTokenType(
    snapshot: OpenDocument,
    word: Word,
  ): string | undefined {
    const occurrence = occurrenceForWord(snapshot, word)
    if (!occurrence) {
      return undefined
    }
    if (occurrence.logical?.kind === 'module') {
      return occurrence.logical.uri === snapshot.document.uri
        ? undefined
        : 'namespace'
    }
    const target = declarationForOccurrence(occurrence)
    if (!target || target.uri === snapshot.document.uri) {
      return undefined
    }
    return semanticTokenTypeForDeclaration(target.declaration)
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
      if (isTypeDeclaration(declaration)) {
        return {
          document: snapshot.document,
          declaration,
        }
      }
      const [receiverTarget] = resolveReceiverTargetsForDeclaration(
        snapshot,
        declaration,
      )
      if (receiverTarget) {
        const target = documentForUri(receiverTarget.uri)
        const targetDeclaration
          = target?.analysis.declarations[
            receiverTarget.declarationIndex
          ]
        if (target && targetDeclaration) {
          return {
            document: target.document,
            declaration: targetDeclaration,
          }
        }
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
  ): Array<{ range: Range, kind: DocumentHighlightKind }> | undefined {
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
    return dedupeLocations(locations).map((location) => {
      const candidate = selected.find(
        occurrence =>
          occurrence.uri === location.uri
          && sameSpan(occurrence.word.span, {
            start: snapshot.document.offsetAt(location.range.start),
            end: snapshot.document.offsetAt(location.range.end),
          }),
      )
      return {
        range: location.range,
        kind: candidate
          ? semanticHighlightKind(snapshot.document, candidate)
          : DocumentHighlightKind.Read,
      }
    })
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
      const words = occurrence.binding.name
        ? wordsWithText(snapshot.analysis, occurrence.binding.name)
        : snapshot.analysis.words
      return words.flatMap((word) => {
        const candidate = occurrenceForWord(snapshot, word)
        return candidate?.binding?.key === key ? [candidate] : []
      })
    }
    if (!occurrence.logical) {
      return undefined
    }
    const key = occurrence.logical.key
    const logicalName = occurrence.logical.name
    const filterName = logicalName && logicalName !== '*' ? logicalName : undefined
    const result: SemanticOccurrence[] = []
    const processed = new Set<string>()
    while (true) {
      const pending = allKnownSnapshots(filterName).filter(
        candidate => !processed.has(candidate.document.uri),
      )
      if (pending.length === 0) {
        break
      }
      for (const known of pending) {
        processed.add(known.document.uri)
        if (!filterName) {
          for (const word of known.analysis.words) {
            const candidate = occurrenceForWord(known, word)
            if (candidate?.logical?.key === key) {
              result.push(candidate)
            }
          }
          continue
        }
        const text = known.document.getText()
        if (
          !text.includes(filterName)
          && !text.includes('import')
          && !text.includes('export')
        ) {
          continue
        }
        const names = new Set<string>([filterName])
        for (const declaration of known.analysis.declarations) {
          if (!declaration.importSource) {
            continue
          }
          const stdImport = isStdSpecifier(declaration.importSource)
          if (
            declaration.name === filterName
            || declaration.importedName === filterName
            || !stdImport
          ) {
            names.add(declaration.name)
          }
          if (declaration.importKind === 'namespace' && !stdImport) {
            const moduleUri = resolveDocumentUri(
              known.document.uri,
              declaration.importSource,
            )
            if (moduleUri) {
              for (const name of moduleExportNames(moduleUri, new Set())) {
                names.add(name)
              }
            }
          }
        }
        for (const binding of known.analysis.exports) {
          if (
            binding.name === filterName
            || binding.importedName === filterName
            || (
              binding.moduleSource
              && !isStdSpecifier(binding.moduleSource)
            )
          ) {
            names.add(binding.name)
            if (binding.importedName) {
              names.add(binding.importedName)
            }
          }
        }
        for (const name of names) {
          for (const word of wordsWithText(known.analysis, name)) {
            const candidate = occurrenceForWord(known, word)
            if (candidate?.logical?.key === key) {
              result.push(candidate)
            }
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
        renamable: !isReservedWord(word.text) && !isStdPreludeClass(memberTarget),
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
        renamable: !isReservedWord(word.text)
          && !isStdPrimitiveMember(typeMemberTarget.uri, typeMemberTarget.declaration),
        role: 'source',
      }
    }

    const declarationIndex = resolveWord(snapshot.analysis, word)
    if (declarationIndex === undefined) {
      const target = word.member ? undefined : stdPreludeDeclaration(word.text)
      return target
        ? {
            uri: snapshot.document.uri,
            document: snapshot.document,
            analysis: snapshot.analysis,
            word,
            logical: target,
            localAlias: false,
            renamable: false,
            role: 'source',
          }
        : undefined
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
      renamable: !isReservedWord(word.text)
        && !isStdPreludeClass({ uri: snapshot.document.uri, declaration }),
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
      renamable: !isReservedWord(word.text) && !isStdPreludeClass(resolution.target),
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
      renamable: !isReservedWord(word.text)
        && (localAlias || !isStdPreludeClass(resolution.target)),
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
      renamable: !isReservedWord(word.text) && !isStdPreludeClass(resolution.target),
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
    const allWords = snapshot.analysis.words
    let low = 0
    let high = allWords.length
    while (low < high) {
      const middle = (low + high) >> 1
      if (allWords[middle]!.span.start <= braceStart) {
        low = middle + 1
      }
      else {
        high = middle
      }
    }
    const words: Word[] = []
    for (let position = low; position < allWords.length; position += 1) {
      const word = allWords[position]!
      if (word.span.end >= braceEnd) {
        break
      }
      if (word.span.start > braceStart) {
        words.push(word)
      }
    }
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
    const exports = wordsWithText(snapshot.analysis, 'export')
    let low = 0
    let high = exports.length
    while (low < high) {
      const middle = (low + high) >> 1
      if (exports[middle]!.span.end <= marker.start) {
        low = middle + 1
      }
      else {
        high = middle
      }
    }
    let exportWord: Word | undefined
    for (let position = low - 1; position >= 0; position -= 1) {
      const candidate = exports[position]!
      if (!text.slice(candidate.span.end, marker.start).includes(';')) {
        exportWord = candidate
        break
      }
    }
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
      return {
        target: word.member ? undefined : stdPreludeDeclaration(word.text),
        ambiguous: false,
      }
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
      if (!ambiguous && !unresolved && targets.size > 1) {
        const list = [...targets.values()]
        const sameModuleDeclarations = list.every(
          target => target.kind === 'declaration' && target.uri === uri,
        )
        if (sameModuleDeclarations) {
          const primary = list.filter(
            target => target.kind === 'declaration' && target.declaration.kind !== 'namespace',
          )
          if (primary.length === 1) {
            return { target: primary[0], ambiguous: false }
          }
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
    if (!member) {
      return undefined
    }
    const expression = snapshot.analysis.memberReceivers?.find(site => site.span.start === prefixStart)
    const namespace = receiver && (!expression || expression.isPath) && resolveNamespaceReceiver(
      snapshot,
      offset,
      receiver,
    )
    if (namespace) {
      return namespaceCompletions(namespace, prefix, offset, snapshot.document.uri)
    }

    const resolved = memberReceiverAt(snapshot, prefixStart, receiver, expression)
    if (!resolved) {
      return undefined
    }

    const completions: Completion[] = []
    const seen = new Set<string>()
    for (const item of membersInReceiver(resolved)) {
      if (seen.has(item.name) || !item.name.startsWith(prefix) || !memberAccessible(snapshot, offset, item, resolved, receiver)) {
        continue
      }
      seen.add(item.name)
      completions.push({ label: item.name, kind: item.completionKind, detail: item.detail })
    }
    completions.sort((left, right) => compareText(left.label, right.label))
    return completions
  }

  function namespaceCompletions(
    namespace: { uri: string, path?: string },
    prefix: string,
    offset: number,
    fromUri: string,
  ): Completion[] {
    const result: Completion[] = []
    const seen = new Set<string>()
    if (namespace.path) {
      const snapshot = documentForUri(namespace.uri)
      if (!snapshot) {
        return result
      }
      const insideNamespace = fromUri === namespace.uri && isInsideNamespace(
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

  function moduleImportCodeActions(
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
        code !== 'module-export-missing'
        && code !== 'module-export-kind'
      ) {
        continue
      }
      const start = document.offsetAt(diagnostic.range.start)
      const end = document.offsetAt(diagnostic.range.end)
      const declaration = analysis.declarations.find(
        candidate =>
          candidate.importSource !== null
          && candidate.importKind === 'named'
          && candidate.fullSpan.start <= start
          && end <= candidate.fullSpan.end,
      )
      if (!declaration?.importSource) {
        continue
      }
      const specifier = importSpecifierAt(
        source,
        analysis,
        declaration,
        start,
        end,
      )
      if (!specifier) {
        continue
      }
      if (code === 'module-export-kind') {
        const message = typeof diagnostic.message === 'string'
          ? diagnostic.message
          : diagnostic.message.value
        const action = message.includes('as a value')
          ? typeOnlyImportAction(document, diagnostic, specifier)
          : message.includes('as a type')
            ? valueImportAction(
                document,
                diagnostic,
                declaration,
                source,
                specifier,
              )
            : undefined
        if (action) {
          actions.push(action)
        }
        continue
      }
      const moduleUri = resolveDocumentUri(
        document.uri,
        declaration.importSource,
      )
      if (!moduleUri) {
        continue
      }
      const imported = source.slice(
        specifier.importedStart,
        specifier.importedEnd,
      )
      const suggestion = uniqueExportSuggestion(
        moduleExportNames(moduleUri, new Set()),
        imported,
      )
      if (!suggestion) {
        continue
      }
      actions.push({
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
      })
    }
    return actions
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
  ): DeclarationTarget | undefined {
    if (!word.member) {
      return undefined
    }
    const receiver = word.receiver ?? completionReceiver(snapshot.document.getText(), word.span.start)[1]
    const site = snapshot.analysis.memberReceivers?.find(site => site.span.start === word.span.start)
    const resolved = memberReceiverAt(snapshot, offset, receiver, site)
    const member = resolved && membersInReceiver(resolved, word.text)[0]
    const origin = member && documentForUri(member.declaringType.uri)
    return origin && member ? declarationTarget(origin, member.declarationIndex) : undefined
  }

  function memberReceiverAt(
    snapshot: OpenDocument,
    offset: number,
    receiver: string | undefined,
    site: NonNullable<AnalyzeResult['memberReceivers']>[number] | undefined,
  ): TypeReceiver | undefined {
    const path = receiver && (!site || site.isPath) ? resolveReceiverTarget(snapshot, offset, receiver) : undefined
    if (path?.kind === 'namespace' || path?.side === 'static' || receiver === 'super' || receiver === 'this') {
      return path?.kind === 'type' ? path : undefined
    }
    if (site?.type) {
      const inferred = receiverFromType(snapshot, site.type, offset)
      if (inferred) {
        return inferred
      }
    }
    if (path) {
      return path
    }
    if (site && !site.isPath) {
      const expression = snapshot.document.getText().slice(site.expression.start, site.expression.end)
      return targetReceiver(callableResultTargets(snapshot, expression, offset), 'instance')
    }
    return undefined
  }

  function receiverFromType(snapshot: OpenDocument, type: string, offset: number): TypeReceiver | undefined {
    const reference = parseTypeReference(type)
    if (reference?.name === '|' && reference.arguments.length) {
      const alternatives = reference.arguments.flatMap((argument) => {
        const arm = receiverFromType(snapshot, renderTypeReference(argument), offset)
        return arm?.alternatives ?? [arm ? receiverTargetTargets(arm) : []]
      })
      const receiver = targetReceiver(alternatives.flat(), 'instance')
      return receiver && { ...receiver, alternatives }
    }
    return targetReceiver(resolveTypeTargetsFromName(snapshot, type, offset), 'instance')
  }

  function memberAccessible(snapshot: OpenDocument, offset: number, member: WorkspaceMember, receiver: TypeReceiver, path?: string): boolean {
    if (!member.access || member.access === 'public') {
      return true
    }
    const current = enclosingClassIndex(snapshot, offset)
    if (current === undefined) {
      return false
    }
    const owner = member.declaringType
    if (owner.uri === snapshot.document.uri && owner.declarationIndex === current) {
      return true
    }
    if (member.access === 'private') {
      return false
    }
    const currentType = typeTargetForIndex(snapshot.document.uri, current)
    return !!currentType && inheritsFrom(currentType, owner)
      && (path === 'super' || receiver.side === 'static' || inheritsFrom(receiver.target, currentType))
  }

  function inheritsFrom(target: TypeTarget, ancestor: TypeTarget): boolean {
    if (target.uri === ancestor.uri && target.declarationIndex === ancestor.declarationIndex) {
      return true
    }
    const origin = documentForUri(target.uri)
    const declaration = origin?.analysis.declarations[target.declarationIndex]
    return !!origin && !!declaration && baseTypesForDeclaration(origin, declaration).some(base =>
      resolveTypeTargetsFromName(origin, base, declaration.span.start)
        .some(parent => parent.uri === ancestor.uri && parent.declarationIndex === ancestor.declarationIndex))
  }

  function isStdPrimitiveMember(uri: string, declaration: Declaration): boolean {
    return declaration.member
      && usesStdMemberDeclarations(declaration.container ?? '')
      && uri === stdDefinitions.resolveModuleUri('std')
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
      const side = snapshot.analysis.declarations.some(item =>
        item.isStatic && item.containerSpan && declaration && sameSpan(item.containerSpan, declaration.fullSpan) && spanContains(item.fullSpan, offset))
        ? 'static'
        : 'instance'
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
        current = targetReceiver(targets, side)
      }
      else {
        current = {
          kind: 'type',
          target: classTarget,
          related: [],
          side,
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
          const declared = declaration.typeName ? receiverFromType(snapshot, declaration.typeName, declaration.span.start) : undefined
          current = declared ?? targetReceiver(resolveReceiverTargetsForDeclaration(snapshot, declaration), 'instance')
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

  function resolveReceiverTargetsForDeclaration(
    snapshot: OpenDocument,
    declaration: Declaration,
  ): TypeTarget[] {
    if (declaration.typeName) {
      const targets = resolveTypeTargetsFromName(
        snapshot,
        declaration.typeName,
        declaration.span.start,
      )
      if (targets.length) {
        return targets
      }
    }
    if (
      ![
        'constant',
        'field',
        'parameter',
        'property',
        'variable',
      ].includes(declaration.kind)
    ) {
      return []
    }
    const initializer = initializerExpressionForDeclaration(
      snapshot,
      declaration,
    )
    if (!initializer || resolvingInitializers.has(declaration)) {
      return []
    }
    resolvingInitializers.add(declaration)
    try {
      return callableResultTargets(snapshot, initializer.text, declaration.span.start)
    }
    finally {
      resolvingInitializers.delete(declaration)
    }
  }

  function callableResultTargets(snapshot: OpenDocument, expression: string, offset: number): TypeTarget[] {
    const tokens = codeActionTokens(expression)
    if (tokens.at(-1)?.text !== ')') {
      return []
    }
    let depth = 0
    const open = tokens.reverse().find((token) => {
      if (token.text === ')') {
        depth++
      }
      else if (token.text === '(') {
        depth--
        return depth === 0
      }
      return false
    })
    if (!open) {
      return []
    }
    const raw = expression.slice(0, open.start).trim().replace(/^new\s+/u, '')
    const callee = stripTrailingTypeArguments(raw).trim()
    const arguments_ = parseTypeReference(`Call${raw.slice(callee.length)}`)?.arguments ?? []
    const callable = resolveCallableDeclaration(snapshot, callee, offset)
    if (!callable) {
      return []
    }
    if (callable.declaration.kind === 'class') {
      const index = callable.snapshot.analysis.declarations.indexOf(callable.declaration)
      const target = typeTargetForIndex(callable.snapshot.document.uri, index, arguments_)
      return target ? [target] : []
    }
    if (!['function', 'method'].includes(callable.declaration.kind)) {
      return []
    }
    const returnType = signatureFromDeclaration(
      callable.declaration,
      callable.declaration.name,
      false,
    )?.returnType
    if (!returnType) {
      return []
    }
    const bindings = new Map(callable.substitutions)
    for (const [name, type] of typeArgumentBindings(callable.snapshot, callable.declaration, arguments_)) {
      bindings.set(name, type)
    }
    const inferred = substituteTypeParameters(returnType, bindings)
    const fromCaller = bindings.has(returnType) ? resolveTypeTargetsFromName(snapshot, inferred, offset) : []
    return fromCaller.length
      ? fromCaller
      : resolveTypeTargetsFromName(
          callable.snapshot,
          inferred,
          callable.declaration.span.start,
        )
  }

  function initializerExpressionForDeclaration(
    snapshot: OpenDocument,
    declaration: Declaration,
  ): { text: string } | undefined {
    const source = snapshot.document.getText()
    const limit = Math.min(source.length, declaration.scope.end)
    let equals = -1
    let quote: string | undefined
    let escaped = false
    for (let cursor = declaration.span.end; cursor < limit; cursor += 1) {
      const character = source[cursor]!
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
        continue
      }
      if (character === ';' || character === '\n' || character === '\r') {
        break
      }
      if (
        character === '='
        && source[cursor - 1] !== '='
        && source[cursor + 1] !== '='
        && source[cursor + 1] !== '>'
      ) {
        equals = cursor
        break
      }
    }
    if (equals < 0) {
      return undefined
    }
    let start = equals + 1
    while (start < limit && /\s/u.test(source[start] ?? '')) {
      start += 1
    }
    let end = start
    let depth = 0
    quote = undefined
    escaped = false
    for (; end < limit; end += 1) {
      const character = source[end]!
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
      else if (
        depth === 0
        && (character === ';' || character === '\n' || character === '\r')
      ) {
        break
      }
    }
    const text = source.slice(start, end).trim()
    return text ? { text } : undefined
  }

  function resolveCallableDeclaration(
    snapshot: OpenDocument,
    callee: string,
    offset: number,
  ): { snapshot: OpenDocument, declaration: Declaration, substitutions?: ReadonlyMap<string, string> } | undefined {
    const dot = callee.lastIndexOf('.')
    if (dot < 0) {
      const index = resolveName(snapshot.analysis, callee, offset, false)
      if (index !== undefined) {
        return followDeclarationImports(snapshot, index)
      }
      const relative = resolveNamespaceRelativeDeclaration(
        snapshot,
        [callee],
        offset,
      )
      return relative
        ? followDeclarationImports(relative.snapshot, relative.index)
        : undefined
    }

    const namespace = resolveNamespaceReceiver(
      snapshot,
      offset,
      callee.slice(0, dot),
    )
    if (!namespace) {
      const object = callee.slice(0, dot).replace(/\?$/u, '')
      const receiver = receiverValid(object)
        ? resolveReceiverTarget(snapshot, offset, object)
        : targetReceiver(callableResultTargets(snapshot, object, offset), 'instance')
      const member = receiver?.kind === 'type' && membersInReceiver(receiver, callee.slice(dot + 1))[0]
      const origin = member && documentForUri(member.declaringType.uri)
      const declaration = origin && member && origin.analysis.declarations[member.declarationIndex]
      return origin && member && declaration ? { snapshot: origin, declaration, substitutions: member.declaringType.substitutions } : undefined
    }
    const targetSnapshot = documentForUri(namespace.uri)
    if (!targetSnapshot) {
      return undefined
    }
    const name = callee.slice(dot + 1)
    if (namespace.path) {
      const member = namespaceMemberInSnapshot(
        targetSnapshot,
        namespace.path,
        name,
      )
      const canAccessPrivate
        = namespace.uri === snapshot.document.uri
          && isInsideNamespace(targetSnapshot, namespace.path, offset)
      if (
        !member
        || (!member.exported && !canAccessPrivate)
      ) {
        return undefined
      }
      return followDeclarationImports(
        targetSnapshot,
        member.declarationIndex,
      )
    }
    const resolution = lookupExport(namespace.uri, name, new Set())
    if (
      !resolution.target
      || resolution.ambiguous
      || resolution.target.kind !== 'declaration'
    ) {
      return undefined
    }
    const origin = documentForUri(resolution.target.uri)
    return origin && followDeclarationImports(origin, resolution.target.declarationIndex)
  }

  function followDeclarationImports(
    snapshot: OpenDocument,
    index: number,
    seen = new Set<string>(),
  ): { snapshot: OpenDocument, declaration: Declaration } | undefined {
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (!declaration.importSource) {
      return { snapshot, declaration }
    }
    const resolution = resolveImportTarget(snapshot, declaration)
    if (
      !resolution.target
      || resolution.ambiguous
      || resolution.target.kind !== 'declaration'
    ) {
      return undefined
    }
    const key = `${resolution.target.uri}:${resolution.target.declarationIndex}`
    if (seen.has(key)) {
      return undefined
    }
    seen.add(key)
    const target = documentForUri(resolution.target.uri)
    return target
      ? followDeclarationImports(
          target,
          resolution.target.declarationIndex,
          seen,
        )
      : undefined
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
  ): TypeReceiver | undefined {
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
    receiver: TypeReceiver,
    name?: string,
  ): WorkspaceMember[] {
    const groups = (receiver.alternatives ?? [receiverTargetTargets(receiver)]).map(targets =>
      targets.flatMap(target => collectMembers(target, new Set()))
        .filter(member => (!name || member.name === name) && member.isStatic === (receiver.side === 'static')))
    const others = groups.slice(1).map(group => new Set(group.map(member => member.name)))
    return (groups[0] ?? []).filter(member => others.every(names => names.has(member.name)))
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
    const usesStdDeclarations = declaration.kind === 'class'
      && usesStdMemberDeclarations(declaration.name)
      && target.uri === stdDefinitions.resolveModuleUri('std')
    const result: WorkspaceMember[] = []
    for (const [index, candidate] of snapshot.analysis.declarations.entries()) {
      if (
        !candidate.member
        || candidate.container !== declaration.name
        || candidate.kind === 'constructor'
        || ['constructor', 'new', 'call'].includes(candidate.name)
        || (candidate.containerSpan && !sameSpan(candidate.containerSpan, declaration.fullSpan))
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
        detail: substituteTypeParameters(usesStdDeclarations ? memberDeclarationSignature(snapshot.document, candidate) : candidate.detail, target.substitutions),
        typeName,
        span: candidate.span,
        isStatic: declaration.kind === 'enum' || !!candidate.isStatic,
        access: candidate.access,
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
    if (reference.name === '&' || reference.name === '|') {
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
    if (declaration?.kind === 'type parameter' && declaration.typeName) {
      const bounds = resolveTypeTargetsFromName(resolution.snapshot, declaration.typeName, declaration.span.start, seen)
      seen.delete(key)
      return bounds
    }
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
    includeImplements = false,
  ): string[] {
    if (declaration.kind !== 'class' && declaration.kind !== 'interface') {
      return []
    }
    const source = snapshot.document.getText().slice(declaration.span.end, declaration.fullSpan.end)
    const clauses: string[] = []
    let clause: string[] | undefined
    let depth = 0
    for (const { text } of codeActionTokens(source)) {
      if (!depth && (text === 'extends' || text === 'implements' || text === '{')) {
        if (clause) {
          clauses.push(clause.join(''))
        }
        if (text === '{' || (text === 'implements' && !includeImplements)) {
          break
        }
        clause = []
      }
      else {
        clause?.push(text)
        if (text === '<' || text === '(' || text === '[') {
          depth++
        }
        else if (text === '>' || text === ')' || text === ']') {
          depth = Math.max(0, depth - 1)
        }
      }
    }
    return clauses.flatMap(clause => splitTopLevelTypeParts(clause, [',', '&']))
  }

  function resolveTypeDeclarationCross(
    snapshot: OpenDocument,
    name: string,
    offset: number,
  ): { snapshot: OpenDocument, index: number } | undefined {
    const imported = /^import\(("(?:[^"\\]|\\.)*")\)\.(.+)$/u.exec(name)
    if (imported) {
      const specifier: string = JSON.parse(imported[1]!)
      const originUri = path.isAbsolute(specifier) ? url.pathToFileURL(specifier).href : resolveDocumentUri(snapshot.document.uri, specifier)
      const origin = originUri && documentForUri(originUri)
      return origin ? resolveTypeDeclarationCross(origin, imported[2]!, 0) : undefined
    }
    const segments = name.split('.').filter(Boolean)
    const first = segments[0]
    if (!first) {
      return undefined
    }
    const index = resolveName(snapshot.analysis, first, offset, false)
    if (index === undefined) {
      const relative = resolveNamespaceRelativeDeclaration(snapshot, segments, offset)
      if (relative || segments.length !== 1) {
        return relative
      }
      const prelude = stdPreludeDeclaration(first)
      return prelude
        ? { snapshot: prelude.snapshot, index: prelude.declarationIndex }
        : undefined
    }
    if (segments.length === 1) {
      return { snapshot, index }
    }
    const declaration = snapshot.analysis.declarations[index]
    if (!declaration) {
      return undefined
    }
    if (declaration.importSource) {
      const resolution = resolveImportTarget(snapshot, declaration)
      if (!resolution.target || resolution.ambiguous) {
        return undefined
      }
      if (resolution.target.kind === 'module') {
        return resolveNamespacePathCross(
          { uri: resolution.target.uri, path: '' },
          segments.slice(1),
        )
      }
      const targetSnapshot = documentForUri(resolution.target.uri)
      const targetDeclaration
        = targetSnapshot?.analysis.declarations[
          resolution.target.declarationIndex
        ]
      if (
        !targetSnapshot
        || !targetDeclaration
        || targetDeclaration.kind !== 'namespace'
      ) {
        return undefined
      }
      const path = namespacePathForDeclaration(
        targetSnapshot,
        resolution.target.declarationIndex,
      )
      return path
        ? resolveNamespacePathCross(
            { uri: resolution.target.uri, path },
            segments.slice(1),
          )
        : undefined
    }
    if (declaration.kind === 'namespace') {
      const path = namespacePathForDeclaration(snapshot, index)
      return path
        ? resolveNamespacePathCross(
            { uri: snapshot.document.uri, path },
            segments.slice(1),
            { snapshot, offset },
          )
        : undefined
    }
    return undefined
  }

  function stdPreludeDeclaration(name: string): DeclarationTarget | undefined {
    if (!usesStdMemberDeclarations(name)) {
      return undefined
    }
    const uri = stdDefinitions.resolveModuleUri('std')
    const resolved = uri ? lookupExport(uri, name, new Set()).target : undefined
    return resolved?.kind === 'declaration' && isStdPreludeClass(resolved)
      ? resolved
      : undefined
  }

  function isStdPreludeClass(target: { uri: string, declaration?: Declaration } | undefined): boolean {
    return target?.declaration?.kind === 'class'
      && usesStdMemberDeclarations(target.declaration.name)
      && target.uri === stdDefinitions.resolveModuleUri('std')
  }

  function preludeCompletions(prefix: string): Completion[] {
    return STD_PRELUDE
      .filter(name => name.startsWith(prefix))
      .map(name => ({
        label: name,
        kind: CompletionItemKind.Class,
        detail: `class ${name}`,
      }))
  }

  function resolveNamespaceRelativeDeclaration(
    snapshot: OpenDocument,
    segments: string[],
    offset: number,
  ): { snapshot: OpenDocument, index: number } | undefined {
    const first = segments[0]
    if (!first) {
      return undefined
    }
    for (const namespace of enclosingNamespacePaths(snapshot, offset)) {
      const member = namespaceMemberInSnapshot(snapshot, namespace, first)
      if (!member) {
        continue
      }
      if (segments.length === 1) {
        return {
          snapshot,
          index: member.declarationIndex,
        }
      }
      if (member.declaration.kind !== 'namespace') {
        continue
      }
      const path = namespacePathForDeclaration(
        snapshot,
        member.declarationIndex,
      )
      if (!path) {
        continue
      }
      const resolved = resolveNamespacePathCross(
        { uri: snapshot.document.uri, path },
        segments.slice(1),
        { snapshot, offset },
      )
      if (resolved) {
        return resolved
      }
    }
    return undefined
  }

  function resolveNamespacePathCross(
    namespace: { uri: string, path: string },
    segments: string[],
    access?: { snapshot: OpenDocument, offset: number },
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
        const canAccessPrivate
          = access?.snapshot.document.uri === snapshot.document.uri
            && isInsideNamespace(snapshot, current.path, access.offset)
        if (
          !member
          || (!member.exported && !canAccessPrivate)
        ) {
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
  ): {
    declaration: Declaration
    declarationIndex: number
    exported: boolean
  } | undefined {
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
      ? {
          declaration,
          declarationIndex: member.declarationIndex,
          exported: member.exported,
        }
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

  function enclosingNamespacePaths(
    snapshot: OpenDocument,
    offset: number,
  ): string[] {
    const paths = snapshot.analysis.declarations
      .map((declaration, index) => ({ declaration, index }))
      .filter(
        ({ declaration }) =>
          declaration.kind === 'namespace'
          && spanContains(declaration.fullSpan, offset),
      )
      .sort(
        (left, right) =>
          spanLengthOf(left.declaration.fullSpan)
          - spanLengthOf(right.declaration.fullSpan),
      )
      .flatMap(({ index }) => {
        const path = namespacePathForDeclaration(snapshot, index)
        return path ? [path] : []
      })
    return paths.filter((path, index) => paths.indexOf(path) === index)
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
  ): { document: TextDocument, declaration: Declaration, detail: string, isStdPreludeClass: boolean } | undefined {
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
    if (!document) {
      return undefined
    }
    const detail = isStdPrimitiveMember(declaration.uri, declaration.declaration)
      ? memberDeclarationSignature(document.document, declaration.declaration)
      : declaration.declaration.detail
    return {
      document: document.document,
      declaration: declaration.declaration,
      detail,
      isStdPreludeClass: isStdPreludeClass(occurrence?.logical),
    }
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
    const trailing = trailingCallContextAt(source, offset)
    const call = trailing && offset === trailing.open + 1
      ? trailing
      : callContextAt(source, offset) ?? trailing
    if (!call) {
      return undefined
    }
    if (
      call.isTrailingClosure
      && !call.receiver
      && isTypeDeclarationAtName(
        snapshot.analysis,
        call.name,
        offset,
      )
    ) {
      return undefined
    }
    const plan = signaturePlan(snapshot, call, offset)
    if (!plan) {
      return undefined
    }
    const fallback = fallbackSignatureHelp(plan, call)
    if (fallback) {
      return fallback
    }
    if (quoteScopeAt(snapshot.analysis, offset)) {
      return undefined
    }
    return syntheticSignatureHelp(plan, call)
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
    const declarationScope = declaration.quoteScope ?? undefined
    if (declaration.kind === 'class') {
      const name = qualifiedDeclarationName(declaration)
      return {
        snapshot,
        expression: `new ${name}`,
        declarations: snapshot.analysis.declarations.filter(
          candidate =>
            candidate.kind === 'constructor'
            && candidate.container === declaration.name
            && sameOptionalSpan(candidate.quoteScope, declarationScope),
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
            && sameOptionalSpan(candidate.quoteScope, declarationScope)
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
            && candidate.container === declaration.name
            && sameOptionalSpan(candidate.quoteScope, declarationScope),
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
            && candidate.container === declaration.container
            && sameOptionalSpan(candidate.quoteScope, declarationScope),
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
    const synthetic = `${source}\n${expression}(${call.argumentsText})`
    const help = nativeSignatureHelp(synthetic, synthetic.length - 1)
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
      snapshot,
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

  function hierarchyItem(target: DeclarationTarget): CallHierarchyItem {
    const { document } = target.snapshot
    const { declaration, uri } = target
    return {
      name: declaration.name,
      kind: declaration.lspKind as SymbolKind,
      detail: declaration.detail,
      uri,
      range: spanRange(document, declaration.fullSpan),
      selectionRange: spanRange(document, declaration.span),
      data: {
        uri,
        declarationIndex: target.declarationIndex,
        spanStart: declaration.fullSpan.start,
        spanEnd: declaration.fullSpan.end,
        name: declaration.name,
      },
    }
  }

  function hierarchyTarget(item: CallHierarchyItem): DeclarationTarget | undefined {
    const data = asObject(item.data)
    if (!data || data.uri !== item.uri) {
      return undefined
    }
    const snapshot = documentForUri(item.uri)
    if (!snapshot) {
      return undefined
    }
    const matches = (declaration?: Declaration) => declaration
      && declaration.fullSpan.start === data.spanStart
      && declaration.fullSpan.end === data.spanEnd
      && declaration.name === data.name
    const declarations = snapshot.analysis.declarations
    const index = typeof data.declarationIndex === 'number' && matches(declarations[data.declarationIndex])
      ? data.declarationIndex
      : declarations.findIndex(declaration => Boolean(matches(declaration)))
    return declarationTarget(snapshot, index)
  }

  function hierarchySymbol(snapshot: OpenDocument, word: Word): DeclarationTarget | undefined {
    const logical = occurrenceForWord(snapshot, word)?.logical
    return logical?.kind === 'declaration' ? logical : undefined
  }

  function callTarget(snapshot: OpenDocument, word: Word, call: InlayCallSite): DeclarationTarget | undefined {
    let target = hierarchySymbol(snapshot, word)
    if (!target && (!word.member || word.receiver)) {
      const callee = word.receiver ? `${word.receiver}.${word.text}` : word.text
      const resolved = resolveCallableDeclaration(snapshot, callee, word.span.start)
      if (resolved) {
        target = declarationTarget(resolved.snapshot, resolved.snapshot.analysis.declarations.indexOf(resolved.declaration))
      }
    }
    if (target?.declaration.kind === 'class' && call.isNew) {
      const owner = target.declaration
      const classSnapshot = target.snapshot
      const index = classSnapshot.analysis.declarations.findIndex(member =>
        member.kind === 'constructor' && member.containerSpan && sameSpan(member.containerSpan, owner.fullSpan),
      )
      return declarationTarget(classSnapshot, index)
    }
    return target && hierarchyKind(target.declaration) === 'call' ? target : undefined
  }

  function hierarchyTargetAt(params: TextDocumentPositionParams, kind: 'call' | 'type'): DeclarationTarget | undefined {
    const snapshot = documentForUri(params.textDocument.uri)
    if (!snapshot) {
      return undefined
    }
    const word = wordAt(snapshot.analysis, snapshot.document.offsetAt(params.position))
    if (!word) {
      return undefined
    }
    if (kind === 'call') {
      const call = callSitesIn(snapshot.document.getText(), snapshot.analysis).find(call => sameSpan(word.span, call.callee))
      if (call) {
        return callTarget(snapshot, word, call)
      }
    }
    const target = hierarchySymbol(snapshot, word)
    return target && hierarchyKind(target.declaration) === kind ? target : undefined
  }

  function prepareHierarchy(params: TextDocumentPositionParams, kind: 'call' | 'type'): CallHierarchyItem[] {
    const target = hierarchyTargetAt(params, kind)
    return target ? [hierarchyItem(target)] : []
  }

  function* workspaceSnapshots(): Generator<OpenDocument> {
    const pending = new Set(documents.all().map(document => document.uri))
    for (const uri of workspaceFiles ??= [...workspaceSourceUris(workspaceRoots)]) {
      pending.add(uri)
    }
    for (const uri of pending) {
      const snapshot = documentForUri(uri)
      if (!snapshot) {
        continue
      }
      yield snapshot
      for (const reference of moduleReferencesForAnalysis(snapshot.analysis)) {
        const dependency = resolveDocumentUri(uri, reference.source)
        if (dependency) {
          pending.add(dependency)
        }
      }
    }
  }

  function relatedCalls(item: CallHierarchyItem, direction: 'incoming' | 'outgoing') {
    const target = hierarchyTarget(item)
    if (!target || hierarchyKind(target.declaration) !== 'call') {
      return []
    }
    const groups = new Map<string, { target: DeclarationTarget, ranges: Range[] }>()
    const snapshots = direction === 'incoming' ? workspaceSnapshots() : [target.snapshot]
    for (const snapshot of snapshots) {
      const { document, analysis } = snapshot
      const callers = analysis.declarations
        .map((declaration, index) => ({ declaration, index }))
        .filter(({ declaration }) => hierarchyKind(declaration) === 'call')
        .sort((left, right) => spanLengthOf(left.declaration.fullSpan) - spanLengthOf(right.declaration.fullSpan))
      for (const call of callSitesIn(document.getText(), analysis)) {
        const caller = callers.find(({ declaration }) => spanContains(declaration.fullSpan, call.callee.start))
        if (!caller || (direction === 'outgoing' && caller.index !== target.declarationIndex)) {
          continue
        }
        const word = wordAt(analysis, call.callee.start)
        const callee = word && sameSpan(word.span, call.callee) && callTarget(snapshot, word, call)
        if (!callee || (direction === 'incoming' && callee.key !== target.key)) {
          continue
        }
        const related = direction === 'incoming' ? declarationTarget(snapshot, caller.index)! : callee
        const group = groups.get(related.key) ?? { target: related, ranges: [] }
        group.ranges.push(spanRange(document, call.span))
        groups.set(related.key, group)
      }
    }
    return [...groups.values()]
      .sort((left, right) => compareHierarchyTargets(left.target, right.target))
      .map(({ target, ranges }) => ({
        target: hierarchyItem(target),
        fromRanges: ranges.sort((left, right) => comparePositions(left.start, right.start) || comparePositions(left.end, right.end)),
      }))
  }

  function directBases(snapshot: OpenDocument, declaration: Declaration): DeclarationTarget[] {
    return baseTypesForDeclaration(snapshot, declaration, true)
      .flatMap((base) => {
        const reference = parseTypeReference(base)
        return reference ? resolveBase(reference) : []
      })

    function resolveBase(reference: ParsedTypeReference): DeclarationTarget[] {
      if (reference.name === '&' || reference.name === '|') {
        return reference.arguments.flatMap(resolveBase)
      }
      const resolved = resolveTypeDeclarationCross(snapshot, reference.name, declaration.span.start)
      const type = resolved && typeTargetForIndex(resolved.snapshot.document.uri, resolved.index)
      if (!type) {
        return []
      }
      const baseSnapshot = documentForUri(type.uri)
      const target = baseSnapshot && declarationTarget(baseSnapshot, type.declarationIndex)
      return target && target.declaration !== declaration && hierarchyKind(target.declaration) === 'type' ? [target] : []
    }
  }

  function directSubtypes(target: DeclarationTarget): DeclarationTarget[] {
    const subtypes: DeclarationTarget[] = []
    for (const snapshot of workspaceSnapshots()) {
      for (const [index, declaration] of snapshot.analysis.declarations.entries()) {
        if (declaration === target.declaration || hierarchyKind(declaration) !== 'type') {
          continue
        }
        if (directBases(snapshot, declaration).some(base => base.key === target.key)) {
          subtypes.push(declarationTarget(snapshot, index)!)
        }
      }
    }
    return subtypes.sort(compareHierarchyTargets)
  }

  function implementations(params: TextDocumentPositionParams): Location[] {
    const type = hierarchyTargetAt(params, 'type')
    if (!type) {
      return []
    }
    return directSubtypes(type).map(target => ({
      uri: target.uri,
      range: spanRange(target.snapshot.document, target.declaration.span),
    }))
  }

  function relatedTypes(item: CallHierarchyItem, direction: 'super' | 'sub'): CallHierarchyItem[] {
    const target = hierarchyTarget(item)
    if (!target || hierarchyKind(target.declaration) !== 'type') {
      return []
    }
    if (direction === 'sub') {
      return directSubtypes(target).map(hierarchyItem)
    }
    const bases = directBases(target.snapshot, target.declaration)
    const unique = new Map(bases.map(base => [base.key, base]))
    return [...unique.values()].sort(compareHierarchyTargets).map(hierarchyItem)
  }

  function withSnapshot<Args extends unknown[], Result>(lookup: (snapshot: OpenDocument, ...args: Args) => Result) {
    return (snapshot: OpenDocument, ...args: Args): Result => {
      const previous = requestSnapshot
      requestSnapshot = snapshot
      try {
        return lookup(snapshot, ...args)
      }
      finally {
        requestSnapshot = previous
      }
    }
  }

  return {
    prepareHierarchy,
    locationFromStdTarget,
    moduleExportNames,
    sourceForUri,
    * workspaceSources(prefix: string): Generator<[string, string]> {
      workspaceFiles ??= [...workspaceSourceUris(workspaceRoots)]
      for (const uri of new Set([...documents.all().map(document => document.uri), ...workspaceFiles])) {
        const text = sourceForUri(uri)
        if (text?.includes('export') && (text.includes(prefix) || text.includes('*'))) {
          yield [uri, text]
        }
      }
    },
    implementations,
    workspaceSnapshots,
    clearWorkspaceFiles() {
      workspaceFiles = undefined
      diskSources.clear()
    },
    relatedCalls,
    relatedTypes,
    documentForUri,
    stdDefinitionAt,
    resolveModuleUri: resolveDocumentUri,
    moduleImportCodeActions,
    referencesAt,
    memberCompletions: withSnapshot(memberCompletions),
    preludeCompletions,
    definitionAt: withSnapshot(definitionAt),
    declarationAt: withSnapshot(declarationAt),
    signatureHelp,
    clearOccurrenceCache,
    namespaceMemberAt,
    crossFileSemanticTokenType,
    typeDefinitionAt,
    namespaceMemberHighlightsAt,
    prepareRenameAt,
    renameAt,
  }
}

function hoverForDeclaration(
  document: TextDocument,
  word: Word,
  declaration: Declaration,
  detail = declaration.detail,
): Hover {
  return {
    contents: {
      kind: MarkupKind.Markdown,
      value: `${declaration.kind} \`${declaration.name}\`\n\n\`\`\`tsp\n${detail}\n\`\`\``,
    },
    range: spanRange(document, word.span),
  }
}

type StdSymbolPosition = 'value' | 'type' | 'declaration'

const STD_VALUE_DECLARATION_KINDS = [
  'namespace',
  'function',
  'class',
  'enum',
  'macro',
  'annotation',
  'const',
  'let',
  'var',
] as const
const STD_TYPE_DECLARATION_KINDS = [
  'interface',
  'class',
  'enum',
  'type',
  'namespace',
] as const

function stdDeclarationKindsForPosition(
  position: StdSymbolPosition,
): readonly string[] {
  return position === 'value'
    ? STD_VALUE_DECLARATION_KINDS
    : STD_TYPE_DECLARATION_KINDS
}

function stdSymbolPositionAt(
  document: TextDocument,
  analysis: AnalyzeResult,
  word: Word,
): StdSymbolPosition {
  const text = document.getText()
  const named = namedSpecifierSourceAt(text, word.span.start)
  if (named && isStdSpecifier(named.specifier)) {
    return 'declaration'
  }
  return isTypePosition(analysis, text, word.span.start) ? 'type' : 'value'
}

function isTypePosition(analysis: AnalyzeResult, source: string, offset: number): boolean {
  const before = source.slice(0, offset)
  if (/\b(?:new|instanceof|class\s+[\w$]+(?:\s*<[^>{}]*>)?\s+extends)\s*$/u.test(before)) {
    return false
  }
  const diagnostic = analysis.diagnostics.find(issue => issue.span.start === offset && (issue.code === 'unknown-type' || issue.message.startsWith('cannot find name `')))
  if (diagnostic) {
    return diagnostic.code === 'unknown-type'
  }
  return /(?:[:<]|\b(?:implements|extends|as)|\btype\s+[\w$]+(?:\s*<[^>{}]*>)?\s*=|\bimplements\s[\w$.<>,\s]+,)\s*$/u.test(before)
}

function relativeModuleCompletions(uri: string, prefix: string, openUris: string[]): Completion[] {
  const currentFile = fileUriPath(uri)
  if (!currentFile || !/^\.{1,2}(?:\/|$)/u.test(prefix)) {
    return []
  }
  const parent = prefix.includes('/') ? prefix.slice(0, prefix.lastIndexOf('/') + 1) : `${prefix}/`
  const directory = path.resolve(path.dirname(currentFile), parent)
  const entries = new Map<string, Completion>()
  function add(name: string, folder: boolean) {
    if ((!folder && (!name.endsWith('.tsp') || path.join(directory, name) === currentFile)) || name.startsWith('.')) {
      return
    }
    const label = parent + (folder ? `${name}/` : name.replace(/(?:\.d)?\.tsp$/u, ''))
    if (label.startsWith(prefix)) {
      entries.set(label, { label, kind: folder ? CompletionItemKind.Folder : CompletionItemKind.File, detail: name })
    }
  }
  try {
    for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
      if (entry.isFile() || entry.isDirectory()) {
        add(entry.name, entry.isDirectory())
      }
    }
  }
  catch {}
  for (const open of openUris) {
    const file = fileUriPath(open)
    if (file) {
      const relative = path.relative(directory, file).split(path.sep)
      if (relative[0] && relative[0] !== '..' && !path.isAbsolute(relative[0])) {
        add(relative[0], relative.length > 1)
      }
    }
  }
  return [...entries.values()].sort((left, right) => compareText(left.label, right.label))
}

function* workspaceSourceUris(roots: ReadonlySet<string>): Generator<string> {
  const directories = new Set<string>()
  for (const uri of roots) {
    const directory = fileUriPath(uri)
    if (directory) {
      directories.add(directory)
    }
  }
  for (const directory of directories) {
    let entries: fs.Dirent[]
    try {
      entries = fs.readdirSync(directory, { withFileTypes: true })
    }
    catch {
      continue
    }
    for (const entry of entries) {
      const file = path.join(directory, entry.name)
      if (entry.isDirectory() && !['node_modules', 'target', 'dist', 'server', '.git'].includes(entry.name)) {
        directories.add(file)
      }
      else if (entry.isFile() && entry.name.endsWith('.tsp')) {
        yield url.pathToFileURL(file).href
      }
    }
  }
}

function hierarchyKind(declaration: Declaration): 'call' | 'type' | undefined {
  switch (declaration.kind) {
    case 'function':
    case 'method':
    case 'constructor':
      return 'call'
    case 'class':
    case 'interface':
      return 'type'
  }
}

function compareHierarchyTargets(left: DeclarationTarget, right: DeclarationTarget): number {
  return compareText(left.uri, right.uri) || left.declarationIndex - right.declarationIndex
}

function sameSpan(left: SourceSpan, right: SourceSpan): boolean {
  return left.start === right.start && left.end === right.end
}

function sameOptionalSpan(
  left: SourceSpan | null | undefined,
  right: SourceSpan | null | undefined,
): boolean {
  if (!left || !right) {
    return !left && !right
  }
  return sameSpan(left, right)
}

function memberDeclarationSignature(document: TextDocument, declaration: Declaration): string {
  return document.getText()
    .slice(declaration.fullSpan.start, declaration.fullSpan.end)
    .trim()
    .replace(/\s*;$/u, '')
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

function trailingCallContextAt(
  source: string,
  offset: number,
): CallContext | undefined {
  const tokens = codeActionTokens(source)
  const braces = matchingTokenPairs(tokens, '{', '}')
  let braceIndex: number | undefined
  for (const [index, token] of tokens.entries()) {
    const closeIndex = braces.get(index)
    const close = closeIndex === undefined
      ? undefined
      : tokens[closeIndex]
    if (
      token.text !== '{'
      || token.start >= offset
      || close === undefined
      || close.end < offset
    ) {
      continue
    }
    if (
      braceIndex === undefined
      || token.start > tokens[braceIndex]!.start
    ) {
      braceIndex = index
    }
  }
  if (braceIndex === undefined) {
    return undefined
  }
  let end = tokens[braceIndex]!.start
  while (end > 0 && /\s/u.test(source[end - 1]!)) {
    end -= 1
  }
  let start = end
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
  let raw = source.slice(start, end).trim()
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
  return {
    open: tokens[braceIndex]!.start,
    name,
    receiver: receiver || undefined,
    isConstructor,
    argumentsText: '',
    activeParameter: 0,
    isTrailingClosure: true,
  }
}

function isTypeDeclarationAtName(
  analysis: AnalyzeResult,
  name: string,
  offset: number,
): boolean {
  const index = resolveName(analysis, name, offset, false)
  const declaration = index === undefined
    ? undefined
    : analysis.declarations[index]
  return declaration ? isTypeDeclaration(declaration) : false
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

interface InlayCallArgument {
  span: SourceSpan
  index: number
  isSpread: boolean
}

interface InlayCallSite {
  callee: SourceSpan
  span: SourceSpan
  isNew: boolean
  open?: number
  close?: number
  name: string
  arguments: InlayCallArgument[]
  trailingClosure?: SourceSpan
}

const TRAILING_CALL_TYPE_PREFIXES = new Set([
  ':',
  'as',
  'annotation',
  'class',
  'const',
  'enum',
  'extends',
  'function',
  'implements',
  'interface',
  'let',
  'macro',
  'namespace',
  'type',
  'var',
])

const NON_CALL_KEYWORDS = new Set([
  'annotation',
  'case',
  'catch',
  'class',
  'constructor',
  'continue',
  'declare',
  'delete',
  'do',
  'else',
  'enum',
  'export',
  'finally',
  'for',
  'function',
  'if',
  'import',
  'interface',
  'macro',
  'match',
  'namespace',
  'new',
  'return',
  'super',
  'switch',
  'throw',
  'try',
  'type',
  'typeof',
  'void',
  'while',
  'with',
  'yield',
])

function callSitesIn(
  source: string,
  analysis: AnalyzeResult,
): InlayCallSite[] {
  const tokens = codeActionTokens(source)
  const parens = matchingTokenPairs(tokens, '(', ')')
  const typeArgumentStarts = new Map(
    [...matchingTokenPairs(tokens, '<', '>')].map(([open, close]) => [close, open]),
  )
  const braces = matchingTokenPairs(tokens, '{', '}')
  const declarationNames = new Set(
    analysis.declarations
      .filter(
        declaration =>
          declaration.kind === 'function'
          || declaration.kind === 'method'
          || declaration.kind === 'constructor'
          || declaration.kind === 'annotation'
          || declaration.kind === 'macro',
      )
      .map(declaration => tokenSpanKey(declaration.span.start, declaration.span.end)),
  )
  const allDeclarationNames = new Set(
    analysis.declarations.map(
      declaration =>
        tokenSpanKey(declaration.span.start, declaration.span.end),
    ),
  )
  const trailingStarts = new Set<number>()
  const result: InlayCallSite[] = []

  for (const [index, token] of tokens.entries()) {
    if (token.text !== '(') {
      continue
    }
    const calleeIndex = (typeArgumentStarts.get(index - 1) ?? index) - 1
    if (!isCallParen(tokens, calleeIndex + 1, declarationNames)) {
      continue
    }
    const closeIndex = parens.get(index)
    if (closeIndex === undefined) {
      continue
    }
    const arguments_ = callArguments(
      tokens,
      index,
      closeIndex,
      source,
    )
    const trailing = trailingClosureAfter(
      tokens,
      closeIndex,
      braces,
    )
    if (trailing) {
      trailingStarts.add(trailing.start)
      arguments_.push({
        span: trailing,
        index: arguments_.length,
        isSpread: false,
      })
    }
    const callee = tokens[calleeIndex]!
    result.push({
      callee,
      ...callExtent(calleeIndex, trailing?.end ?? tokens[closeIndex]!.end),
      open: token.start,
      close: tokens[closeIndex]!.start,
      name: callee.text,
      arguments: arguments_,
      trailingClosure: trailing,
    })
  }

  for (const [index, token] of tokens.entries()) {
    if (
      !token.identifier
      || NON_CALL_KEYWORDS.has(token.text)
      || tokens[index + 1]?.text !== '{'
      || trailingStarts.has(token.start)
      || !braces.has(index + 1)
      || allDeclarationNames.has(tokenSpanKey(token.start, token.end))
      || TRAILING_CALL_TYPE_PREFIXES.has(tokens[index - 1]?.text ?? '')
      || isAnnotationCallee(tokens, index + 1)
    ) {
      continue
    }
    const closeIndex = braces.get(index + 1)!
    const trailing = {
      start: tokens[index + 1]!.start,
      end: tokens[closeIndex]!.end,
    }
    result.push({
      callee: token,
      ...callExtent(index, trailing.end),
      name: token.text,
      arguments: [{
        span: trailing,
        index: 0,
        isSpread: false,
      }],
      trailingClosure: trailing,
    })
  }

  return result

  function callExtent(calleeIndex: number, end: number) {
    let start = calleeIndex
    while (tokens[start - 1]?.text === '.') {
      const receiver = start - (tokens[start - 2]?.text === '?' ? 3 : 2)
      if (!tokens[receiver]?.identifier) {
        break
      }
      start = receiver
    }
    const isNew = tokens[start - 1]?.text === 'new'
    return { isNew, span: { start: tokens[isNew ? start - 1 : start]!.start, end } }
  }
}

interface InlayCallSiteIndex {
  calls: InlayCallSite[]
  order: number[]
  prefixMaxEnd: number[]
}

const inlayCallSiteIndexes = new WeakMap<AnalyzeResult, InlayCallSiteIndex>()

function callSitesInRange(
  source: string,
  analysis: AnalyzeResult,
  start: number,
  end: number,
): InlayCallSite[] {
  let index = inlayCallSiteIndexes.get(analysis)
  if (!index) {
    const calls = callSitesIn(source, analysis)
    const order = [...calls.keys()].sort(
      (left, right) =>
        calls[left]!.span.start - calls[right]!.span.start
        || calls[left]!.span.end - calls[right]!.span.end,
    )
    const prefixMaxEnd = Array.from<number>({ length: order.length }).fill(0)
    let maxEnd = 0
    for (let position = 0; position < order.length; position += 1) {
      const callEnd = calls[order[position]!]!.span.end
      if (callEnd > maxEnd) {
        maxEnd = callEnd
      }
      prefixMaxEnd[position] = maxEnd
    }
    index = { calls, order, prefixMaxEnd }
    inlayCallSiteIndexes.set(analysis, index)
  }
  const { calls, order, prefixMaxEnd } = index
  let low = 0
  let high = order.length - 1
  let rightmost = -1
  while (low <= high) {
    const middle = (low + high) >> 1
    if (calls[order[middle]!]!.span.start <= end) {
      rightmost = middle
      low = middle + 1
    }
    else {
      high = middle - 1
    }
  }
  if (rightmost < 0) {
    return []
  }
  const result: InlayCallSite[] = []
  for (
    let cursor = rightmost;
    cursor >= 0 && prefixMaxEnd[cursor]! >= start;
    cursor -= 1
  ) {
    const call = calls[order[cursor]!]!
    if (call.span.end >= start && call.span.start <= end) {
      result.push(call)
    }
  }
  return result.sort((left, right) => left.span.start - right.span.start)
}

function isCallParen(
  tokens: CodeActionToken[],
  index: number,
  declarationNames: Set<string>,
): boolean {
  const previous = tokens[index - 1]
  if (
    !previous?.identifier
    || NON_CALL_KEYWORDS.has(previous.text)
    || declarationNames.has(tokenSpanKey(previous.start, previous.end))
    || isAnnotationCallee(tokens, index)
  ) {
    return false
  }
  return true
}

function isAnnotationCallee(
  tokens: CodeActionToken[],
  parenIndex: number,
): boolean {
  let index = parenIndex - 2
  while (
    tokens[index]?.text === '.'
    && tokens[index - 1]?.identifier
  ) {
    index -= 2
  }
  return tokens[index]?.text === '@'
}

function callArguments(
  tokens: CodeActionToken[],
  openIndex: number,
  closeIndex: number,
  source: string,
): InlayCallArgument[] {
  const result: InlayCallArgument[] = []
  let depth = 0
  let startIndex = openIndex + 1
  const flush = (endIndex: number): void => {
    if (startIndex >= endIndex) {
      return
    }
    const first = tokens[startIndex]
    const last = tokens[endIndex - 1]
    if (!first || !last) {
      return
    }
    const span = { start: first.start, end: last.end }
    result.push({
      span,
      index: result.length,
      isSpread: /^\s*\.\.\./u.test(source.slice(span.start, span.end)),
    })
  }
  for (let index = openIndex + 1; index < closeIndex; index += 1) {
    const text = tokens[index]!.text
    if (text === '(' || text === '[' || text === '{') {
      depth += 1
    }
    else if (text === ')' || text === ']' || text === '}') {
      depth = Math.max(0, depth - 1)
    }
    else if (text === ',' && depth === 0) {
      flush(index)
      startIndex = index + 1
    }
  }
  flush(closeIndex)
  return result
}

function trailingClosureAfter(
  tokens: CodeActionToken[],
  closeIndex: number,
  braces: Map<number, number>,
): SourceSpan | undefined {
  const next = tokens[closeIndex + 1]
  if (next?.text !== '{' || !braces.has(closeIndex + 1)) {
    return undefined
  }
  return {
    start: next.start,
    end: tokens[braces.get(closeIndex + 1)!]!.end,
  }
}

function tokenSpanKey(start: number, end: number): string {
  return `${start}:${end}`
}

function signatureArgumentName(
  signature: NativeSignatureHelp['signatures'][number],
  index: number,
): string | undefined {
  const last = signature.parameters.at(-1)
  const parameter = signature.parameters[index]
    ?? (last?.isRest ? last : undefined)
  if (!parameter) {
    return undefined
  }
  let label = parameter.label.trim()
  while (true) {
    const prefix = [
      'public ',
      'private ',
      'protected ',
      'readonly ',
    ].find(candidate => label.startsWith(candidate))
    if (!prefix) {
      break
    }
    label = label.slice(prefix.length).trimStart()
  }
  label = label.replace(/^\.\.\./u, '').trimStart()
  const colon = label.indexOf(':')
  if (colon < 0) {
    return undefined
  }
  const name = label
    .slice(0, colon)
    .trim()
    .replace(/\?$/u, '')
    .trim()
  return isIdentifier(name) ? name : undefined
}

function argumentHasExplicitName(
  source: string,
  offset: number,
): boolean {
  const rest = source.slice(offset).trimStart()
  const match = /^[$_\p{ID_Start}][$\u200C\u200D\p{ID_Continue}]*\s*:/u.exec(
    rest,
  )
  return match !== null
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

function workspaceSymbolIdentity(uri: string, span: SourceSpan): string {
  const filePath = fileUriPath(uri)
  return `${
    filePath ? normalizeProjectPath(filePath) : uri
  }:${span.start}:${span.end}`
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
      `${pathname}.d.tsp`,
      path.join(pathname, 'index.tsp'),
      path.join(pathname, 'index.d.tsp'),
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
  for (const candidateUri of relativeModuleCandidates(fromUri, specifier)) {
    if (isAvailable?.(candidateUri)) {
      return candidateUri
    }
    try {
      if (fs.statSync(url.fileURLToPath(candidateUri)).isFile()) {
        return candidateUri
      }
    }
    catch {
      // Continue with the next extension candidate.
    }
  }
  return undefined
}

interface CodeActionToken {
  text: string
  start: number
  end: number
  identifier: boolean
}

interface CodeActionBracePair {
  open: number
  close: number
  tokenIndex: number
}

const CODE_ACTION_CONTROL_KEYWORDS = new Set([
  'catch',
  'for',
  'if',
  'match',
  'switch',
  'while',
  'with',
])

const CODE_ACTION_HEADER_BOUNDARIES = new Set([
  '(',
  ',',
  ';',
  '=',
  '{',
  '}',
])

function usingAwaitCodeActions(
  document: TextDocument,
  analysis: AnalyzeResult,
  diagnostics: LspDiagnostic[],
): CodeAction[] {
  const source = document.getText()
  const tokens = codeActionTokens(source)
  const braces = codeActionBraces(tokens)
  const declaredScopes = declaredAwaitScopes(
    source,
    braces,
    analysis,
  )
  const seen = new Set<number>()
  const actions: CodeAction[] = []
  for (const diagnostic of diagnostics) {
    if (
      diagnostic.code !== 'using-resource-type'
      || typeof diagnostic.message !== 'string'
      || !diagnostic.message.includes(
        'only supports an asynchronous `dispose()` result',
      )
    ) {
      continue
    }
    const offset = document.offsetAt(diagnostic.range.start)
    const using = usingKeywordBefore(tokens, offset)
    if (
      using === undefined
      || tokens[using - 1]?.text === 'await'
      || !awaitAllowedAt(tokens, braces, declaredScopes, offset)
    ) {
      continue
    }
    const keywordStart = tokens[using]!.start
    if (seen.has(keywordStart)) {
      continue
    }
    seen.add(keywordStart)
    actions.push({
      title: 'Change to `await using`',
      kind: CodeActionKind.QuickFix,
      diagnostics: [diagnostic],
      isPreferred: true,
      edit: {
        changes: {
          [document.uri]: [
            TextEdit.insert(document.positionAt(keywordStart), 'await '),
          ],
        },
      },
    })
  }
  return actions
}

interface TextQuickFix {
  title: string
  span: SourceSpan
  newText: string
}

function overrideMemberCodeActions(
  document: TextDocument,
  analysis: AnalyzeResult,
  diagnostics: LspDiagnostic[],
): CodeAction[] {
  const source = document.getText()
  const tokens = codeActionTokens(source)
  const seen = new Set<number>()
  const actions: CodeAction[] = []
  for (const diagnostic of diagnostics) {
    if (diagnostic.code !== 'override-member-not-found') {
      continue
    }
    const offset = document.offsetAt(diagnostic.range.start)
    const member = containingMemberDeclaration(analysis, offset)
    const tokenIndex = findOverrideToken(
      tokens,
      source,
      offset,
      member,
    )
    if (tokenIndex === undefined) {
      continue
    }
    const token = tokens[tokenIndex]!
    if (
      token.text !== 'override'
      || tokens[tokenIndex - 1]?.text === '@'
      || seen.has(token.start)
    ) {
      continue
    }
    let end = token.end
    while (source[end] === ' ' || source[end] === '\t') {
      end += 1
    }
    if (source.startsWith('\r\n', end)) {
      end += 2
      while (source[end] === ' ' || source[end] === '\t') {
        end += 1
      }
    }
    else if (source[end] === '\n') {
      end += 1
      while (source[end] === ' ' || source[end] === '\t') {
        end += 1
      }
    }
    seen.add(token.start)
    actions.push(quickFixAction(document, diagnostic, {
      title: 'Remove `override` modifier',
      span: { start: token.start, end },
      newText: '',
    }))
  }
  return actions
}

function containingMemberDeclaration(
  analysis: AnalyzeResult,
  offset: number,
): Declaration | undefined {
  return analysis.declarations
    .filter(
      declaration =>
        declaration.member
        && declaration.fullSpan.start <= offset
        && offset < declaration.fullSpan.end,
    )
    .sort(
      (left, right) =>
        spanLengthOf(left.fullSpan) - spanLengthOf(right.fullSpan),
    )[0]
}

function findOverrideToken(
  tokens: CodeActionToken[],
  source: string,
  offset: number,
  declaration: Declaration | undefined,
): number | undefined {
  const candidates = tokens
    .map((token, index) => ({ token, index }))
    .filter(
      ({ token }) =>
        token.text === 'override'
        && !isOverrideAnnotationName(source, token.start)
        && (
          declaration === undefined
          || (
            declaration.fullSpan.start <= token.start
            && token.end <= declaration.fullSpan.end
          )
        ),
    )
  const containing = candidates.find(
    ({ token }) => token.start <= offset && offset < token.end,
  )
  if (containing) {
    return containing.index
  }
  return candidates.sort(
    (left, right) =>
      Math.abs(left.token.start - offset)
      - Math.abs(right.token.start - offset),
  )[0]?.index
}

function isOverrideAnnotationName(source: string, offset: number): boolean {
  return /@\s*$/u.test(source.slice(0, offset))
}

function nonExhaustiveMatchCodeActions(
  document: TextDocument,
  diagnostics: LspDiagnostic[],
): CodeAction[] {
  const source = document.getText()
  const tokens = codeActionTokens(source)
  const matches = matchExpressionsIn(tokens)
  const seen = new Set<string>()
  const actions: CodeAction[] = []
  for (const diagnostic of diagnostics) {
    if (diagnostic.code !== 'non-exhaustive-match') {
      continue
    }
    const offset = document.offsetAt(diagnostic.range.start)
    const match = matches
      .filter(
        candidate =>
          candidate.start <= offset && offset <= candidate.end,
      )
      .sort(
        (left, right) =>
          (left.end - left.start) - (right.end - right.start),
      )[0]
    if (!match) {
      continue
    }
    const patterns = missingMatchPatterns(
      typeof diagnostic.message === 'string'
        ? diagnostic.message
        : '',
    )
    if (patterns.length === 0) {
      continue
    }
    const fix = matchArmInsertion(source, tokens, match, patterns)
    if (!fix) {
      continue
    }
    const key = `${fix.span.start}:${fix.newText}`
    if (seen.has(key)) {
      continue
    }
    seen.add(key)
    actions.push(quickFixAction(document, diagnostic, fix))
  }
  return actions
}

interface MatchExpressionScan {
  start: number
  end: number
  openBrace: number
  closeBrace: number
}

function matchExpressionsIn(
  tokens: CodeActionToken[],
): MatchExpressionScan[] {
  const parens = matchingTokenPairs(tokens, '(', ')')
  const braces = matchingTokenPairs(tokens, '{', '}')
  const result: MatchExpressionScan[] = []
  for (const [index, token] of tokens.entries()) {
    if (
      token.text !== 'match'
      || tokens[index - 1]?.text === '.'
      || tokens[index + 1]?.text !== '('
    ) {
      continue
    }
    const closeParen = parens.get(index + 1)
    if (closeParen === undefined) {
      continue
    }
    const openBrace = closeParen + 1
    if (tokens[openBrace]?.text !== '{') {
      continue
    }
    const closeBrace = braces.get(openBrace)
    if (closeBrace === undefined) {
      continue
    }
    result.push({
      start: token.start,
      end: tokens[closeBrace]!.end,
      openBrace,
      closeBrace,
    })
  }
  return result
}

function matchingTokenPairs(
  tokens: CodeActionToken[],
  open: string,
  close: string,
): Map<number, number> {
  const pairs = new Map<number, number>()
  const stack: number[] = []
  for (const [index, token] of tokens.entries()) {
    if (token.text === open) {
      stack.push(index)
    }
    else if (token.text === close && stack.length > 0) {
      pairs.set(stack.pop()!, index)
    }
  }
  return pairs
}

function missingMatchPatterns(message: string): string[] {
  const marker = message.indexOf('missing ')
  if (marker < 0) {
    return []
  }
  const result: string[] = []
  let rest = message.slice(marker + 'missing '.length)
  while (true) {
    const open = rest.indexOf('`')
    if (open < 0) {
      break
    }
    rest = rest.slice(open + 1)
    const close = rest.indexOf('`')
    if (close < 0) {
      break
    }
    const candidate = rest.slice(0, close).trim()
    rest = rest.slice(close + 1)
    const pattern = validMatchPattern(candidate)
    if (pattern && !result.includes(pattern)) {
      result.push(pattern)
    }
  }
  return result
}

function validMatchPattern(candidate: string): string | undefined {
  const open = candidate.indexOf('(')
  if (open >= 0) {
    const base = candidate.slice(0, open).trim()
    return validMatchPath(base) ? `${base}(_)` : undefined
  }
  if (candidate === 'true' || candidate === 'false') {
    return candidate
  }
  return validMatchPath(candidate) ? candidate : undefined
}

function validMatchPath(candidate: string): boolean {
  const segments = candidate.split('.')
  return (
    segments.length > 0
    && segments.every(segment => isIdentifier(segment))
  )
}

function matchArmInsertion(
  source: string,
  tokens: CodeActionToken[],
  match: MatchExpressionScan,
  patterns: string[],
): TextQuickFix | undefined {
  const close = tokens[match.closeBrace]?.start
  if (close === undefined || source[close] !== '}') {
    return undefined
  }
  const closeLineStart = source.lastIndexOf('\n', close - 1) + 1
  const closeIndent = source.slice(closeLineStart, close)
  const ownLine = /^[ \t]*$/u.test(closeIndent)
  const matchIndent = lineIndentAt(source, match.start)
  const fallbackIndent = `${matchIndent}  `
  if (!ownLine) {
    return {
      title: patterns.length === 1
        ? 'Add missing match arm'
        : 'Add missing match arms',
      span: { start: close, end: close },
      newText: `${patterns.map(pattern => `${pattern} => {}`).join(' ')}, `,
    }
  }

  let lastArrow: number | undefined
  let depth = 0
  for (let index = match.openBrace + 1; index < match.closeBrace; index += 1) {
    const text = tokens[index]!.text
    if (text === '(' || text === '[' || text === '{') {
      depth += 1
    }
    else if (text === ')' || text === ']' || text === '}') {
      depth = Math.max(0, depth - 1)
    }
    else if (text === '=>' && depth === 0) {
      lastArrow = tokens[index]!.start
    }
  }
  const armIndent = lastArrow === undefined
    ? fallbackIndent
    : lineIndentAt(source, lastArrow)
  return {
    title: patterns.length === 1
      ? 'Add missing match arm'
      : 'Add missing match arms',
    span: { start: closeLineStart, end: closeLineStart },
    newText: patterns
      .map(pattern => `${armIndent}${pattern} => {},\n`)
      .join(''),
  }
}

function lineIndentAt(source: string, offset: number): string {
  const lineStart = source.lastIndexOf('\n', Math.max(0, offset - 1)) + 1
  return /^[ \t]*/u.exec(source.slice(lineStart, offset))?.[0] ?? ''
}

function quickFixAction(
  document: TextDocument,
  diagnostic: LspDiagnostic,
  fix: TextQuickFix,
): CodeAction {
  return {
    title: fix.title,
    kind: CodeActionKind.QuickFix,
    diagnostics: [diagnostic],
    isPreferred: true,
    edit: {
      changes: {
        [document.uri]: [
          fix.span.start === fix.span.end
            ? TextEdit.insert(
                document.positionAt(fix.span.start),
                fix.newText,
              )
            : TextEdit.replace(spanRange(document, fix.span), fix.newText),
        ],
      },
    },
  }
}

function codeActionTokens(source: string): CodeActionToken[] {
  const tokens: CodeActionToken[] = []
  let index = 0
  while (index < source.length) {
    const character = source[index]!
    if (/\s/.test(character)) {
      index += 1
      continue
    }
    if (character === '/' && source[index + 1] === '/') {
      const newline = source.indexOf('\n', index + 2)
      index = newline < 0 ? source.length : newline + 1
      continue
    }
    if (character === '/' && source[index + 1] === '*') {
      const end = source.indexOf('*/', index + 2)
      index = end < 0 ? source.length : end + 2
      continue
    }
    if (
      character === '\''
      || character === '"'
      || character === '`'
    ) {
      const start = index
      index += 1
      while (index < source.length) {
        if (source[index] === '\\') {
          index += 2
          continue
        }
        if (source[index] === character) {
          index += 1
          break
        }
        index += 1
      }
      tokens.push({
        text: source.slice(start, index),
        start,
        end: index,
        identifier: false,
      })
      continue
    }
    if (isCodeActionIdentifierStart(character)) {
      const start = index
      index += 1
      while (
        index < source.length
        && isCodeActionIdentifierPart(source[index]!)
      ) {
        index += 1
      }
      tokens.push({
        text: source.slice(start, index),
        start,
        end: index,
        identifier: true,
      })
      continue
    }
    if (character === '=' && source[index + 1] === '>') {
      tokens.push({
        text: '=>',
        start: index,
        end: index + 2,
        identifier: false,
      })
      index += 2
      continue
    }
    tokens.push({
      text: character,
      start: index,
      end: index + 1,
      identifier: false,
    })
    index += 1
  }
  return tokens
}

function isCodeActionIdentifierStart(character: string): boolean {
  return /[A-Z_$]/i.test(character)
    || character.charCodeAt(0) > 0x7F
}

function isCodeActionIdentifierPart(character: string): boolean {
  return /[\w$]/.test(character)
    || character.charCodeAt(0) > 0x7F
}

function codeActionBraces(
  tokens: CodeActionToken[],
): CodeActionBracePair[] {
  const braces: CodeActionBracePair[] = []
  const stack: number[] = []
  for (const [tokenIndex, token] of tokens.entries()) {
    if (token.text === '{') {
      stack.push(tokenIndex)
    }
    else if (token.text === '}') {
      const openIndex = stack.pop()
      if (openIndex !== undefined) {
        braces.push({
          open: tokens[openIndex]!.start,
          close: token.start,
          tokenIndex: openIndex,
        })
      }
    }
  }
  return braces
}

function declaredAwaitScopes(
  source: string,
  braces: CodeActionBracePair[],
  analysis: AnalyzeResult,
): Map<number, 'async' | 'sync'> {
  const scopes = new Map<number, 'async' | 'sync'>()
  for (const declaration of analysis.declarations) {
    if (!isFunctionLikeDeclaration(declaration)) {
      continue
    }
    const body = braces
      .filter(
        brace =>
          brace.open > declaration.span.start
          && brace.close < declaration.fullSpan.end,
      )
      .sort((left, right) => right.close - left.close)[0]
    if (!body) {
      continue
    }
    scopes.set(
      body.open,
      declarationAllowsAwait(declaration, source, body.open)
        ? 'async'
        : 'sync',
    )
  }
  return scopes
}

function isFunctionLikeDeclaration(
  declaration: Declaration,
): boolean {
  return declaration.kind === 'function'
    || declaration.kind === 'method'
    || declaration.kind === 'constructor'
    || declaration.kind === 'macro'
    || declaration.kind === 'annotation'
    || (
      declaration.kind === 'property'
      && (
        declaration.detail.startsWith('getter ')
        || declaration.detail.startsWith('setter ')
      )
    )
}

function declarationAllowsAwait(
  declaration: Declaration,
  source: string,
  bodyStart: number,
): boolean {
  if (
    declaration.kind === 'constructor'
    || declaration.kind === 'macro'
    || declaration.kind === 'annotation'
  ) {
    return false
  }
  if (declaration.kind === 'function' || declaration.kind === 'method') {
    return /\basync\b/.test(declaration.detail)
  }
  return /\basync\b/.test(
    source.slice(declaration.fullSpan.start, bodyStart),
  )
}

function awaitAllowedAt(
  tokens: CodeActionToken[],
  braces: CodeActionBracePair[],
  declaredScopes: Map<number, 'async' | 'sync'>,
  offset: number,
): boolean {
  const boundaries = braces
    .filter(brace => brace.open < offset && offset < brace.close)
    .map(brace => ({
      start: brace.open,
      kind:
        declaredScopes.get(brace.open)
        ?? awaitScopeKind(tokens, braces, brace.tokenIndex),
    }))
    .filter(boundary => boundary.kind !== 'inherit')
    .sort((left, right) => left.start - right.start)
  let allowed = true
  for (const boundary of boundaries) {
    allowed = boundary.kind === 'async'
  }
  return allowed
}

function awaitScopeKind(
  tokens: CodeActionToken[],
  braces: CodeActionBracePair[],
  braceIndex: number,
): 'async' | 'sync' | 'inherit' {
  const previous = tokens[braceIndex - 1]
  if (!previous) {
    return 'inherit'
  }
  if (previous.text === '=>') {
    if (isMatchArmBlockArrow(tokens, braces, braceIndex - 1)) {
      return 'inherit'
    }
    return codeActionArrowIsAsync(tokens, braceIndex - 1)
      ? 'async'
      : 'sync'
  }
  if (previous.text === 'static') {
    return 'sync'
  }
  if (
    CODE_ACTION_CONTROL_KEYWORDS.has(previous.text)
    || previous.text === 'else'
    || previous.text === 'try'
    || previous.text === 'finally'
    || previous.text === 'do'
    || previous.text === '='
    || previous.text === '('
    || previous.text === '['
    || previous.text === ','
    || previous.text === ':'
    || previous.text === ';'
    || previous.text === '{'
    || previous.text === 'return'
  ) {
    return 'inherit'
  }
  if (codeActionBraceStartsClass(tokens, braceIndex)) {
    return 'sync'
  }
  if (codeActionHeaderHasClassLike(tokens, braceIndex)) {
    return 'inherit'
  }
  const paren = nearestCodeActionParen(tokens, braceIndex)
  if (paren !== undefined) {
    const before = tokens[paren - 1]?.text
    if (before && CODE_ACTION_CONTROL_KEYWORDS.has(before)) {
      return 'inherit'
    }
    if (before === 'await' && tokens[paren - 2]?.text === 'for') {
      return 'inherit'
    }
    if (codeActionHeaderHasClassLike(tokens, paren)) {
      return 'inherit'
    }
    if (before === 'constructor') {
      return 'sync'
    }
    return codeActionHeaderHasAsync(tokens, paren)
      ? 'async'
      : 'sync'
  }
  if (
    previous.identifier
    || previous.text === ')'
    || previous.text === ']'
    || previous.text === '>'
  ) {
    return codeActionHeaderHasAsync(tokens, braceIndex)
      ? 'async'
      : 'sync'
  }
  return 'inherit'
}

function isMatchArmBlockArrow(
  tokens: CodeActionToken[],
  braces: CodeActionBracePair[],
  arrowIndex: number,
): boolean {
  const arrow = tokens[arrowIndex]
  if (!arrow) {
    return false
  }
  const enclosing = braces
    .filter(brace => brace.open < arrow.start && arrow.start < brace.close)
    .sort((left, right) => right.open - left.open)[0]
  if (!enclosing || !codeActionBraceStartsMatch(tokens, enclosing.tokenIndex)) {
    return false
  }
  let parenDepth = 0
  let bracketDepth = 0
  let previousArrow = false
  for (let index = arrowIndex - 1; index > enclosing.tokenIndex; index -= 1) {
    const text = tokens[index]!.text
    if (text === ')') {
      parenDepth += 1
    }
    else if (text === '(') {
      if (parenDepth === 0) {
        return false
      }
      parenDepth -= 1
    }
    else if (text === ']') {
      bracketDepth += 1
    }
    else if (text === '[') {
      if (bracketDepth === 0) {
        return false
      }
      bracketDepth -= 1
    }
    else if (
      parenDepth === 0
      && bracketDepth === 0
      && text === '=>'
    ) {
      previousArrow = true
    }
    else if (
      parenDepth === 0
      && bracketDepth === 0
      && text === ','
    ) {
      previousArrow = false
    }
  }
  return !previousArrow
}

function codeActionBraceStartsMatch(
  tokens: CodeActionToken[],
  braceIndex: number,
): boolean {
  let parenDepth = 0
  for (let index = braceIndex - 1; index >= 0; index -= 1) {
    const text = tokens[index]!.text
    if (text === ')') {
      parenDepth += 1
    }
    else if (text === '(') {
      if (parenDepth === 0) {
        return false
      }
      parenDepth -= 1
      if (parenDepth === 0) {
        return tokens[index - 1]?.text === 'match'
      }
    }
    else if (
      parenDepth === 0
      && (text === ';' || text === '{' || text === '}')
    ) {
      return false
    }
  }
  return false
}

function nearestCodeActionParen(
  tokens: CodeActionToken[],
  beforeIndex: number,
): number | undefined {
  let parenDepth = 0
  let braceDepth = 0
  let bracketDepth = 0
  for (let index = beforeIndex - 1; index >= 0; index -= 1) {
    const text = tokens[index]!.text
    if (text === ')') {
      parenDepth += 1
    }
    else if (text === '(') {
      if (parenDepth > 0) {
        parenDepth -= 1
        if (
          parenDepth === 0
          && braceDepth === 0
          && bracketDepth === 0
        ) {
          return index
        }
      }
    }
    else if (text === '}') {
      braceDepth += 1
    }
    else if (text === '{') {
      if (braceDepth > 0) {
        braceDepth -= 1
      }
      else if (parenDepth === 0 && bracketDepth === 0) {
        return undefined
      }
    }
    else if (text === ']') {
      bracketDepth += 1
    }
    else if (text === '[') {
      if (bracketDepth > 0) {
        bracketDepth -= 1
      }
    }
    else if (
      parenDepth === 0
      && braceDepth === 0
      && bracketDepth === 0
      && text === ';'
    ) {
      return undefined
    }
  }
  return undefined
}

function codeActionHeaderStart(
  tokens: CodeActionToken[],
  end: number,
): number {
  for (let index = end - 1; index >= 0; index -= 1) {
    if (CODE_ACTION_HEADER_BOUNDARIES.has(tokens[index]!.text)) {
      return index + 1
    }
  }
  return 0
}

function codeActionHeaderHasAsync(
  tokens: CodeActionToken[],
  end: number,
): boolean {
  const start = codeActionHeaderStart(tokens, end)
  for (let index = start; index < end; index += 1) {
    if (tokens[index]!.text === 'async') {
      return true
    }
  }
  return false
}

function codeActionHeaderHasClassLike(
  tokens: CodeActionToken[],
  end: number,
): boolean {
  const start = codeActionHeaderStart(tokens, end)
  let declare = false
  let global = false
  for (let index = start; index < end; index += 1) {
    const text = tokens[index]!.text
    if (
      text === 'class'
      || text === 'enum'
      || text === 'interface'
      || text === 'namespace'
    ) {
      return true
    }
    declare ||= text === 'declare'
    global ||= text === 'global'
  }
  return declare && global
}

function codeActionBraceStartsClass(
  tokens: CodeActionToken[],
  braceIndex: number,
): boolean {
  let parenDepth = 0
  let bracketDepth = 0
  for (let index = braceIndex - 1; index >= 0; index -= 1) {
    const text = tokens[index]!.text
    if (text === ')') {
      parenDepth += 1
    }
    else if (text === '(') {
      if (parenDepth > 0) {
        parenDepth -= 1
      }
    }
    else if (text === ']') {
      bracketDepth += 1
    }
    else if (text === '[') {
      if (bracketDepth > 0) {
        bracketDepth -= 1
      }
    }
    else if (parenDepth === 0 && bracketDepth === 0) {
      if (text === 'class') {
        return true
      }
      if (text === '{' || text === '}' || text === ';') {
        return false
      }
    }
  }
  return false
}

function codeActionArrowIsAsync(
  tokens: CodeActionToken[],
  arrowIndex: number,
): boolean {
  const open = nearestCodeActionParen(tokens, arrowIndex)
  const beforeParameters = open === undefined
    ? arrowIndex - 2
    : open - 1
  return codeActionHeaderHasAsync(tokens, beforeParameters + 1)
}

function usingKeywordBefore(
  tokens: CodeActionToken[],
  offset: number,
): number | undefined {
  let paren = 0
  let bracket = 0
  let brace = 0
  for (let index = tokens.length - 1; index >= 0; index -= 1) {
    const token = tokens[index]!
    if (token.start > offset) {
      continue
    }
    const text = token.text
    if (text === ')') {
      paren += 1
    }
    else if (text === '(') {
      if (paren > 0) {
        paren -= 1
      }
    }
    else if (text === ']') {
      bracket += 1
    }
    else if (text === '[') {
      if (bracket > 0) {
        bracket -= 1
      }
    }
    else if (text === '}') {
      brace += 1
    }
    else if (text === '{') {
      if (brace > 0) {
        brace -= 1
      }
      else {
        break
      }
    }
    else if (
      text === ';'
      && paren === 0
      && bracket === 0
      && brace === 0
    ) {
      break
    }
    else if (
      text === 'using'
      && paren === 0
      && bracket === 0
      && brace === 0
    ) {
      return index
    }
  }
  return undefined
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
  return uniqueExportSuggestion(
    module.exports.map(candidate => candidate.name),
    imported,
  )
}

function uniqueExportSuggestion(
  exports: readonly string[],
  imported: string,
): string | undefined {
  const normalized = imported.toLowerCase()
  const threshold = Math.max(2, Math.floor(imported.length / 3))
  const candidates = exports
    .map(name => ({
      name,
      distance: levenshtein(normalized, name.toLowerCase()),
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
  bounds?: SourceSpan,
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
      || (bounds && (span.start < bounds.start || span.end > bounds.end))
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

function mergeSemanticTokens(
  nativeTokens: NativeSemanticToken[],
  crossFileTokens: NativeSemanticToken[],
): NativeSemanticToken[] {
  if (crossFileTokens.length === 0) {
    return nativeTokens
  }
  const crossFileBySpan = new Map(
    crossFileTokens.map(token => [
      semanticTokenSpanKey(token.span),
      token,
    ]),
  )
  const merged: NativeSemanticToken[] = []
  for (const token of nativeTokens) {
    const key = semanticTokenSpanKey(token.span)
    const crossFileToken = crossFileBySpan.get(key)
    crossFileBySpan.delete(key)
    merged.push(
      crossFileToken
      && token.tokenType === 'variable'
      && crossFileToken.tokenType !== 'variable'
        ? crossFileToken
        : token,
    )
  }
  merged.push(...crossFileBySpan.values())
  return merged.sort(
    (left, right) =>
      left.span.start - right.span.start
      || left.span.end - right.span.end,
  )
}

function semanticTokenSpanKey(span: SourceSpan): string {
  return `${span.start}:${span.end}`
}

function standardSemanticTokenType(
  analysis: AnalyzeResult,
  word: Word,
): string | undefined {
  const declaration = declarationForWord(analysis, word)
  if (
    declaration?.importSource
    && isStdSpecifier(declaration.importSource)
  ) {
    return stdExportSemanticTokenType(
      declaration.importSource,
      declaration.importedName ?? declaration.name,
    )
  }
  const standardMember = stdMemberReferenceAtWord(analysis, word)
  return standardMember
    ? stdExportSemanticTokenType(
        standardMember.specifier,
        standardMember.exportName,
      )
    : undefined
}

function semanticTokenTypeForDeclaration(
  declaration: Declaration,
): string | undefined {
  switch (declaration.kind) {
    case 'module':
      return declaration.importKind === 'namespace'
        ? 'namespace'
        : 'variable'
    case 'namespace':
      return 'namespace'
    case 'class':
      return 'class'
    case 'interface':
      return 'interface'
    case 'enum':
      return 'enum'
    case 'type alias':
      return 'type'
    case 'type parameter':
      return 'typeParameter'
    case 'function':
      return 'function'
    case 'method':
    case 'constructor':
      return 'method'
    case 'variable':
    case 'constant':
      return 'variable'
    case 'parameter':
      return 'parameter'
    case 'property':
    case 'field':
      return 'property'
    case 'enum member':
      return 'enumMember'
    case 'annotation':
      return 'annotation'
    case 'macro':
      return 'macro'
    default:
      return undefined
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

function documentHighlightKind(
  document: TextDocument,
  analysis: AnalyzeResult,
  target: number,
  span: SourceSpan,
): DocumentHighlightKind {
  const declaration = analysis.declarations[target]
  if (declaration && isTypeDeclaration(declaration)) {
    return sameSpan(declaration.span, span)
      ? DocumentHighlightKind.Write
      : DocumentHighlightKind.Read
  }
  if (declaration && sameSpan(declaration.span, span)) {
    return DocumentHighlightKind.Write
  }
  return spanIsWrite(document.getText(), span)
    ? DocumentHighlightKind.Write
    : DocumentHighlightKind.Read
}

function semanticHighlightKind(
  document: TextDocument,
  occurrence: SemanticOccurrence,
): DocumentHighlightKind {
  if (occurrence.logical?.kind === 'declaration') {
    const declaration = occurrence.logical.declaration
    if (sameSpan(declaration.span, occurrence.word.span)) {
      return DocumentHighlightKind.Write
    }
  }
  if (
    occurrence.binding
    && sameSpan(
      occurrence.binding.declaration.span,
      occurrence.word.span,
    )
  ) {
    return DocumentHighlightKind.Write
  }
  if (
    occurrence.logical?.kind === 'declaration'
    && isTypeDeclaration(occurrence.logical.declaration)
  ) {
    return DocumentHighlightKind.Read
  }
  return spanIsWrite(document.getText(), occurrence.word.span)
    ? DocumentHighlightKind.Write
    : DocumentHighlightKind.Read
}

function spanIsWrite(source: string, span: SourceSpan): boolean {
  const before = source.slice(0, span.start).trimEnd()
  const after = source.slice(span.end).trimStart()
  if (before.endsWith('++') || before.endsWith('--')) {
    return true
  }
  if (after.startsWith('++') || after.startsWith('--')) {
    return true
  }
  return [
    '>>>=',
    '<<=',
    '>>=',
    '**=',
    '&&=',
    '||=',
    '??=',
    '+=',
    '-=',
    '*=',
    '/=',
    '%=',
    '&=',
    '|=',
    '^=',
    '=',
  ].some(
    operator =>
      after.startsWith(operator)
      && !(
        operator === '='
        && (after.startsWith('==') || after.startsWith('=>'))
      ),
  )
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
