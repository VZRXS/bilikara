import {desktopChecks, desktopWorkflow, mobileChecks, mobilePackages, workflowJob} from './ci_workflow_support.mjs';
import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync, mkdtempSync, mkdirSync, writeFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {groups, selectTests, runFiles, processTree, parseProcesses, quietLimitMs, identify, sameProcess} from '../scripts/ci_tests.mjs';
import {lifecycleCounter} from '../scripts/ci_test_progress.mjs';
import v8 from 'node:v8';
import {runInNewContext} from 'node:vm';
import {releaseAll} from './release_all.cjs';

const {scripts} = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
test('required ear-transcode browser gate runs once after all companion contracts and cache saves', () => {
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
  assert.deepEqual(step.split('\n').map(line => line.trim()).filter(line => line.startsWith('npm run test:')),
    ['libav-prerequisites', 'ear-companion', 'purek-output', 'purek-l1', 'purek-controller', 'cast-scan'].map(name => `npm run test:${name}`));
  assert.ok(step.indexOf('native_host::cast_session:: --ignored --test-threads=1') > step.indexOf('npm run test:cast-scan'));
  const w2Steps = steps.filter(step => step.startsWith('Verify ear transcode browser contracts\n'));
  assert.equal(w2Steps.length, 1);
  const w2 = w2Steps[0];
  assert.match(w2, /^        id: ear-transcode$/m);
  assert.match(w2, /^        if: runner\.os == 'Linux'$/m, 'implicit success gate protects every earlier dependency');
  assert.match(w2, /^        shell: bash$/m);
  assert.match(w2, /^          set -euo pipefail\n          npm run test:ear-transcode$/m);
  assert.doesNotMatch(w2, /continue-on-error|\|\|\s*true|env:|timeout-minutes:/, 'inherit exported environment and existing test/job timeouts');
  const w2Index = desktopChecks.indexOf('name: Verify ear transcode browser contracts');
  for (const name of ['Verify real libav prerequisite contracts', 'Save verified Linux media test libraries', 'Preserve verified source for other native runners']) {
    assert.ok(desktopChecks.indexOf(`name: ${name}`) < w2Index, name);
  }
  assert.ok(w2Index < desktopChecks.indexOf('name: Run unit tests'));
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

test('desktop continuation permits only W2 failure and preserves cancellation and later failure gates', () => {
  const names = ['Verify ear transcode browser contracts', 'Run unit tests',
    'Verify native desktop business workflows', 'Verify rendered native ratings and media workflows'];
  const blocks = names.map(name => {
    const block = desktopChecks.split('\n      - name: ').find(step => step.startsWith(`${name}\n`));
    assert.ok(block, name);
    assert.doesNotMatch(block, /continue-on-error/);
    return block;
  });
  assert.match(blocks[1], /^        id: unit-tests$/m);
  assert.match(blocks[2], /^        id: native-business$/m);
  // Evaluate the actual simple boolean expressions, including Actions' implicit
  // success() for conditions without a status function, against outcome cases.
  const conditions = blocks.map(block => block.match(/^        if: (.+)$/m)[1]
    .replace(/^\$\{\{\s*|\s*\}\}$/g, '').replace(/steps\.([\w-]+)\./g, 'steps["$1"].'));
  for (const condition of conditions.slice(1)) assert.match(condition, /!cancelled\(\)/);
  const cases = [
    {label: 'Linux success', expected: [true, true, true, true]},
    {label: 'W2 failure', w2: 'failure', expected: [true, true, true, true]},
    {label: 'earlier build/preparation/companion/cache failure', earlier: false, expected: [false, false, false, false]},
    {label: 'cancelled', cancelled: true, earlier: false, expected: [false, false, false, false]},
    {label: 'cancelled after W2 failure', w2: 'failure', cancelAfterW2: true, expected: [true, false, false, false]},
    {label: 'unit failure after W2 failure', w2: 'failure', unit: 'failure', expected: [true, true, false, false]},
    {label: 'business failure after W2 failure', w2: 'failure', business: 'failure', expected: [true, true, true, false]},
    {label: 'ordinary unit failure', unit: 'failure', expected: [true, true, false, false]},
    {label: 'ordinary business failure', business: 'failure', expected: [true, true, true, false]},
    ...['Windows', 'macOS'].flatMap(os => [
      {label: `${os} success`, os, expected: [false, true, true, false]},
      {label: `${os} preparation failure`, os, earlier: false, expected: [false, false, false, false]},
      {label: `${os} unit failure`, os, unit: 'failure', expected: [false, true, false, false]},
    ]),
  ];
  for (const scenario of cases) {
    let success = scenario.earlier !== false, cancelled = Boolean(scenario.cancelled);
    const steps = {}, ran = [];
    for (const [index, condition] of conditions.entries()) {
      if (index === 1 && scenario.cancelAfterW2) cancelled = true;
      const hasStatus = /(?:success|failure|cancelled|always)\(/.test(condition);
      const execute = (hasStatus || success) && Boolean(runInNewContext(condition, {
        runner: {os: scenario.os ?? 'Linux'}, steps, success: () => success, cancelled: () => cancelled,
      }));
      ran.push(execute);
      const outcome = execute ? [scenario.w2, scenario.unit, scenario.business, 'success'][index] ?? 'success' : 'skipped';
      const id = blocks[index].match(/^        id: (.+)$/m)?.[1];
      if (id) steps[id] = {outcome};
      if (outcome === 'failure') success = false;
    }
    assert.deepEqual(ran, scenario.expected, scenario.label);
    if (scenario.w2 === 'failure') assert.equal(success, false, 'W2 remains a job failure');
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
  assert.ok(action.includes('${{ runner.os }}-${{ runner.arch }}-${package_hash%% *}--$ImageOS-$ImageVersion'));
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
  assert.equal(plan.duplicates, 16, 'V7 playback/clock, P0/OEM, network diagnostics and the user-sync frontend contract retain their shared aggregate coverage');
  const fast = selectTests(groups.frontend, scripts);
  assert.equal(fast.duplicates, 14, 'frontend includes the already selected user-sync frontend contract');
  assert.ok(!fast.files.includes('tests/native_desktop_media.test.mjs'));
  assert.ok(fast.files.includes('tests/ios_playback_browser.test.mjs'));
  for (const selection of [fast, plan]) {
    assert.equal(selection.entries.filter(file => file === 'tests/user_sync_browser.test.mjs').length, 1);
    assert.equal(selection.files.filter(file => file === 'tests/user_sync_frontend.test.mjs').length, 1);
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
