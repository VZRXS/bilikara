import {mobileWorkflow} from './ci_workflow_support.mjs';
// These are argument/entry fixtures, not an Apple SDK or signing qualification.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
import {iosBuildNeedsCastMedia, iosCheckInvocation, iosInvocation, iosReleaseVersion} from '../scripts/ios.mjs';

test('only valid release tags set the embedded numeric iOS version', () => {
  assert.equal(iosReleaseVersion({GITHUB_REF_TYPE: 'branch', GITHUB_REF_NAME: 'v0.9.0'}), null);
  for (const tag of ['v0.9.0', 'v0.9.0-preview.3']) assert.equal(iosReleaseVersion({GITHUB_REF_TYPE: 'tag', GITHUB_REF_NAME: tag}), '0.9.0');
  assert.throws(() => iosReleaseVersion({GITHUB_REF_TYPE: 'tag', GITHUB_REF_NAME: 'v0.9.0\ninvalid'}));
});

const apple = {iphoneos: "/fixture/SDK 真机 '$(literal)'", iphonesimulator: '/fixture/Simulator SDK'};
test('ordinary device builds require the cast framework and Simulator builds omit it', () => {
  for (const args of [[], ['--target', 'aarch64'], ['--target=aarch64'], ['-t', 'aarch64']]) {
    assert.equal(iosBuildNeedsCastMedia('build', args), true);
  }
  for (const target of ['aarch64-sim', 'x86_64']) {
    assert.equal(iosBuildNeedsCastMedia('build', ['--target', target]), false);
  }
  assert.equal(iosInvocation('build', [], apple, {}).args.includes('aarch64'), true);
  assert.equal(iosBuildNeedsCastMedia('dev', []), false);
  assert.equal(iosBuildNeedsCastMedia('check', []), false);
  assert.throws(() => iosBuildNeedsCastMedia('build', ['--target', 'aarch64', '--target', 'aarch64-sim']), /separate invocations/);
  assert.throws(() => iosBuildNeedsCastMedia('build', ['--target', 'aarch64', 'aarch64-sim']), /separate invocations/);
});

test('iOS development retains a packaged origin and forwards locked Cargo arguments through Xcode', () => {
  const args = ['--open', '--', '--locked', '--offline'];
  const env = {RUSTUP_TOOLCHAIN: '1.97.0', BINDGEN_EXTRA_CLANG_ARGS: '-DUSER_FLAG=1'};
  const call = iosInvocation('dev', args, apple, env);
  const separator = call.args.indexOf('--');
  assert.ok(call.args.slice(0, separator).includes('--no-dev-server'));
  assert.ok(call.args.slice(separator + 1).includes('--offline'));
  assert.equal(call.args.filter(arg => arg === '--locked').length, 1);
  assert.equal(call.env.RUSTUP_TOOLCHAIN, '1.97.0');
  assert.ok(call.env['BINDGEN_EXTRA_CLANG_ARGS_aarch64-apple-ios'].startsWith('-DUSER_FLAG=1 -isysroot '));
  assert.deepEqual(args, ['--open', '--', '--locked', '--offline']);
  assert.deepEqual(env, {RUSTUP_TOOLCHAIN: '1.97.0', BINDGEN_EXTRA_CLANG_ARGS: '-DUSER_FLAG=1'});
});

test('real Cargo accepts forwarded SDK configuration without shell evaluation or dependency resolution', () => {
  const call = iosInvocation('build', ['--debug', '--no-sign', '--target', 'aarch64-sim'], apple, {});
  assert.ok(!call.args.includes('--no-dev-server'));
  const cargoArgs = call.args.slice(call.args.indexOf('--') + 1);
  const result = spawnSync('cargo', ['metadata', '--manifest-path', 'rust/Cargo.toml', '--format-version', '1', '--no-deps', '--offline', ...cargoArgs],
    {cwd: fileURLToPath(new URL('../', import.meta.url)), encoding: 'utf8', timeout: 30000, maxBuffer: 1024 * 1024});
  assert.equal(result.status, 0, result.stderr);
  assert.equal(JSON.parse(result.stdout).packages[0].name, 'bilikara_rust');
  assert.notEqual(call.env['BINDGEN_EXTRA_CLANG_ARGS_aarch64-apple-ios'], call.env['BINDGEN_EXTRA_CLANG_ARGS_aarch64-apple-ios-sim']);
});

