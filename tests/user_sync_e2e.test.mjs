import assert from 'node:assert/strict';
import { before, test } from 'node:test';
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import http from 'node:http';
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
        if (++checks === 1) return {fixtureResponse:{status:503,data:{code:-101}}};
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
  assert.equal(checks,2);
  assert.deepEqual(probes,['0','1','2','3']);
  assert.equal(downloads,1);
  assert.equal(confirmations,2);
  assert.equal(scans,3);
  assert.deepEqual(writes,[['/v1/users/42/merge',1]]);
});

test('the account service decides whether a library is upgraded, never what an upgraded one does', {timeout: 120000, concurrency: 4}, async t => {
  async function run(t, name, declares = false) {
    const home = await mkdtemp(path.join(tmpdir(),'account-service-'));
    t.after(() => rm(home,{recursive:true,force:true}));
    if (declares) await writeFile(path.join(home,'declares'),'');
    const has = file => existsSync(path.join(home,file));
    const calls = [];
    let rows = {singers:[],songs:[],favlists:[],sources:[]};
    const worker = await localServer(async (req,body) => {
      assert.ok(!req.headers.cookie);
      const call = {phase:await readFile(path.join(home,'phase'),'utf8'),method:req.method,url:req.url};
      calls.push(call);
      if (!req.url.startsWith('/v1/')) {
        await writeFile(path.join(home,'asked-v2'),'');
        return {status:503,data:{error:'disabled'}};
      }
      if (has('down')) return {status:503,data:{error:'unavailable'}};
      if (req.method === 'POST') {
        Object.assign(call,{singers:body.singers?.map(s => s.display_name),songs:body.songs?.map(s => s.bvid)});
        const id = row => row.singer_id && !row.event_id ? row.singer_id : row.event_id;
        rows = Object.fromEntries(Object.keys(rows).map(key =>
          [key,[...new Map([...rows[key],...(body[key] ?? [])].map(row => [id(row),row])).values()]]));
        return {data:{ok:true}};
      }
      const headers = has('declares') ? {'X-Bilikara-Stats':'v2.2'} : {};
      if (has('garbled')) {
        await writeFile(path.join(home,'garbled-sent'),'');
        return {headers,data:{ok:true}};
      }
      return {headers,data:rows};
    });
    t.after(() => worker.close());
    const provider = await videoFixture(raw => {
      const u = new URL(raw,'https://api.bilibili.com');
      if (u.pathname.endsWith('/nav')) return {code:0,data:{isLogin:true,mid:42}};
      if (u.pathname.endsWith('/view')) return {code:0,data:{aid:123,bvid:u.searchParams.get('bvid'),title:'fixture',owner:{mid:42,name:'fixture'},pages:[{page:1,cid:456,duration:90,part:'on vocal'}]}};
      return {code:-404};
    });
    t.after(() => provider.close());
    const env = {...isolatedEnvironment(home),...provider.environment,NO_PROXY:'localhost,127.0.0.1',no_proxy:'localhost,127.0.0.1',
      BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:worker.base,BILIKARA_TEST_SERVICE_CASE:name};
    try {
      const {stdout} = await promisify(execFile)(path.resolve(binary),['--ignored','--exact','native_host::user_sync::tests::account_service','--nocapture'],
        {env,cwd:home,timeout:100000,windowsHide:true,maxBuffer:8<<20});
      assert.match(stdout,/1 passed/);
    } catch (error) { assert.fail(error.stderr + '\n' + error.stdout + '\n' + JSON.stringify(calls) + worker.errors.map(e => '\nservice: ' + e.stack).join('')); }
    const files = has('files') && JSON.parse(await readFile(path.join(home,'files'),'utf8'));
    return {calls,files};
  }
  const read = phase => ({phase,method:'GET',url:'/v1/users/42'});
  const song = phase => ({phase,method:'POST',url:'/v1/users/42/merge',singers:['小梅'],songs:['BV1xx411c7mD']});
  await Promise.all([
    t.test('without a named service a declaration changes no request and no file', async t => {
      const [plain, declared] = await Promise.all([run(t,'unnamed'),run(t,'unnamed',true)]);
      assert.deepEqual(plain.calls,[read('first'),read('second'),song('second')]);
      assert.deepEqual(declared,plain);
      assert.ok(plain.files.includes('host-state.json'));
      for (const name of ['stats-service.json','upgrade-backups','host-state.upgrade']) assert.ok(!plain.files.includes(name),name);
    }),
    t.test('a named service that declares nothing keeps the older format over every start', async t => {
      const {calls,files} = await run(t,'undeclared');
      assert.deepEqual(calls,[read('first'),read('second'),song('second')]);
      assert.ok(files.includes('host-state.json'));
      for (const name of ['stats-service.json','upgrade-backups','host-state.upgrade']) assert.ok(!files.includes(name),name);
    }),
    t.test('an upgraded library keeps its songs through a closed and an unlisted service', async t => {
      const {calls} = await run(t,'upgraded');
      const v1 = calls.filter(c => c.url.startsWith('/v1/'));
      // The song of the time before the upgrade. No later one goes to v1.
      assert.deepEqual(v1.filter(c => c.songs),[song('closed')]);
      assert.ok(v1.every(c => ['GET','POST'].includes(c.method)));
      const v2 = calls.filter(c => !c.url.startsWith('/v1/'));
      assert.ok(v2.every(c => c.url.startsWith('/v2/')),JSON.stringify(v2));
      assert.deepEqual([...new Set(v2.map(c => c.phase))],['closed','back']);
    }),
    t.test('only a complete reply declares or withdraws, and a start asks nobody', async t => {
      const {calls} = await run(t,'withdrawn');
      assert.ok(calls.filter(c => c.phase !== 'offline').every(c => c.url.startsWith('/v1/')));
      assert.ok(calls.every(c => c.method === 'GET'));
    }),
  ]);
});
test('a pending delete checks the mirror without any further user action', {timeout: 100000, concurrency: 3}, async t => {
  const cases = {
    gone: 'GDG', retry: 'GDGD', retry_after: 'GDG', delayed: 'GDGG',
    refused: 'GD', retry_refused: 'GDGD', invalid: 'GDG', clear: 'GDG',
    restart: 'GDG', off: 'GD', manual: 'GDG', limit: 'GDGDGDGDG',
    manual_during_read: 'GDG', off_during_read: 'GDG', logout: 'GDG',
    manual_refused: 'GDGD', during_write: 'GDGD',
    resume_removed:'GDGP', resume_kept:'GDGP', resume_manual:'GDP', resume_failed:'GDGP',
    resume_click_removed:'GDGP', resume_click_kept:'GDGDP', resume_click_other:'GDGDP',
    needs_pull:'GDGG', retry_pull:'GDGDG', conflict:'GDGD', conflict_lost:'GDGD', refused_unsaved:'GDGDG', successive:'GDD',
    busy:'GDG', busy_clear:'GDG', save_new:'GD', save_old:'GDG', save_after:'GD',
    changed:'GD', diagnostic:'GDGGG',
    names_normal:'GGP', names_restart:'GGP', names_check:'GDGP', names_followup:'GDGGP', names_kept:'GDGP', elsewhere:'GDGP', elsewhere_restore:'GDGP',
    local_gone:'GDGP', local_late:'GPDGGGG', local_clear:'GDG', local_clear_kept:'GDG',
  };
  await Promise.all(Object.entries(cases).map(([name, expected]) => t.test(name, {timeout: 40000}, async t => {
    const home = await mkdtemp(path.join(tmpdir(),'user-sync-auto-'));
    t.after(()=>rm(home,{recursive:true,force:true}));
    const calls = [];
    const singer = {singer_id:'00000000-0000-4000-8000-000000000001',display_name:'tester',name_updated_at:1,last_used_at:1};
    const other = {...singer,singer_id:'00000000-0000-4000-8000-000000000002',display_name:'other'};
    const third = {...singer,singer_id:'00000000-0000-4000-8000-000000000004',display_name:'third'};
    const posts = [];
    const worker = await localServer(async (req,body) => {
      calls.push([req.method, Date.now(), req.url]);
      if (req.method === 'POST') {
        posts.push(body);
        return {status:['resume_failed','local_late'].includes(name)?503:200,data:{ok:true}};
      }
      if ((calls.length === 3 && ['manual_during_read','off_during_read','logout','manual_refused','conflict','conflict_lost'].includes(name))
          || (calls.length === 2 && name === 'changed')
          || (calls.length === 4 && name === 'during_write')) {
        await writeFile(path.join(home,'reading'),'');
        await new Promise(resolve=>setTimeout(resolve,900));
      }
      if (req.method === 'DELETE') {
        if (name.startsWith('resume_click_')) {
          if (calls.length === 2) req.socket.destroy();
          return {status:200,data:{ok:true}};
        }
        if (name === 'save_after' || (name === 'refused_unsaved' && calls.length === 4)) {
          await rename(path.join(home,'host-state.json'),path.join(home,'saved'));
          await mkdir(path.join(home,'host-state.json'));
        }
        if (['resume_manual','successive','save_new','save_after','changed'].includes(name)
            || (['conflict','retry_pull'].includes(name) && calls.length>2)) return {status:200,data:{ok:true}};
        if (name === 'resume_kept' || /^(elsewhere|names_)/.test(name)) return {status:200,data:{}};
        if (name === 'refused' || (['retry_refused','refused_unsaved','manual_refused','during_write'].includes(name) && calls.length > 2)) return {status:400,data:{}};
        if (name === 'retry' && calls.length > 2) return {status:200,data:{ok:true}};
        if (name === 'invalid') return {status:200,data:{}};
        if (name === 'retry_after') return {status:503,headers:{'Retry-After':'3'},data:{}};
        return {status:503,data:{}};
      }
      if (name === 'delayed' && calls.length === 3) return {status:503,data:{}};
      if (calls.length===3 && name.startsWith('busy')) return {status:429,headers:{'Retry-After':'60'},data:{}};
      if (name==='diagnostic' && [3,4].includes(calls.length)) return {status:503,data:{}};
      const gone = calls.length > 1 && ['gone','manual','manual_during_read','delayed','retry_after','resume_removed','resume_click_removed','resume_failed','needs_pull','diagnostic'].includes(name);
      const favlists = name==='local_clear_kept' || (name==='local_clear' && calls.length===1) ? [{media_id:'7654321',imported_at:1}] : [];
      const singers = name.startsWith('local_clear') ? [] : name.startsWith('names_') && calls.length > 1 ? [singer,{...third,display_name:other.display_name}]
        : name.startsWith('conflict') || (name.startsWith('elsewhere') && calls.length===1) ? [singer,other] : name==='resume_click_other' ? [singer,third]
        : gone || (name==='retry_pull' && calls.length===5) ? [] : [singer];
      // This list still shows who is there, but it is no complete restore.
      if (name==='names_followup' && calls.length===3) singers[0] = {...singer,display_name:''};
      return {status:200,data:{singers, songs:[],favlists,sources:[]}};
    });
    t.after(()=>worker.close());
    const env={...isolatedEnvironment(home),NO_PROXY:'localhost,127.0.0.1',no_proxy:'localhost,127.0.0.1',
      BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:worker.base,BILIKARA_TEST_RECONCILE_CASE:name};
    const {stdout}=await promisify(execFile)(path.resolve(binary),['--ignored','--exact','native_host::user_sync::tests::automatic_reconciliation','--nocapture'],{env,cwd:home,timeout:35000,windowsHide:true});
    assert.match(stdout,/1 passed/);
    assert.deepEqual(calls.map(([method])=>method),[...expected].map(c=>({G:'GET',D:'DELETE',P:'POST'})[c]));
    for (const [i,[method,,url]] of calls.entries()) {
      const clear = ['clear','busy_clear','local_clear','local_clear_kept'].includes(name) || (name==='successive' && i===2);
      const target = name.startsWith('local_') || (i===3 && name.startsWith('conflict')) ? other : i===3 && name==='resume_click_other' ? third : singer;
      assert.equal(url,'/v1/users/42'+(method==='POST'?'/merge':method==='DELETE' && !clear ? '/singers/'+target.singer_id : ''));
    }
    if (name==='local_gone') assert.ok(!JSON.stringify(posts).includes(other.singer_id), 'the deleted singer is not uploaded');
    if (name==='local_late') assert.deepEqual(posts.map(p=>p.songs.map(s=>s.singer_id)),[[other.singer_id]]);
    else if (expected.includes('P')) assert.deepEqual(posts.map(p=>p.songs.map(s=>s.event_id)),[['00000000-0000-4000-8000-000000000003']]);
    if (name.startsWith('elsewhere')) assert.ok(!JSON.stringify(posts).includes(other.singer_id), 'deleted on another device');
    if (name.startsWith('names_')) {
      const owner = name==='names_normal' ? third.singer_id : other.singer_id;
      assert.deepEqual(posts[0].singers.map(s=>s.singer_id),[owner]);
      assert.equal(posts[0].songs[0].singer_id,owner);
    }
    if (name === 'gone') assert.ok(calls[2][1] - calls[1][1] >= 1950);
    if (name === 'retry_after') assert.ok(calls[2][1] - calls[1][1] >= 2950);
    if (name === 'delayed') assert.ok(calls[3][1] - calls[2][1] >= 9950);
  })));
});
async function localService(t) {
  const require = createRequire(path.resolve(fixture, 'package.json'));
  const {Miniflare} = require('miniflare');
  const ts = require('typescript');
  const {unstable_splitSqlQuery} = require('wrangler');
  const config = JSON.parse(await readFile(path.join(fixture,'wrangler.jsonc')));
  assert.equal(config.d1_databases[0].remote, false);
  const names = ['index','storage','validation'];
  // The dual-protocol bundle also imports these modules when launched with
  // only the old D1 binding. Keep the original v1-only fixture usable.
  if (existsSync(path.join(fixture,'src','v2-state.ts'))) {
    names.push('v2-validation','v2-digests','v2-merge','v2-state','v2-read','v2-erase');
  }
  const modules = await Promise.all(names.map(async name => ({
    path:name, type:'ESModule',
    contents:ts.transpileModule(await readFile(path.join(fixture,'src',name+'.ts'),'utf8'), {
      compilerOptions:{ target:ts.ScriptTarget.ES2022, module:ts.ModuleKind.ESNext }
    }).outputText
  })));
  const mf = new Miniflare({ modules, compatibilityDate:config.compatibility_date,cf:false,
    host:'127.0.0.1', port:0, d1Databases:['USER_SYNC_DB'],d1Persist:false,
    ratelimits:Object.fromEntries(config.ratelimits.map(({name,simple})=>[name,{simple}])),
    outboundService:() => {throw Error('outbound request');}
  });
  t.after(()=>mf.dispose());
  const db = await mf.getD1Database('USER_SYNC_DB');
  for (const name of ['0001_user_sync.sql','0002_session_batch_limits.sql']) {
    const sql = await readFile(path.join(fixture,'migrations',name),'utf8');
    await db.batch(unstable_splitSqlQuery(sql).map(q => db.prepare(q)));
  }
  return {mf, db};
}

