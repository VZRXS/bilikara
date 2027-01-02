import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { root, runNative } from './desktop_construction_support.mjs';

const scope = 'experimental_libav::local_video::';
const cases = readFileSync(new URL('./local_video_companion_tests.txt', import.meta.url), 'utf8')
  .trim().split(/\r?\n/).map(name => scope + 'tests::' + name);

export function checkLocalVideoTests(list, results) {
  const names = list.split(/\r?\n/).filter(line => line.endsWith(': test')).map(line => line.slice(0, -6));
  assert.deepEqual(names.sort(), cases, 'update the local-video manifest when changing ignored cases');
  if (results === undefined) return;
  const passed = [...results.matchAll(/^test (\S+) \.\.\. ok\r?$/gm)].map(match => match[1]);
  assert.deepEqual(passed.sort(), cases, 'every ignored local-video case must run');
  assert.ok(results.includes(`test result: ok. ${cases.length} passed; 0 failed; 0 ignored;`), results);
}

export async function runLocalVideoTests(binary, { environment, directory, prefix, companion }) {
  const env = {
    ...environment,
    BILIKARA_TEST_LIBAV_COMPANION: companion,
    BILIKARA_TEST_LOCAL_VIDEO: path.join(directory, 'video'),
    BILIKARA_TEST_LOCAL_BENCH: path.join(directory, 'bench'),
  };
  const run = async (program, args, timeout) => {
    const result = await runNative(program, args, env, timeout, directory);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    return result.stdout;
  };
  const list = await run(binary, [scope, '--ignored', '--list']);
  checkLocalVideoTests(list);
  const scratch = mkdtempSync(path.join(tmpdir(), 'local-video-'));
  try {
    // Confine the Rust staging directories and encoder scratch files even
    // when a test aborts before its normal cleanup.
    Object.assign(env, { TMPDIR: scratch, TEMP: scratch, TMP: scratch });
    if (process.platform === 'linux') {
      const tools = path.join(scratch, 'tools');
      await run('bash', [path.join(root, 'scripts/ci_local_video_tools.sh'), prefix, tools], 180_000);
      // Only ffprobe is replaced on PATH. Keep the distro fixture encoders.
      env.PATH = path.join(tools, 'probe') + path.delimiter + env.PATH;
      env.BILIKARA_TEST_FLV_MUXER = path.join(tools, 'ffmpeg');
    }
    const generate = path.join(root, 'media-libav/fixture_local_video.mjs');
    await run(process.execPath, [generate, env.BILIKARA_TEST_LOCAL_VIDEO], 180_000);
    await run(process.execPath, [generate, env.BILIKARA_TEST_LOCAL_BENCH, '--bench'], 180_000);
    const results = await run(binary, [scope, '--ignored', '--test-threads=1'], 300_000);
    checkLocalVideoTests(list, results);
    console.log(results.trim());
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}
