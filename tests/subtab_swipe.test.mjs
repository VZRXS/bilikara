import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';
const {flatten,neighbor,descendant,intent,completed}=createRequire(import.meta.url)('../static/subtab-swipe.js');

test('recursive sub-tab leaves stay in their own scope at arbitrary depth',()=>{
  const tree=[{id:'request',children:[{id:'quick'},{id:'search',children:[{id:'shared'},{id:'local'}]},
    {id:'deep',children:[{id:'nested',children:[{id:'leaf'}]},{id:'disabled',disabled:true}]},
    {id:'hidden',hidden:true,children:[{id:'leaf'}]},{id:'random'}]}];
  assert.deepEqual(flatten(tree).map(n=>n.key),['request.quick','request.search.shared','request.search.local','request.deep.nested.leaf','request.random']);
  assert.equal(neighbor(tree,'request.search.local',1).key,'request.deep.nested.leaf');
  assert.equal(neighbor(tree,'request.deep.nested.leaf',-1).key,'request.search.local');
  assert.equal(neighbor(tree,'request.random',1),null);
  assert.equal(neighbor(tree,'request.quick',-1),null);
  assert.equal(neighbor(tree,'queue.history',1),null);
  assert.equal(descendant(tree,'request.search','request.search.local').key,'request.search.local','Direct parent taps may remember a child');
  assert.equal(neighbor(tree,'request.quick',1).key,'request.search.shared','Swipes cannot skip to a remembered nonadjacent child');
  tree[0].children[1].children[0].disabled=true;
  assert.equal(neighbor(tree,'request.quick',1).key,'request.search.local');
  assert.equal(descendant(tree,'request.search','request.search.shared').key,'request.search.local');
  assert.deepEqual(flatten([{id:'empty',children:[]}]),[]);
  assert.equal(neighbor([{id:'only'}],'only',1),null);
});
test('axis ownership and calibrated distance/flick decisions reject vertical and undecided motion',()=>{
  assert.equal(intent(13,6),'x');assert.equal(intent(12,10),'');assert.equal(intent(8,12),'y');
  assert.equal(intent(80,20,'y'),'y');assert.equal(intent(3,30,'x'),'x');
  assert.equal(completed(70,300,500,'x'),true);assert.equal(completed(70,800,500,'x'),false);
  assert.equal(completed(96,800,500,'x'),true);assert.equal(completed(-40,800,60,'x'),true);
  assert.equal(completed(31,800,10,'x'),false);assert.equal(completed(120,800,50,'y'),false);
  assert.equal(completed(120,800,50,''),false);
  // A tap that slips is no swipe: a control needs a longer and straighter way.
  assert.equal(intent(17,0,'',true),'');assert.equal(intent(18,9,'',true),'x');assert.equal(intent(30,20,'',true),'');
  assert.equal(completed(40,800,60,'x',true),false);assert.equal(completed(50,800,60,'x',true),true);
});

