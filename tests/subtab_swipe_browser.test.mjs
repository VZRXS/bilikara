// Shipped UI over an actual isolated Rust Host, with synthetic TouchEvents.
// This exercises ownership/routing; it is not native gesture/device acceptance.
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test,{before} from 'node:test';
import {chromium,webkit} from 'playwright';
import {root,runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient,RunningHost,isolatedEnvironment} from './native_host_support.mjs';
let alpha;
before(async()=>{if(process.platform==='linux')alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});

// The pictures of the pages have the ids of their originals until the motion ends.
const landed=page=>page.waitForFunction(()=>!document.querySelector('[data-subtab-picture]'));
async function swipe(page,{direction=1,target='',dx,dy=2,cancel=false,multi=false,edge=false,preview=false,remote=false}={}) {
  const result=await page.evaluate(({direction,target,dx,dy,cancel,multi,edge,preview,remote})=>{
    const current=()=>remote?`request.${state.remoteRequestView}${({search:state.remoteSearchMode,discover:state.remoteDiscoverMode,sources:state.remoteSourcesMode}[state.remoteRequestView])?'.'+({search:state.remoteSearchMode,discover:state.remoteDiscoverMode,sources:state.remoteSourcesMode}[state.remoteRequestView]):''}`:BilikaraHostSubTabs.current();
    const key=current(),[scope,view,child]=key.split('.');
    const content=remote?[...elements.remoteRequestViewPanels].find(node=>!node.hidden):scope==='queue'?document.querySelector(`[data-host-workspace-panel="${view}"]`)
      :view==='random'?document.getElementById('gatcha-panel'):document.querySelector(child?`[data-${view}-panel="${child}"]`:`[data-request-panel="${view}"]`);
    const element=target?document.querySelector(target):content;
    if(!element)throw Error('No gesture target for '+key);
    // What follows the finger: the whole workspace on a phone, the page of the leaf elsewhere.
    const frame=!remote&&BilikaraHostLayout.isPortrait()?content.closest('[data-host-workspace-panel]'):content;
    const sample=()=>{
      const rect=node=>{const b=node.getBoundingClientRect();return [b.x,b.y,b.width,b.height];};
      return {transform:getComputedStyle(frame).transform,inline:frame.style.transform,rect:rect(frame),originRect:rect(element),
        scroll:[document.scrollingElement.scrollTop,frame.scrollTop,element.scrollTop],
        motion:document.documentElement.dataset.hostSubtabMotion||'',focus:document.activeElement?.id,
        animations:[...new Set([frame,element])].reduce((n,node)=>n+node.getAnimations().length,0),
        selected:[...document.querySelectorAll('[role="tab"]')].map(node=>node.getAttribute('aria-selected'))};
    };
    const bounds=element.getBoundingClientRect(),x=edge?8:Math.min(innerWidth-32,bounds.right-32),y=Math.max(0,bounds.y+Math.min(140,bounds.height/2));
    const emit=(type,x,y,count=1)=>{
      const touches=Array.from({length:count},(_,identifier)=>({identifier,target:element,clientX:x+identifier*10,clientY:y}));
      const event=new Event(type,{bubbles:true,cancelable:true});Object.defineProperties(event,{touches:{value:type==='touchend'||type==='touchcancel'?[]:touches},changedTouches:{value:touches}});element.dispatchEvent(event);return event.defaultPrevented;
    };
    const initial=sample();
    emit('touchstart',x,y);const prevented=[emit('touchmove',x-direction*16,y+dy/4),
      emit('touchmove',x+(dx??-direction*120),y+dy,multi?2:1)];
    const during=sample();
    if(!preview)emit(cancel?'touchcancel':'touchend',x+(dx??-direction*120),y+dy);
    return {before:key,after:current(),transform:frame.style.transform,initial,during,finished:sample(),prevented};
  },{direction,target,dx,dy,cancel,multi,edge,preview,remote});
  if(!preview)await landed(page);
  return result;
}

for (const client of ['host', 'remote']) test(`on the ${client} a swipe keeps the tab while there are pages of cards or their outlines and changes it otherwise`, {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-search-area-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await chromium.launch();
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true}), remote = client === 'remote';
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.route('**/*', r => new URL(r.request().url()).origin === host.base ? r.continue() : r.abort());
  const held = [];
  await context.route(/\/api\/(catalog|gatcha)\/search/, route => { held.push(route); });
  const page = await context.newPage();
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  if (remote) {
    await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    await page.locator('[data-remote-request-view="search"]').click();
  } else {
    await page.locator('[data-android-page="request"]').click();
    await page.locator('[data-request-view="search"]').click();
  }
  // A swipe over every free place of the view, down to the pager, the dock or the end; it ends when one changes the tab.
  const sweep = async formId => { const result = await page.evaluate(({formId, remote}) => {
    const current = () => remote ? [state.remoteRequestView, state.remoteSearchMode].join('.') : BilikaraHostSubTabs.current();
    const form = document.getElementById(formId), panel = form.closest('[role="tabpanel"]'), before = current(), places = [];
    const end = Math.min(panel.getBoundingClientRect().bottom, innerHeight) - 4;
    for (let y = form.getBoundingClientRect().bottom + 6; y < end && current() === before; y += 18) {
      const start = document.elementFromPoint(innerWidth / 2, y);
      if (!panel.contains(start)) continue;
      places.push(Math.round(y));
      for (const [type, offset] of [['touchstart', 0], ['touchmove', -20], ['touchmove', -120], ['touchend', -120]]) {
        const touch = {identifier: 1, target: start, clientX: innerWidth / 2 + offset, clientY: y}, event = new Event(type, {bubbles: true, cancelable: true});
        Object.defineProperties(event, {touches: {value: type === 'touchend' ? [] : [touch]}, changedTouches: {value: [touch]}}); start.dispatchEvent(event);
      }
    }
    return {places: places.length, stays: current() === before};
  }, {formId, remote}); await landed(page); return result; };
  const song = index => ({bvid: `BV1${'0'.repeat(8)}${index}`, title: `Song ${index}`, url: `https://www.bilibili.com/video/BV1${'0'.repeat(8)}${index}`, owner_name: 'UP'});
  const answer = {
    empty: [false, route => route.fulfill({json: {ok: true, data: {items: [], matched_count: 0, has_more: false}}})],
    failed: [false, route => route.fulfill({status: 502, json: {ok: false, error: 'no answer'}})],
    pages: [true, route => route.fulfill({json: {ok: true, data: {items: Array.from({length: 20}, (_, index) => song(index % 10)), matched_count: 60, has_more: true}}})],
    'one page': [false, route => route.fulfill({json: {ok: true, data: {items: [song(1), song(2)], matched_count: 2, has_more: false}}})],
  };
  for (const [mode, formId, input] of [['shared', 'shared-search-form', '#shared-search-query'], ['local', 'search-form', '#search-query']]) {
    const open = () => page.evaluate(({remote, mode}) => {
      if (remote) { state.remoteSearchMode = mode; activateRemoteRequestView('search'); } else { activateRequestSubview('search'); activateSearchMode(mode); }
    }, {remote, mode});
    await open();
    // On the Remote the view ends with its form while there is nothing to show.
    const untouched = await sweep(formId);
    assert.equal(untouched.stays, untouched.places === 0, `${mode}: nothing was searched yet ${JSON.stringify(untouched)}`);
    assert.ok(remote || untouched.places);
    for (const [name, [stays, reply]] of Object.entries(answer)) {
      await open();
      await page.locator(input).fill(`${mode} ${name}`);
      // With a finger: its touch ends the guard against a click right after a swipe.
      await page.locator(`#${formId} button[type="submit"]`).tap();
      // The former results may still have asked for more of their own: only this question is answered.
      const asked = route => { const query = new URL(route.request().url()).searchParams; return query.get('q') === `${mode} ${name}` && query.get('offset') === '0'; };
      while (!held.some(asked)) await page.waitForTimeout(20);
      // A list that shows results keeps them until the next ones come.
      if (mode === 'shared' && name !== 'one page') {
        await page.locator('.search-wait-card').first().waitFor();
        const loading = await sweep(formId);
        assert.ok(loading.stays && loading.places > 3, `${mode} outlines ${JSON.stringify(loading)}`);
      }
      await reply(held.splice(held.findIndex(asked), 1)[0]);
      await page.waitForFunction(id => !document.querySelector(`#${id} button[type="submit"]`).disabled, formId);
      if (name.includes('page')) await page.locator(`#${formId} ~ * .search-result-item`).first().waitFor();
      const after = await sweep(formId);
      assert.equal(after.stays, stays || after.places === 0, `${mode} ${name} ${JSON.stringify(after)}`);
      assert.ok(stays ? after.places > 3 : remote || after.places, JSON.stringify(after));
    }
  }
});

