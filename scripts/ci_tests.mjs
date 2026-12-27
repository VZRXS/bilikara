// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Preserve the public npm entries. CI selects their union once per configuration.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import {createHash} from 'node:crypto';
import {parseArgs} from 'node:util';
import path from 'node:path';
import {spawn, spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
export const groups = {
  tooling: ['desktop-build', 'libav-wrapper', 'media-entry', 'native-host-entry', 'native-media-entry'],
  frontend: ['frontend', 'remote-sync', 'host-experience', 'ios-playback', 'media-output', 'app-updates', 'mobile-host', 'android-webview', 'bilibili-video', 'user-sync',
    'playback-sheet', 'android-builtin-remote'],
  shared: ['frontend', 'remote-sync', 'host-experience', 'ios-playback', 'media-output', 'app-updates', 'mobile-host', 'android-webview', 'bilibili-video',
    'native-users', 'native-ratings', 'portable-loudness', 'cast-room', 'network-diagnostics', 'native-transport', 'native-media', 'user-sync',
    'playback-sheet', 'android-builtin-remote', 'page-contracts'],
  'user-sync-d1': ['user-sync-d1'],
};

export function selectTests(suites, scripts, read = file => fs.readFileSync(path.join(root, file), 'utf8')) {
  const coverage = new Set(), entries = [];
  let requested = 0;
  const closure = file => {
    const source = read(file), pattern = /^import ['"]\.\/([\w_]+\.test\.mjs)['"];?$/gm;
    const imports = [...source.matchAll(pattern)].map(match => `tests/${match[1]}`);
    if (imports.length) assert.equal(source.replace(pattern, '').replace(/^\/\/.*$/gm, '').trim(), '',
      `test aggregates must contain only imports: ${file}`);
    return imports.length ? [...new Set(imports.flatMap(closure))] : [file];
  };
  for (const suite of suites) {
    const command = scripts[`test:${suite}`];
    assert.match(command ?? '', /^node --test(?: tests\/[\w_]+\.test\.mjs)+$/, `unsupported CI test entry: ${suite}`);
    for (const file of command.slice('node --test '.length).split(' ')) {
      const files = closure(file); requested += files.length;
      if (files.every(item => coverage.has(item))) continue;
      // An aggregate with partial overlap must not silently execute duplicates.
      assert.ok(files.every(item => !coverage.has(item)), `partially overlapping aggregate: ${file}`);
      files.forEach(item => coverage.add(item)); entries.push(file);
    }
  }
  return {entries, files: [...coverage], requested, duplicates: requested - coverage.size};
}

// Pairs of shared files that must run on different shard runners. This is a
// mitigation for load-sensitive product behavior tracked separately; it does
// not change any assertion, threshold or per-runner concurrency.
export const sharedSeparations = [
  // W1 keeps a runner busy for ~7 minutes; WebKit iOS playback tails then miss
  // their deadline (bilikara-next-73 ci13-ios-playback-webkit-tail).
  {files: ['tests/ear_monitor_browser.test.mjs', 'tests/ios_playback_browser.test.mjs'], reason: 'W1 load delays WebKit iOS playback tails'},
  {files: ['tests/ear_monitor_browser.test.mjs', 'tests/ios_output_ui_browser.test.mjs'], reason: 'W1 load delays WebKit iOS playback tails'},
];

export function sharedShards(files, count, timings, separations = []) {
  assert.ok(Number.isSafeInteger(count) && count >= 1 && count <= files.length, 'invalid shard count');
  assert.equal(new Set(files).size, files.length, 'duplicate shared test file');
  const apart = new Map(files.map(file => [file, new Set()]));
  for (const {files: pair} of separations) {
    assert.ok(Array.isArray(pair) && pair.length === 2 && pair[0] !== pair[1], `invalid separation ${JSON.stringify(pair)}`);
    for (const file of pair) assert.ok(apart.has(file), `separation names a file outside the group: ${file}`);
    apart.get(pair[0]).add(pair[1]);
    apart.get(pair[1]).add(pair[0]);
  }
  const allowed = (shard, file) => shard.files.every(other => !apart.get(file).has(other));
  const weights = new Map(Object.entries(timings.measuredSeconds));
  assert.ok(Number.isFinite(timings.estimatedSeconds) && timings.estimatedSeconds > 0);
  for (const file of timings.estimatedFiles) {
    assert.ok(!weights.has(file), `duplicate timing for ${file}`);
    weights.set(file, timings.estimatedSeconds);
  }
  for (const weight of weights.values()) assert.ok(Number.isFinite(weight) && weight > 0, 'invalid test duration');
  const shards = Array.from({length: count}, () => ({files: [], seconds: 0}));
  const assign = (shard, file, seconds) => {shard.files.push(file); shard.seconds += seconds;};
  // Fix new files to their name hash first. LPT can then balance the known
  // work around those assignments. Equal-duration ties use portable path order.
  // Both steps skip shards holding a separated file; none left fails closed.
  for (const file of files.filter(file => !weights.has(file)).sort()) {
    const start = createHash('sha256').update(file, 'utf8').digest().readUInt32BE() % count;
    const index = Array.from({length: count}, (_, step) => (start + step) % count).find(i => allowed(shards[i], file));
    assert.ok(index !== undefined, `no shard can hold ${file} apart from its separated files`);
    assign(shards[index], file, timings.estimatedSeconds);
  }
  const known = files.filter(file => weights.has(file)).sort();
  known.sort((a, b) => weights.get(b) - weights.get(a));
  for (const file of known) {
    const eligible = shards.filter(shard => allowed(shard, file));
    assert.ok(eligible.length, `no shard can hold ${file} apart from its separated files`);
    const least = eligible.reduce((a, b) => a.seconds <= b.seconds ? a : b);
    assign(least, file, weights.get(file));
  }
  assert.deepEqual(shards.flatMap(shard => shard.files).sort(), [...files].sort(), 'incomplete shard partition');
  assert.ok(shards.every(shard => shard.files.length > 0), 'empty shard');
  for (const {files: [a, b]} of separations) {
    assert.ok(!shards.some(shard => shard.files.includes(a) && shard.files.includes(b)), `separated files share a shard: ${a}, ${b}`);
  }
  return shards;
}

async function main() {
  const group = process.argv[2];
  assert.ok(Object.hasOwn(groups, group), 'Unknown CI test group');
  const {values} = parseArgs({args: process.argv.slice(3), options: {list: {type: 'boolean'}, shard: {type: 'string'}}});
  const {scripts} = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  const plan = selectTests(groups[group], scripts);
  let files = plan.entries, label = group;
  if (values.shard !== undefined) {
    assert.equal(group, 'shared', '--shard requires shared');
    assert.match(values.shard, /^[1-9]\d*\/[1-9]\d*$/, 'expected --shard i/N');
    const [number, count] = values.shard.split('/').map(Number);
    assert.ok(number <= count, 'shard index exceeds count');
    const timings = JSON.parse(fs.readFileSync(new URL('./ci_shared_timings.json', import.meta.url), 'utf8'));
    const shard = sharedShards(plan.files, count, timings, sharedSeparations)[number - 1];
    files = shard.files;
    label += ' ' + values.shard;
    console.error(`CI ${label}: ${files.length} files, ${(shard.seconds / 120).toFixed(2)} min estimated at concurrency 2.`);
  }
  const report = `CI ${label}: ${plan.files.length} distinct test files in group; ${plan.duplicates} duplicate selections removed.`;
  console.error(report);
  if (values.list) {console.log((group === 'shared' && !values.shard ? plan.files : files).join('\n')); return;}
  if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, report + '\n', 'utf8');
  const started = Date.now();
  const code = await runFiles(files, {label: `CI ${label}`});
  if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY,
    `Node ${label}: ${((Date.now() - started) / 1000).toFixed(1)}s; exit ${code}.\n`, 'utf8');
  if (code === 0 && values.shard && process.env.GITHUB_OUTPUT) {
    fs.appendFileSync(process.env.GITHUB_OUTPUT, `shard=${values.shard}\n`, 'utf8');
  }
  process.exitCode = code;
}

