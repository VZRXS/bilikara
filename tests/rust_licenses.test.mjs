// The license texts of the crates belong to the lockfiles they were made from.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {check, chosen, output} from '../scripts/rust_licenses.mjs';

const read = file => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');

test('the packaged crate licenses fit the lockfiles', () => {
  check();
  const file = read(output), locked = new Set(['src-tauri', 'rust-runtime'].flatMap(crate =>
    [...read(`${crate}/Cargo.lock`).matchAll(/^name = "(.+)"\nversion = "(.+)"$/gm)].map(([, name, version]) => `${name} ${version}`)));
  const named = [...file.split('\n' + '='.repeat(80) + '\n')[0].matchAll(/^(\S+ \S+) \| (.*) \| /gm)].map(([, crate, license]) => ({crate, license}));
  assert.ok(named.length > 300);
  assert.deepEqual(named.filter(({crate, license}) => !locked.has(crate) || !license || license === 'null'), []);
  for (const crate of ['tauri', 'tokio', 'serde', 'rustls', 'objc2', 'webview2-com', 'jni']) assert.ok(named.some(item => item.crate.startsWith(`${crate} `)), crate);
  // Every crate stands above at least one text.
  const users = new Set([...file.matchAll(/\n={80}\n(.+)\n={80}\n/g)].flatMap(([, crates]) => crates.split(', ')));
  assert.deepEqual(named.filter(({crate}) => !users.has(crate)), []);
});

test('of a choice one license is enough, of a combination none is left out', () => {
  const files = ['LICENSE-APACHE', 'LICENSE-MIT', 'NOTICE'];
  assert.deepEqual(chosen('MIT OR Apache-2.0', files), ['LICENSE-MIT', 'NOTICE']);
  assert.deepEqual(chosen('MIT AND Apache-2.0', files), files);
  assert.deepEqual(chosen('Apache-2.0', files), files);
  assert.deepEqual(chosen('CC0-1.0 OR MIT-0', ['LICENSE-MIT-0', 'LICENSE-CC0']), ['LICENSE-MIT-0', 'LICENSE-CC0']);
});