test('phone content swipes bring the selected Request tab fully into view', {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-active-phone-tab-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await chromium.launch();
  const context = await browser.newContext({viewport: {width: 360, height: 740}, hasTouch: true});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.route('**/*', r => new URL(r.request().url()).origin === host.base ? r.continue() : r.abort());
  const page = await context.newPage();
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
  await page.locator('[data-android-page="request"]').click();
  async function assertVisibleTab(tab) {
    const position = await tab.evaluate(async n => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      await Promise.allSettled(n.getAnimations().map(animation => animation.finished)); // Its way in.
      const box = n.getBoundingClientRect(), row = n.parentElement.getBoundingClientRect();
      return {left: box.left - row.left, right: row.right - box.right,
        hit: n.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2))};
    });
    assert.ok(position.hit && position.left >= -0.5 && position.right >= -0.5, JSON.stringify(position));
  }
  for (const [width, height] of [[360, 740], [393, 844]]) {
    await page.setViewportSize({width, height});
    await page.evaluate(() => setLanguage('en'));
    await page.locator('[data-request-view="quick"]').click();
    await page.locator('[data-request-view="sources"]').click();
    await page.locator('[data-sources-mode="favorites"]').click();
    assert.equal((await swipe(page)).after, 'request.random');
    await assertVisibleTab(page.locator('#android-request-random'));
    await page.evaluate(() => setLanguage('ja'));
    await page.locator('[data-request-view="search"]').click();
    await page.locator('[data-search-mode="shared"]').click();
    assert.equal((await swipe(page)).after, 'request.search.local');
    await assertVisibleTab(page.locator('[data-search-mode="local"]'));
    await page.locator('#android-request-tabs [data-request-back]').click();
  }
});

async function fixedSwipe(page,options) {
  // Let any previous *content* transition finish before comparing the fixed
  // origin, including Queue/History panels and their outgoing transitions.
  // Wait for settlement/cleanup and a layout frame, not a sampled playState.
  await page.evaluate(async selector=>{
    const origin=document.querySelector(selector);
    const panels='.host-workspace-region,[data-host-workspace-panel],[data-request-panel],[data-search-panel],[data-discover-panel],[data-sources-panel],.remote-request-view';
    // Only rendered panel/origin-ancestor targets can move the fixed origin.
    // WebKit can retain unresolved transitions on hidden nodes, so a document-
    // wide wait could never settle.
    const pending=()=>document.getAnimations().filter(animation=>{
      const node=animation.effect?.target;
      return animation.effect?.getTiming().iterations!==Infinity
        && (animation.pending||animation.playState==='running')
        && (node?.matches?.(panels)||(origin&&node?.contains?.(origin)))
        && node.checkVisibility?.({contentVisibilityAuto:true})!==false;
    });
    do {
      await Promise.allSettled(pending().map(animation=>animation.finished));
      await new Promise(resolve=>requestAnimationFrame(resolve));
    } while(pending().length);
  },options.target);
  await page.waitForFunction(()=>!document.documentElement.dataset.hostSubtabMotion);
  // Inspect the move itself, not just the restored end state.
  const result=await swipe(page,options);
  assert.ok(result.initial.originRect[2]>0&&result.initial.originRect[3]>0,options.target+': exercise a rendered fixed origin');
  assert.equal(result.initial.motion,'',options.target+': no prior content motion remains');
  assert.equal(result.after,result.before,options.target+': fixed origin cannot navigate');
  assert.deepEqual(result.during,result.initial,options.target+': zero transform, animations, geometry, selection, focus or scroll changes during move');
  assert.deepEqual(result.finished,result.initial,options.target+': fixed origin leaves no motion or state changes');
  assert.deepEqual(result.prevented,[false,false],options.target+': fixed origin does not capture native gestures');
  return result;
}

