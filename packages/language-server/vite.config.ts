import { defineConfig } from 'vite-plus'

export default defineConfig({
  pack: {
    entry: {
      index: 'src/index.ts',
      bin: 'src/bin.ts',
    },
    format: ['cjs'],
    platform: 'node',
    outDir: 'dist',
    clean: true,
    sourcemap: true,
    dts: true,
  },
  run: {
    tasks: {
      'rust:lsp:build': {
        command: 'cargo build --locked -p tsp-lsp --bin tsp-lsp',
        cache: false,
      },
      'build': 'vp pack',
      'check': 'tsc --noEmit',
      'build:browser': {
        command:
          'vp pack src/browser.ts src/browser-worker.ts --no-config --format esm --platform browser --out-dir dist --no-clean --sourcemap --dts',
        dependsOn: ['tsp-native#build:wasm:threadless'],
      },
      'test': {
        command: 'vp test run',
        dependsOn: ['rust:lsp:build', 'build'],
      },
    },
  },
})
