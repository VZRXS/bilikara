import {assertFocusBoundary} from './browser/focus_boundary.mjs';
// The device dialog with its receiver rows.
import assert from 'node:assert/strict';
import test from 'node:test';
import vm from 'node:vm';
import {chromium} from 'playwright';
import {openManage,idle,dictionary,appSection,read} from './cast_browser_support.mjs';

for(const [width,platform] of [[700,'desktop'],[360,'android']])test(`Host problem report waits in a quiet row and stays guarded on ${platform}`,async t=>{
  const page=await openManage(t,{width,platform});
  const mark=page.locator('#cast-mark-problem'),row=page.locator('#cast-trouble');
  assert.equal(await row.isVisible(),false);
  await page.evaluate(()=>fixture.update({cast:{connected:true,generation:2,phase:'active',owns_playback:true},cast_connection:{connected:true}}));
  for(const language of ['zh','en','ja']){
    await page.evaluate(value=>fixture.language(value),language);
    // One line of secondary text at the end of the view; the action is inside.
    const summary=row.locator('summary');
    assert.equal(await summary.innerText(),dictionary[language]['cast.trouble']);
    assert.equal(await mark.isVisible(),false);
    const [line,devices]=await Promise.all([summary.boundingBox(),page.locator('#cast-devices').boundingBox()]);
    assert.ok(line.y>=devices.y+devices.height&&line.height===44,JSON.stringify({line,devices}));
    await summary.click();
    assert.equal(await mark.innerText(),dictionary[language]['cast.markProblem']);
    const box=await mark.boundingBox();
    assert.ok(box.height===44&&box.x>=0&&box.x+box.width<=width,JSON.stringify(box));
    if(language!=='ja')await summary.click();
  }
  await mark.click();
  await mark.evaluate(node=>node.click());
  await page.evaluate(()=>fixture.update({cast:{phase:'recovering',connected:false}}));
  assert.equal(await mark.isDisabled(),true);
  assert.equal(await mark.getAttribute('aria-busy'),'true');
  assert.equal(await mark.innerText(),dictionary.ja['cast.working']);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/cast/mark-problem',payload:{}}]);
  await page.evaluate(()=>fixture.resolve({accepted:true,output:2}));
  await idle(page,'#cast-mark-problem');
  assert.equal(await mark.isEnabled(),true);
  assert.equal(await mark.innerText(),dictionary.ja['cast.markProblem']);
  assert.equal(await page.evaluate(()=>fixture.messages.at(-1)),dictionary.ja['cast.problemMarked']);
  await mark.click();
  await page.evaluate(()=>fixture.reject('cast_report_unavailable'));
  await idle(page,'#cast-mark-problem');
  assert.equal(await mark.isEnabled(),true);
  assert.equal(await mark.innerText(),dictionary.ja['cast.markProblem']);
});

test('portrait iOS and Android volume dialogs focus the close button',()=>{
  const source=read('volume-control.js');
  const open=source.slice(source.indexOf('    function openDialog()'),source.indexOf('    value.addEventListener("click", openDialog)'));
  for(const [hostPlatform,hostLayout,expected] of [['ios','portrait','close'],['android','portrait','close'],['ios','landscape','input'],['desktop','portrait','input']]){
    let focused;
    const opened=[];
    const noop=()=>{},control=key=>({setAttribute:noop,focus:()=>{focused=key;},select:noop});
    vm.runInNewContext(open+'\nopenDialog();',{
      document:{documentElement:{dataset:{hostPlatform,hostLayout}}}, dialog:{...control(),showModal:noop},
      input:control('input'),close:control('close'),value:control(),errorMessage:{},heading:{},reset:{},displayLabel:{},
      isRemote:false,unavailable:false,uiLease:0,openingPosition:0,draftDirty:false,
      toPosition:Number,getValue:()=>35,t:key=>key,setText:noop,inputValue:()=>35,manualResetDisabled:noop,
      bounded:Number,renderAutomatic:noop,position:noop,
      // The modal key dispatcher hooks passed by Remote (bind's `modal` option).
      modal:{opened:id=>opened.push(id)},
    });
    assert.equal(focused,expected,`${hostPlatform} ${hostLayout}`);
    assert.deepEqual(opened,['volume'],`${hostPlatform} ${hostLayout} reports the open editor to the dispatcher`);
  }
});

test('Host manual URL form allows only the scanner normalization before URL validation',async()=>{
  const source=read('cast-ui.js');
  const start=source.lastIndexOf('\n',source.indexOf('byId("cast-dlna-form")'))+1;
  const end=source.indexOf('  discoverButton.addEventListener',start);
  assert.ok(end>start);
  assert.ok(/<input type="url"[^>]* id="cast-dlna-url" required/.test(read('index.html')));
  const input={value:'',reportValidity(){return URL.canParse(this.value);}},calls=[];
  let handler,pendingAction;
  const form={addEventListener(_,listener){handler=listener;},reportValidity:()=>input.reportValidity()};
  const context={window:{},URL,document:{currentScript:null},
    byId:id=>({'cast-dlna-form':form,'cast-dlna-url':input}[id]),pending:false,opened:true,snapshot:{},active:()=>false,
    action:(_,run)=>{pendingAction=run();},stopScan(){},localLife:1,prepareLocal:async raw=>calls.push(raw),
  };
  vm.runInNewContext(read('ktv-scanner.js'),context);
  vm.runInNewContext(source.slice(start,end),context);
  const submit=async raw=>{
    input.value=raw;
    if(form.noValidate||form.reportValidity())handler({preventDefault(){}});
    await pendingAction;
  };
  await submit('not a URL');
  await submit('conn.dolphinstar.cn.example/Remote?token=fixture');
  assert.deepEqual(calls,[]);
  const bare='conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture';
  await submit(bare);
  assert.deepEqual(calls,[`https://${bare}`]);
});

test('native presentation snapshots keep one renderer owner and reject mismatched or stale counters',()=>{
  const normalize=vm.runInNewContext(appSection('const presentationModes =','function presentationPhaseRank(')+'normalizePresentationSession');
  const candidate={mode:'singleScreen',phase:'inactive',generation:1,playbackAuthority:'host',mediaRendererOwner:'host'};
  for(const [mode,owner]of [['singleScreen','host'],['localDualScreen','host'],['networkRenderer','networkRenderer']]){
    assert.equal(normalize({...candidate,mode,mediaRendererOwner:owner}).mediaRendererOwner,owner);
    assert.equal(normalize({...candidate,mode,mediaRendererOwner:owner==='host'?'networkRenderer':'host'}),null);
  }
  for(const patch of [{playbackAuthority:'controller'},{generation:-1},{generation:2**53},{lastAcceptedCommandSequence:1,lastAppliedCommandSequence:2}])assert.equal(normalize({...candidate,...patch}),null);
});

test('native player handback retains the observation sequence if receiver output never starts',()=>{
  const local={native:{},playbackGeneration:3,statusSequence:24};
  const state={hostPlaybackSession:local};
  let retirement;
  const render=appSection('function renderPlayer(', '  const retirement = state.localNativeRetirement || state.nativeDocumentRetirement;');
  vm.runInNewContext(render+'\n}\nrenderPlayer();',{
    state,handleRatingCurrentItemChange(){},networkOutputOwnsPlayback:()=>true,
    retireHostPlaybackSession(session,options){retirement={session,options};state.hostPlaybackSession=null;},
  });
  assert.deepEqual(JSON.parse(JSON.stringify(state.hostPlaybackSessionCarry)),{generation:3,statusSequence:24});
  assert.equal(retirement.session,local);
  assert.equal(retirement.options.releaseProgramOwnership,false,'AppState retains authority over the program');
});

test('Manage rows retain identity, preference conflicts retry once, and pending actions reject duplicates',async t=>{
  const page=await openManage(t),mode=page.locator('[data-cast-device="one"] [data-cast-choice="mode"]');
  await mode.selectOption('live');assert.equal(await mode.isDisabled(),true);assert.equal(await mode.getAttribute('aria-busy'),'true');
  await mode.dispatchEvent('change');assert.equal(await page.evaluate(()=>fixture.calls.length),1);
  assert.deepEqual(await page.evaluate(()=>fixture.calls[0].payload),{command:'cast.set_device_mode',device_key:'one',mode:'live',revision:5});
  await page.evaluate(()=>{window.row=document.querySelector('[data-cast-device="one"]');fixture.reject('cast_revision_conflict');});
  await page.waitForFunction(()=>fixture.calls.length===2);
  assert.equal(await page.evaluate(()=>fixture.calls[1].payload.revision),6);
  await page.evaluate(()=>fixture.reject('cast_revision_conflict'));await idle(page,'[data-cast-choice="mode"]');
  assert.equal(await page.evaluate(()=>fixture.refreshes()),2);
  assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.error.cast_revision_conflict']);
  assert.deepEqual(await page.evaluate(()=>state.recentDiagnosticErrors.at(-1)),
    {key:'cast.error.cast_revision_conflict',code:'cast_revision_conflict'});
  await page.evaluate(()=>fixture.update({cast:{position:12,renderers:[{device_key:'one',label:'Renamed'},{device_key:'three',label:'New'}]}}));
  assert.equal(await page.evaluate(()=>window.row===document.querySelector('[data-cast-device="one"]')),true);
  assert.equal(await page.locator('[data-cast-device="two"]').count(),0);
  assert.equal(await page.locator('[data-cast-compatibility-test]:visible').count(),0,'P10 backend capability is required');
  await page.locator('#cast-close').click();await page.locator('#cast-open').click();
  assert.equal(await page.locator('#cast-error').isVisible(),false);
});

test('the device list and the scan view are separate, and arrow keys change between them',async t=>{
  const page=await openManage(t),list=page.locator('#cast-device-list'),scan=page.locator('#ktv-host-assistance');
  const shown=async()=>[await list.isVisible(),await scan.isVisible(),await page.locator('[data-cast-view][aria-selected="true"]').getAttribute('id'),await page.locator('#cast-body').getAttribute('aria-labelledby')];
  assert.deepEqual(await shown(),[true,false,'cast-view-devices','cast-view-devices']);
  await page.locator('#cast-view-devices').focus();await page.keyboard.press('ArrowRight');
  assert.deepEqual(await shown(),[false,true,'cast-view-scan','cast-view-scan']);
  assert.equal(await page.evaluate(()=>document.activeElement.id),'cast-view-scan');
  assert.equal(await page.locator('#cast-dlna-entry').isVisible(),true,'an address can be entered in both views');
  await page.keyboard.press('Home');
  assert.deepEqual(await shown(),[true,false,'cast-view-devices','cast-view-devices']);
  // A connection that begins is shown in the list.
  await page.locator('#cast-view-scan').click();
  await page.evaluate(()=>fixture.update({cast:{phase:'connecting',busy:true}}));
  assert.equal((await shown())[2],'cast-view-devices');
});

test('the actions of the list are pills of one size at its right edge, in every theme',async t=>{
  for(const platform of ['desktop','android']){
    const page=await openManage(t,{platform,width:360});
    await page.evaluate(()=>fixture.update({cast:{authorization_required:[{device_key:'gated',address:'192.168.0.5:1234'}]}}));
    for(const theme of ['light','dark','blue']){
      const look=await page.evaluate(async theme=>{
        document.documentElement.dataset.theme=theme;
        await Promise.allSettled(document.getAnimations().map(a=>a.finished));
        return [...document.querySelectorAll('#cast-discover,[data-cast-connect],[data-cast-gated-scan]')].map(n=>{
          const r=n.getBoundingClientRect(),s=getComputedStyle(n),hit=getComputedStyle(n,'::before');
          return {right:r.right,look:[r.height,s.borderRadius,s.fontSize,s.fontWeight,s.backgroundColor,s.color,s.borderTopWidth],hit:r.height-2*(parseFloat(hit.top)||0)};
        });
      },theme);
      assert.equal(look.length,4);
      for(const item of look){assert.deepEqual(item.look,look[0].look,theme);assert.ok(Math.abs(item.right-look[0].right)<=1,JSON.stringify(look));assert.ok(item.hit>=44,'touch target');}
      assert.deepEqual(look[0].look.slice(0,4),[32,'999px','12px','700']);
    }
  }
});

test('one device at a time shows its options, each choice with its own help',async t=>{
  const page=await openManage(t),row=device=>page.locator(`[data-cast-device="${device}"]`);
  const open=()=>page.evaluate(()=>[...document.querySelectorAll('[data-cast-device]')].map(n=>[n.dataset.castDevice,n.querySelector('.cast-device-toggle').getAttribute('aria-expanded'),n.querySelector('.cast-device-options').getClientRects().length>0]));
  assert.deepEqual(await open(),[['one','true',true],['two','false',false]]);
  await row('two').locator('.cast-device-toggle').click();
  assert.deepEqual(await open(),[['one','false',false],['two','true',true]]);
  assert.equal(await row('two').locator('.cast-device-summary > span').first().innerText(),`${dictionary.zh['cast.mode.auto']} · ${dictionary.zh['cast.picture.pure']}`);
  for(const [key,label] of [['cast.delivery.help','cast.delivery'],['cast.picture.help','cast.picture']]){
    const help=row('two').locator(`[data-cast-help="${key}"]`),bubble=page.locator('#'+await help.getAttribute('aria-describedby'));
    assert.ok((await help.getAttribute('aria-label')).startsWith(dictionary.zh[label]));
    const lines=await bubble.evaluate(n=>[...n.querySelectorAll('.help-item')].map(item=>[getComputedStyle(item).display,item.querySelector('strong').textContent,item.textContent]));
    assert.equal(lines.length,4,'one line per choice, and for the delivery how soon a change applies');
    assert.ok(lines.every(([display,name,text])=>display==='block'&&text.startsWith(name)&&text.length>name.length),JSON.stringify(lines));
    assert.equal(lines.map(line=>line[2]).join('\n'),dictionary.zh[key]);
  }
  assert.equal(await page.evaluate(()=>fixture.calls.length),0,'looking at the options changes nothing');
  await row('two').locator('.cast-device-toggle').click();
  assert.deepEqual(await open(),[['one','false',false],['two','false',false]]);
  // The connected device opens by itself.
  await page.evaluate(()=>fixture.update({cast:{phase:'active',connected:true,selected:'two'},cast_connection:{connected:true}}));
  assert.deepEqual(await open(),[['one','false',false],['two','true',true]]);
});

test('a manual description authorization refusal keeps scan available and explains the next step',async t=>{
  const page=await openManage(t,{platform:'ios'});
  const before=await page.evaluate(()=>fixture.calls.length);
  await page.evaluate(()=>fixture.update({
    cast:{phase:'idle',connected:false,error_code:'authorization_required'},
    cast_connection:{connected:false,error_code:'cast_authorization_required',error_stage:'description'},
  }));
  const message=dictionary.zh['cast.receiverError.authorization_required'];
  assert.ok(message);
  assert.equal(await page.locator('#cast-status').innerText(),message);
  assert.match(await page.locator('#cast-error').innerText(),/二维码/);
  assert.equal(await page.evaluate(()=>fixture.calls.length),before,'a refused description does not initiate another request');
  await page.locator('#cast-view-scan').click();
  assert.equal(await page.locator('#ktv-host-local-scan').getAttribute('hidden'),null);
});

test('iOS can reopen the camera from the scanner surface while the dialog entry is disabled',async t=>{
  const page=await openManage(t,{platform:'ios',width:390,height:844,realScanner:true});
  await page.locator('#cast-close').click();
  await page.evaluate(()=>fixture.update({cast_connection:{room_name:'Fixture room',room_kind:'home',connection_type:'purek'}}));
  await page.evaluate(()=>fixture.update({cast:{phase:'connecting'},cast_connection:{busy:true}}));
  assert.equal(await page.locator('#cast-open').isDisabled(),true);
  // The scan view itself, without the entry that starts its camera.
  await page.evaluate(()=>BilikaraCast.show('scan'));
  const scanner=page.locator('#ktv-host-scan-view');
  await scanner.scrollIntoViewIfNeeded();
  const capture=scanner.locator('.ktv-scan-capture');
  const targets=await scanner.evaluate(root=>{
    const box=root.getBoundingClientRect(),capture=root.querySelector('.ktv-scan-capture').getBoundingClientRect();
    const gallery=root.querySelector('.ktv-scan-gallery'),fileBox=gallery.getBoundingClientRect();
    return {area:[capture.x-box.x,capture.y-box.y,capture.width-box.width,capture.height-box.height],
      galleryReachable:gallery.contains(document.elementFromPoint(fileBox.x+fileBox.width/2,fileBox.y+fileBox.height/2))};
  });
  assert.ok(targets.area.every(value=>Math.abs(value)<1),JSON.stringify(targets));
  assert.equal(targets.galleryReachable,true,'the full scan target must preserve the separate image picker');
  await page.keyboard.press('Tab');await capture.focus();
  assert.equal(await capture.evaluate(node=>node.matches(':focus-visible')),true);
  await assertFocusBoundary(capture);
  await scanner.tap({position:{x:30,y:30}});
  await page.locator('#ktv-host-camera-preview').waitFor({state:'visible'});
  assert.equal(await page.evaluate(()=>fixtureCameraCalls),2,'the tap away from the icon opens a fresh camera stream');
  await page.locator('#cast-close').click();
  assert.equal(await page.locator('#ktv-host-camera-preview').evaluate(node=>node.srcObject),null);
});

