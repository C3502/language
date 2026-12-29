#!/usr/bin/env ruby
# frozen_string_literal: true

require 'json'
require 'open3'
require 'yaml'

ROOT = File.expand_path('../../..', __dir__)
CI_PATH = File.join(ROOT, '.github', 'workflows', 'CI.yml')
RELEASE_PATH = File.join(ROOT, '.github', 'workflows', 'release.yml')
MANIFEST_PATH = File.join(ROOT, '.github', 'release-artifacts.json')
VERSION_SCRIPT_PATH = File.join(ROOT, 'packages', 'vscode', 'scripts', 'verify-versions.py')

$errors = []

def error(message)
  $errors << message
end

def duplicate_keys(node, path = [])
  case node
  when Psych::Nodes::Mapping
    seen = {}
    node.children.each_slice(2) do |key_node, value_node|
      key = key_node.respond_to?(:value) ? key_node.value : nil
      if key
        if seen[key]
          error(
            "#{path.join('.')}.#{key} is duplicated at line " \
            "#{key_node.start_line + 1}"
          )
        end
        seen[key] = true
      end
      duplicate_keys(value_node, path + [key])
    end
  when Psych::Nodes::Sequence
    node.children.each_with_index do |child, index|
      duplicate_keys(child, path + ["[#{index}]"])
    end
  end
end

[CI_PATH, RELEASE_PATH].each do |path|
  begin
    duplicate_keys(Psych.parse_file(path))
  rescue StandardError => e
    error("#{path}: cannot parse YAML: #{e.message}")
  end
end

ci = YAML.load_file(CI_PATH)
release = YAML.load_file(RELEASE_PATH)
manifest = JSON.parse(File.read(MANIFEST_PATH))

def matrix_targets(job, target_key = 'target')
  entries = job.dig('strategy', 'matrix', 'include')
  return [] unless entries.is_a?(Array)

  entries.map { |entry| entry[target_key] }.compact
end

def require_job(job, name)
  return job if job.is_a?(Hash)

  error("CI job #{name} is missing")
  {}
end

def step_named(job, name)
  Array(job['steps']).find { |step| step['name'] == name }
end

def job_commands(job)
  Array(job['steps']).map { |step| step['run'] }.compact.join("\n")
end

def require_step_commands(step, label, commands)
  return unless step

  run = step['run'].to_s
  commands.each do |command|
    error("#{label} must run #{command}") unless run.include?(command)
  end
end

jobs = ci.fetch('jobs', {})

required_ci_jobs = %w[
  workflow-contract
  resolve-runners
  check
  rust-lint
  rust-test
  rust-coverage
  rust-perf
  msrv
  backends
  build-cli
  build-cli-universal
  vscode-e2e
  package-vscode
  validate-artifacts
]
required_ci_jobs.each do |job_name|
  error("CI job #{job_name} is missing") unless jobs[job_name].is_a?(Hash)
end

contract_job = require_job(jobs['workflow-contract'], 'workflow-contract')
resolve_runners_job = require_job(jobs['resolve-runners'], 'resolve-runners')
check_job = require_job(jobs['check'], 'check')
rust_lint_job = require_job(jobs['rust-lint'], 'rust-lint')
rust_test_job = require_job(jobs['rust-test'], 'rust-test')
rust_perf_job = require_job(jobs['rust-perf'], 'rust-perf')
msrv_job = require_job(jobs['msrv'], 'msrv')
backends_job = require_job(jobs['backends'], 'backends')
cli_job = require_job(jobs['build-cli'], 'build-cli')
universal_cli_job = require_job(jobs['build-cli-universal'], 'build-cli-universal')
vsix_job = require_job(jobs['package-vscode'], 'package-vscode')
e2e_job = require_job(jobs['vscode-e2e'], 'vscode-e2e')

resolved_full_matrix = "needs.resolve-runners.outputs.full_matrix == 'true'"
resolver_outputs = resolve_runners_job['outputs'] || {}
unless resolver_outputs['full_matrix'].to_s.include?('steps.matrix.outputs.full_matrix')
  error('resolve-runners must expose the resolved full_matrix output')
end
matrix_scope = step_named(resolve_runners_job, 'Resolve matrix scope')
unless matrix_scope
  error('resolve-runners must contain a Resolve matrix scope step')
