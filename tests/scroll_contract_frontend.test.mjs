import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const load = file => readFileSync(new URL('../static/' + file, import.meta.url), 'utf8');

function pagerLayoutHarness() {
  const frames = [], observers = [], observed = new Set(), classes = new Set(), properties = new Map();
  let classChanges = 0;
  const state = {overflowY: 'auto', visible: true, contentHeight: 108, insetHeightReduction: 0};
  const viewport = {clientWidth: 365, clientHeight: 100, scrollTop: 0,
    get scrollHeight() {
      const padding = properties.has('padding-right') ? parseFloat(properties.get('padding-right').value)
        : classes.has('has-scroll-inset') ? 4 : 0;
      const height = Math.max(this.clientHeight, state.contentHeight - (padding ? state.insetHeightReduction : 0));
      this.scrollTop = Math.min(this.scrollTop, height - this.clientHeight);
      return height;
    },
    style: {
      getPropertyValue: name => properties.get(name)?.value || '',
      getPropertyPriority: name => properties.get(name)?.priority || '',
      setProperty(name, value, priority = '') { properties.set(name, {value, priority}); },
      removeProperty(name) { properties.delete(name); },
    },
    classList: {
      contains: name => classes.has(name),
      toggle(name, enabled) {
        if (classes.has(name) !== enabled) classChanges++;
        enabled ? classes.add(name) : classes.delete(name);
      },
    }};
  const pager = {getClientRects: () => state.visible ? [{}] : []}, container = {};
  const context = vm.createContext({viewport, pager, container, document: {},
    getComputedStyle: () => ({overflowY: state.overflowY}),
    requestAnimationFrame(callback) { frames.push(callback); return frames.length; },
    ResizeObserver: class {
      constructor(callback) { this.callback = callback; observers.push(this); }
      observe(element) { observed.add(element); }
    }});
  const source = load('result-pagination.js');
  const start = source.indexOf('    function scheduleLayout()');
  const end = source.indexOf('    function animate(', start);
  assert.ok(start >= 0 && end > start);
  vm.runInContext('let layoutFrame = null, viewportWidth = 0, fit = null, rows = 0;\n'
    + source.slice(start, end), context);
  function measure() {
    observers[0].callback(); observers[0].callback();
    assert.equal(frames.length, 1, 'size/content changes share one animation frame');
    frames.shift()();
  }
  return {state, viewport, classes, observers, observed, pager, container, frames, measure,
    get classChanges() { return classChanges; }};
}

test('portrait My/Settings own full-width scrolling and internal content gutters [B3-G2]', () => {
  const css = load('host-layout.css');
  assert.match(css, /html\[data-host-layout="portrait"\]\[data-host-page="my"\] \.shell-body\s*\{\s*padding-inline: 0;\s*\}/);
  for (const owner of ['android-my-scroll', 'settings-workspace-body']) {
    assert.match(css, new RegExp('html\\[data-host-layout="portrait"\\] \\.' + owner
      + '\\s*\\{\\s*padding: 0 14px;\\s*\\}'));
  }
  assert.match(css, /:is\(\.android-my-scroll, \.settings-workspace-body\)\s*\{\s*scroll-padding-bottom: 14px;/);
  trailingSpacer(css);
});

// The 14px trailing space is an in-flow ::after block in every portrait list
// scroller (WebKit omits a flex/grid scroller's end padding from its overflow).
function trailingSpacer(css) {
  const rule = css.match(/html\[data-host-layout="portrait"\] :is\(:is\(\.queue-card, \.history-card\) :is\(\.playlist, \.history-list\), \.android-my-scroll, \.settings-workspace-body\)::after\s*\{([^}]+)\}/)?.[1];
  assert.match(rule || '', /content: "";/);
  assert.match(rule || '', /display: block;/);
  assert.match(rule || '', /flex: 0 0 auto;/);
  assert.match(rule || '', /height: 14px;/);
}

