declare module 'tsp-native-wasm32-wasip1' {
  export class LspSession {
    constructor()
    handleMessage(message: string): string[]
    setVirtualFile(uri: string, source: string): boolean
    removeVirtualFile(uri: string): boolean
  }
}
