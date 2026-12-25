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
      'test': {
        command: 'vp test run',
        dependsOn: ['rust:lsp:build', 'build'],
      },
    },
  },
})
