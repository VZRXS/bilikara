import assert from 'node:assert/strict';
import { readFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import { workspaceTempDirectory } from './desktop_construction_support.mjs';
import { runRatings } from './run_native_ratings_catalog.mjs';
import { localLibrary } from './local_video_records_support.mjs';

test('Remote previousRatingPromptItem uses the projected local rating windows', () => {
  const remote = readFileSync(new URL('../static/remote.js', import.meta.url), 'utf8');
  const start = remote.indexOf('function normalizeRatingPromptItem(');
  const end = remote.indexOf('function ratingPromptItemsForItem(', start);
  assert.ok(start >= 0 && end > start);
  const state = {};
  const previous = runInNewContext(remote.slice(start, end) + '\npreviousRatingPromptItem', {state});
  // Rust checks these same fields against public_state and the restricted LAN snapshot.
  const cases = JSON.parse(readFileSync(new URL('./fixtures/local_rating_windows.json', import.meta.url), 'utf8'));
  for (const entry of cases) {
    state.data = entry.projection;
    const item = previous(state.data.current_item);
    assert.equal(item === null ? null : item.play_id, entry.previous, entry.case);
  }
});

test('registered local performances never reserve automatic or manual ratings', {timeout:300000}, async t => {
  const {host, current, played} = await localLibrary(t);
  for (const play_id of [current.id,played.item_id]) {
    const body = {session_user_name:'Alice', play_id, bvid:'BV1z84y1p7oS', score:5};
    const manual = await host.request('/api/rating/submit',body);
    assert.equal(manual.status,409);
    assert.equal(JSON.parse(manual.body).code,'rating_stale');
    assert.doesNotMatch(manual.body.toString(),/PRIVATE-|local:host:/);
    const auto = await host.api('/api/rating/submit',{...body,automatic:true});
    assert.equal(auto.queued,false);
    assert.deepEqual((await host.api('/api/state')).song_ratings,[]);
  }
});

test('real native HTTP, Internet dispatch and rendered Host/Remote ratings remain isolated', {
  skip: process.platform !== 'linux' && 'local TLS fixture requires Linux SSL_CERT_FILE; foreign GUI not qualified',
  timeout: 300000,
}, async t => {
  const evidence = workspaceTempDirectory('ratings screenshots 中文 & ');
  t.after(() => rmSync(evidence, { recursive: true, force: true }));
  const result = await runRatings(evidence);
  assert.match(result.stdout, /closed-peer checks: PASS/);
  assert.match(result.stdout, /bounded append queue: PASS/);
  assert.match(result.stdout, /stopped Host reject late adds without contributions: PASS/);
  const browser = JSON.parse(readFileSync(path.join(evidence, 'browser-summary.json')));
  assert.equal(browser.passed, true); assert.deepEqual(browser.pageErrors, []);
  assert.deepEqual(browser.summaries.map(({ role, width, failureRetry }) => [role, width, failureRetry]), [
    ['host', 1440, true], ['host', 412, true], ['remote', 1440, true], ['remote', 412, true],
  ]);
  assert.equal(browser.playbackEvidence, false);
  const fixture = JSON.parse(readFileSync(path.join(evidence, 'fixture-summary.json')));
  assert.deepEqual(fixture.failures, []); assert.equal(fixture.forwarded_external_requests, 0);
  assert.ok(fixture.calls.some(call => call.path === '/rate-song' && !call.accepted));
  assert.ok(fixture.calls.some(call => call.path === '/rate-song' && call.accepted));
  assert.ok(fixture.calls.some(call => call.path === '/batch-add' && !call.accepted));
  assert.ok(fixture.calls.some(call => call.path === '/batch-add' && call.accepted));
});
