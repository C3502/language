#!/usr/bin/env ruby
# frozen_string_literal: true

require 'json'
require 'yaml'

ROOT = File.expand_path('../../..', __dir__)
CI_PATH = File.join(ROOT, '.github', 'workflows', 'CI.yml')
RELEASE_PATH = File.join(ROOT, '.github', 'workflows', 'release.yml')
MANIFEST_PATH = File.join(ROOT, '.github', 'release-artifacts.json')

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

def require_step_commands(step, label, commands)
  return unless step

  run = step['run'].to_s
  commands.each do |command|
    error("#{label} must run #{command}") unless run.include?(command)
  end
end

jobs = ci.fetch('jobs', {})
contract_job = require_job(jobs['workflow-contract'], 'workflow-contract')
cli_job = require_job(jobs['build-cli'], 'build-cli')
universal_cli_job = require_job(jobs['build-cli-universal'], 'build-cli-universal')
native_job = require_job(jobs['build-native'], 'build-native')
vsix_job = require_job(jobs['package-vscode'], 'package-vscode')
e2e_job = require_job(jobs['vscode-e2e'], 'vscode-e2e')
msrv_job = require_job(jobs['msrv'], 'msrv')

contract_commands = Array(contract_job['steps']).map { |step| step['run'] }.compact.join("\n")
error('workflow-contract must run verify-release-contract.rb') unless
  contract_commands.include?('verify-release-contract.rb')
error('workflow-contract must run verify-release-artifacts.py manifest') unless
  contract_commands.include?('verify-release-artifacts.py manifest')

cli_targets = matrix_targets(cli_job)
native_targets = matrix_targets(native_job)
vsix_targets = matrix_targets(vsix_job)

error('build-cli must contain exactly 24 matrix targets') unless cli_targets.length == 24
error('build-native must contain exactly 24 matrix targets') unless native_targets.length == 24
error('package-vscode must contain exactly 10 targets') unless vsix_targets.length == 10
error('build-cli targets must be unique') unless cli_targets.uniq.length == cli_targets.length
error('build-native targets must be unique') unless native_targets.uniq.length == native_targets.length
error('package-vscode targets must be unique') unless vsix_targets.uniq.length == vsix_targets.length
error('build-cli targets must match build-native targets') unless cli_targets.sort == native_targets.sort
error('build-native must include both WASI targets') unless
  %w[wasm32-wasip1-threads wasm32-wasip1].all? { |target| native_targets.include?(target) }

expected_cli_targets = cli_targets + ['universal-apple-darwin']
expected_native_targets = native_targets + ['universal-apple-darwin']
expected_cli = expected_cli_targets.map { |target| "tsp-cli-#{target}" }
expected_napi = expected_native_targets.map { |target| "bindings-#{target}" }
expected_vsix = vsix_targets.map { |target| "vsix-#{target}" }

