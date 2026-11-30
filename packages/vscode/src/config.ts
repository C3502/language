import type { ParseError } from 'jsonc-parser/lib/esm/main'
import fs from 'node:fs'
import path from 'node:path'
import { parse } from 'jsonc-parser/lib/esm/main'

export interface CompilationTarget {
  platform?: string
  architecture?: string
  evaluation?: string
}

export interface ResolvedCompilationTarget {
  platform: string
  architecture: string
  evaluation: string
}

const CONFIG_FILE_NAMES = ['tspconfig.json', 'tspconfig.jsonc'] as const

export function findCompilationTarget(
  workspaceFolders: readonly string[],
): CompilationTarget | undefined {
  for (const folder of workspaceFolders) {
    for (const name of CONFIG_FILE_NAMES) {
      const file = path.join(folder, name)
      let text: string
      try {
        text = fs.readFileSync(file, 'utf8')
      }
      catch {
        continue
      }
      const target = parseCompilationTarget(text)
      if (target) {
        return target
      }
    }
  }
  return undefined
}

export function parseCompilationTarget(
  text: string,
): CompilationTarget | undefined {
  const errors: ParseError[] = []
  const value = parse(text, errors, {
    allowTrailingComma: true,
    disallowComments: false,
  })
  if (errors.length > 0) {
    return undefined
  }
  return compilationTargetFrom(value)
}

export function compilationTargetFrom(
  value: unknown,
): CompilationTarget | undefined {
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

export function mergeCompilationTargets(
  configured: CompilationTarget | undefined,
  fromFile: CompilationTarget | undefined,
): ResolvedCompilationTarget {
  return {
    platform: configured?.platform ?? fromFile?.platform ?? '',
    architecture: configured?.architecture ?? fromFile?.architecture ?? '',
    evaluation: configured?.evaluation ?? fromFile?.evaluation ?? '',
  }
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

function asObject(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined
}