test('the declared source commit reaches the Cargo build that Xcode starts', () => {
  const sha = '0123456789abcdef0123456789abcdef01234567';
  const forwarded = env => iosInvocation('build', [], apple, env).args.filter(arg => /^env\.BILIKARA_/.test(arg));
  assert.deepEqual(forwarded({BILIKARA_SOURCE_COMMIT: sha}), [`env.BILIKARA_SOURCE_COMMIT = "${sha}"`]);
  assert.deepEqual(forwarded({BILIKARA_BUILD_CHECKOUT_COMMIT: sha}), [`env.BILIKARA_BUILD_CHECKOUT_COMMIT = "${sha}"`]);
  assert.deepEqual(forwarded({}), []);
  const cargoArgs = iosInvocation('build', [], apple, {BILIKARA_SOURCE_COMMIT: sha}).args;
  const result = spawnSync('cargo', ['metadata', '--manifest-path', 'rust/Cargo.toml', '--format-version', '1', '--no-deps', '--offline',
    ...cargoArgs.slice(cargoArgs.indexOf('--') + 1)], {cwd: fileURLToPath(new URL('../', import.meta.url)), encoding: 'utf8', timeout: 30000, maxBuffer: 1024 * 1024});
  assert.equal(result.status, 0, result.stderr);
});

test('initialization does not receive build flags; non-Apple hosts fail before invoking Tauri', () => {
  assert.equal(iosInvocation('init', ['--ci'], apple, {}).args.includes('--locked'), false);
  assert.throws(() => iosInvocation('init', ['--', '--locked'], apple, {}));
  if (process.platform === 'darwin') return;
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('../scripts/ios.mjs', import.meta.url)), 'doctor'],
    {encoding: 'utf8', timeout: 30000});
  assert.equal(result.status, 1);
  assert.match(result.stderr, /require macOS with Xcode/);
});

test('CI checks the actual iOS crate with SDK binding arguments and no export/signing invocation', () => {
  const call = iosCheckInvocation(apple, {RUSTUP_TOOLCHAIN: '1.97.0'});
  assert.equal(call.args[0], 'check');
  const manifest = call.args[call.args.indexOf('--manifest-path') + 1];
  assert.equal(path.basename(manifest), 'Cargo.toml');
  assert.equal(path.basename(path.dirname(manifest)), 'src-tauri');
  assert.equal(call.args[call.args.indexOf('--target') + 1], 'aarch64-apple-ios');
  assert.ok(call.args.includes('--locked'));
  assert.ok(call.args.includes('--lib'));
  assert.ok(call.env['BINDGEN_EXTRA_CLANG_ARGS_aarch64-apple-ios'].includes(apple.iphoneos.split("'")[0]));
  assert.ok(!call.args.some(arg => /tauri\.js|--export-method|--no-sign/.test(arg)));
  assert.equal(call.env.RUSTUP_TOOLCHAIN, '1.97.0');
  const workflow = mobileWorkflow;
  const step = workflow.split('- name: Compile iOS application target')[1].split('- name: Validate iOS startup')[0];
  const init = step.indexOf('npm run ios:init -- --skip-targets-install');
  assert.ok(init >= 0 && init < step.indexOf('node scripts/ios.mjs check'),
    'Tauri initializes the iOS manifest feature selection before direct Cargo validation');
});

