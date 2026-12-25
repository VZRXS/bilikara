// Shipped Host controls against a real native Host. Platform markers select the
// actual CSS/navigation; the iOS case uses the web dock, not a UIKit simulator.
import {openCastMenu} from './browser/host_tool_navigation.mjs';
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {r7Item} from './queue_r7_support.mjs';

const explicitAlpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !explicitAlpha && 'Requires the real native Host fixture';
const evidence = process.env.BILIKARA_UI_CONTROLS_EVIDENCE;
let alpha;
before(async () => { if (!skip) alpha = explicitAlpha || await buildNativeAlpha(); }, {timeout: 300000});
const settled = page => page.evaluate(async () => {
  await document.fonts.ready;
  await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getComputedTiming().iterations !== Infinity).map(a => a.finished));
});
const rgb = value => value.match(/[\d.]+/g).slice(0, 3).map(Number);
function contrast(a, b) {
  const luminance = color => rgb(color).map(c => c / 255).map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4)
    .reduce((sum, c, i) => sum + c * [.2126, .7152, .0722][i], 0);
  const [x, y] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (x + .05) / (y + .05);
}
// Explicit product decision: restore the original Light accent/white pair.
// Its ~4.03:1 contrast is a documented normal-text AA limitation, not a 4.5:1
// pass. Other palettes and neutral/danger controls retain their contrast gates.
function assertPrimaryPair(control, theme, description) {
  if (theme === 'dark') {
    assert.equal(control.accent, 'rgb(224, 108, 83)', 'retain the brand accent');
    assert.equal(control.background, 'rgb(178, 71, 51)', description + ': Dark solid action');
    assert.equal(control.color, 'rgb(255, 255, 255)');
  } else assert.equal(control.background, control.accent, description + ': uses the original theme accent');
  const ratio = contrast(control.color, control.background);
  if (theme === 'light') {
    assert.equal(control.background, 'rgb(208, 90, 63)', description + ': original Light orange');
    assert.equal(control.color, 'rgb(255, 255, 255)', description + ': original Light foreground');
    assert.ok(ratio > 4.02 && ratio < 4.04, description + ': record the exact legacy contrast limitation, not an AA pass');
  } else {
    assert.ok(ratio >= 4.5, description + ': normal-size text contrast');
  }
}
const readControl = (page, selector) => page.locator(selector).evaluate(n => {
  const r = n.getBoundingClientRect(), s = getComputedStyle(n), rootStyle = getComputedStyle(document.documentElement);
  // Resolve the token through an existing computed property, not a CSS parser.
  const probe = document.createElement('span'); probe.style.color = rootStyle.getPropertyValue('--accent'); document.body.append(probe);
  const accent = getComputedStyle(probe).color; probe.remove();
  const surface = node => {
    const layers = [];
    for (let current = node; current; current = current.parentElement) layers.unshift(getComputedStyle(current).backgroundColor);
    const composed = layers.reduce((background, color) => {
      const components = color.match(/[\d.]+/g)?.map(Number) || [0, 0, 0, 0];
      const alpha = components.length > 3 ? components[3] : 1;
      return background.map((value, index) => value * (1 - alpha) + components[index] * alpha);
    }, [255, 255, 255]);
    return `rgb(${composed.join(', ')})`;
  };
  return {x:r.x, y:r.y, width:r.width, height:r.height, background:s.backgroundColor, color:s.color,
    surface:surface(n), surroundingSurface:surface(n.parentElement),
    border:s.border, borderColor:s.borderColor, borderWidth:parseFloat(s.borderWidth),
    radius:s.borderRadius, fontSize:s.fontSize, fontWeight:s.fontWeight,
    outline:s.outlineStyle, outlineColor:s.outlineColor, outlineWidth:parseFloat(s.outlineWidth), outlineOffset:parseFloat(s.outlineOffset),
    focusVisible:n.matches(':focus-visible'), shadow:s.boxShadow, accent, disabled:n.disabled};
});
async function saveEvidence(page, stem, samples) {
  if (!evidence) return;
  mkdirSync(evidence, {recursive:true});
  await page.screenshot({path:path.join(evidence, stem + '.png')});
  if (samples) writeFileSync(path.join(evidence, stem + '.json'), JSON.stringify(samples, null, 2), 'utf8');
}
async function open(t, engine, platform, {history = false, remote = false} = {}) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ui-controls-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive:true, force:true}); } }
  });
  if (history) writeFileSync(path.join(home, 'host-state.json'), JSON.stringify({schema_version:1, state:{
    session_started_at:1, updated_at:1, session_played_file:'controls.json', session_users:['A'],
    current_item:r7Item('A0'), playlist:[r7Item('A1')],
    history:[{key:'history-1', title:'UI history fixture', display_title:'UI history fixture',
      original_url:'https://www.bilibili.com/video/BV1xx411c7mD', resolved_url:'https://www.bilibili.com/video/BV1xx411c7mD', requested_at:1}],
  }}), 'utf8');
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  if ((await host.api('/api/state')).session_flags?.startup_choice_pending) await host.api('/api/session/startup-choice', {choice:'continue'});
  if (!history) {
    await host.api('/api/session-users/add', {name:'A'});
    await host.api('/api/catalog/contributor-key', {key:'ui-control-fixture-key'});
  }
  browser = await engine.launch();
  const context = await browser.newContext({viewport:platform === 'desktop' ? {width:1280,height:800} : {width:393,height:844}, hasTouch:platform !== 'desktop'});
  if (!remote) await context.addCookies([...host.cookies].map(([name,value]) => ({name,value,url:host.base})));
  await context.addInitScript(() => { localStorage.setItem('bilikara.update.automatic', 'false'); localStorage.setItem('bilikara.cast.view', 'scan'); });
  await context.route('**/*', async route => {
    const u = new URL(route.request().url());
    if (u.origin !== host.base) return route.abort();
    if (!remote && ['/', '/index.html'].includes(u.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body:(await response.text()).replace('data-host-platform="android"', 'data-host-platform="' + platform + '"')});
    }
    // Offline catalog options only; navigation, modal state and controls are real.
    if (u.pathname === '/api/gatcha/pool-config') return route.fulfill({json:{ok:true, data:{scope:'pool',uid_weight:50,favlist_weight:50,
      excluded_uids:[],excluded_favlist_folders:[],uid_options:[{uid:'123',name:'Fixture UP',count:4}],favlist_folder_options:[{id:'456',title:'Fixture folder',count:2}]}}});
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(remote => typeof state !== 'undefined' && (remote || state.hasValidStateResponse) && state.data?.session_user_entries?.length === 1, remote);
  if (remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.locator('#remote-identity-input').fill('UI remote');
    await page.locator('#remote-identity-form button[type="submit"]').click();
    await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  }
  await page.evaluate(() => { window.__controlMediaNodes = [...document.querySelectorAll('video,audio')]; });
  t.after(() => assert.deepEqual(errors, []));
  return {page, host};
}
async function workspace(page, platform, name) {
  if (name === 'cast') return openCastMenu(page);
  if (platform === 'desktop') return page.locator('#work-rail-' + name).click();
  if (name === 'settings' || name === 'my') {
    await page.locator('[data-android-page="my"]').click();
    if (name === 'my') return page.locator('#android-my-page:not([inert])').waitFor({state:'visible'});
    await page.locator('#android-open-settings').click();
    return page.locator('#host-workspace-settings').waitFor({state:'visible'});
  }
  if (name === 'random') {
    await page.locator('[data-android-page="request"]').click();
    return page.locator('#android-request-random').click();
  }
  if (name === 'history') {
    await page.locator('[data-android-page="queue"]').click();
    return page.locator('[data-android-workspace="history"]').click();
  }
  throw Error('Unknown workspace ' + name);
}
async function revealOwner(page, platform, selector) {
  const destination = await page.locator(selector).evaluate(n => ({
    name: n.closest('#presentation-settings-panel') ? 'cast' : n.closest('#android-my-page') ? 'my' : n.closest('[data-host-workspace-panel]')?.dataset.hostWorkspacePanel || 'settings',
    inactive: Boolean(n.closest('[hidden], [inert]')),
  }));
  if (destination.inactive || !await page.locator(selector).isVisible()) await workspace(page, platform, destination.name);
  await page.locator(selector).scrollIntoViewIfNeeded();
  await settled(page);
}
async function settingsGrouping(page, platform, engine) {
  const viewports = platform === 'desktop'
    ? [{width:1280,height:800},{width:700,height:600}]
    : [{width:393,height:844},{width:360,height:740}];
  await page.evaluate(() => applyTheme('light'));
  for (const viewport of viewports) {
    await page.setViewportSize(viewport);
    for (const language of ['zh','en','ja']) {
      await page.evaluate(language => setLanguage(language), language);
      await revealOwner(page,platform,'#requester-display-style');
      const requester = await page.locator('#requester-display-style').evaluate(select => {
        const color = document.getElementById('requester-multicolor');
        const group = select.closest('[role="group"],fieldset');
        const bounds = node => {const r=node.getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width,height:r.height};};
        const heading = group && document.getElementById(group.getAttribute('aria-labelledby'));
        const selectBounds=bounds(select), colorBounds=bounds(color.closest('label'));
        return {grouped:Boolean(group&&group.contains(color)&&heading&&heading.textContent.trim()),
          group:group&&bounds(group),shell:bounds(select.parentElement),select:selectBounds,color:colorBounds,
          distinctRows:colorBounds.bottom<=selectBounds.top+.5,
          overflow:document.documentElement.scrollWidth-innerWidth,
          labelFont:getComputedStyle(select.labels[0].querySelector('.cache-panel-label')).fontSize,
          colorFont:getComputedStyle(color.labels[0].querySelector('.cache-panel-label, span')).fontSize,
          selectOverflow:select.scrollWidth-select.clientWidth};
      });
      assert.ok(requester.grouped&&requester.distinctRows,'related requester controls share one named group and separate hit rows: '+JSON.stringify(requester));
      assert.equal(requester.labelFont,requester.colorFont,'requester setting labels use the same text tier');
      assert.ok(requester.overflow<=1&&requester.select.left>=requester.group.left&&requester.select.right<=requester.group.right+1,'requester controls fit narrow/localized groups: '+JSON.stringify(requester));
      assert.equal(requester.shell.height,34,'compact display-style pill');
      if (platform!=='desktop') assert.ok(requester.select.height>=44,'the compact mobile preference keeps its in-flow touch target');
      await saveEvidence(page,`settings-requester-${engine}-${platform}-${viewport.width}-${language}`,requester);

      await revealOwner(page,platform,'#diagnostic-copy-button');
      const diagnostics = await page.locator('#diagnostic-copy-button').evaluate(copy => {
        const group=copy.closest('.diagnostic-panel-row');
        const heading=group.querySelector('.diagnostic-heading').getBoundingClientRect();
        const network=group.querySelector('#network-diagnostics-row');
        const sync=document.querySelector('#user-sync-status');
        if (network.previousElementSibling!==group.querySelector('.diagnostic-heading') || !copy.closest('.diagnostic-heading') || !sync.closest('.settings-section-heading-with-status') || sync.getAttribute('role')!=='status') throw Error('network must follow the report heading and sync status must remain with its title');
        const actions=copy.parentElement.getBoundingClientRect();
        const row=group.getBoundingClientRect();
        const buttons=[...copy.parentElement.querySelectorAll('button,select')].filter(n=>n.getClientRects().length&&getComputedStyle(n).visibility!=='hidden');
        const title=group.querySelector('.cache-advanced-label-row').getBoundingClientRect();
        return {grouped:(title.right<=actions.left+.5 || title.bottom<=actions.top+.5)
            && (!network.getClientRects().length || network.getBoundingClientRect().top>=heading.bottom),
          fits:buttons.every(n=>{const r=n.getBoundingClientRect();return r.left>=row.left-1&&r.right<=row.right+1&&n.scrollWidth<=n.clientWidth+1;}),
          nonoverlap:buttons.every((n,i)=>buttons.slice(i+1).every(m=>{const a=n.getBoundingClientRect(),b=m.getBoundingClientRect();return a.right<=b.left+.5||b.right<=a.left+.5||a.bottom<=b.top+.5||b.bottom<=a.top+.5;})),
          heading:{top:heading.top,bottom:heading.bottom},actions:{top:actions.top,bottom:actions.bottom},
          overflow:document.documentElement.scrollWidth-innerWidth};
      });
      assert.ok(diagnostics.grouped&&diagnostics.fits&&diagnostics.nonoverlap&&diagnostics.overflow<=1,
        'diagnostic output actions belong with their heading and remain bounded: '+JSON.stringify({platform,language,viewport,diagnostics}));
      await saveEvidence(page,`settings-diagnostics-${engine}-${platform}-${viewport.width}-${language}`,diagnostics);
    }
  }
  await page.setViewportSize(viewports[0]);
  await page.evaluate(() => setLanguage('zh'));
}
for (const engine of [chromium,webkit]) for (const platform of ['desktop','android','ios']) {
  test(engine.name() + ' ' + platform + ' control roles, help targets and gacha header remain consistent in all themes', {skip,timeout:180000}, async t => {
    const {page} = await open(t, engine, platform);
    const samples = [];
    await workspace(page, platform, 'settings');
    for (const theme of ['light','dark','blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await revealOwner(page, platform, '#pool-contributor-key');
      const fieldBefore = await readControl(page, '#pool-contributor-key');
      await page.locator('#pool-contributor-key').fill('fixture-key');
      await settled(page);
      const field = await readControl(page, '#pool-contributor-key');
      assert.ok(field.focusVisible && field.outlineWidth === 1 && field.outlineOffset + field.outlineWidth <= 0,
        'the keyboard-focused field has one bounded inset indicator: ' + JSON.stringify(field));
      assert.ok(contrast(field.outlineColor, field.surface) >= 3, 'field focus remains distinguishable on its actual surface');
      assert.equal(field.width, fieldBefore.width, 'focus does not resize the field');
      assert.equal(field.height, fieldBefore.height, 'focus does not change the row height');
      await page.keyboard.press('Tab');
      await settled(page);
      const primary = await readControl(page, '#pool-contributor-save');
      assert.equal(primary.disabled, false, 'typing enables the actual primary save action');
      assertPrimaryPair(primary, theme, 'primary form action');
      if (theme === 'light') assert.ok(rgb(primary.color).every(value => value >= 245), 'light-theme primary actions use a light foreground');
      assert.equal(primary.focusVisible, true, 'Tab reaches the primary action');
      assert.ok(primary.outlineWidth === 1 && primary.outlineOffset + primary.outlineWidth <= 0,
        'platform focus indicator remains fully visible: ' + JSON.stringify(primary));
      for (const owner of [field,primary]) {
        assert.equal(owner.outline,'solid');
        assert.equal(owner.outlineOffset,-1);
        if(owner===field){
          assert.match(owner.shadow,/0px 0px 0px 3px/);
          assert.doesNotMatch(owner.shadow,/inset/);
        }else assert.doesNotMatch(owner.shadow,/0px 0px 0px 3px/);
      }
      assert.ok(contrast(primary.outlineColor,primary.background)>=3,
        'an inset primary focus ring contrasts with the filled button, rather than painting accent on accent');
      const outline = await readControl(page, '#pool-contributor-clear');
      assert.equal(outline.disabled, false, 'the real configured key exposes its secondary clear action');
      assert.equal(outline.height,field.height,'the neutral clear-key action keeps the ordinary form height');
      assert.doesNotMatch(await page.locator('#pool-contributor-clear').getAttribute('class'), /action-outline/);
      assert.notEqual(outline.background, 'rgba(0, 0, 0, 0)', 'clear key keeps a recognizable neutral surface');
      assert.notEqual(outline.background, primary.background, 'the paired secondary does not take primary emphasis');
      assert.ok(contrast(outline.color,outline.surface)>=4.5, 'neutral clear-key text remains readable');
      const selected = await readControl(page, '.language-switch .mode-button.active');
      assert.deepEqual([selected.color, selected.background], [primary.color, primary.background], 'selected language shares the primary foreground/background pairing');
      assertPrimaryPair(selected, theme, 'selected language segment');
      const sample = {engine:engine.name(),platform,theme,field,primary,primaryContrast:contrast(primary.color,primary.background),outline};
      await saveEvidence(page, 'controls-' + engine.name() + '-' + platform + '-' + theme, sample);
      if (platform === 'desktop') {
        await page.locator('#pool-contributor-save').hover(); await settled(page);
        const hover=await readControl(page,'#pool-contributor-save');
        assert.equal(hover.background,primary.background);
        assertPrimaryPair(hover, theme, 'hover preserves the original primary pairing');
        await page.mouse.down();
        const pressed=await readControl(page,'#pool-contributor-save');
        assertPrimaryPair(pressed, theme, 'press preserves the original primary pairing');
        await page.mouse.move(0,0); await page.mouse.up();
        sample.hover=hover;sample.pressed=pressed;
      }
      await revealOwner(page, platform, '#update-check-button');
      await page.mouse.move(0,0); await settled(page);
      const secondary = await readControl(page, '#update-check-button');
      assert.notEqual(secondary.background, secondary.accent, 'routine update check is a neutral tool');
      assert.ok(contrast(secondary.color, secondary.background) >= 4.5, 'neutral tool text is readable');
      assert.equal(secondary.height, 32, 'compact tools keep one visible size on every platform');
      if (platform !== 'desktop') assert.equal(await page.locator('#update-check-button').evaluate(n => getComputedStyle(n, '::after').height), '44px', 'touch input still gets a 44px target');
      sample.secondary = secondary;
      await revealOwner(page, platform, '#data-reset-button');
      const destructive = await readControl(page, '#data-reset-button');
      assert.notEqual(destructive.surface, destructive.surroundingSurface, 'destructive maintenance actions retain a visible button surface');
      assert.ok(destructive.borderWidth === 1 && destructive.borderColor === 'rgba(0, 0, 0, 0)', 'transparent border preserves geometry');
      assert.ok(contrast(destructive.color, destructive.surface) >= 4.5, 'danger text remains readable over its tinted surface');
      assert.notEqual(destructive.color, primary.color);
      sample.destructive = destructive;
      samples.push(sample);
    }
    await settingsGrouping(page,platform,engine.name());
    await revealOwner(page,platform,'#player-reset-button');
    const reset = await readControl(page,'#player-reset-button');
    assert.notEqual(reset.surface,reset.surroundingSurface,'reset player has a recognizable warning button surface');
    assert.match(await page.locator('#player-reset-button').getAttribute('class'),/action-destructive/);
    let resetRequests=0;
    page.on('request',request=>{if(request.method()==='POST'&&new URL(request.url()).pathname==='/api/player/reset')resetRequests++;});
    for (const language of ['zh','en','ja']) {
      await page.evaluate(language=>setLanguage(language),language);
      await page.locator('#player-reset-button').click();
      const confirmation=page.locator('#confirm-popover');
      await confirmation.waitFor({state:'visible'});
      const text=await confirmation.innerText();
      assert.match(text,/100\s*%/,'reset confirmation discloses the full-volume consequence');
      assert.match(text,language==='zh'?/取消静音/:language==='ja'?/ミュート.*解除/:/unmute|unmuted/i,'reset confirmation discloses unmuting');
      assert.equal(await page.locator('#confirm-ok').innerText(),await page.evaluate(()=>t('service.resetPlayerAction')));
      assert.match(await page.locator('#confirm-ok').getAttribute('class'),/action-destructive/);
      assert.doesNotMatch(await page.locator('#confirm-ok').getAttribute('class'),/next-button/);
      await saveEvidence(page,`reset-player-${engine.name()}-${platform}-${language}`,{text,control:await readControl(page,'#confirm-ok')});
      await page.locator('#confirm-cancel').click();
      await confirmation.waitFor({state:'hidden'});
    }
    assert.equal(resetRequests,0,'opening and cancelling the warning does not reset playback');
    await page.evaluate(()=>setLanguage('zh'));
    const infoSelector = '[aria-describedby="cache-advanced-diagnostics-info"]';
    await revealOwner(page, platform, infoSelector);
    const help = page.locator(infoSelector);
    const helpBounds = await help.evaluate(n => {
      const rect = n => {const r=n.getBoundingClientRect(); return {x:r.x,y:r.y,width:r.width,height:r.height,right:r.right,bottom:r.bottom};};
      return {button:rect(n), region:rect(n.closest('.cache-contextual-info-region')), margin:getComputedStyle(n).margin};
    });
    assert.equal(helpBounds.margin, '0px', 'help target is laid out, not expanded into its neighbors with negative margins');
    assert.equal(helpBounds.button.width, platform === 'desktop' ? 32 : 44);
    assert.equal(helpBounds.button.height, platform === 'desktop' ? 32 : 44);
    const outside = {x:helpBounds.region.x+2,y:helpBounds.region.y+helpBounds.region.height/2};
    assert.ok(outside.x < helpBounds.button.x, 'the heading has a real point outside the help control');
    await page.mouse.move(outside.x,outside.y);
    // Exceed the production 160ms hover delay to prove that a different target
    // cannot schedule this help. No readiness or network behavior relies on it.
    await page.waitForTimeout(240);
    assert.equal(await help.getAttribute('aria-expanded'),'false','hovering the setting label does not open help');
    if (platform === 'desktop') {
      await help.hover();
      await page.waitForFunction(selector => document.querySelector(selector).getAttribute('aria-expanded') === 'true', infoSelector);
      await page.mouse.move(outside.x,outside.y);
      await page.waitForFunction(selector => document.querySelector(selector).getAttribute('aria-expanded') === 'false', infoSelector);
    }
    await help.click();
    assert.equal(await help.getAttribute('aria-expanded'),'true','the visible help button opens pinned help');
    await help.click();
    assert.equal(await help.getAttribute('aria-expanded'),'false','the same button dismisses pinned help');
    await revealOwner(page, platform, '#ear-monitor-host-toggle');
    const switchGeometry = await page.locator('.ear-monitor-host-field').evaluate(n => {
      const row=n.closest('.ear-monitor-host-row').getBoundingClientRect(),field=n.getBoundingClientRect(),track=n.querySelector('.cache-preview-switch').getBoundingClientRect();
      return {field:{x:field.x,y:field.y,width:field.width,height:field.height},track:{width:track.width,height:track.height},
        contained:field.left>=row.left-.5&&field.right<=row.right+.5&&field.top>=row.top-.5&&field.bottom<=row.bottom+.5,
        statusHidden:document.getElementById('ear-monitor-host-state').hidden, label:n.querySelector('input').getAttribute('aria-labelledby')};
    });
    assert.ok(switchGeometry.contained && switchGeometry.field.height >= 44, 'the switch label owns one bounded accessible row: '+JSON.stringify(switchGeometry));
    assert.deepEqual(switchGeometry.track,{width:48,height:30},'the visual track does not expand with its label');
    assert.equal(switchGeometry.statusHidden,true);
    assert.equal(switchGeometry.label,'ear-monitor-host-label');
    const wasChecked = await page.locator('#ear-monitor-host-toggle').isChecked();
    await page.locator('#cast-preferences-title').click();
    assert.equal(await page.locator('#ear-monitor-host-toggle').isChecked(),wasChecked,'neighbor heading does not toggle the switch');
    await workspace(page, platform, 'random');
    await page.locator('#gatcha-pool-config-toggle').click();
    await page.waitForFunction(() => {const n=document.querySelector('[data-gatcha-scope-tabs]');return n&&!n.hidden&&!n.querySelector('button').disabled;});
    await settled(page);
    const gacha = await page.locator('.gatcha-pool-config-card').evaluate(n => {
      const card=n.getBoundingClientRect(),head=n.querySelector('.selection-modal-head').getBoundingClientRect(),tabs=n.querySelector('[data-gatcha-scope-tabs]').getBoundingClientRect();
      return {headerTop:head.top-card.top-parseFloat(getComputedStyle(n).borderTopWidth),headerToTabs:tabs.top-head.bottom,token:parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--panel-header-content-gap')),
        cursor:getComputedStyle(n.querySelector('[data-scope-view="category"]')).cursor,overflow:n.scrollWidth-n.clientWidth};
    });
    assert.equal(gacha.headerTop,20,'the dialog owns one title inset');
    assert.equal(gacha.headerToTabs,gacha.token,'the first segmented row has a real, shared header/content gap');
    assert.ok(gacha.headerToTabs > 0 && gacha.headerToTabs <= 16,'spacing stays compact rather than accumulating margins');
    assert.equal(gacha.cursor,'pointer');
    assert.ok(gacha.overflow <= 1);
    for (const theme of ['light','dark','blue']) {
      await page.evaluate(theme=>applyTheme(theme),theme); await settled(page);
      const save = await readControl(page,'#gatcha-pool-config-modal-save');
      const formPrimary = samples.find(sample => sample.theme === theme && sample.primary).primary;
      assert.deepEqual([save.color,save.background],[formPrimary.color,formPrimary.background],'dialog and form primary actions share one theme pairing');
      assertPrimaryPair(save, theme, 'dialog Save primary pairing');
      samples.push({theme,dialogPrimary:save,contrast:contrast(save.color,save.background)});
    }
    await page.locator('[data-scope-view="category"]').click();
    assert.equal(await page.locator('[data-scope-view="category"]').getAttribute('aria-selected'),'true');
    await saveEvidence(page,'gacha-'+engine.name()+'-'+platform,{gacha,helpBounds,switchGeometry,samples});
    await page.locator('#gatcha-pool-config-modal-close').click();
    assert.equal(await page.evaluate(() => __controlMediaNodes.every((n,i) => n === document.querySelectorAll('video,audio')[i])),true,'control/navigation changes preserve media nodes');
  });
}
for (const engine of [chromium,webkit]) test(engine.name()+' clear-history is a named destructive action with cancel, failure and duplicate guards', {skip,timeout:120000}, async t => {
  const {page,host} = await open(t,engine,'desktop',{history:true});
  const identity = snapshot => ({current:snapshot.current_item?.id, queue:snapshot.playlist.map(n=>n.id)});
  const before = await host.api('/api/state');
  assert.equal(before.history.length,1,'history comes from the real persisted native checkpoint');
  await workspace(page,'desktop','history');
  const trigger = page.locator('#clear-history-button');
  assert.equal(await trigger.getAttribute('aria-label'),await page.evaluate(()=>t('history.clearAction')));
  assert.match(await trigger.getAttribute('class'),/action-destructive/);
  let requests=0,release,fail=true;
  const gate = new Promise(resolve=>{release=resolve;});
  await page.route('**/api/history/clear',async route=>{
    requests++;
    if (fail) return route.fulfill({status:500,json:{ok:false,code:'fixture_failure',error:'fixture history failure'}});
    await gate;
    return route.continue();
  });
  await trigger.click();
  assert.equal(await page.locator('#confirm-ok').textContent(),await page.evaluate(()=>t('history.clearAction')));
  assert.match(await page.locator('#confirm-ok').getAttribute('class'),/action-destructive/);
  assert.doesNotMatch(await page.locator('#confirm-ok').getAttribute('class'),/next-button/);
  await page.locator('#confirm-cancel').click();
  await page.locator('#confirm-popover').waitFor({state:'hidden'});
  assert.equal(requests,0,'Cancel never sends the mutation');
  await trigger.click();
  await saveEvidence(page,'clear-history-'+engine.name());
  const failure = page.waitForResponse(response => new URL(response.url()).pathname === '/api/history/clear');
  await page.locator('#confirm-ok').click();
  assert.equal((await failure).status(),500);
  await page.waitForFunction(()=>!document.getElementById('confirm-ok').hasAttribute('aria-busy'));
  assert.equal(requests,1);
  assert.equal((await host.api('/api/state')).history.length,1,'a failed clear does not silently remove history');
  assert.equal(await page.locator('#app-toast').textContent(),'fixture history failure','the actionable failure retains its toast');
  assert.deepEqual(identity(await host.api('/api/state')),identity(before));
  assert.equal(await page.locator('#confirm-ok').textContent(),await page.evaluate(()=>t('history.clearAction')),'failure restores the same explicit action');
  fail=false;
  await page.locator('#confirm-ok').click();
  await page.waitForFunction(()=>document.getElementById('confirm-ok').getAttribute('aria-busy')==='true');
  assert.equal(await page.locator('#confirm-ok').textContent(),await page.evaluate(()=>t('history.clearing')));
  assert.equal(await page.locator('#confirm-ok').isDisabled(),true);
  // Even a synthetic duplicate cannot bypass the async guard; the first
  // activation above was a real user click on the visible confirmation.
  await page.locator('#confirm-ok').dispatchEvent('click');
  assert.equal(requests,2);
  release();
  await page.waitForFunction(()=>state.data.history.length===0&&!document.getElementById('confirm-ok').hasAttribute('aria-busy'));
  assert.equal(requests,2,'one failed attempt and exactly one successful mutation');
  assert.deepEqual(identity(await host.api('/api/state')),identity(before),'clearing history preserves current and waiting songs');
  await page.unroute('**/api/history/clear');
});

// A queue change writes the backup. The native snapshot never reports an
// automatic restore, so the page is told of one.
async function restoredBackup(page, host) {
  await host.api('/api/session-users/add',{name:'B'});
  await page.waitForFunction(()=>state.data.backup?.available&&state.data.session_users.length===2);
  await page.evaluate(()=>{
    const paint=renderBackupBanner;
    renderBackupBanner=(backup,previous,current,queue)=>paint(backup,previous,current,queue,true);
    render();
  });
}
// The time left is long here, so that a slow runner cannot end the banner between two steps.
async function askToClearBackup(page) {
  await page.evaluate(()=>{state.backupBannerDismissed=false;startBackupBannerTimer();state.backupBannerDeadline=Date.now()+600000;showBackupBanner();});
  await settled(page);
  await page.locator('#backup-action-button').click();
  await page.locator('#confirm-popover').waitFor({state:'visible'});
  await page.mouse.move(2,2);
}
for (const [engine,platform] of [[chromium,'desktop'],[webkit,'desktop'],[chromium,'android'],[webkit,'ios']]) test(`${engine.name()} ${platform} clear backup asks before it deletes the backup and the list`, {skip,timeout:120000}, async t => {
  const {page,host} = await open(t,engine,platform,{history:true});
  await restoredBackup(page,host);
  let requests=0,release,fail=true;
  const gate=new Promise(resolve=>{release=resolve;});
  await page.route('**/api/backup/discard',async route=>{
    requests++;
    if (fail) return route.fulfill({status:500,json:{ok:false,code:'fixture_failure',error:'fixture backup failure'}});
    await gate;
    return route.continue();
  });
  const popover=page.locator('#confirm-popover'),ok=page.locator('#confirm-ok');
  const songs=async()=>{const {current_item,playlist,backup}=await host.api('/api/state');return [current_item?.id,playlist.map(item=>item.id),backup.available];};
  const banner=()=>page.evaluate(()=>({paused:state.backupBannerPaused,dismissed:state.backupBannerDismissed}));
  const goesOn=()=>page.waitForFunction(()=>!state.backupBannerPaused&&!state.backupBannerDismissed&&state.backupBannerCountdownTimer);

  await askToClearBackup(page);
  assert.equal(requests,0,'one press deletes nothing');
  assert.deepEqual(await banner(),{paused:true,dismissed:false},'the countdown waits, also after the pointer left the banner');
  assert.match(await ok.getAttribute('class'),/action-destructive/);
  await settled(page);
  const above=await page.locator('#backup-banner').boundingBox(),question=await popover.boundingBox();
  assert.ok(question.y>=above.y+above.height&&question.y+question.height<=page.viewportSize().height,'the banner does not cover the question: '+JSON.stringify({above,question}));
  for (const language of ['en','ja','zh']) {
    await page.evaluate(language=>setLanguage(language),language);
    assert.equal(await page.locator('#confirm-text').textContent(),await page.evaluate(()=>t('backup.clearRestoredConfirm')),language+': the current song and the list are named');
  }
  const [shown,expected]=await page.evaluate(()=>{
    renderBackupBanner({available:true,playlist_count:2},null,false,0);renderConfirmPopover();
    const shown=elements.confirmText.textContent;render();
    return [shown,t('backup.clearConfirm',{count:2})];
  });
  assert.equal(shown,expected,'without songs in the list only the backup is named');
  await page.locator('#confirm-cancel').click();await popover.waitFor({state:'hidden'});
  await goesOn();
  assert.equal(await page.evaluate(()=>document.activeElement.id),'backup-action-button','Cancel returns the focus');
  await askToClearBackup(page);
  await page.keyboard.press('Escape');await popover.waitFor({state:'hidden'});
  await goesOn();
  assert.equal(await page.evaluate(()=>document.activeElement.id),'backup-action-button','Escape returns the focus');
  assert.equal(requests,0,'Cancel and Escape send nothing');
  assert.deepEqual(await songs(),['A0',['A1'],true],'the backup and the queue are still there');

  await askToClearBackup(page);
  await ok.click();
  await page.waitForFunction(()=>document.getElementById('app-toast').textContent==='fixture backup failure'&&!document.getElementById('confirm-ok').hasAttribute('aria-busy'));
  assert.equal(await popover.isVisible(),true,'a failure keeps the question');
  assert.deepEqual(await banner(),{paused:true,dismissed:false});
  assert.deepEqual(await songs(),['A0',['A1'],true]);
  fail=false;
  await ok.click();
  await page.waitForFunction(()=>document.getElementById('confirm-ok').getAttribute('aria-busy')==='true');
  assert.equal(await ok.isDisabled(),true);
  await ok.dispatchEvent('click');
  release();
  await popover.waitFor({state:'hidden'});await page.locator('#backup-banner').waitFor({state:'hidden'});
  assert.equal(requests,2,'one failed attempt and exactly one deletion');
  assert.deepEqual(await songs(),[undefined,[],false]);
});

test('the question about a backup closes when the backup is gone', {skip,timeout:90000}, async t => {
  const {page,host} = await open(t,chromium,'desktop',{history:true});
  await restoredBackup(page,host);
  await askToClearBackup(page);
  await host.api('/api/playlist/clear',{});
  await page.waitForFunction(()=>!state.data.backup.available&&state.confirmIntent===null);
  await page.locator('#confirm-popover').waitFor({state:'hidden'});
  await page.locator('#backup-banner').waitFor({state:'hidden'});
  assert.equal((await host.api('/api/state')).current_item.id,'A0','only the list and its backup were cleared');
});

for (const engine of [chromium,webkit]) test(engine.name()+' Remote uses the shared primary pairing and bounded help/scope controls', {skip,timeout:90000}, async t => {
  const {page} = await open(t,engine,'android',{remote:true});
  await page.locator('#gatcha-pool-config-toggle').click();
  await page.waitForFunction(()=>{const n=document.querySelector('[data-gatcha-scope-tabs]');return n&&!n.hidden&&!n.querySelector('button').disabled;});
  const samples=[];
  for (const theme of ['light','dark','blue']) {
    await page.evaluate(theme=>applyTheme(theme),theme); await settled(page);
    const primary=await readControl(page,'#gatcha-pool-config-sheet-save');
    if (theme === 'light') assert.ok(rgb(primary.color).every(value => value >= 245), 'Remote shares the light primary foreground');
    assertPrimaryPair(primary, theme, 'Remote primary pairing');
    const bounds=await page.locator('#gatcha-pool-config-sheet .binding-sheet-panel').evaluate(n=>{
      const head=n.querySelector('.binding-sheet-head').getBoundingClientRect(),tabs=n.querySelector('[data-gatcha-scope-tabs]').getBoundingClientRect();
      return {gap:tabs.top-head.bottom,overflow:n.scrollWidth-n.clientWidth,cursor:getComputedStyle(n.querySelector('[data-scope-view="tag"]')).cursor};
    });
    assert.equal(bounds.gap,12,'Remote sheet uses the same single header/content gap');
    assert.equal(bounds.cursor,'pointer');assert.ok(bounds.overflow<=1);
    await page.locator('[data-scope-view="tag"]').click();
    assert.equal(await page.locator('[data-scope-view="tag"]').getAttribute('aria-selected'),'true');
    const tag = page.locator('[data-scope-view="tag"]');
    await tag.press('Space');
    const keyboardFocus = await tag.evaluate(n=>({outline:getComputedStyle(n).outlineWidth,shadow:getComputedStyle(n).boxShadow}));
    assert.equal(keyboardFocus.outline,'1px','Remote keyboard activation retains the shared fine indicator');
    assert.doesNotMatch(keyboardFocus.shadow,/0px 0px 0px 3px/,'buttons use just the fine outline');
    await tag.click();
    const pointerFocus = await tag.evaluate(n=>({outline:getComputedStyle(n).outlineStyle,shadow:getComputedStyle(n).boxShadow}));
    assert.deepEqual(pointerFocus,{outline:'none',shadow:'none'},'returning to pointer input clears both keyboard focus paints');
    samples.push({theme,primary,contrast:contrast(primary.color,primary.background),bounds});
    await saveEvidence(page,'remote-gacha-'+engine.name()+'-'+theme,samples);
  }
  await page.locator('#gatcha-pool-config-sheet-close').click();
  await page.locator('#gatcha-pool-config-sheet').waitFor({state:'hidden'});
  await page.locator('#remote-menu-toggle').click();
  // The casting help is there once the Host has told this phone about the room.
  await page.locator('#ktv-menu-toggle').click();
  await page.evaluate(()=>{document.getElementById('ktv-menu-help').hidden=false;});
  const help=page.locator('[aria-describedby="ktv-menu-guidance"]');
  const geometry=await help.evaluate(n=>{const r=n.getBoundingClientRect(),p=n.closest('.ktv-menu-device').getBoundingClientRect();return {width:r.width,height:r.height,margin:getComputedStyle(n).margin,contained:r.left>=p.left&&r.right<=p.right};});
  assert.deepEqual(geometry,{width:44,height:44,margin:'0px',contained:true});
  await help.click();assert.equal(await help.getAttribute('aria-expanded'),'true');
  await help.click();assert.equal(await help.getAttribute('aria-expanded'),'false');
});

// The pipeline layout has an explicit capability/decoder fixture. This proves
// shipped component geometry and hit ownership; it is not an L1 decoder test.
for (const engine of [chromium,webkit]) test(engine.name()+' pipeline tool inherits compact geometry without a full-row hit area', {timeout:60000}, async t => {
  const browser=await engine.launch();t.after(()=>browser.close());
  const strings=JSON.parse(readFileSync(path.join(root,'static/i18n.json'),'utf8')).languages;
  const samples=[];
  for (const platform of ['desktop','android','ios']) {
    const context=await browser.newContext({viewport:platform==='desktop'?{width:700,height:600}:{width:360,height:740},hasTouch:platform!=='desktop'});
    t.after(()=>context.close());
    const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.route('http://ui-controls.test/**',route=>new URL(route.request().url()).pathname==='/accent-palette.css'
      ?route.fulfill({path:path.join(root,'static/accent-palette.css'),contentType:'text/css'}):route.abort());
    await page.setContent('<html data-ui-client="host" data-host-platform="'+platform+'" data-host-layout="'+(platform==='desktop'?'landscape':'portrait')+'"><head><base href="http://ui-controls.test/"></head><body><main class="settings-workspace-body" style="width:calc(100% - 28px);max-width:480px;margin:14px"><section class="settings-section-card"><div data-media-output="settings"></div><div class="cast-pipeline-row" id="cast-pipeline-row"><span class="cast-pipeline-label">Casting</span></div></section></main></body></html>');
    for(const file of ['styles.css','host-layout.css','ui-surfaces.css','cast-ui.css','media-output.css']) await page.addStyleTag({path:path.join(root,'static',file)});
    await page.addScriptTag({path:path.join(root,'static/media-output.js')});
    await page.evaluate(()=>{window.BilikaraNativeOutput={decoderKind:()=> 'mse'};window.pipelineRequests=0;});
    for(const language of ['zh','en','ja']) for(const theme of ['light','dark','blue']) {
      await page.evaluate(({language,theme,strings})=>{
        document.documentElement.dataset.theme=theme;document.documentElement.lang=language;
        window.pipelineStrings=strings;
        BilikaraMediaOutput.sync({media_output:{target:'local',available:true,can_manage:true,authorized:false,status:'local',busy:false}},
          {host:true,t:key=>pipelineStrings[key]||key,request:async()=>{pipelineRequests++;}});
      },{language,theme,strings:strings[language]});
      await settled(page);
      const button=page.locator('.media-output-pipeline-test');
      assert.equal(await button.isVisible(),true,'admitted fixture exposes the actual component tool');
      const style=await readControl(page,'.media-output-pipeline-test');
      const geometry=await button.evaluate(n=>{
        const b=n.getBoundingClientRect(),p=n.parentElement.getBoundingClientRect();
        const outside=document.elementFromPoint(p.left+2,b.top+b.height/2);
        return {containerWidth:p.width,overflow:n.scrollWidth-n.clientWidth,inside:b.left>=p.left-.5&&b.right<=p.right+.5,
          outsideIsButton:n===outside||n.contains(outside),radius:getComputedStyle(n).borderRadius};
      });
      assert.equal(style.height,32,'shared compact-tool visible height');
      if(platform!=='desktop')assert.equal(await button.evaluate(n=>getComputedStyle(n,'::after').height),'44px','shared compact-tool touch target');
      assert.equal(style.fontSize,'12px');assert.equal(style.fontWeight,'700');
      assert.equal(geometry.radius,'999px');
      assert.ok(style.width<geometry.containerWidth-20,'pipeline tool does not fill the available row');
      assert.equal(geometry.outsideIsButton,false,'blank row space is not a button hit target');
      assert.ok(geometry.inside&&geometry.overflow<=1,'localized label fits its bounded control');
      assert.ok(contrast(style.color,style.background)>=4.5);
      assert.equal(await page.evaluate(()=>pipelineRequests),0,'layout checks perform no output mutation');
      samples.push({platform,language,theme,style,geometry});
      if(language==='en')await saveEvidence(page,'pipeline-'+engine.name()+'-'+platform+'-'+theme,samples);
    }
    assert.deepEqual(errors,[]);await page.close();
  }
});

for (const engine of [chromium,webkit]) test(`${engine.name()} scanner header help keeps first-line alignment and its own real target`, {skip,timeout:180000}, async t=>{
  for(const platform of ['desktop','android','ios']){
    const {page}=await open(t,engine,platform);
    await revealOwner(page,platform,'#cast-open');
    await page.locator('#cast-open').click();
    await page.locator('#cast-modal').waitFor({state:'visible'});
    for(const width of platform==='desktop'?[700]:[320,360,393])for(const language of ['zh','en','ja'])for(const theme of ['light','dark']){
      await page.setViewportSize({width,height:844});
      await page.evaluate(({language,theme})=>{setLanguage(language);applyTheme(theme);},{language,theme});
      await page.evaluate(async()=>{
        await document.fonts.ready;
        const root=document.getElementById('cast-modal');
        await Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity&&root.contains(a.effect?.target)&&a.effect.target.checkVisibility?.({contentVisibilityAuto:true})!==false).map(a=>a.finished));
        await new Promise(requestAnimationFrame);
      });
      const geometry=await page.locator('#cast-modal').evaluate(modal=>{
        const title=modal.querySelector('#cast-dialog-title'),help=modal.querySelector('#cast-dialog-help'),card=modal.querySelector('.cast-card');
        const tr=title.getBoundingClientRect(),hr=help.getBoundingClientRect(),cr=card.getBoundingClientRect(),close=modal.querySelector('#cast-close').getBoundingClientRect();
        const ts=getComputedStyle(title),cs=getComputedStyle(card);
        const firstLineCenter=tr.top+parseFloat(ts.paddingTop)+parseFloat(ts.lineHeight)/2;
        return {hr, close, oneLine:tr.height<=parseFloat(ts.lineHeight)+1,
          headerFit:hr.right<=close.left+.5 && close.right<=cr.right,
          title:title.textContent,titleInset:tr.top-cr.top-parseFloat(cs.borderTopWidth),
          centerDelta:hr.top+hr.height/2-firstLineCenter,button:{width:hr.width,height:hr.height,margin:getComputedStyle(help).margin},
          contained:hr.left>=cr.left&&hr.right<=cr.right&&hr.top>=cr.top&&hr.bottom<=cr.bottom,
          separate:hr.right<=close.left||hr.bottom<=close.top||close.bottom<=hr.top,
          headerGap:modal.querySelector('.cast-body').getBoundingClientRect().top-modal.querySelector('.selection-modal-head').getBoundingClientRect().bottom,
          // Circle corners are intentionally outside its rounded hit shape;
          // these interior cardinal points exercise the actual named control.
          hitOwners:[[hr.left+hr.width/2,hr.top+2],[hr.right-2,hr.top+hr.height/2],[hr.left+2,hr.top+hr.height/2],[hr.left+hr.width/2,hr.bottom-2]].map(([x,y])=>document.elementFromPoint(x,y)?.closest('button')?.id||null)};
      });
      assert.ok(Math.abs(geometry.centerDelta)<.5,'help aligns with the first title line, not a wrapped-title block: '+JSON.stringify({platform,language,width,geometry}));
      assert.equal(geometry.titleInset,20,'alignment preserves the shared title inset');
      assert.deepEqual(geometry.button,{width:platform==='desktop'?32:44,height:platform==='desktop'?32:44,margin:'0px'});
      assert.ok(geometry.oneLine,'the title fits beside its help and Close in every language');
      assert.ok(geometry.headerFit&&geometry.contained&&geometry.separate&&geometry.headerGap>=12,JSON.stringify(geometry));
      assert.deepEqual(geometry.hitOwners,Array(4).fill('cast-dialog-help'),'help has no separate overlay or neighboring action owner');
      await saveEvidence(page,`scanner-${engine.name()}-${platform}-${width}-${language}-${theme}`,geometry);
    }
    await page.locator('#cast-dialog-title').click();
    assert.equal(await page.locator('#cast-dialog-help').getAttribute('aria-expanded'),'false','the title itself is not a help trigger');
    if(platform==='desktop'){
      await page.locator('#cast-dialog-title').hover();
      await page.waitForTimeout(240); // exceeds the real hover delay; no readiness uses a timer
      assert.equal(await page.locator('#cast-dialog-help').getAttribute('aria-expanded'),'false');
    }
    await page.locator('#cast-dialog-help').click();
    assert.equal(await page.locator('#cast-dialog-help').getAttribute('aria-expanded'),'true');
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#cast-modal').isVisible(),true,'dismiss help without closing the acquisition');
    await page.locator('#cast-close').focus();await page.keyboard.press('Shift+Tab');
    assert.equal(await page.evaluate(()=>document.activeElement.id),'cast-dialog-help');
    assert.equal(await page.locator('#cast-dialog-help').evaluate(n=>n.matches(':focus-visible')),true);
    await page.locator('#cast-close').click();await page.locator('#cast-modal').waitFor({state:'hidden'});
  }
});

