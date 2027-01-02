import {desktopChecks, desktopWorkflow, mobileChecks, mobilePackages, workflowJob} from './ci_workflow_support.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync, readdirSync, mkdtempSync, mkdirSync, writeFileSync, rmSync, realpathSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {pathToFileURL} from 'node:url';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {readCiPlatformMatrix} from '../scripts/ci_scope.mjs';
import {groups, selectTests, sharedShards, sharedSeparations, runFiles, processTree, parseProcesses, quietLimitMs, identify, sameProcess} from '../scripts/ci_tests.mjs';
import {fixtureBuilders} from '../scripts/ci_prepare_fixtures.mjs';
import * as fixtures from './native_runtime_artifacts.mjs';
import {lifecycleCounter} from '../scripts/ci_test_progress.mjs';
import v8 from 'node:v8';
import {runInNewContext} from 'node:vm';
import {releaseAll} from './release_all.cjs';

const {scripts} = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
const desktopStep = name => {
  const block = desktopChecks.split('\n      - name: ').find(step => step.startsWith(name + '\n'));
  assert.ok(block, name);
  return block;
};
const commands = step => step.split('\n').map(line => line.trim()).filter(line => line.startsWith('npm run test:'));

test('Linux suites and standalone fixtures both start with an empty workspace', async t => {
  const step = desktopStep('Prepare Linux test workspace');
  assert.match(step, /^        if: runner\.os == 'Linux'$/m);
  assert.match(step, /^        run: mkdir -p \.tmp$/m);
  assert.ok(desktopChecks.indexOf(step) < desktopChecks.indexOf(desktopStep('Desktop construction tool checks')));

  const checkout = mkdtempSync(path.join(tmpdir(), 'clean-checkout-'));
  t.after(() => rmSync(checkout, {recursive: true, force: true}));
  await assertWorkspaceScratch(checkout);
});

test('workspace scratch directories keep their checkout identity through a linked path', async t => {
  const parent = mkdtempSync(path.join(tmpdir(), 'linked-checkout-'));
  t.after(() => rmSync(parent, {recursive: true, force: true}));
  const real = path.join(parent, 'real');
  const linked = path.join(parent, 'linked');
  mkdirSync(real);
  try {
    // A junction needs no Windows symlink privilege; POSIX uses a directory symlink.
    symlinkSync(real, linked, process.platform === 'win32' ? 'junction' : 'dir');
  } catch (error) {
    t.skip(`cannot create a linked directory here: ${error.code || error.message}`);
    return;
  }
  // The imported helper resolves through the link, so the raw spellings differ.
  assert.notEqual(path.join(linked, '.tmp'), path.join(realpathSync.native(real), '.tmp'));
  await assertWorkspaceScratch(linked);
});

// Copy the scratch helper into an empty checkout reached through `checkout`,
// then require each scratch directory to sit directly in that checkout's .tmp.
async function assertWorkspaceScratch(checkout) {
  const tests = path.join(checkout, 'tests');
  mkdirSync(tests);
  writeFileSync(path.join(checkout, 'package.json'), readFileSync(new URL('../package.json', import.meta.url)));
  for (const file of ['desktop_construction_support.mjs', 'desktop_construction_expectations.mjs']) {
    writeFileSync(path.join(tests, file), readFileSync(new URL(file, import.meta.url)));
  }
  const {workspaceTempDirectory} = await import(pathToFileURL(path.join(tests, 'desktop_construction_support.mjs')));
  const first = workspaceTempDirectory('webview-compat-');
  const second = workspaceTempDirectory('webview-compat-');
  assert.notEqual(first, second);
  for (const home of [first, second]) {
    // ESM resolves the imported helper's own URL through links (for example
    // macOS /var -> /private/var), so compare native filesystem identities.
    assert.equal(realpathSync.native(path.dirname(home)), realpathSync.native(path.join(checkout, '.tmp')));
    writeFileSync(path.join(home, 'fixture'), 'ready');
  }
}

test('real libav, companion and W2 run in their required Linux jobs with native prerequisites', () => {
  const real = desktopStep('Verify real libav prerequisite contracts');
  const companion = desktopStep('Verify real companion contracts');
  const w2 = desktopStep('Verify ear transcode browser contracts');
  assert.deepEqual(commands(real), ['npm run test:libav-prerequisites']);
  assert.deepEqual(commands(companion), ['ear-companion', 'cast-output', 'cast-l1', 'cast-controller', 'cast-scan'].map(name => 'npm run test:' + name));
  assert.deepEqual(commands(w2), ['npm run test:ear-transcode']);
  for (const [step, lane] of [[real, 'libav'], [companion, 'companion'], [w2, 'companion']]) {
    assert.ok(step.includes(`if: inputs.suite == '${lane}'`));
    assert.match(step, /^        shell: bash$/m);
    assert.match(step, /^          set -euo pipefail$/m);
    assert.doesNotMatch(step, /continue-on-error|\|\|\s*true|timeout-minutes:/);
  }
  assert.doesNotMatch(w2, /env:/);
  for (const input of ['echo "BILIKARA_TEST_LIBAV_COMPANION=', 'npm exec -- playwright install --with-deps chromium webkit',
    'packages: g++ libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev patchelf ffmpeg']) {
    assert.ok(desktopChecks.indexOf(input) >= 0 && desktopChecks.indexOf(input) < desktopChecks.indexOf(companion), input);
  }
  assert.ok(desktopChecks.indexOf(companion) < desktopChecks.indexOf(w2));
  assert.equal((desktopWorkflow.match(/^\s*npm run test:ear-transcode$/gm) ?? []).length, 1);
  const file = 'tests/ear_monitor_transcode_browser.test.mjs';
  assert.equal(scripts['test:ear-transcode'], `node --test ${file}`);
  for (const suites of [groups.frontend, groups.shared]) assert.ok(!selectTests(suites, scripts).files.includes(file));
});

