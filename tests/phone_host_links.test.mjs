import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';
import vm from 'node:vm';

const app = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
const between = (start, end) => app.slice(app.indexOf(start), app.indexOf(end));
const source = between('function phoneHost()', 'async function openBilibiliVideo')
  + between('function openRemoteAccessLink', 'const developerTagResetFieldKeys');

function host(platform, opener) {
  const messages = [];
  const context = vm.createContext({
    document: {documentElement: {dataset: {nativeHost: 'true', hostPlatform: platform}}},
    window: {open: () => assert.fail('the player page must stay')},
    setAppMessage: (text, error) => messages.push([text, Boolean(error)]), t: key => key,
    [platform === 'ios' ? 'BilikaraIosPlatform' : 'BilikaraAndroidPlatform']: opener ? {openQrWebLink: opener} : undefined,
  });
  vm.runInContext(source, context);
  return {context, messages, settled: () => new Promise(resolve => setImmediate(resolve))};
}

for (const platform of ['ios', 'android']) {
  test(`${platform} Host opens web links in the system browser`, async () => {
    const opened = [];
    const {context, messages, settled} = host(platform, async url => { opened.push(url); return {opened: true}; });
    context.openExternalUrl('https://github.com/VZRXS/bilikara/releases');
    await settled();
    assert.deepEqual(opened, ['https://github.com/VZRXS/bilikara/releases']);
    assert.deepEqual(messages, []);
  });

  test(`${platform} Host names the way out when a link cannot open`, async () => {
    for (const opener of [null, async () => ({opened: false}), async () => { throw new Error('native detail'); }]) {
      const {context, messages, settled} = host(platform, opener);
      context.openExternalUrl('https://example.test/');
      await settled();
      assert.deepEqual(messages, [['mobile.externalLinkUnavailable', true]]);
    }
  });

  test(`${platform} Host keeps its own Remote for another device`, async () => {
    const {context, messages} = host(platform, () => assert.fail('it would put this Host into the background'));
    let prevented = false;
    context.openRemoteAccessLink({currentTarget: {href: 'http://192.168.1.2:8080/remote'}, preventDefault() { prevented = true; }});
    assert.equal(prevented, true);
    assert.deepEqual(messages, [['mobile.externalLinkUnavailable', false]]);
  });
}
