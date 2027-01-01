// Render the shipped selectors and click handlers. Rust tests independently
// qualify cache admission, immutable publication and playback-program ownership.
import assert from 'node:assert/strict';
import vm from 'node:vm';
import {readFileSync,mkdirSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium,webkit} from 'playwright';
import {publicRemoteProjectionSource} from './frontend_contract_support.mjs';
const root=path.resolve(import.meta.dirname,'..');
const source=name=>readFileSync(path.join(root,'static',name),'utf8');
const slice=(s,start,end)=>{const a=s.indexOf(start),b=s.indexOf(end,a);assert.ok(a>=0&&b>a);return s.slice(a,b);};

for (const remote of [false, true]) test(`360px ${remote ? 'Remote' : 'Host'} binding keeps durl extraction silent and hints only blocked or unknown parts`,
  {skip:process.platform !== 'linux', timeout:30000}, async t => {
    const browser = await chromium.launch({args:['--disable-gpu']});
    t.after(() => browser.close());
    const page = await browser.newPage({viewport:{width:360,height:800},hasTouch:true,reducedMotion:'reduce'});
    const html = source(remote ? 'remote.html' : 'index.html');
    const id = remote ? 'binding-sheet' : 'binding-modal';
    await page.setContent('<!doctype html><html data-host-layout="portrait" data-host-platform="android"><body></body></html>');
    await page.evaluate(({html,id}) => {
      const dialog = new DOMParser().parseFromString(html, 'text/html').getElementById(id);
      document.body.append(dialog);
      dialog.classList.remove('hidden');
      dialog.classList.add('is-open');
      dialog.setAttribute('aria-hidden','false');
      document.querySelector('#binding-sheet-audio-options-wrap')?.classList.remove('hidden');
    },{html,id});
    for (const name of ['accent-palette.css',remote?'remote.css':'styles.css',...(remote?[]:['host-layout.css']),'ui-surfaces.css']) {
      await page.addStyleTag({content:source(name).replace(/@import[^;]+;/g,'')});
    }
    await page.addScriptTag({content:source('part-selector.js')});
    await page.addScriptTag({content:slice(source(remote?'remote.js':'app.js'),'function renderBindingOption(',remote?'function currentBindingSelection(':'function openBindingModal(')});
    await page.addScriptTag({content:remote ? slice(source('remote.js'),'function formatPlaybackClockSeconds(','function playbackProgressRatio(')
      : slice(source('app.js'),'function formatDurationSeconds(','function escapeRegExpText(')});
    // The Host's cache-progress detail keeps naming the extracted track.
    if (!remote) await page.addScriptTag({content:slice(source('app.js'),'function normalizedCacheDownloadTracks(','function hostCacheDetailTextForItem(')
      +'\nfunction formatBytes(value){return value+" B";}'});
    const {languages} = JSON.parse(source('i18n.json'));
    for (const strings of Object.values(languages)) {
      assert.equal(strings['binding.durl'], undefined, 'the retired durl hint has no catalog entry');
      const result = await page.evaluate(({strings,remote}) => {
        window.t = (key,values) => (strings[key] || key).replace('{page}', values?.page);
        const root = document.querySelector('#binding-audio-options, #binding-sheet-audio-options');
        root.replaceChildren(...['dash','durl','unavailable','unknown'].map((audio_source,i) =>
          renderBindingOption('checkbox','binding-audio-page',{page:i+1,part:'Karaoke',duration:100,audio_source},false)));
        const [dash,off,blocked,unknown] = root.children;
        const pending = unknown.querySelector('.part-audio-hint');
        const hidden = pending.hidden;
        unknown.querySelector('input').click();
        const extracting = {item_incarnation_id:'test',cache_status:'downloading',
          cache_download_tracks:[{key:'audio-p2',label:'音轨P2',audio_extraction_page:2,current_bytes:5,target_bytes:10}]};
        return {dash:!!dash.querySelector('.part-audio-hint'),durl:!!off.querySelector('.part-audio-hint'),
          part:off.textContent.includes('P2'),length:off.querySelector('[data-duration-seconds]').textContent,selectable:!!off.querySelector('input:not([disabled])'),
          notifier:'notifyExtraction' in BilikaraPartSelector,
          blocked:blocked.querySelector('.part-audio-hint').textContent,
          conditional:hidden && !pending.hidden,
          status:BilikaraPartSelector.extractionMessage('P2 [durl_extract]'),
          trackLine:remote ? null : cacheTrackDetailTextForItem(extracting).split('\n')[1],
          failure:BilikaraPartSelector.extractionMessage('缓存失败: P2 [durl_segmented]'),
          fits:[pending,blocked,off].every(n => n.clientWidth>0 && n.scrollWidth<=n.clientWidth+1
            && n.getBoundingClientRect().left>=0 && n.getBoundingClientRect().right<=360)};
      },{strings,remote});
      const extract = strings['cache.durl_extract'].replace('{page}','2');
      assert.deepEqual(result,{dash:false,durl:false,part:true,length:'1:40',selectable:true,notifier:false,
        blocked:strings['binding.unavailable'],conditional:true,status:extract,
        trackLine:remote ? null : `${extract}${strings['cache.colon']}5\u00a0B / 10\u00a0B`,
        failure:strings['cache.durl_segmented'].replace('{page}','2'),fits:true});
    }
  });

