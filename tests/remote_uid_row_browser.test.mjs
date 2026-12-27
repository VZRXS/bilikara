// G14 (user decision A): Remote source UID rows keep the input, add/fetch and
// manual-refresh actions on one shared row. At 360px English the input keeps
// 128px and action labels may wrap to two lines at 16px inside the unchanged
// 44px control; wider English and Chinese/Japanese labels stay single-line.
// Rendered geometry only: physical devices and system font scaling are separate.
import assert from 'node:assert/strict';
import {mkdtempSync,readFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test,{before} from 'node:test';
import {chromium,webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost,isolatedEnvironment} from './native_host_support.mjs';

const nativeAvailable = process.platform === 'linux' || Boolean(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY);
let binary;
before(async()=>{if(nativeAvailable)binary=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});

const forms={
  uids:{form:'#sources-follow-uid-form',input:'#sources-follow-uid-input',
    buttons:['#sources-add-follow-uid-button','#refresh-gatcha-cache-button']},
  favorites:{form:'#sources-favlist-pull-form',input:'#sources-favlist-uid-input',
    buttons:['#sources-pull-favlist-button']},
};
// Every label the Remote assigns to these buttons, idle and busy. The source UID
// Add action uses the request-specific search.adding; the shared gatcha.adding
// label also serves resort/backup/confirmation actions and remains unchanged.
const labels={
  '#sources-add-follow-uid-button':['gatcha.add','search.adding','gatcha.pulling'],
  '#refresh-gatcha-cache-button':['gatcha.refresh','gatcha.refreshing','gatcha.pulling'],
  '#sources-pull-favlist-button':['gatcha.pullFavlist','gatcha.pulling'],
};

async function open(t,engine) {
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-remote-uid-row-'));
  let host,browser;
  t.after(async()=>{
    try { await browser?.close(); }
    finally {
      try { await host?.close(); }
      finally { rmSync(home,{recursive:true,force:true,maxRetries:5}); }
    }
  });
  host=await RunningHost.start(binary,home,[home,path.join(root,'static')],isolatedEnvironment(home),true);
  await host.api('/api/session-users/add',{name:'Fixture singer'});
  browser=await engine.launch();
  const context=await browser.newContext({viewport:{width:360,height:740},hasTouch:true});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>{localStorage.setItem('bilikara.update.automatic','false');localStorage.setItem('bilikara.ui.language','en');});
  await context.route('**/*',route=>new URL(route.request().url()).origin===host.base?route.continue():route.abort());
  const page=await context.newPage(),errors=[];page.on('pageerror',error=>errors.push(error.message));
  t.after(()=>assert.deepEqual(errors,[]));
  await page.goto(host.base+'/remote');
  await page.waitForFunction(()=>typeof state!=='undefined'&&state.data?.session_user_entries?.length);
  await page.locator('#remote-identity-input').fill('UID row tester');await page.locator('#remote-identity-submit').click();
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  // Keep server snapshots from re-rendering labels between assignment and measurement.
  await page.evaluate(()=>{state.eventSource?.close();});
  await page.locator('[data-remote-request-view="sources"]').click();
  return page;
}

async function settle(page) {
  await page.evaluate(async()=>{
    await document.fonts.ready;
    await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    // Tabs that have just opened come in from the side.
    await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished));
  });
}