for (const engine of [chromium, webkit]) {
  test(engine.name() + ' Remote duplicate confirmation stays reachable and repeats only the original selection', {skip, timeout:120000}, async t => {
    const {page} = await open(t, engine, 'ios', {remote:true});
    const dialog = page.locator('#duplicate-request-dialog');
    await page.evaluate(() => {
      window.requests = [];
      submitAddRequest = async (url, position, options) => {
        window.requests.push([url, position, options]);
        if (!options.allowRepeat) throw Object.assign(new Error('duplicate'), {
          code:'duplicate_session_request',
          payload:{active_item:{display_title:'long-title-'.repeat(12)}, session_entry:{request_count:2}},
        });
        return {accepted:true};
      };
    });
    for (const [width, height, language, action] of [[320,540,'en','escape'], [360,740,'zh','outside'],
      [375,667,'ja','close'], [393,844,'zh','cancel'], [430,900,'en','confirm'], [740,320,'ja','confirm']]) {
      await page.setViewportSize({width,height});
      await page.evaluate(lang => {
        setLanguage(lang);
        document.querySelector('#remote-menu-toggle').focus();
        window.pendingRequest = submitAddRequestWithDuplicateConfirm('choice', 'next', 'A',
          {selectedVideoPage:2, selectedAudioPages:[3]});
      }, language);
      await dialog.waitFor({state:'visible'});
      await settled(page);
      const geometry = await dialog.evaluate(node => {
        const box = node.getBoundingClientRect(), style = getComputedStyle(node);
        return {inside:box.top >= 0 && box.bottom <= innerHeight + 1 && box.x >= 0 && box.right <= innerWidth + 1,
          centered:Math.abs(box.top - parseFloat(style.top) - (innerHeight - box.bottom - parseFloat(style.bottom))) < 2,
          fits:node.scrollWidth <= node.clientWidth + 1, focused:node.contains(document.activeElement)};
      });
      assert.deepEqual(geometry, {inside:true,centered:true,fits:true,focused:true}, JSON.stringify({width,height,geometry}));
      assert.match(await dialog.innerText(), /long-title-/);
      if (action === 'escape') await page.keyboard.press('Escape');
      else if (action === 'outside') await page.touchscreen.tap(2, 2);
      else if (action === 'close') await dialog.locator('.binding-sheet-close').tap();
      else await dialog.locator('.history-export-actions [value="' + action + '"]').tap();
      await dialog.waitFor({state:'hidden'});
      const result = await page.evaluate(async () => [await window.pendingRequest, window.requests.splice(0), document.activeElement.id]);
      const request = ['choice', 'next', {requesterName:'A', selectedVideoPage:2, selectedAudioPages:[3]}];
      assert.equal(result[2], 'remote-menu-toggle');
      assert.deepEqual(result[1][0], request);
      assert.equal(result[0].cancelled, action !== 'confirm');
      assert.equal(result[1].length, action === 'confirm' ? 2 : 1);
      if (action === 'confirm') assert.deepEqual(result[1][1], ['choice','next',{...request[2], allowRepeat:true}]);
    }
  });

  test(engine.name() + ' narrow desktop delay and pitch wrap only at their own content width', {skip, timeout:120000}, async t => {
    const {page} = await open(t, engine, 'desktop');
    for (const width of [900,720,1140,900]) {
      await page.setViewportSize({width,height:1050});
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      if (await page.isVisible('#stage-controls-toggle') && !await page.isVisible('#av-sync-panel')) await page.click('#stage-controls-toggle');
      await page.locator('#av-sync-panel').waitFor({state:'visible'});
      await settled(page);
      for (const selector of ['#av-sync-panel','#key-shift-panel']) {
        const row = await page.locator(selector).evaluate(panel => {
          const a = panel.querySelector('.av-sync-copy').getBoundingClientRect();
          const b = panel.querySelector('.av-sync-controls').getBoundingClientRect();
          return {required:a.width + parseFloat(getComputedStyle(panel).columnGap) + b.width,
            available:panel.getBoundingClientRect().width, inline:b.top < a.bottom && a.top < b.bottom,
            visible:a.width > 0 && b.width > 0, fits:panel.scrollWidth <= panel.clientWidth + 1};
        });
        const evidence = JSON.stringify({width,selector,row});
        assert.ok(row.visible && row.fits, evidence);
        assert.equal(row.inline, row.required <= row.available, evidence);
        if (width === 900) assert.ok(row.inline, evidence);
        if (width === 720 && selector === '#av-sync-panel') assert.ok(!row.inline, evidence);
      }
      assert.ok(await page.evaluate(() => window.__controlMediaNodes.every(node => node.isConnected)));
    }
  });
}