test('disconnecting Pure K preserves the prepared room for an explicit connection check',async t=>{
  const page=await openManage(t,{platform:'ios'});
  const submit=page.locator('#cast-submit');
  await page.evaluate(()=>fixture.update({cast:{phase:'active',connected:true,operation_id:1},
    cast_connection:{room_name:'Fixture room',room_kind:'home',connection_type:'purek',connected:true}}));
  await submit.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/disconnect',payload:{retain_room:true}});
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'recovering',busy:true,operation_id:2},cast_connection:{busy:true}});
    fixture.resolve({accepted:true,operation_id:2});
  });
  assert.equal(await submit.isDisabled(),true);
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false,connected:false},cast_connection:{busy:false,connected:false}}));
  await idle(page,'#cast-submit');
  await submit.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/connect',payload:{address_confirmed:false}});
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'active',connected:true,operation_id:3},cast_connection:{connected:true}});
    fixture.resolve({accepted:true,operation_id:3});
  });
  await idle(page,'#cast-submit');
});

test('a room that could not be connected says at which step, and can be removed',async t=>{
  const page=await openManage(t,{platform:'ios'}),remove=page.locator('#cast-remove'),error=page.locator('#cast-error');
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',connected:false},
    cast_connection:{room_name:'Fixture room',room_kind:'home',connection_type:'purek',connected:false,error_code:'cast_http',error_stage:'authorization'}}));
  // The step in words; the code is for the diagnostics.
  assert.equal(await error.innerText(),dictionary.zh['cast.failedStep'].replace('{message}',dictionary.zh['cast.receiverError.http']).replace('{step}',dictionary.zh['cast.stage.authorization']));
  // Nothing answered: the network is to blame, whatever step waited for it.
  await page.evaluate(()=>fixture.update({cast_connection:{error_code:'cast_network',error_stage:'authorization'}}));
  assert.equal(await error.innerText(),dictionary.zh['cast.receiverError.network']);
  // No app may look at the Wi-Fi around an iPhone: there the sentence ends with help about it.
  const info=page.locator('#cast-error + .cache-advanced-info .cache-advanced-info-button'),paragraph=error.locator('..');
  await page.evaluate(()=>{document.documentElement.dataset.hostPlatform='android';fixture.update({cast_connection:{error_code:'cast_http'}});fixture.update({cast_connection:{error_code:'cast_network'}});});
  assert.equal(await info.isVisible(),false);
  await page.evaluate(()=>{document.documentElement.dataset.hostPlatform='ios';fixture.update({cast_connection:{error_code:'cast_http'}});});
  assert.equal(await info.isVisible(),false,'only where the network is to blame');
  const line=()=>paragraph.evaluate(node=>parseFloat(getComputedStyle(node).lineHeight));
  await page.evaluate(()=>fixture.update({cast_connection:{error_code:'cast_network'}}));
  assert.equal(await info.isVisible(),true);
  assert.equal((await paragraph.boundingBox()).height%await line(),0,'its target does not stretch the line');
  assert.equal(await page.locator('#cast-empty + .cache-advanced-info').isVisible(),false,'said once in the dialog');
  assert.equal(await page.locator('#cast-error-network').evaluate(node=>node.children.length),4,'four things to look at, one per line');
  assert.doesNotMatch(await page.locator('#cast-modal').innerText(),/purek|[a-z]_[a-z]/);
  assert.equal(await remove.innerText(),dictionary.zh['common.remove']);
  await remove.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/disconnect',payload:{}});
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'idle',operation_id:2},cast_connection:{room_name:null,room_kind:null,error_code:null,error_stage:null}});
    fixture.resolve({accepted:true,operation_id:2},'/api/cast/disconnect');
  });
  for(const id of ['cast-remove','cast-submit','cast-error'])await page.locator('#'+id).waitFor({state:'hidden'});
  assert.equal(await page.locator('#cast-modal').isVisible(),true,'removing a device does not close the dialog');
});

test('a receiver out of reach is tried again on another network until somebody cancels',async t=>{
  const page=await openManage(t,{platform:'ios'}),later=page.locator('#cast-network-retry'),cancel=page.locator('#cast-network-retry-cancel');
  const unreached={error_code:'cast_network',error_stage:'route',network_retry:true};
  assert.equal(await later.isVisible(),false);
  await page.evaluate(value=>fixture.update({cast:{phase:'idle',connected:false},cast_connection:value}),unreached);
  for(const language of ['en','ja','zh']){
    await page.evaluate(value=>{fixture.language(value);render();},language);
    assert.equal(await page.locator('#cast-error').innerText(),dictionary[language]['cast.receiverError.network']);
    assert.equal(await later.innerText(),dictionary[language]['cast.networkRetry']);
    assert.doesNotMatch(await later.innerText(),/纯\s*K|Pure\s*K|ピュア/i);
  }
  // Nothing is on its way: another device can be connected or looked for at once.
  assert.equal(await page.locator('[data-cast-device="two"] [data-cast-connect]').isEnabled(),true);
  assert.equal(await page.locator('#cast-discover').isEnabled(),true);assert.equal(await page.locator('#cast-cancel-operation').isVisible(),false);
  const row=await page.evaluate(()=>{const at=id=>document.getElementById(id).getBoundingClientRect(),text=at('cast-network-retry'),button=at('cast-network-retry-cancel');
    return {level:Math.abs(text.top+text.bottom-button.top-button.bottom)/2,apart:button.left-text.right,edge:button.right-at('cast-discover').right};});
  assert.ok(row.level<1&&row.apart>=0&&Math.abs(row.edge)<1,JSON.stringify(row));
  assert.equal(await cancel.innerText(),dictionary.zh['common.cancel']);
  await cancel.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/disconnect',payload:{}});
  assert.equal(await cancel.isDisabled(),true);assert.equal(await cancel.innerText(),dictionary.zh['cast.working']);
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'idle',operation_id:2},cast_connection:{error_code:null,error_stage:null,network_retry:false}});
    fixture.resolve({accepted:true,operation_id:2},'/api/cast/disconnect');
  });
  for(const id of ['cast-network-retry-cancel','cast-error','cast-network-retry'])await page.locator('#'+id).waitFor({state:'hidden'});
  await page.waitForFunction(()=>document.activeElement.id==='cast-discover');
  // The next network brings the connection: nothing of the failure stays.
  await page.evaluate(value=>fixture.update({cast_connection:value}),unreached);
  await later.waitFor({state:'visible'});
  await page.evaluate(()=>fixture.update({cast:{phase:'connecting',busy:true,operation_id:3},cast_connection:{error_code:null,error_stage:null,network_retry:false}}));
  await later.waitFor({state:'hidden'});
  await page.evaluate(()=>fixture.update({cast:{phase:'active',busy:false,connected:true},cast_connection:{connected:true}}));
  for(const id of ['cast-error','cast-network-retry','cast-network-retry-cancel'])assert.equal(await page.locator('#'+id).isVisible(),false,id);
});

test('receivers needing scan authorization are listed, open the scan path and send no authorization',async t=>{
  const gated={device_key:'gated',address:'192.168.31.183:49152',reason:'authorization_required'};
  for(const platform of['desktop','android']){
    const page=await openManage(t,{platform,width:360});
    await page.evaluate(gated=>fixture.update({cast:{renderers:[],authorization_required:[gated]}}),gated);
    const row=page.locator('[data-cast-gated="gated"]');
    const found=page.locator('#cast-devices-title'),count=n=>dictionary.zh['cast.foundCount'].replace('{count}',n);
    assert.equal(await found.isVisible(),true);assert.equal(await found.innerText(),count(1),'the count covers every row of the list');
    await page.evaluate(gated=>fixture.update({cast:{renderers:[{device_key:'one',label:'Room'}],authorization_required:[gated]}}),gated);
    assert.equal(await found.innerText(),count(2));
    await page.evaluate(gated=>fixture.update({cast:{renderers:[],authorization_required:[gated]}}),gated);
    assert.equal(await row.locator('h4').innerText(),dictionary.zh['cast.gated.title']);
    assert.equal(await row.locator('.cast-gated-address').innerText(),gated.address);
    for(const language of['en','ja','zh']){
      await page.evaluate(language=>{fixture.language(language);render();},language);
      const [name,scan,address]=await Promise.all(['h4','[data-cast-gated-scan]','.cast-gated-address'].map(part=>row.locator(part).boundingBox()));
      assert.ok(scan.x>=name.x+name.width&&scan.y<name.y+name.height,`${platform} ${language}: the action stays beside the name`);
      assert.ok(address.y>=name.y+name.height&&address.y-name.y-name.height<=14,`${platform} ${language}: the address stays under the name`);
    }
    assert.equal(await page.locator('#cast-empty').isVisible(),false);
    assert.equal(await page.locator('[data-cast-gated] [data-cast-connect]').count(),0,'a gated receiver is never connectable from discovery');
    const before=await page.evaluate(()=>fixture.calls.length);
    await row.locator('[data-cast-gated-scan]').click();
    if(platform==='desktop'){
      assert.equal(await page.evaluate(()=>document.activeElement?.id),'ktv-host-pair','desktop opens the Remote assistance chooser');
      assert.equal(await row.locator('.cast-gated-hint').innerText(),dictionary.zh['cast.gated.hint']);
    }else{
      await page.waitForFunction(()=>window.fixtureScanOpens>=1);
      assert.equal(await row.locator('.cast-gated-hint').isVisible(),false);
    }
    assert.equal(await page.evaluate(()=>fixture.calls.length),before,'opening the scan path sends no request');
    await page.evaluate(()=>fixture.update({cast:{room_target:'192.168.31.50:49152'}}));
    assert.equal(await page.locator('#cast-gated-mismatch').innerText(),dictionary.zh['cast.gated.mismatch'].replace('{address}','192.168.31.50:49152'));
    for(const language of['en','ja']){
      await page.evaluate(language=>{fixture.language(language);render();},language);
      assert.equal(await row.locator('h4').innerText(),dictionary[language]['cast.gated.title']);
      assert.equal(await row.locator('[data-cast-gated-scan]').innerText(),dictionary[language]['cast.gated.scan']);
    }
    await page.evaluate(()=>fixture.update({cast:{room_target:null,authorization_required:[]}}));
    assert.equal(await row.count(),0);assert.equal(await page.locator('#cast-gated-mismatch').isVisible(),false);
  }
  const page=await openManage(t);
  await page.evaluate(gated=>fixture.update({cast:{renderers:[],authorization_required:[gated]}}),gated);
  await page.locator('[data-cast-gated-scan]').click();
  await page.evaluate(()=>fixture.update({cast:{room_target:'192.168.31.183:49152'}}));
  assert.equal(await page.locator('#cast-gated-mismatch').isVisible(),false,'the scanned receiver matches the chosen row');
});

test('Manage mode retry rechecks receiver existence and preserves a successful preference',async t=>{
  const page=await openManage(t),mode=page.locator('[data-cast-device="one"] [data-cast-choice="mode"]');
  await mode.selectOption('live');await page.evaluate(()=>fixture.reject('cast_revision_conflict'));await page.waitForFunction(()=>fixture.calls.length===2);
  await page.evaluate(()=>fixture.resolve({...state.data,cast:{...state.data.cast,devices:{one:{mode:'live'}}}}));await idle(page,'[data-cast-choice="mode"]');
  assert.equal(await mode.inputValue(),'live');
  await mode.selectOption('file');
  await page.evaluate(()=>{state.data.cast.renderers=[];fixture.reject('cast_revision_conflict');});
  await page.waitForFunction(()=>!document.getElementById('cast-error').hidden);
  assert.equal(await page.evaluate(()=>fixture.calls.length),3);
  assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.error.cast_device_preferences_unavailable']);
});

test('discovery waits beyond 45 seconds for the authoritative terminal phase and cancellation cleanup',async t=>{
  const page=await openManage(t);await page.clock.install();await page.locator('#cast-discover').click();
  await page.evaluate(()=>{fixture.update({cast:{phase:'discovering',busy:true,operation_id:1}});fixture.resolve({accepted:true,operation_id:1});});
  await page.clock.fastForward(90000);
  assert.equal(await page.locator('#cast-discover').getAttribute('aria-busy'),'true');
  await page.locator('#cast-cancel-operation').click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/disconnect',payload:{discovery_operation_id:1}});
  await page.evaluate(()=>{fixture.update({cast:{phase:'recovering',busy:true,operation_id:2}});fixture.resolve({accepted:true,operation_id:2});});
  assert.equal(await page.locator('#cast-cancel-operation').getAttribute('aria-busy'),'true');
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false}}));
  await idle(page,'#cast-discover');await idle(page,'#cast-cancel-operation');
  assert.equal(await page.locator('#cast-discover').isEnabled(),true);
});

test('a search is cancelled from its own row, without moving the dialog or losing the keyboard',async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false,discovery_outcome:'found',renderers:[{device_key:'one',label:'Fixture TV'}]}}));
  const look=()=>page.evaluate(()=>({height:Math.round(document.getElementById('cast-body').getBoundingClientRect().height),
    shown:['cast-discover','cast-cancel-operation'].filter(id=>document.getElementById(id).getClientRects().length),focus:document.activeElement.id}));
  await page.locator('#cast-discover').focus();const before=await look();
  assert.deepEqual(before.shown,['cast-discover']);
  // The answer takes a while: the disabled button has lost the keyboard by then.
  const unheld=()=>page.waitForFunction(()=>document.activeElement===document.body);
  await page.keyboard.press('Enter');await unheld();
  await page.evaluate(()=>{fixture.update({cast:{phase:'discovering',busy:true,operation_id:1}});fixture.resolve({accepted:true,operation_id:1});});
  assert.deepEqual(await look(),{height:before.height,shown:['cast-cancel-operation'],focus:'cast-cancel-operation'});
  await page.keyboard.press('Enter');await unheld();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/disconnect',payload:{discovery_operation_id:1}});
  await page.evaluate(()=>{fixture.update({cast:{phase:'idle',busy:false,operation_id:2}});fixture.resolve({accepted:true,operation_id:2});});
  await idle(page,'#cast-discover');
  assert.deepEqual(await look(),{height:before.height,shown:['cast-discover'],focus:'cast-discover'});
  // Someone who moved on keeps their place.
  await page.keyboard.press('Enter');await unheld();
  await page.locator('.cast-device-toggle').focus();
  await page.evaluate(()=>{fixture.update({cast:{phase:'discovering',busy:true,operation_id:3}});fixture.resolve({accepted:true,operation_id:3});});
  assert.equal(await page.evaluate(()=>document.activeElement.className),'cast-device-toggle');
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false}}));await idle(page,'#cast-discover');
  // A search the dialog started never had the keyboard; it can end by itself under Cancel,
  await page.evaluate(()=>{document.getElementById('cast-discover').click();fixture.resolve({accepted:true,operation_id:4});fixture.update({cast:{phase:'discovering',busy:true,operation_id:4}});});
  await page.locator('#cast-cancel-operation').focus();
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false}}));
  await idle(page,'#cast-discover');assert.equal((await look()).focus,'cast-discover');
  // or its own request can be the last to answer.
  await page.locator('.cast-device-toggle').focus();
  await page.evaluate(()=>{document.getElementById('cast-discover').click();fixture.update({cast:{phase:'discovering',busy:true,operation_id:5}});});
  await page.locator('#cast-cancel-operation').focus();await page.keyboard.press('Enter');await unheld();
  await page.evaluate(()=>{fixture.update({cast:{phase:'idle',busy:false,operation_id:6}});fixture.resolve({accepted:true,operation_id:6},'/api/cast/disconnect');});
  await idle(page,'#cast-cancel-operation');
  await page.evaluate(()=>fixture.resolve({accepted:true,operation_id:5},'/api/cast/discover'));
  await idle(page,'#cast-discover');assert.equal((await look()).focus,'cast-discover');
});

