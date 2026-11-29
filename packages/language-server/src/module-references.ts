import type { AnalyzeResult, ModuleReference } from 'tsp-native'

export interface AnalysisModuleReference extends ModuleReference {
  isDynamic: boolean
}

export function moduleReferencesForAnalysis(
  analysis: AnalyzeResult,
): AnalysisModuleReference[] {
  const references = new Map<string, AnalysisModuleReference>()
  for (const reference of analysis.moduleReferences) {
    references.set(referenceKey(reference), reference)
  }

  return [...references.values()].sort(
    (left, right) =>
      left.span.start - right.span.start
      || left.span.end - right.span.end,
  )
}

function referenceKey(reference: ModuleReference): string {
  return `${reference.span.start}:${reference.span.end}:${reference.source}`
}