for (const engine of [chromium,webkit]) test(engine.name() + ' phone access and display menus fit short screens without clipping translated actions', {skip,timeout:90000}, async t => {
  const {page}=await open(t,engine,'ios');
  for (const [width,height,language,inset] of [[320,568,'en',0],[430,780,'zh',28],[740,360,'ja',0]]) {
    await page.setViewportSize({width,height});
    await page.evaluate(({language,inset})=>{
      setLanguage(language);
      for(const side of ['left','right']) document.documentElement.style.setProperty('--ios-safe-'+side,inset+'px');
    },{language,inset});
    for (const [trigger,id] of [['remote-mini-trigger','remote-mini-popover'],['presentation-settings-toggle','presentation-settings-panel']]) {
      await page.locator('#'+trigger).tap();
      await settled(page);
      const box=await page.locator('#'+id).evaluate(panel=>{
        const r=panel.getBoundingClientRect(),qr=panel.querySelector('.remote-access-qr')?.getBoundingClientRect();
        const scroll=[panel,...panel.querySelectorAll('*')].filter(n=>n.clientHeight && n.scrollHeight>n.clientHeight+1 && /auto|scroll/.test(getComputedStyle(n).overflowY));
        return {left:r.left,right:r.right,bottom:r.bottom,overflow:panel.scrollWidth-panel.clientWidth,
          qr:qr && [qr.width,qr.height],scrollers:scroll.length,
          actions:[...panel.querySelectorAll('button')].filter(n=>n.textContent.trim() && n.clientWidth && n.scrollWidth>n.clientWidth+1).map(n=>n.id)};
      });
      const evidence=JSON.stringify({width,id,box});
      assert.ok(box.left>=inset+11 && box.right<=width-inset-11 && box.bottom<=height-11,evidence);
      assert.ok(box.overflow<=1 && box.scrollers<=1,evidence);
      assert.deepEqual(box.actions,[],evidence);
      if(id==='remote-mini-popover'){
        // The code gives up to 32px to the texts beside it (syncRemoteAccessRows); the
        // next test measures how much.
        assert.ok(box.qr[0]===box.qr[1]&&box.qr[0]>=128&&box.qr[0]<=160,evidence);
        if(height<=568) assert.equal(box.scrollers,1,evidence);
      }
      await page.keyboard.press('Escape');
      await settled(page);
    }
  }
});

