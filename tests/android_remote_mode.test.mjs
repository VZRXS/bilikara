import assert from 'node:assert/strict';
import test from 'node:test';
import {createRequire} from 'node:module';
const {available, classify, stopAndEnter} = createRequire(import.meta.url)('../static/android-remote-mode.js');

test('only native Android standard mode with a callable bridge offers the switch', () => {
  const android = {nativeHost:'true', hostPlatform:'android'}, bridge = {postMessage(){}};
  assert.ok(available(android, bridge, 'Chrome/111.0'));
  for (const change of [{hostPlatform:'desktop'}, {hostPlatform:'ios'}, {nativeHost:'false'}, {webviewMode:'legacy'}, {legacyEngine:'83'}]) {
    assert.equal(available({...android,...change}, bridge, ''), false);
  }
  assert.equal(available(android, undefined, ''), false);
  assert.equal(available(android, bridge, 'Chrome/83.0'), false);
});

test('QR admission uses the literal IPv4, port and path before URL normalization', () => {
  for (const ip of ['10.0.0.1','172.16.0.1','172.31.255.1','192.168.0.1','169.254.1.1','100.64.0.1','100.127.1.1']) {
    for (const path of ['/remote','/remote/','/remote.html']) {
      assert.deepEqual(classify('http://'+ip+':80'+path), {kind:'lan',target:'http://'+ip+':80/remote'});
    }
  }
  const target = 'http://10.2.3.4:8000/remote';
  assert.equal(classify(target, ['http://10.2.3.4:1234/remote']).kind, 'self');
  assert.equal(classify('http://127.0.0.1:9/remote').kind, 'self');
  for (const raw of ['https://wx.chunk.cn/projection/login', 'http://10.2.3.4/remote',
    target+'?',target+'#',target+'\n',target+'/../remote',target.replace('8000','65536'),
    target.replace('8000','0'),target.replace('http:','https:'),target.replace('10.2','010.2'),
    ...['8.8.8.8','100.128.0.1','172.32.1.1','10.256.3.1','host','[::1]','user@10.2.3.4','0x0a020304'].map(ip=>target.replace('10.2.3.4',ip))]) {
    assert.equal(classify(raw).kind,'invalid',raw);
  }
  const room = 'https://rtc.kevinx96.icu/remote.html#room='+'a'.repeat(27)+'&join='+'b'.repeat(43)+'&expires=100';
  assert.deepEqual(classify(room, [], 99), {kind:'public'});
  assert.deepEqual(classify(room, [], 100), {kind:'expired'});
  assert.equal(classify(room.replace('.icu/', '.icu.other/')).kind,'invalid');
});

function fixture(fail) {
  const calls = [];
  const cast = {owns_playback:true,is_paused:false,phase:'active',busy:false,connected:true,operation_id:3};
  const snapshot = {cast, state_epoch:'epoch', current_item:{id:'song'}, playback_generation:3};
  let disconnecting = false;
  const ports = {
    read:async path=>{
      if (path !== '/api/cast/report') return structuredClone(snapshot);
      const stages = disconnecting && fail !== 'missing revoke' ? [
        {sequence:7,stage:'Stop',outcome:fail==='receiver stop'?'failed':'ok'},
        {sequence:8,stage:'purek_revoke',outcome:fail==='revoke'?'failed':'ok'},
      ] : [];
      return {diagnostics:{cast:{stages,dropped_stages:0},cast_self_test:{metadata:{started_at:'session',target_kind:'purek'}}}};
    },
    post:async(path, body)=>{
      calls.push(path);
      if (fail === path) throw Error('HTTP');
      if (path === '/api/player/control') {
        assert.deepEqual(body, {action:'pause',item_id:'song',playback_generation:3});
        cast.is_paused = true;
      } else {
        disconnecting = true;
        Object.assign(cast,{phase:'recovering',busy:true,operation_id:cast.operation_id+1});
        return {accepted:true,operation_id:cast.operation_id};
      }
    },
    wait:async()=>{
      assert.ok(disconnecting);
      calls.push('terminal');
      Object.assign(cast,{phase:'idle',busy:false,owns_playback:false,connected:false,error_code:fail==='terminal'?'cast_failed':null});
    },
    localPlaying:()=>false,
    stopRoom:async()=>{calls.push('DELETE');if(fail==='DELETE')throw Error('HTTP 503');},
    enter:async(target,id)=>{calls.push('enter');assert.equal(id,'song');},
  };
  return {ports,calls,snapshot,reconnect() {
    fail = null;
    disconnecting = false;
    Object.assign(cast,{phase:'active',connected:true,operation_id:cast.operation_id+1});
  }};
}

