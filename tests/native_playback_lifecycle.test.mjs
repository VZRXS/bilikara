// Executable lifecycle and failure-path tests for static/native-playback.js:
// the real bridge runs against scripted transports with virtual timers.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../static/native-playback.js', import.meta.url), 'utf8');
const program = {playback_generation: 11, item_id: 'song', item_incarnation_id: 'inc',
  selected_audio_variant_id: 'variant', artifact_set_id: 'set'};

function clock() {
  let now = 1_000_000, next = 0;
  const tasks = new Map();
  const set = (fn, delay = 0) => { const id = ++next; tasks.set(id, {fn, at: now + delay, delay}); return id; };
  const clear = id => tasks.delete(id);
  const flush = async () => { for (let i = 0; i < 30; i++) await Promise.resolve(); };
  // Advance virtual time, running every task that becomes due in order.
  async function advance(ms) {
    const end = now + ms;
    for (;;) {
      await flush();
      const due = [...tasks].filter(([, task]) => task.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!due) break;
      tasks.delete(due[0]);
      now = Math.max(now, due[1].at);
      await due[1].fn();
    }
    now = end;
    await flush();
  }
  // The system stopped the page for so long: what was due meanwhile runs right afterwards.
  const freeze = ms => { now += ms; };
  class FakeDate extends Date { static now() { return now; } }
  return {set, clear, flush, advance, freeze, FakeDate, performance: {now: () => now}};
}

function load(context, globals) {
  const timers = clock();
  const sandbox = vm.createContext({
    ...globals, Event, EventTarget, Promise, JSON, Math, Number, String, Object, Array, Map, Set, Error,
    setTimeout: timers.set, clearTimeout: timers.clear, Date: timers.FakeDate, performance: timers.performance,
  });
  vm.runInContext(source, sandbox);
  return {native: sandbox.BilikaraNativePlayback, ...timers, ...context};
}

/* Poll transport shared by iOS, macOS and Windows. */
function pollFixture(globals = {}) {
  let ticket = 0;
  const commands = [], messages = [];
  const replies = new Map();
  const state = {status: {platform: 'ios', configured: 'ios', ios: {available: true},
    retirement_pending: false, active_execution: null}, pollFails: false};
  const platform = {
    available: () => true,
    async nativeMedia(method, body) {
      if (method === 'status') return {...state.status};
      if (method === 'poll') {
        if (state.pollFails) throw new Error('bridge unavailable');
        return {messages: messages.splice(0)};
      }
      if (method === 'command') {
        const id = ++ticket;
        commands.push({ticket: id, body});
        const reply = replies.get(body.op);
        if (reply) {
          const result = typeof reply === 'function' ? reply(body) : reply;
          if (result !== undefined) messages.push({ticket: id, result});
        }
        return {ticket: id};
      }
      return {accepted: true};
    },
  };
  const fixture = load({commands, messages, replies, state}, {BilikaraIosPlatform: platform, ...globals});
  fixture.observe = observation => messages.push({observation});
  return fixture;
}

async function loaded(f, options = {}) {
  const seen = [];
  const controller = f.native.createController({program, engine: 'ios', clientId: 'host',
    settings: {volume: 0.5}, onObservation: o => seen.push(o), ...options});
  f.replies.set('load', {accepted: true});
  const loading = controller.load({videoUrl: '/media/v', audioUrl: '/media/a', startSeconds: 0, play: true});
  await f.advance(100);
  assert.equal(await loading, true);
  const execution = f.commands.find(c => c.body.op === 'load').body.execution_id;
  return {controller, seen, execution, base: {program, execution_id: execution}};
}

test('a lost stop reply is recovered by status confirmation, never reported as failed', async () => {
  const f = pollFixture();
  const {controller, execution} = await loaded(f);
  f.state.status = {...f.state.status, active_execution: execution};
  f.replies.set('stop', undefined); // the reply is lost
  let done = false;
  const stopping = controller.stop().then(value => { done = value; });
  await f.advance(12_500); // command deadline elapses
  assert.equal(done, false, 'an unconfirmed stop keeps the retirement pending');
  await f.advance(5_000);
  assert.equal(done, false);
  assert.ok(f.commands.filter(c => c.body.op === 'stop').length >= 2, 'the idempotent stop is repeated');
  f.state.status = {...f.state.status, active_execution: null, retirement_pending: false};
  await f.advance(2_000);
  await stopping;
  assert.equal(done, true);
});

