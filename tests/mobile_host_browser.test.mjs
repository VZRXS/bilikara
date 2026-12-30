import {assertFocusBoundary} from './browser/focus_boundary.mjs';
import {openCastMenu,openHostSettingControl} from './browser/host_tool_navigation.mjs';
// Browser presentation evidence over an actual isolated Rust Host. The iOS
// HTML marker is a transport fixture; this does not run UIKit or WKWebView.
// Flow: shared Host -> mobile pages/settings/search -> bounded controls with
// live media, drafts and pending-operation guards preserved.
import {watchStateReload} from './browser_state_reload.mjs';
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root,runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {atRest} from './browser/input.mjs';

const unavailable = process.platform !== 'linux' && 'Linux browser presentation; iOS device/Simulator evidence is separate';
let alpha, desktop;
before(async () => {
  if (unavailable) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  desktop = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
}, {timeout:300000});

async function open(t, platform, {keyboard = false, media = false, expectedHttpErrors = [], channel = '', nativeDock = false, userAgent} = {}) {
  const home = mkdtempSync(path.join(tmpdir(),'bilikara-mobile-ui-'));
  let host, browser;
  t.after(async()=>{
    // Keep the Host and its data alive until all browser polling has stopped.
    try { if (browser) await browser.close(); }
    finally { try { if (host) await host.close(); } finally { rmSync(home,{recursive:true,force:true}); } }
  });
  const mediaFiles=[];
  if(media)for(const [source,name]of [['video-reordered-start.mp4','video.mp4'],['audio.m4a','audio.m4a']]){
    // The tiny cache-validation fixtures are one frame / one second. Their
    // natural EOS can legitimately replace the player during navigation.
    // Keep real media alive for this UI contract, matching Native Alpha's 90s.
    const target=path.join(home,name);
    const built=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y','-stream_loop','-1','-i',path.join(root,'tests/fixtures/bbdown',source),'-t','90','-c','copy','-movflags','+faststart',target],process.env,30000);
    assert.equal(built.status,0,built.stderr);mediaFiles.push(target);
  }
  host = await RunningHost.start(platform === 'desktop' ? desktop : alpha,home,platform === 'desktop'
    ? ['--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')]
    : [home,path.join(root,'static'),...mediaFiles],isolatedEnvironment(home),platform !== 'desktop');
  if (!media) await host.api('/api/session-users/add',{name:'Mobile singer'});
  const requestedEngine = process.env.BILIKARA_MOBILE_UI_ENGINE;
  assert.ok(!requestedEngine || ['chromium','webkit'].includes(requestedEngine), 'explicit supported Linux browser');
  browser = await (requestedEngine ? {chromium,webkit}[requestedEngine] : platform === 'ios' ? webkit : chromium).launch({headless:true});
  const context = await browser.newContext({viewport:platform === 'desktop' ? {width:700,height:600} : {width:393,height:844},hasTouch:true, userAgent});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(({keyboard,nativeDock})=>{
    if (nativeDock) {
      window.nativeDockRequests = [];
      window.BilikaraIosPlatform = {syncDock: async data => {window.nativeDockRequests.push(data);if(nativeDock === "unavailable") throw new Error("ios_platform_failed");return {height:83};}};
    }
    localStorage.setItem('bilikara.update.automatic','false');
    if (keyboard) {
      const viewport = Object.assign(new EventTarget(),{height:innerHeight,offsetTop:0,scale:1});
      Object.defineProperty(window,'visualViewport',{configurable:true,value:viewport});
    }
  },{keyboard,nativeDock});
  await context.route('**/*',async route=>{
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if ((platform === 'ios' || channel) && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      let body = await response.text();
      if (platform === 'ios') body = body.replace('data-host-platform="android"','data-host-platform="ios"');
      if (channel) body = body.replace('<html ', `<html data-host-channel="${channel}" `);
      return route.fulfill({response,body});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [], consoleErrors = [], localHttpErrors = [];
  page.on('response',response=>{
    const url=new URL(response.url());
    if (url.origin===host.base && response.status()>=400 && !expectedHttpErrors.includes(url.pathname)) {
      localHttpErrors.push(`${url.pathname}: ${response.status()}`);
    }
  });
  const reloadWithState = watchStateReload(page, browser.browserType().name(), host.base, error => errors.push(error.message));
  page.on('console',message=>{if (['error','warning'].includes(message.type())) consoleErrors.push(message.text());});
  await page.goto(host.base);
  await page.waitForFunction(()=>typeof state !== 'undefined' && state.hasValidStateResponse);
  assert.equal(await page.title(),'bilikara host');
  assert.equal(new URL(page.url()).pathname,'/');
  assert.equal(await page.locator('.app-shell').isVisible(),true);
  assert.equal(await page.locator('vite-error-overlay, nextjs-portal, webpack-dev-server-client-overlay').count(),0);
  t.after(()=>{
    assert.deepEqual(errors,[]);
    assert.deepEqual(localHttpErrors,[]);
    // Outbound requests are intentionally blocked. Engine network diagnostics
    // for those requests are not JavaScript/application exceptions.
    assert.deepEqual(consoleErrors.filter(message=>!/^Failed to load resource:/.test(message)),[]);
  });
  return {page,host,reloadWithState};
}

// Shared contrast helper (from the UI line test helpers; no aesthetic assertions).
async function labelContrast(label, bottomInset = 1) {
  // The pixels count once everything around the label has faded in.
  await label.evaluate(() => Promise.all(document.getAnimations().filter(animation => animation.playState === 'running' && Number.isFinite(animation.effect.getComputedTiming().endTime))
    .map(animation => animation.finished.catch(() => {}))));
  const foreground = await label.evaluate(node => getComputedStyle(node).color.match(/\d+/g).map(Number));
  const screenshot = await label.screenshot();
  const background = await label.page().evaluate(async ({ encoded, bottomInset }) => {
    const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close();
    // The bottom center is inside the surface, below the glyphs and away from rounded corners.
    return [...ctx.getImageData(Math.floor(canvas.width / 2), canvas.height - bottomInset, 1, 1).data].slice(0, 3);
  }, { encoded: screenshot.toString('base64'), bottomInset });
  function luminance(rgb) {
    const linear = rgb.map(byte => byte / 255).map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
  }
  const a = luminance(foreground), b = luminance(background);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
const go = async (page,name)=>{
  await page.locator(`[data-android-page="${name}"]`).click();
  await page.evaluate(()=>Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region,.mobile-navigation-header')]
    .flatMap(node=>node.getAnimations().map(animation=>animation.finished))));
};

test('Tab stays inside the favorites picker and the administrator prompt', {
  skip: unavailable, timeout: 60000,
}, async t => {
  const {page} = await open(t, 'android');
  const inside = async id => {
    for (const key of ['Tab', 'Shift+Tab']) for (let index = 0; index < 14; index++) {
      await page.keyboard.press(key);
      assert.equal(await page.evaluate(id => document.getElementById(id).contains(document.activeElement), id), true, `${id} ${key} ${index}`);
    }
  };
  await page.evaluate(() => {
    openGatchaFavlistModal('1001', {folders: ['A', 'B', 'C'].map((title, index) => ({id: String(index + 1), title, media_count: 1}))},
      {messageTarget: 'sources-favorites'});
  });
  assert.equal(await page.evaluate(() => document.activeElement.id), 'gatcha-favlist-modal-close');
  await inside('gatcha-favlist-modal');
  await page.evaluate(() => {
    closeGatchaFavlistModal();
    elements.bilikaraSecretModal.classList.remove('hidden'); elements.bilikaraSecretInput.focus();
  });
  await inside('bilikara-secret-modal');
});

test('phone favorites picker keeps its close and footer controls fully reachable', {
  skip: unavailable, timeout: 60000,
}, async t => {
  const {page} = await open(t, 'android');
  const modal = page.locator('#gatcha-favlist-modal');
  const card = modal.locator('.selection-modal-card');
  for (const viewport of [{width: 360, height: 740}, {width: 393, height: 844}]) {
    await page.setViewportSize(viewport);
    for (const language of ['en', 'zh', 'ja']) {
      await page.evaluate(async language => {
        await setLanguage(language);
        openGatchaFavlistModal('1001', {
          folders: [{id: '11', title: 'Fixture', media_count: 1, selected: true}],
        }, {messageTarget: 'sources-favorites'});
      }, language);
      await card.waitFor({state: 'visible'});
      await modal.evaluate(node => Promise.allSettled(
        node.getAnimations({subtree: true}).map(animation => animation.finished)
      ));
      const controls = await card.evaluate(node => {
        const frame = node.getBoundingClientRect();
        return [...node.querySelectorAll('.banner-close, .selection-modal-actions button')].map(button => {
          const box = button.getBoundingClientRect();
          const x = box.x + box.width / 2, y = box.y + box.height / 2;
          const points = [[x, y], [box.left + 3, y], [box.right - 3, y], [x, box.top + 3], [x, box.bottom - 3]];
          const text = document.createRange();
          text.selectNodeContents(button);
          return {
            id: button.id,
            height: box.height,
            within: box.left >= frame.left && box.right <= frame.right + 0.5,
            reachable: points.every(([x, y]) => button.contains(document.elementFromPoint(x, y))),
            textFits: [...text.getClientRects()].every(r =>
              r.left >= box.left - 0.5 && r.right <= box.right + 0.5 &&
              r.top >= box.top - 0.5 && r.bottom <= box.bottom + 0.5),
          };
        });
      });
      assert.equal(controls.length, 3);
      for (const control of controls) {
        assert.ok(control.within && control.reachable, `Picker control clipped at ${viewport.width} ${language}: ${control.id}`);
        assert.ok(control.textFits, `Picker label clipped: ${control.id}`);
        assert.equal(control.height, control.id.endsWith('-close') ? 32 : 44);
      }
      await modal.locator('#gatcha-favlist-modal-close').click();
      await modal.waitFor({state: 'hidden'});
    }
  }
});



test('phone queue headings keep the complete count beside or below a single-line title', {
  skip: unavailable, timeout: 60000,
}, async t => {
  const { page } = await open(t, 'android');
  await go(page, 'queue');
  await page.evaluate(() => {
    state.eventSource?.close();
    fetchState = async () => {};
  });
  const translations = [
    ['en', 'Request List', '(120 songs)'], ['zh', '点歌列表', '(120首)'], ['ja', '予約リスト', '(120曲)'],
  ];
  for (const [width, height] of [[360, 740], [393, 844]]) {
    await page.setViewportSize({ width, height });
    for (const [lang, fullTitle, fullCount] of translations) {
      await page.evaluate(async language => {
        await setLanguage(language);
        renderListHeader(Array(120), []);
        await document.fonts.ready;
      }, lang);
      const metrics = await page.locator('#workspace-queue-heading').evaluate(heading => {
        // English and Japanese: the count follows the small line below the title.
        const below = card => {
          const tag = card.querySelector('.section-tag').getBoundingClientRect(), after = getComputedStyle(card, '::after'), pen = document.createElement('canvas').getContext('2d');
          if (after.content === 'none') return null;
          pen.font = `${after.fontWeight} ${after.fontSize} ${after.fontFamily}`;
          const text = after.content.slice(1, -1);
          return {text, room: Math.round(card.getBoundingClientRect().right - tag.right - 6 - pen.measureText(text).width)};
        };
        const title = heading.querySelector('#list-title'), count = heading.querySelector('#queue-count');
        const line = heading.getBoundingClientRect(), style = getComputedStyle(title);
        const range = document.createRange();
        range.selectNodeContents(count);
        const ink = range.getBoundingClientRect();
        return {
          title: title.textContent, count: count.textContent, overflow: style.textOverflow,
          nowrap: style.whiteSpace, clipped: title.scrollWidth > title.clientWidth,
          titleFitsBeforeCount: title.getBoundingClientRect().right <= ink.left + 1, below: below(heading.closest('.queue-card-heading')),
          countVisible: ink.width > 0 && ink.left >= line.left - 1 && ink.right <= line.right + 1
            && ink.top >= line.top - 1 && ink.bottom <= line.bottom + 1,
        };
      });
      assert.equal(metrics.title, fullTitle);
      assert.equal(metrics.count, fullCount);
      if (lang === 'zh') assert.ok(metrics.countVisible && metrics.titleFitsBeforeCount && !metrics.below, JSON.stringify(metrics));
      else {
        assert.ok(metrics.below?.text === fullCount && metrics.below.room >= 0, `${lang} at ${width}px must show the entire count ${JSON.stringify(metrics)}`);
        if (width > 360) assert.equal(metrics.clipped, false, 'the title has the line to itself');
      }
      assert.equal(metrics.nowrap, 'nowrap');
      assert.equal(metrics.overflow, 'ellipsis');
    }
  }
});

for (const platform of ['android','ios']) test(`${platform} phone pages use viewport motion and bound scrollports above the dock`,
  {skip:unavailable,timeout:90000}, async t=>{
    const {page}=await open(t,platform,{media:true});
    const startButton=page.locator('.split-playback-start-button');
    const startup=await page.waitForFunction(()=>{
      if(state.hostPlaybackSession?.phase==='playing')return 'playing';
      if(document.querySelector('.split-playback-start-button')?.getClientRects().length)return 'needs-tap';
      return false;
    });
    if(await startup.jsonValue()==='needs-tap')await startButton.click();
    await page.waitForFunction(()=>state.hostPlaybackSession?.phase==='playing');
    const brand=await page.evaluate(()=>{
      const a=document.querySelector('.host-brand h1').getBoundingClientRect(),b=document.querySelector('.top-controls').getBoundingClientRect();
      return Math.abs((a.top+a.bottom-b.top-b.bottom)/2);
    });
    assert.ok(brand<1,'the single-line brand centers with its action row');
    await page.setViewportSize({width:393,height:600});
    const frame=await page.locator('#player-frame').boundingBox();
    const controls=await page.locator('#stage-control-tray').evaluate(n=>{
      n.scrollTop=n.scrollHeight;const r=n.getBoundingClientRect();return{bottom:r.bottom,scroll:n.scrollTop,padding:parseFloat(getComputedStyle(n).paddingBottom)};
    });
    const dock=await page.locator('#android-host-dock').boundingBox();
    assert.ok(Math.abs(controls.bottom-dock.y)<=1, JSON.stringify({controls,dock}));
    assert.ok(controls.padding===14&&controls.scroll>0);
    assert.ok(Math.abs((await page.locator('#player-frame').boundingBox()).y-frame.y)<1,'only the controls scroll');
    await go(page,'queue');
    const dockBoundary='top';
    const endsAtDock=selector=>page.locator(selector).evaluate((n,boundary)=>{
      const dock=document.getElementById('android-host-dock').getBoundingClientRect();
      return Math.abs(n.getBoundingClientRect().bottom-dock[boundary])<=1;
    },dockBoundary);
    assert.ok(await endsAtDock('#host-workspace-region'),`Queue reaches the dock ${dockBoundary}`);
    await go(page,'my');
    assert.ok(await endsAtDock('#android-my-scroll'),`My reaches the dock ${dockBoundary}`);
    const fields=await page.locator('#cache-quality-select,#cache-download-source-select').evaluateAll(nodes=>nodes.map(n=>{
      const s=getComputedStyle(n);return ['appearance','backgroundColor','backgroundImage','backdropFilter','webkitBackdropFilter','borderRadius','fontSize','fontWeight','height','boxShadow'].map(k=>s[k]);
    }));
    assert.deepEqual(fields[0],fields[1],'both runtime selects share the same CSS skin; native OS popovers require device inspection');
    await page.locator('#android-open-settings').click();
    await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));
    if(platform==='ios'){
      const progress=async(phase,value)=>page.evaluate(({phase,value})=>{
        document.documentElement.dataset.iosNativeBack='true';dispatchEvent(new CustomEvent('bilikara:ios-back',{detail:{phase,progress:value,velocity:0}}));
      },{phase,value});
      await progress('began',0);await progress('changed',.5);
      const motion=await page.evaluate(()=>{
        const node=document.getElementById('host-workspace-region'),r=node.getBoundingClientRect();
        // B3 D4: on phone the Settings section itself is the group surface (its inner card is transparent).
        const group=document.querySelector('#host-workspace-settings .settings-workspace-body > .settings-section').getBoundingClientRect();
        return{width:r.width,left:r.left,viewport:innerWidth,gutter:group.left-r.left,
          header:document.querySelector('.mobile-navigation-header[data-page="settings"]').getBoundingClientRect().width,
          overflow:getComputedStyle(node.parentElement).overflow};
      });
      assert.ok(Math.abs(motion.width-motion.viewport)<1&&Math.abs(motion.left-motion.viewport*.5)<1,JSON.stringify(motion));
      assert.ok(Math.abs(motion.header-motion.viewport)<1,JSON.stringify(motion));
      assert.ok(Math.abs(motion.gutter-14)<1,JSON.stringify(motion));
      assert.equal(motion.overflow,'visible');
      if(process.env.BILIKARA_MOBILE_UI_EVIDENCE){mkdirSync(process.env.BILIKARA_MOBILE_UI_EVIDENCE,{recursive:true});await page.screenshot({path:path.join(process.env.BILIKARA_MOBILE_UI_EVIDENCE,`viewport-back-${process.env.BILIKARA_MOBILE_UI_ENGINE||platform}.png`)});}
      await progress('cancelled',.5);
    }
    await go(page,'users');
    const users=await page.locator('#session-users-panel').evaluate(panel=>{
      const top=panel.querySelector('.session-user-form').getBoundingClientRect().bottom;
      const list=panel.querySelector('.session-user-list').getBoundingClientRect();
      const tools=panel.querySelector('.session-user-tools').getBoundingClientRect();
      return {top,listTop:list.top,listBottom:list.bottom,toolsTop:tools.top,toolsBottom:tools.bottom,
        dockTop:document.getElementById('android-host-dock').getBoundingClientRect().top};
    });
    assert.ok(users.listTop>=users.top-.5&&users.listBottom<=users.toolsTop+.5&&users.toolsBottom<=users.dockTop+.5, JSON.stringify(users));
  });

for (const platform of ['android','ios']) test(`${platform} primary navigation stays tap-only through touch cancellation and empty-space swipes [P0-UI-3]`,
  {skip:unavailable,timeout:60000},async t=>{
    const {page}=await open(t,platform,{media:true});
    await page.evaluate(()=>{window.primaryMedia=[...document.querySelectorAll('video,audio')];});
    for(const name of ['playback','queue','request','users','my']){
      await go(page,name);
      for(const cancel of [true,false])await page.evaluate(cancel=>{
        const target=document.querySelector('.shell-body');
        for(const [type,x,y] of [['pointerdown',180,350],['pointermove',40,352],[cancel?'pointercancel':'pointerup',40,352]]){
          target.dispatchEvent(new PointerEvent(type,{bubbles:true,cancelable:true,pointerId:17,pointerType:'touch',isPrimary:true,clientX:x,clientY:y}));
        }
        const touch=(x,y)=>({identifier:18,clientX:x,clientY:y});
        for(const [type,point] of [['touchstart',touch(180,350)],['touchmove',touch(40,352)],[cancel?'touchcancel':'touchend',touch(40,352)]]){
          const event=new Event(type,{bubbles:true,cancelable:true});
          Object.defineProperties(event,{touches:{value:['touchend','touchcancel'].includes(type)?[]:[point]},changedTouches:{value:[point]}});
          target.dispatchEvent(event);
        }
      },cancel);
      assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),name);
      assert.equal(await page.evaluate(()=>primaryMedia.every(node=>node.isConnected&&[...document.querySelectorAll('video,audio')].includes(node))),true);
    }
  });