for(const [name,engine]of Object.entries({chromium,webkit}))test(`${name}: intra-section leaf traversal never selects a primary tab or rebuilds playing media`,{
  skip:process.platform!=='linux'&&'Linux browser gesture evidence; physical mobile gates remain separate',timeout:120000,
},async t=>{
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-subtab-'));
  let host,browser;
  t.after(async()=>{try{if(browser)await browser.close();}finally{try{if(host)await host.close();}finally{rmSync(home,{recursive:true,force:true});}}});
  const files=[];
  for(const [fixture,name]of [['video-reordered-start.mp4','video.mp4'],['audio.m4a','audio.m4a']]){
    const file=path.join(home,name),built=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y','-stream_loop','-1','-i',path.join(root,'tests/fixtures/bbdown',fixture),'-t','90','-c','copy','-movflags','+faststart',file],process.env,30000);
    assert.equal(built.status,0,built.stderr);files.push(file);
  }
  host=await RunningHost.start(alpha,home,[home,path.join(root,'static'),...files],isolatedEnvironment(home),true);
  browser=await engine.launch({headless:true});
  const context=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
  await context.route('**/*',r=>new URL(r.request().url()).origin===host.base?r.continue():r.abort());
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='playing');
  await page.evaluate(()=>{window.pair={video:state.hostPlaybackSession.video,audio:state.hostPlaybackSession.audio};window.dockSelections=0;window.addEventListener('bilikara:ios-dock-select',()=>dockSelections++);});
  await page.locator('[data-android-page="request"]').click();
  await page.evaluate(()=>activateRequestSubview('quick'));
  await fixedSwipe(page,{target:'#android-page-heading'});
  await page.evaluate(()=>activateRequestSubview('search'));
  await fixedSwipe(page,{target:'[data-search-mode="local"]'});
  await page.locator('[data-search-mode="local"]').dispatchEvent('click',{detail:1});
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.local',
    'a fixed-origin drag does not install click suppression');
  await page.locator('[data-search-mode="shared"]').click();
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.shared','a subsequent direct tap still works');
  await fixedSwipe(page,{target:'[data-search-mode="local"]',direction:-1});
  await page.evaluate(()=>activateRequestSubview('search'));
  await fixedSwipe(page,{target:'[data-search-mode="local"]',dx:-18});
  await page.locator('[data-search-mode="local"]').dispatchEvent('click',{detail:1});
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.local',
    'a short fixed-origin drag leaves ordinary tab activation available');
  await page.locator('[data-search-mode="shared"]').dispatchEvent('click',{detail:0});
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.shared','keyboard activation is never swallowed');
  await page.evaluate(()=>activateRequestSubview('quick'));
  const length=await page.evaluate(()=>history.length);
  const sequence=['request.quick','request.search.shared','request.search.local','request.discover.categories','request.discover.name','request.discover.artist','request.sources.uids','request.sources.favorites','request.random'];
  assert.deepEqual(await page.evaluate(()=>BilikaraSubTabSwipe.flatten(BilikaraHostSubTabs.tree()).map(n=>n.key)),sequence);
  // A leaf that shows cards keeps the tab: its neighbors are then reached by their tabs.
  const kept=new Set();
  const pass=async(direction,expected,view=page,remote=view!==page)=>{
    const cards=await view.evaluate(()=>[...document.querySelectorAll('.result-page-viewport[data-turns-pages]')].some(node=>node.getClientRects().length>0));
    if(!cards)return swipe(view,{remote,direction});
    const stayed=await swipe(view,{remote,direction});assert.equal(stayed.after,stayed.before,JSON.stringify(stayed));kept.add(stayed.before);
    if(remote)return {after:await view.evaluate(key=>{
      const [,next,child]=key.split('.'),field={search:'remoteSearchMode',discover:'remoteDiscoverMode',sources:'remoteSourcesMode'}[next];
      if(field)state[field]=child;
      activateRemoteRequestView(next);
      return ['request',state.remoteRequestView,...(field?[state[field]]:[])].join('.');
    },expected)};
    return {after:await page.evaluate(key=>{
      const [,view,child]=key.split('.');
      if(view==='random')activateHostWorkspace('random');
      else {activateRequestSubview(view);({search:activateSearchMode,discover:activateDiscoverMode,sources:activateSourcesMode})[view]?.(child);}
      return BilikaraHostSubTabs.current();
    },expected)};
  };
  for(const expected of sequence.slice(1)) {
    const moved=await pass(1,expected);assert.equal(moved.after,expected,JSON.stringify(moved));
    assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),'request');
  }
  assert.equal((await swipe(page)).after,'request.random');
  for(const expected of sequence.slice(0,-1).reverse())assert.equal((await pass(-1,expected)).after,expected);
  assert.ok(kept.has('request.discover.categories')&&kept.size<sequence.length-3,[...kept].join());
  assert.equal((await swipe(page,{direction:-1})).after,'request.quick');
  assert.equal(await page.evaluate(()=>history.length),length,'Flicks replace only the current within-section route');
  assert.equal(await page.evaluate(()=>dockSelections),0);
  // A direct parent tap restores its remembered child; a neighboring swipe
  // still chooses shared rather than skipping to that remembered local child.
  await page.evaluate(()=>{activateRequestSubview('search');activateSearchMode('local');activateRequestSubview('quick');activateRequestSubview('search');});
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.local');
  await page.evaluate(()=>activateRequestSubview('quick'));
  assert.equal((await swipe(page)).after,'request.search.shared');
  for(const options of [{cancel:true},{multi:true},{edge:true},{dy:150,dx:30}]){
    const unchanged=await swipe(page,options);assert.equal(unchanged.after,unchanged.before);
    assert.equal(unchanged.transform,'');
  }
  const held=await swipe(page,{preview:true});assert.equal(held.before,held.after);
  assert.equal(held.transform,'translateX(-120px)','the page follows the finger');
  const motion=await page.evaluate(()=>{
    const page=document.querySelector('#host-workspace-request'),pictures=[...document.querySelectorAll('[data-subtab-picture]')],beside=pictures[0],row=document.querySelector('#android-request-tabs');
    const [here,there]=['shared','local'].map(mode=>row.querySelector(`[data-search-mode="${mode}"]`).getBoundingClientRect()),block=row.querySelector('.tab-motion-block').getBoundingClientRect();
    return {pictures:pictures.length,apart:Math.round(beside.getBoundingClientRect().left-page.getBoundingClientRect().left),screen:innerWidth,
      shown:[...beside.querySelectorAll('[data-search-panel]')].map(node=>node.dataset.searchPanel),media:beside.querySelectorAll('video,audio').length,inert:beside.inert,
      clipped:[...document.querySelectorAll('.shell-body,.layout,.host-content-region,.host-workspace-region')].filter(node=>getComputedStyle(node).overflowX!=='visible').length,
      share:(block.left-here.left)/(there.left-here.left),expected:120/innerWidth};
  });
  assert.deepEqual([motion.pictures,motion.apart,motion.shown,motion.media,motion.inert,motion.clipped],[1,motion.screen,['local'],0,true,0],JSON.stringify(motion));
  assert.ok(Math.abs(motion.share-motion.expected)<.02,'the selected block keeps step with the page '+JSON.stringify(motion));
  await page.evaluate(()=>dispatchEvent(new Event('blur')));
  assert.deepEqual(await page.evaluate(()=>[document.querySelector('#host-workspace-request').style.transform,document.querySelectorAll('[data-subtab-picture],.tab-motion-block,[data-host-subtab-motion]').length]),['',0]);
  // Pager ownership is captured even at its last page. Never hand the gesture
  // to the outer leaf resolver or use an input/slider as the scope owner.
  await page.evaluate(()=>{
    const area=document.querySelector('[data-search-panel="shared"]');
    const pager=document.createElement('div');pager.className='result-page-viewport';pager.id='last-page-owner';pager.style.height='60px';pager.dataset.turnsPages='';area.append(pager);
  });
  assert.equal((await swipe(page,{target:'#last-page-owner'})).after,'request.search.shared');
  await page.locator('#shared-search-query').focus();
  await fixedSwipe(page,{target:'#shared-search-query'});
  await page.evaluate(()=>document.activeElement.blur());
  await page.locator('#shared-search-query').tap();
  assert.equal(await page.locator('#shared-search-query').evaluate(node=>node===document.activeElement),true,
    'a fixed field still accepts focus for editing');
  await page.evaluate(()=>activateSearchMode('shared'));
  // Exercise the shipped pager, not just its ownership class. Card swipes
  // page results; a fixed heading never becomes a route gesture zone.
  await page.evaluate(()=>{
    const area=document.querySelector('[data-search-panel="shared"]'),cards=document.createElement('div');
    cards.id='gesture-result-cards';cards.style.height='70px';area.prepend(cards);
    window.gesturePager=BilikaraResultPager.create(cards,{translate:t,rows:0,
      renderItems:(items,_message,target=cards)=>{target.textContent=items.join(' ');},reportError:error=>{throw error;}});
    gesturePager.update({key:'gesture-ownership',items:['first card','second card'],total:2,pageSize:1,hasMore:false});
  });
  assert.equal((await swipe(page,{target:'#gesture-result-cards'})).after,'request.search.shared');
  await page.waitForFunction(()=>document.getElementById('gesture-result-cards').textContent==='second card');
  assert.equal((await swipe(page,{target:'#gesture-result-cards'})).after,'request.search.shared',
    'the final result page does not hand the same drag to a tab');
  await fixedSwipe(page,{target:'#android-page-heading'});
  await page.evaluate(()=>{gesturePager.hide();activateSearchMode('shared');});
  // Actual overflow retains its own gesture in a fixed bar as well.
  await page.evaluate(()=>{
    const bar=document.querySelector('[data-search-mode="shared"]').parentElement;
    window.gestureBar=bar;window.gestureBarStyle=bar.getAttribute('style');
    bar.style.cssText+=';width:100px;min-width:0;max-width:100px;overflow-x:auto;display:flex;';
    for(const child of bar.children){child.dataset.oldStyle=child.getAttribute('style')||'';child.style.cssText+=';flex:0 0 160px;';}
  });
  assert.equal(await page.evaluate(()=>gestureBar.scrollWidth>gestureBar.clientWidth+1),true);
  await fixedSwipe(page,{target:'[data-search-mode="shared"]'});
  await page.evaluate(()=>{
    for(const child of gestureBar.children){child.setAttribute('style',child.dataset.oldStyle);delete child.dataset.oldStyle;}
    if(gestureBarStyle===null)gestureBar.removeAttribute('style');else gestureBar.setAttribute('style',gestureBarStyle);
  });
  // Without the cards of the steps above the search has nothing to turn.
  await page.evaluate(()=>{for(const id of ['last-page-owner','gesture-result-cards'])document.getElementById(id).closest('.result-page-viewport').remove();});
  // A swipe may begin on a control: the page moves, and the control is not pressed.
  await page.evaluate(()=>{window.presses=0;for(const id of ['shared-search-button','search-button'])document.getElementById(id).addEventListener('click',()=>presses++);document.activeElement.blur();});
  assert.equal((await swipe(page,{target:'#shared-search-button',dx:-16})).after,'request.search.shared','a tap that slips is no swipe');
  assert.equal((await swipe(page,{target:'#shared-search-button'})).after,'request.search.local');
  assert.equal((await swipe(page,{target:'#search-query',direction:-1})).after,'request.search.shared');
  assert.equal(await page.evaluate(()=>presses),0);
  // The screenshot's Sources/Favorites fixed layer includes both blank space
  // and nested navigation/query controls. None may even preview a new leaf.
  await page.evaluate(()=>{activateRequestSubview('sources');activateSourcesMode('favorites');});
  for(const target of ['#android-page-heading','#android-page-tools','#android-request-tabs > .request-mode-head',
    '#android-request-tabs [data-request-back]','[data-sources-mode="uids"]','[data-sources-mode="favorites"]']) await fixedSwipe(page,{target});
  await page.locator('#modal-favlist-uid-input').focus();
  await fixedSwipe(page,{target:'#modal-favlist-uid-input'});
  await page.evaluate(()=>document.activeElement.blur());
  await page.locator('[data-sources-mode="uids"]').tap();
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.sources.uids');
  await page.evaluate(()=>activateRequestSubview('search'));
  await page.evaluate(()=>activateSearchMode('shared'));
  await page.locator('[data-android-page="users"]').click();
  await page.goBack();
  assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),'request');
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.shared','Back restores the complete ancestor/child route');
  await page.emulateMedia({reducedMotion:'reduce'});
  const reduced=await swipe(page,{preview:true});assert.equal(reduced.transform,'');
  await page.evaluate(()=>dispatchEvent(new Event('orientationchange')));
  assert.equal(await page.evaluate(()=>BilikaraHostSubTabs.current()),'request.search.shared');
  assert.equal((await swipe(page)).after,'request.search.local');
  assert.equal(await page.locator('[data-search-panel="local"]').evaluate(n=>n.getAnimations().length),0);
  await page.emulateMedia({reducedMotion:'no-preference'});
  await page.locator('[data-android-page="queue"]').click();
  await fixedSwipe(page,{target:'#android-page-heading'});
  assert.equal((await swipe(page)).after,'queue.history');
  assert.equal((await swipe(page,{direction:-1})).after,'queue.queue');
  for(const primary of ['playback','users','my']) {
    await page.locator(`[data-android-page="${primary}"]`).click();
    await page.evaluate(()=>{
      const element=document.querySelector('.app-shell');
      for(const [type,x]of [['touchstart',280],['touchmove',120],['touchend',120]]){
        const touch=({identifier:0,target:element,clientX:x,clientY:350});
        const event=new Event(type,{bubbles:true,cancelable:true});Object.defineProperties(event,{touches:{value:type==='touchend'?[]:[touch]},changedTouches:{value:[touch]}});element.dispatchEvent(event);
      }
    });
    assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),primary);
  }
  assert.deepEqual(await page.evaluate(()=>({same:state.hostPlaybackSession.video===pair.video&&state.hostPlaybackSession.audio===pair.audio,
    playing:!pair.video.paused&&!pair.audio.paused,errors:dockSelections})),{same:true,playing:true,errors:0});
  // Remote uses the same resolver with its own eight-leaf scope and fixed
  // exclusions. It cannot invoke Host primary navigation.
  await host.api('/api/session-users/add',{name:'Swipe visitor'});
  const remoteContext=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
  const client=new HttpClient(host.base);await client.request('/remote');
  await remoteContext.addCookies([...client.cookies].map(([name,value])=>({name,value,url:host.base})));
  await remoteContext.route('**/*',r=>new URL(r.request().url()).origin===host.base?r.continue():r.abort());
  const remote=await remoteContext.newPage();remote.on('pageerror',e=>errors.push(e.message));
  await remote.goto(host.base+'/remote');
  await remote.waitForFunction(()=>typeof state!=='undefined'&&state.data&&!state.remoteIdentityChecking);
  await remote.evaluate(async()=>{
    applyRemoteIdentity(await apiPost('/api/remote-identity/register',{name:'Swipe visitor',claim:true}));
    state.eventSource?.close();fetchState=async()=>{};
  });
  await remote.locator('#remote-identity-modal').waitFor({state:'hidden'});
  await fixedSwipe(remote,{remote:true,target:'#remote-request-search-tab',direction:-1});
  await remote.locator('#remote-request-search-tab').dispatchEvent('click',{detail:1});
  assert.equal(await remote.evaluate(()=>state.remoteRequestView),'search',
    'a fixed-origin boundary drag does not suppress subsequent tab activation');
  await fixedSwipe(remote,{remote:true,target:'.remote-request-head'});
  await fixedSwipe(remote,{remote:true,target:'#remote-search-local-tab'});
  await remote.locator('#remote-search-local-tab').dispatchEvent('click',{detail:1});
  assert.equal(await remote.evaluate(()=>state.remoteSearchMode),'local');
  await remote.locator('#remote-search-shared-tab').click();
  assert.equal(await remote.evaluate(()=>state.remoteSearchMode),'shared');
  await fixedSwipe(remote,{remote:true,target:'#remote-request-secondary-back'});
  await remote.locator('#remote-request-secondary-back').tap();
  assert.equal(await remote.evaluate(()=>state.remoteRequestView),'quick','a stationary Back tap retains its action');
  await remote.evaluate(()=>{activateRemoteRequestView('sources');activateRemoteSourcesMode('favorites');});
  for(const target of ['.remote-request-head','.remote-request-tabs-viewport','#remote-request-secondary-back',
    '#remote-sources-uids-tab']) await fixedSwipe(remote,{remote:true,target});
  await remote.locator('#sources-favlist-uid-input').focus();
  await fixedSwipe(remote,{remote:true,target:'#sources-favlist-uid-input'});
  await remote.evaluate(()=>document.activeElement.blur());
  await remote.evaluate(()=>activateRemoteRequestView('quick'));
  const remoteSequence=sequence.slice(0,-1);
  for(const expected of remoteSequence.slice(1)) assert.equal((await pass(1,expected,remote)).after,expected);
  assert.equal((await swipe(remote,{remote:true})).after,'request.sources.favorites');
  for(const expected of remoteSequence.slice(0,-1).reverse()) assert.equal((await pass(-1,expected,remote)).after,expected);
  assert.equal((await swipe(remote,{remote:true,direction:-1})).after,'request.quick');
  await remoteContext.close();
  assert.deepEqual(errors,[]);
});