async function sampleResultSwipe(list, direction) {
  return list.evaluate(async (outgoing, direction) => {
    const viewport = outgoing.closest('.result-page-viewport');
    const card = outgoing.querySelector('.search-result-item');
    card.scrollIntoView({block:'center', behavior:'instant'});
    const rect = card.getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + rect.height / 2;
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    function touch(type, dx) {
      const point = {identifier:1, clientX:x + dx, clientY:y};
      const event = new Event(type, {bubbles:true, cancelable:true});
      Object.defineProperties(event, {
        touches:{value:type === 'touchend' ? [] : [point]}, changedTouches:{value:[point]},
      });
      card.dispatchEvent(event);
    }
    const origin = outgoing.getBoundingClientRect().left;
    touch('touchstart', 0);
    touch('touchmove', direction * 80);
    await frame();
    const incoming = viewport.querySelector('.result-page-preview');
    if (!incoming) throw new Error('swipe did not reveal the adjacent results');
    function positions() {
      return {old:outgoing.getBoundingClientRect().left - origin, next:incoming.getBoundingClientRect().left - origin,
        busy:outgoing.getAttribute('aria-busy') === 'true'};
    }
    const drag = positions(), frames = [];
    touch('touchend', direction * 80);
    // The settle motion lasts 180ms, which a loaded runner can spend between
    // two frames. Both pages run it at a fifth of the speed, so real frames
    // show it; what they must show stays the same.
    const motions = [outgoing, incoming].flatMap(node => node.getAnimations());
    if (motions.length !== 2) throw new Error('both pages settle with a motion');
    for (const motion of motions) motion.updatePlaybackRate(.2);
    const deadline = performance.now() + 2500;
    while (incoming.isConnected && performance.now() < deadline) {
      await frame();
      if (incoming.isConnected) frames.push(positions());
    }
    return {drag, frames, pageWidth:outgoing.clientWidth, finished:!incoming.isConnected};
  }, direction);
}

for (const engine of [chromium, webkit]) test(`${engine.name()} Remote result pages slide together after touch release [UR-034]`, {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const page = await open(t, engine);
  await page.waitForFunction(() => state.followBrowseData && !state.followBrowseLoading);
  await page.evaluate(() => {
    const items = Array.from({length:36}, (_, i) => ({
      bvid:'BV' + String(i + 1).padStart(10,'0'), title:'Song ' + (i + 1),
      url:'https://www.bilibili.com/video/BV' + String(i + 1).padStart(10,'0'),
    }));
    state.followBrowseSelectedUid = '901';
    state.followBrowseData = {owners:[{uid:'901',name:'Fixture owner',count:items.length}], items, matched_count:items.length, has_more:false};
    state.followBrowseLoading = false;
    renderSourcesFollowBrowse();
  });
  const list = page.locator('#sources-follow-results');
  const pager = page.locator('#remote-sources-uids-panel .result-pager:visible');
  await list.locator('.search-result-item').first().waitFor();
  for (const direction of [-1, 1]) {
    const {drag, frames, pageWidth, finished} = await sampleResultSwipe(list, direction);
    assert.ok(finished && drag.old * direction > 20);
    assert.ok(frames.some(f => f.busy), 'sampled a pending commit');
    assert.ok(frames.some(f => (f.old - drag.old) * direction > 15), 'outgoing page continues sliding after release');
    const stride = drag.next - drag.old;
    let last = drag.old;
    for (const f of frames) {
      assert.ok((f.old - last) * direction >= -1, 'outgoing page jumped back during commit');
      const separation = f.next - f.old;
      assert.ok(Math.abs(separation) >= pageWidth - 1, 'incoming and outgoing page surfaces overlap');
      assert.ok(Math.abs(separation / stride - 1) <= 0.01, 'page progress differs by more than 1% of a turn');
      last = f.old;
    }
    assert.equal(await pager.getAttribute('data-page'), direction < 0 ? '2' : '1');
  }
});

