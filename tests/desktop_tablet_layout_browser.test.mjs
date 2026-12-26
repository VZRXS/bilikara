// Actual Rust HTTP/SSE Host; platform markers do not certify UIKit/WebView2.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

let alpha;
before(async()=>{if(process.platform==='linux') alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();},{timeout:300000});

async function openHost(t,engine,platform){
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-shared-columns-'));
  let host,browser;
  t.after(async()=>{try{if(browser)await browser.close();}finally{try{if(host)await host.close();}finally{rmSync(home,{recursive:true,force:true});}}});
  host=await RunningHost.start(alpha,home,[home,path.join(root,'static')],isolatedEnvironment(home),true);
  browser=await engine.launch({headless:true});
  const context=await browser.newContext({viewport:{width:1024,height:768},hasTouch:true});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
  await context.route('**/*',async r=>{
    const url=new URL(r.request().url());if(url.origin!==host.base)return r.abort();
    if(url.pathname==='/'){
      const response=await r.fetch();return r.fulfill({response,body:(await response.text()).replace('data-host-platform="android"',`data-host-platform="${platform}"`)});
    }return r.continue();
  });
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>state.hasValidStateResponse);
  return {page,errors};
}

for (const [engineName,engine] of Object.entries({chromium,webkit})) {
  for (const platform of ['desktop','ios','android']) test(`${engineName} ${platform}: shared Desktop/Tablet admission and local control scrolling preserve media`, {
    skip:process.platform!=='linux'&&'Linux rendered browser evidence; physical Apple/Windows gates remain separate',timeout:120000,
  },async t=>{
    const {page,errors}=await openHost(t,engine,platform);
    await page.evaluate(()=>{window.keptMedia=[...document.querySelectorAll('video,audio')];});
    const sample=()=>page.evaluate(()=>{
      const rect=n=>{const r=n.getBoundingClientRect();return {x:r.x,y:r.y,w:r.width,h:r.height,right:r.right,bottom:r.bottom};};
      const tray=elements.stageControlTray;
      return {columns:document.documentElement.dataset.hostColumns,layout:elements.appShell.dataset.stageControlsLayout,
        left:rect(elements.leftColumn),right:rect(elements.hostWorkspaceRegion),frame:rect(elements.playerFrame),
        tray:rect(tray),trayWidth:tray.clientWidth,contentWidth:tray.scrollWidth,client:tray.clientHeight,scroll:tray.scrollHeight,overflow:getComputedStyle(tray).overflowY,
        same:keptMedia.every(n=>n.isConnected&&document.getElementById(n.id)===n),
        viewportOverflow:document.documentElement.scrollWidth>innerWidth+1};
    });
    for(const [width,height] of [[1024,768],[1080,810],[1194,834],[1366,1024],[1280,800],[1440,900]]) {
      await page.setViewportSize({width,height});
      await page.waitForFunction(()=>document.documentElement.dataset.hostColumns==='two');
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      const current=await sample();
      assert.ok(current.right.x>=current.left.right+10,JSON.stringify({width,height,...current}));
      assert.ok(['inline-natural','inline-scrollable'].includes(current.layout),JSON.stringify({width,height,...current}));
      assert.ok(current.same&&!current.viewportOverflow);
      assert.ok(current.contentWidth<=current.trayWidth+1,'inline controls fit without horizontal clipping: '+JSON.stringify(current));
      assert.ok(current.tray.h>=112&&current.tray.bottom<=current.left.bottom+1);
      if(current.layout==='inline-scrollable') assert.equal(current.overflow,'auto');
      await page.locator('#stage-control-tray').evaluate(n=>{n.scrollTop=n.scrollHeight;});
      const end=await page.locator('#stage-extended-controls > :last-child').boundingBox();
      const after=await sample();
      assert.ok(end.y>=after.tray.y-1&&end.y+end.height<=after.tray.bottom+1,'Last control group is reachable');
      assert.deepEqual(after.frame,current.frame,'Only controls scroll, never the video');
    }
    // A few missing pixels come from the video; the last row is never just cut.
    const at=async height=>{await page.setViewportSize({width:1920,height});await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));return sample();};
    const short=await at(960),missing=short.scroll-short.client;
    assert.ok(short.layout==='inline-scrollable'&&missing>40,JSON.stringify(short));
    const nearly=await at(960+missing-6),full=await at(960+missing+6),less=await at(960+missing-30);
    assert.deepEqual([nearly.layout,full.layout,less.layout],['inline-natural','inline-natural','inline-scrollable'],JSON.stringify({missing,nearly,less}));
    assert.ok(nearly.scroll<=nearly.client+1&&nearly.tray.bottom<=nearly.left.bottom+1,JSON.stringify(nearly));
    assert.ok(nearly.frame.w<full.frame.w&&nearly.frame.w>full.frame.w-30,JSON.stringify([nearly.frame,full.frame]));
    // Short Chinese and Japanese labels must not make WebKit reject the tray.
    await page.setViewportSize({width:1194,height:834});
    for(const language of ['zh','ja','en']) {
      await page.evaluate(value=>setLanguage(value),language);
      await page.waitForFunction(value=>document.documentElement.lang.startsWith(value)
        &&['inline-natural','inline-scrollable'].includes(elements.appShell.dataset.stageControlsLayout),language,{timeout:5000});
      const measure=()=>page.locator('#stage-control-tray .av-sync-controls').evaluateAll(all=>all.map(row=>{
        const box=row.getBoundingClientRect(),items=[...row.children].filter(n=>n.offsetWidth).map(n=>n.getBoundingClientRect());
        return {left:Math.min(...items.map(r=>r.left))-box.left,right:box.right-Math.max(...items.map(r=>r.right))};
      }));
      // WebKit settles the row's own width a moment after the labels change.
      let rows=await measure();
      for(let n=0;n<20&&rows.some(row=>row.left<-1);n+=1) {await page.waitForTimeout(50);rows=await measure();}
      assert.ok(rows.length>1&&rows.every(row=>row.left>=-1&&row.right>=-1),`${language} control rows contain their buttons: ${JSON.stringify(rows)}`);
    }
    const narrowColumns=platform==='android'?'phone':'compact';
    for(const [width,height] of [[900,700],[700,600],[1024,360]]) {
      await page.setViewportSize({width,height});
      await page.waitForFunction(expected=>document.documentElement.dataset.hostColumns===expected,narrowColumns);
      assert.equal(await page.locator('#android-host-dock').isVisible(),platform==='android');
      assert.equal(await page.locator('.work-rail').isVisible(),platform!=='android');
      assert.ok((await sample()).same);
    }
    if(platform==='android') {
      for(const [width,height,expected] of [
        [975,768,'phone'],[976,768,'two'],[975,768,'phone'],
        [1024,473,'phone'],[1024,474,'two'],[1024,473,'phone'],
      ]) {
        await page.setViewportSize({width,height});
        await page.waitForFunction(expected=>document.documentElement.dataset.hostColumns===expected,expected);
        await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        const current=await sample();
        assert.equal(current.columns,expected);
        assert.ok(current.same&&!current.viewportOverflow);
      }
    }
    // Admission must not change its own available shell padding/header and
    // oscillate forever at a split-window boundary.
    for(const [width,height]of [[974,768],[976,768],[978,768],[1024,472],[1024,474],[1024,476]]){
      await page.setViewportSize({width,height});
      const stable=await page.evaluate(async()=>{
        const samples=[];for(let i=0;i<8;i++){await new Promise(requestAnimationFrame);samples.push(document.documentElement.dataset.hostColumns);}
        return samples.slice(-4);
      });
      assert.equal(new Set(stable).size,1,JSON.stringify({width,height,stable}));
    }
    await page.setViewportSize({width:1024,height:768});
    await page.evaluate(()=>{document.documentElement.style.fontSize='32px';schedulePersistentStageMeasurement();});
    await page.setViewportSize({width:1025,height:768});
    await page.waitForFunction(expected=>document.documentElement.dataset.hostColumns===expected,narrowColumns);
    await page.evaluate(()=>{document.documentElement.style.fontSize='';schedulePersistentStageMeasurement();});
    for(const [width,height] of [[390,844],[844,390]]) {
      await page.setViewportSize({width,height});
      const expected=platform==='android'||(platform==='ios'&&width<700)?'phone':'compact';
      await page.waitForFunction(expected=>document.documentElement.dataset.hostColumns===expected,expected);
      assert.ok((await sample()).same);
    }
    assert.deepEqual(errors,[]);
  });
}