test('an unconfirmed sink keeps the fence until the backend confirms retirement', async () => {
  const f = pollFixture();
  const {controller} = await loaded(f);
  f.replies.set('stop', {accepted: false, code: 'native-retirement-pending', retirement_pending: true});
  f.state.status = {...f.state.status, retirement_pending: true, active_execution: null};
  let done = false;
  const stopping = controller.stop().then(value => { done = value; });
  await f.advance(30_000);
  assert.equal(done, false);
  f.state.status = {...f.state.status, retirement_pending: false};
  await f.advance(2_000);
  await stopping;
  assert.equal(done, true);
});

test('a late load reply cannot rewind newer observations', async () => {
  const f = pollFixture();
  const controller = f.native.createController({program, engine: 'ios', clientId: 'host'});
  f.replies.set('load', undefined);
  const loading = controller.load({videoUrl: '/media/v', audioUrl: '/media/a', startSeconds: 2, play: true});
  await f.advance(10);
  const load = f.commands.find(c => c.body.op === 'load');
  // The worker's observations precede the reply in the same poll batch.
  f.observe({program, execution_id: load.body.execution_id, seq: 1, type: 'ready', position: 7, duration: 60});
  f.messages.push({ticket: load.ticket, result: {accepted: true}});
  await f.advance(100);
  assert.equal(await loading, true);
  assert.equal(controller.position(), 7);
});

test('seeks: a superseded seek is not applied, deadlines and disposal settle every waiter', async () => {
  const f = pollFixture();
  const {controller, base} = await loaded(f);
  let id = 0;
  f.replies.set('seek', () => ({accepted: true, seek_id: ++id}));
  const first = controller.seek(10, true);
  const second = controller.seek(20, true);
  await f.advance(100);
  f.observe({...base, seq: 5, type: 'seek-settled', seek_id: 2, position: 20});
  await f.advance(100);
  assert.equal(await first, false, 'superseded');
  assert.equal(await second, true);
  const unsettled = controller.seek(30, true);
  await f.advance(16_000);
  assert.equal(await unsettled, false, 'a missing seek-settled observation is bounded');
  const inFlight = controller.seek(40, true);
  controller.dispose();
  await f.advance(200);
  assert.equal(await inFlight, false, 'a reply after disposal never registers a waiter');
  assert.equal(await controller.seek(50, true), false);
});

test('failed settings stay requested and the next update carries them', async () => {
  const f = pollFixture();
  const {controller} = await loaded(f);
  assert.equal(controller.settingsAcknowledged(), true);
  f.replies.set('settings', {accepted: false, code: 'native-audio-gain'});
  const failed = controller.applySettings({volume: 0.3});
  await f.advance(100);
  assert.equal(await failed, false);
  assert.equal(controller.settingsAcknowledged(), false);
  assert.equal(controller.settingsFailure(), 'native-audio-gain');
  assert.equal(controller.volume(), 0.5, 'the facade reports what the engine applied');
  f.replies.set('settings', {accepted: true});
  const retried = controller.applySettings({muted: true});
  await f.advance(100);
  assert.equal(await retried, true);
  const sent = f.commands.filter(c => c.body.op === 'settings').at(-1).body;
  assert.equal(sent.volume, 0.3);
  assert.equal(sent.muted, true);
  assert.equal(controller.settingsAcknowledged(), true);
  assert.equal(controller.volume(), 0.3);
});

test('sustained poll failures during playback are a fatal transport loss', async () => {
  const f = pollFixture();
  const {controller, seen, base} = await loaded(f);
  f.observe({...base, seq: 1, type: 'playing', position: 1});
  await f.advance(100);
  assert.equal(controller.observedPlaying(), true);
  f.state.pollFails = true;
  await f.advance(5_000);
  const error = seen.find(o => o.type === 'error' && o.fatal);
  assert.equal(error?.code, 'native-transport-lost');
  assert.equal(controller.failure(), 'native-transport-lost');
});

test('observation silence while playing is reported as a lost engine', async () => {
  const f = pollFixture();
  const {seen, base} = await loaded(f);
  f.observe({...base, seq: 1, type: 'playing', position: 1});
  await f.advance(100);
  await f.advance(14_000);
  assert.equal(seen.some(o => o.type === 'error'), false);
  await f.advance(1_500);
  assert.equal(seen.find(o => o.type === 'error')?.code, 'native-observation-timeout');
});