for (const [name, engine] of Object.entries({chromium, webkit})) test(`${name}: landscape tablet touch routes and desktop pointer ownership [P3]`, {
  skip: process.platform !== 'linux', timeout: 120000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-tablet-subtab-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); }
    }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await engine.launch({headless: true});
  const context = await browser.newContext({viewport: {width: 1024, height: 768}, hasTouch: true});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (url.pathname === '/') {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="ios"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => state.hasValidStateResponse);
  assert.equal(await page.evaluate(() => BilikaraHostLayout.isPortrait()), false);
  await page.locator('[data-host-workspace="request"]').click();
  await page.evaluate(() => activateRequestSubview('quick'));
  await fixedSwipe(page, {target: '#workspace-request-heading'});
  assert.equal((await swipe(page)).after, 'request.search.shared');
  await page.locator('#shared-search-query').focus();
  await fixedSwipe(page, {target: '#shared-search-query'});
  assert.equal((await swipe(page)).after, 'request.search.local');
  await page.evaluate(() => {
    const cards = document.createElement('div');
    cards.id = 'tablet-page-owner'; cards.style.height = '64px';
    document.querySelector('[data-search-panel="local"]').append(cards);
    window.tabletPager = BilikaraResultPager.create(cards, {translate: t, rows: 0,
      renderItems: (items, _message, target = cards) => { target.textContent = items.join(' '); }});
    tabletPager.update({key: 'tablet-owner', items: ['first', 'second'], total: 2, pageSize: 1, hasMore: false});
  });
  assert.equal((await swipe(page, {target: '#tablet-page-owner'})).after, 'request.search.local');
  await page.waitForFunction(() => document.getElementById('tablet-page-owner').textContent === 'second');
  assert.equal((await swipe(page, {target: '#tablet-page-owner'})).after, 'request.search.local');
  await page.locator('[data-host-workspace="random"]').click();
  assert.equal(await page.locator('#gatcha-pool-config-toggle').isEnabled(), true);
  await fixedSwipe(page, {target: '#gatcha-pool-config-toggle', direction: -1});
  assert.equal(await page.locator('#gatcha-pool-config-modal').isVisible(), false);
  assert.equal((await swipe(page, {direction: -1})).after, 'request.sources.favorites',
    'landscape content space retains adjacent navigation when fixed tools are excluded');
  await page.locator('[data-host-workspace="random"]').click();
  await page.locator('#gatcha-pool-config-toggle').tap();
  await page.locator('#gatcha-pool-config-modal').waitFor({state: 'visible'});
  assert.equal((await swipe(page, {target: '#gatcha-pool-config-toggle', direction: -1})).after, 'request.random');
  await page.locator('#gatcha-pool-config-modal-close').click();
  await page.locator('#gatcha-pool-config-modal').waitFor({state: 'hidden'});
  await page.locator('[data-host-workspace="queue"]').click();
  await fixedSwipe(page, {target: '#workspace-queue-heading'});
  assert.equal((await swipe(page)).after, 'queue.history');
  await fixedSwipe(page, {target: '#workspace-history-heading', direction: -1});
  assert.equal((await swipe(page, {direction: -1})).after, 'queue.queue');
  assert.deepEqual(errors, []);

  // Touch-capable layouts do not turn mouse text selection into navigation.
  const mouseContext = await browser.newContext({viewport: {width: 1024, height: 768}, hasTouch: false});
  await mouseContext.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await mouseContext.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await mouseContext.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const desktop = await mouseContext.newPage();
  await desktop.goto(host.base); await desktop.waitForFunction(() => state.hasValidStateResponse);
  await desktop.evaluate(() => { activateHostWorkspace('request'); activateRequestSubview('quick'); });
  const heading = await desktop.locator('#workspace-request-heading').boundingBox();
  const x = Math.min(980, heading.x + heading.width - 24), y = heading.y + heading.height / 2;
  await desktop.mouse.move(x, y); await desktop.mouse.down();
  await desktop.mouse.move(x - 140, y + 2, {steps: 5}); await desktop.mouse.up();
  assert.equal(await desktop.evaluate(() => BilikaraHostSubTabs.current()), 'request.quick');
  const pointerSwipe = targetSelector => desktop.evaluate(targetSelector => {
    const target = document.querySelector(targetSelector), box = target.getBoundingClientRect();
    const panel = document.querySelector('[data-request-panel="quick"]');
    const sample = () => {
      const bounds = panel.getBoundingClientRect();
      return {route: BilikaraHostSubTabs.current(), transform: getComputedStyle(panel).transform,
        animations: panel.getAnimations().length, motion: document.documentElement.dataset.hostSubtabMotion || '',
        rect: [bounds.x, bounds.y, bounds.width, bounds.height], scroll: panel.scrollTop};
    };
    const initial = sample();
    const x = box.right - 24, y = box.y + box.height / 2;
    for (const [type, dx] of [['pointerdown', 0], ['pointermove', -140]])
      target.dispatchEvent(new PointerEvent(type, {bubbles: true, cancelable: true, pointerId: 62,
        pointerType: 'touch', isPrimary: true, button: 0, clientX: x + dx, clientY: y}));
    const during = sample();
    target.dispatchEvent(new PointerEvent('pointerup', {bubbles: true, pointerId: 62, pointerType: 'touch', isPrimary: true}));
    return {initial, during, route: BilikaraHostSubTabs.current()};
  }, targetSelector);
  const fixedPointer = await pointerSwipe('#workspace-request-heading');
  assert.deepEqual(fixedPointer.during, fixedPointer.initial, 'fixed pointer origin never previews or moves the content');
  assert.equal(fixedPointer.route, 'request.quick');
  await pointerSwipe('#request-quick-panel');
  assert.equal(await desktop.evaluate(() => BilikaraHostSubTabs.current()), 'request.search.shared');
});