test('phone Remote shows complete primary and Japanese search tab labels [UR-019]', {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const page = await open(t, chromium);
  const back = page.locator('#remote-request-secondary-back');
  const strip = page.locator('.remote-request-tabs-viewport');
  for (const width of [360, 393, 320]) {
    await page.setViewportSize({width, height: 740});
    for (const language of ['en', 'ja', 'zh']) {
      await page.evaluate(language => setLanguage(language), language);
      if (await back.isVisible()) await back.click();
      const checkLabels = async () => {
        await settle(page);
        const clipped = await strip.evaluate(view => {
          const clip = view.getBoundingClientRect();
          const panel = view.closest('.request-panel').getBoundingClientRect();
          const left = Math.max(clip.left, panel.left, 0);
          const right = Math.min(clip.right, panel.right, document.documentElement.clientWidth);
          return [...view.querySelectorAll('button')].filter(button => button.getClientRects().length)
            .filter(button => {
              const box = button.getBoundingClientRect(), label = document.createRange();
              label.selectNodeContents(button);
              return box.height !== 48 || parseFloat(getComputedStyle(button).fontSize) !== 16
                || [...label.getClientRects()].some(r => r.left < left - 1 || r.right > right + 1
                  || r.top < box.top || r.bottom > box.bottom);
            }).map(button => button.textContent.trim());
        });
        assert.deepEqual(clipped, [], language + ' at ' + width);
      };
      await checkLabels();
      if (language === 'en' && width === 320) {
        // Also exercise the wider Linux system font on hosts with different defaults.
        const font = readFileSync(path.join(root, 'tests/fixtures/fonts/dejavu-sans-bold-navigation.woff2'));
        const style = await page.addStyleTag({content: `
          @font-face { font-family: NavigationFixture; font-weight: 700; src: url(data:font/woff2;base64,${font.toString('base64')}); }
          #remote-request-primary-tabs > button { font-family: NavigationFixture; }
        `});
        const loaded = await page.evaluate(async () => (await document.fonts.load('700 16px NavigationFixture')).length);
        assert.equal(loaded, 1);
        await checkLabels();
        await style.evaluate(node => node.remove());
      }
      await page.locator('#remote-request-search-tab').click();
      await checkLabels();
    }
  }
});

test('Remote source pager keeps the range and total visible beside four arrows [UR-020]', {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const page = await open(t, chromium);
  const pager = page.locator('#remote-sources-uids-panel .result-pager:visible');
  await pager.waitFor({state: 'visible'});
  // The counts end where the cards end. Below 390px that leaves no room for the
  // two outer arrows; the page number still reaches every page.
  for (const width of [393, 390, 389, 375, 374]) {
    await page.setViewportSize({width, height: 844});
    const arrows = pager.locator('[data-page-action]:visible');
    assert.equal(await arrows.count(), width < 390 ? 2 : 4);
    assert.equal(await pager.locator('input').isVisible(), true, 'the page number stays at ' + width);
    for (const arrow of await arrows.all()) {
      const box = await arrow.boundingBox();
      assert.deepEqual([box.width, box.height], [44, 44]);
    }
    for (const language of ['ja', 'zh', 'en']) {
      await page.evaluate(value => setLanguage(value), language);
      for (const action of ['next', 'previous']) {
        await settle(page);
        const labels = await pager.evaluate(row => {
          return [...row.querySelectorAll('.result-pager-count, .result-pager-items-total')].map(cell => {
            const visible = cell.querySelector('[aria-hidden="true"]') || cell;
            const text = document.createRange();
            text.selectNodeContents(visible);
            return {label: visible.textContent, fits: text.getBoundingClientRect().width <= cell.getBoundingClientRect().width + 0.1};
          });
        });
        for (const {label, fits} of labels) assert.ok(label && fits, language + ' at ' + width + ': ' + label);
        await pager.locator('[data-page-action="' + action + '"]').click();
      }
    }
  }
});

// Assign each candidate label and measure synchronously, then restore the
// rendered text. Busy labels come from the same translation keys the Remote uses.
function measure(page,spec) {
  return page.evaluate(({spec,labels})=>{
    const box=node=>{const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height};};
    const input=document.querySelector(spec.input),form=document.querySelector(spec.form);
    const lines=node=>{
      const range=document.createRange();range.selectNodeContents(node);
      const tops=[];
      for(const rect of range.getClientRects()){
        if(rect.width<1)continue;
        if(!tops.some(top=>Math.abs(top-rect.top)<2))tops.push(rect.top);
      }
      return {count:tops.length,text:box(range)};
    };
    const sample=(button,text)=>{
      const original=button.textContent;
      if(text!==undefined)button.textContent=text;
      const style=getComputedStyle(button),measured=lines(button);
      const result={label:button.textContent,box:box(button),height:button.getBoundingClientRect().height,
        fontSize:style.fontSize,lineHeight:style.lineHeight,lines:measured.count,text:measured.text,
        scroll:[button.scrollWidth,button.clientWidth,button.scrollHeight,button.clientHeight]};
      if(text!==undefined)button.textContent=original;
      return result;
    };
    const buttons=spec.buttons.map(selector=>{
      const button=document.querySelector(selector);
      return {selector,rendered:sample(button),labels:labels[selector].map(key=>sample(button,t(key)))};
    });
    return {lang:document.documentElement.lang,viewport:innerWidth,form:box(form),input:box(input),
      inputMin:getComputedStyle(input).minWidth,buttons};
  },{spec,labels});
}