// Exercise the shipped event binding without a browser. This small DOM fixture
// supplies ancestry and event delivery, not gesture policy or rendered geometry.
function gestureFixture(family, followed = true) {
  class Surface {
    listeners = new Map();
    addEventListener(type, handler) { this.listeners.set(type, [...(this.listeners.get(type) || []), handler]); }
    removeEventListener(type, handler) { this.listeners.set(type, (this.listeners.get(type) || []).filter(fn => fn !== handler)); }
    emit(type, fields = {}) {
      const event = {defaultPrevented: false, ...fields,
        preventDefault() { this.defaultPrevented = true; },
        stopImmediatePropagation() { this.stopped = true; }};
      for (const handler of this.listeners.get(type) || []) { handler(event); if (event.stopped) break; }
      return event;
    }
  }
  class Element extends Surface {
    constructor(selectors = [], parentElement = null) {
      super(); Object.assign(this, {selectors, parentElement, style: {transform: ''}, clientWidth: 300, scrollWidth: 300});
    }
    closest(query) {
      for (let node = this; node; node = node.parentElement)
        if (query.split(',').some(selector => node.selectors.includes(selector.trim()))) return node;
      return null;
    }
    contains(target) { for (let node = target; node; node = node.parentElement) if (node === this) return true; return false; }
    matches(selector) { return this.selectors.includes(selector); }
    querySelectorAll() { return this.cards ?? []; }
    getClientRects() { return [{}]; }
    // Points are at clientY 100; result grids extend below it unless a case
    // gives them an earlier bottom (a partly filled page).
    getBoundingClientRect() { return {left: 0, top: 0, width: 300, height: 600, bottom: this.bottom ?? 1000}; }
    animate(frames) {
      animations.push([this.twin ? 'picture' : this === panel ? 'page' : this === beside ? 'neighbor' : 'other', frames?.map(frame => frame.transform).join(' > ')]);
      return {cancel() {}, finished: new Promise(resolve => { landed.push(resolve); })};
    }
    nodeType = 1; tagName = 'DIV'; childNodes = []; attributes = {}; dataset = {};
    classList = {contains: () => false};
    cloneNode() { const node = new Element(this.selectors); node.twin = true; return node; }
    append(node) { pictures.add(node); }
    remove() { pictures.delete(this); }
    removeAttribute(name) { delete this.attributes[name]; }
    setAttribute(name, value) { this.attributes[name] = value; }
  }
  const animations = [], pictures = new Set(), landed = [];
  const root = new Element(), panel = new Element([], root), beside = new Element([], root), fixed = new Element([], root);
  const nestedFixed = new Element([], panel), content = new Element([], panel);
  const window = new Surface(), document = new Surface();
  if (family === 'touch') window.ontouchstart = null;
  window.matchMedia = () => ({matches: false});
  Object.assign(document, {body: root, hidden: false, createComment: () => ({nodeType: 8}), querySelector: () => null, querySelectorAll: () => []});
  const clock = {now: 1000};
  let key = 'request.quick', motions = 0, releases = 0, remembered = '';
  window.BilikaraTabMotion = {remember() { remembered = key; }, enter: node => node.animate(), visibleRows: () => new Set(), level() {},
    follow: () => ({move(share) { block.push(share); }, end(arrived) { block.push(arrived); }})};
  const block = [];
  vm.runInNewContext(readFileSync(new URL('../static/subtab-swipe.js', import.meta.url), 'utf8'), {
    window, document, Element, innerWidth: 800, performance: {now: () => clock.now},
    MutationObserver: class { observe() {} disconnect() {} },
    getComputedStyle: node => ({overflowX: node.overflowX || 'visible'}),
  });
  const binding = window.BilikaraSubTabSwipe.bind(root, {
    scope: () => 'request', tree: () => [{id: 'request', children: [{id: 'quick'}, {id: 'search'}]}],
    current: () => key, commit: path => { key = path.join('.'); }, panel: () => panel,
    fixedZones: () => [fixed, nestedFixed],
    stage: () => followed ? {from: panel, to: beside, tabs: [], open() { motions++; return () => { releases++; }; }} : null,
  });
  const point = (target, x) => ({identifier: 1, target, clientX: x, clientY: 100});
  const start = (target, timeStamp) => family === 'touch'
    ? root.emit('touchstart', {target, timeStamp, touches: [point(target, 200)]})
    : root.emit('pointerdown', {target, timeStamp, pointerId: 1, pointerType: 'pen', isPrimary: true, button: 0, ...point(target, 200)});
  const move = (target, x = 80, timeStamp) => family === 'touch'
    ? root.emit('touchmove', {target, timeStamp, touches: [point(target, x)]})
    : window.emit('pointermove', {target, timeStamp, pointerId: 1, ...point(target, x)});
  const finish = timeStamp => family === 'touch' ? root.emit('touchend', {timeStamp}) : window.emit('pointerup', {timeStamp, pointerId: 1});
  const cancel = () => family === 'touch' ? root.emit('touchcancel') : window.emit('pointercancel', {pointerId: 1});
  const snapshot = () => ({key, transform: panel.style.transform || '', motions, releases, animations: animations.length, pictures: pictures.size});
  return {root, panel, fixed, nestedFixed, content, window, document, binding, clock, start, move, finish, cancel, snapshot, remembered: () => remembered, animations, block,
    settle: async () => { for (const done of landed.splice(0)) done(); await new Promise(setImmediate); },
    child: (selectors, parent = panel) => new Element(selectors, parent)};
}

