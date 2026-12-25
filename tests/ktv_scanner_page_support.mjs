// A page with the production scanner scripts over a loopback server, for the
// scanner worker browser tests. Teardown is bounded: a test fails rather than
// waiting forever, including when the browser itself stops responding.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFileSync} from 'node:fs';
import {chromium} from 'playwright';
import {releaseAll} from './release_all.cjs';

const asset = name => readFileSync(new URL(`../static/${name}`, import.meta.url));
// A decoder that never returns, served only after the page has loaded the real
// one, so the worker's importScripts receives it.
const hangingDecoder = 'self.jsQR=function(){for(;;){}};';
const hangingReader = 'self.ZXingWASM={prepareZXingModule:async()=>{},readBarcodes(){for(;;){}}};';
// Normal closing takes well under a second; past this the browser is stuck.
export const CLOSE_MS = 15000;

// Resolves with `work`, or rejects after `ms` with a timeout naming `label`.
function bounded(work, ms, label) {
  let timer;
  return Promise.race([work, new Promise((_, reject) => {timer = setTimeout(() => reject(new Error(`${label} did not settle within ${ms} ms`)), ms);})])
    .finally(() => clearTimeout(timer));
}

// `reader`: serve the WebAssembly reader too ('refused': under a policy that forbids it). Without it jsQR reads.
export async function open(t, {closeMs = CLOSE_MS, reader = false} = {}) {
  const server = {hang: false, requests: []};
  const http = createServer((request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    server.requests.push(path);
    if (server.stall && path === '/zxing-reader.wasm') return; // never answered
    const body = path === '/' ? '<!doctype html><meta charset="utf-8"><body><script src="/qrcode-generator.js"></script><script src="/qr-decoder.js"></script><script src="/ktv-scanner.js"></script></body>'
      : path === '/qr-decoder.js' && server.hang ? hangingDecoder
      : path === '/zxing-reader.js' && server.hang ? hangingReader
      : ['/qr-decoder.js', '/ktv-scanner.js', '/qrcode-generator.js', ...reader ? ['/zxing-reader.js', '/zxing-reader.wasm'] : []].includes(path) ? asset(path.slice(1)) : null;
    if (body === null) {response.writeHead(404).end(); return;}
    response.writeHead(200, {'content-type': path === '/' ? 'text/html' : path.endsWith('.wasm') ? 'application/wasm' : 'text/javascript', 'cache-control': 'no-store',
      ...reader && {'content-security-policy': `default-src 'self'; script-src 'self'${reader === 'refused' ? '' : " 'wasm-unsafe-eval'"}; img-src 'self' blob:`}}).end(body);
  });
  await new Promise(resolve => http.listen(0, '127.0.0.1', resolve));
  server.port = http.address().port;
  // One teardown in dependency order, every step attempted: close the browser
  // first (ending its keep-alive and in-flight requests), then the server.
  // http.close() waits for every open connection, so closing the server first
  // while the browser still held one could wait forever. Closing the browser
  // is bounded too: if it does not settle, its process tree is killed, the
  // timeout is reported, and the server is still closed.
  let browserServer = null, browser = null;
  const pending = new Map();
  t.after(() => {
    for (const [label, started] of pending) process.stderr.write(`${t.name}: page step still pending at teardown after ${Math.round(performance.now() - started)} ms: ${label}\n`);
    return releaseAll([
      async () => {
        if (!browserServer) return;
        try {
          if (browser) await bounded(browser.close(), closeMs, 'browser.close()');
          await bounded(browserServer.close(), closeMs, 'closing the browser process');
        } catch (error) {
          process.stderr.write(`${t.name}: ${error.message}; killing the browser process tree.\n`);
          await browserServer.kill();
          throw error;
        }
      },
      () => {http.closeAllConnections(); return new Promise(resolve => http.close(resolve));},
    ]);
  });
  // launchServer owns the browser process, so teardown can kill it.
  browserServer = await chromium.launchServer({headless: true});
  browser = await chromium.connect(browserServer.wsEndpoint());
  const page = await browser.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  // Track in-flight page steps so a timed-out test reports what it waited on.
  {
    const evaluate = page.evaluate.bind(page);
    let steps = 0;
    page.evaluate = async (fn, ...rest) => {
      const key = `${String(fn).replace(/\s+/g, ' ').slice(0, 90)} #${++steps}`;
      pending.set(key, performance.now());
      try {return await evaluate(fn, ...rest);} finally {pending.delete(key);}
    };
  }
  t.after(() => assert.deepEqual(errors, []));
  await page.addInitScript(() => {const Native = window.Worker; window.__workers = 0; window.Worker = class extends Native {constructor(...args) {super(...args); window.__workers++;}};});
  await page.goto(`http://127.0.0.1:${server.port}/`);
  await page.waitForFunction(() => window.BilikaraKtvScanner && window.jsQR && window.qrcode);
  return {page, server, browser, browserPid: browserServer.process().pid};
}
