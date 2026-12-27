// P0-UI-2: rendered tests of the shipped viewport adapter. Keyboard geometry
// is a bridge fixture; this does not run UIKit or qualify a physical IME.
import assert from 'node:assert/strict';
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';

// The stylesheets fetch the palette and their glyphs; everything else stays unreachable.
const shippedAsset=(route,name)=>name==='/accent-palette.css'
  ?route.fulfill({path:path.resolve('static/accent-palette.css'),contentType:'text/css'})
  :/^\/pic\/ui-[a-z-]+\.svg$/.test(name)?route.fulfill({path:path.resolve('static',name.slice(1)),contentType:'image/svg+xml'}):route.abort();

for (const engine of [chromium, webkit]) test(`${engine.name()} focused fields remain reachable when focus changes with the keyboard open [P0-UI-2]`,
  {timeout:60000}, async t => {
    const browser = await engine.launch(); t.after(() => browser.close());
    const page = await browser.newPage(), errors = [], samples = [];
    page.setDefaultTimeout(5000);
    page.on('pageerror', error => errors.push(error.message));
    for (const [width, height] of [[320,568],[375,667],[393,852],[430,932]]) {
      await page.goto("about:blank");
      await page.setViewportSize({width,height});
      await page.setContent(`<html data-native-host="true" data-host-platform="ios" data-host-layout="portrait"><head><title>Viewport adapter fixture</title>
        <style>html,body{margin:0;overflow:hidden}header{height:70px}#owner{position:absolute;top:90px;bottom:0;left:14px;right:14px;overflow-y:auto}input{height:44px;box-sizing:border-box;width:100%}.spacer{height:${height-240}px}.tail{height:1000px}</style></head>
        <body><header>Keyboard visibility</header><main id="owner"><input id="top" aria-label="Top field"><div class="spacer"></div><input id="lower" aria-label="Lower field"><div class="tail"></div></main></body></html>`);
      await page.evaluate(() => {
        const viewport = Object.assign(new EventTarget(),{height:innerHeight,offsetTop:0,scale:1});
        Object.defineProperty(window,'visualViewport',{configurable:true,value:viewport});
      });
      await page.addScriptTag({path:path.resolve('static/ios-host.js')});
      const heading = await page.locator('header').boundingBox();
      await page.locator('#top').evaluate(input => input.focus({preventScroll:true}));
      await page.evaluate(() => {visualViewport.height=innerHeight-280;visualViewport.dispatchEvent(new Event('resize'));});
      await page.waitForFunction(() => BilikaraIOSHost.diagnostics().keyboard_inset===280);
      assert.equal(await page.locator('#owner').evaluate(node=>node.scrollTop),0,'visible top field does not move');
      assert.deepEqual(await page.locator('header').boundingBox(),heading);
      await page.locator('#lower').evaluate(input => input.focus({preventScroll:true}));
      await page.waitForFunction(() => document.getElementById('lower').getBoundingClientRect().bottom+4<=visualViewport.height);
      const scrolled = await page.locator('#owner').evaluate(node=>node.scrollTop);
      assert.ok(scrolled>0,'focus change reveals the lower field without changing the keyboard inset');
      assert.deepEqual(await page.locator('header').boundingBox(),heading);
      // A viewport pan with the same inset must also recheck visibility.
      await page.evaluate(() => {visualViewport.offsetTop=20;visualViewport.height-=20;visualViewport.dispatchEvent(new Event('scroll'));});
      assert.equal(await page.evaluate(()=>BilikaraIOSHost.diagnostics().keyboard_inset),280);
      await page.locator('#top').evaluate(input=>input.focus({preventScroll:true}));
      await page.waitForFunction(()=>document.getElementById('top').getBoundingClientRect().top-4>=visualViewport.offsetTop);
      await page.evaluate(()=>{visualViewport.height=innerHeight;visualViewport.offsetTop=0;visualViewport.dispatchEvent(new Event('resize'));});
      await page.waitForFunction(()=>BilikaraIOSHost.diagnostics().keyboard_inset===0);
      // A deliberately constrained owner cannot reveal beyond its scroll range.
      // Clamp locally and stay stable; never compensate by moving the root.
      await page.evaluate(()=>{
        const owner=document.getElementById('owner');owner.style.height='150px';owner.style.bottom='auto';
        document.querySelector('.spacer').style.height='120px';document.querySelector('.tail').style.height='0px';
        owner.scrollTop=0;document.getElementById('lower').focus({preventScroll:true});
        visualViewport.height=200;visualViewport.dispatchEvent(new Event('resize'));
      });
      await page.waitForFunction(()=>{const n=document.getElementById('owner');return n.scrollTop===n.scrollHeight-n.clientHeight;});
      const limited=await page.locator('#owner').evaluate(n=>({maximum:n.scrollHeight-n.clientHeight,actual:n.scrollTop}));
      assert.ok(limited.maximum>0);assert.equal(await page.evaluate(()=>scrollY),0);
      assert.deepEqual(await page.locator('header').boundingBox(),heading);
      samples.push({width,height,localScroll:scrolled,limitedRange:limited,header:heading});
    }
    assert.deepEqual(errors,[]);
    const evidence=process.env.BILIKARA_MOBILE_UI_EVIDENCE;
    if(evidence){mkdirSync(evidence,{recursive:true});await page.screenshot({path:path.join(evidence,`focus-${engine.name()}.png`)});
      writeFileSync(path.join(evidence,`focus-${engine.name()}.json`),JSON.stringify({engine:engine.name(),version:browser.version(),samples,errors,fixture:'Linux rendered viewport adapter; synthetic IME geometry'},null,2),'utf8');}
  });