test('portrait My/Queue routes end before the dock while Playback keeps its declarations [B3-D1]', () => {
  const css = load('host-layout.css').replace(/\r\n/g, '\n');
  assert.ok(css.includes(`html[data-host-layout="portrait"][data-host-page="playback"] .shell-body {
  grid-row: 3 / 5;
  padding-bottom: var(--mobile-ime-height, 0px);
}`));
  assert.ok(css.includes(`html[data-host-layout="portrait"][data-host-page="playback"] .app-shell[data-stage-controls-layout="inline"] #stage-control-tray {
  margin-bottom: var(--mobile-content-trailing-inset);
  padding-bottom: 14px;
  scroll-padding-bottom: 14px;
}`));
  const routes = css.match(/html\[data-host-layout="portrait"\]:is\(\[data-host-page="my"\], \[data-host-page="queue"\]\) \.shell-body\s*\{([^}]+)\}/)?.[1];
  assert.match(routes || '', /grid-row: 3;/);
  assert.match(routes || '', /padding-bottom: max\(0px, calc\(var\(--mobile-ime-height, 0px\) - var\(--mobile-dock-height\)\)\)/);
  assert.match(css, /:is\(\.queue-card, \.history-card\) :is\(\.playlist, \.history-list\)\s*\{\s*padding-bottom: 0;\s*scroll-padding-bottom: 14px;/);
  trailingSpacer(css);
  const whole = css.match(/\.queue-card > \.list-stage\.is-whole-list-scrollable\s*\{([^}]+)\}/)?.[1];
  assert.match(whole || '', /scroll-padding-bottom: 14px/);
});

