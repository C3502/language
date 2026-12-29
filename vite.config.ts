import { defineConfig } from 'vite-plus'

export default defineConfig({
  defaultPackage: './packages/vscode',
  run: {
    cache: true,
    tasks: {
      'build': 'vp run --filter \'./packages/*\' build',
      'test': [
        'vp run --filter \'./packages/*\' test',
      ],
      'check': [
        'vp run rust:fmt:check',
        'vp run rust:clippy',
        'vp run rust:test',
        'vp run lint',
        'vp run typecheck',
        'vp run test',
      ],
      'lint': 'eslint .',
      'lint:fix': 'eslint . --fix',
      'format': ['eslint . --fix', 'cargo fmt --all'],
      'format:check': ['eslint .', 'cargo fmt --all -- --check'],
      'typecheck': [
        'tsc --noEmit -p tsconfig.json',
        'vp run --filter \'./packages/*\' check',
      ],
      'rust:fmt': 'cargo fmt --all',
      'rust:fmt:check': 'cargo fmt --all -- --check',
      'rust:build': 'cargo build --workspace --all-targets',
      'rust:lsp:build': {
        command: 'cargo build --locked -p tsp-lsp --bin tsp-lsp',
        cache: false,
      },
      'rust:cli:build': {
        command:
          'cargo build --locked --release -p tsp-cli -p tsp-lsp --bin tsp --bin tsp-lsp',
        cache: false,
      },
      'rust:cli:build:zig': {
        command:
          'cargo zigbuild --locked --release -p tsp-cli -p tsp-lsp --bin tsp --bin tsp-lsp',
        cache: false,
      },
      'rust:clippy': 'cargo clippy --workspace --all-targets -- -D warnings',
      'rust:test': 'cargo test --workspace --all-targets --no-fail-fast',
      'rust:coverage:generate': {
        command:
          'cargo llvm-cov --locked --workspace --all-targets --no-fail-fast --html --output-dir target/llvm-cov',
        cache: false,
      },
      'rust:coverage': {
        command: 'node tools/coverage-server.mjs',
        cache: false,
      },
      'vscode:build': 'vp run tsp-vscode#build',
      'vscode:check': 'vp run tsp-vscode#check',
      'vscode:prepare': [
        'vp run tsp-vscode#build',
        'vp run tsp-vscode#bundle',
      ],
      'vscode:prepare:dev': [
        'vp run tsp-vscode#build',
        'vp run tsp-vscode#bundle:dev',
      ],
      'vscode:e2e': 'vp run tsp-vscode#test:e2e',
      'package': 'vp run tsp-vscode#package',
    },
  },
})