test('the actions beside the list state keep a whole touch target at the top of the list',async t=>{
  const page=await openManage(t,{width:360,platform:'android'});
  const reach=id=>page.locator(id).evaluate(node=>{
    const box=node.getBoundingClientRect(),x=box.left+box.width/2,y=box.top+box.height/2;
    const at=offset=>node.contains(document.elementFromPoint(x,y+offset));
    return {height:box.height,scroll:document.getElementById('cast-body').scrollTop,up:at(-21),down:at(21)};});
  assert.deepEqual(await reach('#cast-discover'),{height:32,scroll:0,up:true,down:true});
  await page.evaluate(()=>fixture.update({cast:{phase:'discovering',busy:true,operation_id:1}}));
  assert.deepEqual(await reach('#cast-cancel-operation'),{height:32,scroll:0,up:true,down:true});
});

test('a scan that fails says so under the picture, above the manual entry',async t=>{
  const page=await openManage(t,{width:360,platform:'android',realScanner:true});
  await page.locator('#ktv-host-image-input').setInputFiles({name:'blank.svg',mimeType:'image/svg+xml',buffer:Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"><rect width="300" height="300" fill="#fff"/></svg>')});
  await page.locator('#cast-error').waitFor({state:'visible'});
  const seen=await page.evaluate(()=>{const of=id=>document.getElementById(id).getBoundingClientRect(),error=of('cast-error'),view=of('cast-body');
    return {text:document.getElementById('cast-error').textContent,places:[view.top,of('ktv-host-local-scan').bottom,error.top,error.bottom,of('cast-dlna-entry').top],inside:error.bottom<=view.bottom};});
  assert.equal(seen.text,dictionary.zh['ktv.error.qr_not_found']);
  assert.ok(seen.inside&&seen.places.every((edge,at)=>!at||seen.places[at-1]<=edge),JSON.stringify(seen));
});

test('a receiver found during discovery connects at once and later scan rows keep its busy state',async t=>{
  const page=await openManage(t);
  await page.locator('#cast-discover').click();
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'discovering',busy:true,operation_id:1,renderers:[{device_key:'one',label:'Fixture TV'}]}});
    fixture.resolve({accepted:true,operation_id:1});
  });
  assert.equal(await page.locator('#cast-discover').getAttribute('aria-busy'),'true');
  const connect=page.locator('[data-cast-connect="one"]');
  assert.equal(await connect.isEnabled(),true,'a found receiver is connectable while the scan continues');
  assert.equal(await page.locator('[data-cast-device="one"] [data-cast-choice="mode"]').isEnabled(),true);
  await page.evaluate(()=>{window.foundRow=document.querySelector('[data-cast-device="one"]');});
  await connect.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/cast/connect',payload:{device_key:'one'}});
  assert.equal(await connect.getAttribute('aria-busy'),'true');
  // Rust replaces the discovery operation: the scan is cancelled, found rows stay,
  // and a late list refresh neither rebuilds the row nor ends its busy state.
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'connecting',busy:true,operation_id:2,discovery_outcome:'cancelled',
      renderers:[{device_key:'one',label:'Fixture TV'},{device_key:'two',label:'Late TV'}]}});
    fixture.resolve({accepted:true,operation_id:2},'/api/cast/connect');
  });
  assert.equal(await connect.getAttribute('aria-busy'),'true');
  assert.equal(await connect.isDisabled(),true,'no second activation while connecting');
  assert.equal(await page.evaluate(()=>window.foundRow===document.querySelector('[data-cast-device="one"]')),true);
  assert.equal(await page.locator('[data-cast-connect="two"]').isDisabled(),true,'other rows wait for the connection');
  await page.evaluate(()=>fixture.update({cast:{phase:'active',busy:false,connected:true,selected:'one',operation_id:2},
    cast_connection:{connected:true,room_name:'Fixture TV'},media_output:{authorized:true}}));
  await idle(page,'[data-cast-connect="one"]');
  await idle(page,'#cast-discover');
  // The row that began the connection ends it; nothing else in the dialog does.
  assert.equal(await connect.innerText(),dictionary.zh['cast.disconnect']);
  assert.equal(await connect.isEnabled(),true);
  assert.equal(await page.locator('#cast-submit').isVisible(),false);
  assert.equal(await page.locator('#cast-modal .media-output-toggle').count(),0,'the switch belongs to the menu');
  assert.equal(await page.locator('[data-cast-device="two"]').count(),1,'the list keeps rows found before the connection');
  await connect.click();
  assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/cast/disconnect');
  assert.equal(await connect.isDisabled(),true);
});

test('Host can prepare a KTV QR while the discover button awaits its terminal snapshot',async t=>{
  const page=await openManage(t);
  await page.locator('#cast-discover').click();
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'discovering',busy:true,operation_id:1},cast_connection:{busy:true}});
    fixture.resolve({accepted:true,operation_id:1});
  });
  assert.equal(await page.locator('#cast-discover').getAttribute('aria-busy'),'true');
  const qr='https://wx.chunk.cn/projection/login?projection_url=fixture';
  await page.locator('#cast-dlna-entry summary').click();
  await page.locator('#cast-dlna-url').fill(qr);
  await page.locator('#cast-dlna-connect').click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/purek/prepare',payload:{url:qr}});
  await page.evaluate(qr=>{
    fixture.update({cast:{phase:'idle',operation_id:2,busy:false,discovery_outcome:'cancelled'},
      cast_connection:{room_kind:'ktv',room_name:'Fixture room',connection_type:'purek',busy:false}});
    fixture.resolve({connection_type:'purek',authorization_url:qr},'/api/purek/prepare');
  },qr);
  await idle(page,'#cast-discover');
  await idle(page,'#cast-dlna-connect');
  assert.equal(await page.locator('#ktv-host-authorization-url').inputValue(),qr);
  assert.equal(await page.locator('#cast-submit').isEnabled(),true);
  assert.equal(await page.evaluate(()=>fixture.calls.some(c=>c.path==='/api/cast/connect')),false);
});

test('automatic reconnect shows progress and can be cancelled during backoff',async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>fixture.update({
    cast:{phase:'recovering',connected:false,busy:true,auto_reconnect:{attempt:2,limit:3},operation_id:1},
    cast_connection:{room_name:'Fixture room',connected:false}
  }));
  assert.match(await page.locator('#cast-status').innerText(),/2\/3/);
  assert.equal(await page.locator('#ktv-host-room-status').textContent(),await page.evaluate(()=>t('cast.phase.recovering')));
  const cancel=page.locator('#cast-cancel-operation');
  assert.equal(await cancel.isVisible(),true);
  assert.equal(await cancel.isEnabled(),true);
  assert.equal(await page.locator('#cast-submit').isEnabled(),false);
  const remove=page.locator('#cast-remove');
  assert.equal(await remove.isVisible(),false,'a running operation is cancelled first');
  await cancel.click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/cast/disconnect',payload:{}}]);
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'idle',busy:false,auto_reconnect:null,operation_id:2}});
    fixture.resolve({accepted:true,operation_id:2},'/api/cast/disconnect');
  });
  await idle(page,'#cast-cancel-operation');
  assert.equal(await cancel.isVisible(),false);
  assert.equal(await remove.isVisible(),true,'the room that is kept can be let go');
});

test('Check again keeps its place while it or another action runs',async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>fixture.update({cast:{phase:'active',connected:true,selected:'one',operation_id:1},
    cast_connection:{connected:true,room_name:'Living room',output:{status:'authorized'}}}));
  const probe=page.locator('#cast-probe'),mode=page.locator('[data-cast-device="one"] [data-cast-choice="mode"]');
  assert.deepEqual([await probe.isVisible(),await probe.isEnabled()],[true,true]);
  await mode.selectOption('live');
  assert.deepEqual([await probe.isVisible(),await probe.isEnabled()],[true,false],'another action only disables it');
  await page.evaluate(()=>fixture.resolve(structuredClone(state.data)));
  await idle(page,'[data-cast-device="one"] [data-cast-choice="mode"]');
  await probe.click();
  assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/cast/probe');
  await page.evaluate(()=>fixture.update({cast_connection:{busy:true}}));
  assert.deepEqual([await probe.isVisible(),await probe.innerText()],[true,dictionary.zh['cast.working']]);
  await page.evaluate(()=>{fixture.update({cast_connection:{busy:false}});fixture.resolve({accepted:true,operation_id:1});});
  await idle(page,'#cast-probe');
  assert.deepEqual([await probe.isVisible(),await probe.isEnabled()],[true,true]);
  await page.evaluate(()=>fixture.update({cast_connection:{output:{status:'streaming',pipeline_level:'L1'}}}));
  assert.equal(await probe.isVisible(),false,'a running output has nothing to check');
});

test('while a TV is waited for, state, buttons and error stand together above the list',async t=>{
  const page=await openManage(t,{width:390,height:844,platform:'ios'}),error=page.locator('#cast-error'),retry=page.locator('#cast-wait-reconnect');
  await page.evaluate(()=>fixture.update({cast:{phase:'waiting_network',connected:false,busy:false,operation_id:4,selected:'one',waiting_network:{remaining_ms:600000,attempts:1,limit_ms:600000}},
    cast_connection:{room_name:'Living room',connected:false}}));
  const answer=async code=>{const asked=await page.evaluate(()=>fixture.calls.length);await retry.click();await page.waitForFunction(asked=>fixture.calls.length>asked,asked);
    await page.evaluate(code=>fixture.reject(code,'/api/cast/retry-now'),code);await idle(page,'#cast-wait-reconnect');};
  await answer('cast_recovering');
  assert.equal(await error.innerText(),dictionary.zh['cast.error.cast_recovering'],'a sentence of its own');
  const edges=await page.evaluate(()=>['cast-status','cast-wait-actions','cast-error','cast-devices'].map(id=>document.getElementById(id).getBoundingClientRect().top));
  assert.deepEqual([...edges].sort((a,b)=>a-b),edges,JSON.stringify(edges));
  // The list names the device; its name alone below would say nothing.
  assert.equal(await page.locator('#cast-room-name').isVisible(),false);
  // The next attempt had already begun: that is what was asked for.
  await answer('cast_not_waiting');assert.equal(await error.isVisible(),false);
  // A typed address is answered at its form.
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',waiting_network:null},cast_connection:{room_name:null}}));
  await page.locator('#cast-dlna-entry summary').click();await page.locator('#cast-dlna-url').fill('http://192.168.1.20:49152/description.xml');
  const asked=await page.evaluate(()=>fixture.calls.length);await page.locator('#cast-dlna-connect').click();
  await page.waitForFunction(asked=>fixture.calls.length>asked,asked);await page.evaluate(()=>fixture.reject('cast_http'));
  await error.waitFor({state:'visible',timeout:5000});
  assert.equal(await page.evaluate(()=>document.getElementById('cast-network-retry').parentElement.nextElementSibling.id),'cast-dlna-entry');
});

// Retry now first settles the local playback status; a Disconnect or an
// automatic reconnect that finishes meanwhile must not be followed by it.
for(const overtaken of ['disconnect','reconnected'])test(`Retry now waiting for the local status is abandoned after ${overtaken}`,async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'waiting_network',connected:false,busy:false,operation_id:4},cast_connection:{room_name:'Fixture room',connected:false}});
    window.settleLocalStatusBeforeTakeover=()=>new Promise(resolve=>{window.releaseSettle=resolve;});
  });
  const retry=page.locator('#cast-wait-reconnect');
  await retry.click();
  await page.waitForFunction(()=>typeof window.releaseSettle==='function');
  assert.equal(await retry.getAttribute('aria-busy'),'true','Retry now stays busy while it waits');
  if(overtaken==='disconnect'){
    await page.locator('#cast-wait-disconnect').click();
    assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/cast/disconnect',payload:{}}]);
    await page.evaluate(()=>{
      fixture.update({cast:{phase:'idle',busy:false,operation_id:5}});
      fixture.resolve({accepted:true,operation_id:5},'/api/cast/disconnect');
    });
  }else{
    await page.evaluate(()=>fixture.update({cast:{phase:'active',connected:true,busy:false,operation_id:5},cast_connection:{connected:true}}));
  }
  await page.evaluate(()=>window.releaseSettle());
  await idle(page,'#cast-wait-reconnect');
  assert.equal(await page.evaluate(()=>fixture.calls.some(call=>call.path==='/api/cast/retry-now')),false,'the overtaken Retry now is not sent');
});

for(const code of ['cast_receiver_unreachable','cast_receiver_stalled','cast_transport_stopped','cast_reconnect_exhausted'])test(`${code} exposes reconnect and discovery after cleanup`,async t=>{
  const page=await openManage(t);
  await page.evaluate(error_code=>fixture.update({
    cast_connection:{room_name:'Fixture room',connected:false},
    cast:{phase:'recovering',connected:false,error_code,busy:false},
    media_output:{status:'error',last_error:'cast_output_interrupted'}
  }),code);
  assert.equal(await page.locator('#cast-status').innerText(),dictionary.zh[`cast.error.${code}`]);
  assert.equal(await page.locator('#cast-discover').isEnabled(),true);
  const retry=page.locator('#cast-submit');
  assert.equal(await retry.isVisible(),true);
  assert.equal(await retry.innerText(),dictionary.zh['cast.reconnect']);
  await retry.click();await retry.dispatchEvent('click');
  assert.equal(await retry.getAttribute('aria-busy'),'true');
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/cast/connect',payload:{address_confirmed:false}}]);
  await page.evaluate(()=>{
    fixture.update({cast:{phase:'active',connected:true,error_code:null,operation_id:1},cast_connection:{connected:true}});
    fixture.resolve({accepted:true,operation_id:1});
  });
  await idle(page,'#cast-submit');assert.equal(await retry.innerText(),dictionary.zh['cast.disconnect']);
});

test('manual acquisition uses next prepare and preserves QR variants and the draft through snapshots',async t=>{
  const page=await openManage(t);await page.locator('#cast-dlna-entry summary').click();
  for(const raw of ['https://WX.CHUNK.CN:8443/Projection/Login/?projection_url=fixture#room','http://wx.chunk.cn/projection/login?projection_url=a+b','http://192.168.1.2:8080/description.xml']){
    await page.locator('#cast-dlna-url').fill(raw);await page.locator('#cast-address-confirmed').check();
    await page.locator('#cast-dlna-connect').click();
    assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1)),{path:'/api/purek/prepare',payload:{url:raw}});
    await page.evaluate(()=>fixture.update({cast:{position:99}}));assert.equal(await page.locator('#cast-dlna-url').inputValue(),raw);
    await page.evaluate(()=>fixture.reject('purek_qr_invalid'));await idle(page,'#cast-dlna-connect');
    assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.receiverError.qr_invalid']);
  }
  assert.equal(await page.locator('#cast-address-confirmed').isChecked(),true);
  // The person confirmed this address only: another one, or a new visit, asks again.
  await page.locator('#cast-dlna-url').fill('http://192.168.1.3:8080/description.xml');
  assert.equal(await page.locator('#cast-address-confirmed').isChecked(),false);
  await page.locator('#cast-address-confirmed').check();
  await page.locator('#cast-close').click();await page.locator('#cast-open').click();
  assert.equal(await page.locator('#cast-address-confirmed').isChecked(),false);
});

test('a confirmed address belongs to the room that was prepared from it',async t=>{
  const page=await openManage(t,{view:'scan'});await page.locator('#cast-dlna-entry summary').click();
  const input=page.locator('#cast-dlna-url'),confirm=page.locator('#cast-address-confirmed'),tabs=()=>page.locator('[data-cast-view]').evaluateAll(all=>all.map(tab=>tab.disabled));
  const [a,b]=['http://192.168.1.2:8080/a.xml','http://192.168.1.3:8080/b.xml'];
  await input.fill(a);await page.locator('#cast-dlna-connect').click();
  // The list would drop the answer: both views wait for the room.
  assert.deepEqual(await tabs(),[true,true]);
  await page.evaluate(()=>{fixture.update({cast_connection:{room_name:'Room A',connection_type:'purek'}});fixture.resolve({connection_type:'purek'},'/api/purek/prepare');});
  await idle(page,'#cast-dlna-connect');assert.deepEqual(await tabs(),[false,false]);
  const submit=async()=>{
    await page.locator('#cast-submit').click();const {payload}=await page.evaluate(()=>fixture.calls.at(-1));
    await page.evaluate(()=>fixture.reject('purek_address_unconfirmed','/api/cast/connect'));await idle(page,'#cast-submit');return payload.address_confirmed;
  };
  await confirm.check();assert.equal(await submit(),true);
  await input.fill(b);await confirm.check();
  assert.equal(await submit(),false,'the tick was for another address');
  await input.fill('');await confirm.check();assert.equal(await submit(),true,'the tick was for the room shown');
  await page.evaluate(()=>fixture.update({cast_connection:{room_name:'Room A',busy:false}}));assert.equal(await confirm.isChecked(),true);
  await page.evaluate(()=>fixture.update({cast_connection:{room_name:'Room B'}}));assert.equal(await submit(),false,'another room took its place');
});

