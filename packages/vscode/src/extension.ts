import type * as vscode from 'vscode'
import {
  activateExtension,
  deactivateExtension,
} from './extension-shared'
import { createNodePlatform } from './node-platform'

export type {
  LanguageServerState,
  LanguageServerStatus,
  TspExtensionApi,
} from './extension-shared'

export async function activate(context: vscode.ExtensionContext) {
  return activateExtension(context, createNodePlatform())
}

export async function deactivate(): Promise<void> {
  await deactivateExtension()
}
