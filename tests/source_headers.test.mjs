// Every own source file names the project and its license at its head, so that a single
// file still says it to whoever copies, translates or ports it. Code of others keeps
// its own notice and is listed here.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const lines = ['SPDX-License-Identifier: Apache-2.0', 'Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)',
  'Copied, translated or ported code keeps this notice and NOTICE.'];
const source = /\/.*\.(?:rs|js|mjs|c|h|m|cpp|kt|kts|java|swift|py|sh|ps1|css|html)$/;
const without = [
  /^(?:deprecated|tests|research|third_party)\//, // frozen, not shipped, or licenses
  /^static\/compat83\//, // generated from the sheets beside it
  /(?:^|\/)vendor\//, /^media-libav\/signalsmith\//, /^static\/(?:jungle|qrcode-generator|zxing-reader|qr-decoder)\.js$/,
  /^src-tauri\/gen\/android\/(?:buildSrc\/|(?:app\/)?(?:build|settings)\.gradle)/, // from Tauri's template
];

test('every own source file begins with the license of the project', () => {
  const files = execFileSync('git', ['ls-files', '-z'], {cwd: root, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024}).split('\0')
    .filter(file => source.test(file) && !without.some(rule => rule.test(file)));
  assert.ok(files.length > 800, `${files.length} files`);
  const missing = files.filter(file => {
    const head = readFileSync(path.join(root, file), 'utf8').slice(0, 400).split(/\r?\n/).slice(0, 5).join('\n');
    return !lines.every(line => head.includes(line));
  });
  assert.deepEqual(missing, [], 'put the three lines of any other file there at the head, or name the origin of the code above');
});
