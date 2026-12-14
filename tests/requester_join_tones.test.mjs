// Requester tones follow session members in join order (the Host's stable
// join_order per member ID), cycle after eight, survive renames and roster
// reordering, and fall back to the recorded label outside the roster. The
// resolver is shared by the Host, the LAN Remote and the public Remote.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import vm from 'node:vm';
import {fileURLToPath} from 'node:url';
import {publicRemoteProjectionSource} from './frontend_contract_support.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const source = readFileSync(path.join(root, 'static/media-list.js'), 'utf8');
const surfaces = readFileSync(path.join(root, 'static/ui-surfaces.css'), 'utf8');

function load() {
  const toned = new Set();
  const node = () => {
    const dataset = new Proxy({}, {
      set(target, key, value) { target[key] = value; if (key === 'requesterTone') toned.add(element); return true; },
      deleteProperty(target, key) { delete target[key]; if (key === 'requesterTone') toned.delete(element); return true; },
    });
    const element = {dataset, classList: {toggle() {}}, replaceChildren() {}, removeAttribute() {}, title: ''};
    return element;
  };
  const listener = {addEventListener() {}};
  const document = {
    ...listener,
    documentElement: {dataset: {}},
    getElementById: () => null,
    createElement: () => ({className: '', textContent: ''}),
    querySelectorAll: selector => selector === '[data-requester-tone]' ? [...toned] : [],
  };
  const window = {...listener, dispatchEvent() {}};
  const context = vm.createContext({document, window, localStorage: {getItem: () => null, setItem() {}}, Event: class {}});
  vm.runInContext(source, context);
  return {api: window.BilikaraMediaList, node};
}

const hash = name => {
  let value = 0;
  for (const char of name.normalize('NFC')) value = (value * 31 + char.codePointAt(0)) % 2147483647;
  return String(value % 8);
};
const member = (id, name, join_order) => ({id, name, join_order});

test('members take distinct tones in join order and cycle after eight', () => {
  const {api} = load();
  const roster = Array.from({length: 10}, (_, index) => member(`id-${index}`, `singer ${index}`, index));
  api.setMembers(roster);
  const tones = roster.map(entry => api.toneFor(entry.name, entry.id));
  // The exact distinct-first sequence, then the cycle for the ninth and tenth.
  assert.deepEqual(tones, ['0', '5', '2', '3', '6', '4', '1', '7', '0', '5']);
  assert.equal(new Set(tones.slice(0, 8)).size, 8, 'the first eight members never share a tone');
  assert.deepEqual(tones.slice(8), tones.slice(0, 2), 'the ninth member starts the sequence again');
  // Hues come from the shared palette; neighbours in join order stay apart.
  const hue = tone => Number(surfaces.match(new RegExp(`\\[data-requester-tone="${tone}"\\] \\{ --requester-hue: (\\d+); \\}`))[1]);
  const apart = (a, b) => { const d = Math.abs(hue(a) - hue(b)) % 360; return Math.min(d, 360 - d); };
  for (let index = 0; index < 8; index++) {
    assert.ok(apart(tones[index], tones[(index + 1) % 8]) >= 60, `members ${index} and ${index + 1} are distinct`);
  }
  assert.ok(apart(tones[0], tones[1]) >= 150, 'the first two members differ most');
});

test('a member keeps the tone across renames and roster reordering', () => {
  const {api} = load();
  api.setMembers([member('a', '小夏', 0), member('b', '北岛', 1), member('c', 'VZRXS', 2)]);
  const before = ['a', 'b', 'c'].map(id => api.toneFor('', id));
  // Renamed and dragged to the front: the ID and join order are unchanged.
  api.setMembers([member('c', 'kevin', 2), member('a', '小夏', 0), member('b', '北岛二号', 1)]);
  assert.deepEqual(['a', 'b', 'c'].map(id => api.toneFor('', id)), before);
  // Queue items still labelled with the old name follow their member's ID.
  assert.equal(api.toneFor('VZRXS', 'c'), before[2]);
});

