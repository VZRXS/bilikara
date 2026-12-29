import { readSourceText as readFileSync } from './frontend_contract_support.mjs';
// Existing frontend checks transferred to node:test; no Python execution.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { existsSync, statSync, globSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { root, runNative } from './desktop_construction_support.mjs';
const ROOT = root;
const __file__ = fileURLToPath(import.meta.url);
import { contains, hasContent, splitOnce, sourceIndex, lastSourceIndex, firstMatch, countValues, iterableValues, concatenate, markupSummary, countOccurrences, lockPackages, splitLimited, paired, subtract, readUniqueJson, words } from './frontend_contract_support.mjs';
async function checked(program, args, cwd) { const result = await runNative(program, args, process.env, 120000, cwd); assert.equal(result.status, 0, result.stdout + result.stderr); return result; }
const TAURI = path.join(ROOT, "src-tauri");

test("Android Host hands the final window to Rust before terminating the process", () => {
  const entry = readFileSync(path.join(TAURI, "src/android.rs"), "utf8");
  const handoff = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/RemoteModeRestart.kt"), "utf8");
  assert.match(entry, /RunEvent::ExitRequested\s*\{\s*code, api,[\s\S]*exit\.requested\(\s*code,\s*\|\| api\.prevent_exit\(\)[\s\S]*spawn_blocking\(move \|\| stop_host_and_exit\(app\)\)/);
  assert.match(entry, /fn exit_android_process\(\) -> !\s*\{[^}]*safe fn _exit[^}]*\}\s*_exit\(0\)/);
  assert.match(entry, /finish_host\(\s*host,[\s\S]*execute_app_state\(AppStateRequest::Shutdown[\s\S]*\|\| exit_android_process\(\)/);
  assert.match(entry, /arm_watchdog\([\s\S]*?DRAIN_TIMEOUT,[\s\S]*?exit_android_process\(\)[\s\S]*?spawn_blocking\(move \|\| stop_host_and_exit\(app\)\)/);
  assert.match(handoff, /message\.what == STOP && stopHandler === handler[\s\S]*activity\.finishAndRemoveTask\(\)/);
  assert.doesNotMatch(handoff, /killProcess|exitProcess/);
  const android = path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app");
  const router = readFileSync(path.join(android, "LaunchRouterActivity.kt"), "utf8");
  const activity = readFileSync(path.join(android, "MainActivity.kt"), "utf8");
  assert.match(router, /class LaunchRouterActivity[\s\S]*?if \(HostRelaunch\.defer\(this\)\) \{ finish\(\); return \}/);
  assert.match(activity, /override fun onDestroy\(\)[\s\S]*?HostRelaunch\.destroyed\(this\)[\s\S]*?super\.onDestroy\(\)/);
  assert.match(handoff, /if \(intent\.action == REOPEN_HOST\) launchAfterDeath\(\) else requestRemoteStop\(binder\)/);
  assert.match(handoff, /if \(!gate\.take\(peer\?\.isBinderAlive != false, isFinishing \|\| isDestroyed\)\) return[\s\S]*?NativeHostActivity::class\.java else RemoteModeActivity::class\.java/);
});

test("Android diagnostic shares outlive Activity shutdown and clipboard previews are sensitive", () => {
  const android = path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app");
  const exports = readFileSync(path.join(android, "HostExports.kt"), "utf8");
  const close = exports.match(/class Diagnostics\b[\s\S]*?fun close\(\)\s*\{([\s\S]*?)\n    \}/)?.[1];
  assert.match(close, /closed = true/);
  assert.doesNotMatch(close, /files\.|revokeUriPermission|\.delete\(/);
  assert.match(exports, /if \(Build\.VERSION\.SDK_INT >= 33\)\s*\{\s*clip\.description\.extras[\s\S]*?putBoolean\(ClipDescription\.EXTRA_IS_SENSITIVE, true\)[\s\S]*?setPrimaryClip\(clip\)/);
});

import { cargoDependencies } from './cargo_manifest_support.mjs';

const AndroidAlphaBootstrapTest = {
async test_scanner_declares_camera_permission_without_requiring_camera_hardware() {
const manifest = readFileSync(path.join(TAURI, "gen/android/app/src/main/AndroidManifest.xml"), "utf8");
const debug = readFileSync(path.join(TAURI, "gen/android/app/src/debug/AndroidManifest.xml"), "utf8");
const permissions = [...manifest.matchAll(/<uses-permission\b[^>]*android:name="([^"]+)"[^>]*\/>/g)].map(match => match[1]);
assert.equal(permissions.filter(name => name === "android.permission.CAMERA").length, 1);
assert.match(manifest, /<uses-feature\b[^>]*android:name="android.hardware.camera"[^>]*android:required="false"[^>]*\/>/);
for (const permission of ["RECORD_AUDIO", "READ_EXTERNAL_STORAGE", "WRITE_EXTERNAL_STORAGE", "READ_MEDIA_IMAGES"]) {
assert.ok(!permissions.includes("android.permission." + permission), "scanner needs no " + permission);
}
assert.doesNotMatch(debug, /<uses-(?:permission|feature)\b/, "debug inherits main camera declarations without overrides");
},
async test_android_links_runtime_without_desktop_launcher() {
let capability, cargo, dependencies, entry, forbidden, source;
cargo = (await cargoDependencies(TAURI)).document;
dependencies = cargo["target"]["cfg(target_os = \"android\")"]["dependencies"];
assert.deepEqual(dependencies["bilikara_runtime"]["path"], "../rust-runtime");
assert.ok(contains("native-host", dependencies["bilikara_runtime"]["features"]));
assert.ok(!contains("tauri-plugin-dialog", cargo["dependencies"]));
assert.ok(!contains("tauri-plugin-clipboard-manager", cargo["dependencies"]));
assert.ok(contains("macos-private-api", cargo["dependencies"]["tauri"]["features"]));
entry = readFileSync(path.join(TAURI, "src/lib.rs"), "utf8");
assert.ok(contains("#[cfg_attr(mobile, tauri::mobile_entry_point)]", entry));
assert.ok(contains(`#[cfg(target_os = "android")]
mod android;`, entry));
source = readFileSync(path.join(TAURI, "src/android.rs"), "utf8");
const sharedStartup = readFileSync(path.join(ROOT, "rust-runtime/src/native_host/mobile.rs"), "utf8");
assert.ok(contains("bilikara_runtime::native_host::mobile::start(", source));
assert.ok(contains("initialize_native_host_for_startup(", sharedStartup));
assert.match(source, new RegExp("app\\s*\\.path\\(\\)\\s*\\.app_data_dir\\(\\)",""));
assert.ok(contains("execute_app_state(AppStateRequest::Snapshot", source));
for (const forbidden of iterableValues(["Command::new", "backend_process::", "execute_app_state_json", "CString"])) {
assert.ok(!contains(forbidden, source));
}
for (const capability of iterableValues(["host_api_ready", "playback_ready"])) {
assert.ok(contains((String(capability) + ": true"), source));
}
assert.ok(contains("persistence_ready: true", source));
assert.ok(contains("stage: \"native-host-alpha\"", source));
assert.ok(contains("if let Some(error) = &bootstrap.error", source));
assert.ok(contains("app.asset_resolver()", source));
assert.ok(contains("super::start_observed(directory, assets, false, None", sharedStartup));
assert.ok(contains("start_diagnosed(directory, assets)", sharedStartup));
assert.ok(sourceIndex(source, ".manage(OnceLock::<AndroidBootstrap>::new())") < sourceIndex(source, ".setup(|app|"));
assert.ok(contains('bootstrap.get().ok_or("android_bootstrap_pending")?',source));
assert.ok(contains(".set(AndroidBootstrap { host, error })", source));
assert.ok(!contains("std::fs::remove", source));
},
async test_bootstrap_ipc_is_local_read_only_and_mobile_scoped() {
let capability, config, desktop, name;
for (const name of iterableValues(["main", "controller"])) {
desktop = JSON.parse(readFileSync(path.join(TAURI, ("capabilities/" + String(name) + ".json")), "utf8"));
assert.deepEqual(new Set((Symbol.iterator in Object(desktop["platforms"]) ? desktop["platforms"] : Object.keys(desktop["platforms"]))), new Set(["windows", "linux", "macOS"]));
}
capability = JSON.parse(readFileSync(path.join(TAURI, "capabilities/android-alpha.json"), "utf8"));
assert.deepEqual(capability["platforms"], ["android"]);
assert.deepEqual(capability["windows"], ["main"]);
assert.deepEqual(capability["permissions"], ["allow-android-alpha-status", "allow-android-webview-diagnostics"]);
assert.ok(hasContent(capability["local"]));
assert.ok(!contains("remote", capability));
config = JSON.parse(readFileSync(path.join(TAURI, "tauri.android.conf.json"), "utf8"));
assert.equal(config["build"]["devUrl"], null);
assert.deepEqual(config["app"]["security"]["capabilities"], ["android-alpha"]);
assert.ok(contains("default-src 'self'", config["app"]["security"]["csp"]));
assert.deepEqual(config["app"]["windows"][0]["url"], "android-alpha.html");
assert.ok(hasContent(config["app"]["windows"][0]["visible"]));
},
async test_android_scopes_cleartext_and_declares_private_network_media_service() {
let activity, build, config, gradle, guard, manifest, security, updater;
config = JSON.parse(readFileSync(path.join(TAURI, "tauri.android.conf.json"), "utf8"));
assert.ok(!contains("version", config));
assert.deepEqual(config["bundle"]["android"]["debugApplicationIdSuffix"], ".alpha");
gradle = readFileSync(path.join(TAURI, "gen/android/app/build.gradle.kts"), "utf8");
assert.ok(contains("applicationIdSuffix = \".alpha\"", gradle));
build = readFileSync(path.join(TAURI, "build.rs"), "utf8");
assert.ok(contains("std::env::var(\"CARGO_CFG_TARGET_OS\").as_deref() == Ok(\"android\")", build));
assert.ok(contains("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384", build));
assert.ok(contains("cargo:rustc-link-arg=-Wl,-z,common-page-size=16384", build));
manifest = readFileSync(path.join(TAURI, "gen/android/app/src/main/AndroidManifest.xml"), "utf8");
assert.ok(contains('android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK',manifest));
assert.match(manifest, /<service[^>]+android:name=".HostMediaPlaybackService"[^>]+android:exported="false"[^>]+android:foregroundServiceType="mediaPlayback\|connectedDevice"/);
assert.ok(!contains('RECEIVE_BOOT_COMPLETED',manifest));
assert.ok(contains("android.permission.REQUEST_INSTALL_PACKAGES", manifest));
updater = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostUpdate.kt"), "utf8");
for (const guard of iterableValues(["BuildConfig.DEBUG", "canRequestPackageInstalls()", "validatePackage(partial)", "candidate.packageName == activity.packageName", "signers(candidate) == expected", "nextCode > oldCode", "Intent.ACTION_VIEW", "digestHex(digest.digest()) == expectedHash"])) {
assert.ok(contains(guard, updater));
}
assert.ok(!contains("PackageInstaller.Session", updater));
assert.ok(!contains("android:usesCleartextTraffic=\"true\"", manifest));
assert.ok(contains("android:allowBackup=\"false\"", manifest));
assert.ok(contains("@xml/network_security_config", manifest));
security = readFileSync(path.join(TAURI, "gen/android/app/src/main/res/xml/network_security_config.xml"), "utf8");
assert.ok(contains("<base-config cleartextTrafficPermitted=\"true\"", security));
const java = path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app");
const policy = readFileSync(path.join(java, "ModeNetworkPolicy.kt"), "utf8");
assert.match(policy, /removeImplicitRules\(\)/);
assert.ok(policy.includes('addBypassRule("http://127.0.0.1").addBypassRule("http://localhost")'));
assert.match(policy,/rules\.addProxyRule\(reject\)\s+target\.proxyBypasses\.forEach \{ rules\.addBypassRule\(it\) \}/);
assert.ok(policy.includes('if (target.isPublic) relays.forEach { rules.addBypassRule(it.bypass) }'));
const target = readFileSync(path.join(java, "RemoteTarget.kt"), "utf8");
assert.ok(target.includes('if (isPublic) listOf("$PUBLIC_ORIGIN:443", "wss://$PUBLIC_HOST:443")'));
assert.ok(target.includes('else listOf("http://$address:$port")'));
const remote = readFileSync(path.join(java, "RemoteModeActivity.kt"), "utf8");
const hook = name => remote.slice(remote.indexOf("override fun " + name)).split("override fun")[1];
assert.match(hook("shouldOverrideUrlLoading"),/target\.allowsDocument\(request.url.toString\(\)\)/);
assert.match(hook("shouldInterceptRequest"),/if \(request.isForMainFrame\) target\.allowsDocument\(request.url.toString\(\)\) else target\.allows\(request.url.toString\(\)\)/);
activity = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/MainActivity.kt"), "utf8");
assert.ok(contains("FLAG_KEEP_SCREEN_ON", activity));
assert.ok(!contains("PARTIAL_WAKE_LOCK", activity));
},
async test_native_window_owns_insets_for_bootstrap_and_host() {
let activity, kind, manifest, source;
activity = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/MainActivity.kt"), "utf8");
assert.ok(contains("HostWindowInsets.install(findViewById(android.R.id.content))", activity));
manifest = readFileSync(path.join(TAURI, "gen/android/app/src/main/AndroidManifest.xml"), "utf8");
assert.ok(contains("android:windowSoftInputMode=\"adjustNothing\"", manifest));
source = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostWindowInsets.kt"), "utf8");
for (const kind of iterableValues(["systemBars", "displayCutout", "ime"])) {
assert.ok(contains(("WindowInsetsCompat.Type." + String(kind) + "()"), source));
}
assert.ok(contains(".setInsets(handled, Insets.NONE)", source));
assert.ok(contains("ViewCompat.requestApplyInsets(content)", source));
assert.ok(contains("publishKeyboard(view, keyboard)", source));
assert.ok(contains("bilikara:ime", source));
// Remote documents have no dock contract: the keyboard shortens their viewport.
assert.match(source, /if \(resizeForKeyboard\) \{\s*view\.setPadding\(safe\.left, safe\.top, safe\.right, safe\.bottom \+ keyboard\)\s*\} else \{/);
assert.ok(contains("HostWindowInsets.install(frame, resizeForKeyboard = true)", readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/RemoteModeActivity.kt"), "utf8")));
},
async test_bootstrap_page_reports_native_success_failure_and_wrong_schema() {
let node, program, result;
node = process.execPath;
if ((!node)) {
assert.fail("Node.js is required to validate the Android bootstrap page");
}
program = `
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const source = fs.readFileSync("static/android-alpha.js", "utf8");
const valid = {schema_version: 3, stage: "native-host-alpha", backend: "rust", revision: 0,
  host_api_ready: true, persistence_ready: true, playback_ready: true, window_controls_ready: true,
  bootstrap_url: "http://127.0.0.1:12345/bootstrap/" + "a".repeat(43)};
async function render(invoke) {
  const nodes = {"bootstrap-status": {textContent: ""}, "bootstrap-details": {hidden: true}};
  let destination = null;
  const context = {URL, AbortController, setTimeout, clearTimeout, navigator: {userAgent: "Chrome/111.0"}, crypto: {getRandomValues() {}}, ResizeObserver: function() {}, CSS: {supports: () => true}, window: {isSecureContext: true, location: {replace: url => {destination = url;}},
    ...(invoke ? {__TAURI__: {core: {invoke}}} : {})},
    document: {getElementById: id => nodes[id], createElement: () => ({inert: false})}};
  await vm.runInNewContext(source, context);
  return {...nodes, destination};
}
(async () => {
  let calls = 0;
  const success = await render(async name => { calls++; assert.equal(name, "android_alpha_status"); return valid; });
  assert.equal(calls, 1);
  assert.equal(success.destination, valid.bootstrap_url);
  assert.match(success["bootstrap-status"].textContent, /^Host 已就绪/);
  assert.ok(!success["bootstrap-status"].textContent.includes("a".repeat(43)));
  let readinessChecks = 0;
  const delayed = await render(async () => ({...valid,window_controls_ready: ++readinessChecks > 1}));
  assert.equal(delayed.destination,valid.bootstrap_url);
  assert.equal(readinessChecks,2);
  for (const invoke of [null, async () => {throw new Error("native failure");},
    async () => ({...valid, backend: "python"}), async () => ({...valid, revision: NaN}),
    async () => ({...valid, schema_version: 1}), async () => ({...valid, persistence_ready: false}),
    async () => ({...valid, stage: "native-bootstrap"}), async () => ({...valid, host_api_ready: false}),
    ...["https://evil.test/bootstrap/", "http://localhost:12345/bootstrap/", "http://127.0.0.1/bootstrap/",
      "http://token@127.0.0.1:12345/bootstrap/", "javascript:"].map(prefix => async () => ({...valid, bootstrap_url: prefix + "a".repeat(43)})),
    async () => ({...valid, bootstrap_url: valid.bootstrap_url + "?leak=1"}),
    async () => ({...valid, bootstrap_url: valid.bootstrap_url + "#leak"})]) {
    const failed = await render(invoke);
    assert.match(failed["bootstrap-status"].textContent, /启动检查失败/);
    assert.equal(failed["bootstrap-details"].hidden, true);
    assert.equal(failed.destination, null);
  }
  const badStorage = await render(async () => {throw "native_storage_invalid: original preserved";});
  assert.match(badStorage["bootstrap-status"].textContent, /native_storage_invalid: original preserved/);
  assert.equal(badStorage["bootstrap-details"].hidden, true);
})().catch(error => {console.error(error); process.exitCode = 1;});
`;
result = (await runNative(node, ["-e", program], process.env, 20 * 1000, ROOT));
assert.deepEqual(result.status, 0, concatenate(result.stdout, result.stderr));
}
};
test("AndroidAlphaBootstrapTest.test_scanner_declares_camera_permission_without_requiring_camera_hardware", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_scanner_declares_camera_permission_without_requiring_camera_hardware(); });

test("AndroidAlphaBootstrapTest.test_android_links_runtime_without_desktop_launcher", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_android_links_runtime_without_desktop_launcher(); });
test("AndroidAlphaBootstrapTest.test_bootstrap_ipc_is_local_read_only_and_mobile_scoped", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_bootstrap_ipc_is_local_read_only_and_mobile_scoped(); });
test("AndroidAlphaBootstrapTest.test_android_scopes_cleartext_and_declares_private_network_media_service", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_android_scopes_cleartext_and_declares_private_network_media_service(); });
test("AndroidAlphaBootstrapTest.test_native_window_owns_insets_for_bootstrap_and_host", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_native_window_owns_insets_for_bootstrap_and_host(); });
test("AndroidAlphaBootstrapTest.test_bootstrap_page_reports_native_success_failure_and_wrong_schema", async () => { const instance = Object.create(AndroidAlphaBootstrapTest); await instance.test_bootstrap_page_reports_native_success_failure_and_wrong_schema(); });

// P7 keeps next's bootstrap/scanner contracts and adds R2 optional-resource gates.
test("Android optional media and cast platform cannot abort Host startup", () => {
  const startup = readFileSync(path.join(TAURI, "src/android.rs"), "utf8");
  for (const call of ["crate::android_cast::initialize(app);", "crate::android_media::initialize(app);"]) {
    assert.ok(startup.includes(call));
  }
  assert.doesNotMatch(startup, /initialize_platform_media\(app\)\?/);
  const media = readFileSync(path.join(ROOT, "rust-runtime/src/native_host/android_media.rs"), "utf8");
  assert.ok(media.includes("probe.cast_mux_available() && probe.live_l1_available()"));
  const service = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostMediaPlayback.kt"), "utf8");
  assert.doesNotMatch(service, /createMulticastLock/);
  assert.ok(service.includes('nativeStopped(reason: Int, lease: Long)'));
  assert.ok(service.includes('nativeThermal(status: Int, headroom: Float, lease: Long)'));
  assert.ok(service.includes('if (mode == 2) acquireLocks() else releaseLocks()'));
  const platform = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostCastPlatform.kt"), "utf8");
  assert.ok(platform.includes('createMulticastLock("bilikara:cast-discovery")'));
  for (const permission of ["ACCESS_NETWORK_STATE", "POST_NOTIFICATIONS"]) {
    assert.ok(readFileSync(path.join(TAURI, "gen/android/app/src/main/AndroidManifest.xml"), "utf8").includes("android.permission." + permission));
  }
});

test("Android export bridge answers only the Host page, like the platform bridge", () => {
  const android = path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app");
  for (const [file, bridge] of [["HostPlatform.kt", "BilikaraHostPlatform"], ["HostExports.kt", "BilikaraHostExport"]]) {
    const source = readFileSync(path.join(android, file), "utf8");
    // Admission is everything between the registration and the first use of the message.
    const admission = source.split(`addWebMessageListener(webView, "${bridge}"`)[1]?.split("message.data")[0] || "";
    assert.match(admission, /!isMainFrame \|\| sourceOrigin != expected/, file);
    assert.match(admission, /val page = Uri\.parse\(webView\.url \?: ""\)\s*if \(page\.scheme != expected\.scheme \|\| page\.authority != expected\.authority \|\|\s*page\.path !in listOf\("\/", "\/index\.html"\)\) return@addWebMessageListener/, file);
  }
});

test("Android cast report sharing remains a fixed Host-only bounded download", () => {
  const bridge = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostPlatform.kt"), "utf8");
  const guard = bridge.indexOf("!isMainFrame || sourceOrigin != expected");
  const action = bridge.indexOf('"share-cast-report"');
  assert.ok(guard >= 0 && action > guard);
  assert.ok(bridge.includes('page.path !in listOf("/", "/index.html")'));
  const exports = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostExports.kt"), "utf8");
  for (const fragment of ['$origin/api/cast/self-test/download', "instanceFollowRedirects = false",
    "4 * 1024 * 1024", "revokeUriPermission", "FLAG_GRANT_READ_URI_PERMISSION", "if (sharing)"]) {
    assert.ok(exports.includes(fragment), fragment);
  }
});

// P7 review N3/N4: one stop-reason table on each side of nativeStopped, in the
// documented order, and no stale MainActivity playback entry point.
test("Android cast stop reasons share one table with Rust and the Host documentation", () => {
  const service = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostMediaPlayback.kt"), "utf8");
  const platform = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostCastPlatform.kt"), "utf8");
  const rust = readFileSync(path.join(ROOT, "rust-runtime/src/cast_platform.rs"), "utf8");
  const names = ["NOTIFICATION", "TASK_REMOVED", "SERVICE_FAILURE", "THERMAL_CRITICAL"];
  const kotlin = Object.fromEntries([...service.matchAll(/const val STOP_([A-Z_]+) = (\d+)/g)].map(m => [m[1], Number(m[2])]));
  const native = Object.fromEntries([...rust.matchAll(/pub const ([A-Z_]+): i32 = (\d+);/g)].map(m => [m[1], Number(m[2])]));
  const expected = Object.fromEntries(names.map((name, index) => [name, index + 1]));
  assert.deepEqual(kotlin, expected);
  assert.deepEqual(native, expected);
  const docs = readFileSync(path.join(ROOT, "docs/android-host.md"), "utf8");
  assert.ok(docs.includes("通知停止、移除任务、服务失败、热状态 CRITICAL 依次上报停止原因 1–4"));
  for (const source of [service, platform]) {
    assert.doesNotMatch(source, /stopOutput\(\d|stopFromPlatform\([^,]+,\s*\d/);
  }
  for (const file of ["native_host/cast_session/mod.rs", "native_host/output_platform.rs"]) {
    const text = readFileSync(path.join(ROOT, "rust-runtime/src", file), "utf8");
    assert.ok(text.includes("stop_reason::is_known(reason)"), file);
    assert.doesNotMatch(text, /matches!\(reason, 1\.\.=4\)/, file);
  }
  const activity = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/MainActivity.kt"), "utf8");
  assert.ok(!activity.includes("updateNetworkPlayback"), "Rust calls HostCastPlatform.updateNetworkPlayback directly");
  assert.ok(platform.includes("fun updateNetworkPlayback(id: Long, mode: Int): Int"));
  assert.doesNotMatch(platform, /stopFromPlatform/);
  assert.match(service, /if \(running != null\)[\s\S]*running\.applyLease\(\)[\s\S]*else if \(!startPending\)/);
  assert.match(service, /onTaskRemoved[\s\S]*stopOutput\(HostMediaPlayback\.STOP_TASK_REMOVED, servedLease\)/);
  assert.match(service, /gate\.end\(lease\)/);
});
test("a swiped task leaves the Host the time to end and to empty its cache", () => {
  const manifest = readFileSync(path.join(TAURI, "gen/android/app/src/main/AndroidManifest.xml"), "utf8");
  const declared = manifest.match(/<service android:name="\.HostEndingService"[^>]*>/)?.[0];
  assert.match(declared, /android:exported="false"/);
  // stopWithTask would end the service before it is told that the task is gone.
  assert.doesNotMatch(declared, /stopWithTask|foregroundServiceType/);
  const source = readFileSync(path.join(TAURI, "gen/android/app/src/main/java/com/bilikara/app/HostEndingService.kt"), "utf8");
  const kept = Number(source.match(/LONGEST_MS = ([\d_]+)L/)[1].replaceAll("_", ""));
  const drain = Number(readFileSync(path.join(TAURI, "src/android_exit.rs"), "utf8").match(/DRAIN_TIMEOUT: Duration = Duration::from_secs\((\d+)\)/)[1]);
  assert.ok(kept > drain * 1000, "the process has to outlive the end of the Host");
});