// A proxy in front of the service may turn a request without a body into one
// with an empty body. A service that refuses this must not look like a success.
for (const framing of ['none','length','chunked']) test('rename, delete and clear against the local service, empty body: '+framing, {timeout: 100000}, async t => {
  const {mf, db} = await localService(t), base = await mf.ready;
  const shape = framing === 'length' ? {'content-length':'0'} : framing === 'chunked' ? {'transfer-encoding':'chunked'} : {};
  // dispatchFetch normalizes an empty body, so forward the bytes instead.
  const forward = (method, url, headers, body) => new Promise((resolve, reject) => {
    const request = http.request(new URL(url, base), {method, agent:false,
      headers:{...headers, host:base.host, ...(method === 'DELETE' ? shape : {})}}, async response => {
      const chunks = [];
      for await (const chunk of response) chunks.push(chunk);
      resolve({status:response.statusCode, rawBody:Buffer.concat(chunks)});
    });
    request.on('error', reject);
    request.end(body);
  });
  const id = n => '00000000-0000-4000-8000-'+String(n).padStart(12,'0'), at = Date.now()-100000;
  const seeded = await mf.dispatchFetch('http://local.test/v1/users/42/merge', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({
    singers:[1,2,3].map(n=>({singer_id:id(n),display_name:'singer '+n,name_updated_at:at,last_used_at:at})),
    songs:[1,2,3].map(n=>({event_id:id(10+n),singer_id:id(n),bvid:'BV1xx411c7mD',page:1,ended_at:at}))})});
  assert.equal(seeded.status, 200, await seeded.text());
  const probe = await forward('DELETE', '/v1/users/43', {});
  if (framing === 'none') assert.equal(probe.status, 200);
  else assert.ok(probe.status === 200 || JSON.parse(probe.rawBody).error === 'unexpected_body', String(probe.rawBody));
  const refused = probe.status !== 200;
  t.diagnostic(refused ? 'this service refuses an empty body' : 'this service accepts the request');
  const calls = [];
  const proxy = await localServer(async (req, body) => {
    calls.push([req.method, req.url]);
    if (req.method === 'DELETE') assert.equal(req.headers['content-length'] ?? req.headers['transfer-encoding'], undefined);
    const data = body && JSON.stringify(body);
    return forward(req.method, req.url, data ? {'content-type':'application/json','content-length':Buffer.byteLength(data)} : {}, data);
  });
  t.after(()=>proxy.close());
  const home = await mkdtemp(path.join(tmpdir(),'user-sync-service-'));
  t.after(()=>rm(home,{recursive:true,force:true}));
  const env = {...isolatedEnvironment(home),NO_PROXY:'localhost,127.0.0.1',no_proxy:'localhost,127.0.0.1',
    BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:proxy.base,...(refused ? {BILIKARA_TEST_DELETE_REFUSED:'1'} : {})};
  const {stdout} = await promisify(execFile)(path.resolve(binary),['--ignored','--exact','native_host::user_sync::tests::management_with_the_local_service','--nocapture'],{env,cwd:home,timeout:90000,windowsHide:true});
  assert.match(stdout,/1 passed/);
  assert.deepEqual(calls.map(([method])=>method), ['GET','POST','DELETE','DELETE','GET'], 'each deletion is sent once');
  assert.deepEqual(calls.filter(([method])=>method==='DELETE').map(([,url])=>url), ['/v1/users/42/singers/'+id(2), '/v1/users/42']);
  const {results} = await db.prepare("SELECT display_name FROM singers WHERE uid='42' ORDER BY singer_id").all();
  const songs = await db.prepare("SELECT count(*) AS n FROM songs WHERE uid='42'").first();
  assert.deepEqual(results.map(row=>row.display_name), refused ? ['renamed','singer 2','singer 3'] : []);
  assert.equal(songs.n, refused ? 3 : 0);
});

