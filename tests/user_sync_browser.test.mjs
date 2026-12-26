import assert from 'node:assert/strict';
import { before, test } from 'node:test';
import { chromium, webkit } from 'playwright';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { root } from './desktop_construction_support.mjs';
import { HttpClient, RunningHost, isolatedEnvironment, waitFor } from './native_host_support.mjs';
import { localServer } from './video_service_fixture.mjs';
import { buildNativeAlpha, buildNativeHost } from './native_runtime_artifacts.mjs';

let desktop, android;
before(async () => {
  desktop = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
  android = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
}, {timeout: 300000});
const evidence=process.env.BILIKARA_USER_SYNC_SCREENSHOTS;

async function checkSuppressionRow(page, prompt) {
  const row = prompt.locator('label[for="remote-names-suppress"]');
  const checkbox = row.getByRole('checkbox');
  for (const [language, label] of [['en','Don’t ask again'], ['zh','不再提示此消息'], ['ja','次回から表示しない']]) {
    await page.evaluate(language => setLanguage(language), language);
    assert.equal(await row.innerText(), label);
    const bounds = await prompt.boundingBox();
    const line = await row.boundingBox();
    const box = await checkbox.boundingBox();
    const caption = await row.locator('span').boundingBox();
    assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= page.viewportSize().width, language);
    assert.ok(await prompt.evaluate(el => el.scrollWidth <= el.clientWidth), language);
    assert.ok(line.height >= 44 && caption.x + caption.width <= line.x + line.width, language);
    assert.deepEqual([box.width, box.height], [18, 18], language);
    await prompt.locator('#remote-names-close').focus();
    await page.keyboard.press('Tab');
    const focus = await checkbox.evaluate(el => {
      const style = getComputedStyle(el);
      return {active:document.activeElement===el, visible:el.matches(':focus-visible'),
        line:[style.outlineStyle,style.outlineWidth,style.outlineOffset],
        color:style.outlineColor,shadow:style.boxShadow,platform:document.documentElement.dataset.hostPlatform};
    });
    assert.ok(focus.active && focus.visible, language);
    assert.deepEqual(focus.line, ['solid','1px','-1px'], language);
    assert.notEqual(focus.color, 'rgba(0, 0, 0, 0)', language);
    assert.doesNotMatch(focus.shadow, /0px 0px 0px 3px/, language);
    await row.getByText(label, {exact:true}).click();
    assert.equal(await checkbox.isChecked(), true, language);
    await row.click({position:{x:line.width - 2, y:line.height / 2}});
    assert.equal(await checkbox.isChecked(), false, language);
  }
}

test('desktop and Android share private sync settings, singer selection and management', {
  timeout:120000
},async t=>{
  const browser=await chromium.launch({headless:true,executablePath:process.env.BILIKARA_BROWSER_EXECUTABLE,
    args:['--disable-background-networking']});
  t.after(()=>browser.close());
  const singer={singer_id:'10000000-0000-4000-8000-000000000001',display_name:'小梅',last_used_at:2,name_updated_at:1};
  const singers = [singer];
  for (let i = 2; i <= 30; i++) {
    singers.push({...singer, last_used_at:1, singer_id: '10000000-0000-4000-8000-'+String(i).padStart(12,'0'), display_name: '歌手 '+i});
  }
  // Another device created a second profile for the same name: 30 profiles,
  // 29 distinct previous names.
  singers[29].display_name = singers[28].display_name;
  const distinctNames = new Set(singers.map(s => s.display_name)).size;
  const cloud={singers,songs:[],sources:[],favlists:[]};
  const calls=[];
  const worker=await localServer(req=>{calls.push(req.method);return {data:cloud};});
  t.after(()=>worker.close());
  for(const phone of [false,true]){
    const home=await mkdtemp(path.join(tmpdir(),'user-sync-ui-')),data=path.join(home,'data');
    t.after(()=>rm(home,{recursive:true,force:true}));await mkdir(data);
    if(!phone)await writeFile(path.join(data,'.bilikara-desktop-rust-preview'),'desktop-rust-preview-v1\n');
    const cookie='DedeUserID=42; SESSDATA=fixture; bili_jct=fixture';
    await writeFile(path.join(data,phone?'bilibili-login.json':'BBDown.data'),phone?JSON.stringify({schema_version:1,cookie}):cookie);
    await writeFile(path.join(data,'native-library-defaults.json'),'{"schema_version":1}');
    const env={...isolatedEnvironment(home),BILIKARA_USER_SYNC_URL:worker.base};
    const host=await RunningHost.start(phone?android:desktop,home,phone?[data,path.join(root,'static')]:
      ['--headless','--port','0','--data-dir',data,'--static-dir',path.join(root,'static')],env,phone);
    const ctx=await browser.newContext({viewport:phone?{width:390,height:844}:{width:1440,height:900},hasTouch:phone,isMobile:phone,locale:'zh-CN'});
    try{
      await waitFor(async()=>(await host.api('/api/user-sync')).status==='ready','restore');
      const remote=new HttpClient(host.base);await remote.request('/remote');
      assert.equal((await remote.request('/api/user-sync')).status,403);
      assert.equal('user_sync' in await remote.api('/api/state'),false);
      await ctx.route('**/*',r=>new URL(r.request().url()).hostname==='127.0.0.1'?r.continue():r.abort());
      await ctx.addInitScript(phone=>{
        localStorage.setItem('bilikara.update.automatic','false');
        if(phone)window.BilikaraHostWindow={postMessage(raw){
          if(raw==='enter'||raw==='exit')return;const {id}=JSON.parse(raw);
          queueMicrotask(()=>this.onmessage({data:JSON.stringify({id,ok:true,data:{layout:'auto',orientation:'system'}})}));
        }};
      },phone);
      const page=await ctx.newPage();page.setDefaultTimeout(10000);
      await page.goto(host.bootstrapUrl);
      await page.waitForFunction(()=>window.BilikaraUserSync && typeof state!=='undefined' && state.data && state.data.user_sync && state.data.user_sync.status==='ready');
      async function go(name){
        if(phone){
          await page.locator('[data-android-page="'+(name==='settings'?'my':name)+'"]').click();
          if(name==='settings')await page.locator('#android-open-settings').click();
        }else{await page.locator('#work-rail-'+name).click();}
      }
      await go('settings');
      assert.equal(await page.locator('#remote-names-prompt').isVisible(), false, 'restored login');
      const guestContext = await browser.newContext({ viewport:{width:360,height:740}, locale:'ja', reducedMotion:'reduce' });
      t.after(() => guestContext.close());
      if (phone) {
        // Same insertion point as RemoteBuiltin.document in the Android App.
        await guestContext.route('**/remote', async route => {
          const response = await route.fetch();
          const html = (await response.text()).replace('<html ', '<html data-remote-builtin="android" ')
            .replace('<script src="/remote.js"', '<script src="/remote-builtin.js" defer></script><script src="/remote.js"');
          await route.fulfill({response, body:html});
        });
      }
      const guest = await guestContext.newPage();
      await guest.goto(host.base + '/remote');
      await guest.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
      if (phone) assert.ok(await guest.evaluate(() => Boolean(window.BilikaraRemoteBuiltin?.controller)));
      const choices = guest.locator('#remote-past-names');
      assert.equal(await choices.count(), 0);
      assert.deepEqual(await remote.api('/api/remote/past-names'), []);
      for (const action of ['remote_names', 'toggle', 'clear', 'restore', 'delete']) {
        assert.equal((await remote.request('/api/user-sync', {action, generation:1, enabled:true})).status, 403);
      }

      const epoch = 'abcdefghijklmnopqrstuv', peer_id = 'past-names-fixture';
      await host.api('/api/internet-remote/peer/open', {epoch, peer_id, profile:'controller'});
      let seq = 0;
      const internetNames = async () => (await host.api('/api/internet-remote/dispatch', {peer_id, lane:'bulk',
        message:JSON.stringify({v:1, epoch, lane:'bulk', seq:++seq, id:'123e4567-e89b-42d3-a456-426614174000', kind:'session.past_names', body:{}})})).data;
      assert.deepEqual(await internetNames(), []);
      const setting = page.locator('#remote-names-setting');
      await setting.click();
      await choices.waitFor({state:'visible'});
      const box = await choices.boundingBox();
      assert.ok(box.height >= 44 && box.x >= 0 && box.x + box.width <= 360, JSON.stringify(box));
      assert.deepEqual(await internetNames(), await remote.api('/api/remote/past-names'));
      assert.equal((await internetNames()).length, distinctNames);
      const publicState = await host.api('/api/internet-remote/state');
      assert.equal(publicState.capabilities.past_names, (await remote.api('/api/state')).capabilities.past_names);
      assert.ok(!JSON.stringify(publicState).includes('小梅'));
      await setting.click();
      await choices.waitFor({state:'detached'});
      assert.deepEqual(await internetNames(), []);
      assert.deepEqual(await remote.api('/api/remote/past-names'), []);
      // A delayed permitted read must not recreate the control after revocation.
      let deliver, markRead;
      const intercepted = new Promise(resolve => { markRead = resolve; });
      await guest.route('**/api/remote/past-names', async route => {
        const response = await route.fetch();
        await new Promise(resume => { deliver = resume; markRead(); });
        await route.fulfill({response});
      }, {times:1});
      await setting.click();
      await intercepted;
      await setting.click();
      await guest.waitForFunction(() => !state.data.capabilities.past_names);
      const received = guest.waitForResponse(response => response.url().endsWith('/api/remote/past-names'));
      deliver();
      await received;
      assert.equal(await choices.count(), 0);
      await host.api('/api/internet-remote/peer/close', {peer_id});
      await page.locator('#user-sync-manage').scrollIntoViewIfNeeded();
      for(const [language,label] of [['en','Sync is on'],['ja','同期はオンです'],['zh','同步已开启']]){
        await page.evaluate(l=>setLanguage(l),language);
        assert.equal(await page.locator('#user-sync-status').innerText(),label);
        const box=await page.locator('#user-sync-manage').boundingBox();
        assert.ok(box && box.height>=44 && box.x>=0 && box.x+box.width<=page.viewportSize().width);
        const pill = await page.locator('#user-sync-manage .settings-tool-button').evaluate(el => ({
          height:el.getBoundingClientRect().height, fill:getComputedStyle(el).backgroundColor
        }));
        assert.equal(pill.height, 32);
        assert.notEqual(pill.fill, 'rgba(0, 0, 0, 0)');
      }
      if(evidence && !phone)await page.screenshot({path:path.join(evidence,'desktop-user-sync.png')});
      await page.locator('#user-sync-manage').click();
      const dialog=page.locator('#user-sync-dialog');
      await dialog.waitFor({state:'visible'});
      const surface = await dialog.evaluate(el => ({
        backdrop:getComputedStyle(el,'::backdrop').backgroundColor,
        blur:getComputedStyle(el).backdropFilter,
        closeWidth:el.querySelector('.banner-close').getBoundingClientRect().width
      }));
      assert.equal(surface.backdrop === 'rgba(0, 0, 0, 0)', !phone);
      assert.match(surface.blur, /blur\(/);
      assert.equal(surface.closeWidth, 32);
      assert.equal(await dialog.locator('button svg.close-icon').count(), 1);
      await dialog.locator('.user-sync-row').filter({hasText:'小梅'}).getByText('改名',{exact:true}).click();
      await dialog.locator('input').fill('新名字');
      await dialog.getByText('确认',{exact:true}).click();
      await dialog.getByText('新名字',{exact:true}).waitFor();
      // Deleting a cloud record cannot be undone: the button and its question say so.
      const record=dialog.locator('.user-sync-row').filter({hasText:'新名字'});
      assert.match(await record.getByText('删除',{exact:true}).getAttribute('class'),/action-destructive/);
      assert.doesNotMatch(await record.getByText('改名',{exact:true}).getAttribute('class'),/action-destructive/);
      await record.getByText('删除',{exact:true}).click();
      assert.match(await dialog.getByText('确认',{exact:true}).getAttribute('class'),/action-destructive/);
      await dialog.getByText('取消',{exact:true}).click();
      await page.locator('#user-sync-clear').click();
      assert.match(await dialog.getByText('确认',{exact:true}).getAttribute('class'),/action-destructive/);
      await dialog.getByText('取消',{exact:true}).click();
      await record.waitFor();
      const area=await dialog.boundingBox();
      assert.ok(area.x>=0 && area.y>=0 && area.x+area.width<=page.viewportSize().width);
      if(evidence && phone)await page.screenshot({path:path.join(evidence,'android-user-sync.png')});
      await page.locator('#user-sync-close').click();
      if(phone)await page.locator('#android-settings-back').click();
      await go('users');
      await page.locator('#user-sync-roster-capacity').waitFor({state:'visible'});
      assert.match(await page.locator('#user-sync-roster-capacity').innerText(), /30.*关联/);
      assert.equal(await page.locator('#user-sync-pick-capacity').evaluate(el => el.hidden),false);
      await page.locator('#user-sync-roster').click();
      // Choosing lists each name once, yet the capacity notice counts profiles.
      await dialog.locator('.user-sync-row').first().waitFor();
      assert.equal(await dialog.locator('.user-sync-row').count(), distinctNames);
      assert.equal(await page.locator('#user-sync-limit').isVisible(), true);
      await dialog.locator('.user-sync-row').filter({hasText:'新名字'}).getByText('使用这个名称',{exact:true}).click();
      await page.waitForFunction(()=>document.querySelector('#requester-select').value==='新名字');
      assert.equal((await host.api('/api/state')).session_user_entries.length,1);
      await page.locator('#session-user-input').fill('本场成员');
      await page.locator('#session-user-form button').click();
      await page.waitForFunction(()=>state.data.session_users.includes('本场成员'));
      await page.locator('#user-sync-roster').click();
      await dialog.locator('#user-sync-member').selectOption({label:'本场成员'});
      await dialog.locator('.user-sync-row').filter({hasText:'新名字'}).getByText('使用这个名称').click();
      await page.waitForFunction(()=>document.querySelector('#requester-select').value==='本场成员');
      const account = await host.api('/api/user-sync');
      const member = (await host.api('/api/state')).session_user_entries.find(entry => entry.name==='本场成员');
      assert.equal(account.bindings[member.id], singer.singer_id);
      assert.equal(Object.keys(account.bindings).length, 2);
      await go('settings');
      await setting.click();
      await choices.waitFor({state:'visible'});
      guest.once('dialog', dialog => dialog.accept());
      await choices.selectOption({label:'新名字'});
      const selected = await remote.api('/api/remote/past-names');
      const expected = selected.find(row => row.name === '新名字').requester;
      await guest.waitForFunction(name => state.remoteIdentity.registered && state.remoteIdentity.name === name, expected);
      assert.equal((await host.api('/api/state')).session_users.length, 2);
      await page.locator('#user-sync-toggle').click();
      await page.waitForFunction(()=>document.querySelector('#user-sync-status').textContent==='同步已关闭');
      await choices.waitFor({state:'detached'});
      assert.deepEqual(await remote.api('/api/remote/past-names'), []);
      assert.equal(await setting.isVisible(), false);
      // Exercise dialog responses separately from the real QR completion tests in Rust.
      // Hold the reply to send duplicate clicks while the original choice is pending.
      await page.setViewportSize(phone ? {width:360,height:740} : {width:700,height:700});
      await page.evaluate(() => {
        state.eventSource?.close();
        setLanguage('ja');
        window.consentFixture = {calls:[], generation:100, suppressed:false};
        const fixture = window.consentFixture;
        const meta = {enabled:true, generation:100, status:'ready', allow_remote_names:false, qr_prompt:false};
        fixture.publish = () => { state.data.user_sync = {...meta}; BilikaraUserSync.sync(); };
        fixture.login = () => { meta.generation++; meta.qr_prompt = !fixture.suppressed; fixture.publish(); };
        fetchState = async () => fixture.publish();
        apiPost = async (path, body) => {
          fixture.calls.push({path,body});
          await new Promise(resolve => {fixture.release = resolve;});
          meta.allow_remote_names = body.enabled;
          meta.qr_prompt = false;
          fixture.suppressed = body.suppress_prompt;
          return {enabled:body.enabled};
        };
        fixture.publish();
      });
      const prompt = page.locator('#remote-names-prompt');
      assert.equal(await prompt.isVisible(), false, 'enabling sync while logged in');
      for (const [key, suppress] of [['yes',false],['close',false],['no',false],['close',true]]) {
        await page.evaluate(() => consentFixture.login());
        await prompt.waitFor({state:'visible'});
        if (key === 'yes') await checkSuppressionRow(page, prompt);
        assert.doesNotMatch(await prompt.innerText(), /新名字|小梅|本场成员/);
        // Its entry scales the buttons a little.
        await prompt.evaluate(n => Promise.allSettled(n.getAnimations({subtree:true}).map(a => a.finished)));
        const bounds = await prompt.boundingBox(), no = await prompt.locator('#remote-names-no').boundingBox();
        const yes = await prompt.locator('#remote-names-yes').boundingBox();
        assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= page.viewportSize().width);
        assert.ok(no.x + no.width <= yes.x && no.height >= 44 && yes.height >= 44);
        assert.equal(await prompt.locator('#remote-names-suppress').isChecked(), false);
        if (suppress) await prompt.locator('#remote-names-suppress').check();
        const choice = prompt.locator('#remote-names-' + key);
        const before = await page.evaluate(() => consentFixture.calls.length);
        await choice.click();
        assert.equal(await choice.getAttribute('aria-busy'), 'true');
        await prompt.evaluate(el => el.querySelectorAll('button').forEach(button => button.click()));
        const calls = await page.evaluate(() => consentFixture.calls);
        assert.equal(calls.length, before + 1);
        assert.equal(calls.at(-1).path, '/api/user-sync');
        assert.equal(calls.at(-1).body.enabled, key === 'yes');
        assert.equal(calls.at(-1).body.suppress_prompt, suppress);
        await page.evaluate(() => consentFixture.release());
        await prompt.waitFor({state:'hidden'});
        assert.equal(await page.locator('#remote-names-toggle').isChecked(), key === 'yes');
      }
      await page.evaluate(() => consentFixture.login());
      assert.equal(await prompt.isVisible(), false, 'suppression survives later QR successes');
    }finally{await ctx.close();await host.close();}
  }
  assert.deepEqual(calls,['GET','GET']);
});