else
  scope_condition = matrix_scope.dig('env', 'RUN_FULL_MATRIX').to_s
  [
    "github.event_name == 'push'",
    "github.event_name == 'workflow_dispatch'",
    'inputs.full_matrix'
  ].each do |fragment|
    unless scope_condition.include?(fragment)
      error("Resolve matrix scope must include #{fragment}")
    end
  end
  require_step_commands(
    matrix_scope,
    'Resolve matrix scope',
    ['full_matrix=true', 'full_matrix=false']
  )
end

contract_commands = job_commands(contract_job)
error('workflow-contract must run actionlint') unless
  contract_commands.include?('rhysd/actionlint')
error('workflow-contract must run verify-release-contract.rb') unless
  contract_commands.include?('verify-release-contract.rb')
error('workflow-contract must run verify-release-artifacts.py --validate-manifest') unless
  contract_commands.include?('verify-release-artifacts.py --validate-manifest')
error('workflow-contract must run verify-versions.py') unless
  contract_commands.include?('verify-versions.py')

check_commands = job_commands(check_job)
[
  'pnpm install --frozen-lockfile',
  'cargo build --locked --release -p tsp-lsp --bin tsp-lsp',
  'pnpm exec eslint .',
  'pnpm exec vp run typecheck',
  'pnpm exec vp run test'
].each do |command|
  error("check job must run #{command}") unless check_commands.include?(command)
end

rust_lint_commands = job_commands(rust_lint_job)
[
  'cargo fmt --all -- --check',
  'cargo clippy --workspace --all-targets -- -D warnings'
].each do |command|
  error("rust-lint must run #{command}") unless rust_lint_commands.include?(command)
end

rust_test_commands = job_commands(rust_test_job)
expected_rust_test =
  'cargo test -p tsp-diagnostics -p tsp-syntax -p tsp-sema -p tsp-ir -p tsp-macro -p tsp-lsp ' \
  '--all-targets --no-fail-fast'
unless rust_test_commands.include?(expected_rust_test)
  error("rust-test must run #{expected_rust_test}")
end

rust_coverage_job = require_job(jobs['rust-coverage'], 'rust-coverage')
rust_coverage_upload = step_named(rust_coverage_job, 'Upload HTML coverage report')
if rust_coverage_upload
  upload_with = rust_coverage_upload['with'] || {}
  error('rust-coverage artifact name must be rust-coverage-report') unless
    upload_with['name'] == 'rust-coverage-report'
  error('rust-coverage artifact path must upload the HTML report') unless
    upload_with['path'] == 'target/llvm-cov/html'
  error('rust-coverage upload must fail when the artifact is missing') unless
    upload_with['if-no-files-found'] == 'error'
else
  error('rust-coverage must contain an Upload HTML coverage report step')
end

rust_perf_commands = job_commands(rust_perf_job)
unless rust_perf_commands.include?('cargo test -p tsp-macro --release --test perf_regression -- --nocapture')
  error('rust-perf must run cargo test -p tsp-macro --release --test perf_regression -- --nocapture')
end

backends_entries = backends_job.dig('strategy', 'matrix', 'include') || []
backends_names = backends_entries.map { |entry| entry['name'] }
unless backends_names.sort == %w[linux-x64 macos-arm64 windows-x64].sort
  error("backends matrix must contain linux-x64, macos-arm64, windows-x64, got: #{backends_names.join(', ')}")
end
backends_commands = job_commands(backends_job)
[
  'cargo test -p tsp-backend-js --all-targets --no-fail-fast',
  'cargo test -p tsp-backend-c --all-targets --no-fail-fast',
  'cargo test -p tsp-cli --all-targets --no-fail-fast',
  'apt-get install -y clang'
].each do |command|
  error("backends job must run #{command}") unless backends_commands.include?(command)
end
unless Array(backends_job['steps']).any? do |step|
  step['run'].to_s.include?('clang') && step['if'].to_s.include?('runner.os')
end
  error('backends must install clang for non-Windows runners')
end

cargo_manifest = File.read(File.join(ROOT, 'Cargo.toml'))
unless cargo_manifest.match?(/^rust-version = "1\.95"$/)
  error('workspace Cargo.toml must declare rust-version = "1.95"')
