import assert from 'node:assert/strict';
import { before, test } from 'node:test';
import { chromium } from 'playwright';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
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
