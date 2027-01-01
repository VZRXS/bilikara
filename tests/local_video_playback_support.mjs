// Synthetic songs with a flash and a pulse at the same moments of the program, a
// Host that plays them, and a recorder that runs inside a Chromium page.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { execFile, spawn } from 'node:child_process';
import { promisify } from 'node:util';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { buildNativeHostTests } from './native_runtime_artifacts.mjs';
import { addFolder, requestSong, scanned, search } from './local_video_host_support.mjs';
import { HttpClient, isolatedEnvironment, waitFor } from './native_host_support.mjs';

const run = promisify(execFile);
export const toneOf = track => 1000 + 1500 * (track - 1);

// Flash and pulse at 1, 3, 5... seconds of the file. The first picture is a
// little lighter than the others, and a soft tone runs below all sound, so that
// both the beginning and any interruption can be recorded.
export async function generateTimed(output, {
  seconds = 24, sound = 0, picture = 0, codecs = ['aac'], channels,
} = {}) {
  const at = offset => `lt(mod(${offset}+1\\,2)\\,0.1)`;
  const args = ['-nostdin', '-hide_banner', '-loglevel', 'error', '-n', '-itsoffset', String(picture),
    '-f', 'lavfi', '-i', `color=black:size=320x180:rate=40:duration=${seconds},format=yuv420p,` +
      `geq=lum='if(eq(N\\,0)\\,110\\,if(${at(`T+${picture}+0.001`)}\\,235\\,60))':cb=128:cr=128`];
  for (const [index] of codecs.entries()) {
    const tone = `0.02*sin(2*PI*220*t)+0.5*${at(`t+${sound}`)}*sin(2*PI*${toneOf(index + 1)}*t)`;
    args.push('-itsoffset', String(sound), '-f', 'lavfi', '-i', `aevalsrc=${tone}:s=48000:d=${seconds}`);
  }
  args.push('-map', '0:v', '-c:v', 'libx264', '-preset', 'veryfast', '-bf', '0', '-g', '40',
    '-pix_fmt', 'yuv420p', '-fps_mode', 'passthrough');
  for (const [index, codec] of codecs.entries()) {
    args.push('-map', `${index + 1}:a`, `-c:a:${index}`, codec,
      `-metadata:s:a:${index}`, `title=Voice ${index + 1}`);
    if (codec === 'aac') args.push(`-b:a:${index}`, '192k');
  }
  if (channels) args.push('-ac:a', String(channels));
  await run('ffmpeg', [...args, output], { timeout: 60000, windowsHide: true });
}

// The two files that a download of the same song leaves.
export async function networkSong(home, id, options) {
  const directory = path.join(home, 'network', id), source = path.join(home, id + '.mp4');
  mkdirSync(directory, { recursive: true });
  await generateTimed(source, options);
  await run('ffmpeg', ['-nostdin', '-loglevel', 'error', '-n', '-i', source,
    '-map', '0:v', '-c', 'copy', path.join(directory, 'video.mp4'),
    '-map', '0:a:0', '-c', 'copy', path.join(directory, 'audio.m4a')], { timeout: 30000, windowsHide: true });
}