for (const family of ['touch', 'pointer']) {
  test(`${family}: fixed chrome, controls, pagers and outside-panel space never create a candidate or click guard`, () => {
    const origins = [
      ['navigation bar', f => f.fixed], ['segmented navigation gap', f => f.nestedFixed],
      ['fixed text', f => f.child([], f.fixed)], ['fixed Back', f => f.child(['button'], f.fixed)], ['title button', f => f.child(['button'], f.nestedFixed)],
      ['fixed tab', f => f.child(['[role="tab"]'], f.nestedFixed)],
      ...['input[type="range"]', 'input[type="checkbox"]', 'input[type="radio"]', 'summary', 'audio', 'video',
        '[role="tablist"]', '[role="slider"]', '[contenteditable="true"]', '[draggable="true"]',
        '.result-pager', '.source-frame-footer'].map(selector => [selector, f => f.child([], f.child([selector]))]),
      ['overflow strip', f => { const node = f.child([]); node.scrollWidth = 600; node.overflowX = 'auto'; return f.child([], node); }],
      ['outside active content', f => f.child([], f.root)],
    ];
    for (const [label, origin] of origins) {
      const f = gestureFixture(family), target = origin(f), before = f.snapshot();
      f.start(target);
      assert.equal(f.move(f.content).defaultPrevented, false, label + ': preserve the original owner across regions');
      assert.deepEqual(f.snapshot(), before, label + ': no preview, motion setup or animation during move');
      f.finish();
      assert.deepEqual(f.snapshot(), before, label + ': no route or residual motion after end');
      assert.equal(f.root.emit('click', {target, detail: 1}).defaultPrevented, false, label + ': clicks remain available');
      f.binding.destroy();
    }
  });
  test(`${family}: cards on the page keep the tab from every free place, a page without cards changes it`, () => {
    for (const [label, origin] of [['cards', f => f.child(['.result-page-viewport'])], ['title', f => f.content]]) {
      const shown = gestureFixture(family), before = shown.snapshot(), target = origin(shown);
      shown.panel.cards = [shown.child(['.result-page-viewport'])];
      shown.start(target);
      assert.equal(shown.move(shown.content).defaultPrevented, false, label);
      shown.finish();
      assert.deepEqual(shown.snapshot(), before, label + ': the page of cards turns, not the tab');
      shown.binding.destroy();
      const empty = gestureFixture(family), place = origin(empty);
      empty.start(place);
      assert.equal(empty.move(empty.content).defaultPrevented, true, label);
      empty.finish();
      assert.equal(empty.snapshot().key, 'request.search', label + ': nothing to turn');
      empty.binding.destroy();
    }
    const hidden = gestureFixture(family), viewport = hidden.child(['.result-page-viewport']);
    viewport.getClientRects = () => [];
    hidden.panel.cards = [viewport];
    hidden.start(hidden.content); hidden.move(hidden.content); hidden.finish();
    assert.equal(hidden.snapshot().key, 'request.search', 'the cards of a hidden view do not count');
    hidden.binding.destroy();
  });
  test(`${family}: a content-origin drag keeps ownership when crossing fixed chrome and commits one adjacent leaf`, async () => {
    const f = gestureFixture(family);
    f.start(f.content);
    assert.equal(f.move(f.fixed).defaultPrevented, true);
    assert.deepEqual(f.snapshot(), {key: 'request.quick', transform: 'translateX(-120px)', motions: 1, releases: 0, animations: 0, pictures: 1}, 'the page follows, nothing is chosen');
    assert.deepEqual(f.block, [.4], 'the selected block has gone as far as the page');
    f.finish();
    assert.equal(f.snapshot().key, 'request.search', 'letting go chooses at once');
    assert.equal(f.snapshot().transform, '');
    assert.deepEqual(f.animations, [['picture', 'translateX(-120px) > translateX(-300px)'], ['neighbor', 'translateX(180px) > translateX(0px)']], 'both go on from where the finger left them');
    assert.deepEqual(f.block, [.4, true]);
    await f.settle();
    assert.deepEqual([f.snapshot().pictures, f.snapshot().releases], [0, 1], 'no picture is left');
    f.binding.destroy();
  });
  test(`${family}: the page goes back when the finger does, and only gives way where nothing follows`, async () => {
    const back = gestureFixture(family);
    back.start(back.content, 1000); back.move(back.content, 60, 1100); back.move(back.content, 110, 1130); back.finish(1140);
    assert.equal(back.snapshot().key, 'request.quick', 'a finger on its way back keeps the page');
    assert.deepEqual(back.animations.map(([node]) => node), ['page', 'picture']);
    assert.equal(back.block.at(-1), false);
    await back.settle();
    assert.deepEqual([back.snapshot().transform, back.snapshot().pictures, back.snapshot().releases], ['', 0, 1]);
    back.binding.destroy();
    const first = gestureFixture(family);
    first.start(first.content); first.move(first.content, 320);
    assert.deepEqual([first.snapshot().transform, first.snapshot().pictures], ['translateX(24px)', 0], 'nothing lies before the first page');
    first.binding.destroy();
    const again = gestureFixture(family);
    again.start(again.content); again.move(again.content); again.finish();
    again.start(again.content);
    assert.deepEqual([again.snapshot().pictures, again.snapshot().releases], [0, 1], 'a new touch ends the motion');
    again.binding.destroy();
  });
  test(`${family}: a leaf without a picture comes in from its side`, () => {
    const f = gestureFixture(family, false);
    f.start(f.content); f.move(f.content); f.finish();
    assert.equal(f.snapshot().key, 'request.search');
    assert.equal(f.remembered(), 'request.quick', 'the selected block slides from the tab that was chosen');
    assert.equal(f.snapshot().animations, 1);
    f.binding.destroy();
  });
  test(`${family}: a short swipe is as quick as the finger was, not as the page that handled it`, () => {
    for (const [label, moved, handled, expected] of [
      ['quick swipe on a busy page', 60, 600, 'request.search'],
      ['slow drag handled in one burst', 400, 5, 'request.quick'],
    ]) {
      const f = gestureFixture(family);
      f.start(f.content, 900); f.move(f.content, 160);
      f.clock.now += handled; f.finish(900 + moved);
      assert.equal(f.snapshot().key, expected, label);
      f.binding.destroy();
    }
  });
  test(`${family}: a control keeps its taps and gives the page its swipes`, async () => {
    for (const selector of ['button', 'input', 'select', 'textarea', 'label', 'a', '[role="button"]']) {
      for (const [label, x, key] of [['still', 200, 'quick'], ['slipped tap', 184, 'quick'], ['swipe', 80, 'search'], ['short drag', 150, 'quick']]) {
        const f = gestureFixture(family), node = f.child([selector]), swiped = x < 180;
        let taps = 0;
        f.root.addEventListener('click', () => { taps++; });
        f.start(node, 1000);
        if (x < 200) assert.equal(f.move(node, x, 1200).defaultPrevented, swiped, `${selector} ${label}`);
        f.finish(1300);
        assert.equal(f.snapshot().key, 'request.' + key, `${selector} ${label}`);
        await f.settle();
        f.root.emit('click', {target: f.child([], node), detail: 1});
        assert.equal(taps, swiped ? 0 : 1, `${selector} ${label}: ${swiped ? 'no press after a swipe' : 'the tap arrives'}`);
        f.binding.destroy();
      }
    }
    const typing = gestureFixture(family), field = typing.child(['input']);
    typing.document.activeElement = field;
    typing.start(field); typing.move(field); typing.finish();
    assert.equal(typing.snapshot().key, 'request.quick', 'where somebody types, the finger moves the cursor');
    typing.binding.destroy();
    const holding = gestureFixture(family), text = holding.child(['input']);
    holding.start(text, 1000); holding.move(text, 80, 1600); holding.finish(1700);
    assert.equal(holding.snapshot().key, 'request.quick', 'a finger that rested selects text');
    holding.binding.destroy();
  });
  test(`${family}: interrupted content gestures restore presentation without changing the route`, () => {
    const f = gestureFixture(family);
    f.start(f.content); f.move(f.content);
    f.window.emit('blur'); f.finish();
    assert.deepEqual(f.snapshot(), {key: 'request.quick', transform: '', motions: 1, releases: 1, animations: 0, pictures: 0});
    f.binding.destroy();
  });
  test(`${family}: content drags suppress the following click after navigation, below navigation distance and at a leaf boundary`, () => {
    for (const [label, x, expected] of [
      ['completed navigation', 80, 'request.search'],
      ['below navigation distance', 182, 'request.quick'],
      ['first leaf boundary', 320, 'request.quick'],
    ]) {
      const f = gestureFixture(family);
      let clicks = 0;
      f.root.addEventListener('click', () => { clicks++; });
      f.start(f.content);
      assert.equal(f.move(f.content, x).defaultPrevented, true, label + ': horizontal drag is owned');
      f.finish();
      assert.equal(f.snapshot().key, expected, label + ': correct route');
      const click = f.root.emit('click', {target: f.content, detail: 1});
      assert.equal(click.defaultPrevented, true, label + ': prevent the post-drag click');
      assert.equal(click.stopped, true, label + ': stop activation handlers');
      assert.equal(clicks, 0, label + ': original content action must not run');
      f.binding.destroy();
    }
  });
  test(`${family}: short content taps retain activation, including a new tap during a previous drag guard`, () => {
    for (const x of [null, 194]) {
      const f = gestureFixture(family);
      let clicks = 0;
      f.root.addEventListener('click', () => { clicks++; });
      f.start(f.content);
      if (x !== null) assert.equal(f.move(f.content, x).defaultPrevented, false, 'small tap jitter stays unclaimed');
      f.finish();
      assert.equal(f.snapshot().key, 'request.quick');
      assert.equal(f.snapshot().transform, '');
      assert.equal(f.root.emit('click', {target: f.content, detail: 1}).defaultPrevented, false);
      assert.equal(clicks, 1, 'short tap reaches its ordinary activation handler');
      f.binding.destroy();
    }
    const f = gestureFixture(family);
    f.start(f.content); f.move(f.content); f.finish();
    f.start(f.content); f.finish();
    assert.equal(f.root.emit('click', {target: f.content, detail: 1}).defaultPrevented, false,
      'a new stationary tap clears the previous drag guard immediately');
    f.binding.destroy();
  });
  test(`${family}: cancelling a content drag clears presentation and leaves no stale click guard`, () => {
    const f = gestureFixture(family);
    let clicks = 0;
    f.root.addEventListener('click', () => { clicks++; });
    f.start(f.content); f.move(f.content); f.cancel(); f.finish();
    assert.deepEqual(f.snapshot(), {key: 'request.quick', transform: '', motions: 1, releases: 1, animations: 0, pictures: 0});
    assert.equal(f.root.emit('click', {target: f.content, detail: 1}).defaultPrevented, false);
    assert.equal(clicks, 1, 'cancelled touch/pointer does not leave a stale activation guard');
    f.binding.destroy();
  });
}
