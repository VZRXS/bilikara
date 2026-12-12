import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = file => readFileSync(new URL(`../static/${file}`, import.meta.url), 'utf8');
const html = read('remote.html'), css = read('remote.css'), js = read('remote.js');
const render = js.slice(js.indexOf('function renderRemoteEarMonitor()'), js.indexOf('async function runRemoteEarMonitorAction('));

test('Remote ear details start hidden after all ordinary settings, with the toggle and live errors outside', () => {
  const section = html.match(/<section id="remote-ear-monitor"[\s\S]*?<\/section>/)[0];
  assert.ok(html.indexOf('id="remote-key-shift-panel"') < html.indexOf(section));
  assert.match(html.slice(html.indexOf(section) + section.length), /^\s*<\/div>\s*<\/section>/, 'ear monitor is the last settings card child');
  assert.match(section, /id="ear-monitor-settings" class="ear-monitor-settings" hidden/);
  const details = section.slice(section.indexOf('<div id="ear-monitor-settings"'), section.lastIndexOf('</div>'));
  for (const id of ['ear-monitor-lead', 'ear-monitor-track', 'ear-monitor-status', 'ear-monitor-resume']) assert.ok(details.includes(`id="${id}"`), id);
  assert.ok(section.indexOf('id="ear-monitor-toggle"') < section.indexOf(details));
  assert.match(section, /id="ear-monitor-toggle"[^>]*aria-controls="ear-monitor-settings"/);
  assert.ok(section.indexOf('id="ear-monitor-error"') > section.indexOf(details) + details.length);
  assert.match(section, /id="ear-monitor-error"[^>]*role="status"[^>]*aria-live="polite"/);
  assert.match(css, /#remote-ear-monitor\[hidden\],\s*#remote-ear-monitor \[hidden\]\s*{\s*display: none;/);
  assert.match(css, /\.ear-monitor-settings\s*{\s*display: grid;\s*min-width: 0;\s*gap: 10px;/);
  assert.match(section, /<input type="checkbox" role="switch" id="ear-monitor-toggle" aria-labelledby="ear-monitor-title"/);
  assert.match(section, /class="cache-preview-field ear-monitor-switch"[\s\S]*?class="cache-preview-switch-thumb"/);
});

test('headphone delay help uses the shared focusable info button and complete translations [D2]', () => {
  const header = html.match(/<div class="remote-setting-header remote-contextual-info-region">\s*<label[^>]*for="ear-monitor-lead"[\s\S]*?<\/div>/)[0];
  const button = header.match(/<button\b[^>]*id="ear-monitor-delay-info-button"[^>]*>/)[0];
  assert.match(button, /type="button"/);
  assert.match(button, /class="remote-info-button"/);
  assert.match(button, /aria-describedby="ear-monitor-delay-info"/);
  assert.match(button, /aria-expanded="false"/);
  assert.match(button, /data-i18n-aria-label="common.moreInfo"/);
  assert.doesNotMatch(button, /\bdisabled\b|tabindex="-1"|aria-hidden="true"/);
  assert.match(header, /class="info-trigger-wrap"/);
  assert.match(header, /id="ear-monitor-delay-info"[^>]*class="remote-tooltip-bubble"[^>]*role="tooltip"[^>]*data-i18n="earMonitor.delayHelp"/);
  const languages = JSON.parse(read('i18n.json')).languages;
  const expected = {
    zh: '有线耳机一般约 200 ms，无线（蓝牙）耳机一般约 400 ms，可从这个值开始微调。',
    en: 'Wired headphones are typically around 200 ms and wireless (Bluetooth) headphones around 400 ms. Start with these values and fine-tune by ear.',
    ja: '有線イヤホンは通常約 200 ms、無線（Bluetooth）イヤホンは通常約 400 ms です。この値を目安に微調整してください。',
  };
  for (const [language, value] of Object.entries(expected)) assert.equal(languages[language]['earMonitor.delayHelp'], value);
  assert.match(header, /有线耳机一般约 200 ms，无线（蓝牙）耳机一般约 400 ms，可从这个值开始微调。/);
});

function ui() {
  const document = {activeElement: null, createElement: () => ({})};
  const nodes = new Map();
  for (const id of ['toggle', 'toggle-status', 'settings', 'resume', 'lead', 'track', 'status', 'notices', 'fallback', 'selection-fallback', 'background-blocked', 'key-shift', 'error']) {
    nodes.set(`#ear-monitor-${id}`, {
      hidden: false, disabled: false, textContent: '', value: '', dataset: {}, attributes: new Map(),
      hasAttribute(name) { return this.attributes.has(name); },
      setAttribute(name, value) { this.attributes.set(name, value); },
      replaceChildren(...options) { this.options = options; },
      focus() { document.activeElement = this; },
    });
  }
  const lead = nodes.get('#ear-monitor-lead'), select = nodes.get('#ear-monitor-track');
  nodes.get('#ear-monitor-settings').contains = node => [lead, select].includes(node);
  const steps = [-50, -10, 10, 50].map(delta => ({dataset: {earLeadStep: String(delta)}}));
  const root = {hidden: false, querySelector: selector => nodes.get(selector), querySelectorAll: () => steps};
  const model = {enabled: false, leadMs: 470, selectedTrackId: 'inst', tracks: [{id: 'inst', label: 'Instrumental'}], status: 'off', keyShift: 0};
  const context = vm.createContext({document, remoteEarMonitorRoot: root, remoteEarMonitorModel: model,
    remoteEarMonitorController: {}, remoteEarMonitorBusy: false, remoteEarMonitorBusyKey: '',
    remoteEarMonitorTracksSignature: '', remoteEarMonitorActionFailed: false, state: {language: 'zh'},
    t: (key, values) => `${context.state.language}:${key}${values?.track ? ':' + values.track : ''}`});
  vm.runInContext(render, context);
  return {context, document, model, nodes, lead, select, paint: () => context.renderRemoteEarMonitor()};
}

test('Remote toggles only detail visibility, retaining compensation, track nodes and translated entry', () => {
  const {context, model, nodes, lead, select, paint} = ui();
  const settings = nodes.get('#ear-monitor-settings'), toggle = nodes.get('#ear-monitor-toggle');
  for (const language of ['zh', 'en', 'ja']) {
    context.state.language = language;
    paint();
    assert.equal(settings.hidden, true);
    assert.equal(nodes.get('#ear-monitor-notices').hidden, true, 'no empty notice row is reserved');
    assert.equal(toggle.hidden, false);
    assert.equal(toggle.disabled, false);
    assert.equal(toggle.checked, false);
    const option = select.options[0];
    model.enabled = true; model.status = 'aligned'; paint();
    assert.equal(settings.hidden, false);
    assert.equal(toggle.checked, true);
    model.enabled = false; model.status = 'off'; paint();
    assert.equal(settings.hidden, true);
    assert.equal(lead.value, '470');
    assert.equal(select.value, 'inst');
    assert.equal(select.options[0], option, 'visibility changes retain the option node');
    assert.equal(model.leadMs, 470, 'render never resets the persisted model value');
  }
});

test('Remote hides focused details safely and retains enable failures outside them', () => {
  const {context, document, nodes, lead, paint} = ui();
  document.activeElement = lead;
  context.remoteEarMonitorActionFailed = true;
  paint();
  assert.equal(document.activeElement, nodes.get('#ear-monitor-toggle'));
  assert.equal(nodes.get('#ear-monitor-settings').hidden, true);
  assert.equal(nodes.get('#ear-monitor-error').hidden, false);
});

test('Remote renders a translated unavailable-selection notice independently of delivery fallback [D2]', () => {
  const {context, model, nodes, paint} = ui();
  const notice = nodes.get('#ear-monitor-selection-fallback'), delivery = nodes.get('#ear-monitor-fallback');
  for (const language of ['zh', 'en', 'ja']) {
    context.state.language = language;
    Object.assign(model, {enabled: true, selectionFallback: true}); paint();
    assert.equal(notice.hidden, false);
    assert.equal(nodes.get('#ear-monitor-notices').hidden, false, 'fallback messages remain discoverable');
    assert.equal(notice.textContent, `${language}:earMonitor.selectionFallback:Instrumental`);
    model.tracks[0].delivery = 'original_fallback'; paint();
    assert.equal(delivery.hidden, false, 'both reasons may be reported at the same time');
    model.selectionFallback = false; paint();
    assert.equal(notice.hidden, true); assert.equal(delivery.hidden, false);
    model.enabled = false; paint();
    assert.equal(notice.hidden, true); assert.equal(delivery.hidden, true);
    assert.equal(nodes.get('#ear-monitor-notices').hidden, true);
    Object.assign(model, {enabled: true, selectionFallback: true, selectedTrackId: ''}); paint();
    assert.equal(notice.hidden, true, 'no track uses the existing no-tracks status instead');
    model.selectedTrackId = 'inst';
  }
});

test('background playback denial has a translated enabled-only notice without changing the delay', () => {
  const {context, model, nodes, paint} = ui(), dictionaries = JSON.parse(read('i18n.json')).languages;
  const expected = {zh: '浏览器限制后台播放，请保持此页可见。',
    en: 'Background playback is blocked. Keep this page visible.',
    ja: 'バックグラウンド再生が制限されています。このページを前面に保ってください。'};
  for (const [language, message] of Object.entries(expected)) {
    assert.equal(dictionaries[language]['earMonitor.backgroundBlocked'], message);
    context.state.language = language;
    for (const [enabled, blocked, hidden] of [[true, true, false], [false, true, true], [true, false, true]]) {
      Object.assign(model, {enabled, backgroundBlocked: blocked}); paint();
      assert.equal(nodes.get('#ear-monitor-background-blocked').hidden, hidden);
      assert.equal(nodes.get('#ear-monitor-background-blocked').textContent, `${language}:earMonitor.backgroundBlocked`);
      assert.equal(model.leadMs, 470);
    }
  }
});