for(const engine of [chromium,webkit])for(const [platform,width] of [['desktop',1000],['android',393],['ios',393],['remote',393],['internet',393]])test(`${engine.name()} ${platform} part cache keeps labels and nodes until verified ready`,{timeout:30000,skip:process.platform!=='linux'&&!(platform==='internet'&&process.platform==='win32'&&engine===chromium)},async t=>{
  const remote=platform==='remote'||platform==='internet',code=source(remote?'remote.js':'app.js');
  const browser=await engine.launch(engine===chromium?{args:['--disable-gpu']}:{});t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width,height:800},hasTouch:platform!=='desktop',reducedMotion:'reduce'}),errors=[];
  page.setDefaultTimeout(5000);
  page.on('pageerror',e=>errors.push(e.message));
  page.on('console',message=>{if(message.type()==='error')errors.push(message.text());});
  await page.setContent('<title>bilikara part cache fixture</title><main id="panel"><video id="media"></video><div id="body"><div id="anchor"><div id="bar"></div><button id="toggle"></button></div></div><div id="popover" hidden></div><div id="backdrop" hidden></div></main>');
  assert.equal(page.url(),'about:blank');assert.equal(await page.title(),'bilikara part cache fixture');
  await page.locator('#toggle').evaluate((n,remote)=>{if(remote)n.remove();else n.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>';},remote);
  await page.locator('#anchor').evaluate(anchor=>anchor.insertAdjacentHTML('afterend','<p id="audio-variant-cast-status" role="status" hidden></p>'));
  for(const file of ['accent-palette.css',remote?'remote.css':'styles.css',...(remote?[]:['host-layout.css']),'ui-surfaces.css'])await page.addStyleTag({content:source(file).replace(/@import[^;]+;/g,'')});
  await page.addStyleTag({content:'body{margin:0;padding:20px}#panel{position:relative;height:740px;max-width:640px;margin:auto}#body{padding-top:250px}#anchor{width:100%}#bar{margin:0}#popover{box-sizing:border-box}#media{display:none}#backdrop{pointer-events:none}'});
  await page.addScriptTag({path:path.join(root,'static/local-video-playback.js')});
  await page.addScriptTag({path:path.join(root,'static/part-selector.js')});
  if(platform==='internet'){
    await page.addScriptTag({content:publicRemoteProjectionSource(source('remote-transport-client.js'))+'\nfunction identitySessionId(){return "fixture";}'});
  }
  await page.evaluate(({platform,remote})=>{
    // The extracted partOptionsForItem uses this binding on both full pages.
    window.localVideo=window.BilikaraLocalVideoPlayback;
    document.documentElement.dataset.hostPlatform=platform;
    document.documentElement.dataset.hostLayout=['android','ios'].includes(platform)?'portrait':'landscape';
    const el=id=>document.getElementById(id);
    el('bar').className='audio-variant-bar';el('anchor').className='audio-variant-anchor';el('popover').className='audio-variant-popover';if(el('toggle'))el('toggle').className='audio-variant-toggle';
    window.elements={audioVariantBar:el('bar'),audioVariantAnchor:el('anchor'),audioVariantToggle:el('toggle'),audioVariantPopover:el('popover'),audioVariantBackdrop:el('backdrop'),playbackSheetPanel:el('panel'),playbackSheetBody:el('body')};
    const item={id:'song',item_incarnation_id:'fixture-incarnation',cache_status:'ready',video_media_url:'/media/original/video.mp4',selected_audio_variant_id:'p1_main',available_pages:Array.from({length:20},(_,i)=>i+1),available_parts:['P1 原声','P2 伴奏',...Array.from({length:18},(_,i)=>`P${i+3} 其他音轨`)],available_durations:Array(20).fill(120),selected_pages:[1],audio_variants:[{id:'p1_main',label:'P1 原声',page:1,audio_url:'/media/original/audio1.m4a'}]};
    window.state={data:{current_item:item,playlist:[],playback_mode:'local',audio_supplements:{}},language:'zh',audioVariantBarRenderSignature:'',audioVariantBarItemId:'',audioVariantBarExpanded:false,audioVariantSwitchInFlight:false,audioVariantSwitchUnlockAt:0,hostPlaybackSession:{video:el('media'),audio:{},logicalPlayIntent:true}};
    window.originalItem=structuredClone(item);
    window.t=k=>k;window.audioVariantSwitchLocked=()=>false;window.audioVariantSwitchDebounceMs=500;window.audioVariantRequestTimeoutMs=8000;
    window.setClassToggle=(n,k,v)=>n?.classList.toggle(k,v);window.stageControlsAreInline=()=>true;
    window.closeCacheAdvancedInfo=window.setRemoteQrPinned=window.schedulePersistentStageMeasurement=window.scheduleAudioVariantSwitchUnlock=()=>{};
    window.playbackCssPixels=v=>parseFloat(v)||0;window.frontendPlaybackMode=()=> 'local';window.isCurrentHostPlaybackSession=()=>true;
    window.requests=[];window.messages=[];window.setAppMessage=window.setFormMessage=(message,error)=>messages.push({message,error});
    window.savedMedia=el('media');
    window.apiPostExactStateCommand=async(url,body)=>{
      requests.push({url,body});
      if(url==='/api/cache/audio'){
        if(window.failCache)throw new Error('fixture failure');
        await new Promise(resolve=>{window.finishCache=resolve;});
      }else if(url==='/api/player/audio-variant'){
        if(window.rejectSelection)throw Object.assign(new Error("Audio track changes require L1 output"),{status:409,code:"cast_command_unsupported"});
        state.data.current_item.selected_audio_variant_id=body.variant_id;
      }
      else throw new Error('Unexpected endpoint');
      return {commandApplied:true,snapshotAccepted:true};
    };
  },{platform,remote});
  await page.addScriptTag({content:slice(code,'function audioVariantsForItem',remote?'function audioVariantSwitchLocked':'function selectedVideoUrlForItem')});
  await page.addScriptTag({content:remote?slice(code,'function audioVariantPopover()','function boundedRemoteVolumePercent'):slice(code,'function preferredAudioVariantPopoverDirection','function renderAvSyncControls')});
  if(!remote)await page.addScriptTag({content:slice(code,'function networkOutputOwnsPlayback()','function syncMediaOutputComponents')});
  await page.addScriptTag({content:slice(code,'async function handleAudioVariantSelection','elements.audioVariantBar.addEventListener("click", handleAudioVariantSelection)')});
  await page.evaluate(()=>{
    window.render=()=>renderAudioVariantBar(state.data.current_item,'local');
    elements.audioVariantBar.addEventListener('click',handleAudioVariantSelection);elements.audioVariantPopover.addEventListener('click',handleAudioVariantSelection);render();
  });
  await page.evaluate(()=>new Promise(requestAnimationFrame));
  const button=page.locator('#bar [data-page="2"]');
  assert.equal(await button.textContent(),'P2 伴奏');assert.equal(await button.isEnabled(),true);
  assert.equal(await button.evaluate(n=>getComputedStyle(n).borderStyle),'dashed');
  assert.equal(await button.evaluate(n=>getComputedStyle(n,'::after').content),'none');
  await page.evaluate(() => { state.data.current_item.cache_status = 'downloading'; render(); });
  assert.equal(await button.isDisabled(), true);
  assert.equal(await button.getAttribute('aria-busy'), null);
  assert.equal(await button.getAttribute('aria-description'), 'player.partCacheNeedsCurrent');
  assert.equal(await button.evaluate(n => getComputedStyle(n).cursor), 'not-allowed');
  await button.evaluate(n => n.click());
  await page.evaluate(() => BilikaraPartSelector.cacheAudio({
    item: state.data.current_item, page: 2, snapshot: state.data,
    post: apiPostExactStateCommand, refresh: render, reportError: setAppMessage,
  }));
  assert.equal(await page.evaluate(() => requests.length), 0, 'initial caching admits no supplementary request');
  await page.evaluate(() => { state.data.current_item.cache_status = 'ready'; render(); });
  await page.evaluate(()=>setAudioVariantPopoverOpen(true));
  await page.locator('#popover [data-page="2"]').click();
  await page.evaluate(()=>{window.savedPart=document.querySelector('#bar [data-page="2"]');savedPart.click();});
  assert.equal(await page.evaluate(()=>requests.length),1);
  assert.deepEqual(await page.evaluate(()=>requests[0]),{url:'/api/cache/audio',body:{item_id:'song',expected_item_incarnation_id:'fixture-incarnation',page:2}});
  const otherPart = page.locator('#popover [data-page="3"]');
  assert.equal(await button.getAttribute('aria-description'), 'player.partCacheRequested');
  assert.equal(await otherPart.getAttribute('aria-description'), 'player.partCacheAnother');
  assert.equal(await otherPart.evaluate(n => getComputedStyle(n).cursor), 'not-allowed');
  assert.equal(await button.evaluate(n => getComputedStyle(n).cursor), 'progress');
  await page.evaluate(() => {
    state.data.audio_supplements.song = {item_incarnation_id:'fixture-incarnation',page:2,status:'queued'};
    render();
  });
  assert.equal(await button.getAttribute('aria-description'), 'player.partCacheQueued');
  assert.equal(await button.getAttribute('aria-busy'), 'true');
  for(const progress of [10,25,55])await page.evaluate(progress=>{state.data.audio_supplements.song={item_incarnation_id:'fixture-incarnation',page:2,status:'downloading',progress,ready:null};render();},progress);
  await page.waitForFunction(()=>document.querySelector('#bar [data-page="2"]').style.getPropertyValue('--audio-cache-progress')==='55%');
  assert.equal(await page.evaluate(()=>document.querySelector('#bar [data-page="2"]')===savedPart),true);
  assert.equal(await button.textContent(),'P2 伴奏');assert.equal(await button.isEnabled(),false);
  assert.equal(await button.getAttribute('aria-description'), 'player.partCacheDownloading');
  await page.evaluate(() => {
    const previous = window.t;
    window.t = (key, args) => key === 'cache.durl_extract' ? 'Extract P' + args.page : previous(key);
    state.data.audio_supplements.song.message = 'P2 [durl_extract]';
    render(); render();
    window.t = previous;
  });
  assert.equal(await button.getAttribute('aria-description'), 'Extract P2', 'the busy part still names its extraction status');
  assert.deepEqual(await page.evaluate(() => messages.filter(m => m.message === 'Extract P2')), [], 'routine extraction raises no toast');
  assert.equal(await button.getAttribute('aria-busy'), 'true');
  const fill=await button.locator('.audio-part-progress').boundingBox(),bounds=await button.boundingBox();
  assert.ok(fill.width>bounds.width*.50&&fill.width<bounds.width*.60,'the fill reflects the actual 55 percent progress');
  assert.equal(await button.evaluate(n=>getComputedStyle(n).overflow),'hidden','progress stays inside the rounded pill');
  assert.equal(await page.evaluate(()=>state.audioVariantBarExpanded),true);
  const evidence=process.env.BILIKARA_PART_CACHE_EVIDENCE;
  if(evidence){mkdirSync(evidence,{recursive:true});await page.screenshot({path:path.join(evidence,`${platform}-${engine.name()}-progress.png`)});await page.locator('#bar').screenshot({path:path.join(evidence,`${platform}-${engine.name()}-bar-progress.png`)});}
  await page.evaluate(platform=>{
    state.data.audio_supplements.song.status='ready';state.data.audio_supplements.song.progress=100;
    state.data.audio_supplements.song.ready={audio_variants:[...state.data.current_item.audio_variants,{id:'p2_extra',label:'P2 伴奏',page:2,audio_url:'/media/candidate/audio2.m4a'}]};
    if(platform==='internet'){
      const wire=structuredClone(state.data);
      delete wire.current_item.video_media_url;
      for(const variant of [...wire.current_item.audio_variants,...wire.audio_supplements.song.ready.audio_variants])delete variant.audio_url;
      state.data=localState(wire);
    }
    finishCache();render();
  },platform);
  await button.waitFor({state:'visible'});await page.waitForFunction(()=>!document.querySelector('#bar [data-page="2"]').disabled);
  // The files of the new part include copies of the song's own tracks under the same ids. The song keeps its own.
  if(platform!=='internet')assert.deepEqual(await page.evaluate(()=>{
    const item=state.data.current_item,task=state.data.audio_supplements.song,ready=task.ready,own={id:variantIdForLabel(1,item.available_parts[0],0),page:1,audio_url:'/media/original/own.m4a'};
    task.ready={audio_variants:[{...own,audio_url:'/media/candidate/copy.m4a'},...ready.audio_variants.filter(variant=>variant.id==='p2_extra')]};
    const parts=partOptionsForItem({...item,audio_variants:[own]});
    task.ready=ready;
    return parts.slice(0,2).map(part=>part.audio_url);
  }),['/media/original/own.m4a','/media/candidate/audio2.m4a']);
  assert.equal(await button.textContent(),'P2 伴奏');assert.equal(await button.evaluate(n=>getComputedStyle(n).borderStyle),'solid');
  if(evidence){await page.screenshot({path:path.join(evidence,`${platform}-${engine.name()}-ready.png`)});await page.locator('#bar').screenshot({path:path.join(evidence,`${platform}-${engine.name()}-bar-ready.png`)});}
  assert.equal(await page.evaluate(()=>state.data.current_item.selected_audio_variant_id),'p1_main');
  assert.equal(await page.evaluate(()=>state.data.playlist.length),0);
  assert.equal(await page.evaluate(()=>document.getElementById('media')===savedMedia),true);
  for (const mode of ['file_required', 'pending', 'remux']) {
    await page.evaluate(mode=>{
      state.data.media_output={target:'cast',audio_track_switch:mode};
      render();
    },mode);
    assert.equal(await button.isEnabled(),mode==='remux',`track availability follows ${mode}`);
    assert.equal(await button.getAttribute('aria-description'),mode==='remux'?'cast.trackRemux':`cast.error.cast_track_${mode}`);
    const status=page.locator('#audio-variant-cast-status');
    assert.equal(await status.isVisible(),mode==='file_required','a disabled button alone says that something else runs');
    assert.equal(await status.textContent(),mode==='file_required'?'cast.error.cast_track_file_required':'');
    assert.equal(await page.evaluate(()=>state.data.current_item.selected_audio_variant_id),'p1_main');
  }
  await page.locator('#popover [data-page="2"]').click();
  await page.waitForFunction(()=>state.data.current_item.selected_audio_variant_id==='p2_extra');
  assert.equal(await page.evaluate(()=>requests.filter(r=>r.url==='/api/player/audio-variant').length),1);
  assert.deepEqual(await page.evaluate(()=>messages.filter(m=>m.error)),[]);
  const {languages}=JSON.parse(source('i18n.json'));
  for(const language of ['zh','en','ja']){
    const strings=languages[language];
    await page.evaluate(strings=>{
      window.t=k=>strings[k]||k;
      state.data.media_output={target:'cast',audio_track_switch:'switching'};
      render();
    },strings);
    const status=page.locator('#audio-variant-cast-status');
    assert.equal(await status.isVisible(),false);
    assert.equal(await button.getAttribute('aria-description'),strings['cast.trackSwitching']);
    assert.equal(await button.isEnabled(),false);
    await page.evaluate(()=>{
      state.data.media_output={target:'cast',audio_track_switch:'remux',last_error:'cast_track_no_delivery'};
      render();
    });
    assert.equal(await status.isVisible(),true);
    assert.equal(await status.textContent(),strings['cast.error.cast_track_no_delivery']);
    assert.equal(await button.isEnabled(),true);
    const guidance=languages[language]['cast.error.trackSwitchUnsupported'];
    assert.ok(guidance);
    await page.evaluate(guidance=>{
      window.t=k=>k==='cast.error.trackSwitchUnsupported'?guidance:k;
      window.rejectSelection=true;
      state.audioVariantSwitchUnlockAt=0;
      setAudioVariantPopoverOpen(true);
    },guidance);
    await page.locator('#popover [data-page="1"]').click();
    await page.waitForFunction(text=>messages.some(m=>m.error&&m.message===text),guidance);
    assert.equal(await page.evaluate(()=>state.data.current_item.selected_audio_variant_id),'p2_extra');
    assert.equal(await page.evaluate(()=>state.audioVariantSwitchInFlight),false);
  }
  await page.evaluate(()=>{
    window.rejectSelection=false;messages.length=0;window.t=k=>k;
    state.data.current_item=structuredClone(originalItem);
    state.data.audio_supplements.song.item_incarnation_id='retired-incarnation';
    render();
  });
  assert.equal(await button.evaluate(n=>getComputedStyle(n).borderStyle),'dashed','old-incarnation candidates are ignored');
  await page.evaluate(()=>{state.data.audio_supplements={};window.failCache=true;setAudioVariantPopoverOpen(true);});
  await page.locator('#popover [data-page="2"]').click();
  await page.waitForFunction(()=>messages.some(m=>m.error));
  assert.equal(await button.isEnabled(),true,'failed admission releases the pill for retry');
  assert.equal(await button.getAttribute('aria-busy'),null);
  assert.equal(await button.textContent(),'P2 伴奏');
  await page.evaluate(()=>{
    window.failCache=false;messages.length=0;
    state.data.audio_supplements.song={item_incarnation_id:'fixture-incarnation',cache_attempt_token:20,page:2,status:'failed',progress:null,ready:null,message:'P2: media access forbidden (HTTP 403)'};
    render();render();
  });
  assert.equal(await button.getAttribute('data-audio-cache'),'failed','worker failure must remain visible after the spinner stops');
  assert.equal(await button.getAttribute('title'),'P2 伴奏: cache.refused','the reason is put in the reader\'s language');
  assert.equal(await button.isEnabled(),true,'a terminal failure allows an explicit retry');
  assert.equal(await button.getAttribute('aria-busy'),null);
  assert.equal(await page.evaluate(()=>messages.filter(m=>m.error).length),1,'one failure notification per attempt, despite progress paints');
  await page.evaluate(()=>{state.data.audio_supplements.song.cache_attempt_token=21;render();});
  assert.equal(await page.evaluate(()=>messages.filter(m=>m.error).length),2,'a new failed retry reports its reason even if its queued frame was not observed');
  await page.evaluate(()=>{state.data.audio_supplements.song.item_incarnation_id='retired-incarnation';render();});
  assert.equal(await button.getAttribute('data-audio-cache'),'','retired failures cannot mark the next incarnation');
  assert.deepEqual(errors,[]);
});

