// Required native companion gate. No browser, media CLI or optional skips.
import assert from 'node:assert/strict';
import test from 'node:test';
import {mkdtempSync, rmSync, statSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {writeEarFixtures} from '../media-libav/fixture_audio.mjs';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {runNative, root} from './desktop_construction_support.mjs';

test('required ear companion: formats, failure boundaries and service leases', {timeout: 600000}, async t => {
  const companion = process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion && path.isAbsolute(companion) && statSync(companion, {throwIfNoEntry: false})?.isFile(),
    'BILIKARA_TEST_LIBAV_COMPANION must name an existing absolute native companion file');
  const directory = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-companion-'));
  t.after(() => rmSync(directory, {recursive: true, force: true}));
  writeEarFixtures(directory);
  const binary = await buildNativeHostTests();
  const environment = {...process.env, BILIKARA_TEST_EAR_FIXTURES: directory};
  for (const name of [
    'experimental_libav::ear_audio::native::tests::real_companion_formats_and_edit_list_alignment',
    'experimental_libav::ear_audio::native::tests::real_companion_rejects_corruption_no_audio_quota_and_cancellation',
    'native_host::ear_monitor::transcode::tests::real_companion_transcode_read_and_evict',
    'native_host::ear_monitor::transcode::tests::real_companion_cancel_keeps_host_http_alive',
    'media_routing::tests::real_companion_routing_cancellation_does_not_mutate_shared_stop',
    'experimental_libav::remux::package_tests::real_companion_remux_poll_cancellation_keeps_shared_stop',
  ]) {
    const result = await runNative(binary, ['--exact', name, '--ignored', '--nocapture'], environment, 90000, root);
    assert.equal(result.status, 0, `${name}\n${result.stdout}${result.stderr}`);
    assert.match(result.stdout, /test result: ok\. 1 passed; 0 failed; 0 ignored;/, `${name} must execute exactly once`);
    t.diagnostic(`${name}: passed`);
  }
});
