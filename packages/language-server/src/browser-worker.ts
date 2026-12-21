import type { Message } from 'vscode-jsonrpc/browser'
import { LspSession } from 'tsp-native-wasm32-wasip1'
import {
  BrowserMessageReader,
  BrowserMessageWriter,
} from 'vscode-jsonrpc/browser'

const session = new LspSession()
const endpoint = globalThis as unknown as ConstructorParameters<
  typeof BrowserMessageReader
>[0]
const reader = new BrowserMessageReader(endpoint)
const writer = new BrowserMessageWriter(endpoint)

reader.listen((message) => {
  let responses: string[]
  try {
    responses = handleMessage(message)
  }
  catch (error) {
    responses = errorResponse(message, errorMessage(error))
  }
  for (const response of responses) {
    void writer.write(JSON.parse(response) as Message)
  }
})

function handleMessage(message: Message): string[] {
  if (!('method' in message)) {
    return session.handleMessage(JSON.stringify(message))
  }
  if (message.method === 'tsp/setVirtualFile') {
    return virtualFileResponse(
      message,
      session.setVirtualFile(
        stringParameter(message.params, 'uri'),
        stringParameter(message.params, 'source'),
      ),
    )
  }
  if (message.method === 'tsp/removeVirtualFile') {
    return virtualFileResponse(
      message,
      session.removeVirtualFile(stringParameter(message.params, 'uri')),
    )
  }
  return session.handleMessage(JSON.stringify(message))
}

function virtualFileResponse(message: Message, result: boolean): string[] {
  if (!('id' in message) || message.id === undefined) {
    return []
  }
  return [JSON.stringify({
    jsonrpc: '2.0',
    id: message.id,
    result,
  })]
}

function errorResponse(message: Message, messageText: string): string[] {
  if (!('id' in message) || message.id === undefined) {
    return []
  }
  return [JSON.stringify({
    jsonrpc: '2.0',
    id: message.id,
    error: {
      code: -32602,
      message: messageText,
    },
  })]
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function stringParameter(params: unknown, name: string): string {
  if (
    typeof params === 'object'
    && params !== null
    && name in params
    && typeof params[name as keyof typeof params] === 'string'
  ) {
    return params[name as keyof typeof params] as string
  }
  throw new TypeError(`tsp/${name} expects a string parameter`)
}