end
%w[
  crates/tsp-cli/Cargo.toml
  crates/tsp-diagnostics/Cargo.toml
  crates/tsp-syntax/Cargo.toml
  crates/tsp-sema/Cargo.toml
  crates/tsp-ir/Cargo.toml
  crates/tsp-macro/Cargo.toml
  crates/tsp-backend-js/Cargo.toml
  crates/tsp-backend-c/Cargo.toml
  crates/tsp-lsp/Cargo.toml
].each do |relative_path|
  manifest_path = File.join(ROOT, relative_path)
  next if File.read(manifest_path).include?('rust-version.workspace = true')

  error("#{relative_path} must inherit the workspace rust-version")
end

msrv_steps = Array(msrv_job['steps'])
msrv_toolchain = msrv_steps.find do |step|
  step['uses'] == 'dtolnay/rust-toolchain@1.95.0'
end
error('msrv job must install Rust 1.95.0') unless msrv_toolchain
msrv_check = step_named(msrv_job, 'Check workspace on MSRV')
unless msrv_check && msrv_check['run'].to_s.include?(
  'cargo check --locked --workspace --all-targets'
)
  error('msrv job must check the locked workspace on Rust 1.95.0')
end

linux_gnu_baselines = {
  'x86_64-unknown-linux-gnu' => '2.17',
  'aarch64-unknown-linux-gnu' => '2.17',
  'armv7-unknown-linux-gnueabihf' => '2.17',
  'powerpc64le-unknown-linux-gnu' => '2.19',
  's390x-unknown-linux-gnu' => '2.17',
  'riscv64gc-unknown-linux-gnu' => '2.34',
  'loongarch64-unknown-linux-gnu' => '2.36'
}

cli_targets = matrix_targets(cli_job)
vsix_targets = matrix_targets(vsix_job)

error('build-cli must contain exactly 24 matrix targets') unless cli_targets.length == 24
error('package-vscode must contain exactly 9 targets') unless vsix_targets.length == 9
error('build-cli targets must be unique') unless cli_targets.uniq.length == cli_targets.length
error('package-vscode targets must be unique') unless vsix_targets.uniq.length == vsix_targets.length
error('package-vscode must not include a web target') if vsix_targets.include?('web')
error('build-cli must include both WASI targets') unless
  %w[wasm32-wasip1-threads wasm32-wasip1].all? { |target| cli_targets.include?(target) }

cli_entries = cli_job.dig('strategy', 'matrix', 'include') || []
cli_entries.each do |entry|
  target = entry['target']
  unless [true, false].include?(entry['test'])
    error("#{target} must set test to true or false")
    next
  end
  next unless entry['test'] == false

  reason = entry['test_skip_reason'].to_s.strip
  error("#{target} must provide test_skip_reason when test is false") if reason.empty?
end

expected_cli_execution_targets = %w[
  aarch64-apple-darwin
  x86_64-apple-darwin
  x86_64-pc-windows-msvc
  x86_64-pc-windows-gnu
  aarch64-pc-windows-msvc
  i686-pc-windows-msvc
  x86_64-unknown-linux-gnu
  x86_64-unknown-linux-musl
]
expected_cli_build_only_targets = %w[
  aarch64-unknown-linux-gnu
  armv7-unknown-linux-gnueabihf
  powerpc64le-unknown-linux-gnu
  s390x-unknown-linux-gnu
  riscv64gc-unknown-linux-gnu
  loongarch64-unknown-linux-gnu
  aarch64-unknown-linux-musl
  armv7-unknown-linux-musleabihf
  aarch64-linux-android
  armv7-linux-androideabi
  aarch64-unknown-linux-ohos
  x86_64-unknown-linux-ohos
  x86_64-unknown-freebsd
  aarch64-unknown-freebsd
  wasm32-wasip1-threads
  wasm32-wasip1
]
actual_execution_targets = cli_entries.select { |entry| entry['test'] == true }.map do |entry|
  entry['target']
end
actual_build_only_targets = cli_entries.select { |entry| entry['test'] == false }.map do |entry|
  entry['target']
end
unless actual_execution_targets.sort == expected_cli_execution_targets.sort
  error(
    'build-cli executable target set differs from the smoke contract: ' \
    "#{actual_execution_targets.sort.join(', ')}"
  )
end
unless actual_build_only_targets.sort == expected_cli_build_only_targets.sort
  error(
    'build-cli build-only target set differs from the cross-compile contract: ' \
    "#{actual_build_only_targets.sort.join(', ')}"
  )
end