function check(value,{twoLine,englishMinimum}) {
  const context=JSON.stringify(value);
  const centre=box=>(box.top+box.bottom)/2;
  if(englishMinimum)assert.ok(value.input.width>=128,'English UID input keeps 128px: '+context);
  else assert.ok(value.input.width>0,context);
  for(const button of value.buttons){
    // One row: input and every action share a centre line and do not stack.
    assert.ok(Math.abs(centre(button.rendered.box)-centre(value.input))<=1,'UID row stays on one line: '+context);
    assert.ok(button.rendered.box.left>=value.input.right-0.5,'actions follow the input on its row: '+context);
    assert.ok(button.rendered.box.right<=value.form.right+0.5,'actions stay inside the form: '+context);
    for(const sample of [button.rendered,...button.labels]){
      const detail=button.selector+' '+JSON.stringify(sample);
      assert.equal(sample.height,44,'44px control height: '+detail);
      assert.equal(sample.fontSize,'16px','ordinary 16px action text: '+detail);
      assert.ok(sample.lines>=1&&sample.lines<=(twoLine?2:1),(twoLine?'at most two lines: ':'single line: ')+detail);
      const [scrollWidth,clientWidth,scrollHeight,clientHeight]=sample.scroll;
      assert.ok(scrollWidth<=clientWidth&&scrollHeight<=clientHeight,'label does not overflow its control: '+detail);
      // Only a busy word on the narrowest two-action row may use the 4px inset.
      const clear=twoLine&&!['Add','Manual update','Fetch favorites'].includes(sample.label)?3.5:6;
      assert.ok(sample.text.left-sample.box.left>=clear&&sample.box.right-sample.text.right>=clear,'words keep clear of the control edge: '+detail);
      assert.ok(sample.text.left>=sample.box.left-0.5&&sample.text.right<=sample.box.right+0.5
        &&sample.text.top>=sample.box.top-0.5&&sample.text.bottom<=sample.box.bottom+0.5,'text box stays inside the control: '+detail);
    }
  }
}

test('Remote stays on the owner list after adding an owner that is already followed',{skip:!nativeAvailable,timeout:90000},async t=>{
  const page=await open(t,chromium);
  await page.waitForFunction(()=>state.followBrowseData&&!state.followBrowseLoading);
  await page.route('**/api/gatcha/uids/preview',route=>route.fulfill({json:{ok:true,data:{uid:'42',name:'Fixture UP',already_followed:true,cache_mode:'incremental'}}}));
  await page.route('**/api/gatcha/uids/add',route=>route.fulfill({json:{ok:true,data:{uid:'42',queued:true,duplicate:false}}}));
  await page.route(/\/api\/gatcha\/browse(?:\?|$)/,route=>route.fulfill({json:{ok:true,data:{owners:[{uid:'42',name:'Fixture UP',count:1}],
    selected_uid:new URL(route.request().url()).searchParams.get('uid')||'',query:'',items:[],matched_count:0,has_more:false,next_offset:0}}}));
  await page.locator('#sources-follow-uid-input').fill('42');
  await page.locator('#sources-add-follow-uid-button').click();
  await page.locator('#duplicate-request-confirm').click();
  await page.waitForFunction(()=>state.followBrowseData.owners.length===1&&!state.followBrowseLoading&&!state.gatchaUidSaving);
  assert.equal(await page.evaluate(()=>state.followBrowseSelectedUid),'');
  assert.equal(await page.locator('#sources-follow-grid [data-uid="42"]').isVisible(),true);
});

