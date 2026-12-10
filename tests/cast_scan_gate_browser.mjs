import {openHostDeviceTools} from './browser/host_tool_navigation.mjs';
// Driven by the Rust test host_find_devices_lists_unpaired_dpsplayer_for_scan_authorization:
// a real native Host serving the production pages, real Rust discovery, and a
// loopback receiver that refuses its description like an unpaired DpsPlayer.
// From Tools > add device > "Find devices" to the rendered Manage row.
import assert from 'node:assert/strict';
import {chromium} from 'playwright';

const bootstrap=process.env.BILIKARA_TEST_CAST_SCAN_BOOTSTRAP, address=process.env.BILIKARA_TEST_CAST_SCAN_ADDRESS;
assert.ok(bootstrap&&address);
const browser=await chromium.launch({headless:true});
try{
  const page=await browser.newPage({viewport:{width:1280,height:800}});
  // Every cast, assistance and Pure K call, by method and path.
  const errors=[], requests=[];
  page.on('pageerror',error=>errors.push(error.message));
  page.on('request',request=>{const name=new URL(request.url()).pathname;if(/^\/api\/(cast|ktv|purek)\//.test(name))requests.push(`${request.method()} ${name}`);});
  const describe=async()=>JSON.stringify({url:page.url(),errors,keys:await page.evaluate(()=>typeof state==='undefined'?null:Object.keys(state.data||{})).catch(error=>String(error))});
  await page.goto(bootstrap);
  // A Host that has never cast projects no `cast` yet; the first scan adds it.
  await page.waitForFunction(()=>typeof state!=='undefined'&&state.data?.purek,null,{timeout:30000})
    .catch(async error=>{throw new Error('Host page never received its purek snapshot: '+await describe(),{cause:error});});
  assert.equal(await page.evaluate(()=>state.data.cast),undefined);

  await openHostDeviceTools(page);
  await page.locator('#purek-open').click();
  await page.locator('#purek-modal:not(.hidden)').waitFor({timeout:10000});
  assert.equal(await page.locator('[data-cast-gated]').count(),0);
  await page.locator('#cast-discover').click();

  const row=page.locator('[data-cast-gated]');
  await row.waitFor({state:'visible',timeout:15000})
    .catch(async error=>{throw new Error('no scan-authorization row: '+JSON.stringify(await page.evaluate(()=>state.data.cast))+await describe(),{cause:error});});
  // The authoritative scan end (4 s fixture window) must keep the row.
  await page.waitForFunction(()=>state.data.cast&&state.data.cast.phase!=='discovering'&&!state.data.cast.busy,null,{timeout:20000})
    .catch(async error=>{throw new Error('scan did not finish: '+await describe(),{cause:error});});
  await page.waitForTimeout(300);
  assert.equal(await row.count(),1);
  assert.ok(await row.isVisible());
  const cast=await page.evaluate(()=>state.data.cast);
  assert.deepEqual(cast.renderers,[]);
  assert.equal(cast.authorization_required.length,1);
  assert.equal(cast.authorization_required[0].address,address);
  assert.equal(cast.authorization_required[0].reason,'authorization_required');
  assert.equal(cast.error_code??null,null);

  const rendered=await page.evaluate(()=>{
    const row=document.querySelector('[data-cast-gated]'),scan=row.querySelector('[data-cast-gated-scan]');
    return {title:row.querySelector('h4').textContent,expectedTitle:t('cast.gated.title'),address:row.querySelector('.cast-gated-address').textContent,
      scan:scan.textContent,expectedScan:t('cast.gated.scan'),disabled:scan.disabled,height:scan.getBoundingClientRect().height,
      empty:document.getElementById('cast-empty').hidden,inDevices:row.parentElement.id};
  });
  assert.equal(rendered.address,address);
  assert.ok(rendered.expectedTitle&&rendered.title===rendered.expectedTitle,JSON.stringify(rendered));
  assert.ok(rendered.expectedScan&&rendered.scan===rendered.expectedScan,JSON.stringify(rendered));
  assert.equal(rendered.disabled,false);
  assert.equal(rendered.height,44);
  assert.equal(rendered.empty,true);
  assert.equal(rendered.inDevices,'cast-devices');
  // Listing never pairs: one discovery; opening Manage only reads assistance state.
  assert.equal(requests.filter(value=>value==='POST /api/cast/discover').length,1,JSON.stringify(requests));
  assert.deepEqual(requests.filter(value=>value!=='POST /api/cast/discover'&&!/^GET \/api\/ktv\//.test(value)),[],JSON.stringify(requests));

  // The row's scan action opens the existing acquisition (desktop: the Remote
  // assistance chooser) and sends nothing to the Host or the receiver.
  const before=requests.length;
  await row.locator('[data-cast-gated-scan]').click();
  await page.waitForFunction(()=>{const focused=document.activeElement;
    return Boolean(focused&&(focused.id==='ktv-host-pair'||document.getElementById('ktv-host-devices')?.contains(focused)));},null,{timeout:5000})
    .catch(async error=>{throw new Error('scan action did not open the assistance chooser: '+JSON.stringify(await page.evaluate(()=>document.activeElement?.outerHTML?.slice(0,200)))+await describe(),{cause:error});});
  const hint=await page.evaluate(()=>{const hint=document.querySelector('[data-cast-gated] .cast-gated-hint');return {hidden:hint.hidden,text:hint.textContent,expected:t('cast.gated.hint')};});
  assert.ok(!hint.hidden&&hint.expected&&hint.text===hint.expected,JSON.stringify(hint));
  await page.waitForTimeout(1500);
  assert.deepEqual(requests.slice(before),[],'clicking the row must not call cast, assistance or Pure K APIs');
  assert.equal(await page.evaluate(()=>state.data.cast.authorization_required.length),1);
  assert.deepEqual(errors,[]);
  console.log('cast-scan-gate-ok');
}finally{await browser.close();}