for (const engine of [chromium,webkit]) test(engine.name()+' pager holds gesture ownership across loading, controls and cancellation',async t=>{
  const browser=await engine.launch();t.after(()=>browser.close());
  const page=await browser.newPage({hasTouch:true,viewport:{width:400,height:700}});
  await page.goto('data:text/html,' + encodeURIComponent('<section><h3>Resource</h3><div id="cards"></div></section><dialog>Options</dialog>'));
  for(const file of ['subtab-swipe.js','result-pagination.js']) await page.addScriptTag({path:path.join(root,'static',file)});
  await page.addStyleTag({content:'.result-page-viewport{height:240px}#cards{display:grid;grid-template-columns:1fr 1fr;gap:10px}.card{height:40px}'});
  const result=await page.evaluate(async()=>{
    const panel=document.querySelector('section'),grid=document.querySelector('#cards'),title=panel.querySelector('h3');
    let tabs=0, clicks=0;
    const items=['one','two','three'];
    const pager=BilikaraResultPager.create(grid,{translate:key=>key,reportError:message=>{throw Error(message);},
      renderItems:(entries,_message,target=grid)=>target.replaceChildren(...entries.map(text=>{
        const card=document.createElement('div');card.className='card';card.setAttribute('role','button');
        card.append(text,document.createElement('button'),document.createElement('input'));card.onclick=()=>clicks++;return card;
      }))});
    BilikaraSubTabSwipe.bind(panel,{scope:()=>'request',current:()=>'one',tree:()=>[{id:'one'},{id:'two'}],commit:()=>tabs++});
    const update=(loading, batch=items)=>pager.update({key:'songs',items:batch,pageSize:2,loading,hasMore:true});
    update(false);
    const viewport=grid.parentElement,card=grid.firstElementChild,button=card.querySelector('button');
    function touch(target,type,x,y=100){
      const p={identifier:3,clientX:x,clientY:y,target},e=new Event(type,{bubbles:true,cancelable:true});
      Object.defineProperties(e,{touches:{value:type==='touchend'?[]:[p]},changedTouches:{value:[p]}});
      target.dispatchEvent(e);return e.defaultPrevented;
    }
    const click=()=>card.dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true,detail:1}));
    touch(card,'touchstart',140);touch(card,'touchmove',142);touch(card,'touchend',142);click();
    touch(card,'touchstart',140);touch(card,'touchmove',123);touch(card,'touchend',123);
    const dragClick=click();await Promise.allSettled(grid.getAnimations().map(a=>a.finished));
    const controlMoves=[button,card.querySelector('input'),panel.querySelector('[data-page-input]')].map(n=>{
      touch(n,'touchstart',140);const moved=touch(n,'touchmove',60);touch(n,'touchend',60);return moved;
    });
    update(true);
    touch(viewport,'touchstart',180);
    update(false, [...items]);
    const busyOwned=touch(viewport,'touchmove',80);touch(viewport,'touchend',80);
    const clean=[];
    for(const reason of ['orientationchange','blur','modal','touchcancel']){
      touch(viewport,'touchstart',180);touch(viewport,'touchmove',100);
      const hadPreview=Boolean(grid.style.transform);
      if(reason==='modal') document.querySelector('dialog').showModal();
      else if(reason==='touchcancel') touch(viewport,'touchcancel',100);
      else dispatchEvent(new Event(reason));
      await Promise.resolve();
      clean.push(hadPreview && !grid.style.transform && !viewport.querySelector('.result-page-preview'));
      if(reason==='modal') document.querySelector('dialog').close();
      touch(viewport,'touchend',100);
    }
    touch(viewport,'touchstart',180);const vertical=touch(viewport,'touchmove',178,180);touch(viewport,'touchend',178,180);
    const pageBefore=panel.querySelector('.result-pager').dataset.page;
    const overTitle=()=>{touch(title,'touchstart',180);touch(title,'touchmove',80);touch(title,'touchend',80);return tabs;};
    const withCards=overTitle();
    pager.update({key:'none',items:[],pageSize:2,loading:false,hasMore:false});
    return {clicks,dragClick,controlMoves,busyOwned,clean,vertical,pageBefore,tabs:[withCards,overTitle()]};
  });
  assert.deepEqual(result,{clicks:1,dragClick:false,controlMoves:[false,false,false],
    busyOwned:true,clean:[true,true,true,true],vertical:false,pageBefore:'1',tabs:[0,1]});
});

