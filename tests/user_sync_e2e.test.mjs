import assert from 'node:assert/strict';
import { before, test } from 'node:test';
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { isolatedEnvironment } from './native_host_support.mjs';
import { localCertificate } from './local_tls_certificate.mjs';
import { localServer, videoFixture } from './video_service_fixture.mjs';
import { buildNativeHostTests } from './native_runtime_artifacts.mjs';

const fixture = process.env.BILIKARA_TEST_USER_SYNC_WORKER;
let binary;
before(async () => {
  assert.ok(fixture, 'Set BILIKARA_TEST_USER_SYNC_WORKER to the local Worker fixture with its locked dependencies installed');
  binary = process.env.BILIKARA_TEST_USER_SYNC_LIB || await buildNativeHostTests();
}, {timeout: 300000});
test('login expiry pauses sync until a verified replacement', {timeout: 90000}, async t => {
  const home = await mkdtemp(path.join(tmpdir(), 'login-expiry-'));
  t.after(() => rm(home, {recursive:true,force:true}));
  const certs = await localCertificate(path.join(home,'certs'), ['api.bilibili.com','passport.bilibili.com']);
  let scans = 0, checks = 0, confirmations = 0, rejected = false, probe = null, downloads = 0;
  const probes = [];
  const writes = [];
  const worker = await localServer((req, body) => {
    assert.ok(!req.headers.cookie);
    if (req.method === 'POST') {
      writes.push([req.url,body.songs.length]);
      return {data:{ok:true}};
    }
    return {data:{singers:[],songs:[],sources:[],favlists:[]}};
  });
  t.after(() => worker.close());
  const provider = await videoFixture(async (raw, headers) => {
    const u = new URL(raw,'https://api.bilibili.com');
    if (u.pathname.endsWith('/nav')) {
      if (headers.cookie?.includes('SESSDATA=candidate')) {
        await writeFile(path.join(home,'validating'),'');
        for (let i = 0; i < 240 && !existsSync(path.join(home,'resume')); ++i)
          await new Promise(resolve => setTimeout(resolve,20));
        return {code:0,data:{isLogin:true,mid:42}};
      }
      if (headers.cookie?.includes('SESSDATA=expired')) {
        checks++;
        return {code:0,data:{isLogin:false}};
      }
      if (probe !== null) {
        probes.push(probe);
        if (probe === '1') return {fixtureResponse:{status:503,data:{code:-101}}};
        if (probe === '2') return {code:-412,data:{isLogin:false}};
        if (probe === '3') await new Promise(resolve => setTimeout(resolve,5500));
      } else if (rejected) {
        confirmations++;
        await new Promise(resolve => setTimeout(resolve, 500));
        return {code:-101};
      }
      return {code:0,data:{isLogin:true,mid:42,wbi_img:{img_url:'https://i0.hdslb.com/'+ 'a'.repeat(32)+'.png',sub_url:'https://i0.hdslb.com/'+'b'.repeat(32)+'.png'}}};
    }
    if (u.pathname.endsWith('/view')) return {code:0,data:{aid:123,bvid:u.searchParams.get('bvid'),title:'fixture',owner:{mid:42,name:'fixture'},pages:[{page:1,cid:456,duration:90,part:'on vocal'}]}};
    if (u.pathname.endsWith('/generate')) return {code:0,data:{url:'https://account.bilibili.com/scan',qrcode_key:String(++scans)}};
    if (u.pathname.endsWith('/poll')) {
      const key = u.searchParams.get('qrcode_key');
      if (key === '1') return {code:0,data:{code:86101}};
      const uid = key === '2' ? 42 : 77;
      rejected = false;
      const values = ['SESSDATA=fixture'+key,'bili_jct=test','DedeUserID='+uid];
      return {fixtureResponse:{data:{code:0,data:{code:0}},headers:{'Set-Cookie':values.map(v=>v+'; Domain=.bilibili.com; Path=/; Secure')}}};
    }
    if (u.searchParams.has('bad')) {
      const i = Number(u.searchParams.get('bad'));
      if (i < 4) return {fixtureResponse:{status:[401,403,429,503][i],data:{code:-101}}};
      if (i === 4) return {fixtureResponse:{rawBody:Buffer.from('not json')}};
      return {code:i === 5 ? '-101' : -412,data:{isLogin:false}};
    }
    if (u.pathname.endsWith('/folder/info') || (u.pathname.endsWith('/playurl') && u.searchParams.get('cid') === '987')) {
      if (u.pathname.endsWith('/playurl')) downloads++;
      probe = u.searchParams.get('probe');
      rejected = !u.searchParams.has('late');
      return {code:-101};
    }
    return {code:-404};
  }, certs);
  t.after(() => provider.close());
  const env = {...isolatedEnvironment(home), ...provider.environment, NO_PROXY:'127.0.0.1', no_proxy:'127.0.0.1',
    BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:worker.base};
  const {stdout} = await promisify(execFile)(path.resolve(binary),
    ['--ignored','--nocapture','--exact','native_host::user_sync::tests::login_expiry'],{env,cwd:home,timeout:80000,windowsHide:true});
  assert.match(stdout,/1 passed/);
  assert.equal(checks,1);
  assert.deepEqual(probes,['0','1','2','3']);
  assert.equal(downloads,1);
  assert.equal(confirmations,2);
  assert.equal(scans,3);
  assert.deepEqual(writes,[['/v1/users/42/merge',1]]);
});

