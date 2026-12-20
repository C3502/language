#!/usr/bin/env node

import process from 'node:process'
import { startServer } from './server'

import { stdlibDirectory } from './stdlib-definitions'

try {
  const directory = stdlibDirectory()
  process.stderr.write(`[tsp-language-server] stdlib: ${directory}\n`)
  startServer()
}
catch (error) {
  const message = error instanceof Error ? error.stack ?? error.message : String(error)
  process.stderr.write(`[tsp-language-server] failed to start: ${message}\n`)
  process.exitCode = 1
}
