import type * as TspNative from 'tsp-native'
import moduleModule from 'node:module'
import path from 'node:path'
import process from 'node:process'

type NativeBinding = typeof TspNative

const require = moduleModule.createRequire(__filename)
let cached: NativeBinding | undefined

export function loadBinding(): NativeBinding {
  if (cached) {
    return cached
  }

  const candidates = [
    process.env.TSP_NATIVE_MODULE,
    path.resolve(__dirname, 'native', 'index.cjs'),
    path.resolve(__dirname, '..', 'native', 'index.cjs'),
    path.resolve(__dirname, '..', '..', 'native', 'index.cjs'),
    'tsp-native',
  ].filter((candidate): candidate is string => Boolean(candidate))

  const errors: string[] = []
  for (const candidate of candidates) {
    try {
      cached = require(candidate) as NativeBinding
      return cached
    }
    catch (error) {
      errors.push(`${candidate}: ${formatError(error)}`)
    }
  }

  throw new Error(
    `Unable to load tsp-native.\n${errors.map(error => `- ${error}`).join('\n')}`,
  )
}

function formatError(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