test('The waiting picture shows the download speed of the last five seconds behind the total', () => {
  const {languages} = JSON.parse(source('i18n.json')), strings = languages['zh-CN'] || languages.zh;
  const page = vm.createContext({performance:{now:() => 0}, redraws:0, window:{clearTimeout() {}, setTimeout(run, ms) { page.look = {run, ms}; return 1; }},
    hostCacheDetailTextForItem:() => 'now', elements:{playerFrame:{querySelector:() => page.hint}}, hint:{}, state:{cacheSpeed:null, data:{current_item:{cache_status:'downloading'}}},
    renderCurrentPresentationScene() { page.redraws++; }, publishPresentationOutputState() {}, publishCastOverlay() {},
    t:(key, values) => strings[key].replace('{speed}', values?.speed)});
  vm.runInContext(slice(source('app.js'), 'function normalizedCacheDownloadTracks(', 'function hostCacheDetailTextForItem(')
    + slice(source('app.js'), 'function formatBytes(', '\n}') + '\n}', page);
  const mib = 1024 * 1024;
  const at = (seconds, video, audio, id = 'a') => page.cacheSpeedLabelForItem({id, cache_download_tracks:[
    {current_bytes:video * mib, target_bytes:20 * mib}, {current_bytes:audio * mib, target_bytes:0}]}, seconds * 1000);
  assert.equal(at(0, 0, 0), '');
  assert.equal(at(1, 2, 1), '', 'the first second says nothing yet');
  assert.equal(at(2, 4, 2), '（3.0\u00a0MB/s）', 'both tracks count');
  for (let second = 3; second <= 10; second++) at(second, 4 + (second - 2) * .5, 2);
  assert.equal(at(10, 8, 2), '（512\u00a0KB/s）', 'an earlier speed is forgotten');
  assert.equal(page.look.ms, 1200);
  page.look.run();
  assert.deepEqual([page.redraws, page.hint.textContent], [1, 'now'], 'the page looks again when no snapshot comes');
  assert.equal(at(12.5, 8, 2), '（279\u00a0KB/s）', 'a silent download slows down');
  assert.equal(at(15, 8, 2), '（0\u00a0KB/s）');
  assert.equal(at(16, 1, 2), '', 'another attempt begins anew');
  at(17, 2, 2);
  assert.equal(at(18, 3, 2, 'b'), '', 'and so does another song');
  page.state.data.current_item.cache_status = 'ready';
  page.look.run();
  assert.equal(page.redraws, 1);
  assert.equal(page.state.cacheSpeed, null);
});
