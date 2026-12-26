import {assertFocusBoundary} from './browser/focus_boundary.mjs';
// Real shared Host UI/HTTP in Linux WebKit/Chromium. The WK->UIKit operation
// is a transport fixture; this cannot qualify iPhone Safari/Universal Links.
import assert from 'node:assert/strict';
import {test, before} from 'node:test';
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {ownedDirectory} from './libav_prerequisite_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

let alpha;
before(async () => {if (process.platform === 'linux') alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();}, {timeout: 300000});
for (const engine of [chromium, webkit]) test(`${engine.name()} iOS login uses bounded native bridge and retains Host/QR/media nodes`,
  {skip: process.platform !== 'linux', timeout: 90000}, async t => {
    const directory = ownedDirectory('ios login bridge'); removeAfterHosts(t, directory);
    const host = await RunningHost.start(alpha, directory, [directory, path.join(root, 'static')], isolatedEnvironment(directory), true);
    t.after(() => host.close());
    const browser = await engine.launch(); t.after(() => browser.close());
    const context = await browser.newContext({viewport: {width: 393, height: 844}, hasTouch: true});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.addInitScript(() => {
      localStorage.setItem('bilikara.update.automatic', 'false');
      window.iosNativeRequests = [];
      window.webkit = {messageHandlers: {bilikaraPlatform: {postMessage(value) {const request = JSON.parse(value);
        if(request.action==='wait-remote-mode-close'){queueMicrotask(()=>BilikaraIosPlatform._receive({...request,ok:true,data:{native_closed:true}}));return;}
        if (request.action === 'sync-dock') {
          queueMicrotask(() => BilikaraIosPlatform._receive({...request,ok:false}));
        } else if (request.action === 'native-media') {
          // The shell answers every native-media request; this is its reply without a native stage.
          queueMicrotask(() => BilikaraIosPlatform._receive({...request,ok:true,data:{accepted:false,code:'native-unavailable',retirement_pending:false}}));
        } else if (request.action === 'background-playback') {
          queueMicrotask(() => BilikaraIosPlatform._receive({...request,ok:true,data:{active:request.active}}));
        } else if (request.id > 0) iosNativeRequests.push(request);}}}};
    });
    const source = readFileSync(new URL('../static/ios-platform.js', import.meta.url), 'utf8');
    await context.addInitScript(source.replace('"__BILIKARA_IOS_ORIGIN__"', JSON.stringify(host.base)));
    await context.route('**/*', async route => {
      const url = new URL(route.request().url()); if (url.origin !== host.base) return route.abort();
      if (['/', '/index.html'].includes(url.pathname)) {
        const response = await route.fetch();
        return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="ios"')});
      }
      return route.continue();
    });
    const page = await context.newPage(), errors = []; page.on('pageerror', error => errors.push(error.message));
    await page.goto(host.base); await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
    assert.equal(await page.title(), 'bilikara host');
    assert.equal(new URL(page.url()).origin, host.base);
    assert.equal(await page.locator('.app-shell').isVisible(), true);
    assert.equal(await page.locator('vite-error-overlay,nextjs-portal,webpack-dev-server-client-overlay').count(), 0);
    await page.evaluate(() => {
      state.eventSource?.close();
      // The answer to an earlier request would put the Host's own login state back.
      acceptHostStateSnapshot = () => false;
      window.loginRefreshes = 0;
      pollHostState = async options => {
        if (options?.replace) loginRefreshes++;
      };
      window.loginMediaNodes = [...document.querySelectorAll('video,audio')];
      state.data.bbdown.login = {state: 'waiting', logged_in: false, message: 'fixture',
        login_url: 'https://account.bilibili.com/login?fixture=1',
        qr_image: 'data:image/svg+xml;base64,' + btoa('<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect width="80" height="80" fill="white"/></svg>')};
      // A snapshot that was already on its way must not put the real login back.
      const render = renderBBDownLogin, login = state.data.bbdown.login;
      renderBBDownLogin = (_, options) => render(login, options);
      renderBBDownLogin(login, {startIfNeeded: false});
    });
    await page.locator('[data-android-page="my"]').click();
    const link = page.locator('#bbdown-login-link'); await link.waitFor({state: 'visible'});
    await link.click();
    assert.equal(await link.getAttribute('aria-busy'), 'true');
    await page.evaluate(() => document.getElementById('bbdown-login-link').click());
    assert.equal(await page.evaluate(() => iosNativeRequests.length), 1);
    const sent = await page.evaluate(() => iosNativeRequests[0]);
    assert.equal(sent.action, 'open-bilibili-login');
    assert.equal(sent.url, 'https://account.bilibili.com/login?fixture=1');
    await page.evaluate(() => BilikaraIosPlatform._receive({...iosNativeRequests[0], ok: true, data: {opened: true}}));
    await page.waitForFunction(() => !document.getElementById('bbdown-login-link').hasAttribute('aria-busy'));
    await page.evaluate(() => {
      loginRefreshes = 0;
      Object.defineProperty(document, 'visibilityState', {configurable: true, value: 'hidden'});
      document.dispatchEvent(new Event('visibilitychange'));
      Object.defineProperty(document, 'visibilityState', {configurable: true, value: 'visible'});
      document.dispatchEvent(new Event('visibilitychange'));
    });
    assert.equal(await page.evaluate(() => loginRefreshes), 1);
    assert.equal(await page.evaluate(() => loginMediaNodes.every((node, i) => node === document.querySelectorAll('video,audio')[i])), true);
    assert.equal(await page.locator('#bbdown-login-qr-image').isVisible(), true);
    assert.equal(new URL(page.url()).origin, host.base);
    if (process.env.BILIKARA_IOS_UI_EVIDENCE) {
      mkdirSync(process.env.BILIKARA_IOS_UI_EVIDENCE, {recursive: true});
      await page.screenshot({path: path.join(process.env.BILIKARA_IOS_UI_EVIDENCE, `ios-login-${engine.name()}.png`)});
    }
    assert.deepEqual(errors, []);
  });