// The Host sees a broken connection, but the service still gets the upload,
// after the deletion. The deletion is only called done when that is over.
test('an upload that arrives after a deletion does not make it untrue', {timeout: 100000, concurrency: 3}, async t => {
  const cases = {
    new_ok: 'GPDGD', new_lost: 'GPDGGD', known_ok: 'GPDGD', known_lost: 'GPDGGD', repeated: 'GPPDGD',
    clear_ok: 'GPDGPP', clear_lost: 'GPDGGP', restart: 'GPDGGP', repeated_restart: 'GPPDGG', slow: 'GPDGD',
  };
  await Promise.all(Object.entries(cases).map(([name, expected]) => t.test(name, {timeout: 80000}, async t => {
    const {mf, db} = await localService(t);
    const home = await mkdtemp(path.join(tmpdir(),'user-sync-late-'));
    t.after(()=>rm(home,{recursive:true,force:true}));
    const id = n => '00000000-0000-4000-8000-'+String(n).padStart(12,'0');
    const service = async (method, url, body) => {
      const response = await mf.dispatchFetch('http://local.test'+url, {method, headers:{'Content-Type':'application/json'}, body:body && JSON.stringify(body)});
      assert.equal(response.status, 200, method);
      return {status:200, data:await response.json()};
    };
    await service('POST', '/v1/users/42/merge', {singers:[1,2].map(n=>({singer_id:id(n),display_name:'singer '+n,name_updated_at:1,last_used_at:1})),
      songs:[1,2].map(n=>({event_id:id(10+n),singer_id:id(n),bvid:'BV1xx411c7mD',page:1,ended_at:1}))});
    const calls = [];
    let late = Promise.resolve();
    const worker = await localServer(async (req, body) => {
      const first = !calls.includes(req.method);
      calls.push(req.method);
      if (req.method === 'POST' && first) {
        req.socket.destroy();
        late = (async () => {
          for (let i = 0; i < 1500 && !existsSync(path.join(home,'deliver')); ++i) await new Promise(resolve => setTimeout(resolve,40));
          await service(req.method, req.url, body);
          await writeFile(path.join(home,'arrived'),'');
        })();
        return {status:200,data:{}};
      }
      const reply = await service(req.method, req.url, body);
      if (req.method === 'DELETE' && first && name.endsWith('_lost')) req.socket.destroy();
      if (req.method === 'DELETE' && first && name === 'slow') {
        await writeFile(path.join(home,'deleted'),'');
        for (let i = 0; i < 1500 && !existsSync(path.join(home,'answer')); ++i) await new Promise(resolve => setTimeout(resolve,40));
      }
      return reply;
    });
    t.after(()=>worker.close());
    const env = {...isolatedEnvironment(home),NO_PROXY:'localhost,127.0.0.1',no_proxy:'localhost,127.0.0.1',
      BILIKARA_TEST_SYNC_HOME:home,BILIKARA_USER_SYNC_URL:worker.base,BILIKARA_TEST_RECONCILE_CASE:name};
    const {stdout} = await promisify(execFile)(path.resolve(binary),['--ignored','--exact','native_host::user_sync::tests::a_late_upload_around_a_deletion','--nocapture'],{env,cwd:home,timeout:70000,windowsHide:true});
    assert.match(stdout,/1 passed/);
    await late;
    assert.equal(calls.map(method=>method[0]).join(''), expected);
    const {results} = await db.prepare("SELECT singer_id FROM singers WHERE uid='42' ORDER BY singer_id").all();
    const left = name === 'clear_ok' ? [1,7] : name === 'clear_lost' ? [7] : name.startsWith('known') ? [1] : name.endsWith('restart') ? [1,2,7] : [1,2];
    assert.deepEqual(results.map(row=>row.singer_id), left.map(id));
    const songs = await db.prepare("SELECT count(*) AS n FROM songs WHERE uid='42'").first();
    assert.equal(songs.n, left.length, 'one song each');
  })));
});

