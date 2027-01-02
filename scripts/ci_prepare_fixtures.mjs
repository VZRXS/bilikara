// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import * as fixtures from '../tests/native_runtime_artifacts.mjs';

export function fixtureBuilders(suite, files = []) {
  if (suite === 'libav') return [fixtures.buildMediaTests];
  if (suite === 'companion') return [fixtures.buildNativeHostTests, fixtures.buildNativeAlpha];
  if (suite === 'business') return [
    fixtures.buildPortableLoudnessAlpha, fixtures.buildNativeAlpha, fixtures.buildNativeHost,
    fixtures.buildCatalogMaintenance, fixtures.buildNativeHostHttp, fixtures.buildNativeImages,
    fixtures.buildDesktopLoginTests, fixtures.buildPlaylistStressTests, fixtures.buildMediaDriver,
    fixtures.buildValidateAnnouncements,
  ];
  assert.equal(suite, 'shared');
  assert.ok(files.length > 0, 'Missing shared shard files');
  const portable = files.includes('tests/portable_loudness.test.mjs');
  const builders = [];
  // Mirror the portable test's feature switch before either executable is used.
  if (portable) builders.push(fixtures.buildPortableLoudnessAlpha);
  builders.push(fixtures.buildNativeAlpha);
  if (portable) builders.push(fixtures.buildPortableLoudnessTests);
  builders.push(fixtures.buildNativeHost);
  if (['native_host_local_cache', 'local_video_next_press_browser'].some(name => files.includes(`tests/${name}.test.mjs`))) builders.push(fixtures.buildNativeHostTests);
  if (files.includes('tests/app_update_startup_browser.test.mjs')) builders.push(fixtures.buildUpdatePreferences);
  return builders;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const suite = process.argv[2];
  const files = suite === 'shared' ? readFileSync(0, 'utf8').trim().split(/\r?\n/).filter(Boolean) : [];
  const entries = [];
  for (const builder of fixtureBuilders(suite, files)) {
    const entry = await builder.prepare();
    console.log(`Prepared ${entry[0]}`);
    entries.push(entry);
    if (builder === fixtures.buildValidateAnnouncements) {
      appendFileSync(process.env.GITHUB_ENV, `BILIKARA_CI_VALIDATE_ANNOUNCEMENTS=${entry[1]}\n`, 'utf8');
    }
  }
  const directory = mkdtempSync(path.join(process.env.RUNNER_TEMP, 'runtime-fixtures-'));
  const manifest = path.join(directory, 'fixtures.json');
  writeFileSync(manifest, JSON.stringify(Object.fromEntries(entries)), 'utf8');
  appendFileSync(process.env.GITHUB_ENV, `BILIKARA_CI_RUNTIME_FIXTURES=${manifest}\n`, 'utf8');
}
