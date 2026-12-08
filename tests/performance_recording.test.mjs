import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const source = read('static/performance-recording.js');

test('macOS recording inventory samples refresh and preserves explicit unavailable reasons through export', async () => {
  const shell = read('src-tauri/src/performance_environment.rs');
  const exportSource = read('rust-runtime/src/native_host/diagnostics/performance.rs');
  const sampler = shell.slice(shell.indexOf('fn macos_output_details('), shell.indexOf('#[tauri::command(async)]'));
  const projector = exportSource.slice(exportSource.indexOf('fn display('), exportSource.indexOf('fn script('));
  assert.ok(/\.display_mode\(\)[\s\S]*?\.refresh_rate\(\)/.test(sampler));
  assert.ok(/details: macos_output_details\(m, &display_ids\)/.test(shell));
  const unavailable = {hdr:'macos_hdr_state_unavailable',adapter:'macos_display_adapter_unavailable'};
  for (const [key, reason] of Object.entries(unavailable)) {
    assert.ok(sampler.includes(`${key}: "${reason}"`));
    assert.ok(projector.includes(`("${key}", &["${reason}"][..])`));
  }
  const display = {origin:[0,0],size:[1920,1080],refresh_hz:59.94,hdr:null,adapter:null,unavailable};
  const f = fixture(['longtask'], [display]);
  await new Promise(resolve => setImmediate(resolve));
  const sample = f.recorder.stop();
  f.clean();
  assert.deepEqual(sample.displays, [display]);
});

function fixture(types = ['long-animation-frame', 'longtask'], displays = [{origin:[0,0], size:[1920,1080], hdr:false, primary:true, scale:1.25}]) {
  const window = new EventTarget();
  window.devicePixelRatio = 1.25;
  let now = 100, tick, long, mutation, current, registrations = 0, frozen = false;
  const monitor = [0,0], layout = {columns:'two', controls:'inline-natural', width:800, height:450};
  const output = {target:'local',pipeline_level:null};
  class Observer {
    static supportedEntryTypes = types;
    constructor(callback) { this.send = callback; long = this; }
    observe({type}) { this.type = type; registrations++; }
    takeRecords() { return []; }
    disconnect() { this.closed = true; }
  }
  window.PerformanceObserver = Observer;
  const makeVideo = () => Object.assign(new EventTarget(), {
    quality:{droppedVideoFrames:7,totalVideoFrames:100},
    getVideoPlaybackQuality() { return {...this.quality}; },
    requestVideoFrameCallback(fn) { tick = fn; return 1; },
    cancelVideoFrameCallback() { tick = null; },
  });
  current = makeVideo();
  vm.runInNewContext(source, {window, performance:{now:() => now}, URL, setTimeout, clearTimeout,
    location:new URL('http://localhost/'), document:{scripts:[{src:'http://localhost/app.js'}]},
    PerformanceObserver:Observer, MutationObserver:class {
      constructor(fn) { mutation = fn; } observe() {} disconnect() { mutation = null; }
    }});
  assert.equal(registrations, 0);
  assert.equal(tick, undefined);
  const recorder = window.BilikaraPerformanceRecording.start({frame:{querySelector:() => current},
    nativeSnapshot:async () => ({current_monitor:monitor.slice(), size:[800,600], position:[1,2], scale:1.25,
      maximized:true, fullscreen:false,
      displays, webview2_version:'140.0.1.2'}), getFrozen:() => frozen, getDualScreen:() => false,
    getMediaOutput:() => output, getLayout:() => ({...layout})});
  return {recorder, monitor, layout, output, advance(ms) { now += ms; },
    get video() { return current; }, get observer() { return long; },
    frame(ms, presentedFrames) { now += ms; tick(now, {presentedFrames}); },
    replace() { current = makeVideo(); mutation(); },
    clean() { assert.equal(tick,null); assert.equal(mutation,null); assert.ok(long.closed); },
    freeze() { frozen = true; recorder.controlsChanged(); },
    render(ms) { return recorder.render(() => { now += ms; return 42; }); }};
}

test('frame histogram, recent percentiles and chronological event rings survive wraparound', async () => {
  const f = fixture();
  await new Promise(resolve => setImmediate(resolve));
  f.frame(1, 1);
  for (let i = 1; i <= 5000; i++) f.frame(i < 451 ? 60 : 16, i + 1);
  f.video.quality.droppedVideoFrames += 2;
  f.video.quality.totalVideoFrames += 5000;
  for (let i = 0; i < 145; i++) assert.equal(f.render(i),42);
  f.recorder.measure(() => { f.layout.controls = 'inline-scrollable'; });
  f.freeze();
  const s = f.recorder.stop();
  f.clean();
  assert.equal(s.frames.intervals.count,5000);
  assert.equal(s.frames.intervals.bins.reduce((a,b) => a+b),5000);
  assert.equal(s.frames.intervals.percentile_samples,4096);
  assert.equal(s.frames.intervals.p99_ms,16);
  assert.equal(s.frames.intervals.max_ms,60);
  assert.equal(s.frames.stall_count,450);
  assert.equal(s.frames.stalls.length,128);
  assert.equal(s.frames.stalls[0].at_ms,1 + 323*60);
  assert.deepEqual(Array.from(s.frames.stalls[0].monitor),[0,0]);
  assert.equal(s.frames.dropped,2);
  assert.equal(s.frames.total,5000);
  assert.equal(s.main_thread.poll_render.count,145);
  assert.equal(s.main_thread.poll_events[0].duration_ms,17);
  assert.equal(s.environment.at(-1).frozen,true);
  assert.equal(s.layout.counts.inline_scrollable_changes,1);
  assert.equal(s.layout.transitions[0].controls,'inline-scrollable');
});

