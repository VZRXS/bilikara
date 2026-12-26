import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';

const read=name=>readFileSync(new URL('../static/'+name,import.meta.url),'utf8');
test('account management belongs to the shared Host settings and all three locales',()=>{
  const host=read('index.html');
  assert.equal((host.match(/id="user-sync-settings"/g)||[]).length,1);
  for(const file of ['remote.html','remote.js','controller.html']) assert.doesNotMatch(read(file),/user-sync-dialog|\/api\/user-sync/);
  const {languages}=JSON.parse(read('i18n.json'));
  const keys=Object.keys(languages.zh).filter(key=>key.startsWith('userSync.'));
  assert.ok(keys.length>25);
  for(const locale of ['zh','en','ja']) {
    for(const key of keys) assert.ok(languages[locale][key],key);
    assert.match(languages[locale]['userSync.privacy'],/UID/);
  }
});
test('every documented management error has its own plain sentence', () => {
  const guide = readFileSync(new URL('../docs/user-sync.md', import.meta.url), 'utf8');
  const codes = [...guide.matchAll(/^\| \d{3} \| `(\w+)` \|/gm)].map(match => match[1]);
  assert.equal(codes.length, 11);
  const script = read('user-sync.js');
  const {languages} = JSON.parse(read('i18n.json'));
  for (const code of codes) {
    const key = script.match(new RegExp(`\\b${code}: ?"(\\w+)"`))?.[1];
    assert.ok(key, code);
    for (const locale of ['zh', 'en', 'ja']) {
      const text = languages[locale]['userSync.' + key];
      assert.ok(text && text !== languages[locale]['userSync.failed'], `${locale} ${code}`);
      assert.doesNotMatch(text, /退避|错误码|HTTP|backoff|user_sync|バックオフ/i);
    }
  }
});