test('iOS adds the playback and Files frameworks missing from the Tauri project template', () => {
  const config = JSON.parse(readFileSync(new URL('../src-tauri/tauri.ios.conf.json', import.meta.url), 'utf8'));
  const frameworks = config.bundle.iOS.frameworks;
  assert.deepEqual(frameworks, ['AVFAudio', 'AVFoundation', 'AudioToolbox', 'BackgroundTasks', 'CoreMedia', 'CoreVideo', 'UniformTypeIdentifiers']);
  // XcodeGen rejects duplicate SDK dependencies. Tauri supplies these.
  assert.ok(!frameworks.includes('QuartzCore'));
  assert.ok(!frameworks.includes('WebKit'));
});

test('Files simulator cleanup only touches a phone this run created', {skip: process.platform === 'win32'}, () => {
  const script = fileURLToPath(new URL('ios_local_video_simulator/run.sh', import.meta.url));
  const runtime = 'com.apple.CoreSimulator.SimRuntime.iOS-27-0';
  const phone = 'com.apple.CoreSimulator.SimDeviceType.iPhone-17';
  // Source the actual runner with shell functions in place of Apple tools.
  // Even failed creation emits an ID, which must never be used for cleanup.
  const stub = `
    exec 3>&2
    xcrun() {
      echo "$*" >&3
      case "$*" in
        'simctl list devices available --json') echo "$DEVICES";;
        'simctl list runtimes --json') echo "$RUNTIMES";;
        'simctl list devices'|'simctl list runtimes') : ;;
        'simctl create '*) echo temporary; return "$CREATE_STATUS";;
        'simctl shutdown temporary'|'simctl delete temporary') : ;;
        *) return 99;;
      esac
    }
    xcodegen() { test -s Settings.html; }
    xcodebuild() { echo "$*" >&2; return "$TEST_STATUS"; }
    source "$0"
  `;
  for (const [existing, supported, createStatus, testStatus, expected] of [
    [true, true, 0, 0, 0], [true, true, 0, 65, 65],
    [false, true, 0, 0, 0], [false, true, 0, 65, 65],
    [false, true, 4, 0, 4], [false, false, 0, 0, 1],
  ]) {
    const devices = [{isAvailable: true, deviceTypeIdentifier: 'fixture.iPad-Pro', udid: 'tablet'}];
    if (existing) devices.push({isAvailable: true, deviceTypeIdentifier: phone, udid: 'existing'});
    const runtimes = [{isAvailable: supported, identifier: runtime, supportedDeviceTypes: [{identifier: phone}]}];
    const result = spawnSync('bash', ['-c', stub, script], {encoding: 'utf8', env: {
      ...process.env, RUNNER_TEMP: tmpdir(), TEST_STATUS: String(testStatus), CREATE_STATUS: String(createStatus),
      DEVICES: JSON.stringify({devices: {[runtime]: devices}}), RUNTIMES: JSON.stringify({runtimes}),
    }});
    assert.equal(result.status, expected, result.stderr);
    const owns = !existing && supported && !createStatus;
    const calls = result.stderr.split(/\r?\n/);
    assert.deepEqual(calls.filter(s => /^simctl (shutdown|delete) /.test(s)),
      owns ? ['simctl shutdown temporary', 'simctl delete temporary'] : []);
    assert.equal(calls.some(s => s.startsWith('simctl create ')), !existing && supported);
    if (existing || owns) assert.ok(result.stderr.includes('platform=iOS Simulator,id=' + (existing ? 'existing' : 'temporary')));
    if (expected) assert.ok(calls.includes('simctl list runtimes') && calls.includes('simctl list devices'));
  }
});