for (const platform of ['desktop','android','ios']) test(`${platform} export dialog centers in usable bounds across languages and short windows`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform,{nativeDock:platform==='ios'});
    if(platform==='desktop')await page.locator('#work-rail-history').click();
    else {
      if(platform==='ios')await page.evaluate(()=>window.dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}})));
      else await go(page,'queue');
      await page.locator('[data-android-workspace="history"]').click();
    }
    await page.locator('#history-export-button').click();
    for(const [width,height] of platform==='desktop'?[[700,600],[1280,800]]:[[320,568],[393,844],[844,393]]){
      await page.setViewportSize({width,height});
      for(const language of ['zh','en','ja']){
        await page.evaluate(({language,platform})=>{setLanguage(language);if(platform==='ios'){
          document.documentElement.style.setProperty('--ios-safe-top','44px');document.documentElement.style.setProperty('--ios-safe-bottom','34px');
        }scheduleConfirmPopoverPositionSync();},{language,platform});
        await page.evaluate(()=>Promise.allSettled(document.getElementById('confirm-popover').getAnimations().map(a=>a.finished)));
        await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
        const actual=await page.evaluate(()=>{
          const panel=document.getElementById('confirm-popover'),r=panel.getBoundingClientRect(),root=document.documentElement;
          const style=getComputedStyle(root),safe=side=>parseFloat(style.getPropertyValue('--ios-safe-'+side))||0;
          const dock=document.getElementById('android-host-dock');
          const ceiling=Math.max(0,safe('top'))+12;
          const floor=Math.min(innerHeight-safe('bottom'),root.dataset.hostLayout==='portrait'&&dock.getClientRects().length?dock.getBoundingClientRect().top:innerHeight)-12;
          return {leftGap:r.left-(safe('left')+12),rightGap:innerWidth-safe('right')-12-r.right,topGap:r.top-ceiling,bottomGap:floor-r.bottom,width:r.width,
            buttons:[...panel.querySelectorAll('.confirm-actions button:not(.hidden)')].map(b=>{const x=b.getBoundingClientRect();return {x:x.x,right:x.right,y:x.y};}),left:r.left,right:r.right};
        });
        assert.ok(Math.abs(actual.leftGap-actual.rightGap)<2,JSON.stringify(actual));
        assert.ok(Math.abs(actual.topGap-actual.bottomGap)<2,JSON.stringify(actual));
        assert.ok(actual.topGap>=-1&&actual.leftGap>=-1&&actual.width<=420.5,JSON.stringify(actual));
        assert.ok(actual.buttons.every(b=>b.x>=actual.left&&b.right<=actual.right+1));
        assert.ok(Math.abs(actual.buttons[0].y-actual.buttons[1].y)<1,'both export actions stay on one row');
      }
    }
  });

for (const platform of ['desktop','android','ios']) test(`${platform} export backdrop preserves theme, focus, background input and rapid reopening`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform);
    if(platform==='desktop')await page.locator('#work-rail-history').click();
    else {await go(page,'queue');await page.locator('[data-android-workspace="history"]').click();}
    const original=await page.evaluate(()=>({inert:document.querySelector('.app-shell').inert,overflow:document.body.style.overflow}));
    const openDialog=async()=>{await page.evaluate(()=>{BilikaraExportDownload.exportPreviewModel=()=>({count:1,titles:['曲']});});await page.locator('#history-export-button').click();await page.locator('#confirm-popover').evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));};
    await openDialog();
    for(const theme of ['light','dark','blue']){
      await page.evaluate(theme=>applyTheme(theme),theme);
      const actual=await page.evaluate(()=>{
        const p=document.getElementById('confirm-popover'),b=document.getElementById('confirm-export-backdrop'),s=getComputedStyle(b);
        return {modal:p.getAttribute('aria-modal'),visible:b.getClientRects().length>0,color:s.backgroundColor,blur:s.backdropFilter||s.webkitBackdropFilter,
          shellInert:document.querySelector('.app-shell').inert,pageBlur:getComputedStyle(document.querySelector('.app-shell')).filter,hit:document.elementFromPoint(5,100)?.id};
      });
      if(platform==='desktop'){assert.equal(actual.visible,false);assert.equal(actual.modal,'false');assert.equal(actual.shellInert,original.inert);}
      else {assert.equal(actual.visible,true);assert.equal(actual.modal,'true');assert.equal(actual.shellInert,true);assert.equal(actual.blur,'none');assert.equal(actual.pageBlur,'none');assert.match(actual.color,/rgba\(.+, 0\.[1-9]/);assert.equal(actual.hit,'confirm-export-backdrop');}
    }
    if(platform!=='desktop'){
      await page.locator('#confirm-ok').focus();await page.keyboard.press('Tab');assert.equal(await page.locator('#confirm-close').evaluate(n=>n===document.activeElement),true);
      await page.keyboard.press('Shift+Tab');assert.equal(await page.locator('#confirm-ok').evaluate(n=>n===document.activeElement),true);
      const target=await page.locator('[data-android-page="my"]').boundingBox();await page.mouse.click(target.x+target.width/2,target.y+target.height/2);
      await page.locator('#confirm-popover').waitFor({state:'hidden'});assert.equal(await page.evaluate(()=>document.documentElement.dataset.hostPage),'queue','backdrop consumes the tap instead of navigating');
      assert.equal(await page.locator('#history-export-button').evaluate(n=>n===document.activeElement),true);
      await openDialog();
      await page.evaluate(()=>{const intent={...state.confirmIntent};closeConfirm();openConfirm(intent);});
      await page.locator('#confirm-popover').evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
      assert.equal(await page.evaluate(()=>document.querySelector('.app-shell').inert),true);
    }
    await page.locator('#confirm-close').click();await page.locator('#confirm-popover').waitFor({state:'hidden'});
    assert.equal(await page.locator('#confirm-export-backdrop').isVisible(),false);
    assert.deepEqual(await page.evaluate(()=>({inert:document.querySelector('.app-shell').inert,overflow:document.body.style.overflow})),original);
  });

for (const platform of ['android','ios']) test(`${platform} logout confirmation resets on outside interaction, route changes and app departure`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform);
    await go(page,'my');
    // The Host is deliberately unlogged; keep background refreshes from
    // replacing this synthetic logged-in UI fixture. Explicit logout below
    // still uses the actual Host request and returned state.
    await page.evaluate(()=>{setLanguage('zh');fetchState=async()=>{};state.eventSource?.close();state.data.bbdown={...state.data.bbdown,logged_in:true,login:{logged_in:true}};renderBBDownLogin(state.data.bbdown.login);});
    const button=page.locator('#bbdown-login-button'), label=button.locator('.bbdown-login-label');
    const arm=async()=>{await button.click();assert.equal(await label.textContent(),'退出');};
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.locator('#android-my-page h3').first().click();
    assert.equal(await label.textContent(),'已登录');
    await arm();await go(page,'queue');await go(page,'my');
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.locator('#android-open-settings').click();await page.locator('#android-settings-back').click();
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.evaluate(()=>window.dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}})));
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.keyboard.press('Escape');
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.evaluate(()=>window.dispatchEvent(new Event('blur')));
    assert.equal(await label.textContent(),'已登录');
    await arm();await page.evaluate(()=>{
      Object.defineProperty(document,'visibilityState',{configurable:true,value:'hidden'});
      document.dispatchEvent(new Event('visibilitychange'));delete document.visibilityState;
    });
    assert.equal(await label.textContent(),'已登录');
    let requests=0;page.on('request',r=>{if(new URL(r.url()).pathname==='/api/bbdown/logout')requests++;});
    await arm();await button.click();await page.waitForFunction(()=>!elements.bbdownLoginButton.disabled);
    assert.equal(requests,1);assert.equal(await label.textContent(),'未登录');
  });

for (const platform of ['desktop','android','ios']) test(`${platform} Host starts with its volume display and offers the other one in the editor`,
  {skip:unavailable,timeout:60000},async t=>{
    const {page,reloadWithState}=await open(t,platform),phone=platform!=='desktop';
    if(phone)await go(page,'playback');else await page.setViewportSize({width:1280,height:800});
    // The measured stage may still move the controls between its row and its popup.
    while(!(await page.locator('#volume-value').isVisible())){
      if(await page.locator('#stage-controls-toggle').isVisible())await page.locator('#stage-controls-toggle').click({timeout:1000}).catch(()=>{});
      await page.waitForTimeout(50);
    }
    const layout=()=>page.evaluate(()=>{
      const row=document.querySelector('#volume-panel .volume-controls'),value=document.getElementById('volume-value').getBoundingClientRect();
      const box=n=>{const r=n.getBoundingClientRect();return {l:r.left,r:r.right,w:r.width,h:r.height};};
      return {slider:row.querySelector('.volume-range-wrap').getClientRects().length,value:value.left,overflow:row.scrollWidth-row.clientWidth,
        steps:[...row.querySelectorAll('[data-volume-inline-step]')].filter(n=>n.getClientRects().length).map(box)};
    });
    const check=(state,buttons)=>{
      assert.equal(state.slider,buttons?0:1);assert.equal(state.steps.length,buttons?4:0);assert.ok(state.overflow<=0,JSON.stringify(state));
      assert.ok(state.steps.every((b,i)=>b.w>=44&&Math.round(b.h)===44&&b.r<=(state.steps[i+1]?.l??state.value)+0.5),JSON.stringify(state));
    };
    check(await layout(),phone);
    await page.locator('#volume-value').click();
    const toggle=page.locator('.volume-adjust-popover[open] [data-volume-display-switch]');
    assert.equal(await toggle.isChecked(),phone);
    await page.locator('.volume-adjust-popover[open] .volume-display-row').click();
    check(await layout(),!phone);
    await reloadWithState();await page.waitForFunction(()=>document.querySelector('#volume-panel .volume-control'));
    assert.equal(await page.locator('#volume-panel .volume-control').getAttribute('data-volume-display'),phone?'slider':'buttons','the choice survives a reload');
});

for (const platform of ['android','ios']) test(`${platform} phone subtitles, titles and unframed content share Playback geometry`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform);
    for (const width of [320,393,430]) {
      await page.setViewportSize({width,height:844});
      for (const language of ['zh','en','ja']) {
        await page.evaluate(language=>setLanguage(language),language);
        await go(page,'playback');
        const card=await page.locator('.player-panel').boundingBox();
        const title=await page.locator('.host-brand h1').boundingBox();
        // The topbar's mode-control owns its visible outline/background.
        const homeButton=await page.locator('#remote-mini-control').boundingBox();
        let sectionTitleCenter=null;
        for (const name of ['queue','request','users','my']) {
          await go(page,name);
          const heading=page.locator('#android-page-heading h2');
          const bounds=await heading.boundingBox();
          assert.ok(Math.abs(bounds.x-title.x)<1,`${platform}/${width}/${language}/${name} title axis`);
          const center=bounds.y+bounds.height/2;
          if(sectionTitleCenter===null)sectionTitleCenter=center;
          assert.ok(Math.abs(center-sectionTitleCenter)<2,`${name} title center`);
          assert.ok(Math.abs(title.y+title.height/2-homeButton.y-homeButton.height/2)<1,'Playback brand centers with its actions');
          // Where the content begins: a page that scrolls reaches further up, for the ring of its first field.
          const top=await page.locator(name==='my'?'#android-my-page':'#host-workspace-region').evaluate(n=>n.getBoundingClientRect().top+(n.id==='host-workspace-region'?parseFloat(getComputedStyle(n).paddingTop):0));
          assert.ok(Math.abs(top-card.y)<1,`${name} card top: ${top} vs ${card.y}`);
          assert.equal(await page.locator('#android-page-heading .section-tag').isVisible(),true);
          const surface=await page.locator(name==='my'?'#android-my-page':'#host-workspace-region').evaluate(n=>{const s=getComputedStyle(n);return {border:s.borderTopWidth,background:s.backgroundColor,radius:s.borderRadius};});
          assert.deepEqual([surface.border,surface.radius],['0px','0px'],'no enclosing page card');
          assert.equal(surface.background,'rgba(0, 0, 0, 0)','page frames reveal the continuous viewport backdrop without a rectangular base');
          if(name==='queue') {
            const action=await page.locator('#clear-playlist-button').boundingBox();
            assert.equal(action.height,homeButton.height);
            const text=await page.locator('#clear-playlist-button').evaluate(button=>{
              const range=document.createRange();range.selectNodeContents(button);const r=range.getBoundingClientRect(),b=button.getBoundingClientRect();
              return {width:r.width,height:r.height,inside:r.left>=b.left&&r.right<=b.right,font:parseFloat(getComputedStyle(button).fontSize),pseudo:getComputedStyle(button,'::before').content};
            });
            assert.ok(text.width>0&&text.height>0&&text.font>=14&&text.inside,JSON.stringify(text));
            assert.ok(['none','normal'].includes(text.pseudo),'text action must not be replaced by a pseudo-icon');
            const sort=await page.locator('#resort-playlist-button').boundingBox();
            assert.ok(sort.width>action.width,'translated labels retain their content widths');
            assert.ok(Math.abs(action.y-homeButton.y)<1,`${name} toolbar ${JSON.stringify({action,homeButton})}`);
          }
        }
      }
    }
    await screenshot(page,`phone-toolbar-${platform}`);
  });

test('casting from an iPhone can dim the screen: two idle minutes, one tap back, nothing else pressed',{skip:unavailable,timeout:90000},async t=>{
  const {page}=await open(t,'ios');
  await page.clock.install();
  // The name of a running cast is the Host's own, not one this test makes up.
  const [,casting]=readFileSync(path.join(root,'rust-runtime/src/native_host/cast_session/projection.rs'),'utf8').match(/"target":if self\.owns_playback \{"(\w+)"\}/);
  await page.evaluate(casting=>{
    window.dims=[];window.castTarget=casting;
    window.BilikaraIosPlatform={...window.BilikaraIosPlatform,dimScreen:async dark=>{dims.push(dark);return {active:dark};}};
    let data=state.data;
    Object.defineProperty(state,'data',{configurable:true,set(next){data=next;},get(){if(data?.media_output)data.media_output.target=castTarget;return data;}});
  },casting);
  const cover=page.locator('.cast-dim-cover'),toggle=page.locator('#cast-dim-toggle');
  await page.clock.fastForward(125000);
  assert.equal(await cover.isVisible(),false,'off until someone chooses it');
  await openHostSettingControl(page,'cast-dim-toggle');
  const label=page.locator('label[for="cast-dim-toggle"]');await label.scrollIntoViewIfNeeded();await label.tap();
  assert.equal(await toggle.getAttribute('aria-checked'),'true');
  assert.equal(await page.evaluate(()=>localStorage.getItem('bilikara.cast.dim')),'on');
  for(const [language,width] of [['zh',360],['en',320],['ja',320]]){
    await page.setViewportSize({width,height:740});await page.evaluate(language=>setLanguage(language),language);
    const row=await page.locator('#cast-dim-settings').evaluate(n=>{const r=n.getBoundingClientRect(),s=n.querySelector('.cache-preview-switch').getBoundingClientRect(),h=n.querySelector('button').getBoundingClientRect(),words=document.createRange();words.selectNodeContents(n.querySelector('span'));const text=words.getBoundingClientRect();
      return {inside:r.left>=0&&r.right<=innerWidth+.5,fits:n.scrollWidth<=n.clientWidth+1,line:Math.abs((s.top+s.bottom)/2-(text.top+text.bottom)/2)<2&&Math.abs((h.top+h.bottom)/2-text.bottom+7)<3,text:n.querySelector('span').textContent};});
    assert.deepEqual([row.inside,row.fits,row.line],[true,true,true],JSON.stringify(row));
  }
  await label.scrollIntoViewIfNeeded();await screenshot(page,'ios-cast-dim-option');
  await page.clock.fastForward(60000);assert.equal(await cover.isVisible(),false);
  await page.keyboard.press('Shift');
  await page.clock.fastForward(100000);assert.equal(await cover.isVisible(),false,'input starts the two minutes again');
  await page.clock.fastForward(30000);assert.equal(await cover.isVisible(),true);
  assert.deepEqual(await page.evaluate(()=>dims),[true]);
  assert.deepEqual(await cover.evaluate(n=>{const r=n.getBoundingClientRect();return [r.left,r.top,r.width>=innerWidth,r.height>=innerHeight];}),[0,0,true,true]);
  const spot=await toggle.evaluate(n=>{const r=n.closest('label').getBoundingClientRect();return {x:r.right-20,y:r.top+r.height/2};});
  await page.touchscreen.tap(spot.x,spot.y);
  assert.equal(await cover.isVisible(),false);
  assert.equal(await toggle.isChecked(),true,'the tap reached nothing below');
  assert.equal(await page.evaluate(()=>dims.at(-1)),false);
  await page.clock.fastForward(125000);assert.equal(await cover.isVisible(),true);
  await page.evaluate(()=>{castTarget='local';});
  await page.clock.fastForward(6000);assert.equal(await cover.isVisible(),false,'the end of the cast brings the page back');
  await page.clock.fastForward(125000);assert.equal(await cover.isVisible(),false,'only while casting');
});

test('a locked iPhone plays on unless the option is off, and each page tells the Host',{skip:unavailable,timeout:90000},async t=>{
  const {page,reloadWithState}=await open(t,'ios');
  const load=async answers=>{
    await page.addInitScript(answers=>{
      window.told=[];
      // Without WebKit's bridge the page has no platform of its own.
      window.BilikaraIosPlatform={backgroundPlayback:async on=>{told.push(on);return answers?{active:on}:null;}};
    },answers);
    await reloadWithState();await page.waitForFunction(()=>window.told?.length===1&&state.hasValidStateResponse);
  };
  const row=page.locator('#background-playback-settings'),toggle=page.locator('#background-playback-toggle'),label=page.locator('label[for="background-playback-toggle"]');
  await load(true);
  assert.deepEqual(await page.evaluate(()=>told),[true],'on without a choice');
  await go(page,'my');await page.locator('#android-open-settings').click();await label.scrollIntoViewIfNeeded();
  for(const [language,width] of [['zh',360],['en',320],['ja',320]]){
    await page.setViewportSize({width,height:740});await page.evaluate(language=>setLanguage(language),language);
    assert.deepEqual(await row.evaluate(n=>{const r=n.getBoundingClientRect();return [r.width>0&&r.left>=0&&r.right<=innerWidth+.5,n.scrollWidth<=n.clientWidth+1];}),[true,true],language);
    await label.scrollIntoViewIfNeeded();await screenshot(page,`ios-background-playback-${language}`);
  }
  await label.tap();
  assert.equal(await toggle.getAttribute('aria-checked'),'false');
  assert.deepEqual(await page.evaluate(()=>[told,localStorage.getItem('bilikara.playback.background')]),[[true,false],'off']);
  await load(true);
  assert.deepEqual(await page.evaluate(()=>told),[false],'the choice is repeated to a new Host');
  await load(false);
  assert.equal(await row.getAttribute('hidden'),'','an app without this ability offers nothing');
});

test('other phones and desktops never show the iPhone dimming option',{skip:unavailable,timeout:60000},async t=>{
  const {page}=await open(t,'android');
  assert.equal(await page.locator('#cast-dim-settings').isHidden(),true);
  assert.equal(await page.locator('.cast-dim-cover').count(),0);
  assert.equal(await page.locator('#background-playback-settings').getAttribute('hidden'),'');
});