test('manual acquisition retains native URL validation and Rust rejects invalid/oversized QR input',async t=>{
  const page=await openManage(t);await page.locator('#cast-dlna-entry summary').click();
  await page.locator('#cast-dlna-url').fill('not a URL');await page.locator('#cast-dlna-connect').click();
  assert.equal(await page.evaluate(()=>fixture.calls.length),0);
  for(const raw of ['https://wx.chunk.cn.example.com/projection/login','https://wx.chunk.cn/projection/login?data='+'房'.repeat(11000)]){
    await page.locator('#cast-dlna-url').fill(raw);await page.locator('#cast-dlna-connect').click();
    assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/purek/prepare');
    await page.evaluate(()=>fixture.reject('purek_qr_invalid'));await idle(page,'#cast-dlna-connect');
    assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.receiverError.qr_invalid']);
  }
  assert.equal(await page.evaluate(()=>fixture.calls.some(c=>c.path==='/api/cast/connect')),false);
});

test('Host manual acquisition normalizes the bare home QR before native URL validation',async t=>{
  const page=await openManage(t);await page.locator('#cast-dlna-entry summary').click();
  const raw='conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture';
  await page.locator('#cast-dlna-url').fill(raw);
  await page.locator('#cast-dlna-url').press('Enter');
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/purek/prepare',payload:{url:`https://${raw}`}}]);
  await page.evaluate(()=>fixture.reject('purek_qr_invalid'));await idle(page,'#cast-dlna-connect');
});

test('Host home Pure K candidate only offers a connection check',async t=>{
  const page=await openManage(t);await page.locator('#cast-dlna-entry summary').click();
  const raw='https://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture';
  await page.locator('#cast-dlna-url').fill(raw);await page.locator('#cast-dlna-connect').click();
  await page.evaluate(raw=>{
    fixture.update({cast_connection:{room_kind:'home',room_name:'Home receiver',connection_type:'purek'}});
    fixture.resolve({connection_type:'purek',authorization_url:raw},'/api/purek/prepare');
  },raw);
  await idle(page,'#cast-dlna-connect');
  assert.equal(await page.locator('#ktv-host-authorization').isVisible(),false);
  assert.equal(await page.locator('#cast-submit').innerText(),dictionary.zh['ktv.check']);
  await page.locator('#cast-submit').click();
  assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/cast/connect');
  await page.evaluate(()=>{fixture.update({cast:{operation_id:1}});fixture.resolve({accepted:true,operation_id:1});});
  await idle(page,'#cast-submit');
});

test('Android Host scans and connects a home Pure K receiver with DLNA already enabled',async t=>{
  const page=await openManage(t,{platform:'android'});
  await page.evaluate(()=>fixture.update({media_output:{target:'native',requested_target:'native'},cast:{renderers:[]}}));
  const raw='https://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture';
  // An address typed before gives way to the scanned room.
  await page.evaluate(()=>{document.querySelector('#cast-dlna-url').value='http://192.168.1.2:8080/a.xml';});
  await page.evaluate(raw=>{void fixtureDecode(raw);},raw);
  await page.waitForFunction(()=>fixture.calls.some(call=>call.path==='/api/purek/prepare'));
  await page.evaluate(raw=>{
    fixture.update({cast_connection:{room_kind:'home',room_name:'Home receiver',connection_type:'purek'}});
    fixture.resolve({connection_type:'purek',authorization_url:raw},'/api/purek/prepare');
  },raw);
  await page.waitForFunction(()=>!document.querySelector('#cast-submit').disabled);
  assert.equal(await page.locator('#ktv-host-authorization').isVisible(),false);
  assert.equal(await page.locator('#cast-submit').innerText(),dictionary.zh['ktv.check']);
  assert.equal(await page.locator('#cast-dlna-url').inputValue(),'');
  await page.locator('#cast-submit').click();
  assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/cast/connect');
  await page.evaluate(()=>fixture.reject('cast_native_output_active'));
  await idle(page,'#cast-submit');
  assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.receiverError.native_output_active']);
  assert.equal(await page.evaluate(()=>state.recentDiagnosticErrors.at(-1)?.key),'cast.receiverError.native_output_active');
  await page.locator('#cast-submit').click();
  await page.evaluate(()=>{
    fixture.update({cast_connection:{connected:true},cast:{phase:'active',connected:true,output_enabled:true,operation_id:1},media_output:{target:'cast'}});
    fixture.resolve({accepted:true,operation_id:1});
  });
  await idle(page,'#cast-submit');
  assert.equal(await page.locator('#cast-submit').innerText(),dictionary.zh['cast.disconnect']);
});

test('connection preserves physical output; the output switch reserves native ownership until suspension',async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>{fixture.native();state.presentationSession={mode:'localDualScreen',phase:'active',generation:1};});
  await page.locator('[data-cast-connect="one"]').click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{path:'/api/cast/connect',payload:{device_key:'one'}}]);
  await page.evaluate(()=>{fixture.update({cast:{phase:'active',operation_id:1,connected:true,selected:'one'},cast_connection:{connected:true,room_name:'Living room'},media_output:{authorized:true}});fixture.resolve({operation_id:1});});
  await idle(page,'[data-cast-connect="one"]');
  assert.equal(await page.evaluate(()=>state.presentationSession.mode),'localDualScreen');
  await page.locator('#cast-close').click();
  await page.locator('#cast-settings .media-output-targets').click();
  await page.waitForFunction(()=>!BilikaraMediaOutput.busy());
  assert.equal(await page.evaluate(()=>fixture.calls.length),1,'physical display must be closed explicitly before changing output');
  assert.equal(await page.evaluate(()=>fixture.messages.at(-1)),dictionary.zh['mediaOutput.closeDisplay']);
  await page.evaluate(()=>fixture.finishPhysical());
  await page.locator('#cast-settings .media-output-targets').click();
  await page.waitForFunction(()=>fixture.calls.some(c=>c.path==='/api/player/output'));
  assert.equal(await page.locator('#cast-open').isDisabled(),true,'connection actions cannot race pending output admission');
  assert.deepEqual(await page.evaluate(()=>fixture.calls.slice(-2)),[{native:'set_network_presentation',args:{active:true,generation:2}},{path:'/api/player/output',payload:{target:'cast',experimental:true}}]);
  await page.evaluate(()=>{fixture.update({cast:{position:5}});});
  assert.equal(await page.evaluate(()=>state.presentationSession.mode),'networkRenderer','unrelated snapshots cannot release an in-flight output reservation');
  await page.evaluate(()=>fixture.resolve({...state.data,media_output:{...state.data.media_output,target:'cast'}}));
  await page.waitForFunction(()=>!BilikaraMediaOutput.busy());
  await page.evaluate(()=>fixture.update({media_output:{target:'local'}}));
  await page.waitForFunction(()=>state.presentationSession.mode==='singleScreen');
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1).args),{active:false,generation:3});
  assert.equal(await page.evaluate(()=>state.data.cast.connected),true,'suspension retains the connection');
});

test('network admission waits for physical recovery and releases its lease when output fails',async t=>{
  const page=await openManage(t);
  await page.evaluate(()=>{
    fixture.native();state.presentationSession={mode:'localDualScreen',phase:'active',generation:1};
    window.outputFailure=null;
    void BilikaraCast.requestOutput('/api/player/output',{target:'cast',experimental:true}).catch(error=>{window.outputFailure=error;});
  });
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{native:'closeExternalScreen'}]);
  await page.evaluate(()=>fixture.finishPhysical());
  await page.waitForFunction(()=>fixture.calls.some(c=>c.path==='/api/player/output'));
  assert.deepEqual(await page.evaluate(()=>fixture.calls.slice(-2)),[{native:'set_network_presentation',args:{active:true,generation:2}},{path:'/api/player/output',payload:{target:'cast',experimental:true}}]);
  await page.evaluate(()=>fixture.reject('cast_output_backend_unavailable'));
  await page.waitForFunction(()=>state.presentationSession.mode==='singleScreen');
  assert.deepEqual(await page.evaluate(()=>fixture.calls.at(-1).args),{active:false,generation:3});
  assert.equal(await page.evaluate(()=>window.outputFailure.code),'cast_output_backend_unavailable');
});

test('no test starts while the external screen opens, closes or recovers',async t=>{
  const page=await openManage(t,{selfTest:true});
  const trigger=page.locator('[data-cast-device="one"] [data-cast-compatibility-test]');
  const screen=(phase,busy=false)=>page.evaluate(([phase,busy])=>{
    state.presentationSession={mode:phase==='inactive'?'singleScreen':'localDualScreen',phase,generation:1};
    state.presentationControlBusy=busy;BilikaraCast.syncPresentation();
  },[phase,busy]);
  // An open screen is no obstacle: the test closes it first.
  for(const [phase,busy,free]of [['inactive',true,false],['activating',false,false],['active',false,true],
    ['active',true,false],['recovering',false,false],['inactive',false,true]]){
    await screen(phase,busy);
    assert.equal(await trigger.isEnabled(),free,`${phase}${busy?', switching':''}`);
  }
  await screen('active');await trigger.click();await page.locator('[data-test-start]').click();
  await page.waitForFunction(()=>fixture.calls.length>0);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{native:'closeExternalScreen'}],'casting waits for the screen');
  await page.evaluate(()=>fixture.finishPhysical());
  await page.waitForFunction(()=>fixture.calls.some(call=>call.path==='/api/cast/disconnect'));
});

test('Manage self-test opens for its receiver, stays above Manage, and restores the device-row focus',async t=>{
  const page=await openManage(t,{selfTest:true});
  const trigger=page.locator('[data-cast-device="one"] [data-cast-compatibility-test]');
  await trigger.click();assert.equal(await page.locator('[data-test-device]').inputValue(),'one');
  await page.keyboard.press('Escape');assert.equal(await page.locator('#cast-self-test').isVisible(),false);
  assert.equal(await page.locator('#cast-modal').isVisible(),true);
  assert.equal(await trigger.evaluate(n=>n===document.activeElement),true);
});

for(const [platform,width]of [['desktop',700],['desktop',360],['android',360],['ios',360]])test(`nested self-test layering follows ${platform} Host rules at ${width}px`,async t=>{
  const page=await openManage(t,{platform,width,selfTest:true});
  await page.evaluate(()=>{
    const reference=document.createElement('dialog');reference.className='history-export-dialog';reference.id='reference-large-dialog';document.body.append(reference);
  });
  const trigger=page.locator('[data-cast-device="one"] [data-cast-compatibility-test]');
  await trigger.click();
  for(const theme of ['light','dark','blue']){
    await page.evaluate(theme=>document.documentElement.dataset.theme=theme,theme);
    const layer=await page.locator('#cast-self-test').evaluate(async dialog=>{
      await Promise.all(dialog.getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{})));
      const backdrop=getComputedStyle(dialog,'::backdrop');
      return {background:backdrop.backgroundColor,blur:backdrop.backdropFilter,opacity:backdrop.opacity,
        reference:getComputedStyle(document.getElementById('reference-large-dialog'),'::backdrop').backgroundColor,
        manageBlur:getComputedStyle(document.getElementById('cast-modal')).backdropFilter};
    });
    assert.equal(layer.background,layer.reference,`${platform}/${theme}: use the shared large-dialog surface`);
    assert.equal(await page.locator('#cast-modal-backdrop').evaluate(n=>getComputedStyle(n).backgroundColor),layer.reference,
      `${platform}/${theme}: Manage itself dims like the other large dialogs (desktop stays undimmed)`);
    assert.equal(layer.blur,'none');assert.equal(layer.manageBlur,'none');
    assert.equal(layer.opacity,'1');
    assert.equal(layer.background==='rgba(0, 0, 0, 0)',platform==='desktop');
  }
  await page.locator('#cast-discover').click({force:true});
  assert.equal(await page.evaluate(()=>fixture.calls.length),0,'the top-layer dialog must block underlying Manage actions');
  await page.emulateMedia({reducedMotion:'reduce'});
  if(platform!=='desktop')assert.equal(await page.locator('#cast-self-test').evaluate(n=>getComputedStyle(n,'::backdrop').animationDuration),'0.001s');
  await page.keyboard.press('Escape');
  assert.equal(await page.locator('#cast-modal').isVisible(),true);
  assert.equal(await trigger.evaluate(n=>n===document.activeElement),true);
});

test('Host network controls publish audience feedback for applied composited commands', async () => {
  const notices = [], commands = [];
  const state = {data:{current_item:{id:'song'}, playback_generation:7, queue_version:'queue',
    cast_connection:{output:{target_room_id:'room'}},
    media_output:{target:'cast', picture:'composited', position:40, duration:60, desired_playing:true}}};
  let accepted = true;
  const control = vm.runInNewContext(
    appSection('function castCompositedActive()', 'function publishCastOverlay()') +
    appSection('async function handlePresentationHostControl(', 'function queuePlayerFrameSingleClick(') +
    'handlePresentationHostControl', {
      state, networkOutputOwnsPlayback:() => true, activeLocalPlayerElements:() => ({}),
      // No cast recovery here (cast_recovery_browser covers that branch).
      offerCastRecoveryForLocalControl:() => false,
      renderPresentationHostSurface() {}, render() {}, elements:{}, formatDurationSeconds:seconds => `1:${seconds-60}0`,
      showPresentationOperationFeedback: notice => notices.push({...notice}),
      apiPostExactStateCommand:async (url, body) => {
        commands.push([url, {...body}]);
        return {commandApplied:accepted};
      },
    });
  const button = {dataset:{delta:'30'}, setAttribute() {}, removeAttribute() {}};
  await control('seek-relative', button);
  await control('toggle', button);
  await control('next', button);
  accepted = false;
  await control('toggle', button);
  accepted = true;
  state.data.media_output.composite_reason = 'receiver_rejected';
  await control('toggle', button);
  assert.deepEqual(notices, [{kind:'seek',value:'1:00'}, {kind:'pause',value:''}, {kind:'next',value:''}]);
  assert.equal(commands[2][1].expected_queue_version, 'queue');
});

test('cast overlay eligibility and Unicode text respect the Runtime boundary', () => {
  const state={data:{media_output:null}};
  const helpers=vm.runInNewContext(
    appSection('function castCompositedActive()', 'function publishCastOverlay()')+
    '({active:castCompositedActive,text:castOverlayText})',{state});
  const cases=[
    [null,false],
    [{picture:'composited',target:'cast'},true],
    [{picture:'composited',target:'local',requested_target:'cast'},true],
    [{picture:'composited',target:'cast',requested_target:'cast',composite_reason:'receiver_rejected'},false],
    [{picture:'pure',target:'cast'},false],
    [{picture:'composited',target:'native'},false],
  ];
  for(const [output,expected]of cases){
    state.data.media_output=output;assert.equal(helpers.active(),expected,JSON.stringify(output));
  }
  assert.equal(helpers.text('😀'.repeat(39)+'🎵suffix',40),'😀'.repeat(39)+'🎵');
  assert.equal(helpers.text('A\u0085B\ud800C\udc00D\nE',40),'A B C D E');
  assert.equal(helpers.text('音🎵乐',3),'音🎵乐');
  assert.equal(helpers.text(null,40),'');
});

test('the cast overlay carries the page\'s own up-next words, operation, language, theme and motion choice', () => {
  const source=appSection('function castCompositedActive()', 'function renderPresentationFeedback()')
    +'const hostCacheDetailTextForItem=item=>item.detail,cacheProgressPercentForItem=item=>item.percent;';
  for(const language of ['zh','en','ja'])for(const [theme,reduced] of [['light',false],['blue',true]]){
    const posts=[],words=dictionary[language];
    const state={theme,language,data:{media_output:{picture:'composited',target:'cast'}},castOverlayPosted:'',presentationIncomingRequest:null,
      presentationActionFeedback:{entries:[{key:'a',kind:'delay-lock',value:'locked',expiresAt:Date.now()+2000}]}};
    const publish=vm.runInNewContext(source+'publishCastOverlay',{state,t:key=>words[key]??assert.fail(`${language}: ${key}`),
      window:{matchMedia:()=>({matches:reduced})},apiPost:(path,body)=>{posts.push([path,structuredClone(body)]);return Promise.resolve();}});
    publish();publish();
    assert.equal(posts.length,1,'unchanged content is posted once');
    const [path,body]=posts[0];
    assert.equal(path,'/api/cast/overlay');
    assert.deepEqual([body.language,body.theme,body.motion],[language,theme,!reduced]);
    assert.deepEqual([body.feedback[0].kind,body.feedback[0].value],['delay-lock',words['presentation.feedback.locked']]);
    // Complete sentences and placeholders reach the television unshortened.
    assert.deepEqual(body.labels,{next:words['player.upNext'],later:words['player.followingQueue'],later_empty:words['player.followingQueueEmpty'],
      total:words['player.totalSongs'],countdown:'{n}s',untitled:words['player.untitledSong'],
      empty:words['controller.noSong'],invite:words['player.idleInviteTitle'],invite_hint:words['player.idleInviteHint'],
      broken:words['controller.outputVideoFailed'],pending:words['status.pendingCache'],
      caching:words['status.caching'],cache_failed:words['cache.failed']});
    assert.equal(body.status,null,'no song, nothing to say about its cache');
    assert.match(body.labels.total,/\{count\}/);
    state.theme='dark';publish();
    assert.equal(posts[1][1].theme,'dark','a theme change alone is posted');
    // The cache screen's own text, line breaks included, until the song is ready.
    const song=state.data.current_item={id:'a',item_incarnation_id:'a:2',cache_status:'downloading',detail:'Total\u0007: 1 MB\nPicture: 1 MB',percent:42};
    publish();
    assert.deepEqual(posts[2][1].status,{item:'a:2',detail:'Total : 1 MB\nPicture: 1 MB',progress:42});
    Object.assign(song,{cache_status:'failed',detail:'x'.repeat(5000),percent:null});publish();
    assert.deepEqual([posts[3][1].status.detail.length,posts[3][1].status.progress],[200,null]);
    song.cache_status='ready';publish();
    assert.equal(posts[4][1].status,null);
  }
});

