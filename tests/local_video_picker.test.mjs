import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const source = await readFile(new URL("../static/local-video-picker.js", import.meta.url), "utf8");
const host = "http://127.0.0.1:4321/";
const file = {name: "晴天.mp4", size: 4096, grant: "grant-1"};
const folder = {name: "Folder", grant: "grant-2"};

function page(kind, url = host, frame = false) {
  const sent = [], events = {}, answers = [];
  const pipe = {postMessage: text => sent.push(JSON.parse(text))};
  const window = {location: new URL(url), addEventListener: (name, run) => { events[name] = run; }};
  window.top = frame ? {} : window;
  if (kind === "android") window.BilikaraHostLocalVideo = pipe;
  if (kind === "ios") window.webkit = {messageHandlers: {bilikaraLocalVideo: pipe}};
  if (kind === "desktop") window.__TAURI__ = {core: {invoke(command, {request}) {
    assert.equal(command, "local_video");
    sent.push({...request});
    return new Promise((resolve, reject) => answers.push({resolve, reject}));
  }}};
  vm.runInNewContext(source, {window});
  function reply(index, data, code) {
    if (kind === "desktop") return code ? answers[index].reject(code) : answers[index].resolve(data);
    const text = JSON.stringify({id: "video-" + (index + 1), ok: !code, data, code});
    if (kind === "android") pipe.onmessage({data: text});
    else events["bilikara:local-video-reply"]({detail: text});
  }
  return {window, sent, reply, events, bridge: window.BilikaraLocalVideoPicker};
}

test("no scripts on Remote pages, no picker in an ordinary browser", async () => {
  assert.equal(page("").bridge, undefined);
  for (const name of ["remote", "controller"]) {
    assert.doesNotMatch(await readFile(new URL("../static/" + name + ".html", import.meta.url), "utf8"), /local-video-picker/);
  }
});

for (const platform of ["android", "ios", "desktop"]) {
  test(platform + " excludes Remote, public pages, frames and untrusted navigation", async () => {
    for (const url of [host + "remote", host + "controller.html", host + "?login", "https://example.org/", "http://192.168.1.1/"]) {
      assert.equal(page(platform, url).bridge, undefined);
    }
    assert.equal(page(platform, host, true).bridge, undefined);
    const {window, bridge, reply} = page(platform);
    const first = bridge.pick("file");
    window.location.pathname = "/remote";
    reply(0, file);
    assert.equal(await first, null);
    await assert.rejects(bridge.pick("folder"), {code:"permission"});
  });

  test(platform + " admits one selection, ignores late replies and retires on Back", async () => {
    const {bridge, sent, events, reply} = page(platform);
    assert.deepEqual(Object.keys(bridge), ["pick"]);
    if (platform !== "desktop") assert.deepEqual(sent.shift(), {op:"document", id:"document"});
    await assert.rejects(bridge.pick("tree"), {code:"invalid_file"});
    const first = bridge.pick("file");
    await assert.rejects(bridge.pick("folder"), {code:"busy"});
    assert.deepEqual(sent, [{op:"pick", kind:"file", ...(platform === "desktop" ? {} : {id:"video-1"})}]);
    events.pagehide();
    assert.equal(await first, null);
    if (platform === "android") assert.equal(sent.at(-1).op, "retire");
    events.pageshow({persisted:true});
    const fresh = bridge.pick("folder");
    reply(0, file);
    reply(1, folder);
    assert.deepEqual({...await fresh}, folder);
    const cancelled = bridge.pick("file");
    reply(2, null);
    assert.equal(await cancelled, null);
    const last = bridge.pick("file");
    reply(3, {...file, token:"private"});
    assert.deepEqual({...await last}, file);
  });

  test(platform + " checks offer kind, opaque ID, safe size and error codes", async () => {
    const {bridge, reply} = page(platform);
    let index = 0;
    for (const [kind, data] of [["file",folder],["folder",file],["file",{...file, size:-1}],
        ["file",{...file, grant:"../path"}],["file",{...file, name:"content://a"}]]) {
      const result = bridge.pick(kind);
      reply(index++, data);
      await assert.rejects(result, {code:"invalid_file"});
    }
    for (const code of ["permission","invalid_file","file_gone","unavailable","busy","too_many_files","overlap","private/path"]) {
      const result = bridge.pick("file");
      reply(index++, null, code);
      await assert.rejects(result, {code:code.includes("/") ? "unavailable" : code, message:""});
    }
  });
}

test("Android obtains lasting read access only through the Host exchange", async () => {
  const read = path => readFile(new URL(`../src-tauri/${path}`, import.meta.url), "utf8");
  const app = "gen/android/app/src/main/java/com/bilikara/app/";
  const [picker, source, rust, manifest, remote] = await Promise.all([
    read(app + "HostLocalVideo.kt"), read(app + "HostLocalVideoSource.kt"), read("src/android_local_video.rs"),
    read("gen/android/app/src/main/AndroidManifest.xml"), read(app + "RemoteModeActivity.kt")]);
  assert.doesNotMatch(picker, /\.take\(|takePersistableUriPermission|\.persist\(|EXTRA_ALLOW_MULTIPLE/);
  assert.match(picker, /!isMainFrame \|\| sourceOrigin != expected/);
  assert.match(source, /@JvmStatic fun persist\(token: String\): Boolean[\s\S]*?source\.take\(/);
  assert.match(rust, /fn persist\(&self, token: &str\)[\s\S]*?"persist",\s*"\(Ljava\/lang\/String;\)Z"/);
  assert.doesNotMatch(manifest, /MANAGE_EXTERNAL_STORAGE|READ_EXTERNAL_STORAGE|READ_MEDIA_VIDEO/);
  assert.doesNotMatch(remote, /HostLocalVideo|BilikaraLocalVideoPicker/);
});

test("Android's failures reach Rust as words that both sides know", async () => {
  const read = path => readFile(new URL(`../src-tauri/${path}`, import.meta.url), "utf8");
  const app = "gen/android/app/src/main/java/com/bilikara/app/";
  const [kotlin, source, rust] = await Promise.all([
    read(`${app}LocalVideoDocuments.kt`), read(`${app}HostLocalVideoSource.kt`), read("src/android_local_video.rs")]);
  const [reads, page] = kotlin.match(/enum class LocalVideoFailure[^{]*\{([\s\S]*?)\n\}/)[1].split("// Only for the page.");
  const words = text => [...text.matchAll(/[A-Z_]+\("([a-z_]+)"\)/g)].map(match => match[1]).sort();
  const table = rust.match(/const FAILURES[^=]*= \[([\s\S]*?)\n\];/)[1];
  assert.deepEqual([...table.matchAll(/\("([a-z_]+)", Failure::\w+\)/g)].map(match => match[1]).sort(), words(reads));
  assert.deepEqual(words(page), ["read_timeout", "too_many_picked", "too_many_sources"]);
  // A position in a list once stood for the word and named another failure.
  assert.doesNotMatch(source, /ordinal/);
});
