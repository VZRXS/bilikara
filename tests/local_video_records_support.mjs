// A format-6 library with synthetic registrations only. No index, account,
// source directory, media files or provider service is needed.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdir, mkdtemp, readFile, rm, writeFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {root} from './desktop_construction_support.mjs';
import {HttpClient, RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {buildNativeHost} from './native_runtime_artifacts.mjs';

const source = digit => ({provider:'local', device_id:'host', file_id:digit.repeat(32)});
const title = '【ニコカラ】PRIVATE-FILENAME-BV1234567890';
const artist = 'PRIVATE-ARTIST';
const label = {title, display_title:title, artist, original_url:'', resolved_url:''};
const identity = {bvid:'', page:1, aid:0, cid:0, part_title:''};
const song = (digit, id) => ({...label, ...identity, media_source:source(digit), id:id.repeat(32),
  requester_name:'Alice', duration_ms:30000, cache_message:'', cover_url:'', embed_url:''});
const current = song('a','1'), waiting = song('b','2');
const history = {...label, media_source:current.media_source, key:'local:host:'+current.media_source.file_id,
  requester_name:'Alice', requested_at:20, request_count:1};
const played = {...label, ...identity, media_source:current.media_source, key:history.key, requester_name:'Alice',
  item_id:'previous', played_at:11, ended_at:19, threshold_reached:true};
const records = {
  current_item:current, playlist:[waiting], history:[history], session_history:[history], session_played:[played],
  session_archives:[], previous_session:null, gatcha_pool_preferences:{},
  backup:{current_item:current,playlist:[waiting],updated_at:20},
};

// Inspect the whole response, including legacy siblings of data. The only
// permitted copies of a local title are the current and waiting rows.
export function checkRestrictedReply(response, localTitle, operation, fileIds = [current,waiting].map(item => item.media_source.file_id)) {
  const reply = JSON.parse(response.body);
  const rows = new Set();
  for (const state of [reply.snapshot,reply.data,reply.data?.state,reply.data?.data,reply.data?.data?.state]) {
    if (!state?.state_revision || !Array.isArray(state.playlist)) continue;
    for (const row of [state.current_item,...state.playlist]) {
      if (row?.display_title !== localTitle) continue;
      assert.equal(row.requester_name,'',operation);
      assert.ok(!row.requester_user_id && !row.media_source,operation);
      assert.ok(!JSON.stringify(row).includes('/media/'),operation);
      rows.add(row);
    }
  }
  const wire = JSON.stringify(reply,function(key,value) {
    if (key === 'display_title' && rows.has(this)) return;
    return value;
  });
  assert.ok(!wire.includes(localTitle) && fileIds.every(id => !wire.includes(id)),operation);
  assert.equal(/PRIVATE-|file_id|local:host:|Voice [13]|"requester_name":"Alice"/.test(wire),false,operation);
  return reply;
}

export async function localLibrary(t, executable, overrides = {}) {
  executable ||= process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
  const home = await mkdtemp(path.join(tmpdir(),'registered-local-'));
  const data = path.join(home,'data'), directory = path.join(data,'host-records');
  let host;
  t.after(async () => {
    try {
      if (host) {
        await host.close();
        assert.ok(host.outputContains('bootstrapUrl'), 'the Host readiness line was observed');
        for (const marker of ['PRIVATE-', 'local:host:', current.media_source.file_id, waiting.media_source.file_id]) {
          assert.equal(host.outputContains(marker), false, 'Host output exposed a local record');
        }
      }
    } finally { await rm(home,{recursive:true,force:true}); }
  });
  await mkdir(directory,{recursive:true});
  const manifest = {schema_version:6, state:{
    current_item:null,playlist:[],session_users:['Alice'],session_started_at:10,
    session_played_file:'played-now.json',updated_at:21,
  },records:{}};
  const seed = {...records, ...overrides};
  for (const [field,value] of Object.entries(seed)) {
    const bytes = JSON.stringify(value), name = createHash('sha256').update(bytes).digest('hex')+'.part';
    await writeFile(path.join(directory,name),bytes);
    manifest.records[field] = [name];
  }
  const checkpoint = path.join(data,'host-state.json');
  await writeFile(checkpoint,JSON.stringify(manifest));
  await writeFile(path.join(data,'native-library-defaults.json'),'{"schema_version":1}');
  const env = {...isolatedEnvironment(home),BILIKARA_CF_API_URL:'http://127.0.0.1:1'};
  host = await RunningHost.start(executable,home,
    ['--headless','--port','0','--data-dir',data,'--static-dir',path.join(root,'static')],env);
  await host.api('/api/session/startup-choice',{choice:'continue'});
  const state = await host.api('/api/state');
  if (seed.current_item === current) {
    assert.deepEqual(state.current_item.media_source,current.media_source);
    assert.equal(state.current_item.display_title,title);
  }
  if (seed.playlist[0] === waiting) assert.deepEqual(state.playlist[0].media_source,waiting.media_source);
  const remote = new HttpClient(host.base);
  await remote.request('/remote');
  async function saved() {
    const {schema_version, records} = JSON.parse(await readFile(checkpoint,'utf8'));
    const record = async field => JSON.parse(Buffer.concat(await Promise.all(
      records[field].map(name => readFile(path.join(directory,name))))).toString());
    return {schema_version, records, record};
  }
  return {host,remote,current,waiting,played,title,artist,saved};
}

// Five finished plays. Tied times deliberately precede the first array
// element in the export. The last two entries form the rating window.
export function playedRecords(mixed) {
  const network = [15,12,12,17,18].map((played_at,i) => {
    const title = 'Online-' + i, bvid = 'BV1z84y1p7o' + i;
    return {title, display_title:title, part_title:'P1', original_url:'', resolved_url:'',
      bvid, aid:1, cid:2, page:1, key:bvid+':p1', item_id:'online-'+i, requester_name:'Alice',
      played_at, ended_at:played_at+1, threshold_reached:true};
  });
  if (!mixed) return {
    current_item:null, playlist:[], history:[], session_history:[], session_played:network, backup:null,
  };
  const hidden = {...played, title:'PRIVATE-PAST', display_title:'PRIVATE-PAST', played_at:18};
  const archive = {file_name:'played-mixed.json',session_started_at:2,items:[network[0],hidden]};
  return {
    session_played:[...network.slice(0,4),hidden], previous_session:archive,
    session_archives:[archive,{file_name:'played-hidden.json',session_started_at:1,items:[hidden]}],
  };
}

export {share as allowLocal} from './local_video_host_support.mjs';

export async function* states(client) {
  const Cookie = [...client.cookies].map(([k,v]) => k+'='+v).join('; ');
  const response = await fetch(client.base+'/api/events', {
    headers:{Origin:client.base,Cookie}, signal:AbortSignal.timeout(15000),
  });
  assert.equal(response.status,200);
  let frame = '';
  for await (const chunk of response.body.pipeThrough(new TextDecoderStream())) {
    frame += chunk;
    const events = frame.split('\n\n');
    frame = events.pop();
    for (const event of events) {
      const data = event.match(/event: state\ndata: (.+)/);
      if (data) yield JSON.parse(data[1]);
    }
  }
  assert.fail('Host ended the event stream without a state');
}