test('W2, unit/business and shared failures stay fatal and independent across Linux runners', () => {
  const checks = [
    ['Verify ear transcode browser contracts', ['companion']],
    ['Run unit tests', ['business', 'Windows', 'macOS']],
    ['Verify native desktop business workflows', ['business', 'Windows', 'macOS']],
    ['Verify rendered native ratings and media workflows', ['shared']],
  ];
  for (const [name, expected] of checks) {
    const step = desktopStep(name);
    const condition = step.match(/^        if: (.+)$/m)[1];
    assert.doesNotMatch(step, /continue-on-error|cancelled\(|always\(|failure\(/);
    for (const lane of ['core', 'business', 'companion', 'libav', 'cast', 'shared', 'Windows', 'macOS']) {
      const os = ['Windows', 'macOS'].includes(lane) ? lane : 'Linux';
      assert.equal(runInNewContext(condition, {runner: {os}, inputs: {suite: os === 'Linux' ? lane : 'core'}}), expected.includes(lane));
    }
  }
  assert.ok(desktopChecks.indexOf(desktopStep('Build Linux Python FFI libraries')) < desktopChecks.indexOf(desktopStep('Run unit tests')));
  assert.ok(desktopChecks.indexOf(desktopStep('Run unit tests')) < desktopChecks.indexOf(desktopStep('Verify native desktop business workflows')));
  assert.match(desktopChecks, /fail-fast: false/);
});

test('Ubuntu package steps share bounded apt retries and a pinned archive cache', () => {
  const action = readFileSync(new URL('../.github/actions/apt-dependencies/action.yml', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
  const frontend = workflowJob('ci', 'frontend');
  for (const [workflow, name, packages] of [
    [desktopChecks, 'Install Tauri system dependencies',
      'g++ libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev patchelf ffmpeg'],
    [frontend, 'Install FFmpeg for shared media fixtures', 'ffmpeg'],
    [mobileChecks, 'Install Android system dependencies', 'make gnupg gpgv libclang-dev'],
    [mobilePackages, 'Prepare native YouTube binding generator', 'make gnupg gpgv libclang-dev'],
  ]) {
    const step = workflow.split('\n      - name: ').find(block => block.startsWith(`${name}\n`));
    assert.ok(step, name);
    assert.match(step, /^        uses: \.\/\.github\/actions\/apt-dependencies$/m);
    assert.ok(step.split('\n').includes(`          packages: ${packages}`), name);
  }
  const restore = action.indexOf('name: Restore apt archives');
  const install = action.indexOf('name: Install apt packages with retries');
  const save = action.indexOf('name: Save apt archives');
  assert.ok(restore >= 0 && restore < install && install < save);
  for (const cacheStep of [action.slice(restore, install), action.slice(save)]) {
    assert.match(cacheStep, /uses: actions\/cache\/(?:restore|save)@[0-9a-f]{40} # v5\./);
    assert.ok(cacheStep.includes('path: /var/cache/apt/archives/*.deb'));
    assert.ok(cacheStep.includes('key: ${{ steps.apt-cache-key.outputs.key }}'));
  }
  assert.match(action.slice(save), /if: steps\.apt-cache\.outputs\.cache-hit != 'true'/);
  assert.match(action, /package_hash=.*sha256sum/);
  assert.ok(action.includes('${{ runner.os }}-${{ runner.arch }}-${package_hash%% *}--$ImageOS-$ImageVersion'));
  const retry = action.slice(install, save);
  assert.match(retry, /for attempt in 1 2 3; do/);
  assert.match(retry, /timeout --kill-after=15s 300s/);
  assert.match(retry, /apt-get .* update\n\s+if \(\( attempt > 1 \)\); then\n\s+echo .*\n\s+dpkg --configure -a \|\| \{/);
  assert.match(retry, /dpkg_status=\$\?\n\s+echo .*repairing dependencies.*\n\s+apt-get "\$\{options\[@\]\}" --fix-broken --no-remove install -y\n\s+\}\n\s+fi/);
  assert.match(retry, /Acquire::Retries=5 -o Acquire::http::Timeout=60 -o Acquire::https::Timeout=60/);
  assert.match(retry, /apt-get .* --download-only install -y "\$@"\n\s+' bash "\$attempt" "\$\{packages\[@\]\}" &&\n\s+sudo timeout --kill-after=15s 300s apt-get .* --no-download install -y "\$\{packages\[@\]\}"; then/);
  assert.ok(retry.includes('sleep "$((10 * 2 ** (attempt - 1)))"'));
  assert.match(retry, /if \(\( attempt == 3 \)\); then\n\s+exit "\$status"/);
  assert.doesNotMatch(retry, /continue-on-error|\|\|\s*true/);
});

test('required ear gate follows companion export and fails missing inputs before Cargo', () => {
  assert.equal(scripts['test:ear-companion'], 'node --test tests/ear_companion.test.mjs');
  const exported = desktopWorkflow.indexOf('echo "BILIKARA_TEST_LIBAV_COMPANION=');
  const prepare = desktopWorkflow.indexOf('name: Build real media test binary before timed hooks');
  const gate = desktopWorkflow.indexOf('npm run test:ear-companion');
  assert.ok(exported >= 0 && exported < prepare && prepare < gate);
  assert.match(desktopStep('Build real media test binary before timed hooks'), /if: inputs\.suite == 'libav' \|\| inputs\.suite == 'companion'$/m);
  assert.equal(desktopWorkflow.split('npm run test:ear-companion').length, 2);
  const environment = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !['BILIKARA_TEST_LIBAV_COMPANION', 'NODE_TEST_CONTEXT'].includes(key.toUpperCase())));
  for (const input of ['', 'relative-library', path.resolve('missing-ear-companion'), path.resolve('tests')]) {
    const result = spawnSync(process.execPath, ['--test', 'tests/ear_companion.test.mjs'], {
      env: {...environment, BILIKARA_TEST_LIBAV_COMPANION: input, PATH: ''},
      encoding: 'utf8', timeout: 20000,
    });
    assert.notEqual(result.status, 0, result.stdout + result.stderr);
    assert.match(result.stdout + result.stderr, /BILIKARA_TEST_LIBAV_COMPANION must name/);
    assert.doesNotMatch(result.stdout + result.stderr, /spawn cargo|ENOENT|not recognized/);
  }
});
test('actual workflow reader handles Windows CRLF checkouts without losing jobs or steps', () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'ci-workflow-crlf-'));
  try {
    mkdirSync(path.join(directory, 'tests'));
    mkdirSync(path.join(directory, '.github/workflows'), {recursive: true});
    writeFileSync(path.join(directory, 'tests/ci_workflow_support.mjs'), readFileSync(new URL('./ci_workflow_support.mjs', import.meta.url)));
    for (const name of ['ci', 'bundle']) {
      const text = readFileSync(new URL(`../.github/workflows/${name}.yml`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
      writeFileSync(path.join(directory, `.github/workflows/${name}.yml`), text.replaceAll('\n', '\r\n'));
    }
    for (const action of ['desktop-checks', 'mobile-checks', 'desktop-bundle', 'mobile-bundle']) {
      const destination = path.join(directory, `.github/actions/${action}`);
      mkdirSync(destination, {recursive: true});
      const text = readFileSync(new URL(`../.github/actions/${action}/action.yml`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
      writeFileSync(path.join(destination, 'action.yml'), text.replaceAll('\n', '\r\n'));
    }
    const result = spawnSync(process.execPath, ['--input-type=module', '-e',
      "import {desktopChecks,mobileChecks,desktopPackages,mobilePackages} from './tests/ci_workflow_support.mjs'; for (const job of [desktopChecks,mobileChecks,desktopPackages,mobilePackages]) {if (!job.includes('steps:') || job.includes('\\r')) throw Error('Invalid Windows workflow');}"],
    {cwd: directory, encoding: 'utf8', timeout: 10000});
    assert.equal(result.status, 0, result.stderr);
  } finally {rmSync(directory, {recursive: true, force: true});}
});
test('CI shared selection retains every public suite test exactly once, including former native-media imports', () => {
  const plan = selectTests(groups.shared, scripts);
  assert.equal(plan.files.length, new Set(plan.files).size);
  for (const file of ['local_video_files', 'local_videos_browser']) {
    assert.equal(plan.entries.filter(entry => entry === `tests/${file}.test.mjs`).length, 1);
  }
  for (const file of ['ios_playback', 'ios_playback_browser', 'media_output_transport', 'media_output_browser',
    'app_update_startup', 'app_update_startup_browser', 'internet_remote_deployment', 'internet_remote_provisioning',
    'shared_host_layout_browser', 'mobile_host_browser', 'mobile_idle_qr_browser', 'play_stats_tap_browser', 'fullscreen_player_browser', 'shared_workspace_icon', 'native_desktop_media',
    'network_diagnostics', 'network_diagnostics_browser', 'user_sync_frontend', 'user_sync_browser',
    'native_transport', 'native_transport_browser', 'mobile_focus_browser', 'android_webview_admission', 'bilibili_video_link', 'bilibili_video_browser']) {
    assert.ok(plan.files.includes(`tests/${file}.test.mjs`), file);
  }
  // Independently derive the expected union of the original public suite arguments.
  const expected = new Set();
  for (const suite of groups.shared) {
    for (const file of scripts[`test:${suite}`].split(' ').slice(2)) {
      if (file === 'tests/frontend_tests.test.mjs') {
        for (const match of readFileSync(new URL(`../${file}`, import.meta.url), 'utf8').matchAll(/import '\.\/([^']+)'/g)) expected.add(`tests/${match[1]}`);
      } else expected.add(file);
    }
  }
  assert.deepEqual(new Set(plan.files), expected);
  assert.equal(plan.duplicates, 20, 'V7 playback/clock, P0/OEM, network diagnostics, user-sync, playback-sheet, built-in Remote and mobile idle QR retain their shared aggregate coverage');
  const fast = selectTests(groups.frontend, scripts);
  assert.equal(fast.duplicates, 18, 'frontend includes the already selected user-sync, playback-sheet, built-in Remote and mobile idle QR contracts');
  assert.ok(!fast.files.includes('tests/native_desktop_media.test.mjs'));
  assert.ok(fast.files.includes('tests/ios_playback_browser.test.mjs'));
  for (const selection of [fast, plan]) {
    assert.equal(selection.entries.filter(file => file === 'tests/account_stats_v2_contract.test.mjs').length, 1);
    assert.equal(selection.entries.filter(file => file === 'tests/user_sync_browser.test.mjs').length, 1);
    assert.equal(selection.files.filter(file => file === 'tests/user_sync_frontend.test.mjs').length, 1);
    assert.equal(selection.entries.filter(file => file === 'tests/mobile_idle_qr_browser.test.mjs').length, 1);
    assert.equal(selection.files.filter(file => file === 'tests/mobile_idle_qr_browser.test.mjs').length, 1);
    assert.equal(selection.entries.filter(file => file === 'tests/play_stats_tap_browser.test.mjs').length, 1);
    assert.equal(selection.files.filter(file => file === 'tests/play_stats_tap_browser.test.mjs').length, 1);
  }
});

test('all four actual shared CLI shards cover the expanded union exactly once', () => {
  const list = (...args) => {
    const result = spawnSync(process.execPath, ['scripts/ci_tests.mjs', 'shared', ...args, '--list'], {encoding: 'utf8'});
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim().split(/\r?\n/);
  };
  const matrix = readCiPlatformMatrix(readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8'));
  const files = matrix.include.filter(row => row.suite === 'shared').flatMap(row => list('--shard', row.shard));
  const expected = selectTests(groups.shared, scripts).files;
  assert.equal(new Set(files).size, files.length);
  assert.deepEqual(files.sort(), list().sort());
  assert.deepEqual(files, expected.sort());
  // The actual separation table names group files and holds in the CLI output.
  const shards = matrix.include.filter(row => row.suite === 'shared').map(row => list('--shard', row.shard));
  assert.ok(sharedSeparations.length > 0);
  for (const {files: [a, b], reason} of sharedSeparations) {
    assert.ok(expected.includes(a) && expected.includes(b), `${a} ${b}`);
    assert.ok(reason);
    assert.ok(!shards.some(shard => shard.includes(a) && shard.includes(b)), `${a} and ${b} share a shard`);
  }
  for (const shard of ['0/4', '1/0', '5/4', '1/99999', '1', '1/4extra']) {
    assert.notEqual(spawnSync(process.execPath, ['scripts/ci_tests.mjs', 'shared', '--shard', shard, '--list']).status, 0);
  }
});

test('Linux fixture preparation follows selected files and includes the native business variants', () => {
  assert.deepEqual(fixtureBuilders('libav'), [fixtures.buildMediaTests]);
  assert.deepEqual(fixtureBuilders('companion'), [fixtures.buildNativeHostTests, fixtures.buildNativeAlpha]);
  const ordinary = [fixtures.buildNativeAlpha, fixtures.buildNativeHost];
  assert.deepEqual(fixtureBuilders('shared', ['tests/layout.test.mjs']), ordinary);
  for (const name of ['native_host_local_cache', 'local_video_next_press_browser']) assert.deepEqual(
    fixtureBuilders('shared', [`tests/${name}.test.mjs`]), [...ordinary, fixtures.buildNativeHostTests]);
  assert.deepEqual(fixtureBuilders('shared', ['tests/portable_loudness.test.mjs', 'tests/app_update_startup_browser.test.mjs']),
    [fixtures.buildPortableLoudnessAlpha, fixtures.buildNativeAlpha, fixtures.buildPortableLoudnessTests,
      fixtures.buildNativeHost, fixtures.buildUpdatePreferences]);
  assert.deepEqual(new Set(fixtureBuilders('business')), new Set([...ordinary, fixtures.buildNativeHostHttp,
    fixtures.buildPortableLoudnessAlpha, fixtures.buildCatalogMaintenance, fixtures.buildNativeImages,
    fixtures.buildDesktopLoginTests, fixtures.buildPlaylistStressTests, fixtures.buildMediaDriver, fixtures.buildValidateAnnouncements]));
  const step = desktopStep('Build shared Linux Host fixtures');
  assert.ok(step.includes('node scripts/ci_tests.mjs "$SUITE" --list --shard "$SHARD" | node scripts/ci_prepare_fixtures.mjs shared'));
  assert.ok(step.includes('node scripts/ci_prepare_fixtures.mjs business'));
  assert.ok(desktopChecks.indexOf(step) < desktopChecks.indexOf(desktopStep('Verify native desktop business workflows')));
});

test('Linux test hooks use the exact prepared executable after relinks and producer exit', {skip: process.platform !== 'linux'}, () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'ci-prepared-runtime-'));
  try {
    const envFile = path.join(directory, 'env');
    // Simulate Cargo replacing its output name for every build. A mutable path
    // or a link owned only by the preparation process cannot survive this test.
    const cargo = `#!${process.execPath}
      const fs = require('node:fs');
      const args = process.argv.slice(2), directory = process.env.RUNNER_TEMP;
      if (args[0] === 'metadata') { console.log(JSON.stringify({target_directory: directory})); process.exit(0); }
      const end = args.indexOf('--manifest-path'), variant = args.slice(0, end).join(' ');
      const flag = args.includes('--bin') ? '--bin' : '--example';
      const name = args.includes('--lib') ? 'bilikara_runtime' : args[args.indexOf(flag) + 1];
      require('node:assert/strict').deepEqual(args.slice(end + 2), ['--locked', '--target', 'host-tuple', '--message-format=json']);
      const executable = directory + '/mutable';
      fs.rmSync(executable, {force: true});
      fs.writeFileSync(executable, variant, {mode: 0o755});
      console.log(JSON.stringify({reason: 'compiler-artifact', target: {name}, profile: {test: args[0] === 'test'}, executable}));`;
    writeFileSync(path.join(directory, 'cargo'), cargo, {mode: 0o755});
    const env = {...process.env, PATH: directory, RUNNER_TEMP: directory, GITHUB_ENV: envFile};
    const prepared = spawnSync(process.execPath, ['scripts/ci_prepare_fixtures.mjs', 'shared'],
      {env, encoding: 'utf8', input: 'tests/portable_loudness.test.mjs\n', timeout: 20000});
    assert.equal(prepared.status, 0, prepared.stderr);
    const file = readFileSync(envFile, 'utf8').trim().slice('BILIKARA_CI_RUNTIME_FIXTURES='.length);
    const lookup = spawnSync(process.execPath, ['--input-type=module', '-e', `
      import assert from 'node:assert/strict';
      import {readFileSync} from 'node:fs';
      import * as fixtures from './tests/native_runtime_artifacts.mjs';
      for (const [get, expected] of [
        [fixtures.buildPortableLoudnessAlpha, 'build --features native-host,portable-loudness --example portable_loudness_alpha'],
        [fixtures.buildNativeAlpha, 'build --features native-host --example native_host_alpha'],
        [fixtures.buildPortableLoudnessTests, 'test --features native-host,portable-loudness --lib --no-run'],
        [fixtures.buildNativeHost, 'build --features native-host --bin bilikara-desktop-host'],
      ]) assert.equal(readFileSync(await get(), 'utf8'), expected);
      await assert.rejects(fixtures.buildNativeHostTests(), /Missing prepared fixture/);
    `], {env: {...env, PATH: '', BILIKARA_CI_RUNTIME_FIXTURES: file}, encoding: 'utf8', timeout: 20000});
    assert.equal(lookup.status, 0, lookup.stderr);
  } finally { rmSync(directory, {recursive: true, force: true}); }
});

test('the workflow passes the matrix shard and verifies receipts from the test command', () => {
  assert.ok(desktopChecks.includes("suite: ${{ matrix.suite || 'core' }}"));
  for (const binding of ['shard: ${{ matrix.shard }}', 'SHARD: ${{ inputs.shard }}',
    'node scripts/ci_tests.mjs shared --shard "$SHARD"', 'EXPECTED_SHARD: ${{ matrix.shard }}',
    'EXECUTED_SHARD: ${{ steps.desktop.outputs.executed-shard }}', 'test "$EXECUTED_SHARD" = "$EXPECTED_SHARD"',
    'test "$EXECUTED_SUITE" = "$EXPECTED_SUITE"']) assert.ok(desktopChecks.includes(binding), binding);
});

test('LPT places known long files first and new files stay on their name hash', () => {
  const timings = {measuredSeconds: {a: 10, b: 8, c: 4, d: 2}, estimatedFiles: ['e'], estimatedSeconds: 1};
  const files = ['a', 'b', 'c', 'd', 'e'];
  assert.deepEqual(sharedShards(files, 2, timings), [{files: ['a', 'd', 'e'], seconds: 13}, {files: ['b', 'c'], seconds: 12}]);
  const assigned = entries => sharedShards(entries, 2, timings).findIndex(shard => shard.files.includes('new.test.mjs'));
  assert.equal(assigned([...files, 'new.test.mjs']), assigned(['new.test.mjs', 'z', ...files.reverse()]));
  assert.throws(() => sharedShards(['a', 'a'], 2, timings), /duplicate/);
  assert.throws(() => sharedShards(files, 2, {...timings, estimatedFiles: ['a']}), /duplicate/);
});

test('separated shared files never share a shard and an impossible or unknown separation fails closed', () => {
  const timings = {measuredSeconds: {a: 10, b: 8, c: 4, d: 2}, estimatedFiles: ['e'], estimatedSeconds: 1};
  const files = ['a', 'b', 'c', 'd', 'e', 'new.test.mjs', 'other.test.mjs'];
  const legal = (shards, separations) => {
    assert.deepEqual(shards.flatMap(shard => shard.files).sort(), [...files].sort());
    for (const {files: [x, y]} of separations) assert.ok(!shards.some(shard => shard.files.includes(x) && shard.files.includes(y)), `${x} ${y}`);
  };
  // Unconstrained LPT puts a and d together; each kind of file can be kept apart.
  assert.ok(sharedShards(files, 2, timings).some(shard => shard.files.includes('a') && shard.files.includes('d')));
  for (const separations of [[{files: ['a', 'd']}], [{files: ['a', 'e']}, {files: ['b', 'c']}],
    [{files: ['new.test.mjs', 'other.test.mjs']}]]) {
    legal(sharedShards(files, 2, timings, separations), separations);
    legal(sharedShards(files, 3, timings, separations), separations);
  }
  // Hash-placed new files never move, so placement is greedy: every result is
  // either legal or a closed failure, never a silently ignored separation.
  const both = [{files: ['a', 'new.test.mjs']}, {files: ['a', 'other.test.mjs']}];
  legal(sharedShards(files, 3, timings, both), both);
  for (const count of [2, 3, 4]) {
    let shards;
    try { shards = sharedShards(files, count, timings, both); } catch (error) { assert.match(error.message, /no shard can hold/); continue; }
    legal(shards, both);
  }
  // A shard count that cannot hold a pair apart fails instead of ignoring it.
  assert.throws(() => sharedShards(files, 1, timings, [{files: ['a', 'd']}]), /no shard can hold/);
  assert.throws(() => sharedShards(files, 1, timings, [{files: ['new.test.mjs', 'other.test.mjs']}]), /no shard can hold/);
  assert.throws(() => sharedShards(files, 2, timings, [{files: ['a', 'b']}, {files: ['b', 'c']}, {files: ['a', 'c']}]), /no shard can hold/);
  // The table must name files in the group and form real pairs.
  assert.throws(() => sharedShards(files, 2, timings, [{files: ['a', 'tests/missing.test.mjs']}]), /outside the group: tests\/missing/);
  for (const pair of [['a', 'a'], ['a'], ['a', 'b', 'c'], undefined]) {
    assert.throws(() => sharedShards(files, 2, timings, [{files: pair}]), /invalid separation/);
  }
});

test('the manual D1 group runs only the end-to-end file and fails when the fixture is missing', () => {
  const e2e = 'tests/user_sync_e2e.test.mjs';
  assert.equal(scripts['test:user-sync-d1'], `node --test ${e2e}`);
  assert.deepEqual(selectTests(groups['user-sync-d1'], scripts), {
    entries: [e2e], files: [e2e], requested: 1, duplicates: 0,
  });
  for (const group of [groups.frontend, groups.shared, groups.tooling]) {
    assert.ok(!selectTests(group, scripts).files.includes(e2e));
  }
  const missing = spawnSync(process.execPath, ['scripts/ci_tests.mjs', 'user-sync-d1'], {
    cwd: new URL('../', import.meta.url),
    env: {...cleanEnvironment(), BILIKARA_TEST_USER_SYNC_WORKER: '', CARGO_NET_OFFLINE: 'true', PATH: ''},
    encoding: 'utf8', timeout: 15000,
  });
  assert.equal(missing.status, 1);
  assert.match(missing.stdout + missing.stderr, /Set BILIKARA_TEST_USER_SYNC_WORKER/);
});

test('selection refuses shell commands, unsupported flags and aggregates that also define tests', () => {
  for (const command of ['node --test tests/a.test.mjs && deploy', 'node --test --test-name-pattern=skip tests/a.test.mjs',
    'node other.mjs', undefined]) assert.throws(() => selectTests(['bad'], {'test:bad': command}));
  const fake = {'test:aggregate': 'node --test tests/aggregate.test.mjs', 'test:a': 'node --test tests/a.test.mjs'};
  const read = file => file.includes('aggregate') ? "import './a.test.mjs';\nimport './b.test.mjs';\n" : '';
  const plan = selectTests(['aggregate', 'a'], fake, read);
  assert.equal(plan.duplicates, 1); assert.deepEqual(plan.entries, ['tests/aggregate.test.mjs']);
  assert.throws(() => selectTests(['a', 'aggregate'], fake, read), /partially overlapping/);
  assert.throws(() => selectTests(['aggregate'], fake, () => "import './a.test.mjs';\ntest('own',()=>{});"), /only imports/);
});

test('the Linux libav job saves the verified C cache only after its real prerequisites pass', () => {
  const workflow = desktopWorkflow;
  const restore = workflow.indexOf('name: Cache verified Linux media test libraries');
  const build = workflow.indexOf('name: Build libav prerequisite');
  const verify = workflow.indexOf('name: Verify real libav prerequisite contracts');
  const save = workflow.indexOf('name: Save verified Linux media test libraries');
  assert.ok(restore >= 0 && restore < build && build < verify && verify < save);
  assert.match(workflow.slice(restore, build), /actions\/cache\/restore@v5/);
  const saving = desktopStep('Save verified Linux media test libraries');
  assert.match(saving, /if: inputs\.suite == 'libav' && steps\.test-libav-cache\.outputs\.cache-hit != 'true'/);
  assert.match(saving, /actions\/cache\/save@v5/);
  assert.match(saving, /steps\.test-libav-key\.outputs\.key/);
  assert.doesNotMatch(saving, /always\(\)|continue-on-error/);
});

// Node streams only the earliest unfinished file and buffers later ones until it
// exits, so a file that never exits used to silence CI until the job limit.
const posixOnly = process.platform === 'win32' && 'POSIX process listing and signals; CI runs the shared group on Linux';
function cleanEnvironment() {const env = {...process.env}; delete env.NODE_TEST_CONTEXT; return env;}
async function gone(pid) {
  for (let attempt = 0; attempt < 50; attempt++) {
    try {process.kill(pid, 0);} catch {return true;}
    await new Promise(resolve => setTimeout(resolve, 100));
  }
  return false;
}
const slowFile = label => [
  "import test from 'node:test';",
  // Six tests of 700 ms each: never 2 s without an event, 4.2 s in total.
  `for (let index = 1; index <= 6; index++) test('${label} step ' + index, async () => {await new Promise(resolve => setTimeout(resolve, 700));});`,
].join('\n');

test('only a file that stops progressing is killed; slow files that keep progressing finish and report', {skip: posixOnly, timeout: 60000}, async () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'bilikara ci watchdog 中文 '));
  try {
    const owned = path.join(directory, 'owned.pid');
    // a_slow streams live as the earliest file; c_slow is buffered behind the
    // stuck b until b ends. Both keep progressing and must not be killed.
    writeFileSync(path.join(directory, 'a_slow.test.mjs'), slowFile('A'));
    writeFileSync(path.join(directory, 'c_slow.test.mjs'), slowFile('C'));
    // Like a Host whose close hook never ran: its own process group, and a
    // teardown that never settles keeps the file alive. It keeps logging every
    // 200 ms, which is output but not test progress.
    writeFileSync(path.join(directory, 'b_stuck.test.mjs'), [
      "import test from 'node:test';",
      "import assert from 'node:assert/strict';",
      "import {spawn} from 'node:child_process';",
      "import {writeFileSync} from 'node:fs';",
      "test('B failure detail', () => assert.equal(1, 2));",
      "test('B passes, then its teardown never settles', t => {",
      `  const host = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {stdio: 'pipe', detached: true});`,
      `  writeFileSync(${JSON.stringify(owned)}, String(host.pid));`,
      "  t.after(() => new Promise(() => {setInterval(() => console.log('still tearing down'), 200);}));",
      '});',
    ].join('\n'));
    let out = '';
    const started = Date.now();
    const code = await runFiles(['a_slow.test.mjs', 'b_stuck.test.mjs', 'c_slow.test.mjs'], {cwd: directory, env: cleanEnvironment(), label: 'CI fixture',
      quietMs: 2000, pollMs: 100, stdout: chunk => {out += chunk;}, stderr: chunk => {out += chunk;}});
    assert.notEqual(code, 0);
    assert.ok(Date.now() - started < 40000, 'the run ends instead of waiting for a job limit');
    assert.match(out, /CI fixture: b_stuck\.test\.mjs \(pid (\d+)\) reported no test progress for 0\.0 minutes; killing its processes, the run continues\.\nProcesses under b_stuck\.test\.mjs \(pid \1\):\n\d+ \S+ .*setInterval/);
    assert.doesNotMatch(out, /(a_slow|c_slow)\.test\.mjs \(pid \d+\) reported no test progress/);
    for (const label of ['A', 'C']) for (let index = 1; index <= 6; index++) assert.match(out, new RegExp(`✔ ${label} step ${index} `));
    // The stuck file's earlier result and failure detail are not lost. Node adds
    // no failure of its own for the killed file; the run fails through the
    // watchdog (non-zero exit above) and the kill line names it.
    assert.match(out, /ℹ pass 12\nℹ fail 1/);
    assert.match(out, /✖ failing tests:[\s\S]*test at b_stuck\.test\.mjs:5:1\n✖ B failure detail[\s\S]*AssertionError/);
    assert.ok(await gone(Number(readFileSync(owned, 'utf8'))), 'the stuck file’s detached process does not outlive it');
  } finally {
    rmSync(directory, {recursive: true, force: true});
  }
});

test('a file whose tests finished exits despite a leaked handle, without waiting for the watchdog', {timeout: 60000}, async () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'bilikara ci force exit 中文 '));
  try {
    writeFileSync(path.join(directory, 'leak.test.mjs'),
      "import test from 'node:test';\ntest('passes but leaves a handle open', () => {setInterval(() => {}, 1000);});\n");
    let out = '';
    const started = Date.now();
    const code = await runFiles(['leak.test.mjs'], {cwd: directory, env: cleanEnvironment(), quietMs: 60000,
      stdout: chunk => {out += chunk;}, stderr: chunk => {out += chunk;}});
    assert.equal(code, 0, out);
    assert.ok(Date.now() - started < 20000, 'no hang until the silence limit');
    assert.match(out, /✔ passes but leaves a handle open/);
    assert.doesNotMatch(out, /reported no test progress/);
  } finally {
    rmSync(directory, {recursive: true, force: true});
  }
});

