import type { DiagnosticRequest } from './diagnostics'
import workerThreads from 'node:worker_threads'
import { checkDiagnostics } from './diagnostics'

const port = workerThreads.parentPort
port?.on('message', (request: DiagnosticRequest) => {
  port.postMessage(checkDiagnostics(request))
})
