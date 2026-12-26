// Wire vectors only. The Rust tests replay these inputs through the actual policy.
import assert from 'node:assert/strict';
import {createHash, createHmac} from 'node:crypto';
import {mkdir, readFile, rm, writeFile} from 'node:fs/promises';
import path from 'node:path';
import {before, after, describe, test} from 'node:test';
import {root, workspaceTempDirectory} from './desktop_construction_support.mjs';
import {HttpClient, RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import history from './fixtures/account_stats_v2/account_history.json' with {type:'json'};
import display from './fixtures/account_stats_v2/song_display.json' with {type:'json'};
import spec from './fixtures/account_stats_v2/contract.json' with {type:'json'};
import fixture from './fixtures/account_stats_v2/batches.json' with {type:'json'};
import access from './fixtures/account_stats_v2/access.json' with {type:'json'};
import scenarios from './fixtures/account_stats_v2/scenarios.json' with {type:'json'};
import summaries from './fixtures/account_stats_v2/summaries.json' with {type:'json'};
import states from './fixtures/account_stats_v2/states.json' with {type:'json'};
import legacy from './fixtures/account_stats_v2/legacy.json' with {type:'json'};
import delivery from './fixtures/account_stats_v2/delivery.json' with {type:'json'};
import digests from './fixtures/account_stats_v2/digests.json' with {type:'json'};

const {worker, host: api} = spec;
const keys = object => Object.keys(object).sort();

test('Host song display separates pending work from terminal misses', () => {
  const {request, replies} = display;
  const summary = history.summaries.all;
  assert.equal(display.path, '/api/stats/song-display');
  assert.equal(display.method, 'POST');
  assert.deepEqual(display.errors.remote, {status:403, code:'forbidden'});
  assert.deepEqual(replies.cached.songs.map(s => s.bvid), request.bvids);
  assert.deepEqual(replies.offline.pending, request.bvids);
  assert.equal(replies.offline.retry_after_ms, 30000);
  assert.deepEqual(keys(request), ['access_revision','account_revision','bvids','range']);
  assert.deepEqual(request.bvids, summary.top_songs.map(s => s.bvid));
  for (const reply of Object.values(replies)) {
    for (const key of ['access_revision','account_revision']) {
      assert.equal(request[key], summary[key]);
      assert.equal(reply[key], request[key]);
    }
    const ids = [...reply.songs.map(s => s.bvid), ...reply.pending];
    assert.equal(new Set(ids).size, ids.length);
    assert.ok(ids.every(id => request.bvids.includes(id)));
    assert.equal(reply.pending.length > 0, reply.retry_after_ms > 0);
    for (const song of reply.songs) {
      assert.deepEqual(keys(song), ['bvid','cover_url','owner_name','title']);
      assert.ok(song.title.trim().length > 0);
    }
  }
  assert.deepEqual(replies.missing.pending, []);
  assert.deepEqual(replies.missing.songs, []);
});

test('Host account history has two independent fences and never advertises v2', () => {
  const {states, summaries, queries, errors} = history;
  for (const [key, state] of Object.entries(states)) {
    const {account_history: cap, stats_v2: v2} = state.capabilities;
    assert.equal(v2, undefined);
    if (key === 'remote') {
      assert.equal(cap, undefined);
      continue;
    }
    assert.match(cap.access_revision, /^\d+$/);
    assert.equal(cap.delete_pending, key.startsWith('deleting_one') ? true : undefined);
    if (cap.delete_pending) assert.equal(cap.status, 'deleting');
    assert.equal(cap.account, ['ready','offline','refreshing','capped','deleting_one'].includes(key));
    if (cap.account) assert.match(cap.account_revision, /^[a-f0-9]{32}$/);
    else assert.ok(!Object.hasOwn(cap, 'account_revision'));
  }
  for (const [key, data] of Object.entries(summaries)) {
    const cap = (states[key] ?? states.ready).capabilities.account_history;
    assert.equal(data.scope, 'account');
    assert.equal(data.access_revision, cap.access_revision);
    assert.equal(data.account_revision, cap.account_revision);
    assert.equal(data.totals.plays, data.legacy.songs_in_range);
    assert.equal(data.lifetime.confirmed_plays, data.legacy.songs);
    assert.equal(data.totals.sessions, null);
    assert.equal(data.totals.streak, null);
    assert.equal(data.legacy.capped, key === 'capped');
    assert.doesNotMatch(JSON.stringify(data), /"(?:uid|singer_id|event_id|session_id)"/);
  }
  assert.equal(summaries.all.sync.pending, 1);
  assert.equal(summaries.offline.sync.offline, true);
  assert.equal(summaries.offline.sync.as_of, 1793491190);
  assert.equal(summaries.deleting_one.legacy_delete_pending, true);
  assert.deepEqual(errors.invalid_singer, {status:400, code:'invalid_stats_query'});
  assert.equal(summaries.monthly.range, '30d');
  assert.equal(new URLSearchParams(queries.filtered).get('singer'), summaries.all.profiles[0].handle);
  assert.deepEqual(errors.stale, {status:409,code:'access_changed'});
});

test('UID vectors specify a decimal header even beyond 2^53', () => {
  assert.equal(spec.uid.header, 'X-Bilikara-UID');
  assert.equal(spec.uid.ownership_proof, false);
  const canonical = new RegExp(spec.uid.pattern);
  for (const uid of [...spec.uid.valid, fixture.uid, fixture.other_uid]) {
    assert.equal(typeof uid, 'string');
    assert.match(uid, canonical);
  }
  for (const uid of spec.uid.invalid) {
    assert.ok(typeof uid !== 'string' || !canonical.test(uid));
  }
  assert.notEqual(fixture.uid, fixture.other_uid);
  assert.ok(BigInt(fixture.uid) > BigInt(Number.MAX_SAFE_INTEGER));
  assert.equal(worker.errors.invalid_uid, 400);
  assert.ok(!('uid' in worker.merge));
});

test('merge vectors contain only v2 profiles, grants and performances', () => {
  assert.deepEqual(api.v1_only, ['singers', 'favlists', 'sources']);
  assert.equal(api.v1_new_songs, false);
  assert.deepEqual(keys(worker.merge), ['batch_id','consents','epoch','events','favlists','profiles','schema','sources']);
  assert.equal(worker.snapshot.section, 'profiles|consents|totals|events');
  assert.equal(worker.erase.kind, 'event|profile|consent|account');
  for (const batch of [fixture.A, fixture.B]) {
    assert.deepEqual(keys(batch), keys(worker.merge));
    assert.equal(batch.schema, 2);
    for (const field of ['favlists', 'sources']) {
      assert.deepEqual(worker.merge[field], []);
      assert.deepEqual(batch[field], []);
      const rejection = delivery.rejected_references.find(r => r.patch[field]?.length);
      assert.equal(rejection.code, 'invalid_request');
      assert.equal(rejection.status, worker.errors.invalid_request);
    }
    for (const type of ['profile','consent','event']) {
      for (const row of batch[type + 's']) assert.deepEqual(keys(row), keys(worker[type]));
    }
    for (const event of batch.events) {
      assert.equal(event.origin, 'native_v2');
      assert.equal(event.rule, 'progress_50_v1');
      assert.equal(event.qualified, true);
      assert.ok(event.started_ms <= event.ended_ms && event.ended_ms <= fixture.now_ms);
      assert.equal(event.consent_id, event.singer_id);
      const grant = batch.consents.find(c => c.consent_id === event.consent_id);
      assert.equal(grant.singer_id, event.singer_id);
      assert.equal(grant.consent_rev, event.consent_rev);
      assert.equal(grant.scope, 'account');
      assert.ok(batch.profiles.some(p => p.singer_id === grant.singer_id));
    }
  }
  assert.equal(worker.limits.pilot_batch_rows, 20);
  for (const {profiles, consents, events, min_batches} of delivery.pilot) {
    assert.equal(Math.ceil((profiles + consents + events) / worker.limits.pilot_batch_rows), min_batches);
  }
});

test('Worker dictionary distinguishes profile reads, terminal pages and job variants', () => {
  assert.equal(worker.limits.profiles_per_uid, 200);
  assert.equal(worker.limits.max_future_ms, 24 * 60 * 60 * 1000);
  assert.equal(worker.limits.event_time, 'started_ms <= ended_ms <= now_ms + max_future_ms');
  assert.equal(worker.limits.daily_rows, 90);
  const {expected_profile_rev, ...profile} = worker.profile;
  assert.equal(expected_profile_rev, 'rev');
  assert.deepEqual(worker.profile_row, {...profile, profile_rev: 'rev'});
  assert.equal(worker.snapshot.delta_cursor, 'cursor?');
  assert.equal(worker.changes.totals, 'total[]?');
  assert.deepEqual(worker.daily, {epoch: 'rev', high: 'rev', rows: 'daily_row[]', next: 'cursor|null'});
  assert.deepEqual(worker.daily_row, {day: 'count', n: 'count'});
  assert.deepEqual(worker.receipts.unknown, {status: 'unknown'});
  assert.deepEqual(keys(worker.receipts.committed), ['epoch','receipt_rev','request_hash','status']);
  assert.equal(worker.receipts.committed.status, 'committed');
  assert.deepEqual(worker.erase_response, {200: 'job(done)', 202: 'job(running|retrying|blocked)'});
  assert.deepEqual(worker.push_response, worker.erase_response);
  assert.deepEqual(worker.jobs.job, {
    job_id: 'uuid', status: 'running|retrying|blocked|done', epoch: 'rev', rev: 'rev',
    removed: 'count', last_error: 'unavailable?'
  });
  assert.deepEqual(worker.jobs.unreadable_progress, {job_id: 'uuid', status: 'blocked', last_error: 'unavailable'});
});

test('canonical batch and immutable event bytes match the shared digest vectors', () => {
  const bytes = (domain, uid, value) => JSON.stringify([domain, uid, value], (_, item) =>
    item && typeof item === 'object' && !Array.isArray(item)
      ? Object.fromEntries(keys(item).map(key => [key, item[key]])) : item);
  const sha = data => createHash('sha256').update(data).digest('hex');
  const event = fixture.A.events[0];
  assert.equal(fixture.uid, digests.uid);
  assert.equal(event.event_id, digests.event);
  assert.equal(bytes('stats.v2.event', fixture.uid, event), digests.canonical_event);
  assert.equal(sha(digests.canonical_event), digests.event_sha256);
  assert.equal(sha(bytes('stats.v2.event', fixture.other_uid, event)), digests.event_other_uid_sha256);
  assert.equal(sha(bytes('stats.v2.batch', fixture.uid, fixture.A)), digests.batch_sha256);
  assert.equal(createHmac('sha256', Buffer.alloc(32))
    .update(bytes('stats.v2.ek', fixture.uid, event.event_id)).digest('hex'), digests.ek_zero_key_hmac_sha256);
});

test('a new epoch drops deleted singers first, and names meet only after that', () => {
  const change = delivery.epoch_change;
  assert.ok(BigInt(change.epoch_after) > BigInt(change.epoch_before));
  assert.deepEqual(change.stale_merge, {status: worker.errors.epoch_changed, code: 'epoch_changed'});
  assert.deepEqual(change.states, ['draft','sealed','awaiting_pull']);
  assert.deepEqual(change.after, ['new_batch','new_batch','drop']);
  assert.equal(change.confirmed_after_reseal,
    change.surviving_confirmed + change.after.filter(a => a === 'new_batch').length);
  const at = step => change.steps.indexOf(step);
  assert.ok(at('full_snapshot') < at('drop_by_old_singer'));
  assert.ok(at('drop_by_old_singer') < at('reseal') && at('reseal') < at('merge_names'));
  for (const row of delivery.same_name) {
    if (row.action === 'drop') assert.equal(row.accepted, 0, row.case);
    // These are the songs that the reversed order would bring back.
    assert.equal(row.merge_first_accepted, row.action === 'drop' ? 1 : undefined, row.case);
  }
});

test('there is no consent flow, and only refused songs are given up', () => {
  assert.ok(!('consent' in api) && !('isolation' in api));
  const {split_then_drop: final, pending_in_current_epoch: waiting, settings} = api.delivery;
  assert.deepEqual(final, ['invalid_event','consent_revoked','event_conflict']);
  assert.deepEqual(waiting, ['consent_capacity', 'profile_capacity']);
  assert.deepEqual(settings, {pending: 'count'});
  for (const row of delivery.erase_time) {
    const kept = row.song_after_confirm_ms >= 0;
    assert.equal(row.accepted, Number(kept), row.case);
  }
  for (const row of delivery.permanent_rejection) {
    assert.ok(final.includes(row.code), row.case);
    assert.ok(row.events + 2 <= worker.limits.pilot_batch_rows);
    assert.equal(row.accepted, row.events - new Set(row.refused).size, row.case);
  }
  for (const key of ['member_id','session_id','member_name_at_grant','session_started_ms']) {
    assert.ok(!(key in worker.consent));
    assert.ok(api.forbidden_keys.includes(key));
  }
  assert.equal(api.initial_share, false);
  assert.equal(worker.limits.active_consents_per_uid, 240);
  // One grant per singer, so the singers are the limit that counts.
  assert.ok(worker.limits.profiles_per_uid < worker.limits.active_consents_per_uid);
  for (const row of delivery.consent_capacity) {
    if (row.active + (row.new ?? 0) > 240) {
      assert.equal(row.status, 422);
      assert.equal(row.code, 'consent_capacity');
      assert.equal(row.after, row.active);
    } else {
      assert.equal(row.status, 200);
    }
  }
});

test('scope revisions follow access and only authorized song rows carry display hints', () => {
  const {host, remote, shared, pulled, revoked} = states;
  const cap = state => state.capabilities.stats_v2;
  for (const state of Object.values(states)) {
    assert.equal(cap(state).session_revision, cap(host).session_revision);
    assert.equal(Object.hasOwn(cap(state), 'account_revision'), cap(state).account);
  }
  assert.ok(cap(remote).session_revision);
  assert.equal(cap(remote).account, false);
  assert.equal(cap(revoked).account, false);
  assert.equal(cap(shared).account_revision, cap(host).account_revision);
  assert.ok(cap(pulled).account_revision);
  assert.notEqual(cap(shared).account_revision, cap(pulled).account_revision);
  assert.ok(pulled.state_revision > shared.state_revision);
  const all = summaries.all;
  for (const song of [all.top_songs[0], all.karaoke_king[1].favorite_song, all.night_owl.song]) {
    assert.equal(song.title, 'Song 1');
    assert.equal(song.owner_name, 'Artist 1');
    assert.equal(song.cover_url, 'https://i0.hdslb.com/fixture.jpg');
  }
  for (const field of ['title', 'owner_name', 'cover_url']) {
    assert.ok(!Object.hasOwn(all.top_songs[2], field));
  }
});

test('Host device fallback and legacy account counts stay out of Remote responses', () => {
  assert.deepEqual(access.rows.find(([actor,ready]) => actor==='host'&&!ready).slice(6), ['device','all']);
  const {only, mixed, capped, pending, filtered, none, remote} = legacy;
  assert.equal(only.totals.sessions, null);
  assert.equal(only.availability.sessions, 'unavailable');
  assert.equal(only.lifetime.confirmed_plays, only.legacy.songs);
  assert.equal(mixed.availability.sessions, 'partial');
  assert.equal(mixed.lifetime.confirmed_plays, 4 + mixed.legacy.songs);
  assert.equal(mixed.totals.plays, 3 + mixed.legacy.songs_in_range);
  assert.equal(filtered.legacy.songs, 1);
  assert.deepEqual(capped.legacy, {songs:0,songs_in_range:0,capped:true});
  assert.equal(pending.legacy_delete_pending, true);
  for (const v of [pending, none, remote]) assert.ok(!Object.hasOwn(v, 'legacy'));
  assert.deepEqual(remote, none);
  const token = key => states[key].capabilities.stats_v2.account_revision;
  assert.notEqual(token('hostPending'), token('host'));
  assert.equal(token('sharedPending'), token('shared'));
});

test('summary shapes exclude private joins and keep sync totals account-only', () => {
  assert.deepEqual(api.availability_reasons, ['missing_clock', 'no_catalog', 'partial', 'unavailable']);
  const publicFields = object => {
    for (const [key, value] of Object.entries(object)) {
      assert.ok(!api.forbidden_keys.includes(key), key);
      if (value && typeof value === 'object') publicFields(value);
    }
  };
  assert.deepEqual(keys(summaries), ['30d','all','session']);
  for (const [range, summary] of Object.entries(summaries)) {
    const session = range === 'session';
    assert.equal(summary.schema, 2);
    assert.equal(summary.scope, session ? 'session' : 'account');
    assert.equal(summary.range, session ? null : range);
    assert.deepEqual(keys(summary), keys(session ? api.common : {...api.common, ...api.account_only}));
    assert.deepEqual(keys(summary.totals), keys(api.totals));
    assert.deepEqual(keys(summary.coverage), keys(api.coverage));
    for (const reason of Object.values(summary.availability)) assert.ok(api.availability_reasons.includes(reason));
    assert.equal(summary.to * 1000, fixture.now_ms);
    publicFields(summary);
  }
  for (const {code, status} of access.queries) {
    if (status !== 200) assert.equal(api.errors[code], status);
  }
});

// A v4 installation has both account songs and independently recorded room plays.
// The two local songs deliberately overlap v1 songs. Neither source seeds v2.
function legacyRecords() {
  const now = fixture.now_ms;
  const {singer_id,display_name} = fixture.A.profiles[0];
  const songs = Array.from({length:scenarios.upgrade.old_uid_events}, (_,i) => ({
    event_id:'11111111-0000-4000-8000-'+String(i+1).padStart(12,'0'),
    singer_id, bvid:'BV0000000001', page:i+1, ended_at:now-(i+1)*60000
  }));
  const played = songs.slice(0,scenarios.upgrade.old_session_plays).reverse().map(song => ({
    key:song.bvid+'_p'+song.page, item_id:'old-'+song.page, bvid:song.bvid,
    page:song.page, aid:1, cid:song.page, title:'Legacy', display_title:'Legacy',
    part_title:'', original_url:'', resolved_url:'', requester_name:display_name,
    threshold_reached:true, played_at:song.ended_at/1000-30, ended_at:song.ended_at/1000
  }));
  const view = {singers:[{singer_id,display_name,name_updated_at:now,last_used_at:now}],
    songs,favlists:[],sources:[]};
  return {
    history:[], session_history:[], session_played:played, session_archives:[],
    previous_session:null, backup:null, gatcha_pool_preferences:{},
    user_sync:{accounts:{[fixture.uid]:{view}},items:{}}
  };
}

test('upgrade fixture declares eight v4 records, a release-only v5 write and zero initial counts', () => {
  const fields = legacyRecords();
  assert.equal(fields.user_sync.accounts[fixture.uid].view.songs.length, 21);
  assert.equal(fields.session_played.length, 2);
  assert.deepEqual(spec.checkpoint, {
    schema_version: 5, format: 1, extra_record: 'stats_v2', record_count: 9,
    write_from: 'complete_client_release', backup_before_upgrade: true, rollback: 'restore_backup'
  });
  assert.equal(keys(fields).length + 1, spec.checkpoint.record_count);
  assert.ok(!(spec.checkpoint.extra_record in fields));
  assert.equal(scenarios.upgrade.expected_session, 0);
  assert.equal(scenarios.upgrade.expected_account, 0);
});

async function seedV4(data) {
  const dir = path.join(data,'host-records');
  await mkdir(dir,{recursive:true});
  const now = fixture.now_ms;
  const records = {};
  for (const [key,value] of Object.entries(legacyRecords())) {
    const bytes = JSON.stringify(value);
    const file = createHash('sha256').update(bytes).digest('hex')+'.part';
    await writeFile(path.join(dir,file),bytes);
    records[key] = [file];
  }
  const state = {session_played_file:'legacy.json',session_started_at:now/1000-600,updated_at:now/1000};
  await writeFile(path.join(data,'host-state.json'),JSON.stringify({schema_version:4,state,records}));
}

// Opt-in: a real Host with an older library and no service that declares v2.
// What an upgraded library answers is checked in Rust, with an admitted service.
if (process.env.BILIKARA_TEST_STATS_V2_NATIVE === '1') describe('a library before the service declares v2', () => {
  let host, home, data;
  before(async () => {
    const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
    assert.ok(binary && path.isAbsolute(binary),'Provide a freshly built native_host_alpha. No implicit build.');
    home = workspaceTempDirectory('stats-v2-');
    data = path.join(home,'data');
    await seedV4(data);
    const env = {...isolatedEnvironment(home),BILIKARA_USER_SYNC_URL:''};
    host = await RunningHost.start(binary,home,[data,path.join(root,'static')],env,true);
    await host.api('/api/session/startup-choice',{choice:'continue'});
    // Continuing may be a no-op. Force a save without adding any new plays.
    await host.api('/api/session-users/add',{name:'New member'});
  });
  after(async () => {
    try { await host?.close(); }
    finally { if (home) await rm(home,{recursive:true,force:true}); }
  });

  test('a durable write keeps the v4 checkpoint and the v1 account', async () => {
    const manifest = JSON.parse(await readFile(path.join(data,'host-state.json'),'utf8'));
    assert.equal(manifest.schema_version,4);
    assert.ok(!(spec.checkpoint.extra_record in manifest.records));
    const parts = await Promise.all(manifest.records.user_sync.map(async name => {
      assert.match(name,/^[a-f0-9]{64}\.part$/);
      return readFile(path.join(data,'host-records',name));
    }));
    const legacy = JSON.parse(Buffer.concat(parts).toString());
    assert.equal(legacy.accounts[fixture.uid].view.songs.length,scenarios.upgrade.old_uid_events);
  });

  test('Host and Remote keep the device summary and see no v2 capability', async () => {
    const remote = new HttpClient(host.base);
    await remote.request('/remote');
    for (const client of [host,remote]) {
      assert.ok(!('stats_v2' in (await client.api('/api/state')).capabilities));
      assert.equal((await client.request(spec.host.summary+'?scope=session')).status,400);
      for (const {query} of access.queries.filter(q => q.status===426)) {
        const device = await client.request(spec.host.summary+query);
        assert.equal(device.status,200,device.body);
        assert.equal(JSON.parse(device.body).data.scope,'device');
      }
    }
  });
});

if (process.env.BILIKARA_TEST_STATS_V2_UI === '1') test('shared scope and opt-in labels in all three locales',async () => {
  const {languages} = JSON.parse(await readFile(path.join(root,'static/i18n.json'),'utf8'));
  for (const [key,expected] of Object.entries(access.locale_keys)) {
    assert.deepEqual(['zh','en','ja'].map(lang => languages[lang][key]),expected,key);
  }
});
