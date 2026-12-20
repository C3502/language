import type { AnalyzeResult, ProjectDiagnostic } from 'tsp-native'
import type { PublishDiagnosticsParams } from 'vscode-languageserver/node'
import fs from 'node:fs'
import path from 'node:path'
import url from 'node:url'
import workerThreads from 'node:worker_threads'
import { TextDocument } from 'vscode-languageserver-textdocument'
import { DiagnosticSeverity, DiagnosticTag } from 'vscode-languageserver/node'
import { loadBinding } from './binding'

export interface CompilationTargetOptions {
  platform?: string
  architecture?: string
  evaluation?: string
}

interface SourceDocument {
  uri: string
  filePath?: string
  version?: number
  source: string
}

export interface DiagnosticRequest {
  documents: SourceDocument[]
  target: CompilationTargetOptions
}

interface DiagnosticsResult {
  reports: PublishDiagnosticsParams[]
  analyses: Map<string, AnalyzeResult>
}

export function checkDiagnostics({ documents, target }: DiagnosticRequest): DiagnosticsResult {
  const binding = loadBinding()
  const { platform, architecture, evaluation } = target
  const sources = new Map<string, SourceDocument>()
  for (const document of documents) {
    if (document.filePath) {
      sources.set(path.resolve(document.filePath), document)
    }
  }
  const byPath = new Map<string, ProjectDiagnostic[]>()
  const analyses = new Map<string, AnalyzeResult>()
  if (sources.size) {
    const project = binding.analyzeEditorProject(
      JSON.stringify(Array.from(sources, ([filePath, { source }]) => ({ path: filePath.split(path.sep).join('/'), source }))),
      (candidate) => {
        const filePath = path.resolve(candidate)
        try {
          if (fs.statSync(filePath).isFile()) {
            const source = fs.readFileSync(filePath, 'utf8')
            sources.set(filePath, { filePath, uri: url.pathToFileURL(filePath).href, source })
            return source
          }
        }
        catch {}
        return undefined
      },
      platform,
      architecture,
      evaluation,
    )
    for (const issue of project.diagnostics) {
      const key = path.resolve(issue.path)
      const issues = byPath.get(key) ?? []
      issues.push(issue)
      byPath.set(key, issues)
    }
    for (const item of project.analyses) {
      const key = path.resolve(item.path)
      const document = sources.get(key)
      if (document) {
        item.analysis.diagnostics = byPath.get(key) ?? []
        analyses.set(document.uri, item.analysis)
      }
    }
  }
  const reports: PublishDiagnosticsParams[] = []
  for (const input of [...documents.filter(doc => !doc.filePath), ...sources.values()]) {
    const issues = input.filePath
      ? byPath.get(path.resolve(input.filePath)) ?? []
      : binding.analyze(input.source, platform, architecture, evaluation).diagnostics
    const analysis = input.filePath
      ? analyses.get(input.uri)
      ?? binding.analyze(
        input.source,
        platform,
        architecture,
        evaluation,
        input.filePath,
      )
      : binding.analyze(
          input.source,
          platform,
          architecture,
          evaluation,
        )
    const enhancedDiagnostics = [
      ...(!input.filePath?.endsWith('.d.tsp')
        ? analysis.unusedImports.map(item => ({
            range: item.span,
            severity: DiagnosticSeverity.Hint,
            tags: [DiagnosticTag.Unnecessary],
            source: 'tsp',
            code: 'unused-import',
            message: `\`${item.name}\` is declared but its value is never read`,
          }))
        : []),
      ...analysis.inactiveTargetSpans.map(item => ({
        range: item.span,
        severity: DiagnosticSeverity.Hint,
        tags: [DiagnosticTag.Unnecessary],
        source: 'tsp',
        code: 'inactive-target',
        message: item.reason,
      })),
    ]
    if (input.version === undefined && !issues.length && !enhancedDiagnostics.length) {
      continue
    }
    const document = TextDocument.create(input.uri, 'tsp', input.version ?? 0, input.source)
    reports.push({
      uri: input.uri,
      version: input.version,
      diagnostics: [
        ...issues.map(issue => ({
          range: { start: document.positionAt(issue.span.start), end: document.positionAt(issue.span.end) },
          severity: DiagnosticSeverity.Error,
          source: 'tsp',
          code: issue.code,
          message: issue.message,
          data: { phase: issue.phase },
        })),
        ...enhancedDiagnostics.map(diagnostic => ({
          ...diagnostic,
          range: {
            start: document.positionAt(diagnostic.range.start),
            end: document.positionAt(diagnostic.range.end),
          },
        })),
      ],
    })
  }
  return { reports, analyses }
}

export function diagnosticScheduler(
  snapshot: () => DiagnosticRequest,
  publish: (result: DiagnosticsResult) => void,
  logError: (message: string) => void,
) {
  let revision = 0
  let running: number | undefined
  let timer: NodeJS.Timeout | undefined
  let worker: workerThreads.Worker | undefined
  let disposed = false
  let useWorker = true

  function completed(result: DiagnosticsResult) {
    const current = running === revision
    running = undefined
    if (disposed) {
      return
    }
    if (current) {
      publish(result)
    }
    else if (!timer) {
      check()
    }
  }

  function workerFailed(error: unknown) {
    if (disposed || !useWorker) {
      return
    }
    logError(`Diagnostics worker failed: ${String(error)}`)
    useWorker = false
    running = undefined
    if (!timer) {
      check()
    }
  }

  function check() {
    if (disposed || running !== undefined) {
      return
    }
    running = revision
    const input = snapshot()
    if (!input.documents.length) {
      completed({ reports: [], analyses: new Map() })
    }
    else if (!useWorker) {
      completed(checkDiagnostics(input))
    }
    else {
      try {
        if (!worker) {
          worker = new workerThreads.Worker(path.join(__dirname, 'diagnostics-worker.cjs'))
          worker.on('message', completed)
          worker.on('error', workerFailed)
          worker.on('exit', code => workerFailed(`exit ${code}`))
        }
        worker.postMessage(input)
      }
      catch (error) {
        workerFailed(error)
      }
    }
  }

  return {
    schedule() {
      revision++
      clearTimeout(timer)
      timer = setTimeout(() => {
        timer = undefined
        check()
      }, 100)
    },
    dispose() {
      disposed = true
      clearTimeout(timer)
      void worker?.terminate()
    },
  }
}