test('time in which iOS had stopped the page is nobody\'s silence', async () => {
  const document = {hidden: false, documentElement: {dataset: {hostPlatform: 'ios'}}};
  const f = pollFixture({document});
  const {controller, seen, base} = await loaded(f);
  const failed = () => seen.some(o => o.type === 'error') || controller.failure();
  f.observe({...base, seq: 1, type: 'playing', position: 1});
  await f.advance(100);
  // The App left the screen while the song played, and came back an hour later.
  f.freeze(3_600_000);
  await f.advance(3_000);
  assert.ok(!failed(), 'the player gets the time to report again');
  f.observe({...base, seq: 2, type: 'paused', position: 2});
  await f.advance(100);
  // A song given to the player in the background is answered after the return.
  document.hidden = true;
  f.replies.delete('seek');
  let applied = null;
  void controller.seek(5, true).then(value => { applied = value; });
  await f.advance(40_000);
  assert.equal(applied, null, 'hidden on an iPhone it plays nothing and is not waited for');
  document.hidden = false;
  const ticket = f.commands.find(c => c.body.op === 'seek').ticket;
  f.messages.push({ticket, result: {accepted: true, seek_id: 1}});
  f.observe({...base, seq: 3, type: 'seek-settled', seek_id: 1, position: 5});
  await f.advance(200);
  assert.equal(applied, true);
  // On the screen a player that says nothing any more is lost as before.
  f.observe({...base, seq: 4, type: 'playing', position: 5});
  await f.advance(100);
  await f.advance(15_600);
  assert.equal(seen.find(o => o.type === 'error')?.code, 'native-observation-timeout');
});

test('desktop document admission waits for the previous document and an unavailable backend never fences', async () => {
  const answers = [{accepted: false, retirement_pending: true}, null, {accepted: true}];
  const calls = [];
  let pending = true;
  const invoke = async (name, {request}) => {
    calls.push(request.method);
    if (request.method === 'document') {
      const answer = answers.shift();
      if (answer === null) throw new Error('main-thread request timed out');
      return answer ?? {accepted: true};
    }
    if (request.method === 'status') return {platform: 'windows', configured: 'windows',
      windows: {available: true}, retirement_pending: pending, active_execution: null};
    return {accepted: true};
  };
  const f = load({}, {
    __TAURI__: {core: {invoke}}, navigator: {userAgent: 'Windows NT 10.0'},
    document: {documentElement: {dataset: {hostPlatform: 'desktop'}}},
    crypto: {randomUUID: () => 'doc'}, addEventListener() {},
  });
  let retired = false;
  const waiting = f.native.confirmDocumentRetired().then(value => { retired = value; });
  await f.advance(1_000);
  assert.deepEqual(calls.filter(m => m === 'document').length, 3, 'admission retries pending and failed requests');
  assert.equal(retired, false);
  pending = false;
  await f.advance(2_000);
  await waiting;
  assert.equal(retired, true);

  const unavailable = load({}, {
    __TAURI__: {core: {invoke: async () => ({accepted: false, code: 'native-unavailable',
      reason: 'native-stage-unavailable', retirement_pending: false})}},
    navigator: {userAgent: 'Windows NT 10.0'},
    document: {documentElement: {dataset: {hostPlatform: 'desktop'}}},
    crypto: {randomUUID: () => 'doc-2'}, addEventListener() {},
  });
  assert.equal(await unavailable.native.confirmDocumentRetired(), true);
});

function gstreamerFixture(handlers) {
  const commands = [];
  const bridge = {
    async invoke(name, args) {
      if (name === 'media_engine_command') {
        commands.push(args.command);
        return handlers[args.command.op]?.(args.command) ?? {accepted: true};
      }
      if (name === 'get_media_engine_snapshot') return handlers.snapshot?.() ?? {engine: null};
      return {platform: 'linux', configured: 'gstreamer', retirement_pending: false};
    },
    async listen() { return () => {}; },
  };
  return load({commands}, {__BILIKARA_MEDIA_ENGINE_TEST_BRIDGE__: bridge});
}