cli_steps = Array(cli_job['steps'])
unless cli_job['runs-on'].to_s.include?(resolved_full_matrix)
  error('build-cli runner selection must use the resolved full_matrix output')
end
cli_steps.each_with_index do |step, index|
  condition = step['if'].to_s
  next if condition.include?('matrix.core == true') &&
          condition.include?(resolved_full_matrix)

  label = step['name'] || step['uses'] || "step #{index + 1}"
  error("build-cli #{label} must select core targets or the resolved full matrix")
end
test_step = cli_steps.find { |step| step['name'] == 'Test CLI' }
unless test_step
  error('build-cli must contain a Test CLI step')
else
  require_step_commands(
    test_step,
    'Test CLI',
    ['--version', 'parse', 'check', 'ir', 'examples/hello.tsp']
  )
  unless test_step['if'].to_s.include?('matrix.test')
    error('Test CLI must only run for matrix.test targets')
  end
end

unix_smoke = step_named(cli_job, 'Smoke CLI on Unix absolute paths')
unless unix_smoke
  error('build-cli must contain a Smoke CLI on Unix absolute paths step')
else
  condition = unix_smoke['if'].to_s
  unless condition.include?('matrix.test') && condition.include?("runner.os != 'Windows'")
    error('Unix CLI smoke must only run for native non-Windows matrix.test targets')
  end
  error('Unix CLI smoke must use bash') unless unix_smoke['shell'] == 'bash'
  require_step_commands(
    unix_smoke,
    'Unix CLI smoke',
    ['--version', 'parse', 'check', 'ir', 'mktemp', 'absolute path smoke']
  )
end

windows_smoke = step_named(cli_job, 'Smoke CLI on Windows drive paths')
unless windows_smoke
  error('build-cli must contain a Smoke CLI on Windows drive paths step')
else
  condition = windows_smoke['if'].to_s
  unless condition.include?('matrix.test') && condition.include?("runner.os == 'Windows'")
    error('Windows CLI smoke must only run for native Windows matrix.test targets')
  end
  error('Windows CLI smoke must use pwsh') unless windows_smoke['shell'] == 'pwsh'
  require_step_commands(
    windows_smoke,
    'Windows CLI smoke',
    [
      '--version',
      'parse',
      'check',
      'ir',
      '$env:GITHUB_WORKSPACE',
      '$env:RUNNER_TEMP',
      'GetFullPath',
      './dep',
      'Push-Location'
    ]
  )
end

skip_step = cli_steps.find { |step| step['name'] == 'Report skipped CLI execution' }
unless skip_step && skip_step['run'].to_s.include?('matrix.test_skip_reason')
  error('build-cli must report skipped CLI execution with test_skip_reason')
end

cli_upload = cli_steps.find { |step| step['name'] == 'Upload CLI artifact' }
if cli_upload
  upload_with = cli_upload['with'] || {}
  error('build-cli artifact name must be tsp-cli-${matrix.target}') unless
    upload_with['name'] == 'tsp-cli-${{ matrix.target }}'
  cli_upload_path = upload_with['path'].to_s
  [
    'target/${{ matrix.target }}/release/tsp${{ env.CLI_BINARY_SUFFIX }}',
    'target/${{ matrix.target }}/release/tsp-lsp${{ env.CLI_BINARY_SUFFIX }}',
    'target/${{ matrix.target }}/release/lib/${{ env.RUNTIME_LIBRARY_NAME }}'
  ].each do |expected_path|
    error("build-cli artifact path must upload #{expected_path}") unless
      cli_upload_path.include?(expected_path)
  end
  expected_suffix = "${{ contains(matrix.target, '-windows-') && '.exe' || " \
                    "startsWith(matrix.target, 'wasm32-wasi') && '.wasm' || '' }}"
  error('CLI_BINARY_SUFFIX must select .exe on Windows and .wasm on WASI') unless
    cli_job.dig('env', 'CLI_BINARY_SUFFIX') == expected_suffix
  runtime_name = cli_job.dig('env', 'RUNTIME_LIBRARY_NAME').to_s
  %w[tsp_runtime.lib libtsp_runtime.a].each do |fragment|
    error("CLI RUNTIME_LIBRARY_NAME must select #{fragment}") unless
      runtime_name.include?(fragment)
  end
  error('build-cli upload must fail when the artifact is missing') unless
    upload_with['if-no-files-found'] == 'error'
else
  error('build-cli must contain an Upload CLI artifact step')