for (const [engine,platform] of [[chromium,'desktop'],[chromium,'android'],[webkit,'ios']]) {
  test(platform + ' full phone access shares label and control tracks without shrinking help', {skip,timeout:90000}, async t => {
    const {page}=await open(t,engine,platform);
    const touch=platform!=='desktop';
    const target=touch?44:32;
    const help=page.locator('.internet-remote-public-info button');
    await page.click('#remote-mini-trigger');
    if (!await page.isVisible('#internet-remote-password')) await page.click('#internet-remote-disclosure');
    for(const width of touch?[320,360,375,390,430]:[700,1280]){
      await page.setViewportSize({width,height:850});
      for(const language of ['zh','en','ja']){
        await page.evaluate(lang=>setLanguage(lang),language);
        await settled(page);
        const result=await page.evaluate(()=>{
          const box=selector=>document.querySelector(selector).getBoundingClientRect();
          const center=rect=>rect.y+rect.height/2;
          const heading=box('#internet-remote-public-row'), action=box('#internet-remote-restart');
          const password=box('#internet-remote-password'),duration=box('#internet-remote-duration');
          const a=box('[for="internet-remote-password"]'), b=box('[for="internet-remote-duration"]');
          const hint=box('#app-remote-hint'),icon=box('#app-remote-hint svg'),qr=box('#remote-mini-popover .remote-access-qr');
          const card=document.querySelector('#remote-mini-popover .remote-access-card'),panel=card.getBoundingClientRect();
          const local=box('#remote-mini-popover .remote-access-entry--local'),line=box('#remote-mini-popover .remote-access-entry--public').top;
          const content=document.querySelector('#internet-remote-local-content'),below=name=>content.classList.contains(name);
          const pictures=[...card.querySelectorAll('.remote-access-heading .presentation-device-icon')].map(node=>node.getBoundingClientRect());
          const titles=['#internet-remote-summary','#internet-remote-disclosure .remote-access-title'].map(selector=>{
            const r=box(selector),style=getComputedStyle(document.querySelector(selector));return {left:r.left,center:center(r),font:style.fontSize+' '+style.fontWeight};});
          const actions=[...document.querySelectorAll('#internet-remote-local-content .internet-remote-primary-actions button')].map(node=>node.getBoundingClientRect());
          const wide=rects=>Math.max(...rects.map(r=>r.right))-Math.min(...rects.map(r=>r.left)),room=content.getBoundingClientRect().width-14;
          const hintParts=[...document.querySelectorAll('#app-remote-hint > *')].map(node=>node.getBoundingClientRect());
          const targets=[...card.querySelectorAll('button')].filter(node=>node.getClientRects().length&&!node.disabled).map(node=>{
            const r=node.getBoundingClientRect(),extra=getComputedStyle(node,'::after');
            const more=extra.content!=='none'&&extra.position==='absolute'?Math.max(0,(parseFloat(extra.height)-r.height)/2):0;
            return {name:node.id||node.getAttribute('aria-describedby'),left:r.left,right:r.right,top:r.top-more,bottom:r.bottom+more};
          });
          const clash=targets.flatMap((x,i)=>targets.slice(i+1).filter(y=>Math.min(x.right,y.right)-Math.max(x.left,y.left)>.5
            &&Math.min(x.bottom,y.bottom)-Math.max(x.top,y.top)>.5).map(y=>[x.name,y.name]));
          return {axes:[center(a)-center(b),a.left-password.left,b.left-duration.left,password.top-duration.top,password.bottom-duration.bottom,
            box('#internet-remote-regenerate').y-password.y,center(icon)-center(box('#app-remote-hint .contextual-info-glyph'))],
            pictures:pictures.map(r=>[r.width,r.height]),titles:titles.map((title,i)=>[title.left-pictures[i].right,title.center-center(pictures[i])]),fonts:titles.map(title=>title.font),
            inset:[pictures[0].left-panel.left-card.clientLeft,pictures[0].top-panel.top-card.clientTop,pictures[1].top-line-1,
              panel.bottom-card.clientTop-action.bottom,password.left-panel.left-card.clientLeft],
            below:[qr.top-pictures[0].bottom,a.top+2-pictures[1].bottom],column:box('.remote-access-copy-title').top-qr.top,
            room,qr:[qr.width,qr.height],actions:{below:below('is-actions-below'),wide:wide(actions),oneRow:Math.abs(actions[0].y-actions.at(-1).y),left:actions[0].left-(below('is-actions-below')?qr.left:qr.right+14)},
            hint:{below:below('is-hint-below'),wide:wide(hintParts),left:icon.left-(below('is-hint-below')?qr.left:qr.right+14),lines:hint.height,
              after:hint.y-Math.max(...actions.map(r=>r.bottom)),afterQr:hint.y-qr.bottom,foot:hint.bottom-qr.bottom,rest:local.bottom-hint.bottom},
            gap:password.y-a.bottom,action:action.y-password.bottom,
            hit:[box('.internet-remote-public-info button').width,box('.internet-remote-public-info button').height],clash,
            nameTarget:[box('#app-remote-hint button').width,box('#app-remote-hint button').height],overflow:card.scrollWidth-card.clientWidth};
        });
        const detail=JSON.stringify({language,width,result}),near=(value,wanted)=>assert.ok(Math.abs(value-wanted)<=1,wanted+': '+detail);
        assert.ok(result.axes.every(n=>Math.abs(n)<=1),detail);
        assert.deepEqual(result.hit,[target,target],detail);
        assert.deepEqual(result.nameTarget,[target,target],detail);
        assert.deepEqual(result.clash,[],'every target has its own place: '+detail);
        assert.ok(result.overflow<=1,detail);
        // The title rows of the cast menu and of the Remote's menu.
        assert.deepEqual(result.pictures,[[36,36],[36,36]],detail);
        assert.deepEqual(result.fonts,['16px 700','16px 700'],detail);
        for(const [gap,level] of result.titles){near(gap,12);near(level,0);}
        const inset=touch?14:20;
        for(const value of result.inset) near(value,inset);
        for(const value of result.below) near(value,12);
        near(result.gap,7); near(result.action,12); near(result.column,0);
        // Beside the QR code, which gives up to 32px for it; a row of its own only
        // for what is too long beside the smallest code.
        near(result.actions.oneRow,0); near(result.actions.left,0); near(result.hint.left,0);
        assert.equal(result.actions.below,result.actions.wide>result.room-128+.5,detail);
        assert.equal(result.hint.below,result.actions.below||result.hint.wide>result.room-128+.5,detail);
        assert.equal(result.qr[0],result.qr[1],detail);
        const column=result.actions.below?Infinity:Math.max(result.actions.wide,result.hint.below?0:result.hint.wide);
        near(result.qr[0],Math.min(160,Math.max(128,result.room-column)));
        if(language==='zh'&&width>=360) assert.equal(result.hint.below,false,'nothing stands below the code: '+detail);
        // Only the long name at 320px is wider than the whole menu.
        assert.equal(result.hint.lines,width===320&&language==='en'?32:18,'the line for the App keeps to one line: '+detail);
        assert.ok(result.hint.after>=6,detail);
        if(result.hint.below) assert.ok(result.hint.afterQr>=13,detail);
        else assert.ok(result.hint.foot>=-1&&result.hint.foot<=20,detail);
        near(result.hint.rest,inset+1);
      }
    }
    await page.fill('#internet-remote-password','123456');
    for(const selector of ['#internet-remote-regenerate','#internet-remote-duration']){
      await page.keyboard.press('Tab');
      assert.ok(await page.locator(selector).evaluate(el=>el===document.activeElement && el.matches(':focus-visible')));
    }
    // The section's help also explains the lifetime, and the field names it.
    assert.equal(await page.locator('#internet-remote-duration').getAttribute('aria-describedby'),await help.getAttribute('aria-describedby'));
    await help.focus();
    await page.keyboard.press('Enter');
    assert.equal(await help.getAttribute('aria-expanded'),'true');
    assert.deepEqual(await page.locator('#internet-remote-public-description strong').allTextContents(),['用途：','接続：','有効時間：']);
    await page.keyboard.press('Escape');
    assert.equal(await help.getAttribute('aria-expanded'),'false');
    if(touch){
      await help.tap();
      assert.equal(await help.getAttribute('aria-expanded'),'true');
      await page.tap('#internet-remote-duration',{position:{x:20,y:2}});
      assert.ok(await page.locator('#internet-remote-duration').evaluate(el=>el===document.activeElement));
    }
  });
}