test('records without a member ID match current names; others keep their label hash', () => {
  const {api} = load();
  api.setMembers([member('a', '小夏', 0), member('b', '北岛', 1)]);
  // History and legacy records carry only the request-time label.
  assert.equal(api.toneFor('小夏'), api.toneFor('', 'a'));
  assert.equal(api.toneFor(' 小夏 '), api.toneFor('', 'a'), 'labels are trimmed like roster names');
  assert.equal(api.toneFor('路人'), hash('路人'), 'requesters outside the roster keep their label tone');
  // A removed member's queue item does not borrow a later namesake's tone.
  api.setMembers([member('b', '北岛', 1), member('d', '小夏', 2)]);
  assert.equal(api.toneFor('小夏', 'a'), hash('小夏'));
  assert.equal(api.toneFor('小夏', 'd'), api.toneFor('', 'd'));
  // The Host sends null for an item whose member has left: never a namesake's tone.
  assert.equal(api.toneFor('小夏', null), hash('小夏'));
  assert.notEqual(api.toneFor('小夏'), api.toneFor('小夏', null), 'only an omitted ID matches by name');
  // Snapshots from a Host without join order keep the label tones.
  api.setMembers([{id: 'b', name: '北岛'}]);
  assert.equal(api.toneFor('北岛', 'b'), hash('北岛'));
});

test('a roster change re-tones rendered requester nodes in place', () => {
  const {api, node} = load();
  api.setMembers([member('a', '小夏', 0), member('b', '北岛', 1)]);
  const pill = node(), tag = node(), history = node();
  api.renderRequester(pill, '北岛', () => '￼', 'b');
  api.applyNameTone(tag, '北岛', 'b');
  api.applyNameTone(history, '北岛');
  const departed = node();
  api.renderRequester(departed, '北岛', () => '￼', null);
  const tone = pill.dataset.requesterTone;
  assert.equal(tone, api.toneFor('', 'b'));
  assert.deepEqual([tag.dataset.requesterTone, history.dataset.requesterTone], [tone, tone]);
  // A Host that restored an older roster reassigns join order; every node follows.
  api.setMembers([member('a', '小夏', 1), member('b', '北岛', 0)]);
  const next = api.toneFor('', 'b');
  assert.notEqual(next, tone);
  assert.deepEqual([pill, tag, history].map(item => item.dataset.requesterTone), [next, next, next]);
  assert.equal(departed.dataset.requesterTone, hash('北岛'), 'a departed owner keeps the label tone after re-toning');
  // Clearing a label removes its tone.
  api.applyNameTone(tag, '');
  assert.equal(tag.dataset.requesterTone, undefined);
});

test('the public Remote projection keeps join order and requester IDs for the same tones', () => {
  const client = readFileSync(path.join(root, 'static/remote-transport-client.js'), 'utf8');
  const scope = vm.createContext({window: {}, state: {}, identitySessionId: () => '', t: key => key});
  vm.runInContext(publicRemoteProjectionSource(client), scope);
  const wire = {
    session_users: ['北岛', '小夏'],
    session_user_entries: [member('b', '北岛', 1), member('a', '小夏', 0)],
    current_item: {id: 'now', requester_name: '小夏', requester_user_id: 'a'},
    playlist: [{id: 'q1', requester_name: '北岛', requester_user_id: 'b'}, {id: 'q2', requester_name: '路人', requester_user_id: null}],
  };
  const local = scope.localState(wire);
  assert.deepEqual(JSON.parse(JSON.stringify(local.session_user_entries)), wire.session_user_entries);
  assert.equal(local.current_item.requester_user_id, 'a');
  assert.deepEqual(local.playlist.map(item => item.requester_user_id), ['b', null]);
  // The LAN Remote and the Host read the same fields, so all three agree.
  const {api} = load();
  api.setMembers(local.session_user_entries);
  assert.equal(api.toneFor(local.current_item.requester_name, local.current_item.requester_user_id), api.toneFor('小夏'));
  assert.equal(api.toneFor('', 'a'), '0', 'the first member to join takes the first tone');
  assert.equal(api.toneFor(local.playlist[1].requester_name, local.playlist[1].requester_user_id), hash('路人'));
});