test('Host waits for explicit pause and exact cast completion before closing the room and entering Remote', async () => {
  const {ports,calls} = fixture();
  await stopAndEnter('target',ports);
  assert.deepEqual(calls,['/api/player/control','/api/cast/disconnect','terminal','DELETE','enter']);
});

for (const fail of ['/api/player/control','/api/cast/disconnect','terminal','DELETE']) test('cleanup aborts at '+fail, async()=>{
  const {ports,calls} = fixture(fail);
  await assert.rejects(stopAndEnter('target',ports));
  assert.equal(calls.at(-1),fail);
});

for (const fail of ['receiver stop','revoke','missing revoke']) test('idle with '+fail+' does not authorize shutdown',async()=>{
  const {ports,calls} = fixture(fail);
  ports.release = {};
  await assert.rejects(stopAndEnter('target',ports));
  assert.equal(calls.at(-1),'terminal');
  await assert.rejects(stopAndEnter('target',ports));
  assert.ok(!calls.includes('DELETE') && !calls.includes('enter'));
});

test('a receiver receipt override is bound to one idle operation and still requires room deletion',async()=>{
  for (const change of ['none','different operation','room failure','local cast failure','new receiver']) {
    const {ports,calls,snapshot} = fixture('revoke');
    ports.release = {};
    await assert.rejects(stopAndEnter('target',ports), error => {
      assert.equal(error.message,'revoke');
      ports.approvedReceipt = error.receipt;
      return true;
    });
    if (change === 'different operation') snapshot.cast.operation_id++;
    if (change === 'room failure') ports.stopRoom = async()=>{throw Error('offline');};
    if (change === 'local cast failure') {
      snapshot.cast.error_code = 'worker_failed';
      ports.post = async()=>{throw Error('failed');};
    }
    if (change === 'new receiver') Object.assign(snapshot.cast,{phase:'active',connected:true});
    if (change === 'none') {
      await stopAndEnter('target',ports);
      assert.deepEqual(calls.slice(-2),['DELETE','enter']);
    } else {
      await assert.rejects(stopAndEnter('target',ports));
      assert.ok(!calls.includes('enter'));
    }
  }
});

test('a normal retry after reconnect accepts fresh release evidence even if the trace fills', async()=>{
  const {ports,calls,reconnect} = fixture('revoke');
  ports.release = {};
  await assert.rejects(stopAndEnter('target',ports), /revoke/);
  reconnect();
  const read = ports.read;
  ports.read = async path => {
    const response = await read(path);
    if (path === '/api/cast/report' && response.diagnostics.cast.stages.length) {
      const cast = response.diagnostics.cast;
      cast.stages.push({sequence:9,stage:'purek_announcement',facts:{alive:false},outcome:'ok'});
      cast.dropped_stages++;
    }
    return response;
  };
  await stopAndEnter('target',ports);
  assert.equal(calls.at(-1),'enter');
});

test('cast timeout aborts before closing the public room',async()=>{
  const {ports,calls} = fixture();
  let elapsed = 0;
  ports.now = ()=>elapsed;
  ports.wait = async()=>{elapsed += 20000;};
  await assert.rejects(stopAndEnter('target',ports),/cast/);
  assert.equal(calls.at(-1),'/api/cast/disconnect');
});

test('a replacement program during cleanup keeps the Host running',async()=>{
  const {ports,calls,snapshot} = fixture();
  ports.stopRoom = async()=>{snapshot.playback_generation++;};
  await assert.rejects(stopAndEnter('target',ports));
  assert.ok(!calls.includes('enter'));
});