test('two isolated native Hosts restore one archived batch from local D1', {
  timeout: 120000
}, async t => {
  const require = createRequire(path.resolve(fixture, 'package.json'));
  const {Miniflare} = require('miniflare');
  const ts = require('typescript');
  const {unstable_splitSqlQuery} = require('wrangler');
  const config = JSON.parse(await readFile(path.join(fixture,'wrangler.jsonc')));
  assert.equal(config.d1_databases[0].remote, false);
  const modules = await Promise.all(['index','storage','validation'].map(async name => ({
    path:name, type:'ESModule',
    contents:ts.transpileModule(await readFile(path.join(fixture,'src',name+'.ts'),'utf8'), {
      compilerOptions:{ target:ts.ScriptTarget.ES2022, module:ts.ModuleKind.ESNext }
    }).outputText
  })));
  const mf = new Miniflare({ modules, compatibilityDate:config.compatibility_date,cf:false,
    host:'127.0.0.1', d1Databases:['USER_SYNC_DB'],d1Persist:false,
    ratelimits:Object.fromEntries(config.ratelimits.map(({name,simple})=>[name,{simple}])),
    outboundService:() => {throw Error('outbound request');}
  });
  t.after(()=>mf.dispose());
  const db = await mf.getD1Database('USER_SYNC_DB');
  for (const name of ['0001_user_sync.sql','0002_session_batch_limits.sql']) {
    const sql = await readFile(path.join(fixture,'migrations',name),'utf8');
    await db.batch(unstable_splitSqlQuery(sql).map(q => db.prepare(q)));
  }
  const home = await mkdtemp(path.join(tmpdir(),'user-sync-e2e-'));
  t.after(()=>rm(home,{recursive:true,force:true}));
  const calls=[];
  let retry=false, failedBatch;
  const worker = await localServer(async (req,body)=>{
    assert.ok(!req.headers.cookie && !req.headers.authorization);
    assert.ok(req.url.startsWith('/v1/users/42'));
    calls.push(req.method);
    if (retry && req.method==='POST') {
      assert.ok(existsSync(path.join(home,'retry','archiving')), 'an active draft must survive login without uploading');
      if(!failedBatch){failedBatch=body;return {status:429,headers:{'Retry-After':'3'},data:{error:'rate_limited'}};}
      assert.deepEqual(body,failedBatch);
    } else if (req.method==='POST') {
      assert.ok(existsSync(path.join(home,'ending')),'no uploads before archive');
      assert.deepEqual(['singers','songs','favlists','sources'].map(k=>body[k].length),[1,1,1,1]);
    }
    const response=await mf.dispatchFetch('http://local.test'+req.url,{
      method:req.method, headers:{'Content-Type':'application/json'},
      body:body && JSON.stringify(body)
    });
    return {status:response.status,data:await response.json()};
  });
  t.after(()=>worker.close());
  const provider = await videoFixture(raw=>{
    const u=new URL(raw,'https://api.bilibili.com');
    if (u.pathname.endsWith('/nav')) return {code:0,data:{isLogin:true,mid:42,wbi_img:{img_url:'https://i0.hdslb.com/'+ 'a'.repeat(32)+'.png',sub_url:'https://i0.hdslb.com/'+'b'.repeat(32)+'.png'}}};
    if (u.pathname.endsWith('/acc/info')) return {code:0,data:{mid:3145040,name:'fixture'}};
    if (u.pathname.endsWith('/list-all')) return {code:0,data:{list:[{id:7654321,title:'karaoke fixture',attr:0,media_count:1}]}};
    if (u.pathname.endsWith('/resource/list')) return {code:0,data:{medias:[],has_more:false}};
    if (u.pathname.endsWith('/arc/search')) return {code:0,data:{list:{vlist:[{bvid:'BV1xx411c7mD',title:'karaoke fixture',author:'fixture',length:'1:30'}]}}};
    if (u.pathname.endsWith('/view')) return {code:0,data:{aid:123,bvid:u.searchParams.get('bvid'),title:'fixture',owner:{mid:42,name:'fixture'},pages:[{page:1,cid:456,duration:90,part:'on vocal'}]}};
    return {code:-404,message:'offline fixture'};
  });
  t.after(()=>provider.close());
  const env={...isolatedEnvironment(home),...provider.environment,NO_PROXY:'localhost,127.0.0.1',no_proxy:'localhost,127.0.0.1',
    BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:worker.base,BILIKARA_CF_API_URL:provider.base};
  await mkdir(path.join(home,'A'),{recursive:true});
  async function runCase(name, extra={}) {
    try {
      const {stdout}=await promisify(execFile)(path.resolve(binary),['--ignored','--exact','native_host::user_sync::tests::'+name,'--nocapture'],{env:{...env,...extra},cwd:home,timeout:100000,windowsHide:true});
      assert.match(stdout,/1 passed/);
    } catch(error) {assert.fail(error.stderr+'\n'+error.stdout);}
  }
  await runCase('two_hosts_with_local_d1');
  assert.deepEqual(calls,['GET','POST','GET','DELETE','DELETE']);
  await runCase("unconfigured_host", {BILIKARA_USER_SYNC_URL: ""});
  assert.deepEqual(calls,['GET','POST','GET','DELETE','DELETE']);
  assert.deepEqual(await (await mf.dispatchFetch('http://local.test/v1/users/42')).json(),{singers:[],songs:[],favlists:[],sources:[]});
  calls.length=0;retry=true;
  await runCase("retry_after_restart");
  assert.deepEqual(calls,["GET","GET","POST","GET","POST"]);
});