for(const [platform,channel] of [['android',''],['ios',''],['ios','stable']])test(`${platform} ${channel||'default'} mobile selects retain platform, theme and focus semantics`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page,host}=await open(t,platform,{channel});
    await go(page,'request');
    for(const language of ['zh','en','ja']){
      await page.evaluate(language=>setLanguage(language),language);
      assert.equal(await page.evaluate(()=>[...document.querySelectorAll('#request-quick-panel > :not(#add-form, #catalog-upload-notice)')].filter(n=>n.getClientRects().length&&n.textContent.trim()).length),0,'no standing line below the request form');
    }
    for(const name of ['request','queue','users','my']){
      await go(page,name);
      const heading=page.locator('#android-page-heading > .host-peer-heading');
      assert.equal(await heading.count(),1);
      const bounds=await heading.boundingBox();assert.ok(bounds.width > 100);assert.ok(bounds.height >= 24);
      assert.ok(await heading.locator('h2').textContent(),'semantic heading is retained');
    }
    await go(page,'my');
    const ids=['cache-quality-select','cache-download-source-select'];
    const saved=await page.evaluate(ids=>{
      window.mobileRuntimeSelects=ids.map(id=>document.getElementById(id));
      return mobileRuntimeSelects.map(node=>node.value);
    },ids);
    for(const theme of ['light','dark','blue']){
      await page.evaluate(theme=>applyTheme(theme),theme);
      for(const id of ids){
        await openHostSettingControl(page,id);
        const field=page.locator('#'+id);
        assert.equal(await field.isVisible(),true);
        assert.equal(await field.count(),1,'the original select is the only input for its setting');
        await field.scrollIntoViewIfNeeded();
        const style=await field.evaluate(node=>{
          const owner=node.parentElement,s=getComputedStyle(owner);
          const select=getComputedStyle(node);
          return {tag:node.tagName,hidden:node.hidden,height:owner.getBoundingClientRect().height,
            nativeHeight:node.getBoundingClientRect().height,shadow:s.boxShadow,
            color:s.boxShadow.match(/rgba?\([^)]+\)/)?.[0],
            background:s.backgroundColor,radius:parseFloat(s.borderRadius),
            chevron:select.backgroundImage,appearance:select.appearance};
        });
        assert.equal(style.tag,'SELECT');assert.equal(style.hidden,false);
        assert.equal(style.height,34);assert.ok(style.radius>=17);
        assert.equal(style.appearance,'none');
        assert.match(style.chevron,theme==='light'?/ui-chevron\.svg/:/ui-chevron-dark\.svg/);
        assert.equal(style.nativeHeight,44);
        assert.match(style.shadow,/inset/);assert.match(style.shadow,/0px 0px 0px 1px/,'the shell retains its 1px theme-aware outline');
        assert.equal(await page.locator('.runtime-select-trigger,.runtime-select-menu').count(),0,'phones use the system picker');
        assert.ok(style.color,'the themed outline has a resolved color');
        assert.notEqual(style.color,style.background);
        await field.focus();
        const focus=await field.evaluate(node=>{
          const shell=node.parentElement,b=shell.getBoundingClientRect(),r=node.getBoundingClientRect();
          return {active:document.activeElement===node,label:node.labels?.[0]?.htmlFor,
            edges:[b.top-4,b.bottom+4].map(y=>document.elementFromPoint(r.x+r.width/2,y)===node)};
        });
        assert.equal(focus.active,true,'focus belongs to the native select');assert.equal(focus.label,id);
        await assertFocusBoundary(field, true);
        assert.deepEqual(focus.edges,[true,true],'the real select owns the 44px hit region around the 34px pill');
      }
      assert.deepEqual(await page.evaluate(()=>mobileRuntimeSelects.map(node=>node.value)),saved,'themes do not reset native values');
      assert.equal(await page.evaluate(()=>mobileRuntimeSelects.every(node=>document.getElementById(node.id)===node)),true,'theme changes retain the original nodes');
    }
    if(platform==='ios') {
      await page.evaluate(()=>{
        window.mobileRuntimeEvents={};
        for(const node of mobileRuntimeSelects) {
          mobileRuntimeEvents[node.id]={input:0,change:0};
          for(const type of ['input','change']) node.addEventListener(type,event=>{
            if(event.target===node) mobileRuntimeEvents[node.id][type]++;
          });
        }
      });
      const quality=page.locator('#cache-quality-select');
      const value=await quality.evaluate(node=>[...node.options].find(option=>!option.disabled&&option.value!==node.value)?.value);
      assert.ok(value,'the native quality select has a different enabled choice');
      await openHostSettingControl(page,'cache-quality-select');
      await quality.selectOption(value);
      await page.waitForFunction(value=>document.getElementById('cache-quality-select').value===value
        &&state.data.cache_policy.video_quality===value&&!state.cachePolicySaving,value);
      assert.equal((await host.api('/api/state')).cache_policy.video_quality,value,'native change updates authoritative quality');
      assert.deepEqual(await page.evaluate(()=>mobileRuntimeEvents['cache-quality-select']),{input:1,change:1});
      // Re-select the downloader already in use; do not prepare another tool
      // just to exercise the original input/change event path.
      await openHostSettingControl(page,'cache-download-source-select');
      await page.locator('#cache-download-source-select').selectOption(saved[1]);
      assert.deepEqual(await page.evaluate(()=>mobileRuntimeEvents['cache-download-source-select']),{input:1,change:1});
      assert.equal((await host.api('/api/state')).cache_policy.download_source,saved[1]);
      assert.equal(await page.evaluate(()=>mobileRuntimeSelects.every(node=>document.getElementById(node.id)===node&&!node.hidden)),true);
    }
    await screenshot(page,`selects-${platform}-${channel||'default'}`);
  });

test('iOS Settings edge-back uses the existing route, preserves drafts and ignores other gesture owners',
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,'ios');
    await go(page,'request');await page.locator('#url-input').fill('unsubmitted request');
    await go(page,'my');
    await page.evaluate(()=>{window.myReturnControls=[...document.querySelectorAll('#cache-panel input,#cache-panel select')];window.myReturnValues=myReturnControls.map(n=>[n.value,n.checked,n.disabled,n.getAttribute('aria-busy')]);});
    await page.locator('#android-open-settings').click();
    await page.locator('#host-workspace-settings').waitFor({state:'visible'});
    const length=await page.evaluate(()=>history.length);
    const swipe=async({x=12,y=200,dx=220,dy=2,target='body',cancel=false}={})=>page.evaluate(({x,y,dx,dy,target,cancel})=>{
      const element=document.querySelector(target),touch=(clientX,clientY)=>({identifier:41,clientX,clientY});
      const send=(type,point)=>{const e=new Event(type,{bubbles:true,cancelable:true});
        Object.defineProperties(e,{touches:{value:type==='touchend'||type==='touchcancel'?[]:[point]},changedTouches:{value:[point]}});element.dispatchEvent(e);};
      send('touchstart',touch(x,y));send('touchmove',touch(x+dx,y+dy));
      if(cancel)send('touchcancel',touch(x+dx,y+dy));send('touchend',touch(x+dx,y+dy));
    },{x,y,dx,dy,target,cancel});
    for(const gesture of [{x:80},{dx:40},{dx:10,dy:100},{target:'#cache-limit-slider'},{cancel:true}]){
      await swipe(gesture);assert.equal(await page.locator('#host-workspace-settings').isVisible(),true);
    }
    await page.evaluate(()=>{const d=document.createElement('dialog');d.id='edge-modal-fixture';d.textContent='modal';document.body.append(d);d.showModal();});
    await swipe();assert.equal(await page.locator('#host-workspace-settings').isVisible(),true);
    await page.evaluate(()=>document.querySelector('#edge-modal-fixture').remove());
    const interactive = await page.evaluate(() => {
      const send = (type, x) => {const event = new Event(type, {bubbles:true,cancelable:true});
        const point = {identifier:99,clientX:x,clientY:200};
        Object.defineProperties(event, {touches:{value:type==='touchend'?[]:[point]},changedTouches:{value:[point]}});
        document.body.dispatchEvent(event);
      };
      const card = document.getElementById('host-workspace-region');
      const before = card.getBoundingClientRect().left;
      send('touchstart', 12); send('touchmove', 112);
      const panel=document.getElementById('cache-panel');
      const middle = {cacheVisible:panel.getBoundingClientRect().height>0&&!panel.classList.contains('hidden'),
        controlsRetained:myReturnControls.every(n=>panel.contains(n)),
        valuesRetained:JSON.stringify(myReturnValues)===JSON.stringify(myReturnControls.map(n=>[n.value,n.checked,n.disabled,n.getAttribute('aria-busy')])),
        canvas:getComputedStyle(card).backgroundColor,
        clip:getComputedStyle(document.getElementById('android-my-page')).clipPath,
        fillsPage:document.getElementById('host-workspace-settings').getBoundingClientRect().height>=card.getBoundingClientRect().height-1,
        distance:card.getBoundingClientRect().left-before,
        parentVisible:!document.getElementById('android-my-page').hidden,
        route:history.state.hostLayout.settings};
      send('touchmove', 24); send('touchend', 24);
      return middle;
    });
    assert.ok(interactive.distance > 80 && interactive.distance < 120, JSON.stringify(interactive));
    assert.equal(interactive.parentVisible, true); assert.equal(interactive.route, true);
    assert.equal(interactive.cacheVisible,true,'My playback/download controls remain rendered under the back gesture');
    assert.equal(interactive.controlsRetained,true,'return uses the original controls');
    assert.equal(interactive.valuesRetained,true,'return preserves values, disabled state and pending guards');
    assert.equal(interactive.canvas,'rgba(0, 0, 0, 0)','moving pages have no rectangular background');
    assert.match(interactive.clip,/^inset\(/,'covered My content is clipped rather than showing through Settings');
    assert.equal(interactive.fillsPage,true);
    await page.evaluate(() => Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region,.mobile-navigation-header')]
      .flatMap(node => node.getAnimations().map(animation => animation.finished))));
    assert.equal(await page.evaluate(() => history.state.hostLayout.settings), true, 'cancel preserves the child route');
    await swipe();await page.locator('#host-workspace-settings').waitFor({state:'hidden'});
    assert.equal(await page.locator('#android-my-page').isVisible(),true);
    assert.equal(await page.evaluate(()=>history.length),length,'edge-back must replace rather than push a new route');
    assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),false);
    await go(page,'request');assert.equal(await page.locator('#url-input').inputValue(),'unsubmitted request');
    // Native protocol fixture exercises shared presentation, not UIKit input.
    await go(page,'my');await page.locator('#android-open-settings').click();
    await page.locator('#host-workspace-settings').waitFor({state:'visible'});
    const nativeLength=await page.evaluate(()=>history.length);
    const nativeProgress = async (phase, progress) => page.evaluate(({phase,progress}) => {
      document.documentElement.dataset.iosNativeBack='true';
      window.dispatchEvent(new CustomEvent('bilikara:ios-back',{detail:{phase,progress,velocity:0}}));
    },{phase,progress});
    await nativeProgress('began',0);await nativeProgress('changed',.25);
    assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),true);
    assert.equal(await page.locator('#android-my-page').isVisible(),true);
    const takeover=await page.evaluate(()=>{
      // UIKit's recognizer cancels the WebView touch stream on takeover.
      document.body.dispatchEvent(new Event('touchcancel',{bubbles:true}));
      window.dispatchEvent(new CustomEvent('bilikara:ios-back',{detail:{phase:'changed',progress:.3,velocity:0}}));
      // Ordinary SSE/volume paints continue during an interactive gesture.
      // They must not hide the incoming card or reset its transform.
      syncCachePanelVisibility();BilikaraHostLayout.syncVisibility();
      const node=document.getElementById('host-workspace-region');
      return {cacheVisible:document.getElementById('cache-panel').getBoundingClientRect().height>0,width:node.getBoundingClientRect().width,translation:new DOMMatrixReadOnly(getComputedStyle(node).transform).m41};
    });
    assert.ok(Math.abs(takeover.translation-takeover.width*.3)<1,JSON.stringify(takeover));
    assert.equal(takeover.cacheVisible,true,'an ordinary state paint must not hide resident My controls');
    // Use the same opaque sentinel/layer in both captures. Adding/removing a
    // layer can change fractional-position text rasterization in Chromium even
    // when no underlay pixel is visible. Only its color changes between frames.
    await page.locator('#android-my-page').evaluate(n=>{
      const probe=document.createElement('div');probe.id='underlay-clip-probe';probe.setAttribute('aria-hidden','true');
      probe.style.cssText='position:absolute;inset:0;background:#ff00ff;z-index:2147483647;pointer-events:none;transition:none;animation:none;will-change:transform';n.append(probe);
    });
    let before,coveredUnderlay;
    try{
      await page.evaluate(async()=>{await document.fonts.ready;await new Promise(requestAnimationFrame);await new Promise(requestAnimationFrame);});
      const overlap=await page.evaluate(()=>{
        const my=document.getElementById('android-my-page').getBoundingClientRect(),settings=document.getElementById('host-workspace-region').getBoundingClientRect();
        const x=Math.ceil(settings.left)+1,y=Math.ceil(settings.top)+1;
        return {x,y,width:Math.floor(Math.min(my.right,settings.right,innerWidth)-x)-1,height:Math.floor(Math.min(settings.bottom,innerHeight)-y)-1};
      });
      assert.ok(overlap.width>40&&overlap.height>100);
      before=await page.screenshot({clip:overlap});
      await page.locator('#underlay-clip-probe').evaluate(n=>{n.style.backgroundColor='#00ff00';});
      coveredUnderlay=await page.screenshot({clip:overlap});
    }
    finally{await page.locator('#underlay-clip-probe').evaluate(n=>n.remove());}
    if(process.env.BILIKARA_MOBILE_UI_EVIDENCE){
      const directory=process.env.BILIKARA_MOBILE_UI_EVIDENCE;mkdirSync(directory,{recursive:true});
      writeFileSync(path.join(directory,'settings-overlap.png'),before);
      writeFileSync(path.join(directory,'settings-overlap-sentinel.png'),coveredUnderlay);
    }
    assert.equal(Buffer.compare(before,coveredUnderlay),0,'My must not paint anywhere covered by the transparent Settings page, including its lower blank space');
    assert.equal(await page.locator('#android-my-page').isVisible(),true);
    await nativeProgress('cancelled',.25);
    await page.evaluate(()=>Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region,.mobile-navigation-header')]
      .flatMap(node=>node.getAnimations().map(animation=>animation.finished))));
    assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),true);
    await nativeProgress('began',0);await nativeProgress('changed',.6);await nativeProgress('ended',.6);
    await page.locator('#host-workspace-settings').waitFor({state:'hidden'});
    assert.equal(await page.evaluate(()=>history.length),nativeLength);
    assert.deepEqual(await page.locator('#android-my-page,#host-workspace-region').evaluateAll(nodes=>nodes.map(n=>n.style.clipPath)),['',''],'finished navigation removes its temporary clipping');
  });

for (const platform of ['desktop', 'android', 'ios']) test(`${platform} display discovery distinguishes unsupported, empty, busy, failed and mirroring states`,
  {skip:unavailable,timeout:90000}, async t => {
    const {page} = await open(t, platform);
    const list = page.locator('#presentation-display-list'), outlined = () => list.evaluate(node => getComputedStyle(node).borderTopColor !== 'rgba(0, 0, 0, 0)');
    assert.equal(await list.getAttribute('data-discovery-status'), 'unsupported');
    assert.equal(await outlined(), false, 'guidance alone has no outline');
    assert.ok((await list.textContent()).trim().length > 10, 'unsupported UI must not be blank');
    assert.equal(await page.locator('#presentation-refresh-button').isDisabled(), true);
    await page.evaluate(() => {
      // Controlled discovery responses verify shared UI classification, not
      // physical AirPlay, Android display enumeration or UIKit Scene support.
      window.BilikaraNativePresentation = {invoke: async () => ({displays: []})};
    });
    for (const [expected, info, busy, error] of [
      ['discovering', null, true, ''], ['no_targets', {displays: []}, false, ''],
      ['failed', {displays: []}, false, 'enumeration failed'],
      ['mirroring_only', {displays: [], discoveryStatus: 'mirroring_only'}, false, ''],
      ['mirroring_only', {displays: [{id:'mirror',name:'Mirror',selectable:false,mirrored:true,controller:false}]}, false, ''],
      ['failed', {displays: null}, false, ''],
      ['failed', {displays: {}}, false, ''], ['failed', {displays: [null]}, false, ''],
    ]) {
      await page.evaluate(({info, busy, error}) => {
        state.presentationDisplayInfo = info; state.presentationDisplayBusy = busy;
        state.presentationDisplayError = error; state.presentationOutputRenderSignature = '';
        renderPresentationOutputControl();
      }, {info, busy, error});
      assert.equal(await list.getAttribute('data-discovery-status'), expected);
      assert.ok((await list.textContent()).trim().length > 0);
      assert.equal(await outlined(), info?.displays?.[0]?.id === 'mirror', expected);
      if (expected === 'no_targets') assert.match(await list.textContent(), /extended mode, not mirrored, then detect again/, 'both steps are named');
      // Without a screen the row says so and offers to look again before the switch, which cannot be used; there is nothing to choose.
      assert.deepEqual(await page.evaluate(() => ['presentation-output-button', 'presentation-detect-button', 'presentation-choose-button', 'presentation-output-choices']
        .map(id => document.getElementById(id).hidden)), [false, false, true, true], expected);
      assert.equal(await page.locator('#presentation-output-button').isDisabled(), true, expected);
      assert.equal(await page.locator('#presentation-detect-button').isDisabled(), busy, expected);
      assert.equal(await page.locator('#presentation-output-status').textContent(), await page.evaluate(expected =>
        t(expected === 'no_targets' ? 'display.presentationNoExternalDisplay' : `display.discovery.${expected}`), expected), expected);
    }
    await page.evaluate(() => {
      state.presentationDisplayInfo = {displays: [{id: 'external', name: 'Fixture display', selectable: true,
        controller: false, primary: false, builtIn: false, mirrored: false, width: 1920, height: 1080}], monitorCount: 1};
      state.presentationOutputRenderSignature = '';
      renderPresentationOutputControl();
    });
    assert.equal(await list.getAttribute('data-discovery-status'), 'available');
    assert.equal(await list.locator('[data-presentation-display-id="external"]').count(), 1);
    assert.equal(await outlined(), true);
    const shown = () => page.evaluate(() => ['presentation-output-button', 'presentation-detect-button', 'presentation-choose-button', 'presentation-output-choices']
      .map(id => !document.getElementById(id).hidden));
    // The button beside the switch unfolds the screens; they are open by themselves until one is chosen.
    await page.evaluate(() => { state.presentationSelectedDisplayId = 'external'; renderPresentationOutputControl(); });
    assert.deepEqual(await shown(), [true, false, true, false]);
    await page.evaluate(() => {
      state.presentationDisplayInfo.displays.push({...state.presentationDisplayInfo.displays[0], id: 'second', name: 'Second display'});
      state.presentationOutputRenderSignature = ''; renderPresentationOutputControl();
    });
    assert.deepEqual(await shown(), [true, false, true, false]);
    await page.evaluate(() => document.getElementById('presentation-choose-button').click());
    assert.deepEqual(await shown(), [true, false, true, true]);
    await page.evaluate(() => { document.getElementById('presentation-choose-button').click(); state.presentationChoicesOpen = undefined;
      state.presentationSelectedDisplayId = ''; state.presentationOutputRenderSignature = ''; renderPresentationOutputControl(); });
    assert.deepEqual(await shown(), [true, false, true, true]);
    // A phone does not know where its screens stand: it draws their shapes side by side, as high as each other.
    const shapes = await page.evaluate(async () => {
      const [screen] = state.presentationDisplayInfo.displays;
      // Opening the menu reads the screens again.
      document.getElementById('presentation-settings-toggle').click();
      await new Promise(resolve => setTimeout(resolve, 300));
      state.presentationDisplayInfo = {displays: [{...screen, id: 'own', width: 390, height: 844, controller: true, selectable: false},
        {...screen, positionX: 0, positionY: 0}], monitorCount: 2};
      state.presentationOutputRenderSignature = ''; renderPresentationOutputControl();
      await new Promise(resolve => setTimeout(resolve, 400)); renderPresentationDisplayMap();
      return [...document.querySelectorAll('#presentation-display-map .presentation-display-screen')].map(node => {
        const box = node.getBoundingClientRect(); return {id: node.dataset.displayMapId, left: box.left, right: box.right, height: Math.round(box.height), wide: box.width > box.height};
      });
    });
    if (platform === 'desktop') assert.deepEqual(shapes, [], 'a computer draws only the real arrangement');
    else {
      assert.deepEqual(shapes.map(shape => [shape.id, shape.wide]), [['own', false], ['external', true]]);
      assert.ok(shapes[0].right < shapes[1].left && shapes[0].height === shapes[1].height && shapes[1].height >= 44, JSON.stringify(shapes));
    }
  });
