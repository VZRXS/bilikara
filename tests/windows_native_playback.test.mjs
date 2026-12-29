import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const read = p => readFileSync(new URL('../'+p, import.meta.url), 'utf8');
const source = read('static/native-playback.js');
// Deadlines run in steps of this length; no test here waits for one to pass.
const DEADLINE_STEP_MS = Number(source.match(/const DEADLINE_STEP_MS = (\d+);/)[1]);
const program = {
  playback_generation: 7, item_id: 'windows', item_incarnation_id: 'inc',
  selected_audio_variant_id: 'audio', artifact_set_id: 'set',
};

function fixture({ unavailable = false } = {}) {
  let next = 0, seq = 0;
  const tasks = new Map(), commands = [], messages = [], requests = [], surfaces = [];
  const set = (fn, delay) => { const id = ++next; tasks.set(id, {fn, delay}); return id; };
  const clear = id => tasks.delete(id);
  const flush = async () => { for (let i=0; i<20; i++) await Promise.resolve(); };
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
  let engine = 'legacy', retire;
  const root = {
    document: {
      documentElement: {dataset: {hostPlatform: 'desktop'}},
      addEventListener() {},
      removeEventListener() {},
    },
    removeEventListener() {},
    requestAnimationFrame: callback => set(callback, 0),
    cancelAnimationFrame: clear,
    setInterval: set,
    clearInterval: clear,
    navigator: {userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'},
    crypto: {randomUUID: () => 'win-doc'},
    addEventListener: (name, callback) => { if (name === 'pagehide') retire = callback; },
    __TAURI__: {core: {invoke: async (name, args) => {
      assert.equal(name, 'apple_native_media_request');
      assert.equal(args.document, 'win-doc');
      const {method, body} = args.request;
      requests.push(method);
      if (method === 'document' && unavailable) {
        return {accepted:false,code:'native-unavailable',retirement_pending:false};
      }
      if (method === 'surface') surfaces.push(body);
      if (method === 'document' || method === 'retire' || method === 'surface') return {accepted: true};
      if (method === 'status' || method === 'preference') {
        if (method === 'preference') engine = body.engine;
        return {platform: 'windows', configured: engine, windows: {available: true}};
      }
      if (method === 'command') {
        const ticket = ++seq; commands.push({ticket, body}); return {ticket};
      }
      if (method === 'poll') return {messages: messages.splice(0)};
      return null;
    }}},
  };
  new Function('globalThis', 'setTimeout', 'clearTimeout', 'window', 'document', source)
    (root, set, clear, root, root.document);
  const measure = () => {
    const task = [...tasks].find(([, value]) => value.delay === 0);
    assert.ok(task);
    tasks.delete(task[0]);
    task[1].fn();
  };
  return {api:root.BilikaraNativePlayback, tick, flush, measure, commands, messages, requests, surfaces,
    retire: () => retire?.()};
}

test('Windows selects the shared document transport, preserves execution fences and waits for native stop', async () => {
  const f = fixture();
  assert.equal(f.api.available(), true);
  assert.equal((await f.api.status()).configured, 'legacy');
  assert.equal((await f.api.setPreference('windows')).configured, 'windows');
  const controller = f.api.createController({program, engine:'windows', clientId:'host'});
  const loading = controller.load({videoUrl:'/media/video', audioUrl:'/media/audio', startSeconds:2, play:true});
  await f.flush();
  const load = f.commands[0];
  assert.equal(load.body.op, 'load');
  assert.equal(load.body.client_id, 'host');
  assert.deepEqual(load.body.program, program);
  assert.equal(typeof load.body.execution_id, 'string');
  const observation = {program, execution_id:load.body.execution_id, seq:1, type:'ready', duration:30, position:2};
  f.messages.push({ticket:load.ticket, result:{accepted:true}},
    {observation:{...observation, execution_id:'old', seq:1000}}, {observation});
  await f.tick();
  assert.equal(await loading, true);
  assert.equal(controller.ready(), true);
  let stopped = false;
  const stopping = controller.stop().then(value => { stopped = value; });
  await f.flush();
  const stop = f.commands.at(-1);
  assert.equal(stop.body.op, 'stop');
  assert.equal(stop.body.execution_id, load.body.execution_id);
  await f.tick();
  assert.equal(stopped, false, 'ticket admission must not acknowledge teardown');
  f.messages.push({ticket:stop.ticket, result:{accepted:true}});
  await f.tick();
  await stopping;
  assert.equal(stopped, true);
  f.retire();
  await f.flush();
  assert.ok(f.requests.includes('retire'));
});

test('desktop surface requests are numbered in UI order, including retirement and replacement', async () => {
  const f = fixture();
  const stage = {isConnected:true,getBoundingClientRect:()=>({x:10,y:10,width:500,height:280})};
  const first = f.api.createSurfaceTracker(stage);
  try { f.measure(); } finally { first.dispose(); }
  const second = f.api.createSurfaceTracker(stage);
  try {
    f.measure();
    await f.flush();
    assert.deepEqual(f.surfaces.map(({sequence, visible})=>[sequence, visible]), [
      [1,true], [2,false], [3,true],
    ]);
  } finally {
    second.dispose();
  }
  await f.flush();
});

test('missing desktop native stage permits the Legacy retirement handshake', async () => {
  const {api} = fixture({unavailable:true});
  assert.equal((await api.status()).code, 'native-unavailable');
  assert.equal(await api.confirmDocumentRetired(), true);
});

test('Windows candidate shares the exact program/PCM boundary and uses native decode and output', () => {
  const cpp = read('src-tauri/src/windows_native_media.cpp');
  const worker = read('src-tauri/src/native_local_worker.rs');
  const pcm = read('rust-runtime/src/experimental_libav/local_pcm.rs');
  const app = read('static/app.js');
  assert.match(cpp, /MFCreateSourceReaderFromByteStream/);
  assert.match(cpp, /DuplicateHandle/);
  assert.match(cpp, /GetCurrentPadding/);
  assert.match(cpp, /IAudioRenderClient/);
  // Frames are composed in a separate surface window beneath the transparent
  // main window: a visual bound to the Wry container is clipped by WebView2.
  assert.match(cpp, /CreateTargetForHwnd\(parent, TRUE, &target\)/);
  assert.match(cpp, /next->open\(surface\)/);
  assert.doesNotMatch(cpp, /next->open\(parent\)/);
  assert.match(cpp, /WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW \| WS_EX_NOREDIRECTIONBITMAP,\s*surface_class, L"", WS_POPUP, 0, 0, 1, 1, nullptr/);
  // The surface sits directly beneath its paint window: the main window, or
  // the dual-screen Audience while that page reports a visible stage.
  assert.match(cpp, /const HWND top = elsewhere \? audience_root : root, container = elsewhere \? audience : parent;/);
  assert.match(cpp, /SetWindowPos\(surface, top, origin\.x, origin\.y/);
  assert.match(cpp, /SetWindowSubclass\(root, follow_proc, follow_id\(false\)/);
  assert.match(cpp, /SetWindowSubclass\(next_root, follow_proc, follow_id\(true\)/);
  assert.match(cpp, /bool bk_windows_stage_target\(void \*raw, void \*view, bool visible/);
  // A closed Audience returns the picture to the main window; never a failure.
  assert.match(cpp, /id == s->follow_id\(true\)\) \{[\s\S]{0,200}s->audience = s->audience_root = nullptr;\s*s->refresh\(\);/);
  assert.match(cpp, /WM_WINDOWPOSCHANGED/);
  assert.match(cpp, /DWMWA_CLOAKED/);
  assert.match(cpp, /EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED/);
  assert.match(cpp, /WM_NCHITTEST\) return HTTRANSPARENT/);
  assert.match(cpp, /UpdateSubresource/);
  assert.match(cpp, /MF_SOURCE_READER_ASYNC_CALLBACK/);
  assert.match(worker, /bk_windows_video_open\(file.as_raw_handle\(\)/);
  assert.match(worker, /Playback::open\(\s*&self.source/);
  assert.match(pcm, /descriptor\(&file\).*into_owned/);
  assert.match(app, /configured === "windows" && status\.windows\?\.available/);
  assert.match(app, /awaitNativeRetirement\(session, beginHostPlaybackSessionElementLoading\)/);
  const stage = read('src-tauri/src/desktop_local_bridge.rs');
  assert.match(stage, /controller.ParentWindow\(&mut parent\)/);
  assert.match(stage, /SetDefaultBackgroundColor\(COREWEBVIEW2_COLOR::default\(\)\)/);
  // The Audience reports only its rectangle (scaled by its own WebView zoom);
  // a hidden or closed Audience is forgotten rather than kept as a pointer.
  assert.match(stage, /pub\(super\) fn audience_windows\(/);
  assert.match(stage, /\(visible && !view\.is_null\(\)\)\.then_some\(Audience/);
  assert.match(stage, /apply_audience\(&bridge\);\s*\*slot = Some\(Session/);
  assert.match(read('src-tauri/src/window_lifecycle.rs'), /desktop_local_bridge::audience_closed\(\);\s*presentation::handle_controller_destroyed/);
  const media = read('src-tauri/src/native_media.rs');
  assert.match(media, /if window\.label\(\) != "controller" \{\s*return Err/);
  assert.match(read('src-tauri/src/presentation.rs'), /#\[cfg\(any\(target_os = "linux", target_os = "windows"\)\)\]\s*let builder = builder\.transparent\(true\);/);
  // The screen stays on while a song plays, and only then.
  assert.match(cpp, /a->started = true;\s*keep_awake\(true\);/);
  assert.equal(cpp.match(/keep_awake\(false\);/g).length, 2, 'pause and close');
  const apple = read('src-tauri/src/apple_native_media.m');
  assert.match(apple, /AudioQueueStart\([^;]+return false;\s*audio_keep_awake\(raw, true\);/);
  assert.equal(apple.match(/audio_keep_awake\(\w+, false\);/g).length, 2, 'pause and close');
  // Neither window over the stage keeps a surface of its own, where Windows paints a
  // title bar. src-tauri/src/windows_stage_tests.rs reads the real screen.
  assert.match(read('src-tauri/src/presentation.rs'), /#\[cfg\(windows\)\]\s*let builder = builder\.no_redirection_bitmap\(true\);/);
  assert.equal(JSON.parse(read('src-tauri/tauri.windows.conf.json')).app.windows[0].noRedirectionBitmap, true);
});