for(const engine of [chromium,webkit])test(`${engine.name()} Remote UID rows keep one row with readable English inputs [G14]`,
  {skip:!nativeAvailable,timeout:120000},async t=>{
    const page=await open(t,engine);
    const scenarios=[
      {width:360,language:'en',twoLine:true,englishMinimum:true},
      {width:375,language:'en',twoLine:true,englishMinimum:true},
      {width:393,language:'en',twoLine:false,englishMinimum:true},
      {width:520,language:'en',twoLine:false,englishMinimum:true},
      {width:1024,language:'en',twoLine:false,englishMinimum:true},
      {width:360,language:'zh',twoLine:false,englishMinimum:false},
      {width:360,language:'ja',twoLine:false,englishMinimum:false},
    ];
    const recorded=[];
    for(const scenario of scenarios){
      await page.setViewportSize({width:scenario.width,height:740});
      await page.evaluate(language=>setLanguage(language),scenario.language);
      for(const [mode,spec] of Object.entries(forms)){
        await page.locator(`[data-remote-sources-mode="${mode}"]`).click();
        await page.locator(spec.form).waitFor({state:'visible'});
        await page.locator(spec.form).scrollIntoViewIfNeeded();
        await settle(page);
        const value=await measure(page,spec);
        assert.equal(value.lang,scenario.language==='zh'?'zh-CN':scenario.language);
        assert.equal(value.viewport,scenario.width);
        check(value,scenario);
        recorded.push({...scenario,mode,input:Math.round(value.input.width),
          buttons:value.buttons.map(button=>({id:button.selector,lines:button.rendered.lines,width:Math.round(button.rendered.box.width)}))});
      }
    }
    // Real busy states rendered by the Remote itself at the narrowest row.
    // The UID Add action shows search.adding in all three languages.
    const adding={en:'Adding…',zh:'添加中…',ja:'追加中…'};
    const sharedAdding={en:'Processing…',zh:'处理中…',ja:'処理中…'};
    await page.setViewportSize({width:360,height:740});
    for(const language of ['en','zh','ja']){
      await page.evaluate(language=>setLanguage(language),language);
      assert.equal(await page.evaluate(()=>t('search.adding')),adding[language]);
      assert.equal(await page.evaluate(()=>t('gatcha.adding')),sharedAdding[language],'the shared gatcha.adding label is unchanged');
      for(const [mode,spec] of Object.entries(forms)){
        await page.locator(`[data-remote-sources-mode="${mode}"]`).click();
        await page.locator(spec.form).waitFor({state:'visible'});
        await page.evaluate(mode=>{
          if(mode==='uids'){state.gatchaUidSaving=true;state.gatchaRefreshSaving=true;renderSourcesFollowBrowse();}
          else state.gatchaFavlistSaving=true;
          renderSourceManagementControls();
        },mode);
        await settle(page);
        const value=await measure(page,spec);
        for(const button of value.buttons)assert.equal(button.rendered.box.height,44);
        const expected=await page.evaluate(mode=>mode==='uids'?[t('search.adding'),t('gatcha.refreshing')]:[t('gatcha.pulling')],mode);
        assert.deepEqual(value.buttons.map(button=>button.rendered.label),expected,'the Remote rendered its busy labels');
        if(mode==='uids'){
          assert.equal(value.buttons[0].rendered.label,adding[language],'UID Add busy uses search.adding');
          assert.notEqual(value.buttons[0].rendered.label,sharedAdding[language],'UID Add busy no longer uses gatcha.adding');
        }
        check(value,{twoLine:language==='en',englishMinimum:language==='en'});
        await page.evaluate(mode=>{
          if(mode==='uids'){state.gatchaUidSaving=false;state.gatchaRefreshSaving=false;renderSourcesFollowBrowse();}
          else state.gatchaFavlistSaving=false;
          renderSourceManagementControls();
        },mode);
      }
    }
    t.diagnostic(JSON.stringify(recorded));
  });
