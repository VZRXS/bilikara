// Real Rust Host + independent KTV receiver for the Pure K yield UI. No
// product state or policy is imported: the receiver answers SOAP over a real
// private interface (the production URL validator has no loopback exception),
// and every room_handoff / handoff_binding / yield / resume value comes from
// the native Host. The test steers only the receiver: the TrackURI it reports
// (foreign media), whether it answers at all (a dropped connection, so a failed
// resume check reports cast_network; a slow timeout is not exercised), and a
// gate that holds its answers (to observe the real resuming state).
// The receiver listens only on the chosen private address, serves only this
// machine (the Host under test) and fetches only the Host's cast media: this
// machine's address and Rust's /cast/<delivery id>/ path. Rust publishes each
// delivery on its own ephemeral port, so the port itself is not fixed.
import assert from 'node:assert/strict';
import http from 'node:http';
import {existsSync, mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {networkInterfaces} from 'node:os';
import path from 'node:path';
import {root, runNative} from './desktop_construction_support.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';

export const companion = process.env.BILIKARA_TEST_LIBAV_COMPANION;
// Linux runs the real Host and receiver. The receiver only owns playback with
// the real L1 companion, so a missing one fails instead of skipping.
export const skip = process.platform !== 'linux' && 'Linux real Host and receiver fixture';
export function requireCompanion() {
  assert.ok(companion && existsSync(companion), 'actual native L1 companion is required (BILIKARA_TEST_LIBAV_COMPANION)');
}
const TOKEN = 'synthetic-ktv-private';
const AV = 'urn:schemas-upnp-org:service:AVTransport:1', CM = 'urn:schemas-upnp-org:service:ConnectionManager:1';
const soap = (action, fields, namespace) => `<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:${action}Response xmlns:u="${namespace}">${fields}</u:${action}Response></s:Body></s:Envelope>`;
const decode = value => value.replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&quot;', '"').replaceAll('&apos;', "'").replaceAll('&amp;', '&');
const escape = value => value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const clock = seconds => [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, Math.floor(seconds) % 60].map(v => String(v).padStart(2, '0')).join(':');

// Short H.264/AAC media the Host caches as its current and next songs.
export async function mediaFixtures() {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const directory = mkdtempSync(path.join(root, '.tmp/cast-handoff-media-'));
  for (const [file, args] of [['video.mp4', ['-f', 'lavfi', '-i', 'color=c=blue:s=320x180:r=15:d=60', '-c:v', 'libx264', '-preset', 'ultrafast', '-g', '15', '-pix_fmt', 'yuv420p']],
    ['audio.m4a', ['-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=60', '-c:a', 'aac']]]) {
    const result = await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG || 'ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args, path.join(directory, file)], process.env, 30000);
    assert.equal(result.status, 0, result.stderr);
  }
  return {directory, video: path.join(directory, 'video.mp4'), audio: path.join(directory, 'audio.m4a'), remove: () => rmSync(directory, {recursive: true, force: true})};
}

export async function receiver(t) {
  const ip = Object.values(networkInterfaces()).flat().find(x => x?.family === 'IPv4' && !x.internal
    && (/^(10\.|192\.168\.)/.test(x.address) || /^172\.(1[6-9]|2\d|3[01])\./.test(x.address)))?.address;
  assert.ok(ip, 'a real private local interface is required for the production URL validator; loopback is not a product exception');
  const tv = {uri: '', foreign: null, transport: 'NO_MEDIA_PRESENT', position: 0, duration: 60, refuse: false, gate: null,
    actions: [], pulls: new Set(), errors: [], outsiders: 0};
  const pull = uri => {
    // Read the start of the delivered media like a TV, then let it go. Only
    // the Host under test may be fetched; anything else fails the test.
    let target;
    try { target = new URL(uri); } catch { tv.errors.push(new Error('receiver was given an invalid media URI')); return; }
    if (target.protocol !== 'http:' || target.hostname !== ip || !/^\/cast\/[0-9a-f]{16,}\/[^/]+$/.test(target.pathname)) {
      tv.errors.push(new Error(`receiver refused to fetch media outside the Host under test (${target.origin}${target.pathname})`));
      return;
    }
    const request = http.get(target, response => {
      let size = 0;
      response.on('data', chunk => { size += chunk.length; if (size > 1024 * 1024) request.destroy(); });
      response.on('error', () => {});
    });
    request.on('error', () => {});
    tv.pulls.add(request);
  };
  const server = http.createServer(async (req, res) => {
    try {
      // Only this machine (the Host under test) may drive the receiver.
      if (!['::ffff:' + ip, ip].includes(req.socket.remoteAddress)) { tv.outsiders++; res.destroy(); return; }
      if (req.method === 'SUBSCRIBE' || req.method === 'UNSUBSCRIBE') { res.writeHead(405); return res.end(); }
      if (tv.gate) await tv.gate;
      // An unreachable room: the description, registration and transport all go unanswered.
      if (tv.refuse) { res.destroy(); return; }
      const parts = []; for await (const part of req) parts.push(part);
      const body = Buffer.concat(parts).toString('utf8'); res.setHeader('content-type', 'text/xml');
      if (req.method === 'GET') {
        return res.end(`<root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><UDN>uuid:cast-handoff-fixture</UDN><friendlyName>Fixture room</friendlyName><serviceList><service><serviceType>${CM}</serviceType><controlURL>/manager</controlURL></service><service><serviceType>${AV}</serviceType><controlURL>/transport</controlURL></service></serviceList></device></root>`);
      }
      const action = String(req.headers.soapaction || '').match(/#([^"\s]+)/)?.[1];
      tv.actions.push(action ?? req.method);
      if (action === 'SetDeviceAuthorization') {
        assert.ok(body.includes(`<Token>${TOKEN}</Token>`));
        return res.end(soap(action, '', CM));
      }
      if (action === 'GetProtocolInfo') return res.end(soap(action, '<Source/><Sink>http-get:*:video/MP2T:*</Sink>', CM));
      if (action === 'SetAVTransportURI') {
        tv.uri = decode(body.match(/<CurrentURI>([\s\S]*?)<\/CurrentURI>/)?.[1] ?? ''); tv.position = 0; tv.foreign = null;
        tv.transport = 'STOPPED'; return res.end(soap(action, '', AV));
      }
      if (action === 'Play') { tv.transport = 'PLAYING'; res.end(soap(action, '', AV)); if (tv.uri) pull(tv.uri); return; }
      if (action === 'Pause') { tv.transport = 'PAUSED_PLAYBACK'; return res.end(soap(action, '', AV)); }
      if (action === 'Stop') { tv.transport = 'STOPPED'; return res.end(soap(action, '', AV)); }
      if (action === 'Seek') {
        const time = body.match(/<Target>(.*?)<\/Target>/)?.[1]?.split(':').map(Number);
        if (time?.length === 3) tv.position = time[0] * 3600 + time[1] * 60 + time[2];
        return res.end(soap(action, '', AV));
      }
      // The media URI stays the Host's; foreign media changes only TrackURI below.
      if (action === 'GetMediaInfo') return res.end(soap(action, `<CurrentURI>${escape(tv.uri)}</CurrentURI>`, AV));
      if (action === 'GetTransportInfo') return res.end(soap(action, `<CurrentTransportState>${tv.transport}</CurrentTransportState>`, AV));
      // The worker compares TrackURI with its own delivery to notice foreign media.
      if (action === 'GetPositionInfo') return res.end(soap(action, `<TrackURI>${escape(tv.foreign ?? tv.uri)}</TrackURI><TrackDuration>${clock(tv.duration)}</TrackDuration><RelTime>${clock(tv.position)}</RelTime>`, AV));
      res.statusCode = 500; res.end('Unexpected action');
    } catch (error) { tv.errors.push(error); res.destroy(); }
  });
  await new Promise(resolve => server.listen(0, ip, resolve));
  // Cleanup never throws, so a failure cannot leave the Host running;
  // tests call tv.verify() for the receiver's own findings.
  t.after(async () => {
    for (const request of tv.pulls) request.destroy();
    server.closeAllConnections(); await new Promise(resolve => server.close(resolve));
  });
  tv.verify = () => assert.deepEqual(tv.errors.map(error => error.message), [], 'receiver fixture findings');
  tv.base = `http://${ip}:${server.address().port}`;
  // The other media a room plays on its own (any URI that is not the Host's).
  tv.playForeign = () => { tv.foreign = `http://${ip}:9/room-own-media.ts`; tv.transport = 'PLAYING'; };
  return tv;
}

export function roomQr(base) {
  const inner = new URL('https://conn.dolphinstar.cn/Remote');
  inner.searchParams.set('url', base); inner.searchParams.set('token', TOKEN); inner.searchParams.set('name', 'Fixture room');
  const outer = new URL('https://wx.chunk.cn/projection/login');
  outer.searchParams.set('projection_url', Buffer.from(inner.href).toString('base64url')); outer.searchParams.set('place_code', 'fixture');
  return outer.href;
}

// A real native Host with two cached songs and the real L1 companion.
export async function startHost(t, binary, media) {
  requireCompanion();
  const home = mkdtempSync(path.join(root, '.tmp/cast handoff real 中文 '));
  const environment = isolatedEnvironment(home);
  environment.BILIKARA_TEST_NATIVE_ALPHA_COMPANION = companion;
  const host = await RunningHost.start(binary, home, [home, path.join(root, 'static'), media.video, media.audio, '3'], environment, true);
  t.after(async () => { try { await host.close(); } finally { rmSync(home, {recursive: true, force: true}); } });
  return host;
}

// Authorize the KTV room through the Host's own API, select it, and wait until
// the receiver owns playback with a yieldable handoff.
export async function connectRoom(host, tv) {
  await host.api('/api/purek/prepare', {url: roomQr(tv.base)});
  await host.api('/api/cast/connect', {});
  await waitFor(async () => (await host.api('/api/state')).cast_connection?.connected, 'KTV room connected', 20000);
  if ((await host.api('/api/state')).media_output.requested_target !== 'cast') await host.api('/api/player/output', {target: 'cast', experimental: true});
  return waitFor(async () => {
    const s = await host.api('/api/state');
    tv.verify();
    return s.media_output.status === 'streaming' && !s.media_output.busy && s.media_output.room_handoff?.state === 'active'
      && s.media_output.room_handoff.can_yield && s;
  }, 'receiver owns playback with a yieldable handoff', 30000);
}

export const handoffState = async host => (await host.api('/api/state')).media_output.room_handoff;
export const waitHandoff = (host, predicate, label, timeout = 20000) =>
  waitFor(async () => { const h = await handoffState(host); return h && predicate(h) && h; }, label, timeout);