// Component paint proof uses the actual shipped styles. The separate real-Host
// suite checks the mounted app; this fixture isolates clipping from page layout.
const focusControls = client => [
  {name:'text',html:`<input type="text" class="${client==='remote'?'':'host-text-input'}" aria-label="Text">`,owner:'input'},
  {name:'password',html:`<input type="password" class="${client==='remote'?'':'host-text-input'}" aria-label="Password">`,owner:'input'},
  {name:'number',html:`<div class="${client==='remote'?'remote-input-wrap':'av-sync-input-wrap'}"><input type="number" aria-label="Number"></div>`,owner:'div'},
  {name:'select',html:'<select aria-label="Choice"><option></option></select>',owner:'select'},
  {name:'textarea',html:`<textarea class="${client==='remote'?'':'host-text-input'}" aria-label="Notes"></textarea>`,owner:'textarea'},
  {name:'search',html:'<div class="browse-search-bar is-open has-search"><span class="browse-search-context"></span><form class="browse-search-form"><input type="search" aria-label="Search"><button type="submit" aria-label="Search"></button></form></div>',owner:'form'},
  {name:'page',html:'<div class="result-pager"><form class="result-pager-editor"><span class="result-pager-input"><input type="text" inputmode="numeric" aria-label="Page"></span></form></div>',owner:'input'},
  {name:'source',html:'<div class="source-action-row"><input type="text" aria-label="Source"></div>',owner:'input'},
  {name:'runtime',html:'<label class="runtime-settings-select-shell"><select class="runtime-settings-select" aria-label="Runtime choice"><option></option></select></label>',owner:'label'},
];

