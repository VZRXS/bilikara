import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {readFileSync} from 'node:fs';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {ownedDirectory} from './libav_prerequisite_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, waitFor, removeAfterHosts} from './native_host_support.mjs';

let alpha, desktop;
before(async()=>{
  if(process.platform!=='linux') return;
  alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  desktop=process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
},{timeout:300000});
const qr=key=>'data:image/svg+xml;base64,'+Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="168" height="168"><rect width="168" height="168" fill="white"/><text x="20" y="84">Fixture ${key}</text></svg>`).toString('base64');
const login=key=>({state:'waiting',logged_in:false,message:'请使用哔哩哔哩 App 扫码登录',qr_image:qr(key),login_url:`https://account.bilibili.com/fixture-login?key=${key}`});

for(const engine of [chromium,webkit])for(const platform of ['desktop','android'])test(`${engine.name()} ${platform} QR and badge refresh keep the browser link in the same login generation`,{timeout:120000,skip:process.platform!=='linux'},async t=>{
  const home=ownedDirectory('login QR generation');removeAfterHosts(t, home);
  const android=platform==='android';
  const host=await RunningHost.start(android?alpha:desktop,home,android?[home,path.join(root,'static')]:['--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')],isolatedEnvironment(home),android);
  t.after(()=>host.close());
  const browser=await engine.launch();t.after(()=>browser.close());
  const context=await browser.newContext({viewport:android?{width:393,height:736}:{width:1280,height:900},hasTouch:android});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(android=>{
    localStorage.setItem('bilikara.update.automatic','false');
    if(android)window.BilikaraHostWindow={postMessage(raw){if(['enter','exit'].includes(raw))return;const {id}=JSON.parse(raw);queueMicrotask(()=>this.onmessage({data:JSON.stringify({id,ok:true,data:{layout:'auto',orientation:'system'}})}))}};
  },android);
  await context.route('**/*',r=>new URL(r.request().url()).origin===host.base?r.continue():r.abort());
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
  await page.evaluate(()=>{state.eventSource?.close();fetchState=async()=>{};setLanguage('zh');});
  // Install the isolated waiting state before opening desktop Settings, so no
  // provider request can be triggered by that surface's automatic startup.
  await page.evaluate(value=>{state.data.bbdown.login=value;renderBBDownLogin(value);},login('initial'));
  await page.locator(android?'[data-android-page="my"]':'#cache-settings-toggle').click();
  const image=page.locator('#bbdown-login-qr-image'),action=page.locator('#bbdown-login-refresh'),link=page.locator('#bbdown-login-link');
  await image.waitFor({state:'visible'});
  const quiet=await action.evaluate(n=>{
    const reference=document.querySelector('.remote-access-qr'),a=getComputedStyle(n),b=getComputedStyle(reference);
    return {login:[a.paddingTop,a.paddingRight,a.paddingBottom,a.paddingLeft],access:[b.paddingTop,b.paddingRight,b.paddingBottom,b.paddingLeft]};
  });assert.deepEqual(quiet.login,['3px','3px','3px','3px']);assert.deepEqual(quiet.login,quiet.access,'login and phone-access share one white-frame token');

  assert.equal(await page.locator('.bbdown-login-refresh').count(),0,'no separate text refresh button');
  assert.equal(await page.locator('#bbdown-login-message').textContent(),await page.evaluate(()=>t('service.scanWithBilibiliApp')));
  assert.equal(await page.locator('#bbdown-login-message').evaluate(n=>getComputedStyle(n).fontSize),'14px');
  let calls=0,nextFailure=false,release;
  await page.route('**/api/bbdown/login/start',async route=>{
    const key=String(++calls);assert.equal(route.request().postDataJSON().force,true);
    await new Promise(resolve=>{release=resolve;});
    if(nextFailure){nextFailure=false;return route.fulfill({status:503,json:{ok:false,error:'isolated login unavailable'}});}
    const snapshot=await page.evaluate(value=>({...state.data,state_revision:state.data.state_revision+1,bbdown:{...state.data.bbdown,login:value}}),login(key));
    return route.fulfill({json:{ok:true,data:snapshot}});
  });
  t.after(()=>release?.());
  async function pending(){
    await page.waitForFunction(()=>state.bbdownLoginRequesting);
    assert.equal(await action.isDisabled(),true);assert.equal(await action.getAttribute('aria-busy'),'true');
    assert.equal(await link.getAttribute('href'),null,'old link removed immediately, before response');
    assert.equal(await link.isVisible(),false);
    await page.evaluate(()=>{document.getElementById('bbdown-login-refresh').click();document.getElementById('bbdown-login-button').click();});
  }
  async function complete(key){
    await page.waitForFunction(()=>!state.bbdownLoginRequesting);
    assert.equal(await image.getAttribute('src'),qr(key));assert.equal(await link.getAttribute('href'),android?login(key).login_url:'https://account.bilibili.com/login');
    assert.equal(await action.isDisabled(),false);assert.equal(await action.getAttribute('aria-busy'),null);
  }
  await action.click();await pending();assert.equal(calls,1);release();await complete('1');
  await page.locator('#bbdown-login-button').click();await pending();assert.equal(calls,2);release();await complete('2');
  await page.evaluate(()=>{state.data.bbdown.login={state:'failed',logged_in:false,message:'二维码已过期，请重新生成'};renderBBDownLogin(state.data.bbdown.login);});
  await pending();assert.equal(calls,3);release();await complete('3');
  // Failure must restore the current still-valid QR/link and must not retry
  // forever while desktop Settings remains open.
  nextFailure=true;await action.click();await pending();assert.equal(calls,4);release();await complete('3');
  await page.evaluate(()=>renderBBDownLogin(state.data.bbdown.login));assert.equal(calls,4);
  await action.focus();await page.keyboard.press('Enter');await pending();assert.equal(calls,5);release();await complete('5');
  const opened=[];let finishLogin;
  await page.exposeFunction('fixtureOpenLogin',async url=>{
    opened.push(url);
    if(!android)await new Promise(resolve=>{finishLogin=resolve;});
  });
  await page.evaluate(platform=>{
    if(platform==='android')window.BilikaraAndroidPlatform={openLoginLink:url=>fixtureOpenLogin(url)};
    else window.__TAURI__={core:{invoke:(command,args)=>{if(command==='open_bilibili_login')return fixtureOpenLogin('native-login-window');if(command==='open_external_web_url')throw new Error('desktop login must not open the QR payload in a browser');return Promise.resolve({});}}};
  },platform);
  await link.click();
  if(!android){
    await page.waitForFunction(()=>state.bbdownWebLoginRequesting);
    await page.evaluate(()=>{
      document.getElementById('bbdown-login-link').click();
      document.getElementById('bbdown-login-refresh').click();
      document.getElementById('bbdown-login-button').click();
    });
    assert.equal(calls,5);assert.equal(await action.isDisabled(),true);
    await waitFor(()=>Boolean(finishLogin),'native login command must be pending');
    finishLogin();
  }
  await page.waitForFunction(()=>!document.getElementById('bbdown-login-link').hasAttribute('aria-busy'));
  assert.deepEqual(opened,[android?login('5').login_url:'native-login-window']);assert.equal(new URL(page.url()).origin,host.base);
  if(!android){
    await page.evaluate(()=>{
      window.__TAURI__.core.invoke=()=>Promise.reject('isolated login unavailable');
      fetchState=async()=>{throw new Error('isolated reconnect unavailable');};
    });
    await link.click();
    await page.waitForFunction(()=>!state.bbdownWebLoginRequesting&&!document.getElementById('bbdown-login-link').hasAttribute('aria-busy'));
    assert.equal(await action.isDisabled(),false);
    assert.equal(await action.getAttribute('aria-busy'),null);
  }
  for(const value of [{state:'starting'},{state:'failed'},{state:'logged_in',logged_in:true}]){
    await page.evaluate(value=>{state.data.bbdown.login={...value,login_url:'https://account.bilibili.com/old'};renderBBDownLogin(state.data.bbdown.login,{startIfNeeded:false});},value);
    if(android||value.logged_in){assert.equal(await link.getAttribute('href'),null);assert.equal(await link.isVisible(),false);}else{assert.equal(await link.getAttribute('href'),'https://account.bilibili.com/login');assert.equal(await link.isVisible(),true);}
  }
  assert.deepEqual(errors,[]);
});

