// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// iOS development entry. Apple SDK discovery belongs to build tooling, not the
// application Runtime. Never fabricate a team, signer, SDK or signing result.
import { spawnSync, spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {configureIosAssetCompilation, prepareIosBranding, verifyIconSources} from './ios-branding.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export function iosReleaseVersion(env) {
  if (env.GITHUB_REF_TYPE !== 'tag') return null;
  const match = /^v(\d+\.\d+\.\d+)(?:-preview\.\d+)?$/.exec(env.GITHUB_REF_NAME ?? '');
  if (!match) throw new Error('Invalid iOS release tag');
  return match[1];
}
function probe(command, args) {
  const result = spawnSync(command, args, {cwd: root, encoding: 'utf8', timeout: 30000, maxBuffer: 1024 * 1024});
  if (result.error || result.status !== 0) throw new Error(`${command} unavailable or failed`);
  return result.stdout.trim();
}

function appleEnvironment() {
  if (process.platform !== 'darwin') throw new Error('iOS builds require macOS with Xcode and the iPhoneOS/iPhoneSimulator SDKs. Rust targets alone are insufficient.');
  return {
    xcode: probe('xcodebuild', ['-version']),
    iphoneos: probe('xcrun', ['--sdk', 'iphoneos', '--show-sdk-path']),
    iphonesimulator: probe('xcrun', ['--sdk', 'iphonesimulator', '--show-sdk-path']),
  };
}

export function iosInvocation(action, args, apple, inherited = process.env) {
  const env = {...inherited};
  const cargoConfig = [];
  for (const [target, sdk] of [
    ['aarch64-apple-ios', apple.iphoneos],
    ['aarch64-apple-ios-sim', apple.iphonesimulator],
    ['x86_64-apple-ios', apple.iphonesimulator],
  ]) {
    // bindgen parses this value with shell_words, but no shell executes it.
    const quote = value => `'${value.replaceAll("'", "'\\''")}'`;
    const key = `BINDGEN_EXTRA_CLANG_ARGS_${target}`;
    const previous = env[key] ?? env[key.replaceAll('-', '_')] ?? env.BINDGEN_EXTRA_CLANG_ARGS ?? '';
    env[key] = `${previous} -isysroot ${quote(sdk)}`.trim();
    // Tauri forwards Cargo arguments to the Xcode build phase, whereas its
    // saved environment only includes selected prefixes. Keep SDK binding
    // available when Xcode is opened as a separate GUI process, too.
    cargoConfig.push('--config', `env.${JSON.stringify(key)}.value = ${JSON.stringify(env[key])}`,
      '--config', `env.${JSON.stringify(key)}.force = true`);
  }
  // The Xcode build phase loses these for the same reason, and the application
  // would then record a packaging branch instead of its declared source.
  for (const key of ['BILIKARA_SOURCE_COMMIT', 'BILIKARA_BUILD_CHECKOUT_COMMIT']) {
    if (env[key] !== undefined) cargoConfig.push('--config', `env.${key} = ${JSON.stringify(env[key])}`);
  }
  const separator = args.indexOf('--');
  const tauriArgs = separator < 0 ? [...args] : args.slice(0, separator);
  const cargoArgs = separator < 0 ? [] : args.slice(separator + 1);
  if (action === 'dev' && !tauriArgs.includes('--no-dev-server')) {
    // The startup credential is available only to packaged local assets.
    // Tauri's built-in LAN development server would change that origin and
    // prevent the independent Host from resolving its embedded resources.
    tauriArgs.push('--no-dev-server');
  }
  if (iosBuildNeedsCastMedia(action, args) && !iosBuildTargets(args).length) {
    tauriArgs.push('--target', 'aarch64');
  }
  if (action !== 'init') {
    if (!cargoArgs.includes('--locked')) cargoArgs.push('--locked');
    tauriArgs.push('--', ...cargoArgs, ...cargoConfig);
  } else if (separator >= 0) {
    throw new Error('ios init does not accept Cargo build arguments');
  }
  return {args: [path.join(root, 'node_modules/@tauri-apps/cli/tauri.js'), 'ios', action, ...tauriArgs], env};
}

// PR checks compile the actual iOS Rust application without exporting an IPA
// or invoking signing. Device linking/installability still belongs to Bundle.
export function iosCheckInvocation(apple, inherited = process.env) {
  const build = iosInvocation('build', [], apple, inherited);
  return {args: ['check', '--manifest-path', path.join(root, 'src-tauri/Cargo.toml'),
    '--lib', '--target', 'aarch64-apple-ios', ...build.args.slice(build.args.indexOf('--') + 1)], env: build.env};
}

