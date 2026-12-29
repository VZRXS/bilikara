import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const source = readFileSync(new URL('../static/native-playback.js', import.meta.url), 'utf8');
// Deadlines run in steps of this length; no test here waits for one to pass.
const DEADLINE_STEP_MS = Number(source.match(/const DEADLINE_STEP_MS = (\d+);/)[1]);
const program = {
  playback_generation: 7, item_id: 'fixture', item_incarnation_id: 'inc',
  selected_audio_variant_id: 'audio', artifact_set_id: 'artifact',
};

function fixture() {
  let next = 0, seq = 0;
  const tasks = new Map(), commands = [], messages = [];
  const set = (fn, delay) => { const id = ++next; tasks.set(id, {fn, delay}); return id; };
  const clear = id => tasks.delete(id);
  const flush = async () => { for (let i=0; i<16; i++) await Promise.resolve(); };
  // Run the next poll or retirement backoff; command and seek deadlines stay pending.
  async function tick() {
    await flush();
    const item = [...tasks].find(([, value]) => value.delay > 0 && value.delay <= 1000 && value.delay !== DEADLINE_STEP_MS);
    if (!item) return false;
    tasks.delete(item[0]);
    await item[1].fn();
    await flush();
    return true;
  }
  let retirementPending = false, admissionBlock = null;
  const root = {BilikaraIosPlatform: {
    available: () => true,
    nativeMedia: async (method, body) => {
      if (method === 'status') return {platform:'ios', configured:'ios', ios:{available:true}, retirement_pending:retirementPending};
      if (method === 'command') {
        const ticket = ++seq;
        commands.push({ticket, body});
        const block = admissionBlock;
        admissionBlock = null;
        if (block) await block;
        return {ticket};
      }
      if (method === 'poll') return {messages: messages.splice(0)};
      if (method === 'preference') return {platform:'ios', configured:body.engine, ios:{available:true}};
      if (method === 'surface') return {accepted:true};
      return null;
    },
  }};
  new Function('globalThis', 'setTimeout', 'clearTimeout', source)(root, set, clear);
  return {api:root.BilikaraNativePlayback, tick, flush, commands, messages,
    setRetirementPending(value) { retirementPending = value; },
    holdAdmission() {
      let release;
      admissionBlock = new Promise(resolve => { release = resolve; });
      return release;
    }};
}

test('iOS bridge receives status, commands and observations, and awaits actual stop acknowledgement', async () => {
  const f = fixture();
  assert.equal(f.api.available(), true);
  assert.equal((await f.api.status()).configured, 'ios');
  const observations = [];
  const off = f.api.subscribe(o => observations.push(o));
  let stopped = false;
  const pending = f.api.command({op:'stop', program, execution_id:'old'}).then(v => { stopped = v.accepted; });
  await f.flush();
  assert.equal(f.commands.length, 1);
  await f.tick();
  assert.equal(stopped, false, 'queue admission is not a teardown acknowledgement');
  f.messages.push({observation:{type:'position', program, execution_id:'old', seq:1, position:1}},
    {ticket:f.commands[0].ticket, result:{accepted:true}});
  await f.tick();
  await pending;
  assert.equal(stopped, true);
  assert.equal(observations.length, 1);
  off();
  await f.tick();
  assert.equal((await f.api.setPreference('legacy')).configured, 'legacy');
});