test('progress counts test starts and results, not other output', () => {
  const frame = item => {const payload = v8.serialize(item), size = Buffer.alloc(4); size.writeUInt32BE(payload.length); return Buffer.concat([Buffer.from([0xff, 0x0f]), size, payload]);};
  const count = lifecycleCounter();
  assert.equal(count('still tearing down\n'), 0, 'console output is not progress');
  assert.equal(count(frame({type: 'test:diagnostic', data: {message: 'note'}})), 0);
  assert.equal(count(Buffer.concat([frame({type: 'test:start', data: {}}), frame({type: 'test:stdout', data: {}})])), 1);
  // A frame split across two writes counts once, when complete.
  const pass = frame({type: 'test:pass', data: {name: 'x'}});
  assert.equal(count(pass.subarray(0, 9)), 0);
  assert.equal(count(Buffer.concat([pass.subarray(9), frame({type: 'test:fail', data: {}})])), 2);
});

test('only this runner’s own test file process, still the same process, is a kill target', () => {
  const rows = parseProcesses(() => ['  200     1    05:00 node --test a.test.mjs b.test.mjs',
    '  340   200    02:00 node --import preload.mjs tests/b_stuck.test.mjs',
    '  341   340    01:59 native_host_alpha /tmp/home',
    '  350    55    02:00 node tests/b_stuck.test.mjs'].join('\n'));
  const now = 1_000_000;
  const original = identify(rows, 340, 200, '/repo/tests/b_stuck.test.mjs', now);
  assert.deepEqual(original, {start: 1000 - 120, args: 'node --import preload.mjs tests/b_stuck.test.mjs'});
  assert.equal(identify(rows, 350, 200, '/repo/tests/b_stuck.test.mjs', now), null, 'not a child of this runner');
  assert.equal(identify(rows, 340, 200, '/repo/tests/other.test.mjs', now), null, 'a different test file');
  assert.equal(identify(rows, 999, 200, '/repo/tests/b_stuck.test.mjs', now), null, 'gone');
  // 20 minutes later the same process is 20 minutes older; a reused PID is not.
  const later = now + 1_200_000;
  const aged = parseProcesses(() => '  340   200    22:00 node --import preload.mjs tests/b_stuck.test.mjs');
  assert.equal(sameProcess(identify(aged, 340, 200, '/repo/tests/b_stuck.test.mjs', later), original), true);
  const reused = parseProcesses(() => '  340   200    00:05 node --import preload.mjs tests/b_stuck.test.mjs');
  assert.equal(sameProcess(identify(reused, 340, 200, '/repo/tests/b_stuck.test.mjs', later), original), false);
  const foreign = parseProcesses(() => '  340    55    22:00 /usr/bin/python3 -m http.server');
  assert.equal(sameProcess(identify(foreign, 340, 200, '/repo/tests/b_stuck.test.mjs', later), original), false);
});