test('real touches on the Remote\'s first page: a tap presses, a swipe across the same control changes the tab', {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-tap-swipe-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await chromium.launch();
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  const page = await context.newPage();
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
  await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  const cdp = await context.newCDPSession(page), submit = '#request-form button[type="submit"]';
  await page.evaluate(selector => { window.presses = 0; document.querySelector(selector).addEventListener('click', () => presses++); }, submit);
  // One finger, moved in small steps like a real one.
  const finger = async (selector, dx, dy = 0) => {
    await landed(page);
    const box = await page.locator(selector).boundingBox(), x = box.x + box.width * .7, y = box.y + box.height / 2;
    await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
    for (let step = 1; dx && step <= 8; step++) await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: x + dx * step / 8, y: y + dy * step / 8}]});
    await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
    await landed(page);
    await page.waitForTimeout(80);
    return page.evaluate(() => [state.remoteRequestView, presses, document.activeElement.id === 'url-input']);
  };
  assert.deepEqual(await finger(submit, 0), ['quick', 1, false], 'a tap presses the button');
  assert.deepEqual(await finger(submit, -9, 3), ['quick', 2, false], 'also one that slips a little');
  assert.deepEqual(await finger(submit, -190, 6), ['search', 2, false], 'a swipe changes the tab and presses nothing');
  await page.evaluate(() => activateRemoteRequestView('quick'));
  assert.deepEqual(await finger('#url-input', -190, 6), ['search', 2, false], 'and neither opens the keyboard');
  await page.evaluate(() => activateRemoteRequestView('quick'));
  assert.deepEqual(await finger('#url-input', 0), ['quick', 2, true], 'a tap starts typing');
  assert.deepEqual(await finger('#url-input', -190, 6), ['quick', 2, true], 'there the finger belongs to the text');
});