// The Host words an expired login in Chinese; every page shows its own language.
// The table itself is checked against the Rust sources in login_messages.test.mjs.
const SENTENCES=[...readFileSync(path.join(root,'static/login-messages.js'),'utf8').split('const loginSentences = new Map([')[1].split(']);')[0].matchAll(/^    \["([^"]+)", "([^"]+)"\],$/gm)].map(([,text,key])=>[text,key]);
const EXPIRED='登录已过期，请重新扫码',i18n=JSON.parse(readFileSync(path.join(root,'static/i18n.json'),'utf8')).languages;
for(const engine of [chromium,webkit])for(const [name,platform,width] of [['desktop Host','desktop',1280],['phone Host','android',320]])test(`${engine.name()} ${name} words an expired login in its own language and in its own width`,{timeout:90000,skip:process.platform!=='linux'},async t=>{
  assert.ok(readFileSync(path.join(root,'rust-runtime/src/native_host/login.rs'),'utf8').includes(`"${EXPIRED}"`),'the sentence of the Host');
  const home=ownedDirectory('login expired');removeAfterHosts(t, home);
  const phone=platform!=='desktop';
  const host=await RunningHost.start(phone?alpha:desktop,home,phone?[home,path.join(root,'static')]:['--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')],isolatedEnvironment(home),phone);
  t.after(()=>host.close());
  const browser=await engine.launch();t.after(()=>browser.close());
  let starts=0;
  const context=await browser.newContext({viewport:{width,height:phone?700:900},hasTouch:phone});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
  await context.route('**/*',r=>{const url=new URL(r.request().url());if(url.pathname==='/api/bbdown/login/start')starts++;return url.origin===host.base?r.continue():r.abort();});
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse!==false&&state.data?.bbdown);
  // It expires while the page is open; opening the desktop settings later asks for a new code.
  const login=value=>page.evaluate(value=>{
    state.eventSource?.close();fetchState=async()=>{};
    state.data.bbdown={...state.data.bbdown,logged_in:value.logged_in,login:value};
    render();
  },value);
  await login({state:'logged_in',logged_in:true,message:'已登录'});
  await page.locator(phone?'[data-android-page="my"]':'#cache-settings-toggle').click();
  await login({state:'failed',logged_in:false,message:EXPIRED,qr_image:'',login_url:''});
  for(const language of ['zh','en','ja']){
    const words=i18n[language]['service.bilibiliLoginExpired'];
    await page.evaluate(language=>setLanguage(language),language);
    assert.equal(await page.evaluate(message=>localizedApiMessage(message),EXPIRED),words);
    assert.ok(SENTENCES.length>30);
    assert.deepEqual(await page.evaluate(list=>list.map(([text])=>localizedApiMessage(text)),SENTENCES),SENTENCES.map(([,key])=>i18n[language][key]));
    if(language!=='zh')assert.deepEqual(await page.evaluate(()=>[document.body.innerText,...[...document.querySelectorAll('[title],[aria-label]')].flatMap(n=>[n.title,n.getAttribute('aria-label')])].filter(text=>text?.includes('过期'))),[],language);
    const message=page.locator('#bbdown-login-message');await message.waitFor({state:'visible'});
    assert.equal(await message.textContent(),words);
    const box=await message.evaluate(n=>{const range=document.createRange();range.selectNodeContents(n);
      const panel=document.getElementById('bbdown-login-panel').getBoundingClientRect(),text=[...range.getClientRects()];
      return {inside:text.every(r=>r.left>=panel.left-.5&&r.right<=panel.right+.5&&r.bottom<=panel.bottom+.5),page:document.documentElement.scrollWidth<=innerWidth};});
    assert.deepEqual(box,{inside:true,page:true},language);
    // Every other sentence takes the same place and must fit it as well.
    assert.deepEqual(await page.evaluate(list=>{
      const node=document.getElementById('bbdown-login-message'),panel=document.getElementById('bbdown-login-panel'),kept=state.data.bbdown.login;
      const wrong=list.filter(([text])=>{
        renderBBDownLogin({...kept,message:text},{startIfNeeded:false});
        const range=document.createRange();range.selectNodeContents(node);const outer=panel.getBoundingClientRect(),rows=[...range.getClientRects()];
        return node.textContent!==localizedBBDownLoginMessage(text)||!rows.length||rows.some(r=>r.left<outer.left-.5||r.right>outer.right+.5||r.bottom>outer.bottom+.5)||document.documentElement.scrollWidth>innerWidth;
      });
      renderBBDownLogin(kept,{startIfNeeded:false});return wrong;
    },SENTENCES),[],language);
  }
  const cookie='环境变量 Cookie 未通过登录验证，已保留原登录状态；可在软件中重新登录',sources='曲库来源配置损坏，已备份原文件并恢复默认来源';
  for(const language of ['zh','en','ja']){
    await page.evaluate(language=>setLanguage(language),language);const words=i18n[language];
    // A restored login is worded by the Host's snapshot, in the title of the state.
    await login({state:'logged_in',logged_in:true,message:'Bilibili 已登录（设备私有存储）'});
    assert.equal(await page.locator('#bbdown-status-row').getAttribute('title'),`Bilibili ${words['login.savedOnDevice']}`);
    for(const [text,shown] of [[cookie,words['login.environment']],[' '+sources,words['startup.sourcesRestored']],[`${cookie} ${sources}`,`${words['login.environment']} ${words['startup.sourcesRestored']}`],['新的启动警告','新的启动警告']]){
      const toast=await page.evaluate(text=>{
        state.startupWarningSeen='';acceptHostStateSnapshot({...state.data,state_revision:state.data.state_revision+1,startup_warning:text});
        const node=document.getElementById('app-toast'),box=node.getBoundingClientRect();
        return {text:node.textContent.trim(),inside:box.width>0&&box.left>=0&&box.right<=innerWidth&&box.top>=0&&box.bottom<=innerHeight&&node.scrollWidth<=node.clientWidth+1};
      },text);
      assert.deepEqual(toast,{text:shown,inside:true},`${language}: ${text}`);
    }
    await page.evaluate(()=>{state.data={...state.data,startup_warning:''};});
  }
  if(platform==='desktop'){
    // The login window answers with a sentence of its own.
    await login({state:'failed',logged_in:false,message:EXPIRED,qr_image:'',login_url:''});
    await page.evaluate(()=>{window.__TAURI__={core:{invoke:async()=>{throw '登录窗口已超时，请重试或扫码登录';}}};});
    await page.locator('#bbdown-login-link').click();
    await page.waitForFunction(text=>document.getElementById('app-toast').textContent.includes(text),i18n.ja['login.windowTimeout']);
  }
  assert.deepEqual([errors,starts],[[],0]);
});