test('Manage active-session text follows actual output in every language',async t=>{
  const page=await openManage(t);
  for(const language of ['zh','en','ja']){
    await page.evaluate(language=>fixture.language(language),language);
    for(const [target,output_enabled,key,status='streaming']of [['local',false,'cast.connected'],['local',true,'cast.connected'],['native',true,'cast.connected'],['cast',true,'cast.phase.active'],['cast',false,'cast.connected'],['cast',undefined,'cast.phase.active'],['cast',true,'mediaOutput.status.paused','paused']]){
      await page.evaluate(({target,output_enabled,status})=>fixture.update({cast:{phase:'active',connected:true,owns_playback:true,output_enabled},media_output:{target,status}}),{target,output_enabled,status});
      assert.equal(await page.locator('#cast-status').innerText(),dictionary[language][key],`${language}/${target}/${output_enabled}`);
    }
  }
});

test('temporary preferences and Manage geometry remain stable at 700/360/320px in three languages',async t=>{
  const page=await openManage(t,{selfTest:true});
  await page.evaluate(()=>window.originalRow=document.querySelector('[data-cast-device="one"]'));
  for(const width of [700,360,320])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:800});await page.evaluate(language=>fixture.language(language),language);
    const row=page.locator('[data-cast-device="one"]');
    assert.equal(await row.locator('[data-cast-choice="mode"]').getAttribute('aria-label'),dictionary[language]['cast.delivery']);
    assert.equal(await row.locator('.cast-this-run').innerText(),dictionary[language]['cast.optionsThisRun']);
    assert.equal(await page.evaluate(()=>window.originalRow===document.querySelector('[data-cast-device="one"]')),true);
    assert.equal(await page.locator('.cast-card').evaluate(n=>n.scrollWidth<=n.clientWidth+1),true);
    assert.deepEqual(await page.locator('#cast-discover').evaluate(n=>{
      const s=getComputedStyle(n);
      const range=new Range();range.selectNodeContents(n);
      const text=range.getBoundingClientRect(),box=n.getBoundingClientRect();
      return [box.height,s.fontSize,s.fontWeight,text.top>=box.top-.5&&text.bottom<=box.bottom+.5];
    }),[32,'12px','700',true]);
    for(const [selector,height] of [['[data-cast-connect="one"]',32],['[data-cast-device="one"] [data-cast-compatibility-test]',32]])assert.equal(await page.locator(selector).evaluate(n=>n.getBoundingClientRect().height),height);
    // A 34px surface around the 44px target that touch needs.
    assert.deepEqual(await row.locator('[data-cast-choice="picture"]').evaluate(n=>{const shell=n.parentElement.getBoundingClientRect();return [shell.height,n.getBoundingClientRect().height,document.elementFromPoint(shell.left+20,shell.top-3)===n];}),[34,44,true]);
    const geometry=await page.locator('.cast-card').evaluate(n=>{
      const card=n.getBoundingClientRect(),close=n.querySelector('#cast-close').getBoundingClientRect(),title=getComputedStyle(n.querySelector('h2'));
      return {close:[close.width,close.height],right:card.right-close.right,top:close.top-card.top,title:[title.fontSize,title.lineHeight],inset:parseFloat(getComputedStyle(n).paddingLeft)};
    });
    assert.deepEqual(geometry.close,[32,32]);assert.deepEqual(geometry.title,['18px','24px']);assert.equal(geometry.inset,20);
    assert.ok(Math.abs(geometry.top-16)<=1&&Math.abs(geometry.right-16)<=1,JSON.stringify(geometry));
  }
});

test('a list whose choice was sent gets the focus back, except on iOS where that opens it again',async t=>{
  for(const platform of ['ios','desktop']){
    const page=await openManage(t,{width:390,height:844,platform}),mode=page.locator('[data-cast-device="one"] [data-cast-choice="mode"]');
    await mode.focus();await mode.selectOption('live');assert.equal(await mode.isDisabled(),true);
    // Disabled, it loses the focus, here with the next frame. From then on only the page itself gives it back.
    await page.evaluate(()=>{const list=document.querySelector('[data-cast-device="one"] [data-cast-choice="mode"]');list.blur();window.opened=0;list.addEventListener('focus',()=>{opened+=1;});});
    await page.evaluate(()=>fixture.resolve({...state.data,cast:{...state.data.cast,devices:{one:{mode:'live'}}}}));await idle(page,'[data-cast-choice="mode"]');
    assert.deepEqual([await page.evaluate(()=>opened>0),await mode.evaluate(node=>document.activeElement===node)],platform==='ios'?[false,false]:[true,true],platform);
    const help=await page.locator('[data-cast-field="picture"] .cache-advanced-tooltip').first().textContent();
    assert.equal(help.includes(dictionary.zh['cast.picture.helpAway']),platform==='ios',platform);
  }
});

test('iOS shows one Manage entry and one active receiver name in its dialog', async t => {
  const page = await openManage(t, {width:390, height:844, platform:'ios'});
  await page.evaluate(() => fixture.update({
    cast: {connected:true, phase:'active', selected:'one', owns_playback:true,
      renderers:[{device_key:'one', label:'Living room'}], devices:{one:{mode:'live', picture:'composited', picture_automatic:false}}},
    cast_connection:{connected:true, room_name:'Living room', room_kind:'home', output:{pipeline_level:'L2'}},
    media_output:{target:'cast', requested_target:'cast', authorized:true, status:'streaming'},
  }));
  const dialog = page.locator('#cast-modal');
  assert.equal(await dialog.getByText('Living room', {exact:true}).filter({visible:true}).count(), 1);
  assert.equal(await dialog.locator('[data-cast-choice="picture"]').evaluate(n=>n.selectedOptions[0].text),dictionary.zh['cast.picture.composited']);
  const contentAxis=await dialog.evaluate(root=>{
    const card=root.querySelector('.cast-card'),box=card.getBoundingClientRect(),style=getComputedStyle(card);
    const title=root.querySelector('.selection-modal-head').getBoundingClientRect();
    const body=root.querySelector('.cast-body'),content=root.querySelector('.cast-receivers').getBoundingClientRect();
    const left=box.left+parseFloat(style.borderLeftWidth),right=box.right-parseFloat(style.borderRightWidth);
    return {title:title.left-left,left:content.left-left,right:right-content.right-(body.offsetWidth-body.clientWidth)};
  });
  for(const [edge,inset]of Object.entries(contentAxis))assert.ok(Math.abs(inset-20)<=1,edge+': '+JSON.stringify(contentAxis));
  await dialog.locator('#cast-close').click();
  await page.waitForFunction(() => document.getElementById('cast-modal').classList.contains('hidden'));
  const card = page.locator('#cast-settings');
  assert.equal(await card.getByRole('button',{name:dictionary.zh['cast.manage'],exact:true}).count(), 1);
  const connection=card.locator('.cast-heading #ktv-host-room-status');
  const activity=card.locator('.media-output-status');
  // One state at a time: what the output does replaces the plain connection.
  assert.equal(await connection.isVisible(),false);
  assert.equal(await card.locator('#cast-output-name').innerText(),'Living room');
  assert.equal(await activity.isVisible(),true);
  assert.equal(await activity.innerText(),dictionary.zh['mediaOutput.status.streaming']);
  await page.evaluate(()=>fixture.update({media_output:{status:'error',last_error:'cast_output_codec'}}));
  assert.equal(await connection.isVisible(),false);
  assert.equal(await activity.isVisible(),true);
  assert.equal(await activity.innerText(),dictionary.zh['mediaOutput.status.error']);
  const error=card.locator('#cast-info .media-output-error');
  assert.equal(await error.getAttribute('hidden'),null);
  assert.equal(await error.textContent(),dictionary.zh['mediaOutput.codec']);
  await page.evaluate(()=>fixture.update({
    cast:{phase:'recovering',connected:false,busy:true,auto_reconnect:{attempt:2,limit:3}},
    cast_connection:{connected:false},media_output:{status:'waiting',last_error:null},player_status:{is_paused:false},
  }));
  assert.equal(await activity.isVisible(),true);
  assert.equal(await activity.innerText(),dictionary.zh['cast.autoReconnect'].replace('{attempt}','2').replace('{limit}','3'));
  assert.equal(await card.getByRole('button',{name:dictionary.zh['cast.manage'],exact:true}).count(),1);
});

test('Host cast volume explains unsupported delivery and keeps its control geometry', async t => {
  const page = await openManage(t);
  await page.locator('#cast-close').click();
  await page.addStyleTag({content: read('volume-control.css')});
  await page.evaluate(html => {
    const host = new DOMParser().parseFromString(html, 'text/html');
    const controls = document.createElement('div');
    controls.className = 'stage-extended-controls';
    controls.append(host.getElementById('volume-panel'));
    document.body.append(controls);
    window.elements = {
      volumePanel: document.getElementById('volume-panel'),
      volumeSlider: document.getElementById('volume-slider'),
      volumeValue: document.getElementById('volume-value'),
      volumeMuteButton: document.getElementById('volume-mute-button'),
    };
    state.localPlayerVolume = 0.6;
    state.localPlayerMuted = false;
    state.volumeSaveSeq = 0;
    window.setClassToggle = (node, name, active) => node.classList.toggle(name, active);
    window.frontendPlaybackMode = () => 'local';
    window.activeLocalPlayerElements = () => ({});
    window.applyStoredVolumeToMountedPlayer = () => {};
    window.persistLocalVolumePreferences = () => {};
    window.recordPlaybackTrace = () => {};
    window.acceptHostStateSnapshot = next => { state.data = next; return true; };
    window.render = () => renderVolumeControls('local');
    window.volumeWrites = [];
    window.queueLocalPlayerSettingsWrite = (_path, body) => {
      volumeWrites.push(body);
      return new Promise(resolve => { window.finishVolumeWrite = resolve; });
    };
  }, read('index.html'));
  await page.addScriptTag({content: read('volume-control.js')});
  await page.addScriptTag({content: [
    appSection('const cacheAdvancedInfoHoverDelayMs', 'function syncVisiblePlaybackContextualTooltipPosition()'),
    appSection('function resetContextualTooltipPosition(', 'function renderProvidedRemoteQr('),
    appSection('function bindHostContextualInfo(', 'elements.hostWorkspaceButtons?.forEach'),
    appSection('function currentHostVolumePercent()', 'function networkDspUnavailable()'),
    appSection('function syncLocalPlayerSettingsFromSnapshot(', 'function queueLocalPlayerSettingsWrite('),
    appSection('async function setLocalPlayerVolumeAndMuted(', 'function audioVariantSwitchLocked('),
    appSection('globalThis.BilikaraVolumeControl?.bind({', 'elements.keyShiftDecButton?.addEventListener('),
  ].join('\n')});
  await page.evaluate(() => {
    window.renderCastVolume = (target, pipeline_level, volume_control, volume_error, percent = 35, volume = {}) => {
      const receiver_volume = volume_control === 'receiver' || volume.reconnecting
        ? {connection: 4, level: percent === null ? null : {percent, muted: false}, ...volume} : null;
      state.data.media_output = {target, pipeline_level, volume_control, volume_error, receiver_volume};
      renderVolumeControls('local');
    };
    window.acknowledgeHostVolumeRequest = () => {
      const output = state.data.media_output;
      const requested_level = {percent: volumeWrites.at(-1).volume_percent, muted: false};
      finishVolumeWrite({...state.data, media_output: {
        ...output, receiver_volume: {...output.receiver_volume, requested_level},
      }});
      delete window.finishVolumeWrite;
    };
    renderCastVolume('local', null, null);
  });
  const trigger = page.locator('button[aria-describedby="host-volume-info"]');
  const help = page.locator('#host-volume-network-help');
  const defaultHelp = page.locator('#host-volume-info [data-volume-default-help]');
  const controls = page.locator('#volume-slider, #volume-mute-button, #volume-value');
  const sizes = locator => locator.evaluateAll(nodes => nodes.map(node => {
    const {width, height} = node.getBoundingClientRect();
    return [width, height];
  }));
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  const controlSizes = await sizes(controls);
  assert.ok(controlSizes.every(([width, height]) => width > 0 && height > 0));
  await trigger.click();
  const cases = [
    ['cast', 'L0', 'unavailable', true],
    ['cast', 'L1', 'unavailable', true],
    ['cast', 'L1', null, true],
    ['cast', 'L1', 'receiver', false],
    ['cast', 'L1', 'host_gain', false],
    ['cast', 'L2', 'host_gain', false],
    ['cast', null, 'unavailable', true],
    ['local', null, null, false],
  ];
  for (const language of ['zh', 'en', 'ja']) {
    for (const [target, level, capability, blocked] of cases) {
      await page.evaluate(({language, target, level, capability}) => {
        fixture.language(language);
        renderCastVolume(target, level, capability);
      }, {language, target, level, capability});
      assert.equal(await trigger.isEnabled(), true);
      assert.equal(await help.isVisible(), blocked);
      assert.equal(await defaultHelp.isVisible(), !blocked);
      assert.equal(await help.textContent(), dictionary[language]['mediaOutput.volumeUnavailable']);
      assert.equal(await defaultHelp.textContent(), dictionary[language][
        capability === 'receiver' ? 'mediaOutput.volumeReceiverHelp' : 'player.volumeBoostHelp']);
      assert.deepEqual(await controls.evaluateAll(nodes => nodes.map(node => node.disabled)), Array(3).fill(blocked));
      assert.deepEqual(await controls.evaluateAll(nodes => nodes.map(node => node.getAttribute('aria-describedby'))),
        Array(3).fill(blocked ? 'host-volume-network-help' : null));
      assert.deepEqual(await sizes(controls), controlSizes);
    }
  }
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'unavailable', 'cast_receiver_volume_failed'));
  assert.equal(await help.isVisible(), true);
  assert.equal(await help.textContent(), dictionary.ja['mediaOutput.volumeReceiverFailed']);
  await page.evaluate(() => renderCastVolume('cast', 'L1', 'unavailable', 'cast_receiver_volume_failed'));
  assert.equal(await page.evaluate(message => fixture.messages.filter(value => value === message).length,
    dictionary.ja['mediaOutput.volumeReceiverFailed']), 1);
  await page.evaluate(() => closeCacheAdvancedInfo());
  const value = page.locator('#volume-value');
  await page.evaluate(() => {
    state.localPlayerVolume = 2.5;
    state.data.player_settings.volume_percent = 250;
    renderCastVolume('local', null, null);
  });
  assert.equal(await value.textContent(), '250%');
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'receiver'));
  assert.equal(await value.textContent(), '35%');
  await page.evaluate(() => {
    document.documentElement.dataset.hostPlatform = 'ios';
    document.documentElement.dataset.hostLayout = 'portrait';
  });
  await value.click();
  const editor = page.locator('.volume-adjust-popover');
  const draft = editor.locator('input[type="number"]');
  assert.equal(await editor.evaluate(node => node.contains(document.activeElement) && document.activeElement.tagName), 'BUTTON');
  await page.evaluate(() => {
    document.activeElement.click();
    document.documentElement.dataset.hostPlatform = 'desktop';
    delete document.documentElement.dataset.hostLayout;
  });
  await value.click();
  assert.equal(await draft.evaluate(node => node === document.activeElement), true);
  const steps = editor.locator('[data-volume-step]');
  assert.equal(await draft.getAttribute('max'), '100');
  assert.equal(await draft.inputValue(), '35');
  assert.equal(await editor.locator('.automatic-volume-section').isVisible(), false);
  await steps.first().click();
  assert.deepEqual(await page.evaluate(() => volumeWrites), [{volume_percent: 25, is_muted: false}]);
  assert.equal(await value.textContent(), '25%');
  await page.evaluate(() => acknowledgeHostVolumeRequest());
  await page.waitForFunction(() => !document.querySelector('[data-volume-close]').disabled);
  assert.equal(await draft.inputValue(), '25');
  assert.equal(await page.evaluate(() => state.data.media_output.receiver_volume.level.percent), 35);
  await steps.first().click();
  assert.deepEqual(await page.evaluate(() => volumeWrites.map(write => write.volume_percent)), [25, 15]);
  await page.evaluate(() => acknowledgeHostVolumeRequest());
  await page.waitForFunction(() => !document.querySelector('[data-volume-close]').disabled);
  assert.equal(await draft.inputValue(), '15');
  await page.evaluate(() => renderCastVolume('local', null, null, undefined, 35, {
    reconnecting: true, requested_level: {percent: 15, muted: false},
  }));
  assert.equal(await value.textContent(), '35% ↻');
  assert.equal(await help.textContent(), dictionary.ja['mediaOutput.volumeReconnecting']);
  assert.equal(await steps.first().isDisabled(), true);
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'receiver', undefined, 42));
  assert.equal(await value.textContent(), '42%', 'A Remote ACK updates Host without a song change');
  assert.equal(await draft.inputValue(), '42');
  await page.evaluate(() => renderCastVolume('local', null, null));
  assert.equal(await value.textContent(), '250%');
  assert.equal(await draft.inputValue(), '250');
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'unavailable', 'cast_receiver_volume_failed'));
  assert.equal(await value.textContent(), '—');
  assert.equal(await steps.first().isDisabled(), true);
  await page.evaluate(() => renderCastVolume('cast', 'L1', 'host_gain'));
  assert.equal(await draft.getAttribute('max'), '500');
  await draft.fill('85');
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'host_gain'));
  assert.equal(await draft.evaluate(node => document.activeElement === node && node.value === '85'), true);
  await editor.evaluate(dialog => Promise.allSettled(dialog.getAnimations().map(animation => animation.finished)));
  const stepSizes = await sizes(steps);
  assert.ok(stepSizes.every(([width, height]) => width > 0 && height > 0));
  await steps.first().click();
  await page.waitForFunction(() => typeof window.finishVolumeWrite === 'function');
  await page.evaluate(() => {
    renderCastVolume('cast', 'L1', 'unavailable');
    finishVolumeWrite();
  });
  await page.waitForFunction(() => !document.querySelector('[data-volume-close]').disabled);
  assert.deepEqual(await steps.evaluateAll(nodes => nodes.map(node => node.disabled)), [true, true]);
  assert.deepEqual(await sizes(steps), stepSizes);
  await page.evaluate(() => renderCastVolume('cast', 'L2', 'host_gain'));
  assert.deepEqual(await steps.evaluateAll(nodes => nodes.map(node => node.disabled)), [false, false]);
  assert.deepEqual(await sizes(steps), stepSizes);
  await page.evaluate(() => {
    renderCastVolume('cast', 'L0', 'receiver');
    renderCastVolume('cast', 'L0', 'unavailable', 'cast_receiver_volume_failed');
  });
  const dialogError = editor.locator('.volume-adjust-error');
  assert.equal(await dialogError.isVisible(), true);
  assert.equal(await dialogError.textContent(), dictionary.ja['mediaOutput.volumeReceiverFailed']);
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'receiver'));
  assert.equal(await dialogError.isVisible(), false);
  await page.evaluate(() => renderCastVolume('cast', 'L0', 'receiver', undefined, null, {unconfirmed: true}));
  assert.equal(await value.textContent(), '—');
  assert.equal(await draft.inputValue(), '');
  assert.equal(await steps.first().isDisabled(), true);
  assert.equal(await page.locator('#volume-mute-button').isDisabled(), true);
  assert.equal(await page.locator('#volume-slider').isEnabled(), true);
  assert.equal(await help.textContent(), dictionary.ja['mediaOutput.volumeReceiverUnknown']);
  await draft.fill('0');
  await draft.press('Enter');
  assert.equal(await page.evaluate(() => volumeWrites.at(-1).volume_percent), 0);
  await page.evaluate(() => acknowledgeHostVolumeRequest());
  await page.waitForFunction(() => !document.querySelector('[data-volume-close]').disabled);
  assert.equal(await value.textContent(), '0%*');
  assert.equal(await steps.last().isEnabled(), true);
  assert.equal(await help.textContent(), dictionary.ja['mediaOutput.volumeReceiverUnconfirmed']);
});

