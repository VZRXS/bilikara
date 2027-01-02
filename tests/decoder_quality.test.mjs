import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import vm from 'node:vm';

const app = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
const rust = readFileSync(new URL('../rust/src/quality_policy.rs', import.meta.url), 'utf8');
const between = (start, end) => app.slice(app.indexOf(start), app.indexOf(end));

function page(supported) {
  const context = vm.createContext({window: {navigator: {}}, document: {createElement: () => ({canPlayType: codec => supported(codec) ? 'probably' : ''})}});
  vm.runInContext(between('const hevcCanPlayTypes', 'async function reportMediaCapabilities') + ';globalThis.levels = avcPlaybackLevels;', context);
  return context;
}

test('each H.264 level allows the best listed quality that it covers', () => {
  const listed = rust.slice(rust.indexOf('const ACTIVE_QUALITIES')).split('];')[0].match(/VideoQuality::(\w+)/g).slice(0).map(name => name.split('::')[1]);
  assert.deepEqual(listed.filter(name => name.startsWith('Q')), ['Q1080HighFrameRate', 'Q1080', 'Q720', 'Q480', 'Q360']);
  // Macroblocks of a picture and per second, Table A-1.
  const limits = {'5.2': [36864, 2073600], '5.1': [36864, 983040], '5.0': [22080, 589824], '4.2': [8704, 522240], '4.1': [8192, 245760],
    '4.0': [8192, 245760], '3.2': [5120, 216000], '3.1': [3600, 108000], '3.0': [1620, 40500], '2.1': [792, 19800]};
  const needs = [[8160, 60], [8160, 30], [3600, 30], [1620, 25], [792, 25]];
  for (const {name, maxAvcQualityIndex} of page(() => true).levels) {
    const [blocks, rate] = limits[name.split('@L')[1]];
    assert.equal(maxAvcQualityIndex, needs.findIndex(([size, fps]) => size <= blocks && size * fps <= rate), name);
  }
  assert.equal(page(codec => codec.includes('1F"')).detectMediaCapabilities().max_avc_quality_index, 2);
  assert.equal(page(() => false).detectMediaCapabilities().max_avc_quality_index, 0, 'a page that answers nothing keeps every quality');
});

test('the pictures of local videos are reported only once a source of local videos was added', async () => {
  const hevc = codec => codec.includes('avc1') || codec.includes('hev1.1');
  const make = supported => {
    const context = page(supported), sent = [];
    Object.assign(context, {engine: 'legacy', local: true, state: {data: {capabilities: {}}}, phoneHost: () => false,
      apiPost: async (path, body) => { sent.push([path, JSON.parse(JSON.stringify(body))]); }});
    vm.runInContext(`function localVideoAvailable() { return local; } function selectedMediaEngine() { return engine; }
      ${between('async function reportMediaCapabilities', 'async function fetchState(')}`, context);
    return {context, sent, report: async change => { Object.assign(context, change); await context.reportMediaCapabilities(); return sent.at(-1)[1]; }};
  };
  const added = {state: {data: {capabilities: {local_video_sources: true}}}};
  const {context, sent, report} = make(hevc);
  assert.deepEqual(await report(), JSON.parse(JSON.stringify(context.detectMediaCapabilities())), 'without a source the report is as before');
  assert.equal('unplayable_pictures' in sent[0][1], false);
  await report();
  assert.equal(sent.length, 1);
  assert.notEqual(context.state.localPictureReportKey, (context.state.data.capabilities.local_video_sources = true, context.localPictureReportKey()), 'the first source asks for a new report');
  assert.deepEqual((await report()).unplayable_pictures, ['hevc_10', 'av1', 'av1_10'], 'one spelling is enough');
  assert.equal(context.state.localPictureReportKey, context.localPictureReportKey());
  assert.deepEqual((await report({engine: 'ios'})).unplayable_pictures, [], 'a native engine does not say what it decodes');
  assert.deepEqual((await make(() => false).report(added)).unplayable_pictures, [], 'a page that answers nothing rules out nothing');
  assert.equal('unplayable_pictures' in await make(hevc).report({...added, local: false}), false, 'nor without the capability');
  // A refused report is noted, so that not every poll sends it again.
  const refused = make(hevc); refused.context.apiPost = async () => { throw new Error('player_not_owner'); };
  await assert.rejects(refused.report(added));
  assert.equal(refused.context.state.localPictureReportKey, 'legacy');
  // The names are those of the Host.
  const domain = readFileSync(new URL('../rust/src/local_video.rs', import.meta.url), 'utf8');
  const names = [...domain.slice(domain.indexOf('Self::Avc10 => "')).split('\n    }')[0].matchAll(/"([a-z0-9_]+)"/g)].map(([, name]) => name);
  assert.deepEqual(vm.runInContext('Object.keys(localPictureTypes)', context).join(), names.join());
});

test('a phone lowers the quality only for a size and rate its decoder refuses or stutters on', async () => {
  const {limitQualityToDecoder} = page(() => true);
  const run = async (answers, start = 0) => (await limitQualityToDecoder({max_avc_quality_index: start},
    answers && {decodingInfo: async ({video}) => { const value = answers[`${video.height}p${video.framerate}`]; if (value instanceof Error) throw value; return value; }})).max_avc_quality_index;
  const yes = {supported: true, smooth: true}, no = {supported: false}, slow = {supported: true, smooth: false};
  assert.equal(await run({'1080p60': yes, '1080p30': yes}), 0);
  assert.equal(await run({'1080p60': slow, '1080p30': yes}), 1);
  assert.equal(await run({'1080p60': no, '1080p30': slow}), 2);
  assert.equal(await run({'1080p60': no, '1080p30': no}, 3), 3, 'never raised above the level');
  assert.equal(await run({'1080p60': new Error('not known'), '1080p30': no}), 0, 'no answer is no limit');
  assert.equal(await run(undefined), 0);
});
