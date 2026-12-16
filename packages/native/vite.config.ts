import { defineConfig } from 'vite-plus'

const NATIVE_BUILD_INPUT = [
  { pattern: 'Cargo.toml', base: 'workspace' as const },
  { pattern: 'Cargo.lock', base: 'workspace' as const },
  { pattern: 'crates/tsp-core/Cargo.toml', base: 'workspace' as const },
  { pattern: 'crates/tsp-core/src/**', base: 'workspace' as const },
  { pattern: 'crates/tsp-lsp/Cargo.toml', base: 'workspace' as const },
  { pattern: 'crates/tsp-lsp/src/**', base: 'workspace' as const },
  { pattern: 'crates/tsp-napi/Cargo.toml', base: 'workspace' as const },
  { pattern: 'crates/tsp-napi/build.rs', base: 'workspace' as const },
  { pattern: 'crates/tsp-napi/src/**', base: 'workspace' as const },
  { pattern: 'stdlib/**', base: 'workspace' as const },
  'package.json',
  'scripts/build-native.mjs',
  'vite.config.ts',
]

const NATIVE_UNTRACKED_ENV = [
  'ANDROID_NDK_LATEST_HOME',
  'LIBNODE_PATH',
  'LIBPATH',
  'OHOS_SDK_PATH',
  'OHOS_SDK_NATIVE',
  'RUSTFLAGS',
]

export default defineConfig({
  run: {
    tasks: {
      'build': [
        'vp run build:native',
        'vp run build:wasm',
        'vp run build:wasm:threadless',
      ],
      'check': 'tsc --noEmit',
      'build:native': {
        command: 'node scripts/build-native.mjs',
        cache: {
          input: NATIVE_BUILD_INPUT,
          untrackedEnv: NATIVE_UNTRACKED_ENV,
        },
      },
      'build:native:dev': {
        command: 'node scripts/build-native.mjs --dev',
        cache: {
          input: NATIVE_BUILD_INPUT,
          untrackedEnv: NATIVE_UNTRACKED_ENV,
        },
      },
      'build:wasm': {
        command:
          'napi build --manifest-path ../../crates/tsp-napi/Cargo.toml --platform --release --target wasm32-wasip1-threads --output-dir npm/wasm32-wasi --js tsp-native.wasi.cjs --dts tsp-native.wasi.d.cts',
        dependsOn: ['build:native'],
        cache: {
          input: NATIVE_BUILD_INPUT,
          untrackedEnv: NATIVE_UNTRACKED_ENV,
        },
      },
      'build:wasm:threadless': {
        command:
          'napi build --manifest-path ../../crates/tsp-napi/Cargo.toml --platform --release --target wasm32-wasip1 --output-dir npm/wasm32-wasip1 --js tsp-native.wasip1.cjs --dts tsp-native.wasip1.d.cts',
        dependsOn: ['build:native'],
        cache: {
          input: NATIVE_BUILD_INPUT,
          untrackedEnv: NATIVE_UNTRACKED_ENV,
        },
      },
      'build:universal': 'node scripts/build-universal.mjs',
      'packages': 'napi create-npm-dirs',
      'test': {
        command: 'node test.cjs',
        dependsOn: ['build'],
      },
      'test:wasi': {
        command: 'NAPI_RS_FORCE_WASI=error node test.cjs',
        dependsOn: ['build'],
      },
      'test:wasi:threadless': {
        command:
          'NAPI_RS_FORCE_WASI=error NAPI_RS_WASI_FLAVOR=wasm32-wasip1 node test.cjs',
        dependsOn: ['build'],
      },
    },
  },
})