// Where no code stands, a button asks for one: after a failed login, an expired login and an expired code.
const WITHOUT_CODE=['B 站登录请求失败，请检查网络后重试',EXPIRED,'二维码已过期，请重新生成'];
for(const engine of [chromium,webkit])for(const [platform,width] of [['desktop',1280],['android',320]])test(`${engine.name()} ${platform} offers a button where the login code is missing`,{timeout:120000,skip:process.platform!=='linux'},async t=>{
  assert.ok(readFileSync(path.join(root,'rust-runtime/src/login_service.rs'),'utf8').includes(`"${WITHOUT_CODE[2]}"`),'the sentence of the Host');
  const home=ownedDirectory('login without code');removeAfterHosts(t, home);
  const phone=platform==='android';
  const host=await RunningHost.start(phone?alpha:desktop,home,phone?[home,path.join(root,'static')]:['--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')],isolatedEnvironment(home),phone);
  t.after(()=>host.close());
  const browser=await engine.launch();t.after(()=>browser.close());
  const context=await browser.newContext({viewport:{width,height:phone?700:900},hasTouch:phone,isMobile:phone});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
  await context.route('**/*',r=>new URL(r.request().url()).origin===host.base?r.continue():r.abort());
  const asked=[];let answer;t.after(()=>answer?.({status:503,json:{ok:false,error:'closed'}}));
  await context.route('**/api/bbdown/login/start',async route=>{asked.push(route.request().postDataJSON().force);await route.fulfill(await new Promise(resolve=>{answer=resolve;}));});
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
  const show=value=>page.evaluate(value=>{
    state.eventSource?.close();fetchState=async()=>{};
    state.bbdownExpiredRetryHandled=true; // The one renewal of an expired code has its own test above.
    state.data.bbdown={...state.data.bbdown,logged_in:value.logged_in,login:value};render();
  },value);
  const reply=async value=>answer({json:{ok:true,data:await page.evaluate(value=>({...state.data,state_revision:state.data.state_revision+1,bbdown:{...state.data.bbdown,login:value}}),value)}});
  const button=page.locator('#bbdown-login-refresh'),message=page.locator('#bbdown-login-message'),image=page.locator('#bbdown-login-qr-image');
  const failed=message=>({state:'failed',logged_in:false,message,qr_image:'',login_url:''});
  const seen=()=>button.evaluate(n=>{
    const box=n.getBoundingClientRect(),style=getComputedStyle(n),range=document.createRange();range.selectNodeContents(n);
    const panel=document.getElementById('bbdown-login-panel').getBoundingClientRect(),details=document.querySelector('.bbdown-login-qr-details').getBoundingClientRect(),text=[...range.getClientRects()].filter(r=>r.width);
    return {name:n.getAttribute('aria-label')||n.innerText.trim(),title:n.title,busy:n.getAttribute('aria-busy'),disabled:n.disabled,
      height:Math.abs(box.height-44)<0.001?44:box.height,radius:style.borderTopLeftRadius,font:style.fontSize,outline:[style.borderTopWidth,style.borderTopStyle],
      inside:box.left>=panel.left-.5&&box.right<=details.left+.5&&text.length>0&&text.every(r=>r.left>=box.left+8&&r.right<=box.right-8)&&details.right<=panel.right+.5,
      page:document.documentElement.scrollWidth<=innerWidth};});
  const words=(language,key)=>i18n[language][key];
  const ready=name=>({name,title:'',busy:null,disabled:false,height:44,radius:'14px',font:'16px',outline:['1px','solid'],inside:true,page:true});

  await show({state:'logged_in',logged_in:true,message:'已登录'});
  await page.locator(phone?'[data-android-page="my"]':'#cache-settings-toggle').click();
  for(const language of ['zh','en','ja']){
    await page.evaluate(language=>setLanguage(language),language);
    for(const text of WITHOUT_CODE){
      await show(failed(text));await button.waitFor({state:'visible'});
      assert.deepEqual(await seen(),ready(words(language,'service.getQr')),`${language}: ${text}`);
      assert.equal(await message.textContent(),words(language,Object.fromEntries(SENTENCES)[text]),`${language}: ${text}`);
      if(language!=='zh')assert.notEqual(await message.textContent(),text);
    }
    // The Host has begun, but its code is still to come.
    await show({state:'starting',logged_in:false,message:'正在生成 B 站登录二维码',qr_image:'',login_url:''});
    assert.deepEqual(await seen(),{...ready(words(language,'service.gettingQr')),busy:'true',disabled:true},language);
    assert.equal(await message.textContent(),words(language,'service.qrPreparing'));
  }
  assert.deepEqual(asked,[],'showing the button asks for nothing');

  const badge=page.locator('#bbdown-login-button'),point=(target,options)=>phone?target.tap(options):target.click(options);
  const entries=()=>page.evaluate(()=>['bbdown-login-refresh','bbdown-login-button'].map(id=>document.getElementById(id)).map(n=>[n.disabled,n.getAttribute('aria-busy')]));
  const FREE=[[false,null],[false,null]],BUSY=[[true,'true'],[true,'true']];
  // Neither entry may send a second request, whether pressed for real or by script.
  const pressBoth=async()=>{
    for(const target of [button,badge])await point(target,{force:true});
    await page.evaluate(()=>{document.getElementById('bbdown-login-refresh').click();document.getElementById('bbdown-login-button').click();return startBBDownLogin({force:true});});
  };
  // One press, one request, by keyboard and by pointer and from the badge; busy until the code is there.
  for(const [index,press] of [async()=>{await button.focus();await page.keyboard.press('Enter');},()=>point(button),()=>point(badge)].entries()){
    await show(failed(EXPIRED));await press();
    await waitFor(()=>asked.length===index+1,'the button asks for a code');
    await pressBoth();
    assert.deepEqual(await entries(),BUSY);
    assert.deepEqual(await seen(),{...ready(words('ja','service.gettingQr')),busy:'true',disabled:true});
    assert.equal(await message.evaluate(n=>n.classList.contains('is-error')),false);
    await reply({state:'starting',logged_in:false,message:'正在生成 B 站登录二维码',qr_image:'',login_url:''});
    await page.waitForFunction(()=>!state.bbdownLoginRequesting);
    assert.deepEqual(await entries(),BUSY,'both entries wait for the code, not only for the answer');
    await pressBoth();await page.evaluate(()=>render());
    assert.deepEqual([await entries(),asked.length],[BUSY,index+1],'the login being made is not replaced');
    await show(login('fresh'));await image.waitFor({state:'visible'});
    assert.deepEqual(await entries(),FREE);
    assert.deepEqual(await button.evaluate(n=>[n.getAttribute('aria-label'),n.title,n.innerText.trim(),n.disabled,n.getAttribute('aria-busy'),n.classList.contains('toolbar-button')]),
      [words('ja','service.regenerateQr'),words('ja','service.regenerateQr'),'',false,null,false]);
    if(!index)assert.equal(await page.evaluate(()=>document.activeElement.id),'bbdown-login-refresh','the keyboard stays at the button');
    else assert.equal(await button.evaluate(n=>n.matches(':focus-visible')),false,'a press leaves no keyboard line');
  }
  // A request that fails gives the button back.
  await show(failed(EXPIRED));await button.click();await waitFor(()=>asked.length===4,'a fourth request');
  await answer({status:503,json:{ok:false,error:'isolated login unavailable'}});
  await page.waitForFunction(()=>!state.bbdownLoginRequesting);
  assert.deepEqual(await seen(),ready(words('ja','service.getQr')));
  assert.deepEqual([await entries(),asked],[FREE,[true,true,true,true]]);
  // So does a code that never came. A finished login frees the badge to log out.
  const starting={state:'starting',logged_in:false,message:'正在生成 B 站登录二维码',qr_image:'',login_url:''};
  await show(starting);assert.deepEqual(await entries(),BUSY);
  await show(failed(WITHOUT_CODE[0]));assert.deepEqual(await entries(),FREE);
  await show(starting);await show({state:'logged_in',logged_in:true,message:'Bilibili 已登录'});
  assert.deepEqual((await entries())[1],[false,null],'Log out is not held');
  let leave;const left=[];
  await context.route('**/api/bbdown/logout',async route=>{left.push(1);await new Promise(resolve=>{leave=resolve;});await route.fulfill({status:503,json:{ok:false,error:'isolated logout unavailable'}});});
  await point(badge);if(phone)await point(badge); // A phone asks once more.
  await waitFor(()=>left.length===1,'the logout is sent');
  await page.evaluate(()=>render());assert.deepEqual((await entries())[1],[true,'true'],'a snapshot does not free a running logout');
  leave();await page.waitForFunction(()=>!state.bbdownLogoutRequesting);
  assert.deepEqual([(await entries())[1],left.length],[[false,null],1]);
  await show(failed(EXPIRED));

  // Coming back to the page: the desktop asks for a code by itself, a phone waits for a press.
  if(phone){await page.locator('[data-android-page="playback"]').click();await page.locator('[data-android-page="my"]').click();}
  else{await page.locator('#cache-settings-toggle').click();await page.locator('#cache-settings-toggle').click();await waitFor(()=>asked.length===5,'the desktop asks by itself');}
  await button.waitFor({state:'visible'});
  await page.waitForTimeout(300);
  assert.equal(asked.length,phone?4:5);
  assert.deepEqual(errors,[]);
});