test('Remote cast volume reads the projected capability and cancels queued writes', async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport: {width: 393, height: 844}, hasTouch: true, reducedMotion: 'reduce'});
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => route.abort());
  await page.setContent(`<main class="playback-sheet is-open"><div class="playback-sheet-panel">
    <div class="playback-sheet-body"><div class="playback-sheet-secondary"></div></div></div></main>`);
  for (const file of ['accent-palette.css', 'remote.css', 'volume-control.css', 'ui-surfaces.css']) {
    await page.addStyleTag({content: read(file)});
  }
  await page.evaluate(({html, strings}) => {
    const markup = new DOMParser().parseFromString(html, 'text/html');
    const panel = markup.getElementById('remote-volume-panel');
    document.querySelector('.playback-sheet-secondary').append(panel);
    for (const node of panel.querySelectorAll('[data-i18n]')) node.textContent = strings[node.dataset.i18n];
    window.elements = {
      remoteVolumePanel: panel,
      remoteVolumeSlider: panel.querySelector('#remote-volume-slider'),
      remoteVolumeValue: panel.querySelector('#remote-volume-value'),
      remoteVolumeMuteButton: panel.querySelector('#remote-volume-mute-button'),
    };
    window.t = key => strings[key] || key;
    window.state = {
      data: {media_output: {target: 'local'}, state_revision: 1, player_settings: {volume_percent: 60}},
      remoteVolumeSaveSeq: 0, remoteLocalVolumePercent: null, remoteLocalMuted: null,
    };
    window.currentStateRevision = snapshot => snapshot.state_revision;
    window.stateEpochTransition = () => 'same';
    window.renderSignatureForSnapshot = snapshot => JSON.stringify(snapshot.media_output);
    window.syncRemoteEarMonitor = () => {};
    window.currentPlayerStatus = () => null;
    window.clearCurrentPlaybackClock = () => {};
    window.syncRemoteIdentityWithSnapshot = () => {};
    window.scheduleFavlistBrowseReloadFromState = () => {};
    window.frontendPlaybackMode = () => 'local';
    window.scheduleRender = () => renderRemoteVolumeControls('local', state.data.player_settings);
    window.calls = [];
    window.apiPost = (path, body) => {
      calls.push([path, body]);
      const output = state.data.media_output;
      const volume = output.receiver_volume;
      if (!volume) return state.data;
      const requested_level = {percent: body.volume_percent, muted: body.is_muted ?? false};
      return {...state.data, state_revision: state.data.state_revision + 1,
        media_output: {...output, receiver_volume: {...volume, requested_level}}};
    };
    window.volumeErrors = [];
    window.setFormMessage = message => volumeErrors.push(message);
    // The playback metadata popover is not part of this fixture; the modal key
    // dispatcher below only asks it to close.
    window.closePlaybackMetadataPopover = () => false;
    window.remoteVolumeCommitDebounceMs = 160;
    window.playerSettingsEchoSuppressMs = 1000;
  }, {html: read('remote.html'), strings: dictionary.en});
  const source = read('remote.js').replaceAll('\r\n', '\n');
  const section = (start, end) => {
    const from = source.indexOf(start), to = source.indexOf(end, from);
    assert.ok(from >= 0 && to > from, start);
    return source.slice(from, to);
  };
  await page.addScriptTag({content: read('volume-control.js')});
  await page.addScriptTag({content: [
    section('function applyStateSnapshot(', 'function clearEventStreamReconnectTimer('),
    section('function boundedRemoteVolumePercent(', 'function serverRemoteAvOffsetMs('),
    section('function serverRemoteVolumePercent(', 'function renderRemoteAvSyncControls('),
    section('function renderRemoteVolumeControls(', 'function renderRemoteKeyShiftControls('),
    section('function clearRemoteVolumeCommitTimer(', 'function hasLocalSplitMedia('),
    section('let remoteContextualInfoPositionFrame', 'elements.playbackSheetSummaryCopy?.addEventListener('),
    // The shared modal key dispatcher: Remote registers the volume editor with it.
    section('function trapFocusWithin(', 'registerRemoteModal("binding"'),
    section('document.addEventListener("click", (event) => {\n  if (\n    state.playbackMetadataPopoverField',
      'document.addEventListener("keydown"'),
    section('globalThis.BilikaraVolumeControl?.bind({', 'elements.remoteKeyShiftPanel?.addEventListener('),
  ].join('\n')});
  await page.evaluate(() => {
    window.updateVolumeProjection = output => applyStateSnapshot({
      ...state.data, state_revision: state.data.state_revision + 1, media_output: output,
    });
    scheduleRender();
  });
  const trigger = page.locator('button[aria-describedby="remote-volume-info"]');
  const tooltip = page.locator('#remote-volume-info');
  const notice = page.locator('#remote-volume-network-help');
  const controls = page.locator('#remote-volume-slider, #remote-volume-value, #remote-volume-mute-button');
  const steps = page.locator('#remote-volume-panel [data-volume-inline-step]');
  // Measure the slider display; the steps of the other one follow the same guard below.
  await page.locator('#remote-volume-panel .volume-control').evaluate(node => { node.dataset.volumeDisplay = 'slider'; });
  const measure = () => controls.evaluateAll(nodes => nodes.map(node => [node.offsetWidth, node.offsetHeight]));
  const initialSizes = await measure();
  assert.ok(initialSizes.every(([width, height]) => width > 0 && height > 0));
  await trigger.click();
  await tooltip.waitFor({state: 'visible'});
  for (const [target, pipeline_level, volume_control, blocked] of [
    ['cast', 'L0', 'unavailable', true],
    ['cast', 'L1', 'unavailable', true],
    ['cast', 'L1', 'receiver', false],
    ['cast', 'L1', 'host_gain', false],
    ['cast', 'L2', 'host_gain', false],
    ['cast', 'L1', undefined, true],
    ['local', null, null, false],
  ]) {
    const receiver_volume = volume_control === 'receiver' ? {connection: 4, level: {percent: 35, muted: false}} : null;
    await page.evaluate(update => updateVolumeProjection(update), {target, pipeline_level, volume_control, receiver_volume});
    await notice.waitFor({state: blocked ? 'visible' : 'hidden'});
    assert.equal(await notice.textContent(), dictionary.en['mediaOutput.volumeUnavailable']);
    assert.deepEqual(await controls.evaluateAll(nodes => nodes.map(node => node.disabled)), Array(3).fill(blocked));
    assert.deepEqual(await controls.evaluateAll(nodes => nodes.map(node => node.getAttribute('aria-describedby'))),
      Array(3).fill(blocked ? 'remote-volume-network-help' : null));
    assert.deepEqual(await steps.evaluateAll(nodes => nodes.map(node => node.disabled)), Array(4).fill(blocked));
    assert.deepEqual(await measure(), initialSizes);
    assert.equal(await page.locator('#remote-volume-value').textContent(), blocked ? '—' : receiver_volume ? '35%' : '60%');
  }
  await page.clock.install();
  const queued = await page.evaluate(async () => {
    updateVolumeProjection({target: 'cast', pipeline_level: 'L1', volume_control: 'host_gain'});
    await setRemoteVolumeSettings({volumePercent: 72}, {debounce: true});
    const queuedBefore = Boolean(state.remoteVolumeCommitTimer);
    updateVolumeProjection({target: 'cast', pipeline_level: 'L0', volume_control: 'host_gain'});
    const retainedDuringRedelivery = Boolean(state.remoteVolumeCommitTimer);
    updateVolumeProjection({target: 'cast', pipeline_level: 'L1', volume_control: 'unavailable'});
    return [queuedBefore, retainedDuringRedelivery, state.remoteVolumeCommitTimer, await setRemoteVolumeSettings({isMuted: true})];
  });
  assert.deepEqual(queued, [true, true, null, false]);
  assert.equal(await page.locator('#remote-volume-value').textContent(), '—');
  await page.clock.runFor(200);
  assert.deepEqual(await page.evaluate(() => calls), []);
  await page.evaluate(() => {
    const failed = {target: 'cast', pipeline_level: 'L1', volume_control: 'unavailable',
      volume_error: 'cast_receiver_volume_failed'};
    updateVolumeProjection(failed);
    updateVolumeProjection({...failed, pipeline_level: 'L0'});
  });
  assert.equal(await notice.textContent(), dictionary.en['mediaOutput.volumeReceiverFailed']);
  assert.deepEqual(await page.evaluate(() => volumeErrors), [dictionary.en['mediaOutput.volumeReceiverFailed']]);
  const receiverOutput = {target: 'cast', pipeline_level: 'L0', volume_control: 'receiver',
    receiver_volume: {connection: 4, level: {percent: 35, muted: false}}};
  const retained = await page.evaluate(async output => {
    updateVolumeProjection({...output, stream_generation: 4});
    await setRemoteVolumeSettings({volumePercent: 73}, {debounce: true});
    applyStateSnapshot({...state.data, current_item: {item_incarnation_id: 'next-song'},
      state_revision: state.data.state_revision + 1, media_output: {...output, stream_generation: 5}});
    return Boolean(state.remoteVolumeCommitTimer);
  }, receiverOutput);
  assert.equal(retained, true);
  await page.clock.runFor(200);
  assert.deepEqual(await page.evaluate(() => calls.splice(0)), [['/api/player/volume',
    {volume_percent: 73, expected_receiver_connection: 4}]]);
  const replacement = await page.evaluate(async output => {
    await setRemoteVolumeSettings({volumePercent: 72}, {debounce: true});
    updateVolumeProjection({...output, stream_generation: 6,
      receiver_volume: {connection: 5, level: {percent: 33, muted: false}}});
    return [state.remoteVolumeCommitTimer, state.remoteLocalVolumePercent];
  }, receiverOutput);
  assert.deepEqual(replacement, [null, null]);
  assert.equal(await page.locator('#remote-volume-value').textContent(), '33%');
  await page.clock.runFor(200);
  assert.deepEqual(await page.evaluate(() => calls), []);
  await page.evaluate(output => {
    for (const percent of [45, 55, 65]) {
      elements.remoteVolumeSlider.value = String(percent);
      elements.remoteVolumeSlider.dispatchEvent(new Event('input'));
    }
    // An SSE update arrives during the drag, before the debounced API call.
    updateVolumeProjection({...output, receiver_volume: {connection: 5, level: {percent: 33, muted: false}}});
  }, receiverOutput);
  assert.equal(await page.locator('#remote-volume-slider').inputValue(), '65');
  assert.equal(await page.locator('#remote-volume-value').textContent(), '65%');
  assert.deepEqual(await page.evaluate(() => calls), []);
  await page.clock.runFor(200);
  assert.deepEqual(await page.evaluate(() => calls.splice(0)), [['/api/player/volume',
    {volume_percent: 65, is_muted: false, expected_receiver_connection: 5}]]);
  await page.locator('#remote-volume-value').click();
  const editor = page.locator('.volume-adjust-popover');
  assert.equal(await editor.locator('input[type="number"]').inputValue(), '65');
  await editor.locator('[data-volume-step="-10"]').click();
  assert.deepEqual(await page.evaluate(() => calls), [['/api/player/volume',
    {volume_percent: 55, is_muted: false, expected_receiver_connection: 5}]]);
  assert.equal(await page.locator('#remote-volume-value').textContent(), '55%');
  assert.equal(await page.evaluate(() => state.data.media_output.receiver_volume.level.percent), 33);
  await page.evaluate(() => {
    const volume = state.data.media_output.receiver_volume;
    updateVolumeProjection({target: 'local', receiver_volume: {...volume, reconnecting: true}});
  });
  assert.equal(await page.locator('#remote-volume-value').textContent(), '33% ↻');
  assert.equal(await page.locator('#remote-volume-slider').isDisabled(), true);
  assert.equal(await notice.textContent(), dictionary.en['mediaOutput.volumeReconnecting']);
  await page.evaluate(output => updateVolumeProjection({...output,
    receiver_volume: {connection: 5, level: null, unconfirmed: true}}), receiverOutput);
  assert.equal(await page.locator('#remote-volume-value').textContent(), '—');
  assert.equal(await page.locator('#remote-volume-slider').isEnabled(), true);
  assert.equal(await editor.locator('[data-volume-step="-10"]').isDisabled(), true);
  assert.equal(await editor.locator('input[type="number"]').inputValue(), '');
  await editor.locator('input[type="number"]').fill('19');
  await editor.locator('input[type="number"]').press('Enter');
  assert.equal(await page.locator('#remote-volume-value').textContent(), '19%*');
  assert.equal(await notice.textContent(), dictionary.en['mediaOutput.volumeReceiverUnconfirmed']);
  assert.deepEqual(errors, []);
});