for (const engine of [chromium, webkit]) test(`${engine.name()} iOS diagnostics exposes TXT/ZIP Files and share actions with guarded native results`,
  {skip:process.platform!=='linux',timeout:180000},async t=>{
    const directory=ownedDirectory('ios diagnostic bridge');removeAfterHosts(t, directory);
    const host=await RunningHost.start(alpha,directory,[directory,path.join(root,'static')],isolatedEnvironment(directory),true);t.after(()=>host.close());
    const browser=await engine.launch();t.after(()=>browser.close());
    const context=await browser.newContext({viewport:{width:320,height:568},hasTouch:true});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.addInitScript(()=>{
      localStorage.setItem('bilikara.update.automatic','false');window.iosDiagnosticRequests=[];
      window.webkit={messageHandlers:{bilikaraPlatform:{postMessage(raw){const r=JSON.parse(raw);
        if(r.action==='wait-remote-mode-close'){queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:true,data:{native_closed:true}}));return;}
        if(r.action==='sync-dock')queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:false}));
        if(r.action==='native-media')queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:true,data:{accepted:false,code:'native-unavailable',retirement_pending:false}}));
        if(['save-diagnostics','share-diagnostics'].includes(r.action))iosDiagnosticRequests.push(r);
      }}}};
    });
    const script=readFileSync(new URL('../static/ios-platform.js',import.meta.url),'utf8');
    await context.addInitScript(script.replace('"__BILIKARA_IOS_ORIGIN__"',JSON.stringify(host.base)));
    let prepares=0;
    await context.route('**/*',async route=>{const u=new URL(route.request().url());if(u.origin!==host.base)return route.abort();
      if(u.pathname==='/api/diagnostics/prepare')prepares++;
      if(['/', '/index.html'].includes(u.pathname)){const r=await route.fetch();return route.fulfill({response:r,body:(await r.text()).replace('data-host-platform="android"','data-host-platform="ios"')});}return route.continue();});
    const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
    await page.locator('[data-android-page="my"]').click();await page.locator('#android-open-settings').click();
    const controls='#diagnostic-copy-button,#diagnostic-format-select,#diagnostic-package-button,#diagnostic-share-button';
    const measurements=[];
    async function geometry(phase,context){
      const layout=await page.locator(controls).evaluateAll(nodes=>nodes.map(node=>{const r=node.getBoundingClientRect();return {id:node.id,height:r.height,hit:Math.max(r.height,parseFloat(getComputedStyle(node,'::after').height)||0),width:r.width,left:r.left,right:r.right,top:r.top,bottom:r.bottom,overflow:node.scrollWidth-node.clientWidth};}));
      // Compact tools keep their 30px pill; the shared layer supplies the touch target.
      assert.ok(layout.every(r=>r.hit>=44&&r.width>=44&&(r.id==='diagnostic-format-select'||r.height===32)&&r.left>=0&&r.right<=context.width+1&&r.overflow<=1),JSON.stringify({phase,...context,layout}));
      for(let i=0;i<layout.length;i++)for(let j=i+1;j<layout.length;j++){
        const a=layout[i],b=layout[j];
        assert.ok(a.right<=b.left+.5||b.right<=a.left+.5||a.bottom<=b.top+.5||b.bottom<=a.top+.5,'diagnostic control hit boxes stay separate: '+JSON.stringify({phase,...context,a,b}));
      }
      measurements.push({phase,...context,layout});
    }
    const responsiveCases=[360,393].flatMap(width=>['zh','en','ja'].flatMap(language=>['light','dark'].flatMap(theme=>[
      [language,theme,width,844,'txt',false,'saved'],
      [language,theme,width,844,'zip',true,'shared'],
    ])));
    let count=0;
    for(const [language,theme,width,height,format,sharing,status] of [
      ['zh','light',320,568,'txt',false,'saved'],
      ['en','dark',393,650,'zip',true,'shared'],
      ['ja','blue',768,600,'txt',true,'cancelled'],
      ['ja','blue',320,500,'zip',false,'failed'],
      ...responsiveCases,
    ]){
      await page.setViewportSize({width,height});
      await page.evaluate(({language,theme})=>{setLanguage(language);document.documentElement.dataset.theme=theme;},{language,theme});
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      if(!await page.locator('#diagnostic-format-select').isVisible()){
        if(await page.locator('#work-rail-settings').isVisible())await page.locator('#work-rail-settings').click();
        else {await page.locator('[data-android-page="my"]').click();await page.locator('#android-open-settings').click();}
      }
      await page.evaluate(async()=>{
        await document.fonts.ready;
        const root=document.getElementById('host-workspace-settings');
        await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity&&root?.contains(a.effect?.target)&&a.effect.target.checkVisibility?.({contentVisibilityAuto:true})!==false).map(a=>a.finished));
        await new Promise(requestAnimationFrame);
      });
      await page.locator('#diagnostic-format-select').selectOption(format);
      await page.locator('.diagnostic-panel-actions').scrollIntoViewIfNeeded();
      assert.equal(await page.locator('#diagnostic-text-button').isVisible(),false,'Android-only share-text entry is not duplicated');
      assert.equal(await page.locator('#diagnostic-format-select').getAttribute('aria-label'),await page.evaluate(()=>t('service.diagnosticsFormat')));
      const scenario={language,theme,width,height,format,sharing,status};
      await geometry('ready',scenario);
      await page.locator('#diagnostic-copy-button').focus();
      for(const id of ['diagnostic-format-select','diagnostic-package-button','diagnostic-share-button']){
        await page.keyboard.press('Tab');
        assert.equal(await page.evaluate(()=>document.activeElement.id),id,'the visible native format/save/share controls keep their DOM keyboard order');
        // The compact pill is painted by the select's shell, focus included.
        await assertFocusBoundary(page.locator('#'+id),id==='diagnostic-format-select');
      }
      if(process.env.BILIKARA_IOS_UI_EVIDENCE){
        mkdirSync(process.env.BILIKARA_IOS_UI_EVIDENCE,{recursive:true});
        await page.screenshot({path:path.join(process.env.BILIKARA_IOS_UI_EVIDENCE,`diagnostics-${engine.name()}-${width}-${height}-${language}-${theme}-${format}-${sharing?'share':'save'}.png`)});
      }
      const button=page.locator(sharing?'#diagnostic-share-button':'#diagnostic-package-button');
      await button.click();count++;
      await page.waitForFunction(n=>iosDiagnosticRequests.length===n,count);
      const request=await page.evaluate(()=>iosDiagnosticRequests.at(-1));
      assert.equal(request.action,sharing?'share-diagnostics':'save-diagnostics');assert.equal(request.diagnostic_format,format);
      assert.equal(prepares,count,'each action prepares one fresh token');
      await page.locator('#diagnostic-package-button').dispatchEvent('click');await page.locator('#diagnostic-share-button').dispatchEvent('click');
      assert.equal(await page.evaluate(()=>iosDiagnosticRequests.length),count,'duplicate actions remain guarded');
      assert.equal(await page.locator(controls).evaluateAll(nodes=>nodes.every(n=>n.disabled)),true);
      assert.equal(await button.getAttribute('aria-busy'),'true');
      await geometry('busy',scenario);
      // The Rust service supplies the actual requested representation. UIKit is
      // an explicit transport fixture, never a device/provider qualification.
      const artifact=await host.request(`/api/diagnostics/prepared/${request.diagnostic_token}?format=${format}`);
      assert.equal(artifact.status,200);assert.match(artifact.headers['content-type'],format==='txt'?/^text\/plain/:/^application\/zip/);
      if(format==='zip')assert.equal(artifact.body.subarray(0,2).toString(),'PK');else assert.ok(artifact.body.toString('utf8').length>50);
      assert.equal((await host.request(`/api/diagnostics/prepared/${request.diagnostic_token}?format=${format}`)).status,404,'prepared token is single-use');
      if(sharing){const a=request.anchor;assert.ok(a&&a.x>=0&&a.y>=0&&a.width>0&&a.height>0&&a.x+a.width<=1.000001&&a.y+a.height<=1.000001);}
      await page.evaluate(()=>BilikaraIosPlatform._receive({...iosDiagnosticRequests.at(-1),ok:true,data:{status:'choosing'}}));
      assert.equal(await button.isDisabled(),true);assert.equal(await button.getAttribute('aria-busy'),'true');
      await page.evaluate(status=>BilikaraIosPlatform._receive({...iosDiagnosticRequests.at(-1),ok:true,data:{status,errorCode:status==='failed'?'ios_export_failed':null,errorMessage:'private provider detail'}}),status);
      await page.waitForFunction(()=>!state.diagnosticsBusy);
      assert.equal(await page.locator(controls).evaluateAll(nodes=>nodes.every(n=>!n.disabled)),true);
      assert.equal(await button.getAttribute('aria-busy'),null);
      assert.doesNotMatch(await page.locator('body').innerText(),/private provider detail/);
    }
    if(process.env.BILIKARA_IOS_UI_EVIDENCE)writeFileSync(path.join(process.env.BILIKARA_IOS_UI_EVIDENCE,`diagnostics-${engine.name()}-measurements.json`),JSON.stringify(measurements,null,2));
    // Neither Android nor an iOS Host without the admitted bridge gets native
    // Files/share controls merely from its platform marker.
    for(const platform of ['android','ios']){
    const other=await browser.newContext({viewport:{width:393,height:650},hasTouch:true});
    await other.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await other.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
    await other.route('**/*',async route=>{
      const u=new URL(route.request().url());if(u.origin!==host.base)return route.abort();
      if(platform==='ios'&&['/', '/index.html'].includes(u.pathname)){
        const response=await route.fetch();return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="ios"')});
      }
      return route.continue();
    });
    const android=await other.newPage();await android.goto(host.base);await android.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
    await android.locator('[data-android-page="my"]').click();await android.locator('#android-open-settings').click();
    assert.equal(await android.locator('#diagnostic-format-control').isVisible(),false);
    assert.equal(await android.locator('#diagnostic-share-button').isVisible(),false);
    assert.equal(await android.locator('#diagnostic-package-button').isVisible(),false);
    await other.close();
    }
    assert.deepEqual(errors,[]);
  });

