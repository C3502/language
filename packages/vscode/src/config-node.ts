import type { CompilationTarget } from './config'
import fs from 'node:fs'
import path from 'node:path'
import { parseCompilationTarget } from './config'

const CONFIG_FILE_NAMES = ['tspconfig.json', 'tspconfig.jsonc'] as const

export async function findCompilationTarget(
  workspaceFolders: readonly string[],
): Promise<CompilationTarget | undefined> {
  for (const folder of workspaceFolders) {
    for (const name of CONFIG_FILE_NAMES) {
      const file = path.join(folder, name)
      let text: string
      try {
        text = await fs.promises.readFile(file, 'utf8')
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