end

runtime_build = step_named(cli_job, 'Build Rust runtime')
unless runtime_build &&
       runtime_build['run'].to_s.include?(
         'cargo build --locked --profile runtime-release -p tsp-runtime'
       ) &&
       runtime_build['run'].to_s.include?('--target')
  error('build-cli must build tsp-runtime with the runtime-release profile')
end
runtime_build_zig = step_named(cli_job, 'Build Rust runtime with Zig')
unless runtime_build_zig &&
       runtime_build_zig['run'].to_s.include?(
         'cargo zigbuild --locked --profile runtime-release -p tsp-runtime'
       ) &&
       runtime_build_zig['run'].to_s.include?('--target')
  error('build-cli must build tsp-runtime with Zig for zig targets')
end
runtime_stage = step_named(cli_job, 'Stage Rust runtime library')
unless runtime_stage &&
       runtime_stage['run'].to_s.include?('target/$CLI_TARGET/runtime-release') &&
       runtime_stage['run'].to_s.include?('target/$CLI_TARGET/release/lib') &&
       runtime_stage['run'].to_s.include?('RUNTIME_LIBRARY_NAME')
  error('build-cli must stage the runtime static library under release/lib')
end

universal_steps = Array(universal_cli_job['steps'])
universal_create = universal_steps.find { |step| step['name'] == 'Create universal CLI' }
unless universal_create
  error('build-cli-universal must contain a Create universal CLI step')
else
  universal_commands = universal_create['run'].to_s
  [
    'lipo -create',
    'dist/tsp-universal-apple-darwin',
    'dist/tsp-lsp-universal-apple-darwin',
    'dist/lib/libtsp_runtime.a',
    'release/lib/libtsp_runtime.a',
    '--version',
    'parse',
    'check',
    'ir',
    'examples/hello.tsp'
  ].each do |fragment|
    error("Create universal CLI must include #{fragment}") unless universal_commands.include?(fragment)
  end
end

universal_smoke = universal_steps.find do |step|
  step['name'] == 'Smoke universal CLI absolute paths'
end
unless universal_smoke
  error('build-cli-universal must contain a Smoke universal CLI absolute paths step')
else
  require_step_commands(
    universal_smoke,
    'Universal CLI smoke',
    ['--version', 'parse', 'check', 'ir', 'mktemp', 'absolute path smoke']
  )
end

universal_upload = universal_steps.find do |step|
  step['name'] == 'Upload universal CLI artifact'
end
if universal_upload
  upload_with = universal_upload['with'] || {}
  error('universal CLI artifact name is incorrect') unless
    upload_with['name'] == 'tsp-cli-universal-apple-darwin'
  universal_path = upload_with['path'].to_s
  [
    'dist/tsp-universal-apple-darwin',
    'dist/tsp-lsp-universal-apple-darwin',
    'dist/lib/libtsp_runtime.a'
  ].each do |expected_path|
    error("universal CLI artifact path must upload #{expected_path}") unless
      universal_path.include?(expected_path)
  end
  error('universal CLI upload must fail when the artifact is missing') unless
    upload_with['if-no-files-found'] == 'error'
else
  error('build-cli-universal must contain an Upload universal CLI artifact step')
end

linux_gnu_baselines.each do |target, baseline|
  entry = cli_entries.find { |candidate| candidate['target'] == target }
  unless entry
    error("build-cli is missing Linux GNU target #{target}")
    next
  end
  error("#{target} must set zig: true") unless entry['zig'] == true
  error("#{target} must set glibc: #{baseline}") unless entry['glibc'] == baseline
  expected_zig_target = "#{target}.#{baseline}"
  unless entry['zig_target'] == expected_zig_target
    error("#{target} must set zig_target: #{expected_zig_target}")
  end
  error("#{target} must not use a host linker") if entry['linker']
end

vsix_needs = Array(vsix_job['needs'])
error('package-vscode must need resolve-runners') unless vsix_needs.include?('resolve-runners')
error('package-vscode must need build-cli') unless vsix_needs.include?('build-cli')
error('package-vscode must need check') unless vsix_needs.include?('check')
vsix_if = vsix_job['if'].to_s
error('package-vscode must be gated by full_matrix') unless vsix_if.include?(resolved_full_matrix)