for (const platform of ['desktop', 'android', 'ios']) test(`${platform} offers no fullscreen while a TV plays the song`, {skip:unavailable,timeout:60000}, async t => {
  const {page} = await open(t, platform), button = page.locator('#player-fullscreen-button');
  const target = value => page.evaluate(value => { fetchState = async () => {}; state.eventSource?.close();
    state.data.media_output = {...state.data.media_output, target: value}; renderPlayerFullscreenButton(); }, value);
  await target('local'); assert.equal(await button.isVisible(), true);
  await target('cast'); assert.equal(await button.isVisible(), false, 'there is no picture here to enlarge');
  await target('local'); assert.equal(await button.isVisible(), true);
});
async function screenshot(page,name) {
  if (!process.env.BILIKARA_MOBILE_UI_EVIDENCE) return;
  mkdirSync(process.env.BILIKARA_MOBILE_UI_EVIDENCE,{recursive:true});
  await page.screenshot({path:path.join(process.env.BILIKARA_MOBILE_UI_EVIDENCE,name+'.png')});
}

test('desktop keeps network readings visible in the Request workspace', {skip:unavailable},async t=>{
  const {page,host}=await open(t,'desktop');
  await host.api('/api/diagnostics/network',{enabled:true});
  const button=page.locator('#network-status-button');
  await button.waitFor();
  await page.locator('#work-rail-request').click();
  await page.locator('#url-input').waitFor();
  assert.equal(await button.isVisible(),true);
});

for (const nativeDock of [false,true]) test(`iOS ${nativeDock?'native':'web'} dock shows phone network readings only on Playback`, {skip:unavailable,timeout:60000},async t=>{
  const {page,host}=await open(t,'ios',{nativeDock});
  if(nativeDock) await page.waitForFunction(()=>document.documentElement.dataset.iosNativeDock==='true');
  const pages=['playback','queue','request','users','my'];
  const select=async name=>{
    if(nativeDock) await page.evaluate(index=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index}})),pages.indexOf(name));
    else await go(page,name);
    await page.waitForFunction(name=>document.documentElement.dataset.hostPage===name,name);
  };
  await select('playback');
  await host.api('/api/diagnostics/network',{enabled:true});
  const button=page.locator('#network-status-button');
  await button.waitFor();
  const original=await button.elementHandle();
  await button.click();
  assert.equal(await button.getAttribute('aria-expanded'),'true');
  for(const name of pages.slice(1)) {
    await select(name);
    assert.equal(await button.isVisible(),false,name);
    assert.equal(await button.getAttribute('aria-expanded'),'false',name);
    assert.equal(await page.locator('.topbar .top-controls').evaluate(node=>node.getClientRects().length),0,name);
  }
  await page.locator('#android-open-settings').click();
  assert.equal(await button.isVisible(),false);
  await select('playback');
  await button.waitFor();
  assert.ok(await original.evaluate(node=>node===document.getElementById('network-status-button')));
  await select('request');
  await page.setViewportSize({width:1024,height:768});
  await page.waitForFunction(()=>document.documentElement.dataset.hostLayout==='landscape');
  assert.equal(await button.isVisible(),true,'tablet Request workspace');
});

test('desktop at the native minimum with mixed touch input keeps its rail and workspace', {skip:unavailable,timeout:90000},async t=>{
  const {page}=await open(t,'desktop');
  await page.locator('#work-rail-request').click();
  await page.locator('#url-input').waitFor({state:'visible'});
  for (const width of [700,900,700]) {
    await page.setViewportSize({width,height:600});
    assert.equal(await page.locator('#android-host-dock').isVisible(),false);
    assert.equal(await page.locator('#work-rail-request').isVisible(),true);
    assert.equal(await page.evaluate(()=>window.BilikaraIOSHost || window.BilikaraAndroidPlayback || null),null);
    assert.equal(await page.locator('#url-input').isVisible(),true);
    assert.equal(await page.evaluate(()=>document.documentElement.dataset.hostLayout),'landscape');
  }
  await screenshot(page,'desktop-700-touch');
});

test('iOS shares mobile navigation across languages/rotation and retains live nodes, drafts and keyboard geometry', {skip:unavailable,timeout:150000},async t=>{
  const {page}=await open(t,'ios',{keyboard:true,media:true});
  await page.waitForFunction(()=>window.BilikaraHostLayout && window.BilikaraIOSHost && state.hostPlaybackSession?.readyCommitted
    && document.querySelectorAll('#player-frame video, #player-frame audio').length === 2
    && [...document.querySelectorAll('#player-frame video, #player-frame audio')].every(node=>node.duration>=89.9));
  await page.evaluate(()=>{
    window.mobileMedia=[...document.querySelectorAll('#player-frame video, #player-frame audio')].map(node=>({node,parent:node.parentElement}));
    window.mobileSession=state.hostPlaybackSession;
    if (!window.mobileSession) throw Error('A live shared playback session is required');
    document.documentElement.style.setProperty('--ios-safe-top','47px');
    document.documentElement.style.setProperty('--ios-safe-bottom','34px');
  });
  for (const [language,theme] of [['zh','light'],['en','dark'],['ja','blue']]) {
    await page.evaluate(({language,theme})=>{setLanguage(language);applyTheme(theme);},{language,theme});
    for (const name of ['playback','queue','request','users','my']) {
      await go(page,name);
      assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),name);
      const targets=await page.locator('#android-host-dock button').evaluateAll(nodes=>nodes.map(node=>{
        const box=node.getBoundingClientRect();return box.width>=44 && box.height>=44 && box.left>=0 && box.right<=innerWidth && box.bottom<=innerHeight-34;
      }));
      assert.deepEqual(targets,[true,true,true,true,true]);
      assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+1),false);
    }
  }
  await go(page,'request');
  await page.locator('#url-input').fill('unsent mobile draft');
  await page.locator('#url-input').evaluate(input=>input.setSelectionRange(7,13));
  const dock=await page.locator('#android-host-dock').boundingBox();
  await page.evaluate(()=>{visualViewport.height=520;visualViewport.dispatchEvent(new Event('resize'));});
  await page.waitForFunction(()=>BilikaraIOSHost.diagnostics().keyboard_inset===324);
  assert.deepEqual(await page.locator('#android-host-dock').boundingBox(),dock,'Keyboard must not move the dock');
  assert.ok((await page.locator('.shell-body').evaluate(node=>parseFloat(getComputedStyle(node).paddingBottom)))>=234);
  await page.evaluate(()=>{visualViewport.scale=2;visualViewport.dispatchEvent(new Event('resize'));});
  await page.waitForFunction(()=>BilikaraIOSHost.diagnostics().keyboard_inset===0);
  await page.locator('#url-input').blur();
  await page.evaluate(()=>{visualViewport.height=innerHeight;visualViewport.scale=1;});
  for (const viewport of [{width:844,height:390},{width:320,height:736},{width:393,height:844}]) {
    await page.setViewportSize(viewport);
    await page.waitForFunction(()=>BilikaraHostLayout.isPortrait()===(innerWidth<700));
    assert.equal(await page.locator('#url-input').inputValue(),'unsent mobile draft');
    assert.deepEqual(await page.locator('#url-input').evaluate(input=>[input.selectionStart,input.selectionEnd]),[7,13]);
    assert.equal(await page.evaluate(()=>mobileMedia.every(({node,parent})=>node.isConnected && node.parentElement===parent && [...document.querySelectorAll('video,audio')].includes(node))),true);
    assert.equal(await page.evaluate(()=>mobileSession===state.hostPlaybackSession),true);
  }
  // My now retains account and quick playback controls. A short viewport
  // still exercises a genuine nonzero offset, with no artificial filler.
  await page.setViewportSize({width:393,height:520});
  await go(page,'my');
  // Save the furthest reachable offset, where Settings is actually tappable.
  const scroll=await page.locator('#android-my-scroll').evaluate(port=>Math.floor(port.scrollHeight-port.clientHeight));
  assert.ok(scroll>0,'My scrolls on this viewport');
  const point=await page.locator('#android-open-settings').evaluate((button,offset)=>{
    const port=document.querySelector('#android-my-scroll');
    port.scrollTop=offset;
    const viewport=port.getBoundingClientRect(),rect=button.getBoundingClientRect();
    const x=rect.left+rect.width/2;
    const y=(Math.max(viewport.top,rect.top)+Math.min(viewport.bottom,rect.bottom))/2;
    return {x,y,scrollTop:port.scrollTop,hitsButton:button.contains(document.elementFromPoint(x,y))};
  },scroll);
  assert.equal(point.scrollTop,scroll);
  assert.equal(point.hitsButton,true,'Settings must be reachable at the saved scroll position');
  // A locator click can scroll a partially visible button before the page receives the event.
  await page.mouse.click(point.x,point.y);
  await page.locator('#host-workspace-settings').waitFor({state:'visible'});
  await page.locator('#android-settings-back').click();
  await page.locator('#android-my-page').waitFor({state:'visible'});
  await page.evaluate(()=>Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region')]
    .flatMap(node=>node.getAnimations().map(animation=>animation.finished))));
  assert.equal(await page.locator('#android-my-scroll').evaluate(node=>node.scrollTop),scroll);
  assert.deepEqual(await page.evaluate(()=>[document.documentElement.dataset.hostPlatform,
    Boolean(window.BilikaraAndroidPlatform),Boolean(window.BilikaraAndroidExport),Boolean(window.BilikaraAndroidPlayback),isAndroidNativePlaybackRuntime()]),['ios',false,false,false,false]);
  await page.setViewportSize({width:393,height:844});
  await screenshot(page,'ios-my-blue-safe-areas');
  await page.evaluate(()=>applyTheme('light'));
  await screenshot(page,'ios-my-safe-areas');
  await go(page,'request');
  await go(page,'users');
  await page.goBack();
  await page.waitForFunction(()=>document.documentElement.dataset.hostPage==='request');
  assert.equal(await page.locator('#url-input').inputValue(),'unsent mobile draft');
  await screenshot(page,'ios-request-draft');
});

test('iOS uses shared result pagination and keeps an asynchronous action busy through navigation', {skip:unavailable,timeout:90000},async t=>{
  const {page}=await open(t,'ios',{expectedHttpErrors:['/api/playlist/add']});
  const items=Array.from({length:30},(_,i)=>({bvid:'BV'+String(i+1).padStart(10,'0'),title:'Mobile song '+(i+1),owner_name:'Fixture'}));
  await page.route('**/api/catalog/search?**',route=>{
    const query=new URL(route.request().url()),offset=Number(query.searchParams.get('offset')),limit=Number(query.searchParams.get('limit'));
    return route.fulfill({json:{ok:true,data:{items:items.slice(offset,offset+limit),matched_count:30,has_more:offset+limit<30,next_offset:Math.min(30,offset+limit)}}});
  });
  await go(page,'request');
  await page.locator('[data-request-view="search"]').click();
  await page.locator('#shared-search-form input').fill('Mobile');
  await page.locator('#shared-search-button').click();
  const pager=page.locator('#request-search-shared .result-pager');
  await pager.locator('[data-page-input]').waitFor();
  await pager.locator('[data-page-action="next"]').click();
  await page.waitForFunction(()=>document.querySelector('#request-search-shared [data-page-input]').value==='2');
  assert.notEqual(await page.locator('#shared-search-results .search-result-title').first().textContent(),'Mobile song 1');
  const bounds=await pager.boundingBox(),dock=await page.locator('#android-host-dock').boundingBox();
  assert.ok(bounds.y+bounds.height<=dock.y,'Pager stays in its bounded page above navigation');
  await page.locator('#android-request-tabs [data-request-back]').click();
  await page.locator('#url-input').fill('BV1z84y1p7oS');
  let release, requests=0;
  const barrier=new Promise(resolve=>release=resolve);
  await page.route('**/api/playlist/add',async route=>{requests++;await barrier;await route.continue();});
  t.after(()=>release());
  const button=page.locator('#add-form button[type=submit]');
  await button.click();
  await page.waitForFunction(()=>document.querySelector('#add-form button[type=submit]').getAttribute('aria-busy')==='true');
  await go(page,'queue');await go(page,'request');
  await page.evaluate(()=>setLanguage('en'));
  assert.equal(await button.isDisabled(),true);
  await button.dispatchEvent('click');
  assert.equal(requests,1,'Repeated activation must not start another request');
  release();
  await page.waitForFunction(()=>!document.querySelector('#add-form button[type=submit]').disabled);
  assert.equal(await button.getAttribute('aria-busy'),null);
  await screenshot(page,'ios-pending-action-restored');
});

test('iOS compact dock reserves the safe area once and grows for larger navigation text', {skip:unavailable,timeout:120000}, async t=>{
  const {page}=await open(t,'ios');
  await go(page,'my');
  await page.evaluate(()=>document.documentElement.style.setProperty('--ios-safe-top','47px'));
  for (const width of [320,393,430]) for (const font of [16,24]) for (const bottom of [0,34]) {
    await page.setViewportSize({width,height:844});
    await page.evaluate(({font,bottom})=>{
      document.documentElement.style.fontSize=`${font}px`;
      document.documentElement.style.setProperty('--ios-safe-bottom',`${bottom}px`);
      setLanguage('zh');
    },{font,bottom});
    await page.waitForFunction(({font,bottom})=>{
      const dock=document.getElementById('android-host-dock');
      const buttonHeight=parseFloat(document.documentElement.style.getPropertyValue('--ios-dock-button-height'));
      const height=dock.getBoundingClientRect().height;
      return (font===16 ? height===56+bottom : height>=63+bottom)
        && Number.isFinite(buttonHeight)&&Math.abs(height-buttonHeight-11-bottom)<1
        && [...dock.querySelectorAll('button > span')].filter(n=>n.getClientRects().length)
          .every(n=>n.scrollWidth<=n.clientWidth+1&&n.scrollHeight<=n.clientHeight+1);
    },{font,bottom});
    const measured=await page.locator('#android-host-dock').evaluate((dock,bottom)=>{
      const box=dock.getBoundingClientRect(),style=getComputedStyle(dock);
      const buttons=[...dock.querySelectorAll('button')].map(node=>{
        const b=node.getBoundingClientRect();
        return {width:b.width,height:b.height,bottom:b.bottom,left:b.left,right:b.right,
          labels:[...node.querySelectorAll('span')].filter(n=>n.getClientRects().length).map(n=>({width:n.clientWidth,scroll:n.scrollWidth,height:n.clientHeight,scrollHeight:n.scrollHeight})),
          icon:[node.querySelector('svg').getBoundingClientRect().width,node.querySelector('svg').getBoundingClientRect().height]};
      });
      return {height:box.height,bottom:box.bottom,main:box.height-bottom,padding:parseFloat(style.paddingBottom),buttons};
    },bottom);
    assert.equal(measured.bottom,844);
    assert.equal(measured.padding,6+bottom);
    if(font===16) assert.equal(measured.main,56,JSON.stringify({width,font,bottom,measured}));
    else assert.ok(measured.main>=56);
    assert.equal(measured.buttons.length,5);
    for(const target of measured.buttons){
      assert.ok(target.width>=44&&target.height>=44&&target.left>=0&&target.right<=width&&target.bottom<=844-bottom);
      assert.deepEqual(target.icon,[24,24]);
      for(const label of target.labels){assert.ok(label.scroll<=label.width+1);assert.ok(label.scrollHeight<=label.height+1);}
    }
    if(width===393&&font===16&&bottom===34) await screenshot(page,'ios-compact-dock-safe-area');
    if(width===320&&font===24&&bottom===34) await screenshot(page,'ios-compact-dock-large-text');
  }
});


test('iOS native dock mirrors shared routes, reserves height once and keeps modal geometry and hides for fullscreen', {skip:unavailable,timeout:120000}, async t => {
  const {page} = await open(t,'ios',{nativeDock:true});
  await page.waitForFunction(()=>document.documentElement.dataset.iosNativeDock==='true');
  const labels = await page.locator('#android-host-dock button').evaluateAll(buttons => buttons.map(button =>
    [...button.querySelectorAll(':scope > span')].find(label => getComputedStyle(label).display !== 'none')?.textContent.trim().replace(/\s+/g,' ')));
  assert.deepEqual(await page.evaluate(()=>nativeDockRequests.at(-1).labels), labels, 'native labels exclude hidden short/full duplicates');
  assert.equal(await page.locator('#android-host-dock').isVisible(),false);
  assert.equal(await page.evaluate(()=>getComputedStyle(document.documentElement).getPropertyValue('--mobile-dock-height').trim()),'83px');
  await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}})));
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.selected===4);
  assert.equal(await page.locator('#android-my-page').isVisible(),true);
  await page.evaluate(() => {
    applyTheme('blue');
    for (const index of [0,2,3,4]) dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index}}));
  });
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.selected===4 && nativeDockRequests.at(-1)?.accent[1]===210);
  assert.deepEqual(await page.evaluate(()=>nativeDockRequests.at(-1).accent), [0,210,255]);
  assert.ok(await page.evaluate(()=>nativeDockRequests.every((v,i,list)=>!i || v.sequence>list[i-1].sequence)));
  await page.evaluate(()=>document.getElementById('cast-modal').classList.remove('hidden'));
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.modal_covered===true && nativeDockRequests.at(-1)?.interactive===false);
  assert.equal(await page.evaluate(()=>nativeDockRequests.at(-1).visible),true);
  assert.equal(await page.evaluate(()=>getComputedStyle(document.documentElement).getPropertyValue('--mobile-dock-height').trim()),'83px');
  await page.evaluate(()=>document.getElementById('cast-modal').classList.add('hidden'));
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.visible===true && nativeDockRequests.at(-1)?.interactive===true);
  await page.evaluate(()=>document.body.classList.add('is-tauri-fullscreen-active'));
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.visible===false);
  await page.evaluate(()=>document.body.classList.remove('is-tauri-fullscreen-active'));
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.visible===true);
});

test('iOS phone karaoke stats covers the native dock until exit completes', {skip:unavailable,timeout:60000}, async t => {
  const {page} = await open(t,'ios',{nativeDock:true});
  await page.waitForFunction(()=>document.documentElement.dataset.iosNativeDock==='true');
  await page.route('**/api/stats/summary?*',route=>route.fulfill({json:{ok:true,data:{
    scope:'device',range:'all',totals:{plays:2,distinct_songs:1,sessions:1,distinct_singers:1,unnamed_plays:0},
    top_songs:[{bvid:'BV1234567890',title:'Fixture song',count:2,owner_name:'Fixture owner'}],
    top_tags:[],karaoke_king:[],night_owl:null,
  }}}));
  await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}})));
  await page.locator('[data-android-workspace="history"]').click();
  const entry=page.locator('#history-stats-button'),panel=page.locator('#play-stats');
  const buttonTheme=n=>[getComputedStyle(n).backgroundColor,getComputedStyle(n).color];
  assert.deepEqual(await entry.evaluate(buttonTheme),await page.locator('#history-export-button').evaluate(buttonTheme));
  assert.equal(await entry.locator('[aria-hidden="true"]').count(),0);
  await entry.click();
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.visible===false && nativeDockRequests.at(-1)?.modal_covered);
  const next=panel.locator('[data-go="1"]');
  await next.waitFor();
  const poster=await panel.locator('.sc--intro.is-active').boundingBox();
  assert.ok(poster.y+poster.height>844-83,'the deck extends into the area previously taken by the dock');
  assert.equal(await panel.locator('.deck-nav, .deck-count').count(),0);
  await panel.locator('.deck-hint.is-visible').waitFor();
  await next.click();
  await panel.locator('[data-card=song].is-active').waitFor();
  await panel.locator('[data-act=close]').evaluate(node=>{
    node.click();
    if (!node.closest('dialog').open || nativeDockRequests.at(-1)?.visible) throw new Error('The dock was restored during stats exit');
  });
  await panel.waitFor({state:'detached'});
  await page.waitForFunction(()=>nativeDockRequests.at(-1)?.visible && nativeDockRequests.at(-1)?.interactive);
  assert.equal(await entry.getAttribute('aria-expanded'),'false');
  assert.equal(await entry.evaluate(node=>document.activeElement===node),true);
});


test('iOS native dock failure retains the accessible Web navigation fallback', {skip:unavailable,timeout:120000}, async t => {
  const {page} = await open(t,'ios',{nativeDock:'unavailable'});
  await page.waitForFunction(()=>nativeDockRequests.length>0);
  assert.equal(await page.locator('#android-host-dock').isVisible(),true);
  assert.equal(await page.evaluate(()=>document.documentElement.dataset.iosNativeDock),undefined);
  await go(page,'my');
  assert.equal(await page.locator('#android-my-page').isVisible(),true);
});

