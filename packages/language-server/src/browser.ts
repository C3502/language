import type { MessageConnection } from 'vscode-jsonrpc/browser'
import {
  BrowserMessageReader,
  BrowserMessageWriter,
  createMessageConnection,
} from 'vscode-jsonrpc/browser'

export type BrowserLspEndpoint = ConstructorParameters<
  typeof BrowserMessageReader
>[0]

export function connectBrowserLsp(endpoint: BrowserLspEndpoint): MessageConnection {
  const connection = createMessageConnection(
    new BrowserMessageReader(endpoint),
    new BrowserMessageWriter(endpoint),
  )
  connection.listen()
  return connection
}

export interface BrowserLspSession {
  handleMessage(message: string): string[]
  setVirtualFile(uri: string, source: string): boolean
  removeVirtualFile(uri: string): boolean
}

export async function createBrowserLspSession(): Promise<BrowserLspSession> {
  const binding = await import('tsp-native-wasm32-wasip1')
  return new binding.LspSession()
}
