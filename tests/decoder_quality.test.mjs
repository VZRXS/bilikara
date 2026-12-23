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
