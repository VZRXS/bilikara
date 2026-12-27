import assert from 'node:assert/strict';
import {readdirSync, readFileSync} from 'node:fs';
import test from 'node:test';
import {transform} from 'lightningcss';

function rules(source, classes) {
  const result = [];
  transform({filename: 'toast-ownership.css', code: Buffer.from(source), visitor: {Rule: {style(rule) {
    if (!rule.value.selectors.some(selector => selector.length === classes.length
      && selector.every((part, index) => part.type === 'class' && part.name === classes[index]))) return;
    assert.equal(rule.value.declarations.importantDeclarations.length, 0, 'base ownership cannot use !important');
    result.push(rule.value.declarations.declarations.map(declaration => declaration.property === 'unparsed'
      ? declaration.value.propertyId.property : declaration.property));
  }}}});
  return result;
}
const load = file => readFileSync(new URL('../static/' + file, import.meta.url), 'utf8');

test('toast base and error appearance have one shared owner; client variants own only their layer [P2-CSS]', () => {
  for (const file of ['styles.css', 'remote.css']) {
    assert.deepEqual(rules(load(file), ['app-toast']), [['z-index']], file);
    assert.deepEqual(rules(load(file), ['app-toast', 'is-error']), [], file);
  }
  const shared = load('ui-surfaces.css');
  const base = rules(shared, ['app-toast']);
  assert.equal(base.length, 1);
  for (const property of ['position', 'padding', 'border-radius', 'background', 'border', 'color', 'font-size', 'backdrop-filter'])
    assert.ok(base[0].includes(property), property);
  assert.ok(!base[0].includes('z-index'), 'Host/Remote stacking remains an explicit role variant');
  assert.deepEqual(rules(shared, ['app-toast', 'is-error']), [['color', 'border-color']]);
});

test('global fonts have one owner loaded by Host, Remote and audience [P2-CSS]', () => {
  for (const file of ['styles.css', 'remote.css', 'ui-surfaces.css']) {
    const names = [];
    transform({filename: file, code: Buffer.from(load(file)), visitor: {Declaration(declaration) {
      if (declaration.property === 'custom' && ['--font-sans', '--font-display'].includes(declaration.value.name))
        names.push(declaration.value.name);
    }}});
    assert.deepEqual(names, file === 'ui-surfaces.css' ? ['--font-sans', '--font-display'] : [], file);
  }
  for (const file of ['index.html', 'remote.html', 'controller.html'])
    assert.match(load(file), /href="\/ui-surfaces\.css"/, file);
});

// iOS 15-17 only know the prefixed property, and WebKit on macOS Sonoma ignores
// a custom property inside backdrop-filter (WebKit bug 297620). The two names
// are aliases in newer WebKit, so the literal has to come last.
test('every backdrop filter has a literal WebKit twin declared after it', () => {
  const token = load('ui-surfaces.css').match(/--modal-surface-blur:\s*([^;]+);/)[1].trim();
  const missing = [];
  let checked = 0;
  for (const file of readdirSync(new URL('../static/', import.meta.url))) {
    if (!file.endsWith('.css') || file.startsWith('webview')) continue;
    for (const [body] of load(file).replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/\{[^{}]*\}/g)) {
      const filters = [...body.matchAll(/(-webkit-)?backdrop-filter:\s*([^;}]+)/g)];
      const own = filters.findIndex(([, prefix]) => !prefix);
      if (own < 0) continue;
      checked++;
      const expected = filters[own][2].trim().replaceAll('var(--modal-surface-blur)', token);
      const twin = filters.findIndex(([, prefix]) => prefix);
      const last = filters.at(-1);
      // A page veil may name its token in both, as long as the token means no blur (below).
      if (twin < 0 || filters[twin][2].trim() !== expected || /var\(--(?!modal-backdrop-blur\))/.test(filters[twin][2]) || (last[2] !== filters[own][2] && !last[1]))
        missing.push(`${file}: ${filters.map(([text]) => text).join('; ')}`);
    }
  }
  assert.ok(checked > 30, String(checked));
  assert.deepEqual(missing, []);
  const veils = readdirSync(new URL('../static/', import.meta.url)).filter(file => file.endsWith('.css'))
    .flatMap(file => [...load(file).matchAll(/--modal-backdrop-blur:\s*([^;]+);/g)].map(match => match[1].trim()));
  assert.ok(veils.length >= 3);
  assert.deepEqual([...new Set(veils)], ['0px'], 'a page veil that blurs needs a literal twin');
});