for (const engine of [chromium, webkit]) test(`${engine.name()} iOS export dialog keeps guards until Files confirms saved or cancelled`,
  {skip:process.platform!=='linux',timeout:90000},async t=>{
    const directory=ownedDirectory('ios export bridge');removeAfterHosts(t, directory);
    const host=await RunningHost.start(alpha,directory,[directory,path.join(root,'static')],isolatedEnvironment(directory),true);t.after(()=>host.close());
    const browser=await engine.launch();t.after(()=>browser.close());
    const context=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
    await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
    await context.addInitScript(()=>{
      localStorage.setItem('bilikara.update.automatic','false');window.iosExports=[];
      window.webkit={messageHandlers:{bilikaraPlatform:{postMessage(raw){const r=JSON.parse(raw);
        if(r.action==='wait-remote-mode-close'){queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:true,data:{native_closed:true}}));return;}
        if(r.action==='sync-dock')queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:false}));
        if(r.action==='native-media')queueMicrotask(()=>BilikaraIosPlatform._receive({...r,ok:true,data:{accepted:false,code:'native-unavailable',retirement_pending:false}}));
        if(r.action==='save-history')iosExports.push(r);
      }}}};
    });
    const script=readFileSync(new URL('../static/ios-platform.js',import.meta.url),'utf8');
    await context.addInitScript(script.replace('"__BILIKARA_IOS_ORIGIN__"',JSON.stringify(host.base)));
    await context.route('**/*',async route=>{const u=new URL(route.request().url());if(u.origin!==host.base)return route.abort();
      if(['/', '/index.html'].includes(u.pathname)){const r=await route.fetch();return route.fulfill({response:r,body:(await r.text()).replace('data-host-platform="android"','data-host-platform="ios"')});}return route.continue();});
    const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
    await page.evaluate(()=>setLanguage('zh'));
    await page.locator('[data-android-page="queue"]').click();await page.locator('[data-android-workspace="history"]').click();
    await page.evaluate(()=>{BilikaraExportDownload.exportPreviewModel=()=>({count:1,titles:['曲']});});
    await page.locator('#history-export-button').click();await page.locator('#confirm-source').selectOption('history');await page.locator('#confirm-page-size').selectOption('50');
    await page.locator('#confirm-ok').click();await page.waitForFunction(()=>iosExports.length===1);
    assert.deepEqual(await page.evaluate(()=>iosExports[0].export),{format:'image',source:'history',pageSize:50});
    await page.evaluate(()=>{elements.confirmOk.click();elements.confirmSecondary.click();BilikaraIosPlatform._receive({...iosExports[0],ok:true,data:{status:'choosing'}});});
    assert.equal(await page.evaluate(()=>iosExports.length),1);assert.equal(await page.locator('#confirm-ok').isDisabled(),true);
    assert.equal(await page.locator('#confirm-secondary').isDisabled(),true);
    await page.evaluate(()=>BilikaraIosPlatform._receive({...iosExports[0],ok:true,data:{status:'cancelled'}}));
    await page.waitForFunction(()=>!elements.confirmOk.disabled&&!elements.confirmSecondary.disabled);
    assert.equal(await page.locator('#confirm-popover').isVisible(),true);
    await page.locator('#confirm-secondary').click();await page.waitForFunction(()=>iosExports.length===2);
    assert.equal(await page.evaluate(()=>iosExports[1].export.format),'csv');
    await page.evaluate(()=>BilikaraIosPlatform._receive({...iosExports[1],ok:true,data:{status:'saved'}}));
    await page.locator('#confirm-popover').waitFor({state:'hidden'});
    assert.equal(await page.evaluate(()=>BilikaraExportDownload.getExportDiagnosticsSnapshot().at(-1).status),'saved');
    assert.deepEqual(errors,[]);
  });