function iosAppArgs(args) {
  const separator = args.indexOf('--');
  return separator < 0 ? args : args.slice(0, separator);
}

function iosBuildTargets(args) {
  const appArgs = iosAppArgs(args);
  return appArgs.flatMap((arg, index) => {
    if (arg === '--target' || arg === '-t') {
      const targets = [];
      for (const next of appArgs.slice(index + 1)) {
        if (next.startsWith('-')) break;
        targets.push(next);
      }
      if (!targets.length) throw new Error('Missing iOS build target.');
      return targets;
    }
    if (arg.startsWith('--target=')) return [arg.slice('--target='.length)];
    return [];
  });
}

export function iosBuildNeedsCastMedia(action, args) {
  if (action !== 'build') return false;
  const targets = iosBuildTargets(args);
  const device = targets.length === 0 || targets.some(target => !['aarch64-sim', 'x86_64'].includes(target));
  if (device && targets.length > 1) throw new Error('Build iPhoneOS and Simulator in separate invocations.');
  return device;
}

function buildCastFramework(directory) {
  const framework = path.join(directory, 'BilikaraMedia.framework');
  const args = ['run', '--manifest-path', path.join(root, 'xtask/Cargo.toml'), '--locked',
    '--target', 'host-tuple', '--', 'ios-libav', '--out', framework];
  if (process.env.BILIKARA_LIBAV_SOURCE_DIR) {
    args.push('--source-dir', path.resolve(process.env.BILIKARA_LIBAV_SOURCE_DIR));
  }
  const build = spawnSync('cargo', args, {cwd: root, stdio: 'inherit', timeout: 4200000});
  if (build.error || build.status !== 0) throw new Error('iOS cast companion construction failed; check Xcode, GnuPG and the pinned FFmpeg source.');
  return framework;
}

function main() {
  const [action = 'doctor', ...args] = process.argv.slice(2);
  let mediaDirectory;
  const cleanup = () => {
    if (mediaDirectory) rmSync(mediaDirectory, {recursive: true, force: true});
  };
  try {
    if (action === 'release-version' && args.length === 0) {
      const version = iosReleaseVersion(process.env);
      if (version) {
        const file = path.join(root, 'src-tauri/tauri.conf.json');
        const config = JSON.parse(readFileSync(file, 'utf8'));
        config.version = version;
        writeFileSync(file, JSON.stringify(config, null, 2) + '\n');
      }
      return;
    }
    if (!['doctor', 'init', 'dev', 'build', 'check'].includes(action)) throw new Error('Usage: node scripts/ios.mjs doctor|init|dev|build|check [Tauri arguments]');
    const apple = appleEnvironment();
    if (action === 'doctor') {
      console.log(JSON.stringify({schema_version: 1, platform: process.platform, node: process.version,
        rust: probe('rustc', ['--version']), targets: probe('rustup', ['target', 'list', '--installed']).split('\n'),
        xcode: apple.xcode, sdks_available: ['iphoneos', 'iphonesimulator'],
        signing: 'not_checked', device: 'not_checked', playback: 'unverified'}, null, 2));
    } else {
      if (action === 'check' && args.length) throw new Error('ios check does not accept extra arguments');
      verifyIconSources();
      if (['dev', 'build'].includes(action)) {
        let framework = null;
        if (iosBuildNeedsCastMedia(action, args)) {
          mediaDirectory = mkdtempSync(path.join(tmpdir(), 'bilikara-ios-media-'));
          framework = buildCastFramework(mediaDirectory);
        }
        prepareIosBranding();
        configureIosAssetCompilation(root, undefined, framework, !iosAppArgs(args).includes('--no-sign'));
      }
      const invocation = action === 'check' ? iosCheckInvocation(apple) : iosInvocation(action, args, apple);
      const child = spawn(action === 'check' ? 'cargo' : process.execPath, invocation.args,
        {cwd: root, env: invocation.env, stdio: 'inherit'});
      child.once('error', () => { cleanup(); console.error('Tauri iOS CLI could not start; run npm ci first.'); process.exitCode = 1; });
      child.once('exit', code => {
        cleanup();
        process.exitCode = code ?? 1;
        if (code === 0 && action === 'init') {
          try {prepareIosBranding(); configureIosAssetCompilation();}
          catch {console.error('iOS branding preparation failed; check the AppIcon catalog and run npm run ios:init again.'); process.exitCode = 1;}
        }
      });
    }
  } catch (error) {
    cleanup();
    console.error(error.message);
    process.exitCode = 1;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === path.resolve(process.argv[1])) main();
