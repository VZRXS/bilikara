import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';

// Characterizes how a Remote camera/photo scan is routed: an ordinary web page
// opens on the phone, while RFC 1918 DLNA description addresses (and every
// non-web input) still go to the Host for Rust validation. The decision logic
// is evaluated from the shipped scripts, not copied.
const read=file=>readFileSync(new URL('../static/'+file,import.meta.url),'utf8');
function route(){
 const context={document:{documentElement:{dataset:{}},currentScript:{src:''}},URL,TextEncoder,performance,isSecureContext:true,navigator:{userAgent:''}};
 context.window=context;
 vm.runInNewContext(read('ktv-scanner.js'),context);
 const remote=read('ktv-remote.js');
 const lan=remote.slice(remote.indexOf('  function isLanDescription('),remote.indexOf('  let webResult=null;'));
 const decision=/\n\s*(const web=result\?\.kind==="web"[^;]*;)/.exec(remote)?.[1];
 assert.ok(lan.includes('function isLanDescription')&&decision,'routing sources found');
 return vm.runInNewContext(`${lan}\n(raw=>{const result=window.BilikaraKtvScanner.classify(raw);${decision}return web?.vendor==='lebo'?'handoff':web?'phone':'host';})`,context);
}

test('Remote scan keeps the HTTP and HTTPS descriptions accepted by Rust on the Host',()=>{
 const decide=route();
 for(const url of [
  'http://192.168.1.8:49152/description.xml',
  'HTTP://192.168.1.8:49152/description.xml',
  'http://192.168.1.8:80/description.xml',
  'http://10.0.0.2:8080',
  'http://172.16.0.2:1400/xml/device_description.xml',
  'http://172.31.255.254:9197/dmr',
  'http://192.168.1.8/description.xml',
  'https://192.168.1.8:8443/description.xml',
  'https://192.168.1.8/description.xml',
  'http://192.168.1.8/path%3F%23.xml',
  'https://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=fixture',
 ])assert.equal(decide(url),'host',url);
 for(const url of [
  'https://example.invalid/scan?q=1',
  'http://8.8.8.8:8080/description.xml',
  'http://127.0.0.1:8080/description.xml',
  'http://172.32.0.2:8080/description.xml',
  'http://192.168.1.8.evil.example:80/description.xml',
  'http://tv.local:8080/description.xml',
  'http://[fd00::1]:49152/description.xml',
  'http://[fe80::1]:49152/description.xml',
  'http://169.254.1.2:8200/description.xml',
  'http://100.64.0.2:8200/description.xml',
  'http://192.168.1.8:8200/description.xml?view=1',
  'http://192.168.1.8:8200/description.xml?',
  'http://192.168.1.8:8200/description.xml#info',
  'http://192.168.1.8:8200/description.xml#',
  'http://192.168.1.8:8200/'+'图'.repeat(1400),
  'https://www.hpplay.cn/cast',
 ])assert.equal(decide(url),'phone',url);
 assert.equal(decide('https://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?scene=fixture'),'handoff');
});

test('Remote scan never opens script, data, file, intent or credentialed URLs on the phone',()=>{
 const decide=route();
 for(const url of [
  'javascript:alert(1)','JavaScript:alert(1)','data:text/html,<b>x</b>','file:///etc/passwd',
  'intent://scan#Intent;scheme=http;end','blob:https://example.invalid/x','content://media/1',
  'http://user:secret@192.168.1.8:80/description.xml','http://192.168.1.8:80@evil.example/',
  'http://192.168.1.8:80.evil.example/','lelink://cast?x=1','http://192.168.001.008:80/description.xml','192.168.1.8:49152/description.xml',
 ])assert.equal(decide(url),'host',url);
});