test('the iOS SDK and simulator both compile the ARC Files adapter from the maintained source', () => {
  const read = path => readFileSync(new URL(path, import.meta.url), 'utf8');
  const build = read('../src-tauri/build.rs');
  assert.match(build, /if target_os == "ios" \{[\s\S]*?\.file\("src\/ios_local_video\/files\.m"\)[\s\S]*?\.flag\("-fobjc-arc"\)[\s\S]*?framework=UniformTypeIdentifiers/);
  const project = read('ios_local_video_simulator/project.yml');
  assert.match(project, /TEST_HOST: .*FilesHost\.app\/FilesHost/);
  assert.match(project, /UIWindowSceneSessionRoleApplication:[\s\S]*?UISceneDelegateClassName: FilesScene/);
  assert.match(read('ios_local_video_simulator/Host.m'), /@implementation FilesScene[\s\S]*?initWithWindowScene:[\s\S]*?UIApplicationMain\(/);
  assert.match(project, /type: bundle\.unit-test/);
  assert.match(project, /src-tauri\/src\/ios_local_video\/files\.m/);
  assert.match(project, /UniformTypeIdentifiers\.framework/);
  assert.match(project, /WebKit\.framework/);
  assert.match(project, /Settings\.html\s+buildPhase: resources/);
  assert.match(read('ios_local_video_simulator/SettingsTests.m'), /addScriptMessageHandler:self name:@"bilikaraLocalVideo"/);
  assert.match(mobileWorkflow, /if: inputs.platform == 'iOS'\s+shell: bash\s+run: bash tests\/ios_local_video_simulator\/run.sh/);
  const runner = read('ios_local_video_simulator/run.sh');
  assert.match(runner, /xcrun simctl list devices available/);
  assert.match(runner, /local-video-picker\.js[\s\S]*?Settings\.js/);
  assert.match(runner, /xcodebuild test[\s\S]*?platform=iOS Simulator/);
  const adapter = read('../src-tauri/src/ios_local_video/files.m');
  assert.match(adapter, /initForOpeningContentTypes:types asCopy:NO/);
  assert.doesNotMatch(adapter, /startDownloadingUbiquitousItem|NSLog|createFileAtPath|copyItemAt/);
  const ffi = read('../src-tauri/src/ios_local_video/native.rs');
  const header = read('../src-tauri/src/ios_local_video/files.h');
  for (const [, name] of ffi.matchAll(/fn (BKLV\w+)\(/g)) {
    assert.ok(header.includes(name + '(') && adapter.includes(name + '('), name);
  }
});

// Source-contract checks; the real iPhoneOS encoder and receiver still need Apple/TV tests.
test('iOS L2 extends the shared mobile codec profile instead of forking Cast Session', () => {
  const ios = readFileSync(new URL('../xtask/src/ios_libav.rs', import.meta.url), 'utf8');
  const shared = readFileSync(new URL('../xtask/src/mobile_libav.rs', import.meta.url), 'utf8');
  const exports = readFileSync(new URL('../media-libav/cast-exports.txt', import.meta.url), 'utf8').trim().split(/\r?\n/);
  assert.match(shared, /--enable-encoder=aac/);
  assert.match(ios, /--enable-encoder=aac,h264_videotoolbox,mpeg2video/);
  assert.match(ios, /--enable-videotoolbox/);
  assert.match(ios, /--enable-hwaccel=h264_videotoolbox/);
  const recipe = readFileSync(new URL('../media-libav/build-ios-cast.sh', import.meta.url), 'utf8');
  assert.match(recipe, /-fobjc-arc .*composite_metal\.m/);
  assert.match(recipe, /"\$work\/composite_metal\.o"/);
  assert.match(recipe, /-framework Metal/);
  for (const symbol of ['bm_l2_info_v1', 'bm_live_l2_v1',
    'bm_video_info_v1', 'bm_video_probe_v1', 'bm_video_split_v1', 'bm_video_frame_v1',
    'bm_local_pcm_open_v1', 'bm_local_pcm_read_v1', 'bm_local_pcm_end_v1', 'bm_local_pcm_close_v1']) {
    assert.ok(exports.includes(symbol), symbol);
  }
  const cast = readFileSync(new URL('../rust-runtime/src/native_host/cast_session/show.rs', import.meta.url), 'utf8');
  assert.match(cast, /TranscodeCodec::Mpeg2/);
});