test('Host DSP controls follow L0/L1 availability without losing pending guards or help access',async t=>{
  const page=await openManage(t);
  await page.locator('#cast-close').click();
  await page.evaluate(html=>{
    const host=new DOMParser().parseFromString(html,'text/html');
    for(const id of ['key-shift-panel','av-sync-panel'])document.body.append(host.getElementById(id));
    document.body.insertAdjacentHTML('beforeend','<span id="dsp-existing-description" hidden>Existing description</span>');
    document.getElementById('key-shift-input').setAttribute('aria-describedby','dsp-existing-description');
    window.elements={keyShiftPanel:document.getElementById('key-shift-panel'),keyShiftInput:document.getElementById('key-shift-input'),keyShiftResetButton:document.getElementById('key-shift-reset-button'),avSyncPanel:document.getElementById('av-sync-panel'),avOffsetInput:document.getElementById('av-offset-input'),avOffsetResetButton:document.getElementById('av-offset-reset-button'),avDelayLockButton:document.getElementById('av-delay-lock-button')};
    window.setClassToggle=(n,k,v)=>n.classList.toggle(k,v);window.setTextContent=(n,v)=>n.textContent=v;window.currentAvOffsetMs=()=>0;window.activeLocalPlayerElements=()=>({});
  },read('index.html'));
  await page.addScriptTag({content:appSection('function networkDspUnavailable()', 'async function setLocalPlayerKeyShift(')+appSection('function renderAvSyncControls(', 'function createSplitPlayerStartupSynchronizer(')});
  const client=await page.context().newCDPSession(page);
  const {root}=await client.send('DOM.getDocument');
  for(const language of ['zh','en','ja'])for(const [target,level,blocked]of [['cast','L0',true],['cast',null,true],['cast','L1',false],['local','L0',false],['native','L1',false]]){
    await page.evaluate(({language,target,level})=>{fixture.language(language);state.data.media_output={target,pipeline_level:level};state.data.player_settings.key_shift=2;renderKeyShiftControls('local');renderAvSyncControls('local',{av_delay:{has_local_adjustment:true,lock_button_enabled:true}});},{language,target,level});
    for(const [panel,kind,key]of [['key-shift-panel','key-shift','player.keyShiftHint'],['av-sync-panel','av-sync','player.avSyncHint']]){
      const helpId=`host-${kind}-network-dsp`,infoId=`host-${kind}-info`;
      const trigger=page.locator(`button[aria-describedby="${infoId}"]`);
      assert.equal(await trigger.count(),1,'Only the info trigger describes the positioned bubble');
      assert.equal(await trigger.isEnabled(),true);
      assert.equal(await page.locator(`#${infoId} > span:not([hidden])`).textContent(),dictionary[language][blocked?'mediaOutput.dspUnavailable':key]);
      for(const control of await page.locator(`#${panel} input,#${panel} button:not(.cache-advanced-info-button)`).all()){
        assert.equal(await control.isDisabled(),blocked);
        const ids=(await control.getAttribute('aria-describedby')||'').split(/\s+/).filter(Boolean);
        assert.equal(ids.includes(infoId),false);
        assert.equal(ids.includes(helpId),blocked);
        assert.equal(ids.length,new Set(ids).size);
      }
      const {nodeId}=await client.send('DOM.querySelector',{nodeId:root.nodeId,selector:`#${panel} button.av-sync-step-button`});
      const {nodes}=await client.send('Accessibility.getPartialAXTree',{nodeId,fetchRelatives:false});
      assert.equal(nodes[0].ignored,false);
      assert.equal(nodes[0].description?.value||'',blocked?dictionary[language]['mediaOutput.dspUnavailable']:'','Disabled controls retain a localized accessible description even when the bubble is closed');
    }
    assert.equal(await page.locator('#key-shift-input').getAttribute('aria-describedby'),blocked?'dsp-existing-description host-key-shift-network-dsp':'dsp-existing-description');
  }
  await page.evaluate(()=>{elements.keyShiftResetButton.setAttribute('aria-busy','true');state.avOffsetSaving=true;renderKeyShiftControls('local');renderAvSyncControls('local',{});});
  assert.equal(await page.locator('#key-shift-reset-button').isDisabled(),true);assert.equal(await page.locator('#av-offset-input').isDisabled(),true);
});

// P10 review B1: real Host order with production cast-ui.js wiring. The
// disconnect revokes the ordinary session but asks Rust to keep the prepared
// Pure K room; start is sent only after that disconnect has settled.
test('Manage self-test disconnects with the prepared room retained before start',async t=>{
  const page=await openManage(t,{selfTest:true});
  await page.evaluate(()=>fixture.update({cast_connection:{room_name:'Room',connection_type:'purek'}}));
  await page.locator('[data-cast-device="one"] [data-cast-compatibility-test]').click();
  await page.locator('[data-test-start]').click();
  await page.waitForFunction(()=>fixture.calls.some(c=>c.path==='/api/cast/disconnect'));
  const paths=()=>page.evaluate(()=>fixture.calls.filter(c=>c.path).map(c=>c.path));
  assert.deepEqual(await page.evaluate(()=>fixture.calls.filter(c=>c.path==='/api/cast/disconnect')),[{path:'/api/cast/disconnect',payload:{retain_room:true}}]);
  assert.equal((await paths()).includes('/api/cast/self-test/start'),false);
  await page.evaluate(()=>{fixture.update({cast:{phase:'recovering',busy:true,operation_id:1}});fixture.resolve({accepted:true,operation_id:1},'/api/cast/disconnect');});
  await page.waitForTimeout(50);
  assert.equal((await paths()).includes('/api/cast/self-test/start'),false,'start waits for the disconnect to settle');
  await page.evaluate(()=>fixture.update({cast:{phase:'idle',busy:false,operation_id:1}}));
  await page.waitForFunction(()=>fixture.calls.some(c=>c.path==='/api/cast/self-test/start'));
  const order=await paths();
  assert.ok(order.indexOf('/api/cast/disconnect')<order.indexOf('/api/cast/self-test/start'),order.join());
  assert.deepEqual(await page.evaluate(()=>fixture.calls.find(c=>c.path==='/api/cast/self-test/start').payload),{generation:undefined,device_key:'one'});
  await page.evaluate(()=>fixture.resolve({accepted:true,generation:1},'/api/cast/self-test/start'));
  await idle(page,'[data-test-start]');
  assert.deepEqual(await page.evaluate(()=>fixture.messages),[]);
});

// P10 review N3 / plan decision 2: R1's receiver-free link check is part of
// next's pipeline test result in the settings output group.
for(const language of ['zh','en','ja'])test(`pipeline test result reports the R1 link check ${language}`,async t=>{
  const page=await openManage(t,{language});
  // A usable decoder makes next's pipeline test action available in settings.
  await page.evaluate(()=>{window.BilikaraNativeOutput={decoderKind:()=>'mse'};render();});
  const button=page.locator('#cast-pipeline-row .media-output-pipeline-test');
  const line=page.locator('#cast-pipeline-row .media-output-pipeline-check');
  assert.equal(await button.isVisible(),true);
  assert.equal(await line.isVisible(),false);
  const text=dictionary[language];
  await page.evaluate(()=>fixture.update({cast:{pipeline_running:true,pipeline_result:null}}));
  assert.equal(await line.textContent(),text['mediaOutput.pipelineCheck.running']);
  assert.equal(await line.isVisible(),true);
  assert.equal(await line.evaluate(node=>getComputedStyle(node).color),
    await page.locator('#cast-settings .media-output-status').evaluate(node=>getComputedStyle(node).color));
  await page.evaluate(()=>fixture.update({cast:{pipeline_running:false,pipeline_result:{ok:true,first_byte:true,sample_b:'verified'}}}));
  assert.equal(await line.isVisible(),false);
  assert.equal(await page.evaluate(()=>fixture.messages.at(-1)),text['mediaOutput.pipelineCheck.passed']);
  assert.equal(await line.getAttribute('role'),'status');
  await page.evaluate(()=>fixture.update({cast:{pipeline_result:{ok:true,first_byte:true,sample_b:'unavailable'}}}));
  assert.equal(await line.isVisible(),false);
  assert.equal(await page.evaluate(()=>fixture.messages.at(-1)),text['mediaOutput.pipelineCheck.passedNoSample']);
  await page.evaluate(()=>fixture.update({cast:{pipeline_result:{ok:false,code:'cast_pipeline_failed',sample_b:'verified'}}}));
  assert.equal(await line.textContent(),text['mediaOutput.pipelineCheck.failed'].replace('{reason}',text['cast.error.cast_pipeline_failed']));
  await page.evaluate(()=>fixture.update({cast:{pipeline_result:{ok:false,code:'not_a_known_code'}}}));
  assert.equal(await line.textContent(),text['mediaOutput.pipelineCheck.failed'].replace('{reason}',text['cast.error.unknown']));
  const style=await line.evaluate(n=>({size:getComputedStyle(n).fontSize,margin:getComputedStyle(n).marginTop,lineHeight:getComputedStyle(n).lineHeight}));
  assert.deepEqual(style,{size:'14px',margin:'0px',lineHeight:'20px'});
  assert.equal(await line.evaluate(node=>getComputedStyle(node).color),
    await page.locator('#cast-info .media-output-error').evaluate(node=>getComputedStyle(node).color),
    'a failed pipeline check keeps the shared danger text role');
  // A local preview retains an explicit stop action. A receiver change
  // retires the feedback for the prior program.
  await page.evaluate(()=>fixture.update({media_output:{target:'native'}}));
  assert.equal(await button.isVisible(),true);
  assert.equal(await button.textContent(),text['mediaOutput.pipelineStop']);
  await page.evaluate(()=>fixture.update({media_output:{target:'local',authorized:true}}));
  assert.equal(await button.isVisible(),false);
  assert.equal(await line.isVisible(),false);
  await page.evaluate(()=>fixture.update({media_output:{target:'local',authorized:false},cast:{pipeline_running:true,pipeline_result:null}}));
  // Stopping the pipeline test early cancels the check; it is not shown as a failure.
  await page.evaluate(()=>fixture.update({cast:{pipeline_running:false,pipeline_result:{ok:false,code:'cast_cancelled',sample_b:'verified'}}}));
  assert.equal(await button.isVisible(),true);
  assert.equal(await line.isVisible(),false);
  assert.equal(await line.textContent(),'');
  assert.equal((await page.locator('#cast-settings').innerText()).includes(text['cast.error.cast_cancelled']),false);
});

test('Host can confirm a scanned web handoff while casting without calling Pure K or replacing the output', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'en'});
  await page.evaluate(async()=>{
    fixture.update({cast_connection:{connected:true},cast:{connected:true,owns_playback:true},media_output:{target:'cast',stream_generation:17}});
    document.documentElement.dataset.nativeHost='true';
    window.BilikaraAndroidPlatform={openQrWebLink:async url=>{fixture.calls.push({openQr:url});return{opened:true};}};
    await fixtureDecode('https://example.org/pair?opaque=fixture');
  });
  assert.equal(await page.locator('#ktv-host-qr-preview').textContent(),'Destination: https://example.org');
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[]);
  await page.locator('#ktv-host-qr-open').click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{openQr:'https://example.org/pair?opaque=fixture'}]);
  assert.equal(await page.evaluate(()=>fixture.state.data.media_output.stream_generation),17);
  await page.evaluate(()=>fixtureDecode('https://wx.chunk.cn/projection/login?place_code=fixture'));
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),false);
  assert.match(await page.locator('#ktv-host-qr-preview').textContent(),/code of a casting device/);
  assert.equal(await page.evaluate(()=>fixture.calls.length),1);
});


test('LeBo H5 casting QR keeps the open-link handoff instead of third-party guidance', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  // Synthetic code with the real LeBo structure; the scene value is fake.
  const lebo='https://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?L=1&from=lebo&wr=1&scene=fixtureScene0';
  await page.evaluate(async lebo=>{
    document.documentElement.dataset.nativeHost='true';
    window.BilikaraAndroidPlatform={openQrWebLink:async url=>{fixture.calls.push({openQr:url});return{opened:true};}};
    // A vendor classification must not be consulted for an http(s) link.
    fixture.qrCodes['https://h5.hpplay.com.cn']='purek_qr_lebo';
    await fixtureDecode(lebo);
  },lebo);
  assert.equal(await page.locator('#cast-error').isVisible(),false);
  assert.equal(await page.locator('#ktv-host-qr-preview').textContent(),dictionary.zh['qr.web'].replace('{preview}','https://h5.hpplay.com.cn'));
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),true);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[]);
  await page.locator('#ktv-host-qr-open').click();
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{openQr:lebo}]);
  assert.equal(await page.locator('#ktv-host-qr-result').isVisible(),false);
});

test('third-party cast app scheme shows localized guidance and clears the previous web action', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  await page.evaluate(async()=>{
    await fixtureDecode('https://example.org/pair');
    fixture.qrCodes['lelink:']='purek_qr_lebo';
    await fixtureDecode('lelink://pair?token=qr-private');
  });
  assert.equal(await page.locator('#cast-error').isVisible(),true);
  assert.equal(await page.locator('#cast-error').innerText(),dictionary.zh['cast.receiverError.qr_lebo']);
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),false);
  assert.equal(await page.locator('#ktv-host-qr-copy').isVisible(),false);
  assert.equal(await page.locator('#cast-modal').innerText().then(text=>text.includes('qr-private')),false);
});

test('unknown QR scheme keeps the copy guidance and a Pure K standard code still prepares pairing', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  await page.evaluate(()=>fixtureDecode('example-app://pair?fixture=1'));
  assert.equal(await page.locator('#cast-error').isVisible(),false);
  assert.equal(await page.locator('#ktv-host-qr-copy').isVisible(),true);
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),false);
  assert.match(await page.locator('#ktv-host-qr-preview').textContent(),/example-app:\/\/pair/);
  const home='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678';
  await page.evaluate(home=>{void fixtureDecode(home);},home);
  await page.waitForFunction(()=>fixture.calls.some(call=>call.path==='/api/purek/prepare'));
  assert.deepEqual(await page.evaluate(()=>fixture.calls.map(call=>call.path)),['/api/purek/prepare']);
  assert.equal(await page.evaluate(()=>fixture.calls[0].payload.url),home);
});

test('a failed native web QR handoff leaves the result available for retry without touching the receiver', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'en'});
  await page.evaluate(async()=>{
    fixture.update({cast_connection:{connected:true},cast:{connected:true,owns_playback:true},media_output:{target:'cast',stream_generation:17}});
    document.documentElement.dataset.nativeHost='true';
    window.BilikaraAndroidPlatform={openQrWebLink:async()=>({opened:false})};
    await fixtureDecode('https://example.org/pair');
  });
  await page.locator('#ktv-host-qr-open').click();
  assert.match(await page.locator('#cast-error').innerText(),/could not open|no app|unable to open|couldn't open|cannot open/i);
  assert.equal(await page.locator('#ktv-host-qr-open').isEnabled(),true);
  assert.equal(await page.locator('#ktv-host-qr-result').isVisible(),true);
  assert.equal(await page.evaluate(()=>fixture.state.data.media_output.stream_generation),17);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[]);
  await page.evaluate(()=>fixtureDecode('unverifiedcast://pair/example'));
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),false);
  assert.equal(await page.locator('#ktv-host-qr-copy').isVisible(),true);
  await page.evaluate(()=>fixtureDecode('plain example'));
  assert.equal(await page.locator('#ktv-host-qr-copy').isVisible(),true);
  assert.match(await page.locator('#ktv-host-qr-preview').innerText(),/plain example/);
});