// Phones show one row of tabs. It has to stand still where it belongs, and to go with the finger to another level.
for (const [client, engine] of [['host', chromium], ['host', webkit], ['remote', chromium]]) test(`${engine.name()} ${client}: the row of tabs keeps its place when a level opens and follows a swipe between levels`, {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-tab-levels-')), remote = client === 'remote';
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await engine.launch();
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: 'no-preference'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (remote ? '/remote' : '/'));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && window.BilikaraTabMotion);
  if (remote) {
    await page.locator('#remote-identity-input').fill('Phone'); await page.keyboard.press('Enter');
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  } else await page.locator('[data-android-page="request"]').click();
  const view = (name, mode) => page.evaluate(({name, mode, remote}) => {
    if (remote) { if (mode) state.remoteSearchMode = mode; activateRemoteRequestView(name); } else { activateRequestSubview(name); if (mode) activateSearchMode(mode); }
  }, {name, mode, remote});
  const data = remote ? 'data-remote-request-view' : 'data-request-view', modes = remote ? 'data-remote-search-mode' : 'data-search-mode';
  // A level that opens on its last tab: the tab comes in from beyond the row, and the row must not follow it there.
  await view('search', 'local'); await view('quick');
  const opened = await page.evaluate(async ({data, modes}) => {
    const shown = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length), scrolled = [];
    shown(`button[${data}="search"]`).click();
    for (let n = 0; n < 40; n++) { await new Promise(done => requestAnimationFrame(done)); const row = shown(`[${modes}="local"]`)?.parentElement; if (row) scrolled.push(row.scrollLeft); }
    return Math.max(...scrolled);
  }, {data, modes});
  assert.equal(opened, 0, 'the row stands where it belongs');
  // One finger over the page, without letting go: what the visible row of tabs shows.
  const hold = share => page.evaluate(({share, remote, data, modes}) => {
    const area = remote ? [...elements.remoteRequestViewPanels].find(node => !node.hidden) : document.querySelector('#host-workspace-request');
    const box = area.getBoundingClientRect(), y = box.y + Math.min(20, box.height / 2), start = share < 0 ? 40 : innerWidth - 40;
    const width = remote ? document.querySelector('.request-panel').getBoundingClientRect().width : innerWidth;
    window.touch = (type, x) => {
      const touches = [{identifier: 1, target: area, clientX: x, clientY: y}], event = new Event(type, {bubbles: true, cancelable: true});
      Object.defineProperties(event, {touches: {value: type === 'touchend' ? [] : touches}, changedTouches: {value: touches}}); area.dispatchEvent(event);
    };
    window.at = share => { touch('touchmove', start - share * width); return look(); };
    const look = () => {
      const twin = document.querySelector(remote ? '.remote-request-tabs-viewport > [data-subtab-picture]' : '#android-request-tabs > [data-subtab-picture]');
      const row = twin || document.querySelector(remote ? '.remote-request-tabs-viewport' : '#android-request-tabs'), block = row.querySelector('.tab-motion-block')?.getBoundingClientRect();
      const tab = name => { const node = [...row.querySelectorAll(name)].find(node => node.getClientRects().length); return node && {x: node.getBoundingClientRect().x, color: getComputedStyle(node).color, opacity: Number(node.style.opacity || 1)}; };
      const own = [...document.querySelectorAll(`button[${modes}]`)].find(node => node.getClientRects().length && !node.closest('[data-subtab-picture]'));
      return {twin: Boolean(twin), block: block && block.x, quick: tab(`[${data}="quick"]`), search: tab(`button[${data}="search"]`), shared: tab(`[${modes}="shared"]`), local: tab(`[${modes}="local"]`), own: own && Number(own.style.opacity || 1)};
    };
    touch('touchstart', start); at(Math.sign(share) * .06);
    return at(share);
  }, {share, remote, data, modes});
  const move = share => page.evaluate(share => at(share), share), drop = async () => {
    await page.evaluate(() => touch('touchend', 0)); await landed(page);
    await page.waitForFunction(() => !document.querySelector('.tab-motion-block, [data-tab-motion]'));
    return page.evaluate(({remote}) => ({at: remote ? [state.remoteRequestView, state.remoteSearchMode] : [state.requestSubview, state.searchMode],
      styled: [...document.querySelectorAll('[role="tab"], .request-mode-back, .remote-request-secondary-back')].filter(node => node.style.color || node.style.opacity || node.style.transform).length}), {remote});
  };
  const channels = color => color.match(/[\d.]+/g).slice(0, 3).map(Number), distance = (one, other) => Math.hypot(...channels(one).map((value, index) => value - channels(other)[index]));

  // Within a level the words change their color with the block below them.
  await view('search', 'shared');
  const few = await hold(.1), half = await move(.5), most = await move(.9);
  assert.ok(few.block < half.block && half.block < most.block, 'the block goes with the finger');
  for (const [name, way] of [['shared', 1], ['local', -1]]) {
    const start = way > 0 ? few : most, end = way > 0 ? most : few, whole = distance(start[name].color, end[name].color);
    assert.ok(whole > 40, `${name}: ${start[name].color} ${end[name].color}`);
    assert.ok(Math.abs(distance(start[name].color, half[name].color) / whole - .5) < .1, `${name}: half of the way, half of the color`);
  }
  assert.deepEqual(await drop(), {at: ['search', 'local'], styled: 0});

  // Back to the common tabs: they come in while their block goes from the view that is left to the new one.
  await view('search', 'shared');
  const early = await hold(-.1), later = await move(-.7);
  assert.ok(early.twin && later.twin);
  assert.ok(early.own > .5 && early.quick.opacity === 0, JSON.stringify(early));
  assert.ok(later.own === 0 && later.quick.opacity === 1, JSON.stringify(later));
  const share = (later.search.x - later.block) / (later.search.x - later.quick.x);
  assert.ok(Math.abs(share - .7) < .03, `the block is where the finger is: ${share}`);
  // A finger that turns back brings everything back.
  await move(-.2); await move(-.04);
  assert.deepEqual(await drop(), {at: ['search', 'shared'], styled: 0});
  await hold(-.5);
  assert.deepEqual(await drop(), {at: ['quick', 'shared'], styled: 0});
  assert.ok(await page.locator(`button[${data}="quick"]`).isVisible());
  // And the other way: the block of the common tabs goes first, then the row opens.
  const deeper = await hold(.5);
  assert.ok(!deeper.twin && Math.abs((deeper.block - deeper.quick.x) / (deeper.search.x - deeper.quick.x) - .5) < .03, JSON.stringify(deeper));
  // The page beside it has no row of tabs of its own.
  assert.equal(await page.evaluate(modes => [...document.querySelectorAll(`[data-subtab-picture] button[${modes}]`)].filter(node => node.getClientRects().length).length, modes), 0);
  assert.deepEqual(await drop(), {at: ['search', 'shared'], styled: 0});
  assert.ok(await page.locator(`[${modes}="shared"]`).isVisible());
  assert.deepEqual(errors, []);
});