for(const engine of [chromium,webkit])for(const client of ['desktop','android','ios','remote'])test(
  `${engine.name()} ${client} field focus stays visible inside clipping ancestors [IOS-09-09]`,{timeout:120000},async t=>{
    const browser=await engine.launch();t.after(()=>browser.close());
    const page=await browser.newPage({viewport:{width:393,height:852}}),errors=[],samples=[];
    page.on('pageerror',error=>errors.push(error.message));
    page.on('console',message=>{if(['error','warning'].includes(message.type()))errors.push(message.text());});
    await page.route('http://focus-components.test/**',route=>shippedAsset(route,new URL(route.request().url()).pathname));
    const remote=client==='remote',mobile=client!=='desktop';
    const attributes=remote?'data-ui-client="remote"':`data-host-platform="${client}" data-host-layout="${mobile?'portrait':'landscape'}"`;
    await page.setContent(`<html ${attributes}><head><base href="http://focus-components.test/"><title>Shipped field focus components</title></head><body><aside id="focus-probe"></aside></body></html>`);
    // Keep the production relative palette import working in both engines.
    for(const file of [remote?'remote.css':'styles.css','browse-search.css','result-pagination.css','ui-surfaces.css'])await page.addStyleTag({path:path.resolve('static',file)});
    await page.addStyleTag({content:'#focus-probe{position:fixed;left:14px;top:120px;width:calc(100vw - 28px);background:var(--settings-group-bg)}#focus-probe input,#focus-probe textarea{caret-color:transparent}html[data-focus-large="true"] #focus-probe :is(input,select,textarea){font-size:var(--focus-probe-font-size)}'});
    assert.equal(await page.title(),'Shipped field focus components');
    assert.equal(await page.locator('vite-error-overlay,nextjs-portal,webpack-dev-server-client-overlay').count(),0);
    await page.keyboard.press('Tab');
    const settle=()=>page.evaluate(async()=>{
      await document.fonts.ready;
      await Promise.allSettled([...document.querySelectorAll('#focus-probe,#focus-probe *')].flatMap(n=>n.getAnimations().map(a=>a.finished)));
      await new Promise(requestAnimationFrame);
    });
    const evidence=process.env.BILIKARA_FOCUS_EVIDENCE;
    t.after(()=>{
      assert.deepEqual(errors,[]);
      if(evidence){mkdirSync(evidence,{recursive:true});writeFileSync(path.join(evidence,`fields-${engine.name()}-${client}.json`),JSON.stringify({engine:engine.name(),client,samples,errors,fixture:'Production CSS component paint; not UIKit or physical keyboard acceptance'},null,2),'utf8');}
    });
    const sizes=mobile?[[393,852,'zh',1],[320,568,'en',1],[375,667,'ja',1],[430,932,'zh',1],[393,852,'ja',1.3],[393,852,'en',2]]:[[700,600,'en',1]];
    for(const [width,height,language,scale] of sizes)for(const theme of ['light','dark','blue']){
      await page.setViewportSize({width,height});
      await page.evaluate(({theme,language,scale})=>{document.documentElement.dataset.theme=theme;document.documentElement.lang=language;document.documentElement.dataset.focusLarge=String(scale>1);document.documentElement.style.setProperty('--focus-probe-font-size',`${16*scale}px`);},{theme,language,scale});
      for(const control of focusControls(client)){
        await page.locator('#focus-probe').evaluate((node,html)=>{node.style.clipPath='';node.innerHTML=html;},control.html);await settle();
        const field=page.locator('#focus-probe :is(input,select,textarea)'),owner=page.locator('#focus-probe '+control.owner).first();
        const before=await owner.boundingBox();
        await field.evaluate(n=>n.focus({preventScroll:true}));await settle();
        const focused=await owner.evaluate(n=>{const s=getComputedStyle(n);return{outline:s.outlineStyle,width:parseFloat(s.outlineWidth),offset:parseFloat(s.outlineOffset),color:s.outlineColor,shadow:s.boxShadow};});
        const fontSize=await field.evaluate(n=>parseFloat(getComputedStyle(n).fontSize));
        if(scale>1)assert.ok(Math.abs(fontSize-16*scale)<.1,'the enlarged-font case really changes field text size');
        assert.deepEqual(await owner.boundingBox(),before,'focus never shifts field geometry');
        const sample={control:control.name,width,height,language,scale,fontSize,theme,bounds:before,focused};samples.push(sample);
        if(width===393&&scale===1 || !mobile&&control.name==='text'){
          const crop={x:Math.floor(before.x)-6,y:Math.floor(before.y)-6,width:Math.ceil(before.x+before.width)+6-(Math.floor(before.x)-6),height:Math.ceil(before.y+before.height)+6-(Math.floor(before.y)-6)};
          const unclipFocused=await page.screenshot({clip:crop});
          await field.evaluate(n=>n.blur());await settle();const unclipIdle=await page.screenshot({clip:crop});
          await page.locator('#focus-probe').evaluate((n,b)=>{const r=n.getBoundingClientRect();n.style.clipPath=`inset(${b.y-r.y}px ${r.right-b.x-b.width}px ${r.bottom-b.y-b.height}px ${b.x-r.x}px)`;},before);
          const clipIdle=await page.screenshot({clip:crop});
          await field.evaluate(n=>n.focus({preventScroll:true}));await settle();const clipFocused=await page.screenshot({clip:crop});
          sample.paint=await page.evaluate(async({images,bounds,crop})=>{
            const pixels=[];
            for(const data of images){const image=new Image();image.src='data:image/png;base64,'+data;await image.decode();const canvas=document.createElement('canvas');canvas.width=image.width;canvas.height=image.height;const ctx=canvas.getContext('2d');ctx.drawImage(image,0,0);pixels.push(ctx.getImageData(0,0,canvas.width,canvas.height).data);}
            const [active,idle,clippedActive,clippedIdle]=pixels;
            let inside=0,clippedInside=0,outside=0,clippedOutside=0;
            for(let y=0;y<crop.height;y++)for(let x=0;x<crop.width;x++){
              const index=(y*crop.width+x)*4,px=x+crop.x+.5,py=y+crop.y+.5;
              const changed=(a,b)=>[0,1,2].some(c=>Math.abs(a[index+c]-b[index+c])>2);
              if(px>bounds.x&&px<bounds.x+bounds.width&&py>bounds.y&&py<bounds.y+bounds.height){
                if(changed(active,idle))inside++;
                if(changed(clippedActive,clippedIdle))clippedInside++;
              }
              else if(px<bounds.x-1||px>bounds.x+bounds.width+1||py<bounds.y-1||py>bounds.y+bounds.height+1){if(changed(active,idle))outside++;if(changed(clippedActive,clippedIdle))clippedOutside++;}
            }
            return {inside,clippedInside,outside,clippedOutside};
          },{images:[unclipFocused,unclipIdle,clipFocused,clipIdle].map(b=>b.toString('base64')),bounds:before,crop});
          if(evidence&&control.name==='text'&&theme==='light'){
            mkdirSync(evidence,{recursive:true});writeFileSync(path.join(evidence,`clipped-${engine.name()}-${client}.png`),clipFocused);writeFileSync(path.join(evidence,`unclipped-${engine.name()}-${client}.png`),unclipFocused);
          }
          assert.ok(sample.paint.outside>10, 'external halo is actually painted: '+JSON.stringify(sample));
          assert.equal(sample.paint.clippedOutside,0,'a hard crop at the field edge suppresses the external halo');
          assert.ok(sample.paint.clippedInside>10 && sample.paint.inside>10, 'the inner paint survives a hard crop');
        }
        assert.deepEqual([focused.outline,focused.width,focused.offset],['solid',1,-1],JSON.stringify(sample));
        assert.match(focused.shadow,/0px 0px 0px 3px/,JSON.stringify(sample));
        assert.equal(focused.shadow.split(/, (?=rgba?\()/)[0].includes('inset'),false,JSON.stringify(sample));
        if(['form','div','label'].includes(control.owner)){
          assert.deepEqual(await field.evaluate(n=>[n===document.activeElement,getComputedStyle(n).outlineStyle,getComputedStyle(n).boxShadow]),
            [true,'none','none'],'only the shell draws the indicator for '+control.name);
        }
      }
    }
  });

// Solid fills and checked boxes share the line's own color, and a light line at a
// fill's edge merges with a light page. Count painted pixels that differ from what
// they cover and are not connected to the surface around the control.
for(const engine of [chromium,webkit])for(const client of ['desktop','remote'])test(
  `${engine.name()} ${client} focus lines stand apart from their fill and the page`,{timeout:60000},async t=>{
    const browser=await engine.launch();t.after(()=>browser.close());
    const page=await browser.newPage({viewport:{width:393,height:500}});
    await page.route('http://focus-components.test/**',route=>new URL(route.request().url()).pathname==='/accent-palette.css'
      ?route.fulfill({path:path.resolve('static/accent-palette.css'),contentType:'text/css'}):route.abort());
    const remote=client==='remote';
    await page.setContent(`<html ${remote?'data-ui-client="remote"':'data-host-platform="desktop"'}><head><base href="http://focus-components.test/"></head><body><aside id="focus-probe"></aside></body></html>`);
    for(const file of [remote?'remote.css':'styles.css','source-removal.css','ui-surfaces.css'])await page.addStyleTag({path:path.resolve('static',file)});
    await page.addStyleTag({content:'#focus-probe{position:fixed;left:40px;top:60px;padding:20px;background:var(--panel-strong,var(--panel))}#focus-probe *{transition:none!important}'});
    const controls=[
      ['primary','<button class="primary-button action-primary">Save</button>'],
      ['selected track','<button class="audio-variant-button active">Track</button>'],
      ['checked row','<label class="selection-option"><input type="checkbox" checked></label>'],
      ['checked choice','<label class="selection-option"><input type="radio" checked></label>'],
      ['checked source','<input type="checkbox" class="source-checkbox" checked style="position:static">'],
      ...(remote?[['muted','<div id="remote-volume-panel"><button class="remote-mute-button is-muted">Mute</button></div>'],
        ['play','<div class="player-control-row"><button class="primary-button player-transport-button player-play-toggle is-paused">Play</button></div>']]:[
        ['muted','<button class="volume-mute-button is-muted">Mute</button>'],
        ['add song','<form class="add-form compact-form"><button type="submit">Add</button></form>'],
        ['stage controls','<button class="stage-controls-toggle">Controls</button>'],
        ['add user','<form class="session-user-form"><button type="submit">Add</button></form>']]),
    ];
    for(const theme of ['light','dark','blue'])for(const [name,html] of controls){
      await page.evaluate(({theme,html})=>{document.documentElement.dataset.theme=theme;document.getElementById('focus-probe').innerHTML=html;},{theme,html});
      const target=page.locator('#focus-probe :is(button,input)'),box=await target.boundingBox();
      const clip={x:Math.floor(box.x)-6,y:Math.floor(box.y)-6,width:Math.ceil(box.width)+12,height:Math.ceil(box.height)+12};
      const idle=await page.screenshot({clip});
      await page.keyboard.press('Tab');
      if(!await target.evaluate(node=>node===document.activeElement))await target.focus();
      const focused=await page.screenshot({clip});
      const visible=await page.evaluate(async({images,size})=>{
        const data=[];
        for(const source of images){const image=new Image();image.src='data:image/png;base64,'+source;await image.decode();const canvas=document.createElement('canvas');canvas.width=image.width;canvas.height=image.height;const context=canvas.getContext('2d');context.drawImage(image,0,0);data.push(context.getImageData(0,0,canvas.width,canvas.height).data);}
        const light=(pixels,index)=>[.2126,.7152,.0722].reduce((sum,weight,channel)=>{const value=pixels[index+channel]/255;return sum+weight*(value<=.03928?value/12.92:((value+.055)/1.055)**2.4);},.05);
        const differ=(first,second)=>Math.max(first,second)/Math.min(first,second);
        const before=[],after=[];for(let index=0;index<data[0].length;index+=4){before.push(light(data[0],index));after.push(light(data[1],index));}
        const outside=new Set([0]),pending=[0];
        while(pending.length){
          const at=pending.pop(),x=at%size.width;
          for(const next of [x?at-1:-1,x<size.width-1?at+1:-1,at-size.width,at+size.width]){
            if(next>=0&&next<after.length&&!outside.has(next)&&differ(after[next],after[0])<1.3){outside.add(next);pending.push(next);}
          }
        }
        return after.filter((value,at)=>!outside.has(at)&&differ(before[at],value)>=1.8).length;
      },{images:[idle,focused].map(image=>image.toString('base64')),size:clip});
      assert.ok(visible>=box.width+box.height,`${theme} ${name}: ${visible} contrasting pixels around ${Math.round(box.width)}x${Math.round(box.height)}`);
    }
  });

test('diagnostic export tools fit the phone and require Android bridge support in both stylesheets', async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  const html = readFileSync('static/index.html','utf8');
  const row = html.slice(html.indexOf('<div class="cache-panel-row diagnostic-panel-row">'),html.indexOf('<div class="cache-panel-row cache-panel-subrow" id="performance-diagnostics-row"'));
  const app = readFileSync('static/app.js','utf8');
  const setup = app.slice(app.indexOf('async function setupDiagnosticsButtons()'),app.indexOf('async function copyDiagnosticsMarkdown()'));
  const {languages} = JSON.parse(readFileSync('static/i18n.json','utf8'));
  for (const prefix of ['', 'compat83/']) {
    for (const [platform, supported] of [['desktop',false], ['ios',false], ['android',false], ['android',true]]) {
      const width = platform === 'desktop' ? 700 : 360;
      await page.setViewportSize({width,height:640});
      await page.setContent('<html data-native-host="true" data-host-platform="'+platform+'" data-host-layout="'+
        (platform === 'desktop' ? 'desktop' : 'portrait')+'"><body><main id="android-settings-slot">'+
        '<section class="settings-section-card">'+row+'</section></main></body></html>');
      for (const stylesheet of ['styles.css','host-layout.css','ui-surfaces.css']) {
        await page.addStyleTag({path:path.resolve('static',prefix,stylesheet)});
      }
      await page.evaluate(({supported,strings}) => {
        window.t = key => strings[key];
        for (const node of document.querySelectorAll('[data-i18n]')) node.textContent = t(node.dataset.i18n);
        window.elements = Object.fromEntries(['Copy','Text','Package'].map(name => ['diagnostic'+name+'Button',
          document.querySelector('#diagnostic-'+name.toLowerCase()+'-button')]));
        window.copyDiagnosticsMarkdown = window.downloadDiagnosticsPackage = () => {};
        window.BilikaraAndroidPlatform = {environment:async()=>({diagnostics_export:supported}),shareDiagnostics(){},copyDiagnostics(){}};
        document.querySelector('#webview-diagnostics-button').hidden = document.documentElement.dataset.hostPlatform !== 'android';
      }, {supported,strings:languages.en});
      await page.addScriptTag({content:setup});
      await page.evaluate(() => setupDiagnosticsButtons());
      for (const [id,visible] of [['copy',true],['text',supported],['package',platform === 'desktop' || supported]]) {
        const button = page.locator('#diagnostic-'+id+'-button');
        assert.equal(await button.isVisible(),visible,prefix+platform+id);
        if (visible && supported) {
          const bounds = await button.boundingBox();
          assert.equal(bounds.height,32);
          assert.ok(bounds.x >= 0 && bounds.x+bounds.width <= width);
        }
      }
    }
  }
});
