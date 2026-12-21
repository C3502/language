import type * as vscode from 'vscode'
import { createBrowserPlatform } from './browser-platform'
import {
  activateExtension,
  deactivateExtension,
} from './extension-shared'

export async function activate(context: vscode.ExtensionContext) {
  return activateExtension(context, createBrowserPlatform())
}

export async function deactivate(): Promise<void> {
  await deactivateExtension()
}