test('all completed fits have bounded timing samples and only committed layout changes become transitions', () => {
  const f = fixture();
  f.frame(1,1);
  for (let i = 0; i < 130; i++) {
    f.recorder.measure(() => {
      f.layout.width = 999;
      f.advance(0.75);
      f.layout.width = i === 129 ? 900 : 800;
    });
  }
  f.frame(20,2);
  const s = f.recorder.stop();
  assert.equal(s.layout.counts.measure,130);
  assert.equal(s.layout.durations.count,130);
  assert.equal(s.layout.durations.p95_ms,.75);
  assert.equal(s.layout.measurements.length,128);
  assert.equal(s.layout.measurements[0].at_ms,2.5);
  assert.equal(s.layout.measurements[0].changed,false);
  const last = s.layout.measurements.at(-1);
  assert.deepEqual({...last},{at_ms:97.75,duration_ms:.75,changed:true});
  assert.equal(s.layout.transition_count,1);
  assert.equal(s.layout.transitions[0].at_ms,last.at_ms + last.duration_ms);
  const stall = s.frames.stalls[0];
  assert.ok(stall.at_ms - stall.gap_ms <= last.at_ms && last.at_ms < stall.at_ms);
});

test('source replacement and pause break intervals, quality deltas span video nodes', () => {
  const f = fixture(['longtask']);
  f.frame(1,10);
  f.video.dispatchEvent(new Event('pause'));
  f.frame(5000,30);
  f.video.quality.totalVideoFrames += 25;
  f.replace();
  f.frame(1000,1);
  f.frame(30,3);
  f.video.quality.totalVideoFrames += 2;
  const s = f.recorder.stop();
  assert.equal(s.main_thread.observer,'longtask');
  assert.equal(s.main_thread.forced_layout_ms,null);
  assert.equal(s.frames.intervals.count,1);
  assert.equal(s.frames.skipped_callbacks,1);
  assert.equal(s.frames.stall_count,0);
  assert.equal(s.frames.total,27);
});

test('native monitor changes tag subsequent stalls and keep inventory from start', async () => {
  const f = fixture();
  await new Promise(resolve => setImmediate(resolve));
  f.frame(10,1);
  f.monitor[0] = -2560;
  f.output.target = 'native';
  f.output.pipeline_level = 'L1';
  f.recorder.controlsChanged();
  f.recorder.geometryChanged();
  await new Promise(resolve => setTimeout(resolve,120));
  f.frame(64,2);
  const s = f.recorder.stop();
  assert.deepEqual(Array.from(s.frames.stalls[0].monitor),[-2560,0]);
  assert.deepEqual(Array.from(s.environment.at(-1).current_monitor),[-2560,0]);
  assert.equal(s.displays.length,1);
  assert.equal(s.webview2_version,'140.0.1.2');
  assert.equal(s.environment.at(-1).maximized,true);
  assert.equal(s.environment.at(-1).fullscreen,false);
  assert.deepEqual({...s.environment.at(-1).media_output},{target:'native',pipeline_level:'L1'});
});

test('recording strips URL credentials and third-party attribution, preserves local function and forced layout', () => {
  const f = fixture();
  const script = {duration:55, sourceFunctionName:'render', forcedStyleAndLayoutDuration:3};
  f.observer.send({getEntries:() => [{startTime:101,duration:70,scripts:[
    {...script,sourceURL:'http://user:secret@localhost/app.js?token=private#private'},
    {...script,sourceURL:'http://evil.test/private.js',sourceFunctionName:'private'},
  ]}]});
  const s = f.recorder.stop();
  assert.equal(s.main_thread.events[0].scripts[0].fn,'render');
  assert.equal(s.main_thread.events[0].scripts[0].script,'app.js');
  assert.equal(s.main_thread.forced_layout_ms,6);
  assert.doesNotMatch(JSON.stringify(s),/secret|private|evil\.test|localhost/);
});

test('both Host export transports include v1 and all three languages label recording and freeze', () => {
  const app = read('static/app.js'), html = read('static/index.html');
  assert.match(app,/playback_performance:\s*\{\s*schema_version:1/);
  assert.equal((app.match(/browser: diagnosticBrowserInfo\(\)/g) || []).length,2);
  assert.ok(html.indexOf('src="/performance-recording.js"') < html.indexOf('src="/app.js"'));
  const i18n = JSON.parse(read('static/i18n.json'));
  for (const language of ['zh','en','ja']) {
    for (const key of ['startPerformance','stopPerformance','freezeStage']) {
      assert.ok(i18n.languages[language]['service.' + key]);
    }
  }
});
