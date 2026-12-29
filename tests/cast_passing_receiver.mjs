// Songs in their own pictures inside a composited stream, over the actual Host
// and endpoint. A seek and a chosen song begin a new one. The receiver only captures bytes; tests/cast_l1.test.mjs
// compares the pictures in them with the song's.
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import path from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';

const home = process.env.BILIKARA_TEST_CAST_HOME;
const f = await fixture({vendor: true, maxMediaBytes: 64 * 1024 * 1024});
try {
  await f.connect();
  let s = await f.status('streaming');
  const device = s.cast.selected;
  await f.client.api('/api/player/advance-delay', {delay_seconds: 1});
  // The Rust side marks the receiver as one that follows every change.
  await waitFor(async () => (await f.state()).cast.profiles[device]?.tested?.size_change === true, 'the tested receiver');
  const choose = async picture => {
    const before = f.uri;
    s = await f.state();
    if (process.env.BILIKARA_TEST_CAST_HEIGHT) await f.client.api('/api/cast/command', {command: 'cast.set_device_height', device_key: device, height: Number(process.env.BILIKARA_TEST_CAST_HEIGHT)});
    await f.client.api('/api/cast/command', {command: 'cast.set_device_picture', device_key: device, revision: s.revision, picture});
    s = await waitFor(async () => { const s = await f.state(); return s.media_output.pipeline_level === 'L2' && f.uri !== before && !s.media_output.busy && s; }, `the ${picture} show`, 30000);
    assert.equal(s.media_output.picture, picture);
    assert.equal(s.cast.devices[device].picture, picture);
    assert.equal(s.cast.devices[device].delivery_locked, picture);
    return f.uri;
  };
  const report = async () => (await f.client.api('/api/cast/report')).diagnostics.cast.output;
  const captured = {};

  const opened = await choose('transitions');
  await delay(1500);
  await f.command('seek-absolute', {target_seconds: 3.3}); // between two key pictures
  const songs = await waitFor(() => f.uri !== opened && f.uri, 'the address of the seek');
  await f.status('streaming');
  await delay(2500);
  // The receiver's own pause leaves no trace in the stream.
  await f.command('pause'); await f.status('paused');
  await delay(1200);
  await f.command('play'); await f.status('streaming');
  await delay(2000); // and still before the place where the file breaks off
  assert.equal(f.uri, songs);
  assert.deepEqual((await report()).composite_controls.map(c => [c.kind, c.way]),
    [['seek', 'new_address'], ['pause', 'receiver_command'], ['resume', 'receiver_command']]);
  captured.transitions = (await report()).composite_pipeline;
  const first = (await f.state()).current_item.id;
  await f.command('next-track', {expected_queue_version: (await f.state()).queue_version});
  await waitFor(async () => (await f.state()).current_item?.id !== first, 'the next song');
  const chosen = await waitFor(() => f.uri !== songs && f.uri, 'the address of the chosen song');
  await f.status('streaming');
  await delay(5000);
  captured['transitions-next'] = (await report()).composite_pipeline;

  // The same receiver with notices: composed only while one is on the screen.
  const notices = await choose('composited');
  assert.notEqual(notices, chosen);
  await delay(1000);
  await f.client.api('/api/cast/overlay', {toast: {key: 'k', label: '新点歌', title: 'Passing fixture', expires_at: Date.now() + 1500}, feedback: []});
  // At 17 seconds: a slow machine is still before it when this show begins.
  await waitFor(async () => (await report()).composite_pipeline.not_passed?.broke, 'the place where the file breaks off', 40000);
  await delay(1500); // and some of what follows it
  captured.composited = (await report()).composite_pipeline;
  assert.equal(f.registrations, 1);
  await f.disconnect();
  for (const [name, uri] of [['transitions', songs], ['transitions-next', chosen], ['composited', notices]]) {
    const show = await waitFor(() => f.media.find(m => m.uri === uri), `the complete ${name} capture`, 30000);
    writeFileSync(path.join(home, `${name}.ts`), show.bytes);
  }
  writeFileSync(path.join(home, 'passing.json'), JSON.stringify(captured));
  process.stdout.write('node-receiver-ok\n');
} finally { await f.close(); }