test('the silence limit and process listing are explicit and bounded', () => {
  assert.equal(quietLimitMs({}), 20 * 60_000);
  assert.equal(quietLimitMs({BILIKARA_CI_QUIET_MINUTES: '1.5'}), 90_000);
  for (const value of ['0', '-1', 'soon']) assert.throws(() => quietLimitMs({BILIKARA_CI_QUIET_MINUTES: value}));
  const listing = ['  10     1    01:00 node scripts/ci_tests.mjs shared', '  11    10    00:59 node --test a.test.mjs',
    '  12    11 1-00:52:10 node tests/mobile.test.mjs', '  13    12    52:00 native_host_alpha /tmp/home', '  14     1    00:01 unrelated'].join('\n');
  assert.deepEqual(parseProcesses(() => listing).map(row => row.seconds), [60, 59, 86400 + 3130, 3120, 1]);
  assert.equal(processTree(11, () => listing),
    'Processes under the test runner (pid 11):\n12 1-00:52:10 node tests/mobile.test.mjs\n  13 52:00 native_host_alpha /tmp/home');
  assert.equal(processTree(12, () => listing, 'tests/mobile.test.mjs (pid 12)'),
    'Processes under tests/mobile.test.mjs (pid 12):\n13 52:00 native_host_alpha /tmp/home');
  assert.equal(processTree(11, () => ''), 'Process tree unavailable on this platform.');
  assert.equal(processTree(11, () => {throw new Error('ps missing');}), 'Process tree unavailable on this platform.');
});