export async function playbackHost(t, prepare) {
  const home = mkdtempSync(path.join(realpathSync.native(tmpdir()), 'local-playback-'));
  let close;
  t.after(async () => {
    try { await close?.(); } finally { rmSync(home, { recursive: true, force: true, maxRetries: 5 }); }
  });
  const source = path.join(home, 'source');
  mkdirSync(source);
  mkdirSync(path.join(home, 'network'));
  await prepare(home, source);
  const child = spawn(await buildNativeHostTests(), ['--ignored', '--exact',
    'native_host::cache::log_tests::local_split::playback::mixed_playback_host', '--nocapture'], {
    windowsHide: true, cwd: home, env: {
      ...isolatedEnvironment(home), BILIKARA_HOST: '127.0.0.1', BILIKARA_PORT: '0',
      BILIKARA_TEST_PLAYBACK_DIR: home,
      BILIKARA_TEST_LIBAV_COMPANION: process.env.BILIKARA_TEST_LIBAV_COMPANION,
    },
  });
  let output = '';
  for (const stream of [child.stdout, child.stderr]) stream.on('data', bytes => { output += bytes; });
  const done = new Promise((resolve, reject) => { child.on('error', reject); child.on('close', resolve); });
  let closing;
  close = () => closing ??= (async () => {
    if (child.exitCode === null) child.stdin.end('stop\n');
    const timer = setTimeout(() => child.kill(), 15000);
    try { assert.equal(await done, 0, output); } finally { clearTimeout(timer); }
  })();
  const bootstrap = path.join(home, 'bootstrap');
  await waitFor(() => {
    assert.equal(child.exitCode, null, output);
    return existsSync(bootstrap);
  }, 'playback Host startup', 30000);
  const url = readFileSync(bootstrap, 'utf8');
  const host = new HttpClient(new URL(url).origin);
  assert.equal((await host.request(url)).status, 200);
  await addFolder(host, source);
  await scanned(host);
  const state = () => host.api('/api/state');
  const items = async () => {
    const { current_item, playlist } = await state();
    return [current_item, ...playlist].filter(Boolean);
  };
  return {
    host, home, state, items, close,
    addLocal: async name => {
      const found = await search(host, path.parse(name).name);
      assert.equal(found.items.length, 1, name);
      return requestSong(host, found.items[0].file_id, { allow_repeat: true });
    },
    addNetwork: async id => {
      child.stdin.write(`network ${id}\n`);
      await waitFor(async () => (await items()).some(item => item.id === id), id + ' joins the queue');
      return id;
    },
    ready: id => waitFor(async () => {
      const item = (await items()).find(item => item.id === id);
      assert.notEqual(item?.cache_status, 'failed', item?.cache_message);
      return item?.cache_status === 'ready' && item;
    }, id + ' is prepared', 30000),
    next: async () => {
      const { playback_generation, queue_version } = await state();
      return host.api('/api/player/next', { playback_generation, expected_queue_version: queue_version });
    },
    control: async (action, target_seconds) => {
      const { current_item, playback_generation } = await state();
      return host.api('/api/player/control', { item_id: current_item.id, playback_generation,
        action, delta_seconds: 0, ...(target_seconds === undefined ? {} : { target_seconds }) });
    },
  };
}