for(const [platform,width,height] of [['desktop',1280,900],['android',393,736]])test(`${platform} draw page leads to the sign-in and asks for a code`,{timeout:90000,skip:process.platform!=='linux'},async t=>{
  const home=ownedDirectory('login from draw');removeAfterHosts(t, home);
  const phone=platform==='android';
  const host=await RunningHost.start(phone?alpha:desktop,home,phone?[home,path.join(root,'static')]:['--data-dir',path.join(home,'data'),'--static-dir',path.join(root,'static')],isolatedEnvironment(home),phone);
  t.after(()=>host.close());
  const browser=await chromium.launch();t.after(()=>browser.close());
  const context=await browser.newContext({viewport:{width,height},hasTouch:phone,isMobile:phone});
  await context.addCookies([...host.cookies].map(([name,value])=>({name,value,url:host.base})));
  await context.addInitScript(()=>localStorage.setItem('bilikara.update.automatic','false'));
  await context.route('**/*',r=>new URL(r.request().url()).origin===host.base?r.continue():r.abort());
  let asked=0;
  await context.route('**/api/bbdown/login/start',async route=>{asked+=1;await route.fulfill({status:503,json:{ok:false,error:'isolated login unavailable'}});});
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(host.base);await page.waitForFunction(()=>typeof state!=='undefined'&&state.hasValidStateResponse);
  await page.evaluate(()=>{state.eventSource?.close();fetchState=pollHostState=async()=>{};setLanguage('zh');activateHostWorkspace('random');});
  const draw=page.locator('#gatcha-button');
  assert.equal(await draw.textContent(),'去登录');
  await draw.click();
  await waitFor(()=>asked>0,'the sign-in asks for a code');
  // The menu takes a moment to open; the code is asked for at its beginning.
  await page.waitForFunction(()=>{const button=document.getElementById('bbdown-login-button'),box=button.getBoundingClientRect();
    return document.elementFromPoint(box.left+box.width/2,box.top+box.height/2)?.closest('button')===button;},null,{timeout:10000}).catch(()=>{});
  const shown=await page.evaluate(()=>{
    const button=document.getElementById('bbdown-login-button'),box=button.getBoundingClientRect();
    return {settings:document.documentElement.dataset.hostSettings??null,workspace:state.activeHostWorkspace,
      reachable:document.elementFromPoint(box.left+box.width/2,box.top+box.height/2)?.closest('button')===button};
  });
  assert.equal(shown.reachable,true,JSON.stringify(shown));
  if(phone)assert.equal(shown.settings,'false',JSON.stringify(shown));
  else assert.equal(shown.workspace,'random','the runtime menu opens over the draw page');
  if(phone){
    // The answer to the last code can come in between; the same button would then sign out.
    await page.waitForFunction(()=>!state.bbdownLoginRequesting);
    assert.deepEqual(await page.evaluate(async()=>{
      const seen=[],login=(logged_in,phase)=>{state.data={...state.data,bbdown:{...state.data.bbdown,logged_in,login:{state:phase,logged_in}}};renderBBDownLogin(state.data.bbdown.login);};
      elements.bbdownLoginButton.addEventListener('click',event=>{event.stopImmediatePropagation();seen.push(state.data.bbdown.login.logged_in);},true);
      for(const signedIn of [false,true]){
        login(false,'idle');openBilibiliSignIn();if(signedIn)login(true,'logged_in');
        for(let i=0;i<3;i+=1)await new Promise(requestAnimationFrame);
      }
      return seen;
    }),[false]);
  }
  assert.deepEqual(errors,[]);
});