test('GStreamer settings must be acknowledged before the program loads', async () => {
  const f = gstreamerFixture({settings: () => ({accepted: false, code: 'engine-busy'})});
  const controller = f.native.createController({program, settings: {volume: 0.8, keyShift: 2}});
  const loaded = controller.load({videoUrl: '/media/v', audioUrl: '/media/a', play: true});
  await f.advance(100);
  assert.equal(await loaded, false);
  assert.equal(controller.failure(), 'engine-busy');
  assert.deepEqual(f.commands.map(c => c.op), ['settings']);
});

test('a GStreamer stop for a superseded program is confirmed by the engine snapshot', async () => {
  const other = {...program, playback_generation: 12};
  const f = gstreamerFixture({stop: () => ({accepted: false, code: 'stale-program'}),
    snapshot: () => ({engine: {program: other}})});
  const controller = f.native.createController({program});
  assert.equal(await controller.load({videoUrl: '/media/v', audioUrl: '/media/a'}), true);
  const stopping = controller.stop();
  await f.advance(500);
  assert.equal(await stopping, true);
});

test('an Android stop that cannot confirm its sink release is confirmed through status', async () => {
  const commands = [];
  let status = {platform: 'android', retirement_pending: true, active_execution: null};
  const port = {postMessage(raw) {
    const {id, method, body, document} = JSON.parse(raw);
    assert.equal(typeof document, 'string');
    const result = method === 'status' ? status
      : method === 'command' && body.op === 'stop'
        ? {accepted: false, code: 'native-retirement-pending', retirement_pending: true}
        : {accepted: true};
    if (method === 'command') commands.push(body.op);
    queueMicrotask(() => this.onmessage({data: JSON.stringify({id, result})}));
  }};
  const f = load({}, {BilikaraAndroidLocal: port, queueMicrotask});
  const controller = f.native.createController({program, engine: 'android', clientId: 'host'});
  const loading = controller.load({videoUrl: '/v', audioUrl: '/a'});
  await f.advance(10);
  assert.equal(await loading, true);
  let done = false;
  const stopping = controller.stop().then(value => { done = value; });
  await f.advance(10_000);
  assert.equal(done, false);
  status = {...status, retirement_pending: false};
  await f.advance(2_000);
  await stopping;
  assert.equal(done, true);
  assert.deepEqual(commands.slice(0, 2), ['load', 'stop']);
});

test('a song that the native engine cannot decode costs a network song the session and a local one only itself', () => {
  const app = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8').replaceAll('\r\n', '\n');
  const part = name => { const from = app.indexOf(`function ${name}(`); return app.slice(from, app.indexOf('\n}\n', from) + 3); };
  const functions = ['activeMediaEngineFallback', 'selectedMediaEngine', 'failNativeHostPlayback', 'mediaEngineFailureKind'];
  const after = (provider, reason) => {
    const session = { native: {} };
    const song = id => ({ id, item_incarnation_id: id, media_source: { provider } });
    const state = { hostPlaybackSession: session, data: { current_item: song('one') },
      mediaEngineStatus: { configured: 'gstreamer', gstreamer: { available: true } } };
    const nothing = () => {};
    const api = vm.runInNewContext(functions.map(part).join('') + ';({ fail: failNativeHostPlayback, engine: selectedMediaEngine })', {
      state, localVideo: { isLocal: item => item?.media_source?.provider === 'local' }, t: key => key,
      nativePlaybackModule: () => ({ available: () => true }), networkOutputOwnsPlayback: () => false,
      recordPlaybackTrace: nothing, setAppMessage: nothing, remountCurrentHostPlaybackSession: nothing, renderMediaEngineSettings: nothing });
    assert.equal(api.engine(), 'gstreamer');
    api.fail(session, reason);
    const same = api.engine();
    state.data.current_item = song('two');
    return [same, api.engine()];
  };
  for (const reason of ['video-decode', 'audio-decode', 'something-else', 'position-stalled', 'worker-unavailable']) {
    assert.deepEqual(after('bilibili', reason), ['legacy', 'legacy'], reason);
  }
  for (const reason of ['video-decode', 'audio-decode', 'something-else']) {
    assert.deepEqual(after('local', reason), ['legacy', 'gstreamer'], reason);
  }
  // An engine that is missing or hangs says nothing about the song.
  for (const reason of ['position-stalled', 'worker-unavailable']) {
    assert.deepEqual(after('local', reason), ['legacy', 'legacy'], reason);
  }
});