platform_mapping = begin
  source = <<~'JS'
    import { VSCODE_TARGET_RUST_TARGETS } from './packages/vscode/scripts/platform.mjs'
    console.log(JSON.stringify(VSCODE_TARGET_RUST_TARGETS))
  JS
  stdout, stderr, status = Open3.capture3(
    'node',
    '--input-type=module',
    '-e',
    source,
    chdir: ROOT
  )
  unless status.success?
    error("platform.mjs export could not be loaded: #{stderr.strip}")
    {}
  else
    begin
      parsed = JSON.parse(stdout)
      parsed.is_a?(Hash) ? parsed : {}
    rescue JSON::ParserError => e
      error("platform.mjs export is not valid JSON: #{e.message}")
      {}
    end
  end
rescue SystemCallError => e
  error("platform.mjs export could not be loaded: #{e.message}")
  {}
end
error('platform.mjs must define 9 VS Code targets') unless platform_mapping.length == 9

vsix_entries = vsix_job.dig('strategy', 'matrix', 'include') || []
vsix_entries.each do |entry|
  target = entry['target']
  rust_target = entry['rust_target']
  expected_rust_target = platform_mapping[target]
  unless expected_rust_target
    error("VSIX #{target} is not defined in platform.mjs")
    next
  end
  unless rust_target == expected_rust_target
    error("VSIX #{target} must map to #{expected_rust_target}, got #{rust_target.inspect}")
  end
  unless cli_targets.include?(rust_target)
    error("VSIX #{target} uses #{rust_target}, which is not in build-cli")
  end
end
unless vsix_targets.sort == platform_mapping.keys.sort
  error(
    'package-vscode targets must match platform.mjs: ' \
    "#{vsix_targets.sort.join(', ')}"
  )
end

vsix_download = step_named(vsix_job, 'Download CLI and LSP binaries')
unless vsix_download &&
       vsix_download.dig('with', 'name') == 'tsp-cli-${{ matrix.rust_target }}' &&
       vsix_download.dig('with', 'path') == 'target/${{ matrix.rust_target }}/release'
  error(
    'package-vscode must download tsp-cli-${matrix.rust_target} ' \
    'into target/${matrix.rust_target}/release'
  )
end

vsix_package = step_named(vsix_job, 'Package VSIX')
unless vsix_package &&
       vsix_package['run'].to_s.include?('tsp-vscode#package:platform')
  error('package-vscode must run tsp-vscode#package:platform')
end

vsix_verify = step_named(vsix_job, 'Verify VSIX layout')
unless vsix_verify
  error('package-vscode must verify the VSIX layout')
else
  require_step_commands(
    vsix_verify,
    'Verify VSIX layout',
    [
      'verify-release-artifacts.py',
      ' vsix ',
      '${{ matrix.target }}',
      'packages/vscode/tsp-vscode-${{ matrix.target }}.vsix'
    ]
  )
end

vsix_upload = step_named(vsix_job, 'Upload VSIX')
if vsix_upload
  upload_with = vsix_upload['with'] || {}
  error('VSIX artifact name must be vsix-${matrix.target}') unless
    upload_with['name'] == 'vsix-${{ matrix.target }}'
  error('VSIX artifact path is incorrect') unless
    upload_with['path'] == 'packages/vscode/tsp-vscode-${{ matrix.target }}.vsix'
  error('VSIX upload must fail when the artifact is missing') unless
    upload_with['if-no-files-found'] == 'error'
else
  error('package-vscode must contain an Upload VSIX step')
end

e2e_steps = Array(e2e_job['steps'])
unless e2e_steps.any? { |step| step['run'].to_s.include?('apt-get install -y xvfb') }
  error('vscode-e2e must install Xvfb on Linux')
end
e2e_run = step_named(e2e_job, 'Run Extension Host E2E')
unless e2e_run && e2e_run['run'].to_s.include?('vp run tsp-vscode#test:e2e')
  error('vscode-e2e must run the tsp-vscode#test:e2e Vite+ task')
end

validate_job = jobs['validate-artifacts']
unless validate_job
  error('CI job validate-artifacts is missing')
