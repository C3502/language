import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { describe, expect, it } from 'vite-plus/test'
import {
  mergeCompilationTargets,
  parseCompilationTarget,
} from '../src/config'
import { findCompilationTarget } from '../src/config-node'

describe('tspconfig parsing', () => {
  it('accepts comments, trailing commas, and nested target shapes', () => {
    const target = parseCompilationTarget(`
      {
        // project configuration
        "target": {
          "platform": "linux",
          "architecture": "arm64",
          "evaluation": "compile-time",
        },
      }
    `)
    expect(target).toEqual({
      platform: 'linux',
      architecture: 'arm64',
      evaluation: 'compile-time',
    })
  })

  it('lets explicit editor settings override project configuration', () => {
    expect(
      mergeCompilationTargets(
        { platform: 'windows' },
        { platform: 'linux', architecture: 'x64' },
      ),
    ).toEqual({
      platform: 'windows',
      architecture: 'x64',
      evaluation: '',
    })
  })

  it('reads the first matching config from workspace folders', async () => {
    const first = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-config-first-'))
    const second = fs.mkdtempSync(path.join(os.tmpdir(), 'tsp-config-second-'))
    try {
      fs.writeFileSync(
        path.join(second, 'tspconfig.jsonc'),
        '{"platform":"freebsd"}',
      )
      expect(await findCompilationTarget([first, second])).toEqual({
        platform: 'freebsd',
        architecture: undefined,
        evaluation: undefined,
      })
    }
    finally {
      fs.rmSync(first, { recursive: true, force: true })
      fs.rmSync(second, { recursive: true, force: true })
    }
  })

  it('ignores malformed configuration files', () => {
    expect(parseCompilationTarget('{ "platform": ')).toBeUndefined()
  })
})
