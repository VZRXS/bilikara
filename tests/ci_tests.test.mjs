import {desktopChecks, desktopWorkflow, mobileChecks, mobilePackages, workflowJob} from './ci_workflow_support.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync, mkdtempSync, mkdirSync, writeFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {groups, selectTests} from '../scripts/ci_tests.mjs';

const {scripts} = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
test('required ear-transcode browser gate runs once after ear-companion in the Linux companion step', () => {
  const file = 'tests/ear_monitor_transcode_browser.test.mjs';
  assert.equal(scripts['test:ear-transcode'], `node --test ${file}`);
  const steps = desktopChecks.split('\n      - name: ');
  const selected = steps.filter(step => step.startsWith('Verify real libav prerequisite contracts\n'));
  assert.equal(selected.length, 1);
  const step = selected[0];
  assert.match(step, /^        if: runner\.os == 'Linux'$/m);
  assert.match(step, /^        shell: bash$/m);
  assert.match(step, /^          set -euo pipefail$/m);
  assert.doesNotMatch(step, /continue-on-error|\|\|\s*true/);
  assert.deepEqual(step.split('\n').map(line => line.trim()).filter(line =>
    /^npm run test:(?:libav-prerequisites|ear-companion|ear-transcode)$/.test(line)),
  ['npm run test:libav-prerequisites', 'npm run test:ear-companion', 'npm run test:ear-transcode']);
  assert.equal((desktopWorkflow.match(/^\s*npm run test:ear-transcode$/gm) ?? []).length, 1);
  const gate = desktopChecks.indexOf('name: Verify real libav prerequisite contracts');
  for (const prerequisite of ['echo "BILIKARA_TEST_LIBAV_COMPANION=',
    'npm exec -- playwright install --with-deps chromium webkit',
    'packages: g++ libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev patchelf ffmpeg']) {
    const index = desktopChecks.indexOf(prerequisite);
    assert.ok(index >= 0 && index < gate, prerequisite);
  }
  // These groups can execute before a real companion is available.
  for (const suites of [groups.frontend, groups.shared]) {
    assert.ok(!selectTests(suites, scripts).files.includes(file));
  }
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
  assert.ok(action.includes('${{ runner.os }}-${{ runner.arch }}-$ImageOS-$ImageVersion-${package_hash%% *}'));
  const retry = action.slice(install, save);
  assert.match(retry, /for attempt in 1 2 3; do/);
  assert.match(retry, /timeout --kill-after=15s 300s/);
  assert.match(retry, /attempt=\$1\n\s+shift\n\s+if \(\( attempt > 1 \)\); then\n\s+echo .*\n\s+dpkg --configure -a \|\| \{/);
  assert.match(retry, /dpkg_status=\$\?\n\s+echo "apt attempt \$attempt\/3: dpkg --configure -a failed \(exit \$dpkg_status\); continuing with apt" >&2\n\s+\}\n\s+fi\n\s+options=/);
  assert.match(retry, /' bash "\$attempt" "\$\{packages\[@\]\}"; then/);
  assert.match(retry, /Acquire::Retries=5 -o Acquire::http::Timeout=60 -o Acquire::https::Timeout=60/);
  assert.match(retry, /apt-get .* update\n\s+apt-get .* install -y/);
  assert.ok(retry.includes('sleep "$((10 * 2 ** (attempt - 1)))"'));
  assert.match(retry, /if \(\( attempt == 3 \)\); then\n\s+exit "\$status"/);
  assert.doesNotMatch(retry, /continue-on-error|\|\|\s*true/);
});

test('required ear gate follows companion export and fails missing inputs before Cargo', () => {
  assert.equal(scripts['test:ear-companion'], 'node --test tests/ear_companion.test.mjs');
  const exported = desktopWorkflow.indexOf('echo "BILIKARA_TEST_LIBAV_COMPANION=');
  const prerequisites = desktopWorkflow.indexOf('npm run test:libav-prerequisites');
  const gate = desktopWorkflow.indexOf('npm run test:ear-companion');
  const save = desktopWorkflow.indexOf('name: Save verified Linux media test libraries');
  assert.ok(exported >= 0 && exported < prerequisites && prerequisites < gate && gate < save);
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
  for (const file of ['ios_playback', 'ios_playback_browser', 'media_output_transport', 'media_output_browser',
    'app_update_startup', 'app_update_startup_browser', 'internet_remote_deployment', 'internet_remote_provisioning',
    'shared_host_layout_browser', 'mobile_host_browser', 'fullscreen_player_browser', 'shared_workspace_icon', 'native_desktop_media',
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
  assert.equal(plan.duplicates, 14, 'V7 playback/clock and P0/OEM suites retain their shared aggregate coverage');
  const fast = selectTests(groups.frontend, scripts);
  assert.ok(!fast.files.includes('tests/native_desktop_media.test.mjs'));
  assert.ok(fast.files.includes('tests/ios_playback_browser.test.mjs'));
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

test('Linux C cache saves only after real prerequisites pass and before unrelated test gates', () => {
  const workflow = desktopWorkflow;
  const restore = workflow.indexOf('name: Cache verified Linux media test libraries');
  const build = workflow.indexOf('name: Build libav prerequisite');
  const verify = workflow.indexOf('name: Verify real libav prerequisite contracts');
  const save = workflow.indexOf('name: Save verified Linux media test libraries');
  const tests = workflow.indexOf('name: Run unit tests');
  assert.ok(restore >= 0 && restore < build && build < verify && verify < save && save < tests);
  const browsers = workflow.indexOf('npm exec -- playwright install --with-deps chromium webkit');
  assert.ok(browsers >= 0 && browsers < verify, 'real L1 decoder tests need both installed engines before their first consumer');
  assert.match(workflow.slice(restore, build), /actions\/cache\/restore@v5/);
  const saving = workflow.slice(save, tests);
  assert.match(saving, /actions\/cache\/save@v5/);
  assert.match(saving, /steps\.test-libav-key\.outputs\.key/);
  assert.doesNotMatch(saving, /always\(\)|continue-on-error/);
});
