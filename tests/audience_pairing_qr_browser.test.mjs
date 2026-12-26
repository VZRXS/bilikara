import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { chromium, webkit } from 'playwright';

const require = createRequire(import.meta.url);
const qrcode = require('../static/qrcode-generator.js');
const { languages } = require('../static/i18n.json');
const origin = 'http://audience.test';
const pairing = 'http://192.168.40.11:18080/remote?test=first';
const replacement = 'http://192.168.40.12:18080/remote?test=second';
const session = {
  generation: 42, mode: 'localDualScreen', phase: 'active', controllerReady: true,
  playbackAuthority: 'host', mediaRendererOwner: 'host',
};
const types = { html: 'text/html', js: 'text/javascript', json: 'application/json', css: 'text/css' };

for (const engine of [chromium, webkit]) {
  test(`${engine.name()} Audience generates a scannable pairing QR without a network fallback`, { timeout: 30_000 }, async (t) => {
    const browser = await engine.launch();
    t.after(() => browser.close());
    for (const native of [false, true]) {
      await t.test(native ? 'iOS presentation bridge' : 'desktop presentation bridge', async () => {
        const language = native ? 'ja' : 'en';
        const page = await browser.newPage({ locale: language, viewport: { width: 960, height: 540 } });
        try {
          const external = [];
          const pageErrors = [];
          page.on('request', request => {
            if (!request.url().startsWith(origin + '/') && !request.url().startsWith('data:')) external.push(request.url());
          });
          page.on('pageerror', error => pageErrors.push(error.message));
          await page.route('**/*', async route => {
            const url = new URL(route.request().url());
            if (url.origin !== origin) return route.abort();
            const name = url.pathname.slice(1);
            const contentType = types[name.split('.').at(-1)];
            if (!/^[a-z0-9.-]+$/i.test(name) || !contentType) return route.fulfill({ status: 404 });
            try {
              const body = await readFile(new URL('../static/' + name, import.meta.url));
              return route.fulfill({
                body, contentType,
                headers: { 'Content-Security-Policy': "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'" },
              });
            } catch (error) {
              if (error.code !== 'ENOENT') throw error;
              return route.fulfill({ status: 404 });
            }
          });
          await page.addInitScript(({ session, native }) => {
            if (native) {
              window.BilikaraHostPresentation = {
                platform: 'ios',
                postMessage(raw) {
                  const { id, command } = JSON.parse(raw);
                  if (command === 'get_presentation_session') {
                    queueMicrotask(() => this.onmessage({ data: JSON.stringify({ id, ok: true, data: session }) }));
                  }
                },
              };
              window.emitMaster = payload => window.dispatchEvent(new CustomEvent('bilikara-native-presentation', {
                detail: { name: 'master-state', payload },
              }));
            } else {
              const listeners = new Map();
              window.__TAURI__ = {
                core: { invoke: async () => session },
                event: { listen: async (name, callback) => { listeners.set(name, callback); return () => listeners.delete(name); } },
              };
              window.emitMaster = payload => listeners.get('bilikara-presentation-output-state')({ payload });
              window.emitSession = payload => listeners.get('bilikara-presentation-state')({ payload });
            }
          }, { session, native });
          await page.goto(origin + '/controller.html?presentationGeneration=42');
          await page.waitForFunction(lang => document.documentElement.lang === lang, language);
          assert.equal(await page.title(), languages[language]['document.stage']);
          assert.equal(await page.locator('#controller-shell').getAttribute('aria-label'), languages[language]['controller.outputLabel']);
          await page.waitForFunction(() => !document.querySelector('#controller-exit').disabled);
          await page.addScriptTag({ url: '/qr-decoder.js' });

          let sequence = 0;
          const send = async (access, remoteMenuVisible = false, internetRemote, language = 'en') => page.evaluate(({ access, sequence, remoteMenuVisible, internetRemote, language }) => {
            window.emitMaster(BilikaraPresentationSync.makeEnvelope('master-state', {
              scene: { generation: 42 }, clock: {}, language, remoteAccess: access, remoteMenuVisible, internetRemote,
            }, { senderId: 'fixture-host', sequence, sentAt: Date.now() }));
          }, { access, sequence: ++sequence, remoteMenuVisible, internetRemote, language });
          const imgSelector = '#controller-remote-qr-image';
          const qr = page.locator(imgSelector);
          const exit = page.locator('#controller-exit');
          async function decode() {
            await page.waitForFunction(selector => {
              const image = document.querySelector(selector);
              return image.complete && image.naturalWidth > 0 && !image.classList.contains('hidden');
            }, imgSelector);
            return qr.evaluate(image => {
              const canvas = document.createElement('canvas');
              canvas.width = canvas.height = 420;
              const ctx = canvas.getContext('2d');
              ctx.fillStyle = 'white';
              ctx.fillRect(0, 0, 420, 420);
              ctx.drawImage(image, 30, 30, 360, 360);
              return window.jsQR(ctx.getImageData(0, 0, 420, 420).data, 420, 420)?.data;
            });
          }

          await send({ preferred_url: pairing, connected_count: 1 }, native);
          await page.waitForFunction(url => document.querySelector('#controller-remote-url-link').href === url, pairing);
          assert.equal(await page.title(), languages.en['document.stage'], 'the audience window follows the Host language');
          assert.match(await qr.getAttribute('src') || '', /^data:image\/svg\+xml,/, 'generate the QR locally when the Host sends only its pairing address');
          assert.equal(await decode(), pairing);
          if (native) {
            assert.equal(await exit.getAttribute('aria-expanded'), 'true');
            await page.keyboard.press('Escape');
            assert.equal(await exit.getAttribute('aria-expanded'), 'false');
          }
          const staleLoad = await qr.evaluateHandle(image => image.onload);
          const initialSrc = await qr.getAttribute('src');
          await send({ preferred_url: pairing, connected_count: 2 }, native);
          await page.waitForFunction(() => document.querySelector('[data-local-connection-count]').textContent === '2');
          assert.equal(await qr.getAttribute('src'), initialSrc);
          await send({ local_url: replacement }, native);
          await page.waitForFunction(url => document.querySelector('#controller-remote-url-link').href === url, replacement);
          assert.equal(await decode(), replacement);
          if (native) assert.equal(await exit.getAttribute('aria-expanded'), 'false');

          const hostCode = qrcode(0, 'M');
          hostCode.addData(replacement, 'Byte');
          hostCode.make();
          const hostSvg = 'data:image/svg+xml;base64,' + Buffer.from(hostCode.createSvgTag(5, 0)).toString('base64');
          await send({ preferred_url: replacement, qr_image: hostSvg });
          await page.waitForFunction(src => document.querySelector('#controller-remote-qr-image').getAttribute('src') === src, hostSvg);
          assert.equal(await decode(), replacement);

          // The idle screen offers the same code and address, and takes them back with the address.
          const invitation = () => page.evaluate(() => {
            const invite = document.querySelector('#controller-idle-invite');
            return [invite.hidden, invite.querySelector('#controller-idle-qr').getAttribute('src'), invite.querySelector('#controller-idle-url').textContent];
          });
          assert.deepEqual(await invitation(), [false, hostSvg, 'http://192.168.40.12:18080/remote']);
          // It follows the language while a song keeps it out of the document.
          const idle = await page.evaluateHandle(() => { const node = document.querySelector('#controller-empty'); node.remove(); return node; });
          const words = () => idle.evaluate(node => [...node.querySelectorAll('[data-i18n]')].map(n => [n.dataset.i18n, n.textContent]));
          await send({ preferred_url: replacement, qr_image: hostSvg }, false, undefined, 'ja');
          for (const [key, text] of await words()) assert.equal(text, languages.ja[key], key);
          await send({ preferred_url: replacement, qr_image: hostSvg });
          for (const [key, text] of await words()) assert.equal(text, languages.en[key], key);
          await idle.evaluate(node => document.querySelector('#controller-stage-frame').prepend(node));

          await send({});
          await page.waitForFunction(() => !document.querySelector('#controller-remote-url-link').hasAttribute('href'));
          assert.equal((await invitation())[0], true, 'no address, no invitation');
          await staleLoad.evaluate(callback => callback());
          await staleLoad.dispose();
          assert.equal(await qr.getAttribute('src'), null);
          assert.equal(await qr.evaluate(image => image.classList.contains('hidden')), true);
          const room = [];
          for (const internetRemote of [{ active: true }, { active: true, qr_error: true }, { active: true, qr_error: true, qr_image: hostSvg }]) {
            await send({}, false, internetRemote);
            if (internetRemote.qr_image) await page.waitForFunction(() => !document.querySelector('#controller-internet-remote-qr-image').classList.contains('hidden'));
            room.push(await page.locator('#controller-internet-remote-qr-placeholder').evaluate(node => node.classList.contains('hidden') ? '' : node.textContent));
          }
          assert.deepEqual(room, [languages.en['remote.qrLoading'], languages.en['remote.qrFailed'], ''], 'a room whose code cannot be drawn says so');
          // A window that has given up its screen no longer invites anyone.
          await send({ preferred_url: replacement, qr_image: hostSvg });
          await page.waitForFunction(() => !document.querySelector('#controller-idle-invite').hidden);
          await page.evaluate(() => { window.emitSession?.({ mode: 'unknown' }); });
          if (!native) assert.equal((await invitation())[0], true, 'an unusable window takes the code back');
          assert.deepEqual(external, []);
          assert.deepEqual(pageErrors, []);
        } finally {
          await page.close();
        }
      });
    }
  });
}
