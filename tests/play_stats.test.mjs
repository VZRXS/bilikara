import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { root } from './desktop_construction_support.mjs';
import { buildNativeAlpha } from './native_runtime_artifacts.mjs';
import { HttpClient, RunningHost, isolatedEnvironment } from './native_host_support.mjs';

test('device summary counts current and archived pages and shares public history admission', async () => {
  const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  const home = mkdtempSync(path.join(tmpdir(), 'karaoke-stats-'));
  const data = path.join(home, 'data');
  mkdirSync(data);
  const current = {key:'BV1234567890_p2', item_id:'today', display_title:'Page two', title:'Current video title',
    part_title:'P2', original_url:'', resolved_url:'', bvid:'BV1234567890', aid:1, cid:2, page:2,
    played_at:Date.now()/1000-600, threshold_reached:true, requester_name:'Alice'};
  const archived = {...current, key:'BV1234567890_p1', item_id:'older', requester_name:'   ', page:1, played_at:1, title:'Old title'};
  writeFileSync(path.join(data,'host-state.json'), JSON.stringify({schema_version:1,state:{
    session_started_at:2,updated_at:2,session_played_file:'current.json',session_played:[current],
    session_archives:[{file_name:'old.json',session_started_at:1,items:[archived]}],
  }}));
  let host;
  try {
    host = await RunningHost.start(binary,home,[data,path.join(root,'static')],isolatedEnvironment(home),true);
    await host.api('/api/session/startup-choice',{choice:'continue'});
    // While the list names no service, an ordinary launch must keep both
    // the older checkpoint and the unscoped device summary usable.
    const checkpoint = JSON.parse(readFileSync(path.join(data, 'host-state.json'), 'utf8'));
    assert.equal(checkpoint.schema_version, 3);
    assert.equal(Object.hasOwn(checkpoint.records, 'stats_v2'), false);
    const legacy = await host.request('/api/stats/summary');
    assert.equal(legacy.status, 200);
    const all = JSON.parse(legacy.body).data;
    assert.deepEqual([all.scope,all.range,all.totals.plays,all.totals.sessions,all.totals.distinct_songs],['device','all',2,2,1]);
    assert.equal(all.top_songs[0].title,current.title);
    assert.equal(all.top_songs[0].count,2);
    assert.equal(all.totals.unnamed_plays,1);
    assert.equal(all.karaoke_king[0].count,1);
    assert.equal((await host.api('/api/stats/summary?range=all')).generated_at,all.generated_at);
    const month = await host.api('/api/stats/summary?range=30d');
    assert.equal(month.totals.plays,1);
    assert.equal(month.tag_unavailable,true);
    assert.equal((await host.request('/api/stats/summary?range=year')).status,400);
    // Nobody can sign in to a test build, so its account is unknown, not empty.
    const account=(await host.api('/api/state')).capabilities.account_history;
    assert.deepEqual([account.account,account.status,'account_revision' in account],[false,'unconfigured',false]);
    const accountQuery=`/api/stats/summary?scope=account&range=all&access_revision=${account.access_revision}`;
    const code=async(client,route)=>{const reply=await client.request(route);return [reply.status,JSON.parse(reply.body).code];};
    assert.deepEqual(await code(host,accountQuery),[503,'account_unavailable']);
    assert.deepEqual(await code(host,accountQuery+'0'),[409,'access_changed']);
    assert.deepEqual(await code(host,'/api/stats/summary?scope=account'),[400,'invalid_stats_query']);

    const remote = new HttpClient(host.base);
    assert.equal((await remote.request('/api/stats/summary')).status,403);
    await remote.request('/remote');
    const capabilities=(await remote.api('/api/state')).capabilities;
    assert.equal(capabilities.stats,true);
    assert.equal('account_history' in capabilities,false);
    assert.deepEqual(await code(remote,accountQuery),await code(remote,'/api/stats/summary?unknown=1'));
    assert.equal((await remote.api('/api/stats/summary')).totals.plays,2);

    const epoch='abcdefghijklmnopqrstuv', peer_id='stats-viewer';
    let seq=0;
    const send=(kind,body)=>host.request('/api/internet-remote/dispatch',{peer_id,lane:'bulk',
      message:JSON.stringify({v:1,lane:'bulk',epoch,seq:++seq,id:randomUUID(),kind,body})});
    await host.api('/api/internet-remote/peer/open',{peer_id,epoch,profile:'viewer'});
    const publicHistory = await send('state.get',{});
    assert.equal(publicHistory.status,200);
    assert.equal(JSON.parse(publicHistory.body).data.data.capabilities.stats,true);
    const stats=await send('stats.summary',{range:'30d'});
    assert.equal(stats.status,200);
    assert.deepEqual(JSON.parse(stats.body).data.data.totals,month.totals);
    await host.api('/api/internet-remote/peer/close',{peer_id});
    const history=await send('state.get',{}),denied=await send('stats.summary',{range:'all'});
    assert.notEqual(history.status,200);
    assert.equal(denied.status,history.status);
    assert.equal(JSON.parse(denied.body).code,JSON.parse(history.body).code);
  } finally {
    try { await host?.close(); } finally { rmSync(home,{recursive:true,force:true}); }
  }
});