test('iOS uses the exact same execution identity checks, seeks and stop contract as Android', async () => {
  const f = fixture();
  const controller = f.api.createController({program, engine:'ios', clientId:'host'});
  const loading = controller.load({videoUrl:'/media/video', audioUrl:'/media/audio', startSeconds:2, play:true});
  await f.flush();
  const load = f.commands[0];
  assert.equal(load.body.op, 'load');
  assert.equal(load.body.client_id, 'host');
  assert.equal(typeof load.body.execution_id, 'string');
  assert.deepEqual(load.body.program, program);
  const observation = {program, execution_id:load.body.execution_id, seq:1, type:'ready', duration:30, position:2};
  f.messages.push({ticket:load.ticket, result:{accepted:true}},
    {observation:{...observation, execution_id:'retired', seq:500}}, {observation});
  await f.tick();
  assert.equal(await loading, true);
  assert.equal(controller.ready(), true);
  const seeking = controller.seek(5, false);
  await f.flush();
  const seek = f.commands.at(-1);
  assert.equal(seek.body.execution_id, load.body.execution_id);
  f.messages.push({observation:{...observation, seq:2, type:'seek-settled', seek_id:4, position:5}},
    {ticket:seek.ticket, result:{accepted:true, seek_id:4}});
  await f.tick();
  assert.equal(await seeking, true);
  assert.equal(controller.position(), 5);
  const stopping = controller.stop();
  await f.flush();
  const stop = f.commands.at(-1);
  assert.equal(stop.body.op, 'stop');
  assert.equal(stop.body.execution_id, load.body.execution_id);
  f.messages.push({ticket:stop.ticket, result:{accepted:true}});
  await f.tick();
  assert.equal(await stopping, true);
});