// Node runs the files sorted and streams only the earliest unfinished file;
// later files are buffered until it exits. A file that never exits therefore
// silenced the whole run until the job limit and lost every failure detail.
// --test-force-exit ends a file once all its tests and hooks have finished,
// even if a skipped cleanup left a browser or socket open. Each file process
// publishes how many test events it has reported (ci_test_progress.mjs); a file
// whose count has not changed for quietMs of the runner's monotonic clock is
// stuck in a test or hook that never settles. Only that file's own process
// tree is killed: the runner reports it as failed and every other file,
// including slow ones that are still progressing, continues and reports.
export async function runFiles(files, {cwd = root, env = process.env, label = 'CI', quietMs = quietLimitMs(), pollMs = 5_000,
  list = listProcesses, stdout = chunk => process.stdout.write(chunk), stderr = chunk => process.stderr.write(chunk)} = {}) {
  const posix = process.platform !== 'win32';
  const progress = fs.mkdtempSync(path.join(os.tmpdir(), 'bilikara-ci-progress-'));
  const preload = new URL('./ci_test_progress.mjs', import.meta.url).href;
  const child = spawn(process.execPath, ['--import', preload, '--test', '--test-reporter=spec', '--test-force-exit', '--test-concurrency=2', ...files],
    {cwd, env: {...env, BILIKARA_CI_PROGRESS_DIR: progress}, stdio: ['inherit', 'pipe', 'pipe'], detached: posix});
  child.stdout.on('data', chunk => stdout(chunk));
  child.stderr.on('data', chunk => stderr(chunk));
  const forward = signal => child.kill(signal);
  for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, forward);
  const watched = new Map();
  let stuck = 0;
  const watchdog = setInterval(() => {
    const now = performance.now();
    let rows = null;
    const table = () => rows ??= parseProcesses(list);
    for (const name of fs.readdirSync(progress)) {
      const pid = Number(name), recordPath = path.join(progress, name);
      let record;
      try {record = JSON.parse(fs.readFileSync(recordPath, 'utf8'));} catch {continue;}
      let state = watched.get(pid);
      if (state && !alive(pid)) {watched.delete(pid); fs.rmSync(recordPath, {force: true}); continue;}
      if (!state) {
        // Only this runner's own test file process is ever a target.
        const identity = identify(table(), pid, child.pid, record.file, now);
        if (!identity) {if (!alive(pid)) fs.rmSync(recordPath, {force: true}); continue;}
        watched.set(pid, {file: record.file, events: record.events, since: now, identity});
        continue;
      }
      if (state.events !== record.events) {state.events = record.events; state.since = now; continue;}
      if (state.done || now - state.since < quietMs) continue;
      state.done = true;
      const relative = path.relative(cwd, state.file) || state.file;
      if (!sameProcess(identify(table(), pid, child.pid, state.file, now), state.identity)) {
        // The PID now names another process (it exited and was reused).
        stderr(`\n${label}: pid ${pid} is no longer ${relative} of this run; its record is dropped and nothing is killed.\n`);
        watched.delete(pid); fs.rmSync(recordPath, {force: true});
        continue;
      }
      stuck++;
      stderr(`\n${label}: ${relative} (pid ${pid}) reported no test progress for ${(quietMs / 60_000).toFixed(1)} minutes; killing its processes, the run continues.\n`);
      stderr(`${processTree(pid, table, `${relative} (pid ${pid})`)}\n`);
      if (posix) {
        for (const target of [...descendants(table(), pid).reverse(), pid]) try {process.kill(target, 'SIGKILL');} catch {}
      } else {
        const result = spawnSync(path.join(process.env.SystemRoot, 'System32/taskkill.exe'), ['/PID', String(pid), '/T', '/F'], {encoding: 'utf8', timeout: 10_000, windowsHide: true});
        if (result.status !== 0) stderr(`${label}: taskkill of pid ${pid} failed (status ${result.status ?? result.signal}): ${(result.stderr || result.error?.message || '').trim()}\n`);
      }
    }
  }, pollMs);
  const code = await new Promise((resolve, reject) => {child.once('error', reject); child.once('exit', (status, signal) => resolve(status ?? (signal ? 1 : 0)));});
  clearInterval(watchdog);
  for (const signal of ['SIGINT', 'SIGTERM']) process.off(signal, forward);
  fs.rmSync(progress, {recursive: true, force: true});
  return stuck ? code || 1 : code;
}