test('a Host left running by a passing test is reaped at exit and fails its file', {skip: posixOnly, timeout: 60000}, async () => {
  const directory = mkdtempSync(path.join(tmpdir(), 'bilikara host exit guard 中文 '));
  try {
    const owned = path.join(directory, 'host.pid');
    const support = new URL('./native_host_support.mjs', import.meta.url).href;
    // A real RunningHost (a Node stand-in that prints readiness) whose test
    // passes without closing it; no other failure exists in the file.
    writeFileSync(path.join(directory, 'leak.test.mjs'), [
      "import test from 'node:test';",
      "import {createServer} from 'node:http';",
      "import {writeFileSync} from 'node:fs';",
      `import {RunningHost} from ${JSON.stringify(support)};`,
      "test('starts a Host and forgets to close it', async t => {",
      "  const server = createServer((request, response) => response.end('ok'));",
      "  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));",
      "  t.after(() => server.close());",
      "  const url = `http://127.0.0.1:${server.address().port}/bootstrap`;",
      `  const script = ${JSON.stringify("process.stdout.write(JSON.stringify({bootstrap_url: process.argv[1]}) + '\\n'); setInterval(() => {}, 1000);")};`,
      `  const host = await RunningHost.start(process.execPath, ${JSON.stringify(directory)}, ['-e', script, url], process.env, true);`,
      `  writeFileSync(${JSON.stringify(owned)}, String(host.process.pid));`,
      "});",
    ].join('\n'));
    const result = spawnSync(process.execPath, ['--test', '--test-force-exit', 'leak.test.mjs'],
      {cwd: directory, env: cleanEnvironment(), encoding: 'utf8', timeout: 30000});
    const out = result.stdout + result.stderr;
    assert.equal(result.signal, null, 'the file exits instead of hanging');
    assert.equal(result.status, 1, out);
    assert.match(out, /✔ starts a Host and forgets to close it/);
    // The only failure is the file itself, caused by the reaper.
    assert.match(out, /ℹ pass 1\nℹ fail 1/);
    assert.match(out, /✖ failing tests:\n\ntest at leak\.test\.mjs:1:1\n✖ leak\.test\.mjs/);
    assert.match(out, /RunningHost pid \d+ \(\S+\) was still running at exit; killed it\./);
    assert.ok(await gone(Number(readFileSync(owned, 'utf8'))), 'the detached Host does not outlive the test process');
  } finally {
    rmSync(directory, {recursive: true, force: true});
  }
});