// [width, height, columns, scrolls as a whole page]
const pictureWindows={
  desktop:[[1920,1080,'two'],[1280,800,'two'],[700,600,'compact'],[1024,360,'compact']],
  ios:[[393,852,'phone'],[667,375,'phone',true],[844,390,'compact'],[820,1180,'compact'],[1194,834,'two']],
  android:[[393,852,'phone'],[360,740,'phone'],[673,841,'phone'],[600,700,'phone'],[412,460,'phone'],[393,520,'phone'],[360,400,'phone',true],
    [844,390,'phone',true],[915,412,'phone',true],[1280,800,'two']],
};
async function resizeTo(page,width,height,columns){
  await page.setViewportSize({width,height});
  await page.waitForFunction(([width,height,columns])=>innerWidth===width&&innerHeight===height
    &&document.documentElement.dataset.hostColumns===columns,[width,height,columns]);
  await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
}

for (const [engineName,engine] of Object.entries({chromium,webkit})) {
  for (const platform of ['desktop','ios','android']) test(`${engineName} ${platform}: the picture stays 16:9, in its place and usable in every window`, {
    skip:process.platform!=='linux'&&'Linux rendered browser evidence; physical Apple/Windows gates remain separate',timeout:120000,
  },async t=>{
    const {page,errors}=await openHost(t,engine,platform);
    const sample=()=>page.evaluate(()=>{
      const rect=n=>{const r=n.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height};};
      return {frame:rect(elements.playerFrame),column:rect(elements.leftColumn),dock:rect(document.getElementById('android-host-dock')),
        head:rect(elements.playerPanel.querySelector('.panel-head')),last:rect(document.querySelector('#stage-extended-controls > :last-child')),
        whole:elements.playerPanel.classList.contains('is-whole-stage-scrollable'),
        overflow:document.documentElement.scrollWidth>innerWidth+1};
    });
    for(const [width,height,columns,whole=false] of pictureWindows[platform]){
      await resizeTo(page,width,height,columns);
      const seen=await sample();
      const context=JSON.stringify({width,height,...seen}),{frame,column}=seen;
      assert.ok(Math.abs(frame.width*9/16-frame.height)<1,'16:9: '+context);
      // Centred on a phone; elsewhere it starts where its title and its controls start.
      if(columns==='phone')assert.ok(Math.abs(frame.left+frame.right-column.left-column.right)<=2,'centred: '+context);
      else assert.ok(Math.abs(frame.left-seen.head.left)<=1,'below its title: '+context);
      assert.ok(whole?frame.height>=119:frame.width>=(columns==='phone'?column.width*.4:213)-1,'a usable picture: '+context);
      assert.ok(frame.left>=column.left-1&&frame.right<=column.right+1&&!seen.overflow,context);
      assert.equal(seen.whole,whole,'the owner of scrolling: '+context);
      // The window's own resize has already led to this layout.
      await page.evaluate(()=>measurePersistentStage());
      assert.deepEqual(await sample(),seen,'measuring again changes nothing: '+context);
      if(columns!=='phone'){
        assert.ok(frame.bottom<=column.bottom+1,context);
        continue;
      }
      assert.ok(frame.top>=seen.head.bottom-1&&frame.bottom<=seen.dock.top+1,'the whole picture shows below the title: '+context);
      await page.evaluate(()=>{for(const node of [elements.playerPanel,elements.stageControlTray])node.scrollTop=node.scrollHeight;});
      const end=await sample(),scrolled=JSON.stringify({width,height,...end});
      assert.ok(end.last.bottom<=end.dock.top-12+.5&&end.last.top>=end.column.top-1,'the last controls are reachable: '+scrolled);
      if(whole)assert.ok(end.frame.top<frame.top-1,'the picture scrolls with its page: '+scrolled);
      else assert.deepEqual(end.frame,frame,'only the controls scroll: '+scrolled);
      await page.evaluate(()=>{for(const node of [elements.playerPanel,elements.stageControlTray])node.scrollTop=0;});
    }
    assert.deepEqual(errors,[]);
  });

  for (const [platform,width,height,columns] of [['desktop',1280,800,'two'],['desktop',1024,360,'compact'],['android',393,852,'phone'],['android',844,390,'phone']])
    test(`${engineName} ${platform} ${width}x${height}: everything over the picture has exactly its window`, {
      skip:process.platform!=='linux'&&'Linux rendered browser evidence; physical Apple/Windows gates remain separate',timeout:120000,
    },async t=>{
      const {page,errors}=await openHost(t,engine,platform);
      await resizeTo(page,width,height,columns);
      await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>false;});
      await page.waitForFunction(()=>!state.statePollInFlight);
      // A border would take the picture's 16:9 away and show dark edges beside it.
      assert.deepEqual(await page.evaluate(()=>[elements.playerFrame.clientLeft,elements.playerFrame.clientTop]),[0,0]);
      const layers=()=>page.evaluate(()=>{
        const frame=elements.playerFrame,box=frame.getBoundingClientRect(),radius=getComputedStyle(frame).borderTopLeftRadius;
        const inner={left:box.left,top:box.top,right:box.right,bottom:box.bottom};
        return {radius,inner,viewport:[innerWidth,innerHeight],layers:[...frame.children].filter(n=>n.dataset.layer).map(n=>{
          const r=n.getBoundingClientRect();
          return {layer:n.dataset.layer,off:Math.max(...['left','top','right','bottom'].map(side=>Math.abs(r[side]-inner[side]))),radius:getComputedStyle(n).borderTopLeftRadius,fit:getComputedStyle(n).objectFit};
        })};
      });
      await page.evaluate(()=>{
        const layer=(name,tag,className)=>{
          const node=document.createElement(tag);node.className=className;node.dataset.layer=name;return node;
        };
        // The page's own classes without a song: a 4:3 or upright video differs only inside its element.
        replaceHostPlayerView(layer('video','video',''),layer('native','div','native-video-stage'),layer('start','div','split-playback-start-overlay'));
        const upNext=ensurePlayerDelayOverlay();
        elements.playerFrame.append(upNext);
        upNext.dataset.layer='up-next';upNext.classList.remove('hidden');upNext.classList.add('is-compact');
      });
      for(const theme of ['light','dark','blue'])for(const motion of ['is-entering','is-visible','is-leaving']){
        const drawn=await page.evaluate(({theme,motion})=>{
          applyTheme(theme);
          const upNext=playerDelayOverlay();
          upNext.classList.remove('is-entering','is-visible','is-leaving');upNext.classList.add(motion);
          for(const animation of upNext.getAnimations({subtree:true})){animation.pause();animation.currentTime=250;}
          return getComputedStyle(upNext).opacity;
        },{theme,motion});
        assert.ok(Number(drawn)>0,'the up-next picture is painted while it moves');
        const seen=await layers();
        assert.deepEqual(seen.layers.map(n=>n.layer),['video','native','start','up-next']);
        for(const layer of seen.layers){
          assert.ok(layer.off<=.1,JSON.stringify({theme,motion,layer,inner:seen.inner}));
          if(layer.layer==='video')assert.equal(layer.fit,'contain','no other shape is cut or stretched');
          // The frame cuts the corners; a layer must not leave more of them free.
          assert.ok(parseFloat(layer.radius)<=parseFloat(seen.radius),JSON.stringify({theme,motion,layer}));
        }
      }
      await page.emulateMedia({reducedMotion:'reduce'});
      for(const motion of ['is-entering','is-visible','is-leaving'])assert.equal(await page.evaluate(motion=>{
        const upNext=playerDelayOverlay();
        upNext.classList.remove('is-entering','is-visible','is-leaving');upNext.classList.add(motion);
        return getComputedStyle(upNext.querySelector('.player-delay-card')).transform;
      },motion),'none','reduced motion: only the fade remains');
      await page.emulateMedia({reducedMotion:'no-preference'});
      // Cache preparation keeps its two lines inside the picture.
      const lines=await page.evaluate(()=>{
        renderPreparingHostPlaybackState({id:'picture-window',cache_status:'downloading'});
        const frame=elements.playerFrame.getBoundingClientRect();
        return [...elements.playerFrame.querySelectorAll('.empty-state > p')].map(n=>{const r=n.getBoundingClientRect();
          return {height:r.height,inside:r.left>=frame.left&&r.right<=frame.right&&r.top>=frame.top&&r.bottom<=frame.bottom};});
      });
      assert.equal(lines.length,2);assert.ok(lines.every(line=>line.height>0&&line.inside),JSON.stringify(lines));
      // Fullscreen: the frame and its layers are the screen, without corners.
      const full=await page.evaluate(()=>{
        document.body.classList.add('is-tauri-fullscreen-active');elements.playerPanel.classList.add('is-tauri-fullscreen');
        measurePersistentStage();
        const upNext=playerDelayOverlay(),download=document.createElement('section');
        upNext.classList.remove('is-compact');
        download.className='presentation-download-status';download.dataset.layer='download';elements.playerFrame.append(download);
      }).then(layers);
      assert.deepEqual(full.inner,{left:0,top:0,right:width,bottom:height},JSON.stringify(full));
      assert.deepEqual(full.layers.map(n=>n.layer),['up-next','download']);
      for(const layer of full.layers){assert.ok(layer.off<=1,JSON.stringify(layer));assert.equal(layer.radius,'0px');}
      await page.evaluate(()=>{
        document.querySelector('.presentation-download-status').remove();
        document.body.classList.remove('is-tauri-fullscreen-active');elements.playerPanel.classList.remove('is-tauri-fullscreen');
      });
      // The console's list replaces the picture and covers its whole stage.
      const covered=await page.evaluate(()=>{
        state.data.media_output={...state.data.media_output,target:'native',desired_playing:true,position:1,duration:30};
        renderPresentationHostSurface();measurePersistentStage();
        const rect=n=>{const r=n.getBoundingClientRect();return [r.left,r.top,r.right,r.bottom];};
        return {frame:rect(elements.playerFrame),list:rect(elements.presentationHostAnnouncement),line:getComputedStyle(elements.playerFrame).boxShadow,
          radius:[elements.playerFrame,elements.presentationHostAnnouncement].map(n=>getComputedStyle(n).borderTopLeftRadius)};
      });
      assert.ok(covered.frame[3]-covered.frame[1]>40&&covered.list.every((side,i)=>Math.abs(side-covered.frame[i])<=1),JSON.stringify(covered));
      assert.equal(covered.radius[1],covered.radius[0]);
      assert.equal(covered.line,'none','the line around the picture does not frame the list');
      assert.deepEqual(errors,[]);
    });
}
