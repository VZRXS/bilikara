// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Loaded into each test file process by scripts/ci_tests.mjs (--import). A file
// process reports every test event to the runner on stdout as it happens, even
// while the runner buffers that file's output behind an earlier file. Counting
// the tests that start or finish lets the runner tell a slow file that is still
// progressing from one that has stopped. Ordinary output (console.log from a
// hook that never settles, for example) is not progress and is not counted.
// Only test file processes publish.
import {writeFileSync} from 'node:fs';
import path from 'node:path';
import v8 from 'node:v8';

const LIFECYCLE = new Set(['test:start', 'test:pass', 'test:fail']);

// Events are framed as the 2-byte V8 header, a 4-byte big-endian length and a
// complete V8 serialization of {type, data}. Returns how many complete frames
// in `chunk` (with any carried-over remainder) are test lifecycle events.
export function lifecycleCounter() {
  let pending = Buffer.alloc(0);
  return chunk => {
    if (typeof chunk === 'string') return 0;
    pending = Buffer.concat([pending, Buffer.from(chunk)]);
    let count = 0;
    while (pending.length >= 6) {
      const size = pending.readUInt32BE(2);
      if (pending[0] !== 0xff || pending.length < 6 + size) break;
      try {if (LIFECYCLE.has(v8.deserialize(pending.subarray(6, 6 + size))?.type)) count++;} catch {count++;}
      pending = pending.subarray(6 + size);
    }
    // Not this framing (another Node version): count the binary event write.
    if (pending.length && pending[0] !== 0xff) {pending = Buffer.alloc(0); count++;}
    return count;
  };
}

const directory = process.env.BILIKARA_CI_PROGRESS_DIR;
if (directory && process.env.NODE_TEST_CONTEXT && process.argv[1]) {
  let events = 0, published = -1;
  const count = lifecycleCounter();
  const write = process.stdout.write.bind(process.stdout);
  process.stdout.write = (chunk, ...rest) => {
    try {events += count(chunk);} catch {}
    return write(chunk, ...rest);
  };
  const record = path.join(directory, String(process.pid));
  const publish = () => {
    if (events === published) return;
    published = events;
    try {writeFileSync(record, JSON.stringify({file: process.argv[1], events}));} catch {}
  };
  publish();
  // A file blocked in synchronous work or waiting forever publishes nothing new.
  setInterval(publish, 1000).unref();
}
