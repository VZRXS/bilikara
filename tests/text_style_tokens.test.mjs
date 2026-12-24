// Text styles are named once, in ui-surfaces.css. A size of the table written as
// a number elsewhere would not follow a change of its style.
import assert from 'node:assert/strict';
import {readFileSync, readdirSync} from 'node:fs';
import test from 'node:test';

const sheet = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, text => text.replace(/[^\n]/g, ' '));
// Pages without the shared sheet, and posters with their own scale.
const OWN = ['android-alpha.css', 'display-identifier.css', 'play-stats.css'];
const owner = sheet('ui-surfaces.css');
const styles = new Map([...owner.matchAll(/^\s*--text-([a-z-]+?)(-line)?: (\d+)px;/gm)].map(([, name, line, value]) => [name + (line ?? ''), Number(value)]));

test('every text style has a size and a line height in whole pixels', () => {
  const names = [...styles.keys()].filter(name => !name.endsWith('-line'));
  assert.deepEqual(names.map(name => [name, styles.get(name), styles.get(`${name}-line`)]), [
    ['caption', 12, 16], ['help', 14, 20], ['passage', 14, 22], ['body', 16, 24], ['title', 18, 24], ['song', 20, 28],
    ['section', 22, 28], ['page', 24, 32], ['page-phone', 28, 34], ['card-title', 14, 16], ['list-title', 16, 20]]);
  assert.equal(styles.size, names.length * 2);
});

test('sheets name the text styles instead of repeating their numbers', () => {
  const pairs = new Set([...styles].filter(([name]) => !name.endsWith('-line')).map(([name, size]) => `${size}px/${styles.get(`${name}-line`)}px`));
  const numbers = [], unknown = [];
  for (const name of readdirSync(new URL('../static/', import.meta.url)).filter(name => name.endsWith('.css') && !OWN.includes(name))) {
    const css = sheet(name);
    for (const [, used] of css.matchAll(/var\(--text-([a-z-]+)/g)) if (!styles.has(used) && !used.startsWith('marquee-')) unknown.push(`${name}: --text-${used}`);
    for (const rule of css.matchAll(/([^{};]*)\{([^{}]*)\}/g)) {
      const value = property => rule[2].match(new RegExp(`(?:^|[;\\s])${property}\\s*:\\s*([^;]+?)\\s*(?:;|$)`))?.[1];
      const size = value('font-size'), line = value('line-height');
      // A size alone, or in a control that centers its one line.
      if (pairs.has(`${size}/${line}`) || line === undefined && ['12px', '14px', '16px'].includes(size)) numbers.push(`${name}: ${rule[1].trim().split('\n').at(-1)} ${size}/${line ?? '-'}`);
    }
  }
  assert.deepEqual(unknown, []);
  assert.deepEqual(numbers, [], 'use var(--text-…) of ui-surfaces.css');
});