// A dialog with a row of tabs answers the same swipe as a page with one.
for (const client of ['host', 'remote']) test(`in the dialogs of the ${client} a swipe changes the tab`, {skip: process.platform !== 'linux', timeout: 90000}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-dialog-swipe-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await webkit.launch();
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: 'no-preference'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (client === 'remote' ? '/remote' : '/'));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && window.BilikaraSubTabSwipe);
  if (client === 'remote') {
    await page.locator('#remote-identity-input').fill('Phone'); await page.keyboard.press('Enter');
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
  // From the middle of `from`: what the finger does, and which tab is chosen then.
  const drag = (row, from, dx, {hold = false, track = []} = {}) => page.evaluate(({row, from, dx, hold, track}) => {
    const target = [...document.querySelectorAll(from)].find(n => n.getClientRects().length), box = target.getBoundingClientRect();
    const x = box.x + box.width / 2, y = box.y + Math.min(20, box.height / 2);
    const emit = (type, x, y) => {
      const touch = [{identifier: 1, target, clientX: x, clientY: y}], event = new Event(type, {bubbles: true, cancelable: true});
      Object.defineProperties(event, {touches: {value: type === 'touchend' ? [] : touch}, changedTouches: {value: touch}});
      target.dispatchEvent(event);
    };
    const parts = track.map(selector => target.querySelector(selector)), left = parts.map(node => node.getBoundingClientRect().left);
    emit('touchstart', x, y); emit('touchmove', x + dx / 4, y + 1); emit('touchmove', x + dx, y + 2);
    const held = parts.map((node, i) => node.getBoundingClientRect().left - left[i]);
    if (!hold) emit('touchend', x + dx, y + 2);
    const tabs = [...document.querySelectorAll(`${row} button`)].filter(n => n.getClientRects().length);
    return {held, chosen: tabs.findIndex(tab => tab.getAttribute('aria-selected') === 'true')};
  }, {row, from, dx, hold, track});
  const settled = () => page.waitForFunction(() => document.getAnimations().every(a => a.playState !== 'running' || a.effect.getTiming().iterations === Infinity));

  // Rating: the song that plays and the one before it.
  await page.evaluate(() => {
    const song = (id, title) => ({id, play_id: id, bvid: 'BV1xx411c7mD', title, display_title: title, requester_name: 'Singer', owner_name: 'UP', cache_status: 'ready', cache_message: ''});
    openRatingPrompt(song('a', 'Now'), {manual: true});
    state.ratingPromptItems = {current: song('a', 'Now'), previous: song('b', 'Before')};
    renderRatingPromptContent();
  });
  await settled();
  const content = '.rating-modal [data-rating-content]';
  assert.equal((await drag('.rating-tabs', content, 0)).chosen, 1);
  const back = await drag('.rating-tabs', content, 120, {track: ['.rating-cover', '.rating-song-title', '.rating-stars', '.song-detail-cover']});
  const [cover, title, stars, coverBox] = back.held;
  assert.ok(cover > 0 && title === cover, 'the cover and title move with the finger');
  assert.equal(stars, 0, 'a drag must not displace the stars');
  assert.equal(coverBox, cover, 'the clipping frame travels with the artwork');
  assert.equal(back.chosen, 0);
  await settled();
  assert.equal((await drag('.rating-tabs', content, 120)).chosen, 0, 'there is nothing before the first tab');
  await settled();
  // Across a star it is a swipe as well, and it gives no rating.
  const score = await page.evaluate(() => state.ratingPromptScore);
  assert.equal((await drag('.rating-tabs', '.rating-stars button', -120)).chosen, 1);
  assert.equal(await page.evaluate(() => state.ratingPromptScore), score);
  await settled();
  assert.equal(await page.locator(content).evaluate(node => node.style.transform), '', 'nothing stays moved');
  await page.evaluate(() => closeRatingPrompt());
  await page.locator('.rating-modal').waitFor({state: 'detached'});

  // The pool: its slider keeps the finger.
  await page.evaluate(() => elements.gatchaPoolConfigToggle.click());
  const tabs = '[data-gatcha-scope-tabs]';
  await page.locator(`${tabs} button`).first().waitFor();
  await settled();
  const personal = '[data-gatcha-personal-pool]';
  assert.equal((await drag(tabs, `${personal} input[type="range"]`, -120)).chosen, 0);
  const count = await page.locator(`${tabs} button`).count();
  assert.ok(count > 1);
  assert.equal((await drag(tabs, `${personal} h3, ${personal} .selection-option-list`, -120)).chosen, 1);
  await settled();
  assert.equal((await drag(tabs, '[data-gatcha-scope-panel]', 120)).chosen, 0);
  await settled();

  if (client === 'host') {
    await page.evaluate(() => { document.getElementById('gatcha-pool-config-modal').classList.add('hidden'); BilikaraCast.show('devices'); });
    await page.locator('#cast-modal .cast-card').waitFor();
    await settled();
    assert.equal((await drag('.cast-views', '#cast-dlna-entry', -120)).chosen, 1);
    await settled();
    assert.equal((await drag('.cast-views', '#cast-dlna-entry', 120)).chosen, 0);
  }
  assert.deepEqual(errors, []);
});