export async function openPage(browser, host, options = {}) {
  const context = await browser.newContext({ bypassCSP: true, locale: 'zh-CN', ...options });
  await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
  await context.route('**/*', route =>
    new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  return context.newPage();
}

// Runs before the page. Times are those of performance.now(); the delay between
// the tap and the loudspeaker is the same for every song, so a local song is
// judged against the same song from the network.
export function installRecorder() {
  const rec = window.playbackRecording = { frames: [], pulses: [], sound: [], events: [], clocks: [] };
  const processor = `registerProcessor('pulse-tap', class extends AudioWorkletProcessor {
    constructor() { super(); this.quiet = 1e9; this.pulse = null; this.on = false; this.last = -1e9; }
    process([input]) {
      const data = input[0];
      if (!data) return true;
      for (let i = 0; i < data.length; ++i) {
        const x = data[i], frame = currentFrame + i;
        if (Math.abs(x) > .004) {
          if (!this.on) this.port.postMessage({ sound: true, frame });
          this.on = true; this.last = frame;
        } else if (this.on && frame - this.last > sampleRate * .01) {
          this.on = false; this.port.postMessage({ sound: false, frame: this.last });
        }
        if (Math.abs(x) > .2) {
          if (!this.pulse && this.quiet > sampleRate * .3) this.pulse = { frame, cross: 0, sign: x > 0 };
          this.quiet = 0;
        } else ++this.quiet;
        if (this.pulse) {
          if (Math.abs(x) > .05 && x > 0 !== this.pulse.sign) { this.pulse.sign = x > 0; ++this.pulse.cross; }
          if (frame - this.pulse.frame > sampleRate * .04) {
            this.port.postMessage({ pulse: this.pulse.cross / .08, frame: this.pulse.frame });
            this.pulse = null;
          }
        }
      }
      return true;
    }
  });`;
  const context = new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
  const loaded = context.audioWorklet.addModule(
    URL.createObjectURL(new Blob([processor], { type: 'text/javascript' })));
  const at = frame => {
    const { contextTime, performanceTime } = context.getOutputTimestamp();
    return performanceTime + (frame / context.sampleRate - contextTime) * 1000;
  };
  const seen = new WeakSet(), kept = [];
  const hear = async audio => {
    await loaded;
    await context.resume();
    const node = new AudioWorkletNode(context, 'pulse-tap', { channelCount: 1, channelCountMode: 'explicit' });
    node.connect(context.destination);
    node.port.onmessage = ({ data }) => {
      if (data.pulse) rec.pulses.push([at(data.frame), data.pulse]);
      else rec.sound.push([at(data.frame), data.sound]);
    };
    const stream = audio.captureStream();
    // The browser drops a graph that nobody holds while the song waits to start.
    const tap = () => stream.getAudioTracks().length && kept.push(stream, node, context.createMediaStreamSource(stream)) &&
      kept.at(-1).connect(node);
    stream.addEventListener('addtrack', tap);
    tap();
  };
  // How far the player lets the two clocks drift, apart from the files.
  setInterval(() => {
    const [video, audio] = ['video', 'audio'].map(tag => [...document.querySelectorAll(tag)].find(media => !media.paused));
    if (video && audio) rec.clocks.push([performance.now(), (video.currentTime - audio.currentTime) * 1000]);
  }, 40);
  const canvas = new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true });
  const watch = video => {
    const frame = (now, facts) => {
      canvas.drawImage(video, 0, 0, 1, 1);
      rec.frames.push([facts.expectedDisplayTime, facts.mediaTime, canvas.getImageData(0, 0, 1, 1).data[0]]);
      video.requestVideoFrameCallback(frame);
    };
    video.requestVideoFrameCallback(frame);
  };
  for (const type of ['loadedmetadata', 'play', 'waiting', 'stalled', 'seeking', 'playing', 'ended', 'error']) {
    document.addEventListener(type, ({ target }) => {
      if (!(target instanceof HTMLMediaElement)) return;
      rec.events.push([performance.now(), target.tagName, type, target.currentTime]);
      // A stream that is captured long before the start can stay silent.
      const picture = target instanceof HTMLVideoElement;
      if (type !== (picture ? 'loadedmetadata' : 'play') || seen.has(target)) return;
      seen.add(target);
      (picture ? watch : hear)(target);
    }, true);
  }
}

// Milliseconds that a picture or sound stood still for want of data. Chromium
// reports a wait of a few milliseconds after a first picture that stood long.
export function waited(events) {
  return events.reduce((sum, [time, tag, type, at], index) => type !== 'waiting' || at <= .3 ? sum
    : sum + (events.slice(index).find(next => next[1] === tag && next[2] === 'playing')?.[0] ?? time + 1e6) - time, 0);
}

// Pairs each flash with the pulse that belongs to it.
export function errors({ frames, pulses, clocks = [] }, from = 0, to = Infinity) {
  const flashes = [];
  let light = false;
  for (const [time,, value] of frames) {
    if (value > 180 && !light && time >= from && time <= to) flashes.push(time);
    light = value > 180;
  }
  return flashes.flatMap(time => {
    const near = pulses.map(([at, tone]) => ({ time, late: at - time, tone }))
      .sort((a, b) => Math.abs(a.late) - Math.abs(b.late))[0];
    if (!near || Math.abs(near.late) >= 700) return [];
    const drift = clocks.filter(([at]) => Math.abs(at - time) < 150).map(([, value]) => value).sort((a, b) => a - b);
    return [{ ...near, drift: drift[drift.length >> 1] }];
  });
}