function alive(pid) {
  try {process.kill(pid, 0); return true;} catch (error) {return error.code === 'EPERM';}
}


// Longer than any single test or hook budget in the selected suites (6 minutes)
// plus a cold first browser launch, and far below the CI job limit.
export function quietLimitMs(environment = process.env) {
  const minutes = Number(environment.BILIKARA_CI_QUIET_MINUTES ?? 20);
  assert.ok(Number.isFinite(minutes) && minutes > 0, 'BILIKARA_CI_QUIET_MINUTES must be a positive number');
  return minutes * 60_000;
}

// The process table as "pid ppid age args" lines (age as ps etime or seconds).
function listProcesses() {
  if (process.platform !== 'win32') return spawnSync('ps', ['-eo', 'pid=,ppid=,etime=,args='], {encoding: 'utf8'}).stdout;
  const script = 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $([int]((Get-Date) - $_.CreationDate).TotalSeconds) $($_.CommandLine)" }';
  return spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {encoding: 'utf8', timeout: 30_000, windowsHide: true}).stdout;
}

// A watched process's identity: a direct child of this runner, running the
// recorded test file, with its start time (seconds on the runner's monotonic
// clock, from its age in the process table). Null if any part does not hold.
export function identify(rows, pid, runnerPid, file, now) {
  const row = rows.find(item => item.pid === pid);
  if (!row || row.ppid !== runnerPid || !row.args.includes(path.basename(file))) return null;
  return {start: now / 1000 - row.seconds, args: row.args};
}