else
  validate_needs = Array(validate_job['needs'])
  %w[
    resolve-runners
    build-cli
    build-cli-universal
    package-vscode
  ].each do |needed|
    error("validate-artifacts must need #{needed}") unless validate_needs.include?(needed)
  end

  download = step_named(validate_job, 'Download all CI artifacts')
  unless download && download.dig('with', 'path') == 'ci-artifacts'
    error('validate-artifacts must download all CI artifacts into ci-artifacts')
  end

  validate_commands = job_commands(validate_job)
  unless validate_commands.include?('verify-release-artifacts.py downloaded --root ci-artifacts')
    error('validate-artifacts must run verify-release-artifacts.py downloaded --root ci-artifacts')
  end
  unless validate_job['if'].to_s.include?(resolved_full_matrix)
    error('validate-artifacts must run whenever the resolved full matrix is enabled')
  end
end

jobs.each do |job_name, job|
  next unless job.is_a?(Hash)

  Array(job['steps']).each do |step|
    next unless step['uses'].to_s.start_with?('actions/upload-artifact')

    artifact_name = step.dig('with', 'name').to_s
    next if artifact_name.start_with?('tsp-cli-', 'vsix-')
    next if job_name == 'rust-coverage' && artifact_name == 'rust-coverage-report'

    error("CI job #{job_name} uploads unexpected artifact #{artifact_name.inspect}")
  end
end

expected_cli = (cli_targets + ['universal-apple-darwin']).map { |target| "tsp-cli-#{target}" }
expected_vsix = vsix_targets.map { |target| "vsix-#{target}" }

unless manifest.keys.sort == %w[cli vsix]
  error("release manifest must contain only cli and vsix, got: #{manifest.keys.sort.join(', ')}")
end

{
  'cli' => expected_cli,
  'vsix' => expected_vsix
}.each do |kind, expected|
  actual = manifest[kind]
  unless actual.is_a?(Array)
    error("#{kind} must be a JSON array")
    next
  end
  missing = expected - actual
  unexpected = actual - expected
  error("#{kind} manifest is missing: #{missing.join(', ')}") unless missing.empty?
  error("#{kind} manifest has unexpected entries: #{unexpected.join(', ')}") unless unexpected.empty?
  error("#{kind} manifest contains duplicates") unless actual.uniq.length == actual.length
end

error('cli manifest must contain 25 entries') unless manifest['cli']&.length == 25
error('vsix manifest must contain 9 entries') unless manifest['vsix']&.length == 9

release_jobs = release.fetch('jobs', {})
%w[validate stage release].each do |name|
  error("release job #{name} is missing") unless release_jobs[name]
end
error('release must not publish npm packages') if release_jobs.key?('publish-npm')

release_validate_job = release_jobs['validate'] || {}
unless Array(release_validate_job['steps']).any? do |step|
  step['run'].to_s.include?('verify-release-artifacts.py --validate-manifest')
end
  error('release validate must run verify-release-artifacts.py --validate-manifest')
end
unless Array(release_validate_job['steps']).any? do |step|
  step['run'].to_s.include?('verify-release-contract.rb')
end
  error('release validate must run verify-release-contract.rb')
end

release_metadata = step_named(
  release_validate_job,
  'Validate tag and package versions'
)
unless release_metadata
  error('release validate must validate tag and package versions')
else
  metadata_commands = release_metadata['run'].to_s
  error('release metadata must run verify-versions.py --tag') unless
    metadata_commands.include?('verify-versions.py') &&
    metadata_commands.include?('--tag')
  version_script = File.read(VERSION_SCRIPT_PATH)
  [
    'Cargo.toml',
    'package.json',
    'packages/language-server/package.json',
    'packages/vscode/package.json'
  ].each do |manifest_path|
    error("version verifier must validate #{manifest_path}") unless
      version_script.include?(manifest_path)
  end
  unless metadata_commands.include?('${version%%+*}')
    error('prerelease detection must ignore SemVer build metadata')
  end
end

main_ancestry = step_named(release_validate_job, 'Verify release commit is on main')
unless main_ancestry
  error('release validate must verify the release commit is reachable from main')
else
  require_step_commands(
    main_ancestry,
    'Release main ancestry check',
    ['compare/', '...main', '.status', 'ahead', 'identical']
  )
end

ci_wait = step_named(release_validate_job, 'Wait for successful CI run')
unless ci_wait
  error('release validate must wait for a successful CI run')