for (const [engine,platform] of [[chromium,'android'],[webkit,'ios'],[chromium,'remote'],[webkit,'remote']]) {
  test(engine.name()+' '+platform+' routes keyboard focus between playback, search and inline actions', {skip,timeout:45000}, async t=>{
    const remote=platform==='remote';
    const {page}=await open(t,engine,platform,{remote,history:true});
    const indicator=async (locator,expected=true)=>{
      const paint=await locator.evaluate(n=>{
        const s=getComputedStyle(n);
        return {line:[s.outlineStyle,s.outlineWidth,s.outlineOffset],shadow:s.boxShadow,
          focused:n===document.activeElement||n.contains(document.activeElement)};
      });
      if(expected){
        assert.equal(paint.focused,true);
        assert.deepEqual(paint.line,['solid','1px','-1px']);
        if(await locator.evaluate(n=>n.classList.contains('search-input-wrap'))){
          assert.match(paint.shadow,/0px 0px 0px 3px/);
          assert.doesNotMatch(paint.shadow,/inset/);
        }else assert.doesNotMatch(paint.shadow,/0px 0px 0px 3px/);
      }else{
        assert.equal(paint.line[0],'none');
        assert.equal(paint.shadow,'none');
      }
    };
    const slider=page.locator(remote?'#remote-volume-slider':'#volume-slider');
    // Phones start with the volume buttons; this case follows the range indicator.
    await page.evaluate(()=>{document.querySelector('.volume-control').dataset.volumeDisplay='slider';});
    if(remote){
      await page.locator('#playback-dock').tap();
      await page.locator('#playback-sheet.is-open:not([inert]) #remote-volume-slider').waitFor({state:'visible'});
      await page.waitForFunction(()=>state.playbackSheetOpen&&!playbackSheetGesture?.active);
    }
    await page.keyboard.press('Tab');
    await slider.focus();
    await settled(page);
    await indicator(slider);
    await slider.tap();
    await settled(page);
    await indicator(slider,false);
    await page.keyboard.press('Tab');
    await page.keyboard.press('Shift+Tab');
    await settled(page);
    await indicator(slider);
    if(remote){
      await page.keyboard.press('Escape');
      await page.locator('#playback-sheet').waitFor({state:'hidden'});
      await indicator(page.locator('#playback-dock'));
    }else{
      await page.locator('[data-android-page="request"]').tap();
    }
    await page.locator(remote?'#remote-request-search-tab':'[data-request-view="search"]').tap();
    const input=page.locator('#shared-search-query'),shell=page.locator('#shared-search-form .search-input-wrap');
    await input.fill('sample');
    await settled(page);
    await indicator(shell);
    await indicator(input,false);
    await page.keyboard.press('Tab');
    await settled(page);
    await indicator(shell,false);
    await indicator(shell.locator('.search-clear-button'));
    await page.keyboard.press('Enter');
    await settled(page);
    assert.equal(await input.inputValue(),'');
    await indicator(shell);
    await page.keyboard.press('Tab');
    await settled(page);
    await indicator(page.locator('#shared-search-button'));
    if(engine===chromium){
      await page.emulateMedia({forcedColors:'active'});
      const action=await readControl(page,'#shared-search-button');
      assert.ok(action.focusVisible&&action.outline==='solid'&&action.outlineWidth===1);
      assert.notEqual(action.outlineColor,action.background);
    }
  });
}
