// Opt-in. Run against the native-host Rust unit-test binary, never production.
import assert from 'node:assert/strict';
import { promisify } from 'node:util';
import { execFile } from 'node:child_process';
import { readFile, readdir } from 'node:fs/promises';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { randomUUID } from 'node:crypto';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import test from 'node:test';
import fixture from './fixtures/account_stats_v2/batches.json' with {type:'json'};

async function fillLimits(mf) {
  const { A } = fixture;
  const id = i => 'bbbbbbbb-0000-4000-8000-' + String(i).padStart(12, '0');
  async function seed(uid, index, profiles, consents) {
    const response = await mf.dispatchFetch('https://fixture.invalid/v2/merge', {
      method: 'POST', headers: { 'X-Bilikara-UID': uid, 'Content-Type': 'application/json' },
      body: JSON.stringify({...A, batch_id: id(index), profiles, consents, events: []}),
    });
    assert.equal(response.status, 200, await response.text());
  }
  // All 200 places are taken, none of them by the singer of the test.
  for (let i = 0; i < 200; i += 100) {
    await seed('43', 501+i, Array.from({length:100}, (_,j) => ({
      ...A.profiles[0], singer_id:id(i+j), display_name:`Singer ${i+j}`,
    })), []);
  }
}

test('native outbox and Worker • lost ACK, restart, erase and epoch fences', async t => {
  const root = process.env.BILIKARA_TEST_USER_SYNC_WORKER;
  const binary = process.env.BILIKARA_TEST_STATS_LIB;
  assert.ok(root && path.isAbsolute(root) && binary && path.isAbsolute(binary));
  const require = createRequire(path.join(root, 'package.json'));
  const { Miniflare } = require('miniflare');
  const config = JSON.parse(await readFile(path.join(root, 'wrangler.v2-local.jsonc'), 'utf8'));
  const [database] = config.d1_databases;
  assert.equal(database.remote, false);
  assert.equal(database.binding, 'USER_STATS_V2_DB');
  assert.equal(database.migrations_dir, 'migrations-v2');
  assert.equal(config.main, 'src/index.ts');
  // Make exactly one read hit the Worker limiter without a wall-clock race.
  const { outputFiles: [bundle] } = await require('esbuild').build({
    stdin: { resolveDir: root, contents: `
      import worker from './src/index.ts';
      export default { scheduled: worker.scheduled, fetch(req, env) {
        if (req.headers.has('X-Fixture-Throttle')) {
          env = {...env, STATS_V2_READ_UID_LIMIT: {limit:async () => ({success:false})}};
        }
        if (req.headers.has('X-Fixture-Daily')) env = {...env, STATS_V2_DAILY_ROWS: '0'};
        return worker.fetch(req, env);
      }};
    ` }, bundle: true, format: 'esm', write: false,
  });
  const limit = { simple: { limit: 1000, period: 60 } };
  const mf = new Miniflare({
    modules: true, script: bundle.text, compatibilityDate: config.compatibility_date,
    host: '127.0.0.1', cf: false, d1Persist: false, d1Databases: [database.binding],
    bindings: { STATS_V2_KEY: '00'.repeat(32), STATS_V2_CURSOR_KEY: '11'.repeat(32),
      STATS_V2_WRITE: '1', STATS_V2_READ: '1', STATS_V2_ERASE: '1', STATS_V2_MAINTENANCE: '1' },
    ratelimits: { IP_LIMIT: limit, UID_LIMIT: limit, STATS_V2_READ_IP_LIMIT: limit, STATS_V2_READ_UID_LIMIT: limit,
      STATS_V2_WRITE_IP_LIMIT: limit, STATS_V2_WRITE_UID_LIMIT: limit },
    outboundService: () => { throw Error('outbound forbidden'); },
  });
  t.after(() => mf.dispose());
  const dir = path.join(root, database.migrations_dir);
  const { unstable_splitSqlQuery } = require('wrangler');
  const db = await mf.getD1Database(database.binding);
  for (const file of (await readdir(dir)).filter(f => /^\d+_.*\.sql$/.test(f)).sort()) {
    const sql = await readFile(path.join(dir, file), 'utf8');
    await db.batch(unstable_splitSqlQuery(sql).map(q => db.prepare(q)));
  }
  await fillLimits(mf);
  const writes = [], errors = [], deletes = [], overflow = [], limited = [], drain = [];
  let pulls = 0, oversized = 0;
  const proxy = createServer(async (request, response) => {
    try {
      assert.match(request.url, /^\/v2\//);
      const uid = request.headers['x-bilikara-uid'];
      // 46 uses an unadmitted server and 47 a legacy store. Neither may probe.
      assert.ok(['42','43','45','48','49'].includes(uid));
      assert.equal(request.headers.cookie, undefined);
      assert.equal(request.headers.authorization, undefined);
      if (uid === '49') {
        ++oversized;
        assert.equal(request.url, '/v2/snapshot');
        return response.writeHead(429).end(' '.repeat(131073));
      }
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = chunks.length ? Buffer.concat(chunks) : undefined;
      const headers = { 'X-Bilikara-UID': uid, 'Content-Type': 'application/json' };
      if (uid === '45' && !limited.length) headers['X-Fixture-Throttle'] = '1';
      const result = await mf.dispatchFetch('https://fixture.invalid' + request.url,
        {method:request.method, body, headers});
      const bytes = await result.text();
      if (uid === '45') limited.push([request.url.split('?')[0], result.status]);
      if (result.status === 429) {
        assert.equal(result.headers.get('Retry-After'), '60');
        assert.equal(JSON.parse(bytes).code, 'rate_limited');
        response.setHeader('Retry-After', '60');
      }
      if (request.url === '/v2/merge') {
        const batch = JSON.parse(body);
        assert.ok(['profiles', 'events', 'consents', 'sources', 'favlists']
          .reduce((n,k) => n + batch[k].length, 0) <= 20);
        assert.deepEqual(batch.sources, []);
        assert.deepEqual(batch.favlists, []);
        assert.ok(body.length <= 65536);
        if (uid === '48') {
          assert.equal(result.status, 200, bytes);
          drain.push(body.toString());
          if (drain.length === 2) return response.destroy();
        } else if (uid === '42') writes.push({status:result.status, bytes:body.toString()});
        else overflow.push([uid,result.status,JSON.parse(bytes).code]);
        if (result.status === 409) assert.equal(JSON.parse(bytes).code, 'epoch_changed');
        if (uid === '42' && writes.length === 1) {
          assert.equal(result.status, 200, bytes);
          return response.destroy(); // D1 committed, no reply arrived.
        }
      }
      if (request.url === '/v2/erase') {
        deletes.push(JSON.parse(body));
        // Small deletions are done by now. This finds nothing left to do.
        await (await mf.getWorker()).scheduled({cron:'* * * * *'});
      }
      if (uid === '42' && request.url.startsWith('/v2/changes?')) ++pulls;
      response.writeHead(result.status, { 'Content-Type':'application/json' }).end(bytes);
    } catch (err) {
      errors.push(err);
      response.destroy();
    }
  });
  await new Promise(resolve => proxy.listen(0,'127.0.0.1',resolve));
  t.after(() => proxy.close());
  // Songs are stopped for the day after the first one and until the deletion.
  const daily = [];
  const stopping = createServer(async (request, response) => {
    try {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = chunks.length ? Buffer.concat(chunks) : undefined;
      const headers = { 'X-Bilikara-UID': '50', 'Content-Type': 'application/json' };
      const deleted = daily.some(([route]) => route === '/v2/erase');
      if (daily.length && !deleted) headers['X-Fixture-Daily'] = '1';
      const result = await mf.dispatchFetch('https://fixture.invalid' + request.url,
        {method:request.method, body, headers});
      const bytes = await result.text();
      if (body) daily.push([request.url, result.status, JSON.parse(body).events?.length]);
      if (result.status !== 200) {
        assert.equal(JSON.parse(bytes).code, 'daily_limit');
        const after = Number(result.headers.get('Retry-After'));
        assert.ok(after > 0 && after <= 86400 + 600);
        response.setHeader('Retry-After', String(after));
      }
      response.writeHead(result.status, { 'Content-Type':'application/json' }).end(bytes);
    } catch (err) {
      errors.push(err);
      response.destroy();
    }
  });
  await new Promise(resolve => stopping.listen(0,'127.0.0.1',resolve));
  t.after(() => stopping.close());
  // One Host each whose clock is slow or fast, behind a slow line.
  const clocks = {51:{log:[], reads:[]}, 52:{log:[], reads:[]}}, slow = [];
  for (const [uid, {log, reads}] of Object.entries(clocks)) {
    let register;
    const server = createServer(async (request, response) => {
      try {
        const chunks = [];
        for await (const chunk of request) chunks.push(chunk);
        const body = chunks.length ? Buffer.concat(chunks) : undefined;
        await delay(150);
        if (request.url === '/v2/merge' && !JSON.parse(body).events.length) register = JSON.parse(body);
        if (uid === '51' && request.url === '/v2/erase' && log.length === 7) {
          // Another Host adds a singer between two deletions of this one.
          const id = randomUUID(), {epoch} = JSON.parse(body);
          const other = {...register, epoch, batch_id:randomUUID(),
            profiles:[{...register.profiles[0], singer_id:id, display_name:'X'}],
            consents:[{...register.consents[0], singer_id:id, consent_id:id}]};
          const added = await mf.dispatchFetch('https://fixture.invalid/v2/merge', {method:'POST',
            body:JSON.stringify(other), headers:{ 'X-Bilikara-UID': uid, 'Content-Type': 'application/json' }});
          assert.equal(added.status, 200, await added.text());
        }
        const result = await mf.dispatchFetch('https://fixture.invalid' + request.url, {method:request.method,
          body, headers:{ 'X-Bilikara-UID': uid, 'Content-Type': 'application/json' }});
        const bytes = await result.text();
        if (body) log.push([request.url, result.status, JSON.parse(body).events?.length]);
        if (request.url === '/v2/snapshot') reads.push(log.length);
        await delay(150);
        response.writeHead(result.status, { 'Content-Type':'application/json' }).end(bytes);
      } catch (err) {
        errors.push(err);
        response.destroy();
      }
    });
    await new Promise(resolve => server.listen(0,'127.0.0.1',resolve));
    t.after(() => server.close());
    slow.push(server.address().port);
  }
  const name = 'app_state::stats_v2::tests::sync::worker_loopback';
  const { stdout } = await promisify(execFile)(binary, ['--ignored','--exact',name,'--nocapture'], {
    timeout: 90000,
    env: {...process.env, BILIKARA_TEST_STATS_PORT:String(proxy.address().port),
      BILIKARA_TEST_STATS_DAILY_PORT:String(stopping.address().port),
      BILIKARA_TEST_STATS_CLOCK_PORTS:slow.join()},
  }).catch(e => { throw errors[0] ?? e; });
  assert.match(stdout, /1 passed/);
  assert.deepEqual(errors, []);
  assert.equal(oversized, 1);
  // The Host knows that there is no room and does not try.
  assert.deepEqual(overflow, []);
  assert.deepEqual(limited, [['/v2/snapshot',429], ...Array(4).fill(['/v2/snapshot',200]), ['/v2/changes',200]]);
  assert.equal(writes[0].bytes, writes[1].bytes);
  assert.deepEqual(writes.map(w => w.status), [200,200,200,409,200]);
  assert.deepEqual(drain.map(b => JSON.parse(b).events.length), [0,12,12]);
  assert.equal(drain[1], drain[2]);
  assert.equal(deletes[0].key, JSON.parse(drain[0]).profiles[0].singer_id);
  assert.deepEqual(deletes.map(e => [e.kind,e.epoch]), [['profile','1'],['event','1']]);
  assert.ok(pulls >= 5);
  assert.deepEqual(daily, [['/v2/merge',200,1], ['/v2/merge',429,1], ['/v2/merge',200,0],
    ['/v2/erase',200,undefined], ['/v2/merge',200,1]]);
  for (const [uid, {log, reads}] of Object.entries(clocks)) {
    // The deletion that came too late is refused, and sent again after a read.
    const late = uid === '51';
    assert.deepEqual(log, [['/v2/merge',200,1], ['/v2/merge',200,1], ['/v2/merge',200,1],
      ['/v2/merge',200,0], ['/v2/erase',200,undefined], ['/v2/merge',200,1], ['/v2/erase',200,undefined],
      ...late ? [['/v2/erase',409,undefined]] : [], ['/v2/erase',200,undefined]]);
    // Once at the start and after the last deletion of a row.
    assert.deepEqual(reads, late ? [0, 5, 8, 9] : [0, 5, 8]);
  }
});