test('iOS adapter uses shared PCM and a bounded native stage rather than a second media business engine', () => {
  const read = p => readFileSync(new URL('../'+p, import.meta.url), 'utf8');
  const rust = read('src-tauri/src/native_local_worker.rs');
  const apple = read('src-tauri/src/apple_native_media.m');
  const app = read('static/app.js');
  assert.match(rust, /native_host::android_local::\{LocalProgram, available\}/);
  assert.match(rust, /LocalProgram::open/);
  assert.match(rust, /input\.valid\(\)/);
  assert.match(rust, /input\.read\(/);
  assert.match(apple, /AVAssetReaderTrackOutput/);
  assert.match(apple, /AudioQueueGetCurrentTime/);
  assert.match(apple, /BK_BUFFERS = 12/);
  assert.match(apple, /deliveredGeneration/);
  assert.match(app, /configured === "ios" && status\.ios\?\.available/);
  assert.match(app, /awaitNativeRetirement\(session, beginHostPlaybackSessionElementLoading\)/);
});


test('macOS shares the Apple worker, decoder, audio clock and private pinned-input boundary', () => {
  const read = p => readFileSync(new URL('../'+p, import.meta.url), 'utf8');
  const rust = read('src-tauri/src/native_local_worker.rs');
  const apple = read('src-tauri/src/apple_native_media.m');
  const input = read('src-tauri/src/desktop_local_input.rs');
  const bridge = read('src-tauri/src/desktop_local_bridge.rs');
  const server = read('rust-runtime/src/native_host/desktop_local.rs');
  const route = read('rust-runtime/src/native_host/mod.rs');
  const build = read('src-tauri/build.rs');
  const recipe = read('media-libav/build-posix-libraries.sh');
  const js = read('static/native-playback.js');
  assert.match(rust, /Playback::open\(\s*&self.source,/);
  assert.match(apple, /TARGET_OS_IPHONE/);
  assert.match(apple, /AppKit\/AppKit.h/);
  assert.match(apple, /AVAssetReaderTrackOutput/);
  assert.match(apple, /AudioQueueGetCurrentTime/);
  assert.match(input, /LocalPcm::open/);
  assert.match(server, /PinnedInputs::open/);
  assert.match(route, /x-bilikara-shutdown-token/);
  assert.match(bridge, /authorize_window\(&window, &backend, &\["main"\]\)/);
  assert.match(build, /"ios" \| "macos"/);
  assert.match(recipe, /--enable-encoder=h264_videotoolbox/);
  assert.match(js, /desktopNativeTransport/);
  assert.match(js, /EXECUTION_ENGINES = \["android", "ios", "macos", "windows"\]/);
  assert.match(js, /EXECUTION_ENGINES\.includes\(engine\)/);
});


test('Apple dual-screen moves the one display layer beneath the Audience and back', () => {
  const read = p => readFileSync(new URL('../'+p, import.meta.url), 'utf8');
  const apple = read('src-tauri/src/apple_native_media.m');
  const presentation = read('src-tauri/src/ios_presentation.rs');
  const policy = read('src-tauri/src/ios_presentation_policy.rs');
  const worker = read('src-tauri/src/native_local_worker.rs');
  // One matte/layer moves; the decoder, clock, audio and generation stay put.
  assert.match(apple, /bool bk_apple_stage_target\(void \*raw, void \*view, bool visible/);
  assert.match(apple, /\[target\.superview insertSubview:s->matte belowSubview:target\]/);
  assert.match(apple, /\[target\.superview addSubview:s->matte positioned:NSWindowBelow relativeTo:target\]/);
  assert.match(apple, /if \(moved && s->enabled\) stage_repaint\(s\);/);
  assert.match(apple, /\[s->display flush\];\s*\[s->display enqueueSampleBuffer:s->lastSample\];/);
  assert.doesNotMatch(apple.match(/bool bk_apple_stage_target[\s\S]*?\n}\n/)[0], /generation/);
  // Losing the Audience never fails playback; a closing macOS window hands back first.
  assert.match(apple, /return !s->web \|\| atomic_load\(&s->windowClosed\) \|\| atomic_load\(&s->failed\);/);
  assert.match(apple, /NSWindowWillCloseNotification object:next\.window queue:nil/);
  // iOS: only the Audience document reports a rectangle; stop returns the picture before teardown.
  assert.match(policy, /"mark_presentation_controller_ready"\s*\|\s*"output-diagnostics"\s*\|\s*"set_media_engine_surface"/);
  assert.match(presentation, /self\.stage_document\.as_deref\(\) != Some\(request\.document_id\.as_str\(\)\)/);
  assert.match(presentation, /native\.target\(std::ptr::null\(\), false, \[0\.0; 4\]\)[\s\S]{0,200}stopLoading/);
  assert.match(worker, /pub\(crate\) struct AudienceTarget\(std::sync::Weak<Stage>\)/);
});

test('document handoff waits for the native worker to release its audio sink', async () => {
  const f = fixture();
  f.setRetirementPending(true);
  let finished = false;
  const waiting = f.api.confirmDocumentRetired().then(result => { finished = true; return result; });
  await f.flush();
  await f.tick();
  assert.equal(finished, false);
  f.setRetirementPending(false);
  await f.tick();
  assert.equal(await waiting, true);
});

test('a stop during load admission retires the execution and its settings travel with the load', async () => {
  const f = fixture();
  const controller = f.api.createController({program, engine:'ios', clientId:'host', settings:{volume:0.4}});
  const loading = controller.load({videoUrl:'/media/video', audioUrl:'/media/audio', play:true});
  await f.flush();
  const load = f.commands[0];
  assert.equal(load.body.op, 'load');
  assert.deepEqual(load.body.settings, {volume:0.4});
  const stopping = controller.stop();
  assert.equal(controller.stop(), stopping);
  await f.flush();
  const stop = f.commands[1];
  assert.equal(stop.body.op, 'stop');
  f.messages.push({ticket:load.ticket, result:{accepted:true}}, {ticket:stop.ticket, result:{accepted:true}});
  await f.tick();
  assert.equal(await stopping, true);
  assert.equal(await loading, false, 'a disposed controller never reports the old execution started');
  assert.deepEqual(f.commands.map(({body}) => body.op), ['load','stop']);
});


test('Apple/Windows transport orders command admission without waiting for native completion', async () => {
  const f = fixture();
  const release = f.holdAdmission();
  const first = f.api.command({op:'play', program, execution_id:'owner'});
  const second = f.api.command({op:'pause', program, execution_id:'owner'});
  await f.flush();
  assert.deepEqual(f.commands.map(({body}) => body.op), ['play']);
  release();
  await f.flush();
  assert.deepEqual(f.commands.map(({body}) => body.op), ['play','pause']);
  f.messages.push(...f.commands.map(({ticket}) => ({ticket, result:{accepted:true}})));
  await f.tick();
  assert.equal((await first).accepted, true);
  assert.equal((await second).accepted, true);
});
