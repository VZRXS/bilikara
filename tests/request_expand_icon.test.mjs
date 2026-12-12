import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8');

test('request expand is a developer-only icon with the existing localized accessible name and dialog contract', () => {
  const html = read('index.html');
  const actions = html.match(/<div class="request-workspace-actions developer-only">([\s\S]*?)<\/div>/)[1];
  const button = actions.match(/<button[^>]*id="request-workspace-expand"[\s\S]*?<\/button>/)[0];
  assert.match(button, /class="toolbar-button"/);
  assert.match(button, /aria-haspopup="dialog" aria-controls="request-workspace-modal"/);
  assert.match(button, /aria-label="放大" title="放大"/);
  assert.match(button, /data-i18n-aria-label="request.expand" data-i18n-title="request.expand"/);
  assert.doesNotMatch(button, /\bdata-i18n=/, 'localization must not replace the SVG with text');
  assert.equal(button.replace(/<[^>]+>/g, '').trim(), '');
  assert.match(button, /<svg class="fullscreen-enter-icon"[^>]*aria-hidden="true" focusable="false">/);
  const player = html.match(/<svg class="fullscreen-enter-icon"[\s\S]*?<\/svg>/)[0];
  assert.equal(button.match(/<path[^>]+>/)[0], player.match(/<path[^>]+>/)[0]);
  const languages = JSON.parse(read('i18n.json')).languages;
  assert.equal(languages.zh['request.expand'], '放大');
  for (const language of ['zh', 'en', 'ja']) assert.ok(languages[language]['request.expand']);
  const css = read('styles.css');
  assert.match(css, /\.developer-only\s*{\s*display: none;/);
  assert.match(css, /\.developer-mode \.developer-only\s*{\s*display: block;/);
  const geometry = read('ui-surfaces.css').match(/#request-workspace-expand\s*{([^}]+)}/)[1];
  for (const property of ['width', 'min-width', 'max-width', 'height']) assert.ok(geometry.includes(`${property}: var(--host-control-height, 44px);`));
  assert.match(geometry, /align-items: center;/);
  assert.match(geometry, /justify-content: center;/);
  assert.match(geometry, /padding: 0;/);
});