else
  ci_wait_commands = ci_wait['run'].to_s
  %w[
    .event
    .head_branch
    "push"
    "workflow_dispatch"
    "main"
    Validate release artifacts
    /jobs?per_page=100
    $1 == "completed" && $2 == "success"
  ].each do |fragment|
    unless ci_wait_commands.include?(fragment)
      error("CI run selection must include #{fragment}")
    end
  end
  expected_selector =
    'select((.event == "push" and .head_branch == "main") or ' \
    '.event == "workflow_dispatch")'
  unless ci_wait_commands.include?(expected_selector)
    error('automatic CI lookup must accept main pushes and workflow_dispatch runs')
  end
  unless ci_wait_commands.include?('head_sha=$TARGET_SHA&per_page=30')
    error('automatic CI lookup must query runs for the exact release commit')
  end
end

unless release_validate_job.fetch('outputs', {}).keys.sort ==
       %w[ci_run_id dry_run prerelease tag version]
  error('release validate outputs must be ci_run_id, dry_run, prerelease, tag, version')
end

stage_job = release_jobs['stage'] || {}
stage_steps = Array(stage_job['steps'])
stage_commands = stage_steps.map { |step| step['run'] }.compact.join("\n")
error('release stage must run verify-release-artifacts.py downloaded') unless stage_commands.include?('verify-release-artifacts.py downloaded')
error('release stage must run verify-release-artifacts.py staged') unless stage_commands.include?('verify-release-artifacts.py staged')
error('release stage must validate SHA256SUMS completeness') unless
  stage_commands.include?('verify-release-artifacts.py checksums')

package_cli_step = step_named(stage_job, 'Package CLI release assets')
unless package_cli_step
  error('release stage must package CLI release assets')
else
  package_cli_commands = package_cli_step['run'].to_s
  [
    'tsp-lsp-universal-apple-darwin',
    'tsp-lsp.exe',
    'tsp-lsp.wasm',
    "'tsp-lsp'",
    'libtsp_runtime.a',
    'tsp_runtime.lib',
    "f'lib/{name}'",
    'runtime_member(target)'
  ].each do |fragment|
    error("release stage CLI packaging must include #{fragment}") unless
      package_cli_commands.include?(fragment)
  end
end

stage_vsix = step_named(stage_job, 'Stage VSIX packages')
unless stage_vsix && stage_vsix['run'].to_s.include?('ci-artifacts/vsix-*')
  error('release stage must stage VSIX packages from ci-artifacts/vsix-*')
end

checksum_step = step_named(stage_job, 'Create release checksums')
unless checksum_step &&
       checksum_step['run'].to_s.include?("-printf '%f\\0'")
  error('release checksum generation must emit basenames without ./ prefixes')
end

stage_downloads = stage_steps.select do |step|
  step['uses'] == 'actions/download-artifact@v8'
end
if stage_downloads.length != 1
  error('release stage must download the CI artifact set exactly once')
elsif stage_downloads.first.dig('with', 'run-id').to_s.empty?
  error('release stage must download artifacts from the validated CI run')
end

stage_uploads = stage_steps.select do |step|
  step['uses'].to_s.start_with?('actions/upload-artifact')
end
stage_upload_names = stage_uploads.map { |step| step.dig('with', 'name') }
unless stage_upload_names == ['release-assets']
  error("release stage must upload only release-assets, got: #{stage_upload_names.inspect}")
end

release_job = release_jobs['release'] || {}
release_needs = Array(release_job['needs'])
%w[validate stage].each do |needed|
  error("release must need #{needed}") unless release_needs.include?(needed)
end
error('release must not need publish-npm') if release_needs.include?('publish-npm')

release_steps = Array(release_job['steps'])
release_download = step_named(release_job, 'Download release assets')
unless release_download && release_download.dig('with', 'name') == 'release-assets'
  error('release must download the release-assets artifact')
end
format_index = release_steps.index do |step|
  step['run'].to_s.include?('verify-release-artifacts.py staged --root release --require-checksum')
end
checksum_index = release_steps.index do |step|
  step['run'].to_s.include?('sha256sum -c SHA256SUMS')
end
create_index = release_steps.index { |step| step['name'] == 'Create GitHub Release' }
unless format_index && create_index && format_index < create_index
  error('release must validate downloaded artifact formats before creating GitHub Release')
end
unless checksum_index && create_index && checksum_index < create_index
  error('release must verify SHA256SUMS before creating GitHub Release')
end

unless $errors.empty?
  warn $errors.map { |message| "error: #{message}" }.join("\n")
  exit 1
end

puts 'Release workflow contract passed: 25 CLI (9 native smoke, 16 build-only), 9 VSIX.'