test('teardown runs every step even when evidence capture or a close fails, then reports the failures', async () => {
  const run = async failing => {
    const calls = [];
    const step = name => async () => {calls.push(name); if (failing.includes(name)) throw new Error(`${name} failed`);};
    let error = null;
    try {await releaseAll([step('evidence'), null, step('browser'), step('host'), step('remove')]);} catch (caught) {error = caught;}
    return {calls, error};
  };
  const all = ['evidence', 'browser', 'host', 'remove'];
  assert.deepEqual(await run([]), {calls: all, error: null});
  const evidence = await run(['evidence']);
  assert.deepEqual(evidence.calls, all);
  assert.equal(evidence.error.message, 'evidence failed');
  const closes = await run(['evidence', 'browser']);
  assert.deepEqual(closes.calls, all);
  assert.ok(closes.error instanceof AggregateError);
  assert.deepEqual(closes.error.errors.map(error => error.message), ['evidence failed', 'browser failed']);
});

// A test that nothing starts goes stale without anybody noticing. Each file runs in
// some job of ci.yml or bundle.yml, or stands here with what the runners lack.
const localOnly = {
  'automatic_volume.test.mjs': 'analyses whole songs with the real companion for minutes',
  'desktop_launcher.test.mjs': 'needs a built desktop package and a window manager',
  'desktop_web_login_window.test.mjs': 'builds and opens the native login window',
  'local_video_playback_browser.test.mjs': 'times flashes against pulses, which a loaded machine delays',
  'media_fixture_contract.test.mjs': 'needs a media prefix built as a test oracle',
  'media_round_a_browser.test.mjs': 'measures an experimental renderer of research/',
  'native_gstreamer_desktop.test.mjs': 'needs live GStreamer and PulseAudio output',
  'playback_restart_browser.test.mjs': 'compares compositor frames, which a loaded machine drops',
  'user_sync_e2e.test.mjs': 'needs the local Worker fixture of the private repository',
};
test('every test file is started by a CI job or says why it is not', () => {
  const all = readdirSync(new URL('.', import.meta.url)).filter(name => name.endsWith('.test.mjs'));
  const read = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
  const workflows = ['ci.yml', 'bundle.yml'].map(name => read(`.github/workflows/${name}`)).join('\n')
    + readdirSync(new URL('../.github/actions/', import.meta.url)).map(name => read(`.github/actions/${name}/action.yml`)).join('\n');
  const started = new Set(), seen = new Set();
  const follow = text => {
    for (const [, name] of text.matchAll(/\b([\w]+\.test\.mjs)\b/g)) started.add(name);
    for (const [, name] of text.matchAll(/npm run (?:-s |--silent )?([\w:-]+)/g)) if (scripts[name] && !seen.has(name)) { seen.add(name); follow(scripts[name]); }
    for (const [, file] of text.matchAll(/\b((?:tests|scripts)\/[\w]+\.(?:mjs|sh))\b/g)) if (!/\.test\.mjs$/.test(file) && !seen.has(file)) { seen.add(file); follow(read(file)); }
  };
  follow(workflows);
  for (const [, group] of workflows.matchAll(/ci_tests\.mjs ([\w-]+)/g)) {
    const plan = selectTests(groups[group], scripts);
    for (const file of [...plan.entries, ...plan.files]) started.add(path.basename(file));
  }
  const missing = all.filter(name => !started.has(name));
  assert.deepEqual(missing.sort(), Object.keys(localOnly).sort());
});