// The same process as when first identified: a reused PID differs in start
// time (process ages are whole seconds, so allow two) or command line.
export function sameProcess(current, original) {
  return Boolean(current && original && current.args === original.args && Math.abs(current.start - original.start) <= 2);
}

// ps etime is [[dd-]hh:]mm:ss.
export function parseProcesses(list) {
  let output = '';
  try {output = list() ?? '';} catch {}
  if (Array.isArray(output)) return output;
  return output.split('\n').map(line => /^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(line)).filter(Boolean)
    .map(([, pid, ppid, age, args]) => {
      const [days, clock] = age.includes('-') ? age.split('-') : [0, age];
      const seconds = clock.split(':').map(Number).reduce((total, part) => total * 60 + part, 0) + Number(days) * 86_400;
      return {pid: Number(pid), ppid: Number(ppid), age, seconds, args};
    });
}

function descendants(rows, pid) {
  return rows.filter(row => row.ppid === pid).flatMap(row => [row.pid, ...descendants(rows, row.pid)]);
}

// A process's descendants with their ages, to show which Host/browser
// processes a stuck file still owned.
export function processTree(rootPid, list = listProcesses, owner = `the test runner (pid ${rootPid})`) {
  const rows = parseProcesses(list);
  if (!rows.length) return 'Process tree unavailable on this platform.';
  const lines = [];
  const visit = (pid, depth) => {
    for (const row of rows.filter(item => item.ppid === pid)) {
      // Node's internal flags precede the test file name, which comes last.
      const args = row.args.length > 240 ? `${row.args.slice(0, 80)} … ${row.args.slice(-150)}` : row.args;
      lines.push(`${'  '.repeat(depth)}${row.pid} ${row.age} ${args}`);
      visit(row.pid, depth + 1);
    }
  };
  visit(rootPid, 0);
  return `Processes under ${owner}:\n${lines.join('\n') || '(none)'}`;
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