test('the Request pager has one edge inset for both phones', () => {
  assert.match(load('ui-surfaces.css'), /\.request-mode-panel:is\([^{]*\{\s*padding-bottom: 4px;\s*\}/);
  assert.doesNotMatch(load('host-layout.css'), /--request-pager-edge-inset/);
});

test('result viewport inset follows actual bounded overflow through the existing observer [B3-G3]', () => {
  const {state, viewport, classes, observers, observed, pager, container, measure} = pagerLayoutHarness();
  assert.equal(observers.length, 1, 'reuse the pager observer');
  for (const element of [viewport, container, pager]) assert.ok(observed.has(element));
  measure(); assert.ok(classes.has('has-scroll-inset'));
  state.contentHeight = 101;
  measure(); assert.ok(!classes.has('has-scroll-inset'), 'rounding alone does not reserve space');
  state.contentHeight = 100;
  measure(); assert.ok(!classes.has('has-scroll-inset'));
  state.contentHeight = 108;
  for (state.overflowY of ['visible', 'hidden', 'clip']) {
    measure(); assert.ok(!classes.has('has-scroll-inset'), state.overflowY);
  }
  state.overflowY = 'scroll';
  measure(); assert.ok(classes.has('has-scroll-inset'));
  state.visible = false; viewport.clientHeight = 200;
  measure();
  state.visible = true;
  measure(); assert.ok(!classes.has('has-scroll-inset'), 'remeasure when the page becomes visible');
});

test('aspect-ratio card reflow cannot feed back into the inset overflow decision [B3-G3]', () => {
  const harness = pagerLayoutHarness();
  const {state, viewport, classes, measure} = harness;
  // WSL 393x847 capture: removing 4px of grid width shortens three rows
  // of 16:9 song covers, reducing overflow from 5px to 1px.
  state.contentHeight = 105; state.insetHeightReduction = 4;
  measure(); assert.ok(classes.has('has-scroll-inset'));
  assert.equal(viewport.scrollHeight - viewport.clientHeight, 1);
  measure(); assert.ok(classes.has('has-scroll-inset'), 'the observer must use the uninset 5px overflow');
  assert.equal(harness.classChanges, 1, 'no intermediate class removal during measurement');
  assert.equal(viewport.style.getPropertyValue('padding-right'), '', 'restore stylesheet ownership');
  assert.equal(harness.frames.length, 0, 'measurement schedules no polling');

  // Both resize directions and new content use the same uninset baseline.
  for (const heights of [[95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107],
    [107, 106, 105, 104, 103, 102, 101, 100, 99, 98, 97, 96, 95]]) {
    for (viewport.clientHeight of heights) {
      measure();
      assert.equal(classes.has('has-scroll-inset'), state.contentHeight > viewport.clientHeight + 1);
      const changes = harness.classChanges;
      measure();
      assert.equal(harness.classChanges, changes, 'a resulting resize cannot change the decision');
    }
  }
  state.contentHeight = 50;
  measure(); assert.ok(!classes.has('has-scroll-inset'), 'a shorter page releases the inset');
});

test('uninset measurement restores inline padding priority and scroll position [B3-G3]', () => {
  const {state, viewport, measure} = pagerLayoutHarness();
  state.contentHeight = 105;
  measure();
  // Text wrapping may make the inset page taller instead of shorter. A
  // temporary wider layout can clamp scrollTop before padding is restored.
  state.insetHeightReduction = -20;
  viewport.style.setProperty('padding-right', '4px', 'important');
  viewport.scrollTop = 20;
  measure();
  assert.equal(viewport.style.getPropertyValue('padding-right'), '4px');
  assert.equal(viewport.style.getPropertyPriority('padding-right'), 'important');
  assert.equal(viewport.scrollTop, 20);
});

test('result viewport CSS reserves a right gap only with the overflow class [B3-G3]', () => {
  const css = load('styles.css');
  assert.match(css, /:root :is\([^{}]*\.result-page-viewport\)\s*\{ padding-right: 0; \}/);
  assert.match(css, /:root :is\([^{}]*\.result-page-viewport\)\.has-scroll-inset\s*\{ padding-right: 4px; \}/);
});

test('announcement content leaves scrollbar reservation to actual native overflow [B3-G6]', () => {
  for (const file of ['announcements.css', 'compat83/announcements.css']) {
    const css = load(file);
    const content = css.match(/#announcements-content\s*\{([^}]+)\}/)?.[1];
    assert.ok(content, file);
    assert.match(content, /overflow-y:\s*auto/);
    assert.match(content, /scrollbar-gutter:\s*auto/);
    assert.doesNotMatch(css, /scrollbar-gutter:\s*stable/);
  }
});

test('Remote Queue/History follow document scrolling without bounded list gutters [B3-D2]', () => {
  const css = load('remote.css'), script = load('remote-queue.js');
  assert.doesNotMatch(css, /\.queue-panel \.list[^{}]*\{[^}]*\b(?:max-height|overflow(?:-y)?|scrollbar|padding-right)\s*:/);
  assert.doesNotMatch(script, /has-scroll-inset|new ResizeObserver|new MutationObserver/);
  assert.match(css, /\.remote-shell\.has-playback-dock\s*\{\s*padding-bottom: calc\(96px \+ max\(12px, env\(safe-area-inset-bottom, 0px\)\)\)/);
});

test('Remote queue dragging scrolls the document at visible edges above the dock [B3-D2]', () => {
  const source = load('remote-queue.js');
  const start = source.indexOf('  function maybeAutoScrollQueue(');
  const end = source.indexOf('  function reorderTargetIndex(', start);
  const scroll = {scrollTop: 100};
  let rect = {top: -500, bottom: 1500}, dockVisible = true, dockTop = 776;
  const context = vm.createContext({document: {scrollingElement: scroll}, window: {innerHeight: 844},
    elements: {queueList: {getBoundingClientRect: () => rect}, playbackDock: {
      getClientRects: () => dockVisible ? [{}] : [], getBoundingClientRect: () => ({top: dockTop}),
    }}});
  assert.ok(start >= 0 && end > start);
  vm.runInContext('const dragScrollThresholdPx = 56, dragScrollStepPx = 18;\n' + source.slice(start, end), context);
  const move = y => vm.runInContext(`maybeAutoScrollQueue(${y})`, context);
  move(300); assert.equal(scroll.scrollTop, 100, 'middle of the visible list');
  move(30); assert.equal(scroll.scrollTop, 82, 'top edge remains usable after the list top leaves the viewport');
  move(740); assert.equal(scroll.scrollTop, 100, 'bottom edge is above the floating dock');
  dockVisible = false;
  move(740); assert.equal(scroll.scrollTop, 100, 'without a dock the viewport owns the lower boundary');
  move(820); assert.equal(scroll.scrollTop, 118);
  rect = {top: 150, bottom: 400};
  move(370); assert.equal(scroll.scrollTop, 136, 'a short list uses its visible bottom');
  rect = {top: 900, bottom: 1500};
  move(740); assert.equal(scroll.scrollTop, 136, 'an offscreen list does not initiate scrolling');
});

test('phone Settings paints the section around its heading with shared My group geometry [B3-D4]', () => {
  const css = load('host-layout.css');
  assert.match(load('styles.css'), /\.settings-section\s*\{\s*--settings-card-inset: 14px;/);
  assert.match(css, /html\[data-host-layout="portrait"\] \.settings-workspace-body\s*\{ --settings-section-gap: 12px; \}/);
  const group = css.match(/html\[data-host-layout="portrait"\] :is\(\.settings-workspace-body, \.android-my-scroll\) > \.settings-section\s*\{([^}]+)\}/)?.[1];
  for (const declaration of ['gap: 12px', 'padding: var(--settings-card-inset)', 'border: 1px solid var(--line)', 'border-radius: 14px', 'background: var(--settings-group-bg)']) {
    assert.ok(group?.includes(declaration), declaration);
  }
  const inner = css.match(/html\[data-host-layout="portrait"\] \.settings-section > \.settings-section-card\s*\{([^}]+)\}/)?.[1];
  for (const declaration of ['padding: 0', 'border: 0', 'background: transparent']) assert.ok(inner?.includes(declaration), declaration);
});

test('collapsed phone account status has a 44px minimum without clipping expanded content [B3-D4]', () => {
  const css = load('host-layout.css');
  const compact = css.match(/#android-account-slot:is\(:has\(\.bbdown-login-panel.hidden\), :where\(\[data-legacy-has~="r30"\]\)\)\s*\{([^}]+)\}/)?.[1];
  assert.match(compact || '', /min-height: 44px/);
  assert.match(compact || '', /padding-block: 5px/); // around the 32px pill, with the border
  assert.doesNotMatch(compact || '', /(?:^|[;\s])(?:height|max-height|font-size|overflow)\s*:/);
  assert.match(css, /\.android-my-section-heading\s*\{ min-width: 0; flex-wrap: wrap; \}/);
  const relations = JSON.parse(/var relations = (\[[\s\S]*?\n\]);/.exec(load('webview-compat.js'))[1]);
  assert.deepEqual(relations.find(([key]) => key === 'r30'), ['r30', '#android-account-slot', '.bbdown-login-panel.hidden']);
});

test('phone pending list uses one track without a hidden or absent current song [B3-D1]', () => {
  const css = load('host-layout.css').replace(/\r\n/g, '\n');
  const selector = 'html[data-host-layout="portrait"] .queue-card > .list-stage:not(:is(:has(> #queue-current:not(.hidden):not([hidden])), :where([data-legacy-has~="r31"])))';
  assert.ok(css.includes(selector + ' {\n  grid-template-rows: minmax(0, 1fr);\n  gap: 0;\n}'));
  const relations = JSON.parse(/var relations = (\[[\s\S]*?\n\]);/.exec(load('webview-compat.js'))[1]);
  assert.deepEqual(relations.find(([key]) => key === 'r31'),
    ['r31', '.queue-card > .list-stage', '> #queue-current:not(.hidden):not([hidden])']);
  const legacy = load('compat83/host-layout.css');
  assert.match(legacy, /\.queue-card > \.list-stage:not\(\[data-legacy-has~="r31"\]\)\s*\{\s*grid-template-rows: minmax\(0, 1fr\);\s*gap: 0;/);
  // Existing visible-current grid declarations remain the shared baseline.
  const stage = load('styles.css').match(/(?:^|\n)\.list-stage\s*\{([^}]+)\}/)?.[1];
  assert.match(stage || '', /grid-template-rows: auto minmax\(0, 1fr\)/);
  assert.match(stage || '', /gap: 10px/);
});

test('short enlarged-text Queue admission reserves trailing scroll space before choosing its owner [IOS-09-08]', () => {
  const source = load('app.js');
  const start = source.indexOf('function syncQueueScrollOwnership() {');
  const end = source.indexOf('\nfunction scheduleQueueScrollOwnershipSync()', start);
  assert.ok(start >= 0 && end > start);
  const stageClasses = new Set(), listClasses = new Set(), attributes = new Map();
  const classList = classes => ({ contains: name => classes.has(name), toggle(name, enabled) {
    if (enabled) classes.add(name); else classes.delete(name);
  } });
  // IOS-09-08 failure: 198px stage, 87px current card, 10px inter-track gap,
  // 98.78px final pending card and a 14px in-flow tail/scroll-padding boundary.
  const stage = { clientHeight: 198, scrollTop: 0, classList: classList(stageClasses),
    setAttribute: (name, value) => attributes.set(name, value), removeAttribute: name => attributes.delete(name) };
  const playlist = { scrollTop: 1210, scrollHeight: 1321, classList: classList(listClasses),
    get clientHeight() { return stageClasses.has('is-whole-list-scrollable') ? this.scrollHeight : stage.clientHeight - 87 - 10; } };
  let portrait = true;
  const listStyle = { paddingTop: '2px', paddingBottom: '0px', scrollPaddingBottom: '14px' };
  const stageStyle = { rowGap: '10px', paddingTop: '0px', paddingBottom: '0px' };
  const context = vm.createContext({ state: {queueScrollMeasureFrame: 1}, elements: {playlist, listStage: stage, queueCurrent: {offsetHeight: 87}},
    BilikaraHostLayout: {isPortrait: () => portrait}, getComputedStyle: node => node === playlist ? listStyle : stageStyle, t: () => 'Queue' });
  vm.runInContext('let queueCapacityDirty = true; const queueRowHeights = new Map([["last", 98.78125]]);\n'
    + source.slice(start, end) + '\nglobalThis.measure = () => { queueCapacityDirty = true; return syncQueueScrollOwnership(); };', context);
  context.measure();
  assert.ok(stageClasses.has('is-whole-list-scrollable'), 'a row without room for its trailing boundary uses the whole stage');
  assert.equal(stage.scrollTop, 1307, 'changing owners retains the pending-list offset');
  assert.equal(attributes.get('role'), 'region');
  stage.clientHeight = 400; context.measure();
  assert.ok(!stageClasses.has('is-whole-list-scrollable'), 'a taller stage restores the stationary current card');
  assert.equal(playlist.scrollTop, 1210); assert.equal(stage.scrollTop, 0);
  stage.clientHeight = 198; listStyle.paddingBottom = '14px'; context.measure();
  assert.ok(stageClasses.has('is-whole-list-scrollable'), 'the original padded-tail policy is preserved');
  stage.clientHeight = 220; context.measure();
  assert.ok(!stageClasses.has('is-whole-list-scrollable'), 'padding and scroll-padding reserve the same boundary, not two tails');
  stage.clientHeight = 198; portrait = false; context.measure();
  assert.ok(!stageClasses.has('is-whole-list-scrollable'), 'narrow desktop retains its own policy');
});


test('source dragging uses the whole-panel owner only in compact overlay flow [B2-G9]', () => {
  let panelFlow=false;
  const panel={scrollTop:100,getBoundingClientRect:()=>({top:0,bottom:160})};
  const inner={scrollTop:40,closest:()=>panel,getBoundingClientRect:()=>({top:20,bottom:180})};
  const context=vm.createContext({getComputedStyle:()=>({getPropertyValue:()=>panelFlow?'panel':''})});
  const source=load('source-removal.js'),start=source.indexOf('  function dropPosition('),end=source.indexOf('  root.BilikaraSourceRemoval');
  assert.ok(start>=0&&end>start);
  vm.runInContext(source.slice(start,end)+'\nglobalThis.Editor=SourceEditor;',context);
  const card=(id,top)=>({dataset:{sourceId:id},classList:{add(){}},style:{setProperty(){}},
    getBoundingClientRect:()=>({left:0,right:100,top,bottom:top+72})});
  const cards=[card('a',20),card('b',102)];
  const editor=Object.assign(Object.create(context.Editor.prototype),{
    scroll:inner,grid:{getBoundingClientRect:()=>({left:0,right:300,top:-100,bottom:600}),querySelectorAll:()=>cards},
    active:true,available:true,version:'v1',filter:'',records:[{id:'a'},{id:'b'}],
    trashSlot:{getBoundingClientRect:()=>({left:400,right:452,top:0,bottom:52})},
    remove:{classList:{toggle(){}}},clearIndicators(){}
  });
  const reset=()=>editor.pointer={id:7,dragging:true,sourceId:'a',ids:['a'],version:'v1',filter:'',preview:{style:{}}};
  const move=y=>editor.pointerMove({pointerId:7,clientX:70,clientY:y,preventDefault(){}});
  assert.equal(editor.scrollOwner(),inner);reset();move(170);
  assert.equal(inner.scrollTop,52,'bounded list keeps its original edge scrolling');
  assert.equal(panel.scrollTop,100);
  panelFlow=true;reset();assert.equal(editor.scrollOwner(),panel);move(150);
  assert.equal(panel.scrollTop,112,'short-screen drag scrolls the actual visible panel edge');
  assert.equal(inner.scrollTop,52,'released inner list cannot become a second owner');
  assert.equal(editor.pointer.rows[0].top,120,'row coordinates include the actual panel scroll offset');
  reset();move(10);assert.equal(panel.scrollTop,100,'top edge uses the same panel');
  panelFlow=false;assert.equal(editor.scrollOwner(),inner,'rotation/resident layout restores bounded ownership');
});

test('Discover keeps touch momentum through the last frame and excludes programmatic restoration', () => {
  let now = 0;
  const positions = [], nearBottom = [];
  function events() {
    const handlers = new Map();
    return {addEventListener(type, fn) { handlers.set(type, fn); },
      fire(type, target, extra = {}) { handlers.get(type)?.({type, target, ...extra}); }};
  }
  const workspace = events(), window = events();
  const owner = {scrollTop:0, contains:target=>target === owner};
  const state = {requestSubview:'discover', discoverMode:'categories', categoryBrowseLevel:'detail',
    requestScrollRestoreToken:0};
  const frames = [];
  window.requestAnimationFrame = fn => frames.push(fn);
  const ctx = vm.createContext({workspace, window, state, performance:{now:()=>now},
    normalizeRequestSubview:x=>x, normalizeDiscoverMode:x=>x, activeRequestScrollOwner:()=>owner,
    discoverHierarchyScrollPosition:()=>950, androidBrowseEnabled:()=>false,
    rememberDiscoverHierarchyScrollPosition:node=>positions.push(node.scrollTop),
    maybeLoadMoreCategoryBrowse:node=>{ if (node.scrollTop >= 900) nearBottom.push(node.scrollTop); }});
  const app = load('app.js').replace(/\r\n/g,'\n');
  for (const name of ['bindDiscoverScroll','restoreRequestScrollPosition']) {
    const start = app.indexOf('function '+name+'(');
    vm.runInContext(app.slice(start,app.indexOf('\n}',start)+2),ctx);
  }
  ctx.bindDiscoverScroll(workspace);
  function scroll(time, top) {
    now = time; owner.scrollTop = top; workspace.fire('scroll',owner);
  }
  workspace.fire('touchstart',owner);
  workspace.fire('touchmove',owner);
  scroll(50,30);
  window.fire('touchend',owner,{touches:[]});
  // The compositor can deliver the first momentum frame after a pause. Later
  // frames continue beyond the initial grace period while scrolling is active.
  for (let t = 900; t <= 2400; t += 250) scroll(t,t / 2);
  assert.deepEqual(positions,[30,450,575,700,825,950,1075,1200]);
  assert.deepEqual(nearBottom,[950,1075,1200]);
  scroll(3000,1300);
  assert.equal(positions.at(-1),1200,'an idle script write does not advance the list');
  workspace.fire('touchstart',owner);
  window.fire('touchend',owner,{touches:[]});
  ctx.restoreRequestScrollPosition();
  workspace.fire('scroll',owner);
  while (frames.length) frames.shift()();
  workspace.fire('scroll',owner);
  assert.equal(owner.scrollTop,950);
  assert.equal(positions.at(-1),1200,'restoring a saved position cancels the old input window');
  assert.equal(nearBottom.length,3);
  workspace.fire('touchstart',owner);
  window.fire('touchend',owner,{touches:[]});
  scroll(3100,1100);
  workspace.fire('scrollend',owner);
  scroll(3101,1300);
  assert.equal(positions.at(-1),1100,'a script write after scrollend is ignored immediately');
  assert.equal(nearBottom.length,4);
  // With passive wheel listeners the compositor can already be at the bottom
  // when the wheel event arrives, before the corresponding scroll event.
  owner.scrollTop = 1140;
  workspace.fire('wheel',owner,{deltaY:40});
  assert.equal(nearBottom.length,4,'wheel alone is not a scroll');
  scroll(3110,1140);
  scroll(3111,1140);
  assert.deepEqual(nearBottom.slice(4),[1140],'the first scroll can load another category page exactly once');
});