// Replies follow the v1 management contract in docs/user-sync.md. The Host only
// serves the page here; its own replies are covered by the Rust tests.
const profile = (n, name, last) => ({singer_id:'10000000-0000-4000-8000-'+String(n).padStart(12,'0'), display_name:name, last_used_at:last, name_updated_at:1});
const used = (month, day) => new Date(2026, month - 1, day, 21, 5).getTime();
const CODES = {
  backoff:[429,'errorOffline'], user_sync_rate_limited:[429,'errorBusy'], user_sync_network:[503,'errorNetwork'], user_sync_timeout:[504,'errorTimeout'],
  user_sync_invalid_data:[502,'errorData'], user_sync_rejected:[502,'errorRejected'], user_sync_changed:[409,'errorChanged'],
  user_sync_delete_pending:[503,'unsure'], user_sync_delete_busy:[409,'errorDeleteBusy'], user_sync_save_failed:[503,'errorSave'],
};
const failure = (code, seconds, number) => ({status:(CODES[code] || [503])[0], json:{ok:false, code, error:'RAW HOST TEXT', ...(seconds ? {retry_after_seconds:seconds} : {}), ...(number ? {delete_id:number} : {})}});

for (const [engine, type, platform, width, height] of [[chromium, 'desktop', 1280, 800], [chromium, 'android', 320, 700], [webkit, 'desktop', 1280, 800], [webkit, 'android', 320, 700]]
  .map(row => [row[0] === chromium ? 'Chromium' : 'WebKit', ...row])) for (const part of ['failed and waiting', 'unknown and outdated', 'crossing and same-named', 'checked by the Host', 'credited to the right deletion', 'told beside another deletion', 'refused or outdated', 'turning sync off', 'set out in rows']) test(`${part} sync results read as what they are in ${engine} ${platform}`, {timeout:120000}, async t => {
  const {languages} = JSON.parse(await readFile(path.join(root, 'static/i18n.json'), 'utf8'));
  const say = (language, key, values = {}) => Object.entries(values).reduce((text, [name, value]) => text.split(`{${name}}`).join(value), languages[language]['userSync.' + key]);
  const zh = (key, values) => say('zh', key, values);
  const home = await mkdtemp(path.join(tmpdir(), 'user-sync-errors-'));
  const browser = await type.launch({headless:true, ...(type === chromium ? {executablePath:process.env.BILIKARA_BROWSER_EXECUTABLE} : {})});
  let host;
  t.after(async () => {
    await browser.close(); await host?.close();
    await rm(home, {recursive:true, force:true, maxRetries:5});
  });
  host = await RunningHost.start(android, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  const phone = platform === 'android';
  const context = await browser.newContext({viewport:{width,height}, hasTouch:phone, ...(type === chromium ? {isMobile:phone} : {}), locale:'zh-CN', reducedMotion:'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url:host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route(target => target.pathname === '/', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body:(await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
  });
  const page = await context.newPage(), requests = [], replies = [];
  page.setDefaultTimeout(8000);
  let generation = 1, singers, songs;
  const seed = () => {
    singers = [profile(1,'tester',used(12,24)), profile(2,'tester',used(12,3)), profile(3,'小梅',used(11,2))];
    songs = [1,2,3].map(i => ({event_id:'event-'+i, singer_id:singers[i < 3 ? 0 : 1].singer_id, bvid:'BV1xx411c7mD', page:i, ended_at:used(12,1)}));
  };
  seed();
  const view = () => ({enabled:true, generation, status:'ready', bindings:{}, past_names:singers, view:{singers, songs, favlists:[], sources:[]}});
  const remove = id => { singers = singers.filter(row => row.singer_id !== id); songs = songs.filter(row => row.singer_id !== id); };
  await page.route('**/api/user-sync', async route => {
    const body = route.request().method() === 'POST' ? route.request().postDataJSON() : null;
    if (body) requests.push(body);
    const reply = body && replies.shift();
    const answer = typeof reply === 'function' ? await reply(body) : reply;
    if (!answer && body?.action === 'delete') remove(body.singer_id);
    if (!answer && body?.action === 'clear') { singers = []; songs = []; }
    if (answer && answer.abort) { await route.abort(); return; }
    await route.fulfill(answer || {json:{ok:true, data:view()}}).catch(() => {});
  });
  await page.goto(host.base + '/');
  await page.waitForFunction(() => window.BilikaraUserSync && typeof state !== 'undefined' && state.data);
  await page.evaluate(() => {
    state.eventSource?.close();
    window.syncMeta = {enabled:true, status:'ready', generation:1, allow_remote_names:false, qr_prompt:false};
    // Every word that the page's statistics get about a deletion.
    window.statsCalls = [];
    const own = BilikaraPlayStats.deleting;
    BilikaraPlayStats.deleting = active => { statsCalls.push(active); own(active); };
    window.publishSync = change => { Object.assign(syncMeta, change); state.data.user_sync = {...syncMeta}; BilikaraUserSync.sync(); };
    fetchState = async () => publishSync();
    setLanguage('zh');
    publishSync();
  });
  if (phone) { await page.locator('[data-android-page="my"]').click(); await page.locator('#android-open-settings').click(); }
  else await page.locator('#work-rail-settings').click();
  const dialog = page.locator('#user-sync-dialog'), feedback = page.locator('#user-sync-feedback'), message = page.locator('#user-sync-message');
  const check = page.locator('#user-sync-check'), rows = dialog.locator('.user-sync-row');
  const label = `${engine} ${platform}`;
  const idle = () => page.waitForFunction(() => !document.querySelector('#user-sync-dialog [aria-busy], #user-sync-settings [aria-busy]'));
  // One reading while a short wait runs.
  const during = (button, text) => page.waitForFunction(([button, text]) => {
    const el = document.querySelector(button), shown = document.querySelector(text).textContent;
    return !el.hasAttribute('aria-busy') && /\d/.test(shown) && {disabled:el.disabled, text:shown};
  }, [button, text]).then(handle => handle.jsonValue());
  const open = async () => { await page.locator('#user-sync-manage').click(); await dialog.waitFor(); await idle(); };
  // The settings page takes over with the close event, a moment after the dialog is gone.
  const close = async () => {
    await dialog.evaluate(el => { window.dialogClosed = false; el.addEventListener('close', () => { window.dialogClosed = true; }, {once:true}); });
    await page.locator('#user-sync-close').click(); await page.waitForFunction(() => window.dialogClosed);
  };
  // The last button that goes ahead: "Confirm", or the name of the action.
  const confirm = () => dialog.locator('button[data-i18n="userSync.confirm"], .is-asking button.action-destructive').first();
  const ask = async (index = 0) => { await rows.nth(index).locator('[data-i18n="userSync.remove"]').click(); await confirm().waitFor(); };
  const shot = async name => { if (evidence && type === chromium) { await page.evaluate(() => { window.focusedBefore = document.activeElement; focusedBefore?.blur(); }); await page.screenshot({path:path.join(evidence, `${platform}-${name}.png`)}); await page.evaluate(() => focusedBefore?.focus({preventScroll:true})); } };
  // Every language and theme shows the same notice in place, readable and inside the panel.
  const inspect = async (node, expected) => {
    const seen = await node.evaluate(async el => {
      const rgb = text => text.match(/[\d.]+/g).slice(0, 3).map(Number);
      const light = color => rgb(color).map(v => v / 255).map(v => v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4).reduce((sum, v, i) => sum + v * [.2126, .7152, .0722][i], 0);
      const result = [], root = document.documentElement;
      for (const language of ['en', 'ja', 'zh']) {
        // The notices follow the page's own language event; the rest need not render.
        state.language = language; applyStaticI18n(); announceStaticI18n();
        for (const theme of ['light', 'dark', 'blue']) {
          root.dataset.theme = theme;
          const style = getComputedStyle(el), box = el.getBoundingClientRect(), panel = el.closest('dialog, .settings-section-card');
          const outer = panel.getBoundingClientRect(), a = light(style.color), b = light(getComputedStyle(root).getPropertyValue('--modal-surface-rgb'));
          result.push({language, theme, text:el.textContent, type:`${style.fontSize}/${style.lineHeight}`, contrast:(Math.max(a, b) + .05) / (Math.min(a, b) + .05),
            inside:box.width > 0 && box.left >= outer.left && box.right <= outer.right + .5 && el.scrollWidth <= el.clientWidth && (panel.localName !== 'dialog' || panel.scrollWidth <= panel.clientWidth + 1) && outer.right <= innerWidth,
            edges:[box.left, box.right, outer.left, outer.right, el.scrollWidth, el.clientWidth, panel.scrollWidth, panel.clientWidth, innerWidth]});
        }
      }
      root.dataset.theme = 'light';
      return result;
    });
    for (const {language, theme, text, type, contrast, inside, edges} of seen) {
      const where = `${label} ${language} ${theme}: ${text}`;
      assert.ok(inside, `${where} ${edges}`);
      assert.equal(type, '14px/20px', where);
      assert.ok(contrast >= 4.5, `${where} contrast ${contrast}`);
      assert.ok(text.includes(expected(language)), `${where} should say ${expected(language)}`);
      assert.doesNotMatch(text, /RAW|HTTP|\b\d{3}\b|user_sync|backoff|退避|错误码|\{/i, where);
    }
  };

  if (part === 'set out in rows') {
    // Rename and Delete stay together, at one place in every row, beside the text or below it.
    singers[1].display_name = '很长的点歌者名字'.repeat(4); singers[2].display_name = 'Averylongnamewithoutanyspaces'.repeat(2);
    const read = () => dialog.evaluate(panel => {
      const outer = panel.getBoundingClientRect(), place = el => { const box = el.getBoundingClientRect(); return {left:box.left, right:box.right, top:box.top, middle:(box.top + box.bottom) / 2, height:box.height, name:el.textContent}; };
      return {left:outer.left, right:outer.right, spill:panel.scrollWidth - panel.clientWidth, rows:[...panel.querySelectorAll('.user-sync-row')].map(row => {
        const text = [...row.querySelectorAll('span, p, label')].filter(el => !el.closest('button')).map(el => el.getBoundingClientRect()), box = row.getBoundingClientRect();
        const buttons = [...row.querySelectorAll('button')].map(place);
        // The taps just inside a target of 44px, up and down, still reach it.
        const hits = [...row.querySelectorAll('button')].every(el => { el.scrollIntoView({block:'center'}); const now = el.getBoundingClientRect(), x = (now.left + now.right) / 2, y = (now.top + now.bottom) / 2; return [-20, 20].every(off => document.elementFromPoint(x, y + off) === el); });
        const input = row.querySelector('input');
        return {asking:Boolean(row.querySelector('label')), field:input && place(input).middle, left:box.left, right:box.right, middle:(box.top + box.bottom) / 2, text:Math.max(...text.map(box => box.right)), bottom:Math.max(...text.map(box => box.bottom)), buttons, hits};
      })};
    });
    const same = (values, where) => assert.ok(Math.max(...values) - Math.min(...values) <= .5, `${where}: ${values}`);
    const look = async (state, asking) => {
      for (const size of phone ? [320, 360] : [width]) for (const language of ['en', 'ja', 'zh']) {
        await page.setViewportSize({width:size, height});
        await page.evaluate(language => { setLanguage(language); }, language);
        // A button under the mouse is lifted by 1px.
        await page.mouse.move(2, 2);
        await page.evaluate(() => Promise.allSettled(document.getAnimations().filter(animation => animation.effect.getTiming().iterations !== Infinity).map(animation => animation.finished)));
        const seen = await read(), where = `${label} ${size} ${language} ${state}`, plain = seen.rows.filter(row => !row.asking);
        assert.ok(seen.spill <= 1 && seen.left >= 0 && seen.right <= size, where);
        assert.deepEqual(seen.rows.map(row => row.asking), [0, 1, 2].map(index => index === asking), where);
        for (const row of plain) {
          assert.equal(row.buttons.length, 2, where);
          same(row.buttons.map(button => button.middle), `${where}: one line`);
          const beside = row.text <= row.buttons[0].left + .5;
          assert.ok((beside || row.bottom <= row.buttons[0].top) && Math.abs(row.buttons[1].right - row.right) <= .5, `${where}: ${JSON.stringify(row)}`);
          assert.equal(beside, plain[0].text <= plain[0].buttons[0].left + .5, `${where}: every row alike`);
          assert.ok(!beside || Math.abs(row.middle - row.buttons[0].middle) <= 1, `${where}: beside the middle of the record`);
          assert.ok(row.buttons.every(button => button.height === 32) && (!phone || row.hits), `${where}: ${JSON.stringify(row.buttons)}`);
        }
        for (const index of [0, 1]) same(plain.map(row => row.buttons[index].left), `${where}: one place in every row`);
        for (const row of seen.rows.filter(row => row.asking)) {
          assert.ok(row.text <= row.right + .5, `${where}: ${JSON.stringify(row)}`);
          assert.equal(row.buttons.length, 2, where);
          same(row.buttons.map(button => button.middle), `${where}: answers in one line`);
          assert.ok(row.buttons.every(button => button.height >= 44), `${where}: ${JSON.stringify(row)}`);
          if (row.field && row.text <= row.buttons[0].left) same([row.field, row.buttons[0].middle], `${where}: level with the field`);
        }
        if (evidence) { await dialog.evaluate(el => el.scrollTo(0, 0)); await rows.first().scrollIntoViewIfNeeded(); await page.screenshot({path:path.join(evidence, `rows-${engine}-${platform}-${size}-${language}-${state}.png`)}); }
      }
    };
    const back = () => rows.locator('[data-i18n="userSync.cancel"]').click();
    await open(); await look('list');
    await ask(1); await look('delete', 1); await back(); await look('kept');
    await rows.nth(2).locator('[data-i18n="userSync.rename"]').click(); await look('rename', 2); await back();
    // Nobody knows yet whether the record is gone: the question stays, the rest keeps its place.
    await ask(2); replies.push({abort:true}); await confirm().click(); await idle();
    assert.equal(await check.isVisible(), true); await look('unsure', 2);
  } else if (part === 'failed and waiting') {
    // The page's own statistics hide the account before the Host is asked, and
    // look again once it has answered, whatever the answer is.
    for (const action of ['delete', 'clear']) for (const fails of [false, true]) {
      const name = action + (fails ? ' that fails' : '');
      seed();
      await open();
      if (action === 'delete') await ask(); else { await page.locator('#user-sync-clear').click(); await confirm().waitFor(); }
      let asked;
      replies.push(async () => { asked = await page.evaluate(() => [...statsCalls]); return fails && failure('user_sync_rejected'); });
      await page.evaluate(() => { statsCalls.length = 0; });
      await confirm().click();
      await page.waitForFunction(() => statsCalls.length === 2);
      await idle();
      assert.equal(requests.at(-1).action, action);
      assert.deepEqual([asked, await page.evaluate(() => statsCalls)], [[true], [true, false]], name);
      await page.keyboard.press('Escape');
      await dialog.waitFor({state:'hidden'});
    }
    // A check deletes nothing.
    await page.evaluate(() => { statsCalls.length = 0; });
    await page.locator('#user-sync-restore').click();
    await idle();
    assert.deepEqual([requests.at(-1).action, await page.evaluate(() => statsCalls)], ['restore', []]);
    await close();
    seed();
    // Profiles of one name differ by their performances and last use, never by an ID.
    await open();
    const texts = await rows.allInnerTexts();
    assert.notEqual(texts[0], texts[1]);
    for (const [index, count, date] of [[0,2,'2026/12/24'],[1,1,'2026/12/03'],[2,0,'2026/11/02']]) {
      assert.ok(texts[index].includes(zh('performances', {count})) && texts[index].includes(date), texts[index]);
      assert.doesNotMatch(texts[index], /10000000|0000-4000/);
    }
    await shot('list');
    await ask();
    const question = await rows.nth(0).innerText();
    assert.ok(['tester', '2026/12/24', zh('deleteSongs', {count:2}), zh('deleteReturns')].every(part => question.includes(part)), question);
    for (const part of await rows.nth(0).locator('.user-sync-delete-detail').all()) await inspect(part, () => '');
    await shot('confirm');
    await dialog.locator('[data-i18n="userSync.cancel"]').click();
    await ask(2);
    assert.ok((await rows.nth(2).innerText()).includes(zh('deleteNoSongs')));
    await dialog.locator('[data-i18n="userSync.cancel"]').click();

    // A single performance has no delete action; the page says where to go.
    const note = page.locator('#user-sync-songs-note');
    assert.equal(await note.isVisible(), false);
    await page.locator('#user-sync-category').selectOption('songs');
    await inspect(note, language => say(language, 'songsNote'));
    assert.equal(await rows.locator('button').count(), 0);
    await shot('songs');
    await page.locator('#user-sync-category').selectOption('singers');
    assert.equal(await note.isVisible(), false);

    // Each reason has its own sentence, an unknown one the general sentence.
    const stated = new Set();
    for (const code of [...Object.keys(CODES).filter(code => !/changed|pending|save/.test(code)), 'something_new']) {
      await ask();
      replies.push(failure(code));
      await confirm().click();
      await idle();
      await inspect(feedback, language => say(language, CODES[code]?.[1] || 'failed'));
      stated.add(await feedback.textContent());
      assert.equal(await confirm().isEnabled(), true, code);
      assert.equal(await check.isVisible(), false, code);
      assert.equal(await feedback.evaluate(el => el.classList.contains('is-error')), true, code);
      // An ordinary snapshot leaves the notice and the question alone.
      const before = await feedback.innerHTML();
      await page.evaluate(() => { for (let i = 0; i < 3; i++) publishSync({singer_capacity_reached:i % 2 === 1}); });
      assert.equal(await feedback.innerHTML(), before, code);
      assert.equal(await confirm().isVisible(), true, code);
      if (code === 'user_sync_network') await shot('network');
      await dialog.locator('[data-i18n="userSync.cancel"]').click();
    }
    assert.equal(stated.size, 8);

    // The Host's own wait after a lost connection never holds a deletion.
    await ask();
    replies.push(failure('user_sync_network', 57));
    await confirm().click();
    await idle();
    assert.equal(await feedback.textContent(), zh('errorNetwork') + zh('later'));
    assert.equal(await confirm().isEnabled(), true);
    assert.equal(await page.locator('#user-sync-restore').isDisabled(), true);
    await close();
    assert.match(await message.textContent(), /\d+ 秒/);
    // An expired login takes the reason away: signing in is all that helps now.
    await page.evaluate(() => publishSync({generation:2, enabled:false, status:'signedOut'}));
    assert.equal(await message.textContent(), '');
    assert.equal(await page.locator('#user-sync-status').textContent(), zh('signedOut'));
    await page.evaluate(() => publishSync({generation:3, enabled:true, status:'ready'})); generation = 3;
    await open();

    // The wait counts down, holds the actions it concerns and never sends by itself.
    await ask();
    let sent = requests.length;
    replies.push(failure('user_sync_rate_limited', 57));
    await confirm().click();
    await idle();
    await inspect(feedback, language => say(language, 'errorBusy'));
    const spoken = feedback.locator('.user-sync-spoken'), counter = feedback.locator('[aria-hidden="true"]');
    const first = Number((await counter.textContent()).match(/(\d+) 秒/)[1]), announced = await spoken.textContent();
    assert.ok(first <= 57 && first > 45, String(first));
    assert.equal(await confirm().isDisabled(), true);
    await shot('wait');
    await page.waitForFunction(value => Number(document.querySelector('#user-sync-feedback [aria-hidden="true"]').textContent.match(/(\d+) 秒/)[1]) < value, first);
    assert.equal(await spoken.textContent(), announced, 'a screen reader hears the wait once');
    await dialog.locator('[data-i18n="userSync.cancel"]').click();
    assert.equal(await rows.nth(1).locator('[data-i18n="userSync.remove"]').isDisabled(), true);
    assert.equal(await rows.nth(1).locator('[data-i18n="userSync.rename"]').isDisabled(), false);
    // Closing or opening again does not hide why an action is held.
    await close();
    assert.equal(await page.locator('#user-sync-restore').isDisabled(), true);
    assert.match(await message.textContent(), /\d+ 秒/);
    await open();
    assert.match(await feedback.textContent(), /\d+ 秒/);
    assert.equal(requests.length, sent + 1);
    await close();
    await page.evaluate(() => publishSync({generation:4})); generation = 4;
    assert.equal(await message.textContent(), '', 'another generation starts clean');
    assert.equal(await page.locator('#user-sync-restore').isEnabled(), true);

    // The local wait concerns only reading the cloud.
    sent = requests.length;
    replies.push(failure('backoff', 4));
    await page.locator('#user-sync-restore').click();
    const local = await during('#user-sync-restore', '#user-sync-message');
    assert.ok(local.disabled && local.text.includes(zh('errorOffline')), JSON.stringify(local));
    await open();
    assert.equal(await rows.nth(0).locator('[data-i18n="userSync.remove"]').isDisabled(), false);
    await close();
    await page.waitForFunction(() => !document.querySelector('#user-sync-restore').disabled);
    assert.equal(await message.textContent(), zh('waitOver'));
    assert.equal(requests.length, sent + 1);
  } else if (part === 'unknown and outdated') {
    // Two profiles are called "tester": the notice says which one it means.
    const times = await page.evaluate(at => {
      const times = {};
      for (const language of ['en', 'ja', 'zh']) {
        state.language = language;
        times[language] = new Date(at).toLocaleString(activeLocale(), {year:'numeric', month:'2-digit', day:'2-digit', hour:'2-digit', minute:'2-digit'});
      }
      return times;
    }, used(12,24));
    const which = language => ({name:`tester · ${say(language, 'performances', {count:2})} · ${say(language, 'lastUsed', {time:times[language]})}`});
    // Unknown is not failed: it may be gone, and checking tells which.
    for (const gone of [true, false]) {
      seed();
      await open();
      await ask();
      const id = singers[0].singer_id;
      let release;
      const held = new Promise(resolve => { release = resolve; });
      replies.push(async () => { await held; return failure('user_sync_delete_pending'); });
      const sent = requests.length;
      await confirm().focus();
      await page.keyboard.press('Enter');
      const busy = dialog.locator('button[aria-busy="true"]');
      await busy.waitFor();
      await dialog.evaluate(el => el.querySelector('.user-sync-row').querySelectorAll('button').forEach(button => button.dataset.i18n !== 'userSync.cancel' && button.click()));
      await page.mouse.click(4, 4);
      assert.equal(await dialog.isVisible(), true, 'a press beside it does not close a running action');
      release();
      await idle();
      assert.equal(requests.length, sent + 1);
      assert.deepEqual([requests.at(-1).action, requests.at(-1).singer_id], ['delete', id]);
      await inspect(feedback, language => say(language, 'unsure', which(language)));
      assert.equal(await feedback.evaluate(el => el.classList.contains('is-error')), false);
      assert.equal(await page.evaluate(() => document.activeElement.id), 'user-sync-check');
      const target = await check.boundingBox();
      assert.ok(target.height >= 44 && target.x >= 0 && target.x + target.width <= width);
      if (gone) await shot('unsure');
      // The answer stays open when the check itself fails.
      replies.push(failure('user_sync_network'));
      await check.click();
      await idle();
      await inspect(feedback, language => say(language, 'stillUnsure', which(language)));
      replies.push(failure('user_sync_network', 4));
      await check.click();
      const waiting = await during('#user-sync-check', '#user-sync-feedback');
      assert.ok(waiting.disabled && ['stillUnsure', 'errorNetwork'].every(key => waiting.text.includes(zh(key, which('zh')))), JSON.stringify(waiting));
      await page.waitForFunction(() => !document.querySelector('#user-sync-check').disabled);
      assert.ok((await feedback.textContent()).includes(zh('unsure', which('zh'))));
      if (gone) remove(id);
      await check.click();
      await idle();
      assert.equal(requests.at(-1).action, 'restore');
      await inspect(feedback, language => gone ? say(language, 'deletedOne', {name:'tester', count:1}) : say(language, 'checkedKept', which(language)));
      assert.equal(await check.isVisible(), false);
      assert.equal(await rows.count(), gone ? 2 : 3);
      if (gone) await shot('checked');
      await page.keyboard.press('Escape');
      await dialog.waitFor({state:'hidden'});
      assert.equal(await message.textContent(), '');
    }
    // Neither a storage failure after the request nor an unknown clear reads as failed.
    await open();
    await page.locator('#user-sync-clear').click();
    replies.push(failure('user_sync_delete_pending'));
    await confirm().click();
    await idle();
    await inspect(feedback, language => say(language, 'unsureClear'));
    await close();
    await inspect(message, language => say(language, 'checkOutside'));
    await open();
    replies.push(failure('user_sync_save_failed'));
    await ask();
    await confirm().click();
    await idle();
    await inspect(feedback, language => say(language, 'errorSave'));
    assert.equal(await check.isVisible(), true);
    await check.click();
    await idle();
    await close();

    // A check can meet a deletion that another window asked for: it has no name.
    replies.push(failure('user_sync_delete_pending'));
    await page.locator('#user-sync-restore').click();
    await idle();
    await inspect(message, language => say(language, 'unsureAny'));
    await open();
    await inspect(feedback, language => say(language, 'unsureAny'));
    await check.click();
    await idle();
    await inspect(feedback, language => say(language, 'checkedAny'));
    await close();

    // The cloud deleted it, but the account generation changed before the answer.
    for (const late of [true, false]) {
      seed();
      await open();
      await ask();
      const id = singers[0].singer_id;
      replies.push(async () => {
        remove(id); generation++;
        if (late) await page.evaluate(value => publishSync({generation:value}), generation);
        else await page.evaluate(value => { syncMeta.generation = value; }, generation);
        return late ? {json:{ok:true, data:{...view(), generation:generation - 1}}} : failure('user_sync_changed');
      });
      await confirm().click();
      await dialog.waitFor({state:'hidden'});
      await idle();
      await inspect(message, language => say(language, 'errorChanged'));
      assert.equal(await message.evaluate(el => el.classList.contains('is-error')), false);
      if (late) await shot('changed');
      await open();
      assert.equal(await rows.count(), 2);
      assert.equal(await feedback.textContent() + await message.textContent(), '');
      await close();
      assert.equal(await message.textContent(), '');
    }
  } else {
    const restore = page.locator('#user-sync-restore'), active = () => page.evaluate(() => {
      const el = document.activeElement, row = el.closest('.user-sync-row');
      return {id:el.id, key:el.dataset.i18n || '', row:row ? [...row.parentNode.children].indexOf(row) : -1,
        about:(el.getAttribute('aria-describedby') || '').split(' ').map(id => document.getElementById(id)?.textContent || '').join(' ')};
    });
    // Holds the next answer until it is released; the request itself has arrived by then.
    const hold = answer => {
      let release, arrive;
      const held = new Promise(resolve => { release = resolve; }), arrived = new Promise(resolve => { arrive = resolve; });
      replies.push(async body => { const ready = answer(body); arrive(); await held; return ready; });
      return {release, arrived};
    };
    const step = (name, run) => t.test(name, async () => {
      if (await dialog.isVisible()) await close();
      seed(); replies.length = 0; generation++;
      await page.evaluate(value => { fetchState = async () => publishSync(); publishSync({generation:value, enabled:true, status:'ready', delete_state:undefined, delete_id:undefined, unsent_songs:undefined}); }, generation);
      // The word about a changed account stays until the page is opened again.
      await open(); await close();
      assert.equal(await message.textContent(), '');
      await run();
      await idle();
    });
    const otherAccount = () => page.evaluate(() => { state.data.state_epoch = 'epoch-' + Math.random(); publishSync(); });

    // The close event comes after close(); the page's own state may arrive between the two.
    const closeThenState = () => page.evaluate(() => new Promise(resolve => {
      const dialog = document.querySelector('#user-sync-dialog');
      const text = id => document.querySelector(id).textContent;
      let between;
      dialog.addEventListener('close', () => resolve({between, after:text('#user-sync-message'), inside:text('#user-sync-feedback')}), {once:true});
      dialog.close();
      publishSync({});
      between = text('#user-sync-message');
    }));

    if (part === 'turning sync off') {
      const toggle = page.locator('#user-sync-toggle'), question = page.locator('#confirm-popover'), text = page.locator('#confirm-text');
      const cancel = page.locator('#confirm-cancel'), ok = page.locator('#confirm-ok');
      const tell = change => page.evaluate(change => publishSync(change), change);
      const hidden = () => page.waitForFunction(() => document.querySelector('#confirm-popover').classList.contains('hidden'));
      const switched = () => { generation++; return {json:{ok:true, data:{...view(), enabled:false, status:'disabled'}}}; };
      const off = () => { replies.push(async () => {
        const answer = switched();
        await page.evaluate(generation => { Object.assign(syncMeta, {generation, enabled:false, status:'disabled'}); delete syncMeta.unsent_songs; }, generation);
        return answer;
      }); };
      const on = async unsent => { generation++; await tell({generation, enabled:true, status:'ready', unsent_songs:unsent}); };

      await step('nothing to lose, or an older Host: no question', async () => {
        for (const count of [undefined, 0, null, -1, '3']) {
          await on(count); off();
          const sent = requests.length;
          await toggle.click(); await idle();
          assert.equal(await question.isVisible(), false, String(count));
          assert.deepEqual(requests.slice(sent).map(row => [row.action, row.enabled]), [['toggle', false]]);
        }
        // Turning on never asks, whatever is said.
        await tell({unsent_songs:3});
        replies.push(() => { generation++; return {json:{ok:true, data:view()}}; });
        await toggle.click(); await idle();
        assert.equal(await question.isVisible(), false);
        assert.deepEqual([requests.at(-1).action, requests.at(-1).enabled], ['toggle', true]);
      });

      await step('the question says how many, in every language, and stays in the window', async () => {
        await on(3);
        const sent = requests.length;
        await toggle.click(); await question.waitFor();
        assert.equal(await text.textContent(), '还有 3 条演唱还没确认上传，关闭后不会补传，本机统计里仍保留。');
        assert.deepEqual([await cancel.textContent(), await ok.textContent()], ['取消', '仍要关闭']);
        assert.equal((await active()).id, 'confirm-cancel');
        assert.equal(await question.getAttribute('aria-labelledby'), 'confirm-text');
        for (const language of ['en', 'ja', 'zh']) {
          await page.evaluate(language => { state.language = language; applyStaticI18n(); announceStaticI18n(); }, language);
          assert.equal(await text.textContent(), say(language, 'confirmOff', {count:3}));
          assert.equal(await ok.textContent(), say(language, 'disableAnyway'));
          const seen = await question.evaluate(el => {
            const box = el.getBoundingClientRect(), [a, b] = ['confirm-cancel', 'confirm-ok'].map(id => document.getElementById(id).getBoundingClientRect());
            return {inside:box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight, row:Math.abs(a.top - b.top) < 1 && a.right <= b.left,
              wide:[el, ...el.querySelectorAll('.confirm-actions button:not(.hidden), p:not(.hidden)')].filter(node => node.scrollWidth > node.clientWidth + 1).map(node => [node.id, node.scrollWidth, node.clientWidth])};
          });
          if (evidence && type === chromium) await page.screenshot({path:path.join(evidence, `${platform}-turn-off-${language}.png`)});
          assert.deepEqual(seen, {inside:true, row:true, wide:[]}, language);
        }
        // The number follows the Host without moving the focus.
        await tell({unsent_songs:4});
        assert.ok((await text.textContent()).includes('还有 4 条'));
        await tell({unsent_songs:0});
        assert.deepEqual([await text.textContent(), await ok.textContent()], [zh('nothingUnsent'), zh('disable')]);
        await tell({unsent_songs:2});
        assert.ok((await text.textContent()).includes('还有 2 条'));
        assert.equal((await active()).id, 'confirm-cancel');
        assert.equal(requests.length, sent, 'nothing was sent by asking');
      });

      await step('every way out leaves sync on', async () => {
        await on(3);
        const sent = requests.length;
        for (const leave of [() => cancel.click(), () => page.keyboard.press('Escape'), () => page.keyboard.press('Enter'), () => page.locator('#confirm-close').click(), () => page.mouse.click(3, 3)]) {
          await toggle.focus(); await page.keyboard.press('Enter'); await question.waitFor();
          await leave(); await hidden();
        }
        await toggle.focus(); await page.keyboard.press('Enter'); await question.waitFor();
        await page.keyboard.press('Escape'); await hidden();
        assert.equal((await active()).id, 'user-sync-toggle');
        assert.equal(requests.length, sent);
        assert.equal(await toggle.textContent(), zh('disable'));
      });

      await step('another account or switch position takes the question away', async () => {
        const sent = requests.length;
        for (const change of [{unsent_songs:5}, {enabled:false, status:'signedOut', unsent_songs:undefined}]) {
          await on(3); await toggle.click(); await question.waitFor();
          generation++; await tell({generation, ...change}); await hidden();
        }
        assert.equal(requests.length, sent);
      });

      await step('going ahead sends one command and shows its result', async () => {
        await on(3);
        await toggle.focus(); await page.keyboard.press('Enter'); await question.waitFor();
        const slow = hold(() => switched());
        const sent = requests.length;
        await ok.focus(); await page.keyboard.press('Enter'); await slow.arrived; await hidden();
        assert.equal(await toggle.getAttribute('aria-busy'), 'true');
        assert.equal(await toggle.textContent(), zh('busy'));
        await page.evaluate(generation => { Object.assign(syncMeta, {generation, enabled:false, status:'disabled', unsent_songs:undefined}); }, generation);
        slow.release(); await idle();
        assert.deepEqual(requests.slice(sent).map(row => [row.action, row.enabled]), [['toggle', false]]);
        assert.equal(await toggle.textContent(), zh('enable'));
        assert.equal((await active()).id, 'user-sync-toggle');
        assert.equal(await ok.isEnabled(), true);
        // A refusal is told in place and sync stays on.
        await on(3); await toggle.click(); await question.waitFor();
        replies.push(failure('user_sync_save_failed'));
        await ok.click(); await idle();
        assert.ok((await message.textContent()).startsWith(zh('errorSave')));
        assert.equal(await toggle.textContent(), zh('disable'));
      });

      await context.close();
      return;
    }
    if (['checked by the Host', 'credited to the right deletion', 'told beside another deletion', 'refused or outdated'].includes(part)) {
      let target;
      // What the next state says, without telling the page yet; and telling it.
      // The Host numbers each deletion; a state is about the last number.
      let number = 0, said;
      const next = value => { if (value === 'pending' && said !== 'pending') number++; said = value; return {delete_state:value, delete_id:value && number}; };
      const later = value => page.evaluate(value => { Object.assign(syncMeta, value); }, next(value));
      const tell = value => page.evaluate(value => publishSync(value), next(value));
      const unknown = value => async () => { number++; said = 'pending'; await later(value); return failure('user_sync_delete_pending', 0, number); };
      const lost = () => page.evaluate(() => { fetchState = async () => { throw new Error('offline'); }; });
      const listen = node => node.evaluate(el => {
        window.said?.disconnect(); window.heard = [];
        window.said = new MutationObserver(() => heard.push(el.textContent)); said.observe(el, {childList:true, characterData:true, subtree:true});
      });
      const heard = () => page.evaluate(() => window.heard);
      const drop = async (index, reply) => { await open(); await ask(index); target = singers[index]; replies.push(reply); await confirm().focus(); await page.keyboard.press('Enter'); await idle(); };
      const gone = () => remove(target.singer_id);
      const name = {name:'小梅'};

      if (part !== 'checked by the Host') {
        const credited = part === 'credited to the right deletion', beside = part === 'told beside another deletion', refused = part === 'refused or outdated';
        const report = (id, value) => page.evaluate(value => publishSync(value), {delete_id:id, delete_state:value});
        const quiet = (id, value) => page.evaluate(value => { Object.assign(syncMeta, value); }, {delete_id:id, delete_state:value});
        const again = async (index, reply) => { target = singers[index]; await ask(index); replies.push(reply); await confirm().click(); await idle(); };
        const wipe = async reply => { await page.locator('#user-sync-clear').click(); await confirm().waitFor(); replies.push(reply); await confirm().click(); await idle(); };
        const notSaved = () => zh('notSaved', name) + zh('later');
        const listed = count => page.waitForFunction(count => document.querySelectorAll('#user-sync-list .user-sync-row').length === count, count);
        const unsaved = () => failure('user_sync_save_failed');
        const busyText = zh('errorDeleteBusy') + zh('later');
        // The two profiles called "tester" are told apart by their records.
        const tester = async index => {
          const time = await page.evaluate(at => new Date(at).toLocaleString(activeLocale(), {year:'numeric', month:'2-digit', day:'2-digit', hour:'2-digit', minute:'2-digit'}), used(...[[12,24],[12,3]][index]));
          return {name:`tester · ${zh('performances', {count:2 - index})} · ${zh('lastUsed', {time})}`};
        };

        if (credited) await step('a deletion that could not be saved has no result of its own', async () => {
          for (const old of ['removed', 'kept']) for (const action of ['delete', 'clear']) for (const fresh of [true, false]) {
            const where = `${old} ${action} ${fresh}`;
            await report(7, old); await open();
            await page.evaluate(fresh => { fetchState = async () => { if (!fresh) return false; publishSync(); }; }, fresh);
            if (action === 'delete') await again(2, unsaved()); else await wipe(unsaved());
            const expected = action === 'delete' ? notSaved() : zh('notSavedClear') + zh('later');
            assert.equal(await feedback.textContent(), expected, where);
            assert.equal(await check.isVisible(), false, where);
            assert.equal(await confirm().isVisible(), true, 'the question stays for another try');
            await report(7, old);
            assert.equal(await feedback.textContent(), expected, where);
            await close(); await report(7, old);
            assert.equal(await message.textContent(), '', where);
          }
          // Also when no deletion came before.
          await report(0, undefined); await open(); await again(2, unsaved());
          assert.equal(await feedback.textContent(), notSaved());
          await inspect(feedback, language => say(language, 'notSaved', name));
          await shot('not-saved');
          await close(); await open(); await wipe(unsaved());
          await inspect(feedback, language => say(language, 'notSavedClear'));
        });

        if (beside) await step('an open deletion keeps its place beside one that was not saved', async () => {
          for (const end of ['removed', 'kept']) {
            seed(); if (await dialog.isVisible()) await close();
            await report(end === 'removed' ? 7 : 9, undefined);
            const number = end === 'removed' ? 8 : 10;
            await open(); await again(1, async () => { await quiet(number, 'pending'); return failure('user_sync_delete_pending', 0, number); });
            await again(2, unsaved());
            assert.equal(await feedback.textContent(), notSaved() + zh('stillUnsure', await tester(1)));
            assert.equal(await check.isVisible(), true);
            if (end === 'removed') remove(singers[1].singer_id);
            await report(number, end);
            const text = await feedback.textContent();
            assert.equal(text, notSaved() + (end === 'removed' ? zh('deletedOne', {name:'tester', count:1}) : zh('checkedKept', await tester(1))));
            assert.doesNotMatch(text, /“小梅”(已经|没删成)/);
            await listed(end === 'removed' ? 2 : 3);
            assert.equal(await check.isVisible(), false);
          }
        });

        if (refused) await step('a deletion refused because another is open leaves that one as it is', async () => {
          for (const end of ['removed', 'kept']) for (const seconds of [0, 57]) {
            seed(); if (await dialog.isVisible()) await close();
            generation++; await page.evaluate(generation => { publishSync({generation, delete_id:0, delete_state:undefined}); }, generation);
            await open(); await again(2, async () => { await quiet(1, 'pending'); return failure('user_sync_delete_pending', 0, 1); });
            await again(0, failure('user_sync_delete_busy', seconds));
            if (!seconds) assert.equal(await feedback.textContent(), busyText + zh('stillUnsure', name));
            else {
              // The wait is told once and counts down for the eye.
              const counter = feedback.locator('[aria-hidden="true"]'), spoken = feedback.locator('.user-sync-spoken');
              const announced = await spoken.textContent(), first = Number(announced.match(/(\d+) 秒/)?.[1]);
              assert.ok(first > 40 && first <= 57, announced);
              const wait = value => zh('wait', {time:zh('seconds', {seconds:value})});
              assert.equal(announced, zh('errorDeleteBusy') + wait(first) + zh('stillUnsure', name));
              await page.waitForFunction(value => Number(document.querySelector('#user-sync-feedback [aria-hidden="true"]').textContent.match(/(\d+) 秒/)[1]) < value, first);
              assert.equal(await spoken.textContent(), announced);
              assert.match(await counter.textContent(), /\d+ 秒/);
              await shot('busy-wait');
            }
            assert.equal(await check.isVisible(), true);
            assert.equal(await check.isEnabled(), !seconds, 'only reading the cloud waits');
            assert.equal(await confirm().isEnabled(), true);
            await inspect(feedback, language => say(language, 'errorDeleteBusy'));
            if (end === 'removed') remove(singers[2].singer_id);
            await report(1, end);
            // The way is free now; the refused one is named.
            assert.equal(await feedback.textContent(), zh('notDeleted', await tester(0)) + zh('tryAgain') + zh(end === 'removed' ? 'checkedGone' : 'checkedKept', name));
            assert.equal(await page.locator('#user-sync-restore').isEnabled(), true, 'the wait ends with the check');
            await listed(end === 'removed' ? 2 : 3);
          }
          // When the time is up the check comes back; the own answer stays.
          seed(); await close(); generation++;
          await page.evaluate(generation => { publishSync({generation, delete_id:0, delete_state:undefined}); }, generation);
          await open(); await again(2, async () => { await quiet(1, 'pending'); return failure('user_sync_delete_pending', 0, 1); });
          await again(0, failure('user_sync_delete_busy', 3));
          assert.equal(await check.isEnabled(), false);
          const asks = requests.length;
          await page.waitForFunction(() => !document.querySelector('#user-sync-check').disabled);
          assert.equal(await feedback.textContent(), busyText + zh('stillUnsure', name));
          assert.equal(requests.length, asks, 'nothing is sent by itself');
          // The service's own limit holds the deletion; after it the page still says what did not happen.
          seed(); await close(); generation++;
          await page.evaluate(generation => { publishSync({generation, delete_id:0, delete_state:undefined}); }, generation);
          await open(); await again(2, failure('user_sync_rate_limited', 2));
          assert.equal(await confirm().isEnabled(), false);
          await page.waitForFunction(text => document.querySelector('#user-sync-feedback').textContent === text, zh('notDeleted', name) + zh('tryAgain'));
          assert.equal(await confirm().isEnabled(), true);
          // The same one again shares the open deletion and its number.
          seed(); await close(); generation++;
          await page.evaluate(generation => { publishSync({generation, delete_id:2, delete_state:undefined}); }, generation);
          await open();
          for (let i = 0; i < 2; i++) {
            replies.push(async () => { await quiet(3, 'pending'); return failure('user_sync_delete_pending', i && 3, 3); });
            if (!i) await ask(2);
            await confirm().click(); await idle();
            assert.ok((await feedback.textContent()).startsWith(zh('checking', name)));
          }
          await report(3, 'kept');
          assert.equal(await feedback.textContent(), zh('checkedKept', name));
        });

        if (refused) await step('one that had ended before is not in the way', async () => {
          // One that had ended before cannot be in the way, also when no newer state arrives.
          for (const outside of [false, true]) {
            seed(); if (await dialog.isVisible()) await close(); generation++;
            await page.evaluate(value => { fetchState = async () => publishSync(); publishSync(value); }, {generation, delete_id:7, delete_state:'removed'});
            await open(); await lost(); await again(2, failure('user_sync_delete_busy', 57));
            const node = outside ? message : feedback, waiting = async (where, text = zh('errorDeleteBusy')) => {
              const said = await node.textContent();
              assert.ok(said.startsWith(text) && /\d+ 秒/.test(said), `${where}: ${said}`);
              assert.doesNotMatch(said, /可以再试/, where);
              assert.equal(await page.locator('#user-sync-restore').isDisabled(), true, where);
            };
            if (outside) await close();
            await waiting('refused');
            await report(7, 'removed'); await waiting('the old result again');
            await report(8, 'pending'); await waiting('the open one');
            await report(8, 'kept');
            assert.equal(await node.textContent(), outside ? zh('checkedKeptAny') : zh('notDeleted', name) + zh('tryAgain') + zh('checkedKeptAny'));
            assert.equal(await page.locator('#user-sync-restore').isEnabled(), true);
          }
          await page.evaluate(() => { fetchState = async () => publishSync(); });
        });

        if (refused) await step('another Host run counts from 1 again', async () => {
          // Another Host run counts from 1 again: neither its old results nor the earlier numbers free the way.
          seed(); if (await dialog.isVisible()) await close(); generation++;
          await page.evaluate(value => publishSync(value), {generation, delete_id:8, delete_state:'pending'});
          await open(); await again(2, failure('user_sync_delete_busy', 57));
          assert.match(await feedback.textContent(), /\d+ 秒/);
          await page.evaluate(() => { state.data.state_epoch = 'epoch-counts-again'; publishSync({delete_id:1, delete_state:'removed'}); });
          assert.equal(await dialog.isVisible(), false);
          assert.equal(await message.textContent(), '');
          assert.equal(await page.locator('#user-sync-restore').isEnabled(), true);
          await open(); await lost(); await again(2, failure('user_sync_delete_busy', 57));
          for (const [id, value] of [[1, 'removed'], [2, 'pending']]) {
            await report(id, value);
            const said = await feedback.textContent();
            assert.ok(said.startsWith(zh('errorDeleteBusy')) && /\d+ 秒/.test(said), `${id} ${value}: ${said}`);
          }
          await report(2, 'removed');
          assert.equal(await feedback.textContent(), zh('notDeleted', name) + zh('tryAgain') + zh('checkedGoneAny'));
          await page.evaluate(() => { fetchState = async () => publishSync(); });
        });

        if (refused) await step('without an answer the records tell what became of it', async () => {
          const dropped = () => ({abort:true});
          for (const end of ['removed', 'kept']) for (const seen of [true, false]) {
            const where = `${end} ${seen}`;
            seed(); if (await dialog.isVisible()) await close();
            generation++; await page.evaluate(generation => { publishSync({generation, delete_id:4, delete_state:'removed'}); }, generation);
            await open(); await again(2, dropped());
            assert.equal(await feedback.textContent(), zh('unsure', name) + zh('checkHere'), where);
            assert.equal(await check.isVisible(), true, where);
            await report(4, 'removed');
            assert.equal(await feedback.textContent(), zh('unsure', name) + zh('checkHere'), 'an earlier result is no answer');
            if (seen) { await report(5, 'pending'); assert.ok((await feedback.textContent()).startsWith(zh('unsure', name)), where); }
            if (end === 'removed') remove(singers[2].singer_id);
            await report(5, end);
            await page.waitForFunction(() => document.querySelector('#user-sync-check-row').hidden);
            assert.equal(await feedback.textContent(), zh(end === 'removed' ? 'checkedGone' : 'checkedKept', name), where);
            await listed(end === 'removed' ? 2 : 3);
          }
          // Another window's deletion ended: the records still show this one.
          seed(); await close(); await report(5, 'kept'); await open(); await again(2, dropped());
          remove(singers[0].singer_id); await report(6, 'removed');
          await page.waitForFunction(() => document.querySelector('#user-sync-check-row').hidden);
          assert.equal(await feedback.textContent(), zh('checkedKept', name));
          // The own check settles it as well.
          await close(); await open(); await again(1, dropped());
          await check.click(); await idle();
          assert.equal(await feedback.textContent(), zh('checkedKept', name));
          // An answer about a changed account is dropped, whatever number it has.
          await again(1, failure('user_sync_changed', 0, 7));
          assert.equal(await dialog.isVisible(), false);
          assert.equal(await message.textContent(), zh('errorChanged'));
        });

        if (beside) await step('the own answer and an earlier result are told together', async () => {
          const fresh = async id => { seed(); if (await dialog.isVisible()) await close(); generation++; await page.evaluate(value => publishSync(value), {generation, delete_id:id, delete_state:undefined}); await open(); };
          const denied = zh('notDeleted', name) + zh('tryAgain');
          const refusals = {user_sync_delete_busy:'busy', user_sync_save_failed:'save', user_sync_rejected:'rejected'};
          const own = (kind, who) => kind === 'rejected' ? zh('errorRejected') + zh('tryAgain')
            : kind === 'save' ? zh('notSaved', who) + zh('later') : zh('notDeleted', who) + zh('tryAgain');
          const settle = async (code, end, index) => {
            if (end === 'removed') remove(singers[index].singer_id);
            await report(1, end);
            if (code === 'user_sync_rejected') await quiet(2, 'kept');
          };
          const answer = code => failure(code, 0, code === 'user_sync_rejected' && 2);
          for (const [code, kind] of Object.entries(refusals)) for (const end of ['removed', 'kept']) {
            const where = `${code} ${end}`;
            // Another window's deletion opens and ends before the answer comes.
            await fresh(0); await ask(2);
            let slow = hold(() => answer(code));
            await confirm().click(); await slow.arrived;
            await report(1, 'pending'); await settle(code, end, 0);
            await listen(feedback); slow.release(); await idle();
            let text = own(kind, name) + zh(end === 'removed' ? 'checkedGoneAny' : 'checkedKeptAny');
            assert.equal(await feedback.textContent(), text, where);
            assert.deepEqual((await heard()).filter(Boolean), [text], 'said once');
            await listed(end === 'removed' ? 2 : 3);
            assert.equal(await check.isVisible(), false, where);
            await report(kind === 'rejected' ? 2 : 1, kind === 'rejected' ? 'kept' : end);
            assert.equal(await feedback.textContent(), text, where);
            // The page's own earlier deletion ends first, then the answer comes.
            await fresh(0); await again(2, async () => { await quiet(1, 'pending'); return failure('user_sync_delete_pending', 0, 1); });
            const which = await tester(0);
            await ask(0); slow = hold(() => answer(code));
            await confirm().click(); await slow.arrived; await settle(code, end, 2);
            await listen(feedback); slow.release(); await idle();
            text = own(kind, which) + zh(end === 'removed' ? 'checkedGone' : 'checkedKept', name);
            assert.equal(await feedback.textContent(), text, where);
            assert.deepEqual((await heard()).filter(Boolean), [text], 'said once');
            // The answer comes first, then the end of the earlier one.
            if (kind === 'rejected') continue; // It has a later number: the earlier one had ended.
            await fresh(0); await again(2, async () => { await quiet(1, 'pending'); return failure('user_sync_delete_pending', 0, 1); });
            await again(0, answer(code));
            assert.equal(await feedback.textContent(), (kind === 'busy' ? busyText : own(kind, which)) + zh('stillUnsure', name), where);
            await listen(feedback); await settle(code, end, 2);
            assert.equal(await feedback.textContent(), text, where);
            assert.deepEqual((await heard()).filter(Boolean), [text], 'said once');
          }
          // The refusing one was never seen open; its end still frees the way.
          await fresh(3); await again(2, failure('user_sync_delete_busy'));
          assert.equal(await feedback.textContent(), busyText);
          await report(4, 'removed');
          assert.equal(await feedback.textContent(), denied);
          // A second one keeps the first refusal until it has ended too.
          await fresh(4); await again(2, failure('user_sync_delete_busy'));
          await report(5, 'pending');
          assert.equal(await feedback.textContent(), busyText);
          await report(6, 'pending');
          assert.equal(await feedback.textContent(), busyText);
          await report(6, 'kept');
          assert.equal(await feedback.textContent(), denied + zh('checkedKeptAny'));
          // A name that could not be saved is not hidden either.
          await fresh(0); await rows.nth(1).locator('[data-i18n="userSync.rename"]').click();
          const slow = hold(() => failure('user_sync_save_failed'));
          await confirm().click(); await slow.arrived;
          await report(1, 'pending'); await report(1, 'kept'); slow.release(); await idle();
          assert.equal(await feedback.textContent(), zh('errorSave') + zh('later') + zh('checkedKeptAny'));
        });

        if (beside) await step('a deletion that went through is told beside another result', async () => {
          const fresh = async () => { seed(); if (await dialog.isVisible()) await close(); generation++; await page.evaluate(value => publishSync(value), {generation, delete_id:0, delete_state:undefined}); await open(); };
          const went = id => () => { remove(id); return {json:{ok:true, data:{...view(), delete_id:2, delete_state:'removed'}}}; };
          // By itself it needs no word: the row is gone.
          await fresh(); await again(2, went(singers[2].singer_id));
          assert.equal(await feedback.textContent(), '');
          for (const [index, done] of [[2, zh('checkedGone', name)], [0, zh('deletedOne', {name:'tester', count:1})]]) {
            await fresh(); await ask(index);
            const slow = hold(went(singers[index].singer_id));
            await confirm().click(); await slow.arrived;
            await report(1, 'pending'); await report(1, 'kept'); await quiet(2, 'removed');
            slow.release(); await idle();
            assert.equal(await feedback.textContent(), done + zh('checkedKeptAny'));
          }
          // The next deletion of another window does not push it out.
          await report(3, 'pending'); await report(3, 'kept');
          assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}) + zh('checkedKeptAny'));
          // One still without an answer is looked up beside a refusal, too.
          await fresh(); await again(2, {abort:true}); await again(0, unsaved());
          const refused = zh('notSaved', await tester(0)) + zh('later');
          assert.equal(await feedback.textContent(), refused + zh('stillUnsure', name));
          await report(1, 'kept');
          await page.waitForFunction(() => document.querySelector('#user-sync-check-row').hidden);
          assert.equal(await feedback.textContent(), refused + zh('checkedKept', name));
        });

        if (refused) await step('a changed account leaves only the word to open again', async () => {
          for (const end of ['kept', 'removed']) for (const offline of [true, false]) {
            const where = `${end} ${offline}`;
            seed(); if (await dialog.isVisible()) await close();
            generation++;
            await page.evaluate(value => { fetchState = async () => publishSync(); publishSync(value); }, {generation, delete_id:0, delete_state:undefined});
            await open(); await again(2, async () => { await quiet(1, 'pending'); return failure('user_sync_delete_pending', 57, 1); });
            await ask(0); const slow = hold(() => failure('user_sync_changed', 0, 2));
            await confirm().click(); await slow.arrived;
            await report(1, end); if (offline) await lost();
            slow.release(); await idle();
            assert.equal(await dialog.isVisible(), false, where);
            assert.equal(await message.textContent(), zh('errorChanged'), where);
            // Later words about the old account state are not written.
            for (const [id, value] of [[1, end], [2, 'pending'], [2, 'kept'], [3, 'pending'], [3, 'removed']]) {
              await report(id, value);
              assert.equal(await message.textContent(), zh('errorChanged'), `${where} ${id} ${value}`);
            }
            generation++; await page.evaluate(value => { fetchState = async () => publishSync(); publishSync(value); }, {generation, delete_id:3, delete_state:'removed'});
            assert.equal(await message.textContent(), zh('errorChanged'), where);
            await open();
            assert.equal(await feedback.textContent(), '', where);
            assert.equal(await check.isVisible(), false, where);
            assert.equal(await page.locator('#user-sync-restore').isEnabled(), true, 'the old wait is gone');
            await close(); assert.equal(await message.textContent(), '', where);
            await report(4, 'pending'); assert.equal(await message.textContent(), zh('checkingAny'), where);
          }
        });

        if (credited) await step('what the page saw while it was busy counts', async () => {
          for (const end of ['kept', 'removed']) {
            seed(); if (await dialog.isVisible()) await close();
            await page.evaluate(() => { fetchState = async () => publishSync(); });
            const number = end === 'kept' ? 8 : 9;
            await open(); await ask(2);
            let slow = hold(() => failure('user_sync_delete_pending', 0, number));
            await confirm().click(); await slow.arrived;
            await report(number, 'pending'); if (end === 'removed') remove(singers[2].singer_id); await report(number, end); await lost();
            slow.release(); await idle();
            assert.equal(await feedback.textContent(), zh(end === 'kept' ? 'checkedKept' : 'checkedGone', name));
            assert.equal(await check.isVisible(), false);
          }
          // Another window's deletion opens and ends while a name is saved.
          seed(); await close(); await open();
          await rows.nth(1).locator('[data-i18n="userSync.rename"]').click();
          const slow = hold(() => ({json:{ok:true, data:view()}}));
          await confirm().click(); await slow.arrived;
          await report(10, 'pending'); await report(10, 'kept');
          slow.release(); await idle();
          assert.equal(await feedback.textContent(), zh('checkedKeptAny'));
          await report(10, 'kept');
          assert.equal(await feedback.textContent(), zh('checkedKeptAny'));
        });

        if (credited) await step('another login may use the same numbers', async () => {
          await report(0, undefined); await open(); await ask(2);
          const slow = hold(() => failure('user_sync_delete_pending', 0, 1));
          await confirm().click(); await slow.arrived; await report(1, 'pending');
          // The Host started again: only the epoch differs.
          await page.evaluate(() => { state.data.state_epoch = 'epoch-restarted'; publishSync({delete_id:1, delete_state:'removed'}); });
          assert.equal(await dialog.isVisible(), false);
          assert.equal(await message.textContent(), '');
          slow.release(); await idle();
          assert.equal(await dialog.isVisible(), false);
          assert.equal(await message.textContent(), zh('errorChanged'));
          await report(1, 'removed');
          assert.equal(await message.textContent(), zh('errorChanged'));
          await open(); assert.equal(await check.isVisible(), false); await close();
          // A deletion of the new run is told by itself, without the old name.
          await report(2, 'pending');
          assert.equal(await message.textContent(), zh('checkingAny'));
          await report(2, 'kept');
          assert.equal(await message.textContent(), zh('checkedKeptAny'));
          // An open one ends with its login as well.
          await report(3, undefined); await open(); await again(2, async () => { await quiet(4, 'pending'); return failure('user_sync_delete_pending', 0, 4); });
          await page.evaluate(() => { state.data.state_epoch = 'epoch-third'; publishSync({delete_id:4, delete_state:'removed'}); });
          assert.equal(await message.textContent(), '');
          await open(); assert.equal(await check.isVisible(), false);
          assert.equal(await feedback.textContent(), '');
        });

        if (credited) await step('a later deletion does not lend its result to an earlier one', async () => {
          await open(); await ask(2);
          const slow = hold(() => failure('user_sync_delete_pending', 0, 8));
          await confirm().click(); await slow.arrived;
          await report(8, 'pending'); await report(9, 'removed');
          slow.release(); await idle();
          assert.equal(await feedback.textContent(), zh('checkedAny'));
          await listed(3);
          assert.equal(await check.isVisible(), false);
          // Its own answer settles an earlier open one from the records.
          await close(); await open(); await again(2, async () => { await quiet(10, 'pending'); return failure('user_sync_delete_pending', 0, 10); });
          await again(0, () => { remove(singers[0].singer_id); return {json:{ok:true, data:{...view(), delete_id:11, delete_state:'removed'}}}; });
          assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}) + zh('checkedKept', name));
          assert.equal(await rows.count(), 2);
        });

        if (credited) await step('only known states of a numbered deletion are results', async () => {
          await report(8, 'pending');
          assert.equal(await message.textContent(), zh('checkingAny'));
          for (const value of ['finished', '', null, 1]) { await report(8, value); assert.equal(await message.textContent(), zh('checkingAny'), String(value)); }
          await report(8, 'kept');
          assert.equal(await message.textContent(), zh('checkedKeptAny'));
          // An older Host has no numbers: only its answers count.
          generation++; await page.evaluate(generation => publishSync({generation, delete_id:undefined, delete_state:undefined}), generation);
          await open(); await again(2, failure('user_sync_delete_pending'));
          for (const value of ['pending', 'removed', 'kept']) {
            await report(undefined, value);
            assert.equal(await feedback.textContent(), zh('unsure', name) + zh('checkHere'), value);
          }
          await check.click(); await idle();
          assert.equal(await feedback.textContent(), zh('checkedKept', name));
          await again(1, failure('user_sync_save_failed'));
          assert.ok((await feedback.textContent()).startsWith(zh('errorSave') + '还不确定'));
        });

        await context.close();
        return;
      }

      await step('the Host checks, then says once that it is deleted', async () => {
        await drop(2, unknown('pending'));
        assert.equal(await feedback.textContent(), zh('checking', name));
        assert.equal((await active()).id, 'user-sync-check');
        await inspect(feedback, language => say(language, 'checking', name));
        await shot('host-checking');
        // The own check stays available and nothing asks for it.
        assert.equal(await check.isVisible() && await check.isEnabled(), true);
        await listen(feedback);
        await tell('pending');
        assert.deepEqual(await heard(), [], 'the same state is not said again');
        gone(); const sent = requests.length;
        await tell('removed');
        const shownAt = Date.now();
        await page.waitForFunction(() => document.querySelectorAll('#user-sync-list .user-sync-row').length === 2);
        assert.equal(await feedback.textContent(), zh('checkedGone', name));
        assert.equal(await check.isVisible(), false);
        assert.equal((await active()).id, 'user-sync-close', 'the focus does not vanish with the button');
        await page.waitForTimeout(3000);
        for (let i = 0; i < 3; i++) await tell('removed');
        await page.waitForFunction(() => !document.querySelector('#user-sync-feedback').textContent);
        const lasted = Date.now() - shownAt;
        assert.ok(lasted > 5000 && lasted < 8500, `shown for ${lasted}ms`);
        await tell('removed');
        assert.deepEqual(await heard(), [zh('checkedGone', name), '']);
        assert.equal(requests.length, sent, 'the page asked for nothing');
        await close();
        assert.equal(await message.textContent(), '');
      });

      await step('one of several with the name went', async () => {
        await drop(0, unknown('pending')); gone(); await tell('removed');
        assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}));
        await inspect(feedback, language => say(language, 'deletedOne', {name:'tester', count:1}));
      });

      await step('a record that was kept is said until the dialog closes or something else starts', async () => {
        for (const end of ['close', 'action', 'question']) {
          await later(undefined); await drop(2, unknown('pending')); await tell('kept');
          assert.ok((await feedback.textContent()).includes('小梅'));
          if (end === 'close') {
            await inspect(feedback, language => say(language, 'checkedKept', name));
            await shot('host-kept');
            await page.waitForTimeout(6600);
            assert.ok((await feedback.textContent()).includes('没删成'), 'it does not leave by itself');
            assert.deepEqual(await closeThenState(), {between:'', after:'', inside:''});
            continue;
          }
          assert.equal(await rows.count(), 3);
          await rows.nth(1).locator('[data-i18n="userSync.rename"]').click();
          assert.ok((await feedback.textContent()).includes('没删成'), 'opening a question is no action yet');
          if (end === 'action') { await confirm().click(); await idle(); assert.equal(await feedback.textContent(), ''); }
          else { generation++; await page.evaluate(value => publishSync({generation:value, delete_state:undefined}), generation); assert.equal(await dialog.isVisible(), false); assert.equal(await message.textContent(), ''); }
          if (await dialog.isVisible()) await close();
        }
      });

      await step('what the Host says counts, also when the list says otherwise', async () => {
        // The list comes with the answer to the own check. Another device or a
        // new request may have changed it since the deletion.
        const answer = (value, listed) => () => { if (!listed) gone(); said = value; return {json:{ok:true, data:{...view(), delete_id:number, delete_state:value}}}; };
        const clears = async () => {
          await open(); await page.locator('#user-sync-clear').click(); await confirm().waitFor();
          replies.push(unknown('pending')); await confirm().click(); await idle();
          target = singers[2];
        };
        for (const [begin, value, listed, expected] of [
          [drop, 'pending', false, () => zh('checking', name)],
          [drop, 'kept', false, () => zh('checkedKept', name)],
          [drop, 'removed', true, () => zh('checkedGone', name)],
          [clears, 'removed', true, () => zh('checkedGoneClear')],
        ]) {
          const where = `${begin === drop ? 'one' : 'all'} ${value}`;
          seed(); await later(undefined); await begin(2, unknown('pending'));
          assert.equal(await check.isVisible(), true, where);
          replies.push(answer(value, listed));
          await check.click(); await idle();
          assert.equal(await feedback.textContent(), expected(), where);
          assert.equal(await check.isVisible(), value === 'pending', where);
          if (value === 'pending') {
            // The list was no answer; the Host's own one still is.
            await tell('kept');
            assert.equal(await feedback.textContent(), zh('checkedKept', name), where);
          }
          await close();
        }
      });

      await step('a result from before the page looked is not told', async () => {
        for (const value of ['removed', 'kept']) {
          generation++;
          await page.evaluate(([generation, value]) => publishSync({generation, delete_state:value}), [generation, value]);
          assert.equal(await message.textContent(), '');
          await open(); await tell(value);
          assert.equal(await feedback.textContent(), '');
          await close();
          assert.equal(await message.textContent(), '');
        }
        // Another window asked: there is a result to wait for, but no name.
        await tell('pending');
        await inspect(message, language => say(language, 'checkingAny'));
        await tell('kept');
        await inspect(message, language => say(language, 'checkedKeptAny'));
        await tell('pending');
        assert.equal(await message.textContent(), zh('checkingAny'), 'a new deletion is told again');
        await tell('removed');
        assert.equal(await message.textContent(), zh('checkedGoneAny'));
      });

      await step('answers and states may come in any order, and some not at all', async () => {
        // The state in between never arrives.
        await lost();
        await drop(2, unknown(undefined));
        assert.equal(await feedback.textContent(), zh('unsure', {name:'小梅'}) + zh('checkHere'));
        gone(); await tell('removed');
        assert.equal(await feedback.textContent(), zh('checkedGone', name));
        // An old result in the page says nothing about the next deletion.
        seed(); await close(); await tell('kept');
        await drop(2, failure('user_sync_delete_pending', 0, number + 1));
        assert.equal(await feedback.textContent(), zh('unsure', {name:'小梅'}) + zh('checkHere'));
        await tell('pending');
        assert.equal(await feedback.textContent(), zh('checking', name));
        await tell('kept');
        assert.ok((await feedback.textContent()).includes('没删成'));
        await close();
        // The result overtakes the answer that does not know it.
        await page.evaluate(() => { fetchState = async () => publishSync(); });
        await open(); await ask(2); target = singers[2];
        const slow = hold(() => failure('user_sync_delete_pending', 0, number + 1));
        await listen(feedback);
        await confirm().click(); await slow.arrived;
        await tell('pending'); gone(); await tell('removed');
        assert.equal((await heard()).filter(Boolean).length, 0, 'a running action speaks for itself');
        slow.release(); await idle();
        assert.equal(await feedback.textContent(), zh('checkedGone', name));
        await page.waitForFunction(() => document.querySelectorAll('#user-sync-list .user-sync-row').length === 2);
        assert.equal((await heard()).filter(Boolean).length, 1);
      });

      await step('a direct answer is the only result', async () => {
        await open(); await ask(2);
        let slow = hold(() => { remove(singers[2].singer_id); return {json:{ok:true, data:{...view(), delete_id:number + 1, delete_state:'removed'}}}; });
        await listen(feedback);
        await confirm().click(); await slow.arrived; await tell('pending'); await later('removed'); slow.release(); await idle();
        await tell('removed');
        assert.equal(await rows.count(), 2);
        assert.deepEqual((await heard()).filter(Boolean), []);
        // Refused: the reason alone, not also "kept".
        await ask(0);
        slow = hold(() => failure('user_sync_rejected', 0, number + 1));
        await confirm().click(); await slow.arrived; await tell('pending'); await later('kept'); slow.release(); await idle();
        await tell('kept');
        assert.deepEqual((await heard()).filter(Boolean), [zh('errorRejected') + zh('tryAgain')]);
        assert.equal(await check.isVisible(), false);
        await close();
        // The state before the answer cannot reopen what the answer settled.
        await open(); await ask(0); await lost();
        slow = hold(() => { remove(singers[0].singer_id); return {json:{ok:true, data:{...view(), delete_id:number + 1, delete_state:'removed'}}}; });
        await confirm().click(); await slow.arrived; await tell('pending'); slow.release(); await idle();
        assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}));
        assert.equal(await check.isVisible(), false);
      });

      await step('the own check uses what the Host knows', async () => {
        await drop(2, unknown('pending'));
        replies.push(async () => { await later('kept'); return {json:{ok:true, data:{...view(), delete_id:number, delete_state:'kept'}}}; });
        await check.click(); await idle();
        assert.ok((await feedback.textContent()).includes('没删成'));
        await close(); await open();
        await page.locator('#user-sync-clear').click();
        replies.push(unknown('pending'));
        await confirm().click(); await idle();
        await inspect(feedback, language => say(language, 'checkingClear'));
        await tell('kept');
        await inspect(feedback, language => say(language, 'keptClear'));
      });

      await step('with the dialog closed the settings page tells it', async () => {
        await drop(2, unknown('pending')); await close();
        await inspect(message, language => say(language, 'checking', name));
        await shot('host-checking-outside');
        gone(); await tell('removed');
        assert.equal(await dialog.isVisible(), false);
        await inspect(message, language => say(language, 'checkedGone', name));
        assert.equal(await message.evaluate(el => el.classList.contains('is-error')), false);
        await page.waitForFunction(() => !document.querySelector('#user-sync-message').textContent);
        assert.equal(await message.getAttribute('role'), 'status');
        seed(); await later(undefined); await drop(2, unknown('pending')); await close(); await tell('kept');
        assert.ok((await message.textContent()).includes('没删成'));
        await open();
        assert.equal(await message.textContent() + await feedback.textContent(), '');
      });

      await step('an open question and unfinished typing outlast the new list', async () => {
        await drop(2, unknown('pending'));
        await rows.nth(1).locator('[data-i18n="userSync.rename"]').click();
        const input = dialog.locator('input');
        await input.fill('写到一半');
        await input.evaluate(el => { el.setSelectionRange(2, 2); window.typed = el; window.blurred = 0; el.addEventListener('blur', () => blurred++); });
        gone(); await tell('removed');
        await page.waitForFunction(() => document.querySelectorAll('#user-sync-list .user-sync-row').length === 2);
        assert.deepEqual(await input.evaluate(el => [el === window.typed, el === document.activeElement, el.value, el.selectionStart, window.blurred]), [true, true, '写到一半', 2, 0]);
        await confirm().click(); await idle();
        assert.deepEqual([requests.at(-1).action, requests.at(-1).name], ['rename', '写到一半']);
        // Without its row the focus goes to Close.
        await close(); await later(undefined); await drop(1, unknown('pending'));
        await rows.nth(1).locator('[data-i18n="userSync.cancel"]').focus();
        gone(); await tell('removed');
        await page.waitForFunction(() => document.querySelectorAll('#user-sync-list .user-sync-row').length === 1);
        assert.equal((await active()).id, 'user-sync-close');
      });

      await context.close();
      return;
    }

    await step('an answer for another epoch is dropped even with the same generation number', async () => {
      // Restore must not open the earlier account's records.
      let old = hold(() => ({json:{ok:true, data:view()}}));
      await restore.click(); await old.arrived;
      singers = []; songs = [];
      await otherAccount();
      old.release(); await idle();
      assert.equal(await dialog.isVisible(), false);
      assert.equal(await message.textContent(), zh('errorChanged'));
      await open();
      assert.equal(await rows.count(), 0);
      await close();
      // Nor when the account changes while the page reads the new state.
      seed();
      await page.evaluate(() => {
        // The page also polls; only the read that belongs to Restore meets the change.
        fetchState = async () => {
          if (document.querySelector('#user-sync-restore').getAttribute('aria-busy') === 'true') state.data.state_epoch = 'epoch-late';
          publishSync();
        };
      });
      await restore.click(); await idle();
      assert.equal(await dialog.isVisible(), false);
      assert.equal(await message.textContent(), zh('errorChanged'));
      // A deletion says so too.
      await open(); await ask();
      old = hold(() => ({json:{ok:true, data:view()}}));
      await confirm().click(); await old.arrived; await otherAccount(); old.release(); await idle();
      assert.equal(await dialog.isVisible(), false);
      assert.equal(await message.textContent(), zh('errorChanged'));
      // The switch changes the generation itself; only that is expected.
      for (const crossed of [false, true]) {
        old = hold(() => { generation++; return {json:{ok:true, data:view()}}; });
        await page.locator('#user-sync-toggle').click(); await old.arrived;
        await page.evaluate(([value, crossed]) => { if (crossed) state.data.state_epoch = 'epoch-toggle'; publishSync({generation:value}); }, [generation, crossed]);
        old.release(); await idle();
        assert.equal(await message.textContent(), crossed ? zh('errorChanged') : '');
      }
    });

    await step('one question at a time, and a limit stops every deletion', async () => {
      await open(); await ask(0); await ask(1);
      assert.equal(await dialog.locator('[data-i18n="userSync.confirm"]').count(), 1);
      assert.equal(await rows.nth(0).locator('[data-i18n="userSync.remove"]').count(), 1);
      const sent = requests.length;
      replies.push(failure('user_sync_rate_limited', 58));
      await confirm().click(); await idle();
      assert.equal(requests.length, sent + 1);
      for (const button of [confirm(), dialog.locator('#user-sync-clear'), rows.nth(0).locator('[data-i18n="userSync.remove"]')]) assert.equal(await button.isDisabled(), true);
      // The action is refused, not only its button.
      await confirm().evaluate(el => { el.disabled = false; el.click(); });
      assert.equal(requests.length, sent + 1);
      // Renaming is local and goes on.
      await rows.nth(0).locator('[data-i18n="userSync.rename"]').click();
      await dialog.locator('input').fill('改名');
      await confirm().click(); await idle();
      assert.deepEqual([requests.length, requests.at(-1).action], [sent + 2, 'rename']);
    });

    await step('a lost connection never holds a deletion', async () => {
      replies.push(failure('user_sync_network', 57));
      await restore.click(); await idle();
      assert.equal(await restore.isDisabled(), true);
      await open();
      assert.equal(await dialog.locator('#user-sync-clear').isEnabled(), true);
      await ask(2);
      assert.equal(await confirm().isEnabled(), true);
      await confirm().click(); await idle();
      assert.equal(requests.at(-1).action, 'delete');
      assert.equal(await rows.count(), 2);
      assert.equal(await feedback.textContent(), '', 'nobody else has this name');
    });

    await step('profiles of one name stay apart in the list, the question and the result', async () => {
      const at = seconds => new Date(2026, 11, 24, 21, 5, seconds).getTime();
      const facts = async () => (await rows.locator('.user-sync-meta').allTextContents());
      const equal = (first, second) => {
        singers = [profile(1,'tester',at(first)), profile(2,'tester',at(second)), profile(3,'小梅',at(first))];
        songs = [1,2,3].map(i => ({event_id:'event-'+i, singer_id:singers[i-1].singer_id, bvid:'BV1xx411c7mD', page:i, ended_at:used(12,1)}));
      };
      // To the minute while that is enough.
      await open();
      assert.ok((await facts()).every(text => /21:05(?!:)/.test(text)), String(await facts()));
      await close();
      // To the second when the minute is the same, only for that name.
      equal(0, 12); await open();
      let seen = await facts();
      assert.ok(seen[0].includes('21:05:00') && seen[1].includes('21:05:12') && /21:05(?!:)/.test(seen[2]), String(seen));
      await ask(1);
      assert.ok((await rows.nth(1).innerText()).includes('21:05:12'));
      await close();
      // By their place in the list when nothing else differs.
      equal(7, 7); await open();
      seen = await facts();
      assert.ok([0, 1].every(i => seen[i].includes(zh('sameName', {index:i + 1, total:2}))) && !seen[2].includes('同名'), String(seen));
      await ask(1);
      const question = await rows.nth(1).innerText();
      assert.ok(question.includes(zh('sameName', {index:2, total:2})), question);
      for (const text of await rows.nth(1).locator('.user-sync-delete-detail').all()) await inspect(text, () => '');
      assert.doesNotMatch(await dialog.innerText(), /10000000|0000-4000/);
      await shot('same-name');
      // The result says that another one is left.
      const pending = failure('user_sync_delete_pending'), id = singers[1].singer_id;
      replies.push(pending);
      await confirm().click(); await idle();
      assert.ok((await feedback.textContent()).includes(zh('sameName', {index:2, total:2})));
      await inspect(feedback, language => say(language, 'sameName', {index:2, total:2}));
      remove(id);
      await check.click(); await idle();
      assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}));
      await inspect(feedback, language => say(language, 'deletedOne', {name:'tester', count:1}));
      await close();
      equal(0, 12); await open(); await ask(0); await confirm().click(); await idle();
      assert.equal(await feedback.textContent(), zh('deletedOne', {name:'tester', count:1}));
    });

    await step('the live region says the result once', async () => {
      await open(); await ask();
      await feedback.evaluate(el => {
        window.heard = [];
        new MutationObserver(() => { if (el.textContent) heard.push(el.textContent); }).observe(el, {childList:true, characterData:true, subtree:true});
      });
      replies.push(failure('user_sync_delete_pending'));
      await confirm().click(); await idle();
      const heard = await page.evaluate(() => window.heard);
      assert.deepEqual(heard, [await feedback.textContent()]);
      // Every write counts, also one replaced before the observer runs.
      await page.evaluate(() => {
        const el = document.querySelector('#user-sync-feedback'), text = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent');
        window.written = [];
        Object.defineProperty(el, 'textContent', {configurable:true, get() { return text.get.call(this); }, set(value) { if (value) written.push(value); text.set.call(this, value); }});
      });
      replies.push(failure('user_sync_network'));
      await check.click(); await idle();
      assert.deepEqual(await page.evaluate(() => window.written.filter(value => value === t('userSync.failed'))), []);
      await feedback.evaluate(el => { delete el.textContent; });
    });

    await step('a running action stays visible while the category changes', async () => {
      await open(); await ask();
      const held = hold(() => failure('user_sync_network')), category = page.locator('#user-sync-category'), sent = requests.length;
      await confirm().click(); await held.arrived;
      await category.selectOption('songs'); await category.selectOption('singers');
      assert.equal(await dialog.locator('button[aria-busy="true"]').count(), 1);
      assert.equal(await rows.count(), 3);
      for (const button of await dialog.locator('#user-sync-list button, #user-sync-clear').all()) assert.equal(await button.isDisabled(), true, await button.textContent());
      await category.selectOption('songs');
      await page.mouse.click(4, 4);
      assert.equal(await dialog.isVisible(), true);
      held.release(); await idle();
      assert.equal(requests.length, sent + 1);
      assert.equal(await feedback.textContent(), zh('errorNetwork') + zh('later'));
      await category.selectOption('singers');
      await ask(1);
      assert.equal(await confirm().isEnabled(), true);
    });

    await step('focus follows the question and comes back', async () => {
      await open();
      const enter = async locator => { await locator.focus(); await page.keyboard.press('Enter'); };
      for (const key of ['remove', 'rename']) {
        await enter(rows.nth(1).locator(`[data-i18n="userSync.${key}"]`));
        const asked = await active();
        assert.equal(asked.row, 1, JSON.stringify(asked));
        if (key === 'remove') assert.ok(asked.key === 'userSync.cancel' && [zh('confirmDelete'), 'tester', zh('deleteSongs', {count:1})].every(text => asked.about.includes(text)), JSON.stringify(asked));
        await enter(rows.nth(1).locator('[data-i18n="userSync.cancel"]'));
        const back = await active();
        assert.deepEqual([back.row, back.key], [1, 'userSync.' + key]);
      }
      await enter(page.locator('#user-sync-clear'));
      assert.equal((await active()).key, 'userSync.cancel');
      await page.keyboard.press('Enter');
      assert.equal((await active()).id, 'user-sync-clear');
      // With the row gone the focus goes to Close, never to another profile's button.
      for (const index of [1, 0]) {
        const left = await rows.count();
        await enter(rows.nth(index).locator('[data-i18n="userSync.remove"]'));
        await enter(confirm()); await idle();
        assert.equal(await rows.count(), left - 1);
        assert.equal((await active()).id, 'user-sync-close');
      }
      await close();
      assert.equal((await active()).id, 'user-sync-manage');
    });

    await step('what the dialog said does not move outside when a state arrives as it closes', async () => {
      const unknown = async index => { await open(); await ask(index); replies.push(failure('user_sync_delete_pending')); await confirm().click(); await idle(); };
      const quiet = async said => {
        assert.equal(await feedback.textContent(), said);
        assert.deepEqual(await closeThenState(), {between:'', after:'', inside:''}, said);
      };
      // Still there after a check, one of two gone, and a failure that is over.
      await unknown(2); await check.click(); await idle();
      const kept = await feedback.textContent();
      assert.ok(kept.includes('小梅'), kept);
      await quiet(kept);
      await open(); await ask(0); await confirm().click(); await idle();
      await quiet(zh('deletedOne', {name:'tester', count:1}));
      await open(); await ask(0); replies.push(failure('user_sync_network')); await confirm().click(); await idle();
      await quiet(zh('errorNetwork') + zh('later'));
    });

    await step('what concerns the settings page is said there when a state arrives as the dialog closes', async () => {
      const outside = async expected => {
        const seen = await closeThenState();
        assert.ok(expected.test(seen.between) && expected.test(seen.after) && !seen.inside, JSON.stringify(seen));
      };
      // A result that is still unknown, and a wait that still runs.
      await open(); await ask(2); replies.push(failure('user_sync_delete_pending')); await confirm().click(); await idle();
      await outside(new RegExp(zh('checkOutside')));
      await open(); await check.click(); await idle();
      await ask(2); replies.push(failure('user_sync_rate_limited', 57)); await confirm().click(); await idle();
      await outside(/\d+ 秒/);
      // The account changed while a singer was chosen: the state that says so closes the dialog.
      generation++;
      await page.evaluate(value => publishSync({generation:value}), generation);
      await page.locator('#user-sync-pick').evaluate(el => el.click()); await dialog.waitFor(); await idle();
      await page.evaluate(value => {
        window.heldState = new Promise(resolve => { window.letState = resolve; });
        fetchState = async () => { await window.heldState; publishSync({generation:value}); };
      }, ++generation);
      replies.push(failure('user_sync_changed'));
      await rows.nth(2).locator('[data-i18n="userSync.use"]').click(); await idle();
      assert.equal(await feedback.textContent(), zh('errorChanged'));
      await page.evaluate(() => letState());
      await dialog.waitFor({state:'hidden'});
      await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 50)));
      assert.equal(await message.textContent(), zh('errorChanged'));
      assert.equal(await message.evaluate(el => el.classList.contains('is-error')), false);
    });

    await step('a wait ends on the settings page by itself and sends nothing', async () => {
      await open(); await ask();
      const sent = requests.length;
      replies.push(failure('user_sync_rate_limited', 4));
      await confirm().click();
      await page.waitForFunction(() => /\d/.test(document.querySelector('#user-sync-feedback').textContent));
      await close();
      await page.waitForFunction(() => !document.querySelector('#user-sync-restore').disabled);
      assert.equal(await message.textContent(), zh('waitOver'));
      assert.equal(requests.length, sent + 1);
    });
  }
  await context.close();
});