{
  'cli' => expected_cli,
  'napi' => expected_napi,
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
error('napi manifest must contain 25 entries') unless manifest['napi']&.length == 25
error('vsix manifest must contain 10 entries') unless manifest['vsix']&.length == 10
error('support must be exactly ["tsp-native-loader"]') unless manifest['support'] == ['tsp-native-loader']

cargo_manifest = File.read(File.join(ROOT, 'Cargo.toml'))
unless cargo_manifest.match?(/^rust-version = "1\.95"$/)
  error('workspace Cargo.toml must declare rust-version = "1.95"')
end
%w[
  crates/tsp-cli/Cargo.toml
  crates/tsp-core/Cargo.toml
  crates/tsp-lsp/Cargo.toml
  crates/tsp-napi/Cargo.toml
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
    'build-cli executable target set differs from the native smoke contract: ' \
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
test_step = cli_steps.find { |step| step['name'] == 'Test CLI' }
unless test_step
  error('build-cli must contain a Test CLI step')
else
  require_step_commands(test_step, 'Test CLI', %w[--version parse resolve check])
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
    ['--version', 'parse', 'resolve', 'check', 'mktemp', 'absolute path smoke']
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
      'resolve',
      'check',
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
  error('build-cli artifact path must use the target release binary and CLI_BINARY_SUFFIX') unless
    upload_with['path'] == 'target/${{ matrix.target }}/release/tsp${{ env.CLI_BINARY_SUFFIX }}'
  expected_suffix = "${{ contains(matrix.target, '-windows-') && '.exe' || " \
                    "startsWith(matrix.target, 'wasm32-wasi') && '.wasm' || '' }}"
  error('CLI_BINARY_SUFFIX must select .exe on Windows and .wasm on WASI') unless
    cli_job.dig('env', 'CLI_BINARY_SUFFIX') == expected_suffix
  error('build-cli upload must fail when the artifact is missing') unless
    upload_with['if-no-files-found'] == 'error'
else
  error('build-cli must contain an Upload CLI artifact step')
end

universal_steps = Array(universal_cli_job['steps'])
universal_create = universal_steps.find { |step| step['name'] == 'Create universal CLI' }
unless universal_create
  error('build-cli-universal must contain a Create universal CLI step')
else
  universal_commands = universal_create['run'].to_s
  %w[--version parse resolve check].each do |command|
    error("Create universal CLI must run #{command}") unless universal_commands.include?(command)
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
    ['--version', 'parse', 'resolve', 'check', 'mktemp', 'absolute path smoke']
  )
end

universal_upload = universal_steps.find do |step|
  step['name'] == 'Upload universal CLI artifact'
end
if universal_upload
  upload_with = universal_upload['with'] || {}
  error('universal CLI artifact name is incorrect') unless
    upload_with['name'] == 'tsp-cli-universal-apple-darwin'
  error('universal CLI artifact path is incorrect') unless
    upload_with['path'] == 'dist/tsp-universal-apple-darwin'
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

needs = Array(vsix_job['needs'])
error('package-vscode must need build-native') unless needs.include?('build-native')
error('package-vscode must need check') unless needs.include?('check')

e2e_steps = Array(e2e_job['steps'])
unless e2e_steps.any? { |step| step['run'].to_s.include?('apt-get install -y xvfb') }
  error('vscode-e2e must install Xvfb on Linux')
end
e2e_run = step_named(e2e_job, 'Run Extension Host E2E')
unless e2e_run && e2e_run['run'].to_s.include?('vp run tsp-vscode#test:e2e')
  error('vscode-e2e must run the tsp-vscode#test:e2e Vite+ task')
end

gnu_configure = step_named(native_job, 'Configure Windows GNU Node')
unless gnu_configure
  error('build-native must configure Windows GNU Node')
else
  gnu_setup = gnu_configure['run'].to_s
  %w[libnode.dll libnode.dll.a LIBNODE_PATH LIBPATH GITHUB_PATH].each do |fragment|
    error("Windows GNU setup must include #{fragment}") unless gnu_setup.include?(fragment)
  end
  unless gnu_configure['if'].to_s.include?('x86_64-pc-windows-gnu')
    error('Windows GNU setup must only run for x86_64-pc-windows-gnu')
  end
end

gnu_build = step_named(native_job, 'Build Windows GNU native binding')
unless gnu_build
  error('build-native must build the Windows GNU binding explicitly')
else
  gnu_env = gnu_build['env'] || {}
  unless gnu_build['if'].to_s.include?('x86_64-pc-windows-gnu')
    error('Windows GNU build must only run for x86_64-pc-windows-gnu')
  end
  %w[LIBNODE_PATH LIBPATH RUSTFLAGS].each do |name|
    error("Windows GNU build must set #{name}") if gnu_env[name].to_s.empty?
  end
  unless gnu_env['LIBNODE_PATH'].to_s.include?('packages\\native\\.libnode')
    error('Windows GNU build LIBNODE_PATH must point at packages/native/.libnode')
  end
  unless gnu_env['LIBPATH'].to_s.include?('packages\\native\\.libnode')
    error('Windows GNU build LIBPATH must point at packages/native/.libnode')
  end
  error('Windows GNU build RUSTFLAGS must include -Lnative') unless
    gnu_env['RUSTFLAGS'].to_s.include?('-Lnative=')
  error('Windows GNU build RUSTFLAGS must enable static CRT') unless
    gnu_env['RUSTFLAGS'].to_s.include?('+crt-static')
end

host_build = step_named(native_job, 'Build native binding')
unless host_build && host_build['if'].to_s.include?("matrix.target != 'x86_64-pc-windows-gnu'")
  error('Build native binding must exclude the dedicated Windows GNU build')
end

vsix_entries = vsix_job.dig('strategy', 'matrix', 'include') || []
vsix_entries.each do |entry|
  target = entry['target']
  rust_target = entry['rust_target']
  npm_dir = entry['npm_dir']
  native_package = entry['native_package']
  native_binary = entry['native_binary']

  if target == 'web'
    error('Web VSIX matrix entry must set web: true') unless entry['web'] == true
    next
  end

  unless native_targets.include?(rust_target)
    error("VSIX #{target} uses #{rust_target}, which is not in build-native")
  end
  package_path = File.join(ROOT, 'packages', 'native', 'npm', npm_dir, 'package.json')
  begin
    package = JSON.parse(File.read(package_path))
  rescue StandardError => e
    error("VSIX #{target}: cannot read #{package_path}: #{e.message}")
    next
  end
  error("VSIX #{target}: native_package does not match #{package['name']}") unless package['name'] == native_package
  error("VSIX #{target}: native_binary does not match package main") unless package['main'] == native_binary
end

validate_job = jobs['validate-artifacts']
unless validate_job
  error('CI job validate-artifacts is missing')
else
  validate_needs = Array(validate_job['needs'])
  %w[
    build-cli
    build-cli-universal
    build-native
    build-native-universal
    package-vscode
  ].each do |needed|
    error("validate-artifacts must need #{needed}") unless validate_needs.include?(needed)
  end

  download = step_named(validate_job, 'Download all CI artifacts')
  unless download && download.dig('with', 'path') == 'ci-artifacts'
    error('validate-artifacts must download all CI artifacts into ci-artifacts')
  end
end

release_jobs = release.fetch('jobs', {})
%w[validate stage publish-npm release].each do |name|
  error("release job #{name} is missing") unless release_jobs[name]
end

release_validate_job = release_jobs['validate'] || {}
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
  %w[.event .head_branch push main].each do |fragment|
    unless ci_wait_commands.include?(fragment)
      error("manual ci_run_id validation must include #{fragment}")
    end
  end
  error('automatic CI lookup must filter for pushes to main') unless
    ci_wait_commands.include?('branch=main')
end

release_metadata = step_named(
  release_validate_job,
  'Validate tag and package versions'
)
unless release_metadata &&
       release_metadata['run'].to_s.include?("version.split('+', 1)[0]")
  error('prerelease detection must ignore SemVer build metadata')
end

stage_steps = Array(release_jobs.dig('stage', 'steps'))
stage_commands = stage_steps.map { |step| step['run'] }.compact.join("\n")
error('release stage must run verify-release-artifacts.py downloaded') unless stage_commands.include?('verify-release-artifacts.py downloaded')
error('release stage must run verify-release-artifacts.py staged') unless stage_commands.include?('verify-release-artifacts.py staged')
error('release stage must validate SHA256SUMS completeness') unless
  stage_commands.include?('verify-release-artifacts.py checksums')
checksum_step = step_named(release_jobs['stage'], 'Create release checksums')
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

release_steps = Array(release_jobs.dig('release', 'steps'))
release_download = step_named(release_jobs['release'], 'Download release assets')
unless release_download && release_download.dig('with', 'name') == 'release-assets'
  error('release must download the release-assets artifact')
end
format_index = release_steps.index do |step|
  step['run'].to_s.include?('verify-release-artifacts.py staged')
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

puts 'Release workflow contract passed: 25 CLI (9 native smoke, 16 build-only), 25 NAPI, 10 VSIX.'