for (const platform of ['desktop','android','ios']) test(`${platform} part selection opens above details and cancel preserves its request context`,
  {skip:unavailable,timeout:60000},async t=>{
    const {page}=await open(t,platform,{expectedHttpErrors:['/api/playlist/add']});
    if(platform==='desktop')await page.locator('#work-rail-request').click();else await go(page,'request');
    let requests=0;
    await page.route('**/api/playlist/add',async route=>{
      requests++;
      return route.fulfill({status:400,contentType:'application/json',body:JSON.stringify({ok:false,error:'Select parts',code:'manual_binding_required',binding:{preferred_page:1,pages:[{page:1,part:'Video',audio_source:'dash'},{page:2,part:'Instrumental',audio_source:'durl'}]}})});
    });
    await page.evaluate(()=>{
      document.getElementById('search-query').value='preserved search draft';
      searchDetailController.open({url:'https://www.bilibili.com/video/BV17x411w7KC',bvid:'BV17x411w7KC',title:'Part selection regression'});
    });
    const detail=page.locator('.song-detail-view:not(.hidden)'),button=detail.locator('[data-song-detail-request]');
    for(let attempt=0;attempt<2;attempt++){
      await button.click();await page.locator('#binding-modal').waitFor({state:'visible'});
      await page.locator('#binding-modal .selection-modal-card').evaluate(n=>Promise.allSettled(n.getAnimations().map(a=>a.finished)));
      const over=await page.locator('#binding-modal-cancel').evaluate(n=>{const r=n.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return n.contains(hit)?'':`${hit?.outerHTML.slice(0,160)} at ${JSON.stringify(r)}`;});
      assert.equal(over,'','part dialog must receive input above its still-open detail dialog');
      const hints=page.locator('#binding-modal .part-audio-hint');
      assert.equal(await hints.count(),0,'a part whose audio is extracted from the full video carries no explanatory hint');
      assert.equal(await page.locator('#binding-audio-options input[value="2"]').count(),1,'the extracted part stays selectable');
      await page.locator('#binding-audio-options input[value="2"]').check();
      await page.locator('#binding-modal-cancel').click();
      assert.equal(await detail.isVisible(),true);
      assert.equal(await detail.locator('[data-song-detail-title]').textContent(),'Part selection regression');
      assert.equal(await page.locator('#search-query').inputValue(),'preserved search draft');
      assert.equal(await button.isEnabled(),true);
    }
    assert.equal(requests,2,'cancel does not submit a request or duplicate handlers');
  });

for(const platform of ['android','ios'])test(`${platform} unframed phone pages keep dock overlays, dividers and reachable final controls`,{skip:unavailable,timeout:60000},async t=>{
  const {page}=await open(t,platform,{media:true,nativeDock:platform==='ios'});
  const visit=async name=>{
    if(platform==='ios')await page.evaluate(index=>window.dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index}})),['playback','queue','request','users','my'].indexOf(name));
    else await go(page,name);
    await page.evaluate(()=>Promise.allSettled([...document.querySelectorAll('#android-my-page,#host-workspace-region')].flatMap(n=>n.getAnimations().map(a=>a.finished))));
  };
  await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
  await page.evaluate(()=>{const s=state.hostPlaybackSession;setSplitPlaybackIntent(s.video,s.audio,false);window.pageScrollPair={session:s,video:s.video,audio:s.audio};});
  await page.setViewportSize({width:393,height:520});
  for(const name of ['playback','my']){
    await visit(name);
    const selector=name==='playback'?'#stage-control-tray':'.android-my-scroll';
    const frameBefore=await page.locator('#player-frame').boundingBox();
    const result=await page.locator(selector).evaluate((n,name)=>{
      n.scrollTop=n.scrollHeight;
      const r=n.getBoundingClientRect(),dock=document.getElementById('android-host-dock').getBoundingClientRect();
      const last=n.lastElementChild;
      const end=last.getBoundingClientRect();
      return {bottom:r.bottom,dockTop:dock.top,dockBottom:dock.bottom,scroll:n.scrollTop,lastBottom:end.bottom,overflow:n.scrollHeight-n.clientHeight};
    },name);
    assert.ok(Math.abs(result.bottom-(platform==='ios'?result.dockBottom:result.dockTop))<=1,
      'native Glass keeps actual content behind the bar; ordinary docks retain bounded scrollports: '+JSON.stringify(result));
    if(name==='playback'){
      const frameAfter=await page.locator('#player-frame').boundingBox();
      assert.deepEqual(frameAfter,frameBefore,'control scrolling keeps the stage fixed');
      assert.equal(await page.locator('.left-column').evaluate(n=>n.scrollTop),0);
    }
    assert.ok(result.overflow>0&&result.scroll>0,'short pages expand instead of clipping their last groups');
    assert.ok(result.lastBottom<=result.dockTop-12,'last group can be reached above the dock: '+JSON.stringify(result));
    if(name==='my'){
      for(const theme of ['light','dark','blue']){
        await page.evaluate(theme=>applyTheme(theme),theme);
        const groups=await page.locator('.android-my-scroll > .android-my-card').evaluateAll(nodes=>nodes.filter(n=>n.getClientRects().length).map(n=>{const s=getComputedStyle(n);return {id:n.id,height:n.getBoundingClientRect().height,border:s.borderTopWidth,bg:s.backgroundColor,radius:s.borderRadius,padding:s.padding,inline:s.paddingLeft+' '+s.paddingRight,margin:s.marginBottom};}));
        assert.deepEqual(groups.map(group=>group.id),['android-settings-slot','android-account-slot'],'My retains runtime quick controls before account');
        for(const [id,home] of [['cast-settings','presentation-settings-panel'],['ear-monitor-host-settings','host-workspace-settings']]){
          assert.equal(await page.locator('#'+id).evaluate((node,home)=>Boolean(node.closest('#'+home)),home),true,id+' has one home in every layout');
          assert.equal(await page.locator('#'+id).count(),1,id+' keeps its single controller-bound node');
        }
        // B3 D4: the collapsed one-row login card is 44px with 14px inline insets; other groups keep 14px on every side.
        assert.ok(groups.every(g=>g.border==='1px'&&g.bg!=='rgba(0, 0, 0, 0)'&&g.radius==='14px'&&g.margin==='0px'
          &&(g.id==='android-account-slot'?g.inline==='14px 14px'&&Math.abs(g.height-44)<=0.5:g.padding==='14px')),JSON.stringify(groups));
        const rows=await page.locator('#cache-panel > .cache-panel-row').evaluateAll(nodes=>nodes.filter(n=>n.getClientRects().length).map(n=>{const s=getComputedStyle(n);return {border:s.borderTopWidth,top:s.paddingTop,bottom:s.paddingBottom};}));
        assert.ok(rows.length>=4);assert.equal(rows[0].border,'0px');assert.equal(rows[0].top,'0px');assert.equal(rows.at(-1).bottom,'0px');
        assert.ok(rows.slice(1).every(r=>r.border==='1px'),'only internal functional rows have dividers');
      }
      await page.evaluate(()=>applyTheme('light'));
    }
  }
  await visit('queue');
  const gap=await page.evaluate(()=>document.getElementById('queue-current').getBoundingClientRect().top-document.getElementById('android-queue-tabs').getBoundingClientRect().bottom);
  assert.ok(gap>=12&&gap<=20,'tabs retain a readable gap above the first song: '+gap);
  const padding=await page.locator('#queue-current').evaluate(n=>[getComputedStyle(n).paddingTop,getComputedStyle(n).paddingBottom]);assert.deepEqual(padding,['8px','8px']);
  assert.equal(await page.evaluate(()=>pageScrollPair.session===state.hostPlaybackSession&&pageScrollPair.video===state.hostPlaybackSession.video&&pageScrollPair.audio===state.hostPlaybackSession.audio),true,'layout and scrolling retain the same media pair');
});

for(const [platform,nativeDock] of [['android',false],['ios',false],['ios',true]])test(
  `${platform} ${nativeDock?'native':'web'} dock keeps the playback scrollbar outside the controls [IOS-09-02]`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform,{media:true,keyboard:true,nativeDock});
    await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
    await page.evaluate(()=>{
      const session=state.hostPlaybackSession;setSplitPlaybackIntent(session.video,session.audio,false);
      window.playbackScrollNodes={session,video:session.video,audio:session.audio};
    });
    const samples=[];
    for(const [width,height] of [[320,568],[375,667],[393,852],[430,932],[393,520]]){
      await page.setViewportSize({width,height});
      for(const theme of ['light','dark','blue']){
        await page.evaluate(theme=>applyTheme(theme),theme);
        await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        const stageBefore=await page.locator('#player-frame').boundingBox();
        await page.locator('#stage-control-tray').evaluate(n=>{n.scrollTop=n.scrollHeight;});
        const sample=await page.evaluate(()=>{
          const rect=selector=>{const r=document.querySelector(selector).getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom};};
          const tray=document.getElementById('stage-control-tray'),last=document.getElementById('stage-extended-controls').lastElementChild;
          const glow=getComputedStyle(document.querySelector('.player-panel'),'::before');
          return {viewport:innerWidth,scroller:rect('#stage-control-tray'),controls:rect('#stage-extended-controls'),last:rect('#'+last.id),dock:rect('#android-host-dock'),
            buttons:[...last.querySelectorAll('button,input')].filter(n=>n.getClientRects().length).map(n=>{const r=n.getBoundingClientRect();return {top:r.top,bottom:r.bottom};}),
            overflow:tray.scrollHeight-tray.clientHeight,scrollTop:tray.scrollTop,glowVisible:glow.display!=='none'&&glow.content!=='none',
            outerScroll:[document.scrollingElement.scrollTop,document.querySelector('.left-column').scrollTop]};
        });
        samples.push({width,height,theme,...sample});
        if(process.env.BILIKARA_MOBILE_UI_EVIDENCE){
          const out=process.env.BILIKARA_MOBILE_UI_EVIDENCE;mkdirSync(out,{recursive:true});
          writeFileSync(path.join(out,`playback-scroll-${platform}-${nativeDock?'native':'web'}.json`),JSON.stringify(samples,null,2));
          if(samples.length===1||(width===393&&height===520&&theme==='light'))await page.screenshot({path:path.join(out,`playback-scroll-${platform}-${nativeDock?'native':'web'}.png`)});
        }
        assert.equal(sample.glowVisible,false,'mobile inline playback has no residual glow');
        assert.ok(Math.abs(sample.scroller.right-width)<=1&&Math.abs(sample.scroller.left)<=1,'the scrollbar viewport reaches the outer page edge: '+JSON.stringify(sample));
        assert.ok(Math.abs(sample.controls.left-14)<=1&&Math.abs(width-sample.controls.right-14)<=1,'the white controls keep equal 14px outer gutters: '+JSON.stringify(sample));
        assert.ok(Math.abs(sample.scroller.bottom-sample.dock[nativeDock?'bottom':'top'])<1,
          'only native Glass extends the real continuous scrollport beneath the bar: '+JSON.stringify(sample));
        assert.ok(sample.last.top>=sample.scroller.top-1&&sample.last.bottom<=Math.min(sample.scroller.bottom,sample.dock.top-12)+1&&sample.buttons.every(r=>r.top>=sample.scroller.top-1&&r.bottom<=sample.scroller.bottom+1),'the complete final group, labels and controls remain reachable: '+JSON.stringify(sample));
        assert.deepEqual(sample.outerScroll,[0,0]);
        assert.deepEqual(await page.locator('#player-frame').boundingBox(),stageBefore,'only the lower control region scrolls');
      }
    }
    await page.setViewportSize({width:393,height:667});
    await page.locator('#stage-extended-controls .section-tag,#stage-extended-controls input').evaluateAll(nodes=>nodes.forEach(n=>{n.style.fontSize='20px';}));
    for(const language of ['zh','en','ja']){
      await page.evaluate(language=>setLanguage(language),language);
      if(platform==='ios'){
        assert.equal(await page.locator('#key-shift-input').isEnabled(),true);
        await page.locator('#key-shift-input').focus();
        await page.evaluate(()=>{visualViewport.height=410;visualViewport.dispatchEvent(new Event('resize'));});
        await page.waitForFunction(()=>parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--mobile-ime-height'))>200);
      }
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      await page.locator('#stage-control-tray').evaluate(n=>{n.scrollTop=n.scrollHeight;});
      const final=await page.evaluate(()=>{
        const tray=document.getElementById('stage-control-tray').getBoundingClientRect(),last=document.getElementById('stage-extended-controls').lastElementChild.getBoundingClientRect();
        return {top:tray.top,bottom:tray.bottom,lastTop:last.top,lastBottom:last.bottom,keyboardTop:visualViewport.height,
          field:document.getElementById('key-shift-input').getBoundingClientRect().bottom};
      });
      assert.ok(final.lastTop>=final.top-1&&final.lastBottom<=final.bottom+1,JSON.stringify({language,...final}));
      if(platform==='ios')assert.ok(final.bottom<=final.keyboardTop&&final.field<=final.keyboardTop,JSON.stringify(final));
    }
    if(platform==='ios'){
      await page.locator('#key-shift-input').blur();
      await page.evaluate(()=>{visualViewport.height=innerHeight;visualViewport.dispatchEvent(new Event('resize'));});
      await page.waitForFunction(()=>parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--mobile-ime-height'))===0);
    }
    assert.equal(await page.evaluate(()=>playbackScrollNodes.session===state.hostPlaybackSession&&playbackScrollNodes.video===state.hostPlaybackSession.video&&playbackScrollNodes.audio===state.hostPlaybackSession.audio),true,'geometry changes never replace media');
  });

for(const [platform,nativeDock] of [['android',false],['ios',false],['ios',true]])test(
  `${platform} ${nativeDock?'native':'web'} queue uses the available height and outer scrollbar [IOS-09-08]`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform,{media:true,nativeDock});
    await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
    await page.evaluate(()=>{fetchState=async()=>{};state.eventSource?.close();});
    // Replacing fetchState only stops future reads. Drain the active poll so
    // its response cannot replace the 12-row fixture with the Host's one row.
    await page.waitForFunction(()=>!state.statePollInFlight,null,{timeout:15000});
    await page.evaluate(()=>{
      const session=state.hostPlaybackSession;setSplitPlaybackIntent(session.video,session.audio,false);
      window.queueCapacityMedia={session,video:session.video,audio:session.audio};
      state.data.playlist=Array.from({length:12},(_,i)=>({id:`capacity-${i}`,display_title:`歌曲 ${i+1}：保持自然高度的两行标题与点歌信息`,requester_name:'Fixture singer',cache_status:'pending'}));
      render();
    });
    if(nativeDock)await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}})));
    else await go(page,'queue');
    const evidence=process.env.BILIKARA_CAPACITY_EVIDENCE,samples=[];
    let previousCount=0;
    for(const [width,height] of [[320,568],[375,667],[393,852],[430,932],[430,1024]]){
      await page.setViewportSize({width,height});
      if(platform==='ios')await page.evaluate(()=>{
        document.documentElement.style.setProperty('--ios-safe-top','59px');
        document.documentElement.style.setProperty('--ios-safe-bottom','34px');
      });
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      await page.locator('#playlist').evaluate(n=>{n.scrollTop=0;});
      const sample=await page.evaluate(()=>{
        const rect=n=>{const r=n.getBoundingClientRect();return {top:r.top,bottom:r.bottom,left:r.left,right:r.right,height:r.height,width:r.width};};
        const q=s=>rect(document.querySelector(s)),list=document.getElementById('playlist'),port=rect(list);
        const nodes=[...list.querySelectorAll('.song-item')],cards=nodes.map(rect),style=getComputedStyle(list),dock=q('#android-host-dock');
        return {width:innerWidth,height:innerHeight,heading:q('.topbar'),tabs:q('.android-page-tools'),stage:q('#host-workspace-queue .list-stage'),current:q('#queue-current'),port,
          rowIds:nodes.map(n=>n.dataset.id),firstTwo:cards.slice(0,2),complete:1+cards.filter(r=>r.top>=port.top-.5&&r.bottom<=Math.min(port.bottom,dock.top)+.5).length,
          currentToPending:cards[0].top-document.getElementById('queue-current').getBoundingClientRect().bottom,
          gap:parseFloat(style.rowGap),scrollRange:list.scrollHeight-list.clientHeight,scrollable:list.classList.contains('is-scrollable'),dock:q('#android-host-dock')};
      });
      samples.push(sample);
      if(evidence){mkdirSync(evidence,{recursive:true});writeFileSync(path.join(evidence,`queue-capacity-${platform}-${nativeDock?'native':'web'}.json`),JSON.stringify(samples,null,2));}
      assert.deepEqual(sample.rowIds,Array.from({length:12},(_,i)=>`capacity-${i}`),'capacity fixture remains intact: '+JSON.stringify(sample));
      assert.ok(sample.current.top>=sample.tabs.bottom-.5,'the first song clears the tabs');
      assert.ok(sample.complete>=previousCount,'more available height cannot reduce complete row capacity');previousCount=sample.complete;
      const required=sample.current.height+sample.currentToPending+sample.firstTwo[0].height+sample.gap+sample.firstTwo[1].height;
      if(sample.dock.top-sample.stage.top>=required)assert.ok(sample.complete>=3,JSON.stringify(sample));
      else assert.ok(height<=667,'only physically constrained phones may require scrolling for the third row');
      const dockBoundary=nativeDock?'bottom':'top';
      assert.ok(Math.abs(sample.port.bottom-sample.dock[dockBoundary])<1,
        `queue scrollport reaches the dock ${dockBoundary}: `+JSON.stringify(sample));
      assert.ok(Math.abs(sample.port.left)<1&&Math.abs(sample.port.right-width)<1,'queue scrollbar belongs at the page edge: '+JSON.stringify(sample));
      assert.equal(sample.scrollable,true,'overflow must become scrollable after resize');
      await page.locator('#playlist').evaluate(n=>{n.scrollTop=n.scrollHeight;});
      const last=await page.locator('#playlist .song-item').last().boundingBox();
      assert.ok(last.y>=sample.port.top-.5&&last.y+last.height<=sample.dock.top-12+.5,'the final complete card stays above the dock');
      if(evidence&&width===393)await page.screenshot({path:path.join(evidence,`queue-bottom-${platform}-${nativeDock?'native':'web'}.png`)});
      await page.locator('#playlist').evaluate(n=>{n.scrollTop=30;});
      const scroll=await page.locator('#playlist').evaluate(n=>n.scrollTop);
      if(nativeDock)await page.evaluate(()=>{dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}}));dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}}));});
      else {await go(page,'my');await go(page,'queue');}
      assert.ok(Math.abs(await page.locator('#playlist').evaluate(n=>n.scrollTop)-scroll)<1,'navigation preserves the queue scroll position');
    }
    await page.setViewportSize({width:844,height:393});
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    await page.setViewportSize({width:393,height:520});
    await page.evaluate(()=>{document.documentElement.style.fontSize='20px';setLanguage('ja');});
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
    await page.locator('#playlist .song-item').last().evaluate(n=>n.scrollIntoView({block:'end'}));
    const short=await page.locator('#playlist .song-item').last().evaluate(n=>{let owner=n.parentElement;while(owner&&getComputedStyle(owner).overflowY!=='auto')owner=owner.parentElement;const r=n.getBoundingClientRect(),p=owner.getBoundingClientRect(),stage=n.closest('.list-stage').getBoundingClientRect(),dock=document.getElementById('android-host-dock').getBoundingClientRect();return {row:r.toJSON(),port:p.toJSON(),stage:stage.toJSON(),dock:dock.toJSON(),scrollTop:owner.scrollTop,range:owner.scrollHeight-owner.clientHeight,outerScroll:document.scrollingElement.scrollTop,
      listHeight:n.parentElement.getBoundingClientRect().height,listPadding:getComputedStyle(n.parentElement).paddingBottom,stageClass:n.closest('.list-stage').className,rowShrink:getComputedStyle(n).flexShrink,listRows:[...n.parentElement.children].slice(-2).map(n=>n.getBoundingClientRect().height),
      stageGrid:getComputedStyle(n.closest('.list-stage')).gridTemplateRows,listMax:getComputedStyle(n.parentElement).maxHeight,listOverflow:[getComputedStyle(n.parentElement).overflowX,getComputedStyle(n.parentElement).overflowY],listStyle:n.parentElement.getAttribute('style')};});
    if(evidence){writeFileSync(path.join(evidence,`queue-short-${platform}-${nativeDock?'native':'web'}.json`),JSON.stringify(short,null,2));await page.screenshot({path:path.join(evidence,`queue-short-${platform}-${nativeDock?'native':'web'}.png`)});}
    assert.ok(short.row.top>=short.port.top-.5&&short.row.bottom<=Math.min(short.port.bottom,short.dock.top)+.5,'short and enlarged text still reaches the complete final song: '+JSON.stringify(short));
    assert.equal(short.outerScroll,0,'short-screen scrolling stays inside the queue');
    if(nativeDock)await page.evaluate(()=>{dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}}));dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}}));});
    else {await go(page,'my');await go(page,'queue');}
    assert.equal(await page.locator('#playlist .song-item').last().evaluate(n=>{const r=n.getBoundingClientRect(),stage=n.closest('.list-stage').getBoundingClientRect();return r.top>=stage.top-.5&&r.bottom<=stage.bottom+.5;}),true,'the short-screen queue restores its scroll position after navigation');
    await page.evaluate(()=>{document.documentElement.style.fontSize='16px';setLanguage('zh');});
    await page.setViewportSize({width:393,height:852});
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))));
    assert.equal(await page.locator('#queue-current').evaluate(n=>{const r=n.getBoundingClientRect(),stage=n.closest('.list-stage').getBoundingClientRect();return r.top>=stage.top-.5&&r.bottom<=stage.bottom+.5;}),true,'a taller screen restores the stationary natural-height current card');
    await page.evaluate(()=>{state.data.history=Array.from({length:12},(_,i)=>({display_title:`历史歌曲 ${i}`,requested_at:1700000000+i,request_count:1,requester_name:'Fixture singer',original_url:`https://www.bilibili.com/video/BV17x411w7KC?p=${i+1}`}));renderHistory(state.data.history);});
    await page.locator('[data-android-workspace="history"]').click();
    await atRest(page);
    await page.locator('#history-list').evaluate(n=>{n.scrollTop=n.scrollHeight;});
    assert.equal(await page.locator('#history-list').evaluate(n=>{const r=n.getBoundingClientRect(),last=n.lastElementChild.getBoundingClientRect(),dock=document.getElementById('android-host-dock').getBoundingClientRect();return Math.abs(r.left)<1&&Math.abs(r.right-innerWidth)<1&&last.top>=r.top-.5&&last.bottom<=Math.min(r.bottom,dock.top)+.5;}),true,'History shares the outer scrollbar and fully reachable last row');
    const dockBoundary=nativeDock?'bottom':'top';
    assert.ok(await page.locator('#history-list').evaluate((n,boundary)=>{
      const dock=document.getElementById('android-host-dock').getBoundingClientRect();
      return Math.abs(n.getBoundingClientRect().bottom-dock[boundary])<=1;
    },dockBoundary),`History reaches the dock ${dockBoundary}`);
    assert.equal(await page.evaluate(()=>queueCapacityMedia.session===state.hostPlaybackSession&&queueCapacityMedia.video===state.hostPlaybackSession.video&&queueCapacityMedia.audio===state.hostPlaybackSession.audio),true,'capacity changes retain live media ownership');
  });

