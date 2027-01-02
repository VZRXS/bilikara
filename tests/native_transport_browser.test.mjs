import assert from 'node:assert/strict';
import { readFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { workspaceTempDirectory } from './desktop_construction_support.mjs';
import { runTransportBrowser } from './run_native_transport.mjs';
import { chromium, webkit } from 'playwright';
import { checkLegacyStats, checkNetworkOnly, checkPairing, checkRegisteredWrites } from './local_video_pairing.mjs';

test('mixed-library write replies exclude local records during track changes, retry and online additions', {
  skip: process.platform !== 'linux' || !process.env.BILIKARA_TEST_LIBAV_COMPANION, timeout: 150000,
}, checkRegisteredWrites);

for (const engine of [chromium, webkit]) {
  test(`network-only LAN keeps its visible export and statistics, ${engine.name()}`, {
    skip: process.platform !== 'linux' || !process.env.BILIKARA_TEST_LIBAV_COMPANION, timeout: 90000,
  }, t => checkNetworkOnly(t, engine));
  const pairings = ['current'];
  if (process.env.BILIKARA_COMPAT_REMOTE_ROOT && process.env.BILIKARA_COMPAT_ALPHA_BINARY) {
    test(`legacy Host updates network play statistics without a mark, ${engine.name()}`, {
      skip: process.platform !== 'linux', timeout: 90000,
    }, t => checkLegacyStats(t, engine));
  }
  if (process.env.BILIKARA_COMPAT_REMOTE_ROOT) pairings.push('old-pages');
  if (process.env.BILIKARA_COMPAT_REMOTE_ROOT && process.env.BILIKARA_COMPAT_HOST_BINARY) pairings.push('old-host');
  for (const pairing of pairings) test(`LAN, public and Android page pairing ${pairing}, ${engine.name()}`, {
    skip: process.platform !== 'linux' || !process.env.BILIKARA_TEST_LIBAV_COMPANION, timeout: 180000,
  }, t => checkPairing(t, engine, pairing));
}

test('actual native HTTP/RTC browser consumes controls and preserves timeout/reconnect semantics', {
  skip: process.platform !== 'linux' && 'Linux Chromium and local verified TLS; no foreign GUI qualification', timeout: 200000,
}, async t => {
  const evidence = workspaceTempDirectory('native transport browser 中文 $() & ');
  t.after(() => rmSync(evidence, {recursive: true, force: true}));
  const result = await runTransportBrowser(evidence);
  assert.deepEqual(result.checks.map(row => [row.name, row.passed]), [
    ['real_webrtc_authenticated_two_ordered_lanes', true],
    ['real_webrtc_authenticates_with_candidates_trickled_after_empty_sdp', true], ['browser_consumes_both_accepted_relative_seeks', true],
    ['browser_ignores_old_generation_control', true], ['bulk_delay_does_not_block_control_datachannel', true],
    ['internet_relative_av_delay_preserves_concurrent_lan_increment', true],
    ['timeout_reconnect_late_response_does_not_resubmit_mutation', true],
    ['byte_limited_public_reply_preserves_pagination_and_keeps_rtc_usable', true],
    ['close_rebuild_room_with_real_webrtc_keeps_lan_usable', true], ['browser_identity_render_and_console', true],
  ]);
  const evidenceFor = name => result.checks.find(row => row.name === name).evidence;
  assert.equal(evidenceFor('browser_consumes_both_accepted_relative_seeks').position, 18);
  assert.equal(evidenceFor('browser_consumes_both_accepted_relative_seeks').commands, 2);
  assert.equal(evidenceFor('internet_relative_av_delay_preserves_concurrent_lan_increment').actual, 100);
  assert.equal(evidenceFor('timeout_reconnect_late_response_does_not_resubmit_mutation').mutationSends, 1);
  assert.equal(evidenceFor('timeout_reconnect_late_response_does_not_resubmit_mutation').pending, 0);
  const limited = evidenceFor('byte_limited_public_reply_preserves_pagination_and_keeps_rtc_usable');
  assert.ok(limited.localBytes > 524288); assert.ok(limited.maxLogicalBytes <= 524288);
  assert.equal(limited.visibleItems,117); assert.equal(limited.notices,1);
  assert.equal(JSON.parse(readFileSync(path.join(evidence,'fixture-summary.json'))).forwarded_external_requests, 0);
});
