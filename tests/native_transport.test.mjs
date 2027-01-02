import assert from 'node:assert/strict';
import http from 'node:http';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { buildNativeHost } from './native_runtime_artifacts.mjs';
import { TransportFixture, transportVideos } from './native_transport_support.mjs';
import { waitFor } from './native_host_support.mjs';
import {allowLocal, checkRestrictedReply, localLibrary, playedRecords, states} from './local_video_records_support.mjs';
import { csvRows } from './native_export_support.mjs';
import { createRequire } from 'node:module';

const executable = process.env.BILIKARA_TRANSPORT_HOST || await buildNativeHost();
const options = {skip: process.platform !== 'linux' ? 'actual Linux local TLS fixture' : false, timeout: 60000};

async function firstState(client) {
  for await (const state of states(client)) return state;
}

const {exportPreviewModel} = createRequire(import.meta.url)('../static/export-download.js');
const preview = data => exportPreviewModel(data,'played');
const exportFile = (client, source) => client.request('/api/playlist/export?format=csv&source='+source);

test('LAN local access changes the next SSE frame, ordinary responses and reconnect without moving the queue', async t => {
  const {host,remote,title,artist} = await localLibrary(t,executable,playedRecords(true));
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const original = await host.api('/api/state');
  const check = (state, visible, owner = false) => {
    assert.equal(state.queue_version,original.queue_version);
    assert.equal(typeof state.played_stats_revision,owner ? 'undefined' : 'string');
    assert.equal(state.capabilities.local_videos,visible ? original.capabilities.local_videos : undefined);
    assert.equal('preview_titles' in state.backup,owner);
    if (visible) assert.equal(state.backup.playlist_count,2);
    else assert.deepEqual(state.backup,{available:false});
    assert.equal(state.previous_session.item_count,visible ? 2 : 1);
    for (const field of ['history','session_history']) assert.equal(state[field].length,visible ? 1 : 0,field);
    for (const song of [state.current_item,state.playlist[0]]) {
      assert.equal(song.display_title,title);
      // Only the Host reads the artist and the source; a granted Remote gets the title and the state.
      assert.equal(song.artist,owner ? artist : undefined);
      assert.equal('media_source' in song,owner);
      assert.equal('local_video' in song,visible);
      assert.equal(song.requester_name,visible ? 'Alice' : '');
    }
    if (visible) {
      assert.equal(state.session_played.length,5);
      assert.ok(!('played_export_preview' in state));
    } else {
      assert.deepEqual(state.session_played,[], 'a hidden last play cannot move an earlier song into the rating window');
      assert.deepEqual(state.played_export_preview,{count:4,titles:['Online-1','Online-2']});
      assert.doesNotMatch(JSON.stringify(state).replaceAll(title,''),/PRIVATE-|file_id|local:host:|\/media\//);
    }
  };
  const streams = [states(remote),states(host)];
  try {
    const initial = await Promise.all(streams.map(async stream => (await stream.next()).value));
    initial.forEach((state,i) => check(state,true,i === 1));
    for (const visible of [false,true,false,true]) {
      await allowLocal(host,visible);
      const current = await remote.api('/api/state');
      assert.ok(current.state_revision > initial[0].state_revision);
      assert.notEqual(current.played_stats_revision,initial[0].played_stats_revision);
      check(current,visible);
      await Promise.all(streams.map(async (stream,i) => {
        let state;
        do { state = (await stream.next()).value; } while (state.state_revision < current.state_revision);
        check(state,visible || i === 1,i === 1);
        initial[i] = state;
      }));
      check(await firstState(remote),visible);
      const internet = await host.api('/api/internet-remote/state');
      assert.deepEqual(internet.session_played,[]);
      assert.ok(!('played_export_preview' in internet));
      assert.ok(!('played_stats_revision' in internet));
      assert.doesNotMatch(JSON.stringify(internet).replaceAll(title,''),/PRIVATE-|file_id|local:host:/);
    }
  } finally { await Promise.all(streams.map(stream => stream.return())); }
});

async function deniedRecovery(remote) {
  const replies = [];
  for (const [route, body = {}] of [
    ['/api/session/startup-choice',{choice:'continue'}], ['/api/session/continue-previous'],
    ['/api/backup/restore'], ['/api/backup/discard'],
  ]) {
    const response = await remote.request(route,body);
    assert.equal(response.status,403,route);
    replies.push(JSON.parse(response.body));
  }
  return replies;
}

test('a local-only backup and previous session look absent and LAN recovery cannot change either', async t => {
  const hidden = playedRecords(true).session_archives[1];
  const empty = await localLibrary(t,executable,playedRecords(false));
  const {host,remote} = await localLibrary(t,executable,{previous_session:hidden,session_archives:[hidden]});
  for (const client of [empty.remote,remote]) await client.api('/api/remote-identity/register',{name:'Guest'});
  await allowLocal(empty.host,false);
  const original = await remote.api('/api/state');
  assert.equal(original.previous_session.item_count,1);
  assert.equal(original.backup.playlist_count,2);
  await allowLocal(host,false);
  const absent = await empty.remote.api('/api/state');
  assert.deepEqual(await deniedRecovery(remote),await deniedRecovery(empty.remote));
  const owner = await host.api('/api/state');
  assert.equal(owner.queue_version,original.queue_version);
  assert.equal(owner.backup.playlist_count,2);
  assert.equal(owner.previous_session.item_count,1);
  for (const state of [await remote.api('/api/state'),await firstState(remote)]) {
    assert.deepEqual(state.previous_session,absent.previous_session);
    assert.deepEqual(state.backup,absent.backup);
  }
});

test('only the Host can restore a mixed previous session and it retains every play', async t => {
  const {host,remote} = await localLibrary(t,executable,{
    ...playedRecords(true),current_item:null,playlist:[],session_played:[],history:[],session_history:[],backup:null,
  });
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  await allowLocal(host,false);
  assert.deepEqual((await remote.api('/api/state')).previous_session,{available:true,item_count:1});
  await deniedRecovery(remote);
  assert.equal((await host.api('/api/state')).previous_session.item_count,2);
  const restored = await host.api('/api/session/continue-previous',{});
  assert.deepEqual(restored.session_played.map(row => row.title),['Online-0','PRIVATE-PAST']);
  const filtered = await remote.api('/api/state');
  assert.deepEqual(preview(filtered),{count:1,titles:['Online-0']});
  assert.doesNotMatch(JSON.stringify(filtered),/PRIVATE-PAST/);
  // Reclaim the existing singer in the restored session.
  await remote.api('/api/remote-identity/register',{name:'Guest',claim:true});
  for (const [client, count] of [[remote,1],[host,2]]) {
    const file = await exportFile(client,'played');
    assert.equal(file.status,200);
    assert.equal(csvRows(file.body).length,count + 1);
  }
});

test('LAN command replies and queue conflicts apply the same grant as the next snapshot', async t => {
  const {host,remote,title} = await localLibrary(t,executable,playedRecords(true));
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const first = await host.api('/api/state');
  for (const enabled of [false, true, false]) {
    await allowLocal(host,enabled);
    const shift = await remote.api('/api/player/key-shift', {
      key_shift:enabled ? 1 : 2, expected_item_incarnation_id:first.current_item.item_incarnation_id,
    });
    const response = await remote.request('/api/playlist/remove', {
      item_id:first.playlist[0].id, expected_queue_version:'earlier',
    });
    const {code,data,snapshot} = JSON.parse(response.body);
    assert.equal(response.status,409);
    assert.equal(code,'queue_changed');
    if (!enabled) checkRestrictedReply(response,title,'LAN conflict');
    assert.equal(snapshot.state_revision, data.state_revision, 'the legacy snapshot must use the same projection as data');
    assert.deepEqual(snapshot, data);
    for (const state of [shift, data, snapshot]) {
      assert.equal(state.queue_version,first.queue_version);
      assert.equal(state.player_settings.key_shift,enabled ? 1 : 2);
      assert.equal(state.playlist[0].id,first.playlist[0].id);
      assert.equal('local_video' in state.current_item,enabled);
      assert.ok(!('media_source' in state.current_item));
      assert.equal(state.history.length,enabled ? 1 : 0);
      assert.equal(preview(state).count,enabled ? 5 : 4);
    }
  }
  const owner = decoded(await host.request('/api/playlist/remove',{
    item_id:first.playlist[0].id,expected_queue_version:'earlier',
  }));
  assert.equal(owner.code,'queue_changed');
  assert.deepEqual(owner.snapshot,owner.data);
  assert.equal(owner.snapshot.current_item.media_source.file_id,first.current_item.media_source.file_id);
  assert.equal(owner.snapshot.history.length,1);
  assert.ok('preview_titles' in owner.snapshot.backup);
});

const queueWrites = [
  ['playlist/remove','playlist.remove'],
  ['playlist/reorder','playlist.move'],
  ['playlist/move-next','playlist.move_next'],
  ['playlist/play-now','playlist.play_now'],
  ['playlist/resort','playlist.resort'],
  ['player/next','playback.next'],
  ['player/control',null],
];
for (const network of ['LAN','public']) {
  test(network+' queue writes project success, stale versions and errors throughout the reply', async t => {
    for (const [route,kind] of queueWrites) {
      // Both LAN Next routes map to the single public playback.next command.
      if (network === 'public' && !kind) continue;
      await t.test(route,async t => {
        const {host,remote,title} = await localLibrary(t,executable,playedRecords(true));
        await allowLocal(host,false);
        const peer = Object.assign(new TransportFixture(),{host,epoch:'abcdefghijklmnopqrstuv',sequences:{control:0,bulk:0}});
        if (network === 'public') {
          await peer.open();
          accepted(await peer.remote('session.set_identity',{name:'Guest'}));
        } else await remote.api('/api/remote-identity/register',{name:'Guest'});
        const {current_item,playlist,playback_generation,queue_version,revision} = await peer.state();
        const fields = route.startsWith('player/') ? {playback_generation} : {expected_revision:revision};
        if (route === 'player/control') Object.assign(fields,{action:'next-track',item_id:current_item.id});
        if (route.startsWith('playlist/') && route !== 'playlist/resort') fields.item_id = playlist[0].id;
        if (route === 'playlist/reorder') fields.target_index = 0;
        const send = async (version,other = {}) => {
          const body = {...fields,expected_queue_version:version,...other};
          const response = network === 'public' ? await peer.remote(kind,body) : await remote.request('/api/'+route,body);
          return checkRestrictedReply(response,title,network+' '+route);
        };
        const stale = await send('0'.repeat(64));
        if (network === 'public') {
          assert.equal(stale.data.accepted,false);
          assert.equal(stale.data.code,'queue_changed');
          assert.equal(stale.data.stale,true);
          assert.equal(stale.data.data.queue_version,queue_version);
        } else {
          assert.equal(stale.code,'queue_changed');
          assert.equal(stale.snapshot.queue_version,queue_version);
          if (route !== 'player/control') assert.deepEqual(stale.snapshot,stale.data);
        }
        const success = await send(queue_version);
        assert.equal(success.ok,true,success.code);
        if (network === 'public') assert.equal(success.data.accepted,true,success.data.code);
        const state = network === 'public' ? success.data.data : success.data;
        assert.ok(state.state_revision);
        assert.equal(state.current_item.display_title,title);
        const bad = await send(42,route === 'player/control' ? {action:'invalid'} : {});
        assert.equal(bad.ok,false);
        assert.notEqual(bad.code,'queue_changed');
      });
    }
  });
}

test('LAN and public player and identity writes keep nested states and refusals restricted', async t => {
  const {host,remote,title} = await localLibrary(t,executable,playedRecords(true));
  await allowLocal(host,false);
  const peer = Object.assign(new TransportFixture(),{host,epoch:'abcdefghijklmnopqrstuv',sequences:{control:0,bulk:0}});
  await peer.open();
  const lan = async (path,body) => checkRestrictedReply(await remote.request('/api/'+path,body),title,path);
  const rtc = async (kind,body) => checkRestrictedReply(await peer.remote(kind,body),title,kind);
  assert.equal((await lan('remote-identity/register',{name:''})).ok,false);
  assert.equal((await rtc('session.set_identity',{name:''})).ok,false);
  assert.equal((await lan('remote-identity/register',{name:'Guest'})).ok,true);
  assert.equal((await rtc('session.set_identity',{name:'Other'})).data.accepted,true);
  const {current_item,playlist,playback_generation,session_user_entries} = await peer.state();
  for (const name of ['Guest','Other']) {
    const user_id = session_user_entries.find(user => user.name === name).id;
    const rename = expected_name => {
      const body = {user_id,expected_name,name:name+' 2'};
      return name === 'Guest' ? lan('remote-identity/rename',body) : rtc('session.rename',body);
    };
    assert.equal((await rename('Earlier')).code,'session_users_changed');
    assert.equal((await rename(name)).ok,true);
    if (name === 'Other') {
      const resumed = await rtc('session.resume',{user_id});
      assert.ok(resumed.data.data.state.state_revision);
      assert.equal((await rtc('session.resume',{user_id:''})).ok,false);
    }
  }
  // A peer marks the member it is registered as and nobody else.
  const marked = async () => (await peer.state()).session_user_entries.filter(user => user.away).map(user => user.name);
  assert.deepEqual(await marked(),[]);
  const left = await rtc('session.set_away',{away:true});
  assert.equal(left.data.accepted,true);
  assert.deepEqual(left.data.data.session_user_entries.map(user => [user.name,user.away]),[['Alice',false],['Guest 2',false],['Other 2',true]]);
  const [alice,guest] = ['Alice','Guest'].map(name => session_user_entries.find(user => user.name === name).id);
  assert.equal((await rtc('session.set_away',{away:true,user_id:guest})).ok,false);
  assert.deepEqual(await marked(),['Other 2']);
  // The last one who leaves stops the song, through the same pause as everywhere.
  await host.api('/api/session-users/away',{away:true,user_id:alice});
  assert.equal((await rtc('session.set_away',{away:false})).data.accepted,true);
  assert.equal((await lan('session-users/away',{away:true})).ok,true);
  assert.equal((await host.api('/api/state')).player_control_command,null);
  assert.equal((await rtc('session.set_away',{away:true})).data.accepted,true);
  assert.equal((await host.api('/api/state')).player_control_command.action,'pause');
  assert.deepEqual(await marked(),['Alice','Guest 2','Other 2']);
  assert.equal((await rtc('session.set_away',{away:false})).data.accepted,true);
  await host.api('/api/session-users/away',{away:false,user_id:alice});
  assert.equal((await lan('session-users/away',{away:false})).ok,true);
  assert.deepEqual(await marked(),[]);

  const target = {item_id:current_item.id,playback_generation};
  const current = current_item.item_incarnation_id, stale = playlist[0].item_incarnation_id;
  for (const [route,body] of [
    ['volume',{volume_percent:61}],['volume',{is_muted:true}],
    ['key-shift',{key_shift:2}],['av-delay-action',{type:'adjust',delta_ms:50}],
  ]) {
    const send = expected_item_incarnation_id => lan('player/'+route,{...body,expected_item_incarnation_id});
    const success = await send(current);
    assert.ok((success.data?.state || success.data)?.state_revision,route);
    assert.equal((await send(stale)).code,'stale_item',route);
    assert.equal((await send(42)).ok,false,route);
  }
  for (const [kind,body] of [
    ['player.set_volume',{volume_percent:60,expected_item_incarnation_id:current}],
    ['player.set_muted',{is_muted:false}],['player.set_key_shift',{key_shift:1}],
    ['player.av_delay_action',{type:'reset_local'}],['player.set_av_delay',{effective_delay_ms:50}],
    ['playback.play',target],['playback.pause',target],['playback.toggle',target],
    ['playback.seek_relative',{...target,delta_seconds:2}],['playback.seek_absolute',{...target,target_seconds:4}],
  ]) {
    const success = await rtc(kind,body);
    assert.equal(success.data?.accepted,true,kind);
    assert.ok(success.data.data.state_revision,kind);
    if (kind.startsWith('playback.')) {
      const refused = await rtc(kind,{...body,playback_generation:playback_generation+1});
      assert.equal(refused.data.stale,true,kind);
    }
    assert.equal((await rtc(kind,{})).ok,false,kind);
  }
  const wrong = await rtc('player.set_volume',{volume_percent:50,expected_item_incarnation_id:stale});
  assert.equal(wrong.code,'item_incarnation_mismatch');
  // This synthetic library has no cached artifact or alternate audio.
  // A stale target and an unavailable track must both fail without a record.
  const malformed = {item_id:current_item.id,variant_id:'',expected_item_incarnation_id:current,
    expected_revision:(await peer.state()).revision};
  assert.equal((await rtc('player.set_audio_variant',malformed)).ok,false);
  for (const expected_item_incarnation_id of [current,stale]) {
    const item = {item_id:current_item.id,expected_item_incarnation_id};
    for (const [route,extra] of [['audio-variant',{variant_id:'missing'}],['retry',{force:true}],['audio',{page:3}]]) {
      const path = route === 'audio-variant' ? 'player/'+route : 'cache/'+route;
      const refusal = await lan(path,{...item,...extra});
      assert.equal(refusal.ok,false,path);
      const kind = route === 'audio-variant' ? 'player.set_audio_variant' : 'cache.retry';
      const body = {...item,expected_revision:(await peer.state()).revision,...(route === 'audio' ? {audio_page:3} : extra)};
      const reply = await rtc(kind,body);
      if (expected_item_incarnation_id === stale) assert.equal(reply.data?.stale,true,kind);
      else if (route !== 'audio-variant') assert.equal(reply.ok,false,kind);
    }
  }
});

test('LAN exports, archive counts and cached device reports follow local access, even with no rateable play', async t => {
  const {host,remote} = await localLibrary(t,executable,playedRecords(true));
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  for (const visible of [true,false,true]) {
    await allowLocal(host,visible);
    for (const client of [host,remote,host]) {
      const include = client === host || visible;
      const all = await client.api('/api/stats/summary?range=all');
      assert.equal(all.totals.plays,include ? 8 : 5);
      const sessions = await client.api('/api/played-sessions');
      assert.deepEqual(sessions.map(s => s.count),include ? [2,1] : [1]);
      const hidden = await exportFile(client,'played-hidden.json');
      assert.equal(hidden.status,include ? 200 : 404);
      if (!include) {
        const absent = await exportFile(client,'played-absent.json');
        assert.equal(absent.status,404);
        assert.deepEqual(JSON.parse(hidden.body),JSON.parse(absent.body));
      }
      for (const [source,count] of [['played',include ? 5 : 4],['played-mixed.json',include ? 2 : 1]]) {
        const file = await exportFile(client,source);
        assert.equal(file.status,200);
        const rows = csvRows(file.body).slice(1);
        assert.equal(rows.length,count);
        if (!include) assert.doesNotMatch(file.body.toString(),/PRIVATE-|local:host:/);
        if (source === 'played') {
          const model = preview(await client.api('/api/state'));
          assert.deepEqual(model,{count,titles:['Online-1','Online-2']});
          model.titles.forEach((title,i) => assert.ok(rows[i].includes(title)));
        }
      }
      if (!include) assert.doesNotMatch(JSON.stringify([all,sessions]),/PRIVATE-|local:host:|played-hidden/);
    }
  }
});

test('a network-only LAN keeps all five export rows, ordering and device cache when the switch closes', async t => {
  const {host,remote} = await localLibrary(t,executable,playedRecords(false));
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const before = await remote.api('/api/state');
  const summary = await remote.api('/api/stats/summary?range=all');
  const csv = await exportFile(remote,'played');
  assert.equal(csv.status,200);
  assert.equal(csvRows(csv.body).length,6);
  assert.equal(summary.totals.plays,5);
  assert.deepEqual(preview(before),{count:5,titles:['Online-1','Online-2']});
  assert.ok(!('played_export_preview' in before));
  assert.equal(typeof before.played_stats_revision,'string');
  await allowLocal(host,false);
  const limited = await remote.api('/api/state');
  assert.equal(limited.played_stats_revision,before.played_stats_revision);
  assert.deepEqual(limited.session_played,before.session_played.slice(-2));
  assert.deepEqual(limited.played_export_preview,preview(before));
  assert.deepEqual(preview(limited),preview(before));
  assert.deepEqual((await exportFile(remote,'played')).body,csv.body);
  assert.deepEqual(await remote.api('/api/stats/summary?range=all'),summary);
  for (const enabled of [true,false,true]) {
    await allowLocal(host,enabled);
    const next = await remote.api('/api/state');
    assert.equal(next.played_stats_revision,before.played_stats_revision);
    assert.deepEqual(preview(next),preview(before));
    const conflict = decoded(await remote.request('/api/playlist/resort',{expected_queue_version:'earlier'}));
    assert.equal(conflict.code,'queue_changed');
    for (const state of [conflict.snapshot,conflict.data]) {
      assert.equal(state.played_stats_revision,before.played_stats_revision);
      assert.deepEqual(state.session_played,next.session_played);
      assert.deepEqual(preview(state),preview(before));
      assert.equal('played_export_preview' in state,!enabled);
    }
  }
});

test('an empty saved session remains visible when the LAN grant closes in a network-only library', async t => {
  // The legacy native HTTP contract lists empty sessions. They are distinct
  // from an archive that disappeared because every song in it was local.
  const seed = {...playedRecords(false), session_archives:[
    {file_name:'played-empty.json',session_started_at:1,items:[]},
  ]};
  const {host,remote} = await localLibrary(t,executable,seed);
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const list = () => remote.api('/api/played-sessions');
  const original = await list();
  assert.equal(original[0]?.id,'played-empty.json');
  assert.equal(original[0]?.count,0);
  const before = await exportFile(remote,'played-empty.json');
  assert.equal(before.status,200);
  assert.equal(csvRows(before.body).length,1);
  await allowLocal(host,false);
  assert.deepEqual(await list(),original);
  const after = await exportFile(remote,'played-empty.json');
  assert.equal(after.status,before.status);
  assert.deepEqual(after.body,before.body);
});

test('LAN device refresh covers an archived local play with no local songs in this session', async t => {
  const seed = {...playedRecords(false),session_archives:playedRecords(true).session_archives};
  const {host,remote} = await localLibrary(t,executable,seed);
  const open = await remote.api('/api/state');
  assert.equal((await remote.api('/api/stats/summary?range=all')).totals.plays,8);
  await allowLocal(host,false);
  const limited = await remote.api('/api/state');
  assert.notEqual(limited.played_stats_revision,open.played_stats_revision);
  assert.equal((await remote.api('/api/stats/summary?range=all')).totals.plays,6);
  await allowLocal(host,true);
  assert.equal((await remote.api('/api/state')).played_stats_revision,open.played_stats_revision);
});

test('a saved export sharing the active session name can disappear without changing its device totals', async t => {
  const archived = {...playedRecords(true).session_archives[1],file_name:'played-now.json'};
  const {host,remote} = await localLibrary(t,executable,{...playedRecords(false),session_archives:[archived]});
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const open = await remote.api('/api/state');
  const totals = () => remote.api('/api/stats/summary?range=all').then(report => report.totals.plays);
  assert.equal(await totals(),5);
  assert.equal((await remote.api('/api/played-sessions'))[0]?.id,archived.file_name);
  await allowLocal(host,false);
  assert.equal(await totals(),5);
  assert.deepEqual(await remote.api('/api/played-sessions'),[]);
  assert.notEqual((await remote.api('/api/state')).played_stats_revision,open.played_stats_revision);
});

test('local records never cross the Internet state projection or expose cache files to Remotes', {timeout:90000}, async t => {
  const {host,remote,current,waiting,title,artist} = await localLibrary(t,executable);
  const state = await remote.api('/api/state');
  assert.ok(!('artist' in state.current_item));
  assert.equal(state.history[0].display_title,title);
  assert.ok(!('preview_titles' in state.backup));
  for (const client of [remote,host,remote]) {
    const event = await firstState(client);
    const owner = client === host;
    assert.deepEqual(event.current_item.media_source,owner ? current.media_source : undefined);
    assert.equal(event.current_item.display_title,title);
    assert.equal(event.session_played[0].artist,owner ? artist : undefined);
    assert.equal('preview_titles' in event.backup,owner);
    assert.doesNotMatch(JSON.stringify(event),/PRIVATE-(ROOT|SUB|BOOKMARK|EMBEDDED|OS)/);
  }
  assert.equal((await remote.request('/media/artifacts/i1/a1/video-p1.mp4')).status,403);
  assert.equal((await remote.request('/api/internet-remote/state')).status,403);
  const invalid = await host.request('/api/cache/audio',{item_id:current.id,
    expected_item_incarnation_id:state.current_item.item_incarnation_id,page:3});
  assert.equal(invalid.status,400);
  assert.doesNotMatch(invalid.body.toString(),/PRIVATE-|file_id/);
  const forged = await remote.request('/api/playlist/add',{media_source:current.media_source});
  assert.equal(forged.status,400);
  assert.doesNotMatch(forged.body.toString(),/PRIVATE-|file_id/);
  for (let i=0; i<2; i++) {
    const view = await host.api('/api/internet-remote/state');
    assert.deepEqual(view.history,[]);
    assert.deepEqual(view.session_played,[]);
    for (const item of [view.current_item,view.playlist[0]]) {
      assert.equal(item.display_title,title);
      assert.ok(!('media_source' in item));
      assert.equal(item.requester_name,'');
      assert.equal(item.cover_url,'');
      assert.equal(item.bvid,'');
    }
    const wire = JSON.stringify(view);
    assert.equal(wire.split(title).length,3);
    assert.doesNotMatch(wire.replaceAll(title,''),/PRIVATE-|local:host:|file_id|\/media\//);
    for (const song of [current,waiting]) assert.ok(!wire.includes(song.media_source.file_id));
  }
});

test('local records are absent from peer statistics, mutations and rejected requests', {timeout:90000}, async t => {
  const {host,current,title,played} = await localLibrary(t,executable);
  const peer = Object.assign(new TransportFixture(),{host,epoch:'abcdefghijklmnopqrstuv',sequences:{control:0,bulk:0}});
  await peer.open();
  const identity = await peer.remote('session.set_identity',{name:'Alice'});
  accepted(identity);
  assert.doesNotMatch(identity.body.toString().replaceAll(title,''),/PRIVATE-|file_id|local:host:/);
  const state = await peer.state();
  const expected_revision = state.revision;
  const item = {item_id:current.id,expected_item_incarnation_id:state.current_item.item_incarnation_id,expected_revision};
  for (const [kind,body,lane] of [
    ['playlist.add',{catalog_item_id:played.key,expected_revision},'bulk'],
    ['cache.retry',{...item,audio_page:3}],
    ['cache.retry',{...item,force:true}],
    ['rating.submit',{play_id:current.id,score:5}],
    ['rating.submit',{play_id:played.item_id,score:5}],
    ['media.read',{url:'/media/artifacts/i1/a1/video-p1.mp4'},'bulk'],
  ]) {
    const rejected = await peer.remote(kind,body,lane);
    assert.ok(!rejected.json.ok || rejected.json.data.accepted === false,kind);
    assert.doesNotMatch(rejected.body.toString(),/PRIVATE-|file_id|local:host:|\/media\//);
  }
  for (let i=0;i<2;i++) {
    const device = await host.api('/api/stats/summary?range=all');
    assert.equal(device.totals.plays,1);
    assert.equal(device.top_songs[0].title,title);
    const summary = await peer.remote('stats.summary',{range:'all'});
    accepted(summary);
    assert.equal(summary.json.data.data.totals.plays,0);
    assert.deepEqual(summary.json.data.data.top_songs,[]);
    assert.doesNotMatch(summary.body.toString(),/PRIVATE-|file_id|local:host:/);
  }
  assert.deepEqual((await peer.state()).song_ratings,[]);
  await host.api('/api/internet-remote/peer/close',{peer_id:'fixture-peer'});
});

test('actual catalog replies can exceed 512KiB while local HTTP keeps the full data', options, async () => {
  const fixture = await TransportFixture.start(executable);
  try {
    const local = await fixture.host.api('/api/catalog/search?q=oversized-public-contract&limit=80');
    const remote = await fixture.remote('catalog.search', {query:'oversized-public-contract',limit:80}, 'bulk');
    assert.equal(remote.status,200); assert.equal(remote.json.data.accepted,true);
    assert.equal(local.items.length,80); assert.equal(remote.json.data.data.items.length,80);
    const localBytes = Buffer.byteLength(JSON.stringify(local));
    const publicBytes = Buffer.byteLength(JSON.stringify({type:'response',...remote.json.data}));
    assert.ok(localBytes>524288 && publicBytes>524288, JSON.stringify({localBytes,publicBytes}));
    assert.deepEqual(remote.json.data.data.items.map(row=>row.bvid),local.items.map(row=>row.bvid));
    assert.equal(remote.json.data.data.items[0].title,'界'.repeat(512));
    assert.equal(remote.json.data.data.items[0].tag_5,'曲'.repeat(400));
    assert.equal((await fixture.remote('connection.health',{})).json.data.accepted,true);
  } finally { await fixture.close(); }
});
function accepted(response) { assert.equal(response.status,200,response.body.toString()); assert.equal(response.json.ok,true); assert.equal(response.json.data.accepted,true); }
function decoded(response) { return JSON.parse(response.body); }

test('actual LAN/Internet controls remain queued until Host consumption; ACKs preserve current heads', options, async () => {
  const fixture = await TransportFixture.start(executable), host = fixture.host;
  try {
    const target = await fixture.target();
    const [lan,internet] = await Promise.all([host.request('/api/player/control',{...target,action:'seek-relative',delta_seconds:7}),fixture.remote('playback.seek_relative',{...target,delta_seconds:11})]);
    assert.equal(lan.status,200);accepted(internet);
    assert.deepEqual((await fixture.drain()).map(row=>row.delta_seconds).sort((a,b)=>a-b),[7,11]);
    await host.api('/api/player/control',{...target,action:'pause'}); const head=(await fixture.state()).player_control_command;
    await host.api('/api/player/control-ack',{seq:head.seq+100});assert.deepEqual((await fixture.state()).player_control_command,head);
    const first=(await fixture.drain())[0];await host.api('/api/player/control',{...target,action:'play'});const next=(await fixture.state()).player_control_command;
    for(const seq of [first.seq,first.seq]){await host.api('/api/player/control-ack',{seq});assert.deepEqual((await fixture.state()).player_control_command,next);}
    const forbidden=await fixture.remoteClient.request('/api/player/control-ack',{seq:next.seq});assert.equal(forbidden.status,403);
    for(const seq of [0,true,-1,2**53,1.5]){const invalid=await host.request('/api/player/control-ack',{seq});assert.equal(invalid.status,400);assert.deepEqual((await fixture.state()).player_control_command,next);}
    assert.equal((await fixture.drain()).length,1);
  }finally{await fixture.close();}
});

test('actual simultaneous Next executes once; saturation recovers and reset retires old controls', options, async () => {
  const fixture=await TransportFixture.start(executable),host=fixture.host;
  try{
    const target=await fixture.target(),before=await fixture.state();accepted(await fixture.remote('playback.next',{playback_generation:target.playback_generation}));
    const responses=await Promise.all([host.request('/api/player/next',{playback_generation:target.playback_generation}),host.request('/api/player/next',{playback_generation:target.playback_generation})]);
    assert.deepEqual(responses.map(row=>row.status).sort(),[200,409]);assert.equal(decoded(responses.find(row=>row.status===409)).code,'playback_generation_mismatch');
    assert.equal((await fixture.target()).item_id,before.playlist[0].id);const obsolete=await fixture.remote('playback.seek_relative',{...target,delta_seconds:11});assert.equal(obsolete.json.data.accepted,false);assert.equal(obsolete.json.data.stale,true);
    assert.equal((await fixture.state()).player_control_command,null);
    const current=await fixture.target();for(let i=0;i<16;i++)await host.api('/api/player/control',{...current,action:'pause'});
    const first=(await fixture.state()).player_control_command;
    const busy=await host.request('/api/player/control',{...current,action:'play'});assert.equal(busy.status,429);assert.equal(decoded(busy).code,'player_busy');
    const remoteBusy=await fixture.remote('playback.pause',current);assert.equal(remoteBusy.status,429);assert.equal(remoteBusy.json.code,'player_busy');
    assert.equal((await fixture.drain()).length,16);await host.api('/api/player/control',{...current,action:'play'});await host.api('/api/player/reset',{});assert.equal((await fixture.state()).player_control_command,null);
    const late=await host.request('/api/player/control',{...current,action:'pause'});assert.equal(late.status,409);assert.equal(decoded(late).code,'stale_command');
    await host.api('/api/player/control',{...await fixture.target(),action:'play'});const next=(await fixture.state()).player_control_command;assert.ok(next.seq>first.seq);await host.api('/api/player/control-ack',{seq:first.seq});assert.deepEqual((await fixture.state()).player_control_command,next);
  }finally{await fixture.close();}
});

test('actual absolute writes follow commit order; LAN/Internet adjustments add and epochs revoke', options, async () => {
  const fixture=await TransportFixture.start(executable),host=fixture.host;let pending;
  try{
    const bytes=Buffer.from(JSON.stringify({key_shift:-1}));let request,complete;
    pending=new Promise((resolve,reject)=>{request=http.request(host.base+'/api/player/key-shift',{method:'POST',headers:{Origin:host.base,Cookie:[...host.cookies].map(([k,v])=>`${k}=${v}`).join('; '),'Content-Type':'application/json','Content-Length':bytes.length},timeout:10000},response=>{const chunks=[];response.on('data',data=>chunks.push(data));response.on('end',()=>resolve({status:response.statusCode,body:Buffer.concat(chunks)}));response.on('error',reject);});request.on('error',reject);request.on('timeout',()=>request.destroy(Error('held request deadline')));request.write(bytes.subarray(0,3));complete=()=>request.end(bytes.subarray(3));});
    let finished=false;pending.then(()=>{finished=true;});await delay(30);accepted(await fixture.remote('player.set_key_shift',{key_shift:2}));assert.equal(finished,false);assert.equal((await fixture.state()).player_settings.key_shift,2);complete();assert.equal((await pending).status,200);assert.equal((await fixture.state()).player_settings.key_shift,-1);
    const [lan,internet]=await Promise.all([host.request('/api/player/av-delay-action',{type:'adjust',delta_ms:50}),fixture.remote('player.av_delay_action',{type:'adjust',delta_ms:50})]);assert.equal(lan.status,200);accepted(internet);assert.equal((await fixture.state()).player_settings.av_offset_ms,100);
    for(const action of [{type:'toggle_lock'},{type:'adjust',delta_ms:50},{type:'reset_local'}])accepted(await fixture.remote('player.av_delay_action',action));const settings=(await fixture.state()).player_settings;assert.equal(settings.av_offset_ms,100);assert.equal(settings.av_delay.locked,true);
    await host.api('/api/player/av-delay-action',{type:'set_effective',effective_delay_ms:0});
    const adjustments=await Promise.all([0,1].map(()=>host.request('/api/player/av-delay-action',{type:'adjust',delta_ms:50})));assert.deepEqual(adjustments.map(result=>result.status),[200,200]);assert.equal((await fixture.state()).player_settings.av_offset_ms,100);
    const old=fixture.epoch;await host.api('/api/internet-remote/peer/close',{peer_id:'fixture-peer'});await host.api('/api/player/key-shift',{key_shift:1});assert.equal((await fixture.remote('connection.health',{})).json.ok,false);
    fixture.epoch='z'.repeat(22);await fixture.open();assert.equal((await fixture.remote('connection.health',{},'control',old)).json.ok,false);accepted(await fixture.remote('session.set_identity',{name:'Internet ID'}));accepted(await fixture.remote('playback.pause',await fixture.target()));await host.api('/api/player/key-shift',{key_shift:3});assert.equal((await fixture.state()).player_settings.key_shift,3);
  }finally{if(pending)await pending.catch(()=>{});await fixture.close();}
});

test('actual delayed metadata rechecks duplicates after concurrent remove and reorder', options, async () => {
  const fixture=await TransportFixture.start(executable),host=fixture.host;let pending,gate;
  try{
    const before=await fixture.state(),removed=before.playlist[0].id,remaining=before.playlist[1].id;
    gate=fixture.gate('metadata',1);let completed=false;
    pending=fixture.remote('playlist.add',{catalog_item_id:transportVideos[3],position:'tail',allow_repeat:false,expected_revision:before.revision},'bulk').then(value=>{completed=true;return value;});
    pending.catch(()=>{});
    await fixture.wait(gate);accepted(await fixture.remote('playback.pause',await fixture.target()));assert.equal(completed,false);
    // Identical guest reads intentionally share one upstream flight. A real
    // synthetic login changes the credential scope, so the second metadata
    // request can finish independently while the first completion is held.
    await host.api('/api/bbdown/login/start',{});await waitFor(async()=>JSON.stringify((await fixture.state()).bbdown).includes('"logged_in":true'),'synthetic login did not complete');
    await fixture.add(transportVideos[3]);const added=(await fixture.state()).playlist.find(item=>item.bvid===transportVideos[3]);assert.ok(added);
    await host.api('/api/playlist/remove',{item_id:removed});await host.api('/api/playlist/reorder',{item_id:added.id,index:0});
    const stale=await fixture.remote('playlist.move',{item_id:remaining,target_index:0,expected_revision:before.revision});assert.equal(stale.json.data.accepted,false);assert.equal(stale.json.data.stale,true);
    gate.release();const result=await pending;assert.equal(result.status,409,JSON.stringify(result.json));assert.equal(result.json.ok,false);assert.equal(result.json.code,'duplicate_session_request');
    const after=await fixture.state();assert.deepEqual(after.playlist.map(item=>item.id),[added.id,remaining]);assert.ok(after.revision>before.revision);
  }finally{gate?.release();if(pending)await pending.catch(()=>{});await fixture.close();}
});

test('actual upstream catalog search holds no state lock or control lane', options, async () => {
  const fixture=await TransportFixture.start(executable);let pending,gate;
  try{
    gate=fixture.gate('search');let completed=false;
    pending=fixture.remote('catalog.search',{query:'synthetic',limit:5},'bulk').then(value=>{completed=true;return value;});
    await fixture.wait(gate);accepted(await fixture.remote('playback.pause',await fixture.target()));assert.equal(completed,false);
    assert.deepEqual((await fixture.drain()).map(command=>command.action),['pause']);gate.release();const result=await pending;
    assert.equal(result.status,200);assert.equal(result.json.data.accepted,true);assert.deepEqual(result.json.data.data.items.map(row=>row.bvid),transportVideos);
  }finally{gate?.release();if(pending)await pending.catch(()=>{});await fixture.close();}
});

test('actual racing Internet control and generation changes never publish a retired control', options, async () => {
  const fixture=await TransportFixture.start(executable),host=fixture.host;
  try{
    for(let count=0;count<12;count++){
      const target=await fixture.target();const [control,change]=await Promise.all([
        fixture.remote('playback.seek_relative',{...target,delta_seconds:7}),host.request('/api/player/restart-program',{}),
      ]);
      assert.equal(change.status,200);assert.ok([200,409].includes(control.status));const after=await fixture.state();
      assert.ok(after.playback_generation>target.playback_generation);assert.equal(after.player_control_command,null);
      const late=await fixture.remote('playback.seek_relative',{...target,delta_seconds:7});assert.equal(late.json.data.accepted,false);assert.equal(late.json.data.stale,true);
    }
  }finally{await fixture.close();}
});