test('pipeline feedback distinguishes prerequisites, cancellation and failures, and retires old results after a song change', async t => {
  const page = await openManage(t, {language:'en'});
  await page.locator('#cast-close').click();
  await page.evaluate(()=>{
    window.BilikaraNativeOutput={decoderKind:()=> 'mse'};
    fixture.update({cast:{pipeline_running:true,pipeline_result:null},media_output:{target:'native',status:'streaming'}});
  });
  const result=page.locator('.media-output-pipeline-check');
  assert.equal(await result.innerText(),dictionary.en['mediaOutput.pipelineCheck.running']);
  const stop=page.locator('#cast-pipeline-row .media-output-pipeline-test');
  assert.equal(await stop.innerText(),dictionary.en['mediaOutput.pipelineStop']);
  assert.ok(await stop.evaluate(button=>button.offsetWidth<button.parentElement.clientWidth));
  const update=(running,result)=>page.evaluate(({running,result})=>fixture.update({cast:{pipeline_running:running,pipeline_result:result}}),{running,result});
  await update(false,{ok:false,code:'cast_no_media'});
  assert.equal(await result.innerText(),dictionary.en['cast.error.cast_no_media']);
  assert.equal(await result.evaluate(node=>node.classList.contains('is-error')),false);
  await update(true,null);
  await update(false,{ok:false,code:'cast_pipeline_failed'});
  assert.equal(await result.evaluate(node=>node.classList.contains('is-error')),true);
  await page.evaluate(()=>fixture.update({playback_generation:4,current_item:{id:'next'}}));
  assert.equal(await result.isVisible(),false);
  await update(true,null);
  await update(false,{ok:false,code:'cast_cancelled'});
  assert.equal(await result.isVisible(),false);
  await update(true,null);
  const success={ok:true,sample_b:'verified'};
  await update(false,success);
  await update(false,success);
  assert.equal(await result.isVisible(),false);
  const messages=await page.evaluate(()=>fixture.messages);
  assert.deepEqual(messages,[dictionary.en['mediaOutput.pipelineCheck.passed']]);
});

test('management announces a completed search once and keeps failed discovery retryable',async t=>{
  const page=await openManage(t,{platform:'ios',width:320});
  const button=page.locator('#cast-discover');
  for(const [index,outcome] of ['found','empty','failed'].entries()){
    const operation_id=index+1;
    await button.click();
    assert.equal(await button.innerText(),dictionary.zh['cast.searching']);
    await page.evaluate(({operation_id,outcome})=>{
      fixture.update({cast:{phase:'discovering',busy:true,operation_id}});
      fixture.resolve({accepted:true,operation_id});
      fixture.update({cast:{phase:'idle',busy:false,operation_id,discovery_outcome:outcome,
        renderers:outcome==='found'?[{device_key:'one',label:'Room'}]:[],
        error_code:outcome==='failed'?'cast_receiver_unreachable':null}});
    },{operation_id,outcome});
    await idle(page,'#cast-discover');
    await page.evaluate(()=>fixture.update({cast:{position:42}}));
    assert.equal(await button.isEnabled(),true);
    assert.equal(await button.innerText(),dictionary.zh[outcome==='failed'?'cast.searchRetry':'cast.discover']);
    assert.equal(await page.locator('#cast-empty').isVisible(),outcome==='empty','the button never stands alone in its row');
  }
  await page.evaluate(()=>fixture.update({cast:{discovery_outcome:'cancelled',error_code:null}}));
  assert.equal(await page.locator('#cast-empty').innerText(),dictionary.zh['cast.empty']);
  assert.deepEqual(await page.evaluate(()=>fixture.messages),[dictionary.zh['cast.foundCount'].replace('{count}','1'),dictionary.zh['cast.empty']]);
});

// Same-QR suppression (115): within 30 s of an explicit KTV authorization
// failure, Rust answers a rescan of the unchanged code with 409
// purek_qr_unchanged and submits nothing. Every Host scan entry explains it.
test('Host scan entries explain an unchanged room QR without exposing the code',async t=>{
  for(const language of ['zh','en','ja']){
    const page=await openManage(t,{platform:'android',width:390,language});
    const expected=dictionary[language]['cast.receiverError.qr_unchanged'];
    assert.ok(expected,'translated');
    if(language==='zh')assert.equal(expected,'二维码可能还没刷新，请等房台的码变化后再扫');
    // Camera / photo decode.
    const raw='https://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture';
    await page.evaluate(raw=>{void fixtureDecode(raw);},raw);
    await page.waitForFunction(()=>fixture.calls.some(call=>call.path==='/api/purek/prepare'));
    await page.evaluate(()=>fixture.reject('purek_qr_unchanged','/api/purek/prepare'));
    await page.waitForFunction(()=>!document.getElementById('cast-error').hidden);
    assert.equal(await page.locator('#cast-error').innerText(),expected,`${language} decode`);
    // Manual address entry.
    await page.locator('#cast-dlna-entry summary').click();
    await page.locator('#cast-dlna-url').fill(raw);await page.locator('#cast-address-confirmed').check();
    await page.locator('#cast-dlna-connect').click();
    assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/purek/prepare');
    await page.evaluate(()=>fixture.reject('purek_qr_unchanged'));await idle(page,'#cast-dlna-connect');
    assert.equal(await page.locator('#cast-error').innerText(),expected,`${language} manual`);
    // A connection carrying the new scan material.
    await page.locator('#cast-dlna-connect').click();
    await page.evaluate(raw=>{
      fixture.update({cast_connection:{room_kind:'home',room_name:'Home receiver',connection_type:'purek'}});
      fixture.resolve({connection_type:'purek',authorization_url:raw},'/api/purek/prepare');
    },raw);
    await page.waitForFunction(()=>!document.querySelector('#cast-submit').disabled);
    await page.locator('#cast-submit').click();
    assert.equal(await page.evaluate(()=>fixture.calls.at(-1).path),'/api/cast/connect');
    await page.evaluate(()=>fixture.reject('purek_qr_unchanged'));await idle(page,'#cast-submit');
    assert.equal(await page.locator('#cast-error').innerText(),expected,`${language} connect`);
    assert.doesNotMatch(await page.locator('#cast-error').innerText(),/purek_qr_unchanged/);
  }
});

// Cast download pacing: a Host-only Rust setting shown in the cast card. The
// write endpoint is a fixture here; Rust owns the value, version and 403/409.
const pacingRoute='/api/player/cast-download-pacing';
async function openPacing(t,options={}){
  const page=await openManage(t,options);
  await page.addScriptTag({content:appSection('async function apiPostStateSnapshot(','async function apiPostExactStateCommand(')});
  await page.evaluate(route=>{
    BilikaraCast.close({force:true});
    const base=window.apiPost;window.pacingRequests=[];
    window.apiPost=(path,payload)=>path===route
      ?new Promise((resolve,reject)=>pacingRequests.push({payload,resolve,reject})):base(path,payload);
    fixture.update({capabilities:{native_host:true}});
  },pacingRoute);
  await page.locator('#cast-modal').evaluate(async modal=>{
    await Promise.all(modal.getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{})));
  });
  return page;
}
const pacingToggle=page=>page.locator('#cast-download-pacing-toggle');
const pacingLabel=page=>page.locator('label[for="cast-download-pacing-toggle"]');
const pacingState=page=>page.evaluate(()=>{const n=document.getElementById('cast-download-pacing-toggle');
  return {visible:!document.getElementById('cast-download-pacing-settings').hidden,checked:n.checked,aria:n.getAttribute('aria-checked'),
    disabled:n.disabled,busy:n.getAttribute('aria-busy'),label:document.getElementById('cast-download-pacing-label').textContent};});

for(const platform of ['desktop','android'])test(`${platform} cast download pacing defaults on and follows the Rust snapshot`,async t=>{
  const page=await openPacing(t,{platform,width:platform==='desktop'?700:360});
  const label=dictionary.zh['cast.downloadPacing.label'];
  assert.deepEqual(await pacingState(page),{visible:true,checked:true,aria:'true',disabled:false,busy:null,label},'absent setting means on');
  assert.equal(await page.locator('#cast-download-pacing-help').textContent(),dictionary.zh['cast.downloadPacing.help']);
  const order=await page.evaluate(()=>{const wifi=document.getElementById('cast-wifi-settings'),pacing=document.getElementById('cast-download-pacing-settings');
    return Boolean(wifi.compareDocumentPosition(pacing)&Node.DOCUMENT_POSITION_FOLLOWING)&&wifi.parentElement===pacing.parentElement;});
  assert.equal(order,true,'the row follows the same-name Wi-Fi row in the cast card');
  await page.evaluate(()=>fixture.update({player_settings:{...state.data.player_settings,cast_download_pacing_enabled:false,cast_download_pacing_version:4}}));
  assert.deepEqual(await pacingState(page),{visible:true,checked:false,aria:'false',disabled:false,busy:null,label});
  await page.evaluate(()=>fixture.update({capabilities:{native_host:false}}));
  assert.equal((await pacingState(page)).visible,false,'only a native Host owns the setting');
});

// Records the switch exactly as it is when a message is shown.
const recordNotices=page=>page.evaluate(()=>{
  window.noticeLog=[];const base=window.setAppMessage;
  window.setAppMessage=(message,...rest)=>{const n=document.getElementById('cast-download-pacing-toggle');
    noticeLog.push({message,visible:!document.getElementById('cast-download-pacing-settings').hidden&&Boolean(n.closest('#cast-download-pacing-settings').getClientRects().length),checked:n.checked,aria:n.getAttribute('aria-checked'),disabled:n.disabled,busy:n.getAttribute('aria-busy'),
      label:document.getElementById('cast-download-pacing-label').textContent,version:state.data.player_settings.cast_download_pacing_version});
    return base(message,...rest);};
});
// Holds each /api/state read until the test answers it.
const holdStateReads=page=>page.evaluate(()=>{
  window.stateReads=[];const base=window.fetch;
  window.fetch=path=>path==='/api/state'?new Promise((resolve,reject)=>stateReads.push({resolve,reject})):base(path);
  window.answerStateRead=data=>stateReads.shift().resolve({ok:true,json:async()=>({ok:true,data})});
});
// The fixture starts without a version field; undefined means it never advanced.
const idleSwitch=(checked,version)=>({message:undefined,visible:true,checked,aria:String(checked),disabled:false,busy:null,label:dictionary.zh['cast.downloadPacing.label'],version});

test('cast download pacing write is busy-guarded and settles on the returned snapshot',async t=>{
  const page=await openPacing(t);
  const busy={visible:true,checked:false,aria:'false',disabled:true,busy:'true',label:dictionary.zh['cast.working']};
  await pacingLabel(page).click();
  assert.deepEqual(await pacingState(page),busy);
  await pacingLabel(page).click({force:true});
  await pacingToggle(page).evaluate(n=>n.dispatchEvent(new Event('change',{bubbles:true})));
  assert.deepEqual(await pacingState(page),busy,'a duplicate activation keeps the visual and assistive values together');
  assert.deepEqual(await page.evaluate(()=>pacingRequests.map(r=>r.payload)),[{enabled:false,expected_version:0}],'one request, carrying the read version');
  await page.evaluate(()=>{const next=structuredClone(state.data);next.state_revision++;next.revision++;
    next.player_settings={...next.player_settings,cast_download_pacing_enabled:false,cast_download_pacing_version:1};pacingRequests[0].resolve(next);});
  await idle(page,'#cast-download-pacing-toggle');
  assert.deepEqual(await pacingState(page),{visible:true,checked:false,aria:'false',disabled:false,busy:null,label:dictionary.zh['cast.downloadPacing.label']});
  await pacingLabel(page).click();
  assert.deepEqual(await page.evaluate(()=>pacingRequests[1].payload),{enabled:true,expected_version:1});
  // Rust may answer with a value other than the one requested; the snapshot wins.
  await page.evaluate(()=>{const next=structuredClone(state.data);next.state_revision++;next.revision++;
    next.player_settings={...next.player_settings,cast_download_pacing_enabled:false,cast_download_pacing_version:2};pacingRequests[1].resolve(next);});
  await idle(page,'#cast-download-pacing-toggle');
  assert.equal((await pacingState(page)).checked,false);
  assert.deepEqual(await page.evaluate(()=>fixture.messages),[]);
});

test('cast download pacing conflict stays busy while rereading and reports only after restoring the switch',async t=>{
  const page=await openPacing(t);
  await recordNotices(page);await holdStateReads(page);
  await pacingLabel(page).click();
  await page.evaluate(()=>pacingRequests[0].reject({status:409,code:'cast_download_pacing_changed'}));
  await page.waitForFunction(()=>stateReads.length===1);
  assert.deepEqual(await pacingState(page),{visible:true,checked:false,aria:'false',disabled:true,busy:'true',label:dictionary.zh['cast.working']},'busy during the reread');
  assert.deepEqual(await page.evaluate(()=>noticeLog),[],'no message before the reread settles');
  // Another Host session turned it off and on again: Rust now holds true at version 2.
  await page.evaluate(()=>{const next=structuredClone(state.data);next.state_revision++;next.revision++;
    next.player_settings={...next.player_settings,cast_download_pacing_enabled:true,cast_download_pacing_version:2};answerStateRead(next);});
  await page.waitForFunction(()=>noticeLog.length===1);
  assert.deepEqual(await page.evaluate(()=>noticeLog),[{...idleSwitch(true,2),message:dictionary.zh['cast.downloadPacing.conflict']}],
    'the refreshed switch is restored before the message');
  await pacingLabel(page).click();
  assert.deepEqual(await page.evaluate(()=>pacingRequests.map(r=>r.payload)),[{enabled:false,expected_version:0},{enabled:false,expected_version:2}],
    'nothing is resent automatically; the next activation uses the refreshed version');
});

for(const [name,failure] of [
  ['the reread fails',page=>page.evaluate(()=>stateReads.shift().reject(new TypeError('offline')))],
  ['the reread snapshot is rejected',page=>page.evaluate(()=>{const stale=structuredClone(state.data);stale.state_revision--;stale.revision--;
    stale.player_settings={...stale.player_settings,cast_download_pacing_enabled:true,cast_download_pacing_version:5};answerStateRead(stale);})],
])test(`cast download pacing conflict reports a failed save when ${name}`,async t=>{
  const page=await openPacing(t);
  await recordNotices(page);await holdStateReads(page);
  await pacingLabel(page).click();
  await page.evaluate(()=>pacingRequests[0].reject({status:409,code:'cast_download_pacing_changed'}));
  await page.waitForFunction(()=>stateReads.length===1);
  assert.deepEqual(await page.evaluate(()=>noticeLog),[]);
  await failure(page);
  await page.waitForFunction(()=>noticeLog.length===1);
  assert.deepEqual(await page.evaluate(()=>noticeLog),[{...idleSwitch(true,undefined),message:dictionary.zh['cast.downloadPacing.failed']}],
    'no refreshed claim without a newer version; the switch shows the committed value');
});

for(const [status,code] of [[409,'host_remote_mode'],[500,'internal']])test(`cast download pacing ${status} ${code} restores the switch without rereading`,async t=>{
  const page=await openPacing(t);
  await recordNotices(page);await holdStateReads(page);
  await pacingLabel(page).click();
  await page.evaluate(({status,code})=>pacingRequests[0].reject({status,code}),{status,code});
  await page.waitForFunction(()=>noticeLog.length===1);
  assert.equal(await page.evaluate(()=>stateReads.length),0,'only a version conflict rereads');
  assert.deepEqual(await page.evaluate(()=>noticeLog),[{...idleSwitch(true,undefined),message:dictionary.zh['cast.downloadPacing.failed']}]);
});

test('Remote has no cast download pacing control or write path',()=>{
  // The public transport may project the read-only setting; Remote never shows
  // the switch or calls the Host-only write route.
  for(const name of ['remote.html','remote.js','remote-transport-client.js'])
    assert.doesNotMatch(read(name),/cast-download-pacing|cast\.downloadPacing/,`${name} has no switch or write route`);
  for(const name of ['remote.html','remote.js'])
    assert.doesNotMatch(read(name),/cast_download_pacing/,`${name} does not read the setting`);
});

for(const language of ['zh','en','ja'])test(`320px ${language} cast download pacing row fits its card`,async t=>{
  const page=await openPacing(t,{width:320,platform:'android',language});
  await page.evaluate(value=>{fixture.language(value);render();},language);
  assert.equal(await page.locator('#cast-download-pacing-label').textContent(),dictionary[language]['cast.downloadPacing.label']);
  const geometry=await page.evaluate(()=>{const row=document.getElementById('cast-download-pacing-settings'),card=row.closest('.settings-section-card');
    const box=n=>n.getBoundingClientRect();const parts=[...row.querySelectorAll('#cast-download-pacing-label,.cache-preview-switch,.cache-advanced-info-button')].map(box);
    return {rowOverflow:row.scrollWidth-row.clientWidth,card:box(card),parts,docOverflow:document.documentElement.scrollWidth-innerWidth};});
  assert.ok(geometry.rowOverflow<=1,`row overflow ${geometry.rowOverflow}`);
  assert.ok(geometry.docOverflow<=0,`page overflow ${geometry.docOverflow}`);
  for(const part of geometry.parts)assert.ok(part.left>=geometry.card.left-0.5&&part.right<=geometry.card.right+0.5&&part.width>0,JSON.stringify(part));
});