for(const [platform,nativeDock] of [['android',false],['ios',false],['ios',true]])test(
  `${platform} ${nativeDock?'native':'web'} Settings moves its header with the page and cancels cleanly [IOS-09-03]`,
  {skip:unavailable,timeout:90000},async t=>{
    const {page}=await open(t,platform,{media:true,nativeDock});
    const moving='#android-my-page,#host-workspace-region,.mobile-navigation-header,.mobile-navigation-shade';
    const settle=()=>page.evaluate(selector=>Promise.allSettled([...document.querySelectorAll(selector)].flatMap(n=>n.getAnimations().map(a=>a.finished))),moving);
    const finish=()=>page.evaluate(async()=>{const motion=window.headerMotion||[];motion.forEach(a=>a.finish());await Promise.allSettled(motion.map(a=>a.finished));await new Promise(requestAnimationFrame);});
    const clickAndPause=selector=>page.evaluate(({selector,moving})=>{
      document.querySelector(selector).click();
      window.headerMotion=[...document.querySelectorAll(moving)].flatMap(n=>n.getAnimations());
      headerMotion.forEach(a=>{a.pause();a.currentTime=100;});
    },{selector,moving});
    const sample=()=>page.evaluate(()=>{
      const rect=id=>{const n=document.getElementById(id),r=n.getBoundingClientRect();return {x:r.x,contentX:r.x+parseFloat(getComputedStyle(n).paddingLeft),y:r.y,width:r.width,height:r.height,visible:r.height>0&&getComputedStyle(n).visibility!=='hidden'&&!n.closest('[hidden]')};};
      return {my:rect('android-my-page'),settings:rect('host-workspace-region'),title:rect('android-my-title'),back:rect('android-settings-back'),dock:rect('android-host-dock')};
    });
    // Preserve nonzero scroll restoration with resident runtime and device controls.
    await page.setViewportSize({width:393,height:520});
    await page.waitForFunction(()=>state.hostPlaybackSession?.readyCommitted);
    await page.evaluate(async()=>{
      fetchState=async()=>{};state.eventSource?.close();await document.fonts.ready;
      const session=state.hostPlaybackSession;setSplitPlaybackIntent(session.video,session.audio,true);
      window.headerMedia={session,nodes:[session.video,session.audio],parents:[session.video.parentElement,session.audio.parentElement],time:session.video.currentTime};
    });
    await page.waitForFunction(()=>headerMedia.nodes.every(n=>!n.paused));
    if(nativeDock)await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}})));
    else await go(page,'my');
    await page.locator('#android-my-scroll').evaluate(n=>{n.scrollTop=120;});
    // Record the real offset after making the Settings entry fully tappable.
    await page.locator('#android-open-settings').scrollIntoViewIfNeeded();
    const scroll=await page.locator('#android-my-scroll').evaluate(n=>n.scrollTop);
    assert.ok(scroll>0,'the scroll restoration case must start at a nonzero offset');
    const my=await sample();
    await page.emulateMedia({reducedMotion:'reduce'});await page.locator('#android-open-settings').click();
    const settings=await sample();
    await page.locator('#android-settings-back').click();await page.emulateMedia({reducedMotion:'no-preference'});
    const check=(value)=>{
      assert.equal(value.title.visible,true,'the original My title remains visible during the transition');
      assert.equal(value.back.visible,true,'the original Back control remains visible during the transition');
      assert.ok(Math.abs((value.title.x-my.title.x)-(value.my.contentX-my.my.contentX))<1,'My title and content have the same translation inside the viewport frame: '+JSON.stringify(value));
      assert.ok(Math.abs((value.back.x-settings.back.x)-(value.settings.contentX-settings.settings.contentX))<1,'Settings Back and content have the same translation inside the viewport frame: '+JSON.stringify(value));
      assert.ok(Math.abs(value.title.y-my.title.y)<1&&Math.abs(value.back.y-settings.back.y)<1,'navigation retains the header vertical axes');
      assert.deepEqual(value.dock,my.dock,'the global dock never moves');
    };
    // Settings lies above My in both directions: it comes from the right and leaves
    // to the right, and My follows on the left up to its edge.
    const edge=()=>page.evaluate(()=>{const my=document.getElementById('android-my-page'),r=my.getBoundingClientRect(),shade=document.querySelector('.mobile-navigation-shade');
      const cut=parseFloat(/^inset\([^ ]+ ([\d.]+)%/.exec(getComputedStyle(my).clipPath)?.[1]??'0');
      return {my:r.left,cut:r.right-r.width*cut/100,settings:document.getElementById('host-workspace-region').getBoundingClientRect().left,shade:shade?shade.getBoundingClientRect().right:null};});
    const layered=value=>{
      assert.ok(value.settings>1&&value.settings<393&&value.my<-1&&value.my>-393*.31,JSON.stringify(value));
      assert.ok(Math.abs(value.cut-value.settings)<1.5,'My ends where Settings begins: '+JSON.stringify(value));
      if(platform==='ios')assert.ok(Math.abs(value.shade-value.settings)<1.5,'the shade covers My only: '+JSON.stringify(value));
      else assert.equal(value.shade,null);
    };
    const evidence=process.env.BILIKARA_NAVIGATION_EVIDENCE,samples=[];
    await page.locator('#android-open-settings').focus();
    await clickAndPause('#android-open-settings');const forward=await sample();samples.push({phase:'forward',...forward});
    if(evidence){mkdirSync(evidence,{recursive:true});writeFileSync(path.join(evidence,`header-${platform}-${nativeDock?'native':'web'}.json`),JSON.stringify({scroll,my,settings,samples},null,2));await page.screenshot({path:path.join(evidence,`forward-${platform}-${nativeDock?'native':'web'}.png`)});}
    check(forward);layered(await edge());await finish();
    assert.equal(await page.locator('#android-settings-back').evaluate(n=>n===document.activeElement),true,'opening Settings transfers focus to Back');
    await clickAndPause('#android-settings-back');const backward=await sample();samples.push({phase:'backward',...backward});check(backward);layered(await edge());await finish();
    assert.equal(await page.locator('.mobile-navigation-shade').count(),0);
    assert.equal(await page.locator('#android-open-settings').evaluate(n=>n===document.activeElement),true,'Back returns focus to the Settings entry');
    assert.equal(await page.locator('#android-my-scroll').evaluate(n=>n.scrollTop),scroll);
    if(platform==='ios'){
      await page.locator('#android-open-settings').click();await settle();
      await page.locator('#android-settings-back').focus();
      const native=(phase,progress)=>page.evaluate(({phase,progress})=>{document.documentElement.dataset.iosNativeBack='true';dispatchEvent(new CustomEvent('bilikara:ios-back',{detail:{phase,progress,velocity:0}}));},{phase,progress});
      const length=await page.evaluate(()=>history.length);
      await native('began',0);await native('changed',.4);
      const held=await sample();samples.push({phase:'interactive',...held});check(held);layered(await edge());
      if(evidence)await page.screenshot({path:path.join(evidence,`interactive-${platform}-${nativeDock?'native':'web'}.png`)});
      // Only the color changes between captures, keeping fractional-position
      // text rasterization stable while proving the covered header is clipped.
      await page.locator('.mobile-navigation-header[data-page="my"]').evaluate(n=>{
        const probe=document.createElement('div');probe.id='header-clip-probe';probe.setAttribute('aria-hidden','true');
        probe.style.cssText='position:absolute;inset:0;background:#ff00ff;z-index:2147483647;pointer-events:none;will-change:transform';n.append(probe);
      });
      try{
        const clip=await page.evaluate(()=>{
          const my=document.querySelector('.mobile-navigation-header[data-page="my"]').getBoundingClientRect();
          const settings=document.getElementById('host-workspace-region').getBoundingClientRect(),bar=document.querySelector('.topbar').getBoundingClientRect();
          const x=Math.ceil(settings.left)+1,y=Math.ceil(bar.top)+1;
          return {x,y,width:Math.floor(Math.min(my.right,innerWidth)-x)-1,height:Math.floor(bar.height)-2};
        });
        assert.ok(clip.width>40&&clip.height>40);
        const before=await page.screenshot({clip});
        await page.locator('#header-clip-probe').evaluate(n=>{n.style.backgroundColor='#00ff00';});
        const after=await page.screenshot({clip});
        assert.equal(Buffer.compare(before,after),0,'the transparent Settings header must not show its covered My header');
        if(evidence){writeFileSync(path.join(evidence,`header-overlap-${nativeDock?'native':'web'}.png`),before);writeFileSync(path.join(evidence,`header-overlap-sentinel-${nativeDock?'native':'web'}.png`),after);}
      }finally{await page.locator('#header-clip-probe').evaluate(n=>n.remove());}
      await native('cancelled',.4);await settle();
      assert.equal(await page.locator('#android-settings-back').evaluate(n=>n===document.activeElement),true,'cancelled edge Back restores focus');
      assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),true);
      // The page goes on at the speed of the finger: the faster, the sooner it is there.
      const releases=await page.evaluate(async()=>{
        const send=(phase,progress,velocity=0)=>{document.documentElement.dataset.iosNativeBack='true';dispatchEvent(new CustomEvent('bilikara:ios-back',{detail:{phase,progress,velocity}}));};
        const motion=()=>document.getElementById('host-workspace-region').getAnimations().map(a=>a.effect.getTiming().duration);
        const seen=[];
        for(const velocity of [0,-700,-4000]){send('began',0);send('changed',.2);send('ended',.2,velocity);seen.push(...motion());
          await Promise.allSettled(document.getElementById('host-workspace-region').getAnimations().map(a=>a.finished));await new Promise(requestAnimationFrame);}
        return seen;
      });
      assert.equal(releases.length,3,JSON.stringify(releases));
      assert.ok(releases[0]>190&&releases[0]<210&&releases[1]>250&&releases[1]<256&&releases[2]===180,JSON.stringify(releases));
      assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),true);
      await native('began',0);await native('changed',.6);await native('ended',.6);await settle();
      assert.equal(await page.evaluate(()=>history.state.hostLayout.settings),false);assert.equal(await page.evaluate(()=>history.length),length);
    }
    await page.evaluate(()=>{
      for(let i=0;i<3;i++){document.getElementById('android-open-settings').click();document.getElementById('android-settings-back').click();}
    });await settle();
    assert.equal(await page.locator('.mobile-navigation-header,.mobile-navigation-shade').count(),0,'rapid reversals retire all temporary header nodes');
    assert.equal(await page.locator('#android-page-heading').evaluate(n=>n.contains(document.getElementById('android-my-title'))),true);
    await page.locator('#android-open-settings').click();await settle();await page.evaluate(()=>history.back());
    await page.waitForFunction(()=>history.state.hostLayout.settings===false);await settle();
    assert.equal(await page.locator('#android-my-page').isVisible(),true);
    assert.equal(await page.locator('#android-my-scroll').evaluate(n=>n.scrollTop),scroll);
    await page.locator('#android-open-settings').focus();
    await clickAndPause('#android-open-settings');
    await page.evaluate(()=>{window.headerResizeObserved=false;addEventListener('resize',()=>{window.headerResizeObserved=true;},{once:true});});
    await page.setViewportSize({width:390,height:800});await page.waitForFunction(()=>window.headerResizeObserved);
    assert.equal(await page.locator('.mobile-navigation-header,.mobile-navigation-shade').count(),0,'resize retires interrupted header layers');
    assert.equal(await page.locator('#android-settings-back').isVisible(),true);
    assert.equal(await page.locator('#android-settings-back').evaluate(n=>n===document.activeElement),true,'resize finishing Settings entry preserves destination focus');
    await page.locator('#android-settings-back').click();await settle();
    await clickAndPause('#android-open-settings');
    if(nativeDock)await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:1}})));
    else await go(page,'queue');
    assert.equal(await page.locator('.mobile-navigation-header').count(),0,'primary navigation retires interrupted header layers');
    assert.equal(await page.locator('#android-page-heading #workspace-queue-heading').isVisible(),true);
    if(nativeDock)await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}})));
    else await go(page,'my');
    for(const [width,height,language] of [[320,568,'en'],[430,932,'ja']]){
      await page.setViewportSize({width,height});await page.evaluate(language=>setLanguage(language),language);
      await page.emulateMedia({reducedMotion:'reduce'});await page.locator('#android-open-settings').click();
      assert.equal(await page.locator('.mobile-navigation-header').count(),0,'reduced-motion routes commit without temporary layers');
      await page.locator('#android-settings-back').click();
    }
    assert.equal(await page.evaluate(()=>headerMedia.session===state.hostPlaybackSession&&headerMedia.nodes.every((n,i)=>n.isConnected&&n.parentElement===headerMedia.parents[i])),true,'navigation never reparents or recreates media');
    assert.equal(await page.evaluate(()=>headerMedia.nodes.every(n=>!n.paused)&&headerMedia.session.video.currentTime>headerMedia.time),true,'media continues playing throughout navigation');
    assert.equal(await page.locator('#host-workspace-region,#android-my-page').evaluateAll(nodes=>nodes.every(n=>!n.style.transform&&!n.style.clipPath&&!n.style.position)),true,'finished navigation releases temporary body styles');
    if(evidence)writeFileSync(path.join(evidence,`header-${platform}-${nativeDock?'native':'web'}.json`),JSON.stringify({scroll,my,settings,samples},null,2));
  });

