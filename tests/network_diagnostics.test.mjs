import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const asset = name => readFileSync(new URL('../static/' + name, import.meta.url), 'utf8');
test('network diagnostics is Host-only and all visible strings exist in three languages', () => {
  const html = asset('index.html');
  assert.match(html, /id="network-status"[^>]*hidden/);
  assert.match(html, /id="network-diagnostics-row" hidden/);
  assert.doesNotMatch(asset('remote.html'), /network-(diagnostics|status)/);
  const keys = new Set((asset('network-diagnostics.js') + html).match(/network(?:\.[A-Za-z]+)+/g));
  const {languages} = JSON.parse(asset('i18n.json'));
  for (const lang of ['zh','en','ja']) for (const key of keys) assert.ok(languages[lang][key],lang+' '+key);
});

test('network refresh coalesces snapshots, counts UTF-8 frames only when active and discards retired reads', async () => {
  const nodes = new Map(), listeners = [];
  const doc = { getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, {classList:{contains:()=>false}, addEventListener(type){listeners.push([id,type]);}, dataset:{}});
    return nodes.get(id);
  }, documentElement:{dataset:{hostPlatform:'android',hostLayout:'portrait',hostPage:'playback'},toggleAttribute(){}}, querySelector:()=>null };
  const timers = new Map(), reads = [], posts = [];
  let nextTimer = 0, recordFrame = null;
  const scope = { document:doc, TextEncoder, AbortController, t:key=>key, clientHeaders:()=>({}),
    parseApiResponse:response=>response, fetchHostApi:()=>new Promise(resolve=>reads.push(resolve)),
    apiPost:async (_,bytes)=>{ posts.push({...bytes}); return {}; },
    setTimeout(fn,ms) { timers.set(++nextTimer,{fn,ms}); return nextTimer; },
    clearTimeout:id=>timers.delete(id) };
  scope.BilikaraInternetRemoteHost = { measureFrames(observer) { recordFrame = observer; } };
  scope.window = scope;
  vm.runInNewContext(asset('network-diagnostics.js'),scope);
  const meter = scope.BilikaraNetworkDiagnostics;
  const onPage = page => { doc.documentElement.dataset.hostPage = page; meter.syncVisibility(); };
  meter.sync(false); assert.equal(recordFrame,null);
  assert.equal(reads.length,0); assert.equal(timers.size,0);
  meter.sync(true); meter.sync(true); meter.sync(true);
  assert.equal(reads.length,1);
  meter.sync(false);
  reads.shift()({ok:true,data:{receiver:{poor:true}}});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(timers.size,0);
  meter.sync(true);
  const observer = recordFrame;
  onPage('queue');
  recordFrame('up','曲'); recordFrame('down','🎤');
  reads.shift()({ok:true,data:{download:4096}});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(nodes.has('network-status-readings'),false,'a read completing off-page does not paint');
  for (let i=0;i<3;i++) {
    onPage('playback');
    assert.match(nodes.get('network-status-readings').textContent,/4\.0 KiB\/s/);
    onPage('users');
    assert.equal(recordFrame,observer);
  }
  assert.deepEqual(listeners,[['network-diagnostics-toggle','change']]);
  assert.equal(reads.length,0,'navigation never starts another poll');
  assert.deepEqual([...timers.values()].map(t=>t.ms),[1000]);
  const [id,timer] = [...timers][0]; timers.delete(id); await timer.fn();
  assert.deepEqual(posts,[{up:3,down:4}]);
  meter.sync(false);
  assert.equal(timers.size,0);
});

test('DataChannel measures each accepted frame and skips a failed send', async () => {
  const scope = {TextEncoder,TextDecoder, crypto:globalThis.crypto, setTimeout, clearTimeout};
  vm.runInNewContext(asset('internet-remote-transport.js'),scope);
  const frames = [], counted = [];
  const channel = { readyState:'open', bufferedAmount:0, send:frame=>frames.push(frame),
    bilikaraFrameSent:frame=>counted.push(Buffer.byteLength(frame)) };
  scope.BilikaraInternetTransport.send(channel,{type:'pong'});
  await scope.BilikaraInternetTransport.send(channel,{type:'fixture',text:'曲'.repeat(16000)}, {buffered:true});
  assert.ok(frames.length>2);
  assert.deepEqual(counted, frames.map(frame=>Buffer.byteLength(frame)));
  const before = counted.length;
  channel.send = () => { throw new Error('closed'); };
  assert.throws(()=>scope.BilikaraInternetTransport.send(channel,{type:'pong'}),/closed/);
  assert.equal(counted.length,before);
});