test('two isolated native Hosts restore one archived batch from local D1', {
  timeout: 120000
}, async t => {
  const {mf, db} = await localService(t);
  const home = await mkdtemp(path.join(tmpdir(),'user-sync-e2e-'));
  t.after(()=>rm(home,{recursive:true,force:true}));
  const calls=[], unexpected=[];
  let retry=false, failedBatch, management, restoredBatch;
  const attempts=[];
  const worker = await localServer(async (req,body)=>{
    if (!req.url.startsWith('/v1/users/42')) unexpected.push(req.method);
    assert.ok(!req.headers.cookie && !req.headers.authorization);
    assert.ok(req.url.startsWith('/v1/users/42'));
    calls.push(req.method);
    if (management) {
      const [method, reply] = management.shift();
      assert.equal(req.method, method);
      if (reply.restored) restoredBatch=body;
      if (reply.attempt) attempts.push(body);
      if (reply.stall) {
        req.socket.write('HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{');
        await new Promise(resolve => req.socket.once('close',resolve));
      }
      return reply;
    }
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
  const singer = {singer_id:'00000000-0000-4000-8000-000000000001',display_name:'tester',name_updated_at:1,last_used_at:1};
  const cloud = {singers:[singer],songs:[],favlists:[],sources:[]};
  const refused = {status:400,data:{error:'must-not-leak'}};
  management = [
    ['GET',{status:200,data:cloud}],
    ['DELETE',refused],
    ['DELETE',refused],
    ['DELETE',{status:503,data:{error:'must-not-leak'}}],
    ['GET',{status:200,headers:{Link:'</page/2>; rel="next"'},data:{...cloud,singers:[]}}],
    ['GET',{status:206,data:{...cloud,singers:[]}}],
    ['GET',{status:200,data:{...cloud,singers:[],has_more:true}}],
    // A different profile remains, but a song still references the missing target.
    ['GET',{status:200,data:{...cloud,
      singers:[{...singer,singer_id:'00000000-0000-4000-8000-000000000002'}],
      songs:[{singer_id:singer.singer_id,event_id:'10000000-0000-4000-8000-000000000001',bvid:'BV1xx411c7mD',page:1,ended_at:2}]}}],
    // A complete ID list is enough for reconciliation. Don't install bad rows.
    ['GET',{status:200,data:{...cloud,singers:[{...singer,name_updated_at:0}]}}],
    ['DELETE',{status:200,data:{ok:true}}],
    ['DELETE',{status:429,headers:{'Retry-After':'60'},data:{error:'limited'}}],
  ];
  for (let i=0; i<2; ++i) {
    management.push(
      ['GET',{status:200,data:cloud}],
      ['DELETE',{status:200,rawBody:Buffer.from('{"ok":')}],
      // After the restart: at the login, when the wait is over, and the restore.
      ...Array(i ? 3 : 1).fill(['GET',{status:200,data:{...cloud,singers:[]}}]),
    );
  }
  await runCase('management_failures');
  assert.deepEqual(management, []);
  const ready = ['GET',{status:200,data:cloud}];
  management = [
    ['GET',{status:403,data:{error:'rejected'}}],
    ready, ['GET',{status:429,data:{error:'limited'}}],
    ready, ['GET',{status:200,data:{...cloud,singers:[{...singer,name_updated_at:0}]}}],
    ready, ['POST',refused], ['DELETE',{status:200,data:{ok:true}}],
    ['GET',{status:200,data:{...cloud,singers:[]}}], ['POST',{status:200,data:{ok:true}}],
  ];
  const before = calls.length;
  await runCase('background_failures_without_wait');
  assert.deepEqual(calls.slice(before), ['GET','GET','GET','GET','GET','GET','POST','DELETE','GET','POST']);
  assert.deepEqual(management, []);
  management = [
    ready, ['GET',{stall:true}],
    ['DELETE',{status:429,headers:{'Retry-After':'31536000'},data:{error:'limited'}}],
  ];
  await runCase('bounded_retry_and_stalled_response');
  assert.deepEqual(management, []);
  const prior = {...singer,display_name:'小梅'};
  const oldPlay = {event_id:'10000000-0000-4000-8000-000000000001',singer_id:prior.singer_id,bvid:'BV1xx411c7mD',page:1,ended_at:1};
  const previous = ['GET',{status:200,data:{...cloud,singers:[prior],songs:[oldPlay]}}];
  const offline = ['GET',{status:503,data:{}}];
  management=[offline,previous,previous,offline,previous,['POST',{restored:true,data:{ok:true}}]];
  await runCase('same_name_restore');
  assert.deepEqual(management,[]);
  assert.equal(restoredBatch.singers.length,1);
  assert.equal(restoredBatch.songs.length,1);
  assert.equal(restoredBatch.singers[0].singer_id,prior.singer_id);
  assert.equal(restoredBatch.singers[0].name_updated_at,prior.name_updated_at);
  assert.equal(restoredBatch.songs[0].singer_id,prior.singer_id);
  // Replay both arrival orders against v1's actual ON CONFLICT rule.
  // An independent cloud rename between the GET and POST must also survive.
  const local = {...prior,singer_id:'00000000-0000-4000-8000-000000000002',name_updated_at:10};
  const empty = ['GET',{status:200,data:{...cloud,singers:[]}}];
  const ok = ['POST',{attempt:true,status:200,data:{ok:true}}];
  management=[empty,['POST',{attempt:true,stall:true}],previous,ok,
    empty,['POST',{attempt:true,status:422,data:{}}],previous,ok];
  await runCase('same_name_after_upload');
  assert.deepEqual(management,[]);
  assert.deepEqual(attempts.map(b=>b.singers[0].singer_id),
    [local.singer_id,local.singer_id,local.singer_id,prior.singer_id]);
  assert.deepEqual(attempts[0],attempts[1]);
  assert.equal(attempts[2].songs[0].event_id,attempts[3].songs[0].event_id);
  assert.equal(attempts[3].songs[0].singer_id,prior.singer_id);
  const late = {singers:[local],songs:[{...restoredBatch.songs[0],singer_id:local.singer_id}]};
  for (const oldFirst of [false,true]) {
    const url='http://local.test/v1/users/'+(oldFirst?'101':'102');
    const merge=async rows=>{
      const res=await mf.dispatchFetch(url+'/merge',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(rows)});
      assert.equal(res.status,200,await res.text());
    };
    await merge({singers:[prior],songs:[oldPlay]});
    await merge({singers:[{...prior,display_name:'小梅改名',name_updated_at:2}]});
    for (const rows of oldFirst ? [late,restoredBatch] : [restoredBatch,late]) await merge(rows);
    const remote=await (await mf.dispatchFetch(url)).json();
    assert.equal(remote.singers.length,2);
    assert.equal(remote.singers.find(s=>s.singer_id===prior.singer_id).display_name,'小梅改名');
    assert.equal(remote.songs.length,2);
    assert.equal(remote.songs.filter(s=>s.singer_id===prior.singer_id).length,oldFirst?1:2);
    assert.equal(remote.songs.filter(s=>s.singer_id===local.singer_id).length,oldFirst?1:0);
    assert.deepEqual(new Set(remote.songs.map(s=>s.event_id)),new Set([oldPlay.event_id,late.songs[0].event_id]));
  }
  assert.deepEqual(unexpected, [], 'no v2 probes or delivery on a legacy Host');
});