for(const client of ['android','ios','remote'])test(`${client} Quick Request retains field focus and viewport geometry in the real Host [IOS-09-09]`,
  {skip:unavailable,timeout:90000},async t=>{
    let {page,host}=await open(t,client==='remote'?'android':client,{keyboard:client==='ios'});
    const errors=[],advisories=[],samples=[];
    if(client==='remote'){
      const context=await page.context().browser().newContext({viewport:{width:393,height:852},hasTouch:true});
      await context.route('**/*',route=>new URL(route.request().url()).origin===host.base?route.continue():route.abort());
      await context.addInitScript(()=>{
        window.focusConnectionAttempts=[];
        const original=window.fetch;
        window.fetch=function(resource,options){
          if(resource==='/api/remote/connection-diagnostic'){
            const record={event:JSON.parse(options.body).event,registered:state.remoteIdentity?.registered===true};
            window.focusConnectionAttempts.push(record);
            return original.apply(this,arguments).then(response=>{record.status=response.status;return response;});
          }
          return original.apply(this,arguments);
        };
      });
      const previous=page;page=await context.newPage();await previous.close();
      page.on('pageerror',error=>errors.push(error.message));
      page.on('response',response=>{const url=new URL(response.url());if(url.origin===host.base&&response.status()>=400)errors.push(`${url.pathname}: ${response.status()}`);});
      page.on('console',message=>{
        // WebKit ignores this existing Chromium viewport hint. Keep the exact
        // advisory in evidence; other console errors/warnings still fail.
        if(page.context().browser().browserType().name()==='webkit'&&['error','warning'].includes(message.type())&&message.text()==='Viewport argument key "interactive-widget" not recognized and ignored.')advisories.push({level:message.type(),message:message.text()});
        else if(['error','warning'].includes(message.type())&&!/^Failed to load resource:/.test(message.text()))errors.push(message.text());
      });
      await page.goto(host.base+'/remote');await page.locator('#remote-identity-input').fill('Focus tester');
      await page.locator('#remote-identity-submit').click();await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
      assert.equal(await page.title(),'bilikara remote');
    }else await go(page,'request');
    const expectedPath=client==='remote'?'/remote':'/';assert.equal(new URL(page.url()).pathname,expectedPath);
    assert.equal(await page.locator('vite-error-overlay,nextjs-portal,webpack-dev-server-client-overlay').count(),0);
    const field=page.locator('#url-input'),heading=page.locator(client==='remote'?'.remote-header':'.topbar');
    await field.fill('Unsubmitted focus draft');await field.evaluate(n=>{window.originalFocusField=n;});
    const settle=()=>page.evaluate(async()=>{await document.fonts.ready;await Promise.allSettled(document.getElementById('url-input').getAnimations().map(a=>a.finished));await new Promise(requestAnimationFrame);});
    const geometry=()=>page.evaluate(()=>{
      const rect=n=>n?.getBoundingClientRect().toJSON(),root=document.documentElement,style=getComputedStyle(root),vv=visualViewport;
      return {field:rect(document.getElementById('url-input')),header:rect(document.querySelector('.topbar,.remote-header')),rootScroll:[scrollX,scrollY],layout:[innerWidth,innerHeight,root.clientHeight],visual:vv?{top:vv.offsetTop,height:vv.height,scale:vv.scale}:null,ime:style.getPropertyValue('--mobile-ime-height'),safeTop:style.getPropertyValue('--ios-safe-top'),safeBottom:style.getPropertyValue('--ios-safe-bottom'),dock:rect(document.getElementById('android-host-dock'))};
    });
    for(const [width,height,language] of [[320,568,'zh'],[375,667,'en'],[393,852,'ja'],[430,932,'zh']]){
      await page.setViewportSize({width,height});
      for(const theme of ['light','dark','blue']){
        await page.evaluate(({language,theme})=>{setLanguage(language);applyTheme(theme);},{language,theme});await settle();
        // Scrolling the Remote document into view is an explicit test setup;
        // focus itself must preserve that viewport and the live input node.
        await field.scrollIntoViewIfNeeded();await field.evaluate(n=>n.blur());await settle();
        const before=await geometry(),header=await heading.boundingBox();
        await field.evaluate(n=>n.focus({preventScroll:true}));await settle();
        await assertFocusBoundary(field);
        assert.deepEqual(await heading.boundingBox(),header,'focusing a visible field does not move the header');
        assert.deepEqual((await geometry()).field,before.field,'focus does not change field dimensions or position');
        assert.equal(await field.inputValue(),'Unsubmitted focus draft');
        if(client==='ios'){
          await page.evaluate(()=>{visualViewport.offsetTop=0;visualViewport.height=innerHeight-220;visualViewport.dispatchEvent(new Event('resize'));});
          await page.waitForFunction(()=>BilikaraIOSHost.diagnostics().keyboard_inset===220);await settle();
          const keyboard=await geometry();
          assert.ok(keyboard.field.bottom+4<=keyboard.visual.height,'this case starts with a genuinely visible top field');
          assert.deepEqual(keyboard.field,before.field,'the visible top field is not scrolled for IME padding');
          assert.deepEqual(keyboard.header,before.header);assert.deepEqual(keyboard.rootScroll,before.rootScroll);
          await page.evaluate(()=>{visualViewport.offsetTop=24;visualViewport.height=innerHeight-244;visualViewport.dispatchEvent(new Event('scroll'));});await settle();
          const panned=await geometry();assert.deepEqual(panned.field,before.field,'native visual-viewport pan is not applied twice');
          samples.push({width,height,language,theme,before,keyboard,panned});
          await go(page,'queue');await page.waitForFunction(()=>BilikaraIOSHost.diagnostics().keyboard_inset===0);
          await page.evaluate(()=>{visualViewport.offsetTop=0;visualViewport.height=innerHeight;visualViewport.dispatchEvent(new Event('resize'));});await go(page,'request');
        }else samples.push({width,height,language,theme,before,after:await geometry()});
        assert.equal(await field.evaluate(n=>n===window.originalFocusField),true,'theme, language and navigation retain the mounted field');
      }
    }
    await host.api('/api/session-users/add',{name:'Focus refresh'});await page.evaluate(()=>fetchState());
    assert.equal(await field.evaluate(n=>n===window.originalFocusField&&n.value==='Unsubmitted focus draft'),true,'real state refresh preserves input identity and draft');
    const connectionAttempts=client==='remote'?await page.evaluate(()=>window.focusConnectionAttempts):[];
    const evidence=process.env.BILIKARA_FOCUS_EVIDENCE;
    if(evidence){mkdirSync(evidence,{recursive:true});await field.evaluate(n=>n.focus({preventScroll:true}));await settle();await page.screenshot({path:path.join(evidence,`app-${client}.png`)});writeFileSync(path.join(evidence,`app-${client}.json`),JSON.stringify({client,samples,errors,advisories,connectionAttempts,fixture:'Real isolated Rust Host; iOS VisualViewport is synthetic, not device IME evidence'},null,2));}
    assert.deepEqual(errors,[],JSON.stringify(connectionAttempts));
    if(client==='remote'){
      assert.ok(connectionAttempts.some(attempt=>attempt.event==='connected'&&attempt.status===200),'registered Remote still publishes connection diagnostics');
      assert.ok(connectionAttempts.every(attempt=>attempt.registered&&attempt.status===200),'only registered requests reach the authenticated diagnostic endpoint');
    }
  });

test('Host song detail uses one backdrop blur and keeps the duration readable', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await go(page, 'request');
  await page.evaluate(() => searchDetailController.open({url: 'https://www.bilibili.com/video/BV17x411w7KC', title: 'Rehearsal', duration: 125}));
  const chip = page.locator('.song-detail-duration:visible');
  assert.equal(await chip.innerText(), '2:05');
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const filters = await chip.evaluate(n => [n.closest('.song-detail-card'), n].map(el => getComputedStyle(el).backdropFilter));

    assert.match(filters[0], /blur\(/);
    assert.equal(filters[1], 'none');
    assert.ok(await labelContrast(chip, 4) >= 4.5);
  }
});

test('phone Host English source UID rows retain the input and all 44px controls', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await go(page, 'request');
  await page.locator('[data-request-view="sources"]').click();
  await page.evaluate(() => setLanguage('en'));
  for (const width of [360, 393]) {
    await page.setViewportSize({width, height: width === 360 ? 740 : 844});
    for (const mode of ['uids', 'favorites']) {
      await page.locator('[data-sources-mode="' + mode + '"]').click();
      await atRest(page);
      const form = page.locator('.source-uid-form:visible').first();
      const [input, ...buttons] = await form.locator('input,button').evaluateAll(nodes => nodes.map(n => {
        const r = n.getBoundingClientRect();
        return {width:r.width, height:r.height, top:r.top, right:r.right, font:getComputedStyle(n).fontSize};
      }));

      assert.ok(input.width >= 128, mode + ' UID input width ' + input.width);
      assert.ok(buttons.every(b => Math.abs(b.top - input.top) < 1 && Math.abs(b.height - 44) < 0.01 && b.right <= width && b.font === '16px'));
    }
  }
});

test('Host roster checkbox names follow language without losing selection or focus', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await go(page, 'users');
  await page.locator('#session-user-stage [data-mode="select"]').click();
  const checkbox = page.locator('#session-user-list input[type="checkbox"]').first();
  await checkbox.check();
  await checkbox.focus();
  for (const lang of ['ja', 'en', 'zh']) {
    await page.evaluate(lang => setLanguage(lang), lang);
    const expected = await checkbox.evaluate(n => t('session.selectUser', {name:n.closest('[data-name]').dataset.name}));

    assert.equal(await checkbox.getAttribute('aria-label'), expected);
    assert.ok(await checkbox.isChecked());
    assert.ok(await checkbox.evaluate(n => n === document.activeElement));
  }
});

test('phone Host request tab labels fit or reveal a scrolling cue at the clipped edge', {skip: unavailable}, async t => {
  const {page}=await open(t,'android');
  await go(page,'request');
  const cuts = new Set();
  for (const width of [320,360,393]) {
    await page.setViewportSize({width,height:width === 393 ? 844 : 740});
    for (const lang of ['en','ja']) {
      await page.evaluate(lang=>setLanguage(lang),lang);
      for (const mode of ['primary','search']) {
        if (mode==='search') await page.locator('[data-request-view="search"]:visible').click();
        const strip=page.locator('#android-request-tabs [role="tablist"]:visible');
        for (const end of [false,true]) {
          await strip.evaluate((n,end)=>{n.scrollLeft=end ? n.scrollWidth : 0;},end);
          await atRest(page);
          const edges=await strip.evaluate((n,end)=>{
            const tabs=[...n.querySelectorAll('button')].filter(b=>b.getClientRects().length);
            const tab=end ? tabs.at(-1) : tabs[0], range=document.createRange();
            range.selectNodeContents(tab);
            const rect=n.getBoundingClientRect(),ink=range.getBoundingClientRect(),style=getComputedStyle(n);
            return {before:rect.left-tabs[0].getBoundingClientRect().left,after:tabs.at(-1).getBoundingClientRect().right-rect.right,mask:style.maskImage,
              start:parseFloat(style.getPropertyValue('--tab-fade-start'))||0,end:parseFloat(style.getPropertyValue('--tab-fade-end'))||0,
              fits:ink.left>=rect.left-1 && ink.right<=rect.right+1,hit:tab.contains(document.elementFromPoint(ink.x+ink.width/2,ink.y+ink.height/2)),
              font:getComputedStyle(tab).fontSize,height:tab.getBoundingClientRect().height};
          },end);

          assert.ok(edges.fits && edges.hit && edges.height>=44 && edges.font==='16px', JSON.stringify(edges));
          // The row fades where it cuts a tab, and nowhere else once the tabs have slid in.
          const cut=[edges.before>1,edges.after>1], at=[width,lang,mode,end,JSON.stringify(edges)].join(' ');
          assert.deepEqual([edges.start>0,edges.end>0],cut,at);
          assert.equal(cut[end ? 1 : 0],false,at);
          assert.equal(edges.mask!=='none',cut.includes(true),at);
          cuts.add(cut.join());
        }
      }
      await page.locator('[data-request-back]:visible').click();
    }
  }
  assert.deepEqual([...cuts].sort(),['false,false','false,true','true,false']);
});

test('English phone current requester remains legible beside reachable queue actions', {skip:unavailable}, async t => {
  const {page} = await open(t,'android',{media:true});
  await page.evaluate(()=>setLanguage('en'));
  for (const form of ['badge','text']) {
    await go(page,'my');
    await page.locator('#android-open-settings').click();
    await page.locator('#requester-display-style').selectOption(form);
    await go(page,'queue');
    for (const width of [360,393]) {
      await page.setViewportSize({width,height:width===360?740:844});
      const badge=page.locator('#queue-current-requester');
      assert.equal(await badge.isVisible(),true);
      assert.equal(await badge.locator('.requester-name').innerText(),'Alice');
      const geometry=await badge.evaluate((n,form)=>{
        const rect=n.getBoundingClientRect(),range=document.createRange();
        // Badge context stays accessible through visually hidden spans. It is
        // not painted text and must not enlarge the measured visible label.
        // Text mode paints that context, so retain the complete-label check.
        range.selectNodeContents(form==='badge'?n.querySelector('.requester-name'):n);
        const text=range.getBoundingClientRect(), actions=document.querySelector('.queue-current-actions').getBoundingClientRect();
        return {form,visible:text.width>0 && text.height>0 && text.left>=rect.left-1 && text.right<=rect.right+1 && text.top>=rect.top-1 && text.bottom<=rect.bottom+1,overlap:Math.min(rect.right,actions.right)>Math.max(rect.left,actions.left) && Math.min(rect.bottom,actions.bottom)>Math.max(rect.top,actions.top)};
      },form);

      assert.ok(geometry.visible && !geometry.overlap,JSON.stringify(geometry));
      const row=await page.locator('#queue-current').evaluate(n=>['.queue-current-requester','.queue-current-actions'].map(name=>{const r=n.querySelector(name).getBoundingClientRect();return (r.top+r.bottom)/2;}));
      assert.ok(Math.abs(row[0]-row[1])<=2,`one row at ${width}px: ${row}`);
      for(const action of await page.locator('.queue-current-actions button:visible').all()) {
        assert.ok(await action.evaluate(n=>{const r=n.getBoundingClientRect();return n.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));}));
      }
    }
  }
});

test('Android keeps a focused workspace visible when a tablet becomes a phone', {skip: unavailable}, async t => {
  const {page}=await open(t,'android');
  await page.setViewportSize({width:1180,height:820});
  await page.waitForFunction(()=>document.documentElement.dataset.hostLayout==='landscape');
  await page.locator('[data-request-view="quick"]').click();
  const field=page.locator('#url-input');
  await field.fill('Rehearsal / 下書き');
  await field.evaluate(n=>n.setSelectionRange(2,7));
  const length=await page.evaluate(()=>history.length);
  await page.setViewportSize({width:360,height:740});
  await page.waitForFunction(()=>document.documentElement.dataset.hostLayout==='portrait');
  const observed=await field.evaluate(n=>({visible:n.checkVisibility() && n.getBoundingClientRect().width>0,
    focused:n===document.activeElement, text:n.value, selection:[n.selectionStart,n.selectionEnd],
    page:document.querySelector('#android-host-dock [aria-current="page"]')?.dataset.androidPage}));

  assert.deepEqual(observed,{visible:true,focused:true,text:'Rehearsal / 下書き',selection:[2,7],page:'request'});
  assert.equal(await page.evaluate(()=>history.length),length);
  await go(page,'playback');
  await page.setViewportSize({width:1180,height:820});
  await page.waitForFunction(()=>document.documentElement.dataset.hostLayout==='landscape');
  await page.evaluate(()=>document.activeElement?.blur());
  await page.setViewportSize({width:393,height:844});
  await page.waitForFunction(()=>document.documentElement.dataset.hostLayout==='portrait');
  assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'),'playback');
});

test('Host song detail opens at full size on the first reduced-motion frame', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await go(page, 'request');
  await page.locator('[data-request-view="search"]').click();
  await page.route('**/api/catalog/search?**', route => route.fulfill({json: {ok: true, data: {
    items: [{bvid: 'BV17x411w7KC', title: 'Rehearsal', url: 'https://www.bilibili.com/video/BV17x411w7KC'}],
    matched_count: 1, next_offset: 1, has_more: false,
  }}}));
  const form = page.locator('#shared-search-form');
  await form.locator('input').fill('Rehearsal');
  await form.locator('[type=submit]').click();
  const cover = page.locator('#shared-search-results .search-result-cover').first();
  const card = page.locator('.song-detail-view:visible .song-detail-card');
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({reducedMotion});
    const first = await cover.evaluate(button => {
      button.click();
      const node = Array.from(document.querySelectorAll('.song-detail-card')).find(card => card.getClientRects().length);
      const style = getComputedStyle(node);
      return {opacity: Number(style.opacity), width: node.getBoundingClientRect().width, layout: node.offsetWidth,
        animations: node.getAnimations().map(animation => animation.effect.getTiming().duration)};
    });

    if (reducedMotion === 'reduce') {
      assert.equal(first.opacity, 1);
      assert.ok(Math.abs(first.width - first.layout) < 1, JSON.stringify(first));
    } else {
      assert.ok(first.animations.some(ms => ms > 1), JSON.stringify(first));
    }
    await card.locator('.song-detail-close').click();
    await card.waitFor({state: 'hidden'});
  }
});

test('Host selection cards open at their final scale with reduced motion', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await openCastMenu(page);
  const dialog = page.locator('#cast-modal');
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({reducedMotion});
    const first = await page.locator('#cast-open').evaluate(button => {
      button.click();
      const modal = document.getElementById('cast-modal'), card = modal.querySelector('.selection-modal-card');
      const width = card.getBoundingClientRect().width;
      return {opacity: Number(getComputedStyle(modal).opacity), width, layout: card.offsetWidth,
        transforms: card.getAnimations().filter(animation => animation.transitionProperty === 'transform')
          .map(animation => animation.effect.getTiming().duration)};
    });

    if (reducedMotion === 'reduce') {
      assert.equal(first.opacity, 1);
      assert.ok(Math.abs(first.width - first.layout) < 1, JSON.stringify(first));
    } else {
      assert.ok(first.transforms.some(ms => ms > 1), JSON.stringify(first));
    }
    await dialog.locator('#cast-close').click();
    await dialog.waitFor({state: 'hidden'});
  }
});

test('Android cast dialog and phone access menu make room for the keyboard', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android');
  await openCastMenu(page);
  await page.locator('#cast-open').click();
  await page.locator('#cast-modal').waitFor({state: 'visible'});
  // The shell reports the covered height in physical pixels (HostWindowInsets.kt).
  const keyboard = height => page.evaluate(height => {
    dispatchEvent(new CustomEvent('bilikara:ime', {detail: {bottom: height * devicePixelRatio}}));
    const pixels = (selector, property) => parseFloat(getComputedStyle(document.querySelector(selector))[property]);
    return {dialog: pixels('#cast-modal', 'paddingBottom'), menu: pixels('.topbar .remote-mini-popover-card', 'maxHeight')};
  }, height);
  const closed = await keyboard(0), typing = await keyboard(300);
  assert.ok(closed.dialog < 300 && Math.abs(typing.dialog - 312) < 1, JSON.stringify({closed, typing}));
  assert.ok(Math.abs((closed.menu - typing.menu) - (typing.dialog - closed.dialog)) < 1, JSON.stringify({closed, typing}));
  await page.waitForFunction(() => document.querySelector('#cast-modal .cast-card').getBoundingClientRect().bottom <= innerHeight - 300);
  assert.deepEqual(await keyboard(0), closed);
});

for (const platform of ['android', 'ios']) test(`${platform} settings keep one distance between a line and the switch or pill beside it`, {skip: unavailable}, async t => {
  const {page} = await open(t, platform);
  await page.evaluate(() => document.querySelector('[data-android-page="my"]').click());
  await page.locator('#android-open-settings').click();
  await atRest(page);
  const rows = await page.evaluate(() => {
    fetchState = async () => {}; state.eventSource?.close();
    for (const id of ['cast-preferences', 'cast-dim-settings', 'cast-download-pacing-settings', 'ear-monitor-host-settings', 'background-playback-settings', 'network-diagnostics-row']) document.getElementById(id).hidden = false;
    const found = [];
    for (const card of document.querySelectorAll('.settings-section-card')) {
      const rows = [...card.children].filter(row => row.getClientRects().length), end = card.closest('.settings-section').getBoundingClientRect().bottom;
      rows.forEach((row, index) => {
        const controls = [...row.querySelectorAll('.cache-preview-switch, .settings-tool-button, .cache-update-button, .cache-data-reset-button, .cache-retry-current-button, .settings-requester-group .runtime-settings-select-shell')].filter(node => node.getClientRects().length).map(node => node.getBoundingClientRect());
        if (!controls.length) return;
        // A long name pushes its buttons below it; then the name is what is near the line.
        const name = row.querySelector('.cache-panel-label')?.getBoundingClientRect();
        if (name && name.bottom <= Math.min(...controls.map(box => box.top))) controls.length = 0;
        if (!controls.length) return;
        const next = rows[index + 1], lined = node => parseFloat(getComputedStyle(node).borderTopWidth) > 0;
        if (lined(row)) found.push([row.id || row.className, 'above', Math.min(...controls.map(box => box.top)) - row.getBoundingClientRect().top - 1]);
        if (!next || lined(next)) found.push([row.id || row.className, 'below', (next ? next.getBoundingClientRect().top : end - 1) - Math.max(...controls.map(box => box.bottom))]);
      });
    }
    return found;
  });
  assert.ok(rows.length >= 11, JSON.stringify(rows));
  assert.deepEqual(rows.filter(([, , distance]) => distance < 12.5 || distance > 15.5), []);
});

// The ring of a focused field is drawn 3px outside it, and a field here ends
// where its page ends: every part around it that clips has to leave that room.
for (const platform of ['android', 'ios']) test(`${platform} fields show the whole ring around them`, {skip: unavailable, timeout: 90000}, async t => {
  const {page} = await open(t, platform);
  const press = selector => page.evaluate(selector => [...document.querySelectorAll(selector)].find(n => n.getClientRects().length).click(), selector);
  const cutOff = () => page.evaluate(() => {
    const ring = 3, cut = [], seen = [];
    for (const field of document.querySelectorAll('input:not([type=checkbox]):not([type=radio]):not([type=range]):not([type=file]), select')) {
      if (field.disabled || !field.getClientRects().length || getComputedStyle(field).visibility === 'hidden' || field.closest('[inert]')) continue;
      field.focus();
      if (document.activeElement !== field) continue;
      let owner = field;
      while (owner && !/ 0px 0px 0px 3px(?!.*inset)/.test(getComputedStyle(owner).boxShadow)) owner = owner.parentElement;
      if (!owner) { cut.push(`${field.id}: no ring`); continue; }
      seen.push(field.id);
      const box = owner.getBoundingClientRect();
      for (let part = owner.parentElement; part && part !== document.body; part = part.parentElement) {
        const style = getComputedStyle(part), edge = part.getBoundingClientRect(), left = edge.left + part.clientLeft, top = edge.top + part.clientTop;
        const over = [];
        if (style.overflowX !== 'visible') over.push(left - box.left + ring, box.right + ring - left - part.clientWidth);
        if (style.overflowY !== 'visible') over.push(top - box.top + ring, box.bottom + ring - top - part.clientHeight);
        if (Math.max(0, ...over) > .6) cut.push(`${field.id} by ${part.id || part.className}`);
      }
    }
    return {cut, seen};
  });
  const fields = new Set();
  const check = async view => {
    // The page may still slide in; it clips nothing while it does.
    await page.waitForFunction(() => !document.documentElement.dataset.hostSubtabMotion);
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map(a => a.effect.getTiming().iterations === Infinity ? null : a.finished)));
    const {cut, seen} = await cutOff();
    assert.deepEqual(cut, [], view); assert.ok(seen.length, view); seen.forEach(id => fields.add(id));
  };
  await press('[data-android-page="request"]');
  await check('Quick Request');
  for (const [view, mode, name] of [['search', 'search-mode', 'shared'], ['search', 'search-mode', 'local'], ['sources', 'sources-mode', 'uids'], ['sources', 'sources-mode', 'favorites']]) {
    if (!await page.locator(`[data-${mode}="${name}"]`).first().isVisible()) {
      await page.evaluate(() => [...document.querySelectorAll('[data-request-back]')].find(n => n.getClientRects().length)?.click());
      await press(`[data-request-view="${view}"]`);
    }
    await press(`[data-${mode}="${name}"]`);
    await check(name);
  }
  await press('[data-android-page="users"]');
  await check('Session Users');
  await page.evaluate(() => { BilikaraCast.show('devices'); document.getElementById('cast-dlna-entry').open = true; });
  await check('Cast devices');
  for (const id of ['requester-select', 'url-input', 'shared-search-query', 'search-query', 'modal-follow-uid-input', 'modal-favlist-uid-input', 'session-user-input', 'cast-dlna-url'])
    assert.ok(fields.has(id), `${id} was read`);
});

test('iPhone dialogs end between the status bar and the native dock', {skip: unavailable, timeout: 90000}, async t => {
  const {page} = await open(t, 'ios', {nativeDock: true});
  await page.waitForFunction(() => document.documentElement.dataset.iosNativeDock === 'true');
  // A low window, so that every one of them wants more room than there is.
  await page.setViewportSize({width: 375, height: 560});
  const parts = Array.from({length: 14}, (_, i) => ({page: i + 1, part: `Part ${i}`, duration: 40}));
  for (const [name, open, card] of [
    ['test', () => { const dialog = document.getElementById('cast-self-test'); dialog.showModal(); dialog.querySelector('.cast-test-body').append(Object.assign(document.createElement('div'), {style: 'height:900px'})); }, '#cast-self-test'],
    ['account', () => { const dialog = document.getElementById('user-sync-dialog'); dialog.showModal(); dialog.append(Object.assign(document.createElement('div'), {style: 'height:900px'})); }, '#user-sync-dialog'],
    ['parts', parts => openBindingModal({}, {preferred_page: 1, pages: parts}), '#binding-modal .selection-modal-card'],
    ['rating', () => openRatingPrompt({id: 's', play_id: 's', bvid: 'BV1xx411c7mD', title: 'Song', display_title: 'Song', requester_name: 'Singer', owner_name: 'UP', cache_status: 'ready', cache_message: ''}, {manual: true}), '.rating-modal .rating-card'],
  ]) {
    await page.evaluate(open, parts);
    // Linux WebKit has no status bar: the tokens stand in for one of 47px.
    await page.evaluate(() => { const {style} = document.documentElement; style.setProperty('--ios-safe-top', '47px'); style.setProperty('--dialog-top-inset', '47px'); });
    await page.locator(card).waitFor();
    await atRest(page);
    const box = await page.locator(card).boundingBox();
    assert.ok(box.y >= 46.5 && box.y + box.height <= 560 - 83 + .5, `${name}: ${JSON.stringify(box)}`);
    await page.evaluate(() => { document.querySelectorAll('dialog[open]').forEach(n => n.close()); document.querySelector('.rating-modal')?.remove(); document.getElementById('binding-modal').classList.add('hidden'); });
  }
});

test('Rating opens with a visible card and backdrop on the first reduced-motion frame', {skip: unavailable}, async t => {
  const {page} = await open(t, 'android', {media: true});
  await go(page, 'queue');
  const entry = page.locator('#open-rating-button');
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({reducedMotion});
    await entry.focus();
    const first = await entry.evaluate(button => {
      button.click();
      const modal = document.querySelector('.rating-modal:not(.closing)');
      const card = modal.querySelector('.rating-card');
      const backdrop = modal.querySelector('.rating-modal-backdrop');
      return {cardOpacity: Number(getComputedStyle(card).opacity), backdropOpacity: Number(getComputedStyle(backdrop).opacity),
        width: card.getBoundingClientRect().width, layout: card.offsetWidth,
        durations: card.getAnimations().map(a => a.effect.getTiming().duration)};
    });

    if (reducedMotion === 'reduce') {
      assert.equal(first.cardOpacity, 1);
      assert.equal(first.backdropOpacity, 1);
      assert.ok(Math.abs(first.width - first.layout) < 1, JSON.stringify(first));
    } else {
      assert.ok(first.durations.some(ms => ms > 1), JSON.stringify(first));
    }
    const score = page.locator('.rating-modal:not(.closing) [data-rating-score="4"]');
    await score.click();
    assert.equal(await score.getAttribute('aria-pressed'), 'true');
    await page.keyboard.press('Escape');
    await page.locator('.rating-modal:visible').waitFor({state: 'hidden'});
    assert.ok(await entry.evaluate(n => document.activeElement === n));
  }
});

test('Compact Host workspaces own the only blur behind song details', {skip: unavailable}, async t => {
  const {page} = await open(t, 'desktop');
  for (const [width, height, columns] of [[1440, 900, 'two'], [900, 700, 'compact'], [700, 600, 'compact']]) {
    await page.setViewportSize({width, height});
    await page.waitForFunction(expected => document.documentElement.dataset.hostColumns === expected, columns);
    if (!await page.locator('#host-workspace-request').isVisible()) await page.locator('#work-rail-request').click();
    await page.evaluate(() => searchDetailController.open({url: 'https://www.bilibili.com/video/BV17x411w7KC', title: 'Rehearsal', duration: 125}));
    const detail = page.locator('.song-detail-view:visible');
    const chip = detail.locator('.song-detail-duration');
    await chip.waitFor();
    const layers = await chip.evaluate(n => {
      const blurred = [];
      for (let ancestor = n; ancestor; ancestor = ancestor.parentElement) {
        const effect = getComputedStyle(ancestor).backdropFilter;
        if (effect && effect !== 'none') blurred.push([ancestor.className, effect]);
      }
      return blurred;
    });

    assert.deepEqual(layers, [[columns === 'compact' ? 'host-workspace-region' : 'song-detail-card', 'blur(12px)']]);
    if (columns === 'compact') assert.match(await detail.locator('.song-detail-card').evaluate(n => getComputedStyle(n).backgroundColor),
      /^rgb\(/, 'without its own blur the card must not let the list text through');
    const contrast = await labelContrast(chip, 4);
    assert.ok(contrast >= 4.5, `${width}x${height}: ${contrast}`);
    await detail.locator('.song-detail-close').click();
    await detail.waitFor({state: 'hidden'});
  }
});

test('Chromium compatibility styles preserve the shared song detail surface blur', {skip: unavailable}, async t => {
  const {page, host, reloadWithState} = await open(t, 'android', {userAgent: 'Custom OEM WebView'});
  const bootstrap = new URL(host.bootstrapUrl);
  bootstrap.searchParams.set('webviewMode', 'legacy');
  const response = await host.request(bootstrap.href);
  const route = /http-equiv="refresh" content="0;url=([^"]+)"/i.exec(response.body.toString('utf8'))?.[1];
  assert.equal(route, '/#bilikara-legacy');
  await page.goto(new URL(route, host.base).href);
  // Fragment navigation keeps the current document. Reload the Host at the selected entry.
  await reloadWithState();
  await page.waitForFunction(() => document.documentElement.dataset.legacyEngine === '83'
    && [...document.querySelectorAll('link[rel=stylesheet]')].every(link => link.sheet && link.href.includes('/compat83/'))
    && typeof state !== 'undefined' && state.hasValidStateResponse);
  await go(page, 'request');
  await page.evaluate(() => searchDetailController.open({url: 'https://www.bilibili.com/video/BV17x411w7KC', title: 'Rehearsal', duration: 125}));
  const chip = page.locator('.song-detail-duration:visible');
  await chip.waitFor();
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const layers = await chip.evaluate(n => [n.closest('.song-detail-card'), n].map(el => getComputedStyle(el).backdropFilter));

    assert.deepEqual(layers, ['blur(12px)', 'none']);
    assert.ok(await labelContrast(chip, 4) >= 4.5);
  }
});

test('Selected phone Request tab stays fully visible when labels or viewport dimensions change', {skip: unavailable}, async t => {
  const {page, host} = await open(t, 'android');
  await go(page, 'request');
  const selected = page.locator('#android-request-random');
  const strip = page.locator('#android-request-tabs .request-subview-tabs');
  await page.evaluate(() => setLanguage('zh'));
  // The selected block is still sliding when the labels and the width change.
  await strip.evaluate(node => new MutationObserver(() => {
    for (const block of node.querySelectorAll('.tab-motion-block')) for (const motion of block.getAnimations()) {motion.pause(); motion.currentTime = 200;}
  }).observe(node, {childList: true}));
  await selected.click();
  await strip.locator('.tab-motion-block').waitFor({state: 'attached'});
  async function measure() {
    await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    });
    return selected.evaluate(button => {
      const parent = button.parentElement;
      const box = button.getBoundingClientRect(), row = parent.getBoundingClientRect();
      const text = document.createRange();
      text.selectNodeContents(button);
      const ink = text.getBoundingClientRect();
      return {left: box.left - row.left, right: row.right - box.right, textRight: row.right - ink.right,
        selected: button.getAttribute('aria-selected'), more: parent.hasAttribute('data-scroll-end'),
        hit: button.contains(document.elementFromPoint(box.right - 3, box.y + box.height / 2))};
    });
  }
  await page.evaluate(() => setLanguage('en'));
  const translated = await measure();
  await page.setViewportSize({width: 360, height: 740});
  const narrowed = await measure();

  for (const sample of [translated, narrowed]) {
    assert.equal(sample.selected, 'true');
    assert.ok(sample.left >= -1 && sample.right >= -1 && sample.textRight >= 0, JSON.stringify(sample));
    assert.ok(sample.hit && !sample.more, JSON.stringify(sample));
  }
  assert.equal(await strip.locator('.tab-motion-block').count(), 1, 'both samples were taken during the slide');
  await strip.evaluate(node => {for (const block of node.querySelectorAll('.tab-motion-block')) for (const motion of block.getAnimations()) motion.finish();});
  // Reading earlier tabs must survive an unrelated roster snapshot.
  await strip.evaluate(node => {node.scrollLeft = 0;});
  await host.api('/api/session-users/add', {name: 'Tab geometry observer'});
  await page.waitForFunction(() => state.data.session_users.includes('Tab geometry observer'));
  assert.equal(await strip.evaluate(node => node.scrollLeft), 0);
  // An edge fades only where it cuts a tab, not for the few pixels of padding behind the last one.
  const ends = async width => {
    await page.setViewportSize({width, height: 740});
    await measure(); // The page first brings the selected tab back into view.
    const both = [];
    for (const left of [0, 9999]) {
      await strip.evaluate((node, left) => {node.scrollLeft = left;}, left);
      await measure();
      both.push(await strip.evaluate(node => ({travel: node.scrollWidth - node.clientWidth, start: node.hasAttribute('data-scroll-start'), end: node.hasAttribute('data-scroll-end')})));
    }
    return both;
  };
  const [first, last] = await ends(320), {travel} = first;
  assert.ok(travel > 8, `${travel}`);
  assert.deepEqual([first, last], [{travel, start: false, end: true}, {travel, start: true, end: false}]);
  assert.deepEqual(await ends(320 + travel - 3), Array(2).fill({travel: 3, start: false, end: false}));
});


test('iOS native dock keeps continuous content and a bounded overlay indicator', {skip:unavailable,timeout:90000}, async t => {
  const {page} = await open(t,'ios',{nativeDock:true,media:true,keyboard:true});
  await page.waitForFunction(()=>document.documentElement.dataset.iosNativeDock==='true' && state.hostPlaybackSession?.readyCommitted);
  await page.evaluate(()=>{fetchState=async()=>{};state.eventSource?.close();});
  await page.waitForFunction(()=>!state.statePollInFlight);
  await page.evaluate(()=>{
    const session=state.hostPlaybackSession;setSplitPlaybackIntent(session.video,session.audio,false);
    window.glassMedia={session,video:session.video,audio:session.audio};
    state.data.playlist=Array.from({length:12},(_,i)=>({id:`glass-${i}`,display_title:`Song ${i+1} with a stable natural two-line title`,requester_name:'Fixture singer',cache_status:'pending'}));
    state.data.history=Array.from({length:12},(_,i)=>({display_title:`History song ${i}`,requested_at:1700000000+i,request_count:1,requester_name:'Fixture singer',original_url:`https://www.bilibili.com/video/BV17x411w7KC?p=${i+1}`}));
    render();
  });
  const visit=async index=>{
    await page.evaluate(index=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index}})),index);
    await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));
  };
  const inspect=async selector=>{
    await page.waitForFunction(selector=>document.querySelector(selector)?.hasAttribute('data-ios-scroll-indicator'),selector);
    await page.locator(selector).evaluate(n=>{n.scrollTop=40;});
    await page.waitForFunction(()=>document.querySelector('.ios-page-scroll-indicator.is-scrolling:not([hidden])'));
    const geometry=await page.locator(selector).evaluate(n=>{
      const rect=x=>{const r=x.getBoundingClientRect();return {top:r.top,bottom:r.bottom,left:r.left,right:r.right,height:r.height};};
      const indicator=document.querySelector('.ios-page-scroll-indicator'),dock=document.getElementById('android-host-dock');
      return {owner:rect(n),indicator:rect(indicator),dock:rect(dock),height:innerHeight,scrollbar:getComputedStyle(n).scrollbarWidth,
        count:document.querySelectorAll('[data-ios-scroll-indicator]').length,passive:getComputedStyle(indicator).pointerEvents,
        hidden:indicator.getAttribute('aria-hidden'),scrollTop:n.scrollTop,range:n.scrollHeight-n.clientHeight};
    });
    assert.ok(Math.abs(geometry.owner.bottom-geometry.height)<1,'real content reaches the viewport bottom: '+JSON.stringify(geometry));
    assert.ok(geometry.scrollTop>0&&geometry.range>0,'the fixture must exercise scrolling');
    assert.ok(geometry.indicator.top>=geometry.owner.top-.5&&geometry.indicator.bottom<=geometry.dock.top+.5,
      'indicator is confined to scrollport intersected with the area above the dock: '+JSON.stringify(geometry));
    assert.equal(geometry.scrollbar,'none','the native indicator cannot duplicate the inset one');
    assert.equal(geometry.count,1,'only the active scroll owner is adapted');
    assert.equal(geometry.passive,'none');assert.equal(geometry.hidden,'true');
    await page.waitForFunction(()=>!document.querySelector('.ios-page-scroll-indicator')?.classList.contains('is-scrolling'));
    return geometry;
  };
  await page.setViewportSize({width:393,height:600});
  await inspect('#stage-control-tray');
  await visit(4);
  await inspect('#android-my-scroll');
  const order=await page.locator('#android-my-scroll').evaluate(n=>[...n.children].filter(n=>!n.hidden&&n.getClientRects().length).map(n=>n.id));
  assert.deepEqual(order,['android-settings-slot','android-account-slot','android-open-settings'],
    'My presents runtime controls, account, then the one Settings entry');
  await page.locator('#android-open-settings').evaluate(n=>n.scrollIntoView({block:'end'}));
  await page.locator('#android-open-settings').click();
  await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));
  await inspect('#host-workspace-settings .settings-workspace-body');
  await page.emulateMedia({reducedMotion:'reduce'});
  assert.equal(await page.locator('.ios-page-scroll-indicator').evaluate(n=>getComputedStyle(n).transitionDuration),'0s');
  for(const theme of ['light','dark','blue']){
    await page.evaluate(theme=>applyTheme(theme),theme);
    assert.equal(await page.locator('.ios-page-scroll-indicator').evaluate(n=>getComputedStyle(n,'::before').backgroundColor),
      await page.locator('body').evaluate(n=>getComputedStyle(n).color),'indicator follows the theme ink');
  }
  await page.emulateMedia({reducedMotion:'no-preference'});
  await visit(1);
  await inspect('#playlist');
  await page.setViewportSize({width:320,height:430});
  await page.evaluate(()=>{document.documentElement.style.fontSize='24px';});
  await page.waitForFunction(()=>document.getElementById('list-stage').classList.contains('is-whole-list-scrollable'));
  await inspect('#list-stage');
  await page.evaluate(()=>{document.documentElement.style.fontSize='16px';});
  await page.setViewportSize({width:393,height:600});
  await page.locator('[data-android-workspace="history"]').click();
  await inspect('#history-list');
  await visit(2);
  await page.waitForFunction(()=>!document.querySelector('[data-ios-scroll-indicator]'));
  assert.equal(await page.locator('.ios-page-scroll-indicator').isVisible(),false,'bounded Request retains its own footer and system indicator');
  await visit(0);
  await page.evaluate(()=>document.body.classList.add('is-tauri-fullscreen-active'));
  await page.waitForFunction(()=>!document.querySelector('[data-ios-scroll-indicator]'));
  await page.evaluate(()=>document.body.classList.remove('is-tauri-fullscreen-active'));
  await page.waitForFunction(()=>document.getElementById('stage-control-tray').hasAttribute('data-ios-scroll-indicator'));
  assert.equal(await page.evaluate(()=>glassMedia.session===state.hostPlaybackSession&&glassMedia.video===state.hostPlaybackSession.video&&glassMedia.audio===state.hostPlaybackSession.audio),true,
    'page motion and dock underlap preserve the mounted media pair');
});


test('iOS native dock viewport work settles with empty content, inactive pages and unavailable bridges', {skip:unavailable,timeout:60000}, async t => {
  for (const nativeDock of [true,'unavailable']) {
    await t.test(String(nativeDock), async t => {
      const {page}=await open(t,'ios',{nativeDock});
      await page.waitForFunction(()=>nativeDockRequests.length>0);
      await page.evaluate(()=>{
        const raf=window.requestAnimationFrame.bind(window);
        window.iosViewportFrameCount=0;
        window.requestAnimationFrame=callback=>{
          if(callback.name==='update')window.iosViewportFrameCount++;
          return raf(callback);
        };
      });
      const settled=async()=>{
        await page.evaluate(()=>new Promise(resolve=>setTimeout(resolve,700)));
        const before=await page.evaluate(()=>({frames:iosViewportFrameCount,requests:nativeDockRequests.length}));
        await page.evaluate(()=>new Promise(resolve=>setTimeout(resolve,500)));
        const after=await page.evaluate(()=>({frames:iosViewportFrameCount,requests:nativeDockRequests.length}));
        assert.ok(after.frames-before.frames<=1,'idle adapter must not schedule frames from its own hidden/class mutations: '+JSON.stringify({before,after}));
        assert.ok(after.requests-before.requests<=1,'an unavailable bridge must not be retried every frame: '+JSON.stringify({before,after}));
      };
      if(nativeDock===true){
        await page.setViewportSize({width:393,height:2400});
        await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:4}})));
        await page.waitForFunction(()=>document.getElementById('android-my-scroll').hasAttribute('data-ios-scroll-indicator'));
        assert.equal(await page.locator('.ios-page-scroll-indicator').isVisible(),false,'a fitting page has no scroll indicator');
        await settled();
        await page.evaluate(()=>dispatchEvent(new CustomEvent('bilikara:ios-dock-select',{detail:{index:2}})));
        await page.waitForFunction(()=>!document.querySelector('[data-ios-scroll-indicator]'));
        await settled();
        await page.evaluate(()=>dispatchEvent(new PageTransitionEvent('pagehide')));
        assert.equal(await page.locator('.ios-page-scroll-indicator').count(),0,'retirement releases the indicator and owner');
      }else{
        assert.equal(await page.locator('#android-host-dock').isVisible(),true);
        assert.equal(await page.locator('[data-ios-scroll-indicator]').count(),0,'fallback keeps system scroll indicators');
        await settled();
      }
    });
  }
});
