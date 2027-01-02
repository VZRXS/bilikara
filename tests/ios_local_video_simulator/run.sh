#!/usr/bin/env bash
# An isolated XCTest app. No signing identity, provider, or device-only
# media companion is needed to exercise the production Foundation adapter.
set -euo pipefail
cd "$(dirname "$0")"
work="$(mktemp -d "$RUNNER_TEMP/bilikara-files.XXXXXXXX")"
created=""
cleanup() {
  local status=$?
  if (( status != 0 )); then
    xcrun simctl list runtimes >&2 || true
    xcrun simctl list devices >&2 || true
  fi
  if [[ -n "$created" ]]; then
    xcrun simctl shutdown "$created" 2>/dev/null || true
    xcrun simctl delete "$created" || { (( status != 0 )) || status=1; }
  fi
  rm -rf -- "$work"
  exit "$status"
}
trap cleanup EXIT

device="$(xcrun simctl list devices available --json | node -e '
  const {devices} = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
  const phone = Object.keys(devices)
    .filter(id => id.includes(".SimRuntime.iOS-"))
    .sort((a, b) => b.localeCompare(a, "en", {numeric: true}))
    .flatMap(id => devices[id])
    .find(d => d.isAvailable && d.deviceTypeIdentifier?.includes(".iPhone-"));
  if (phone) process.stdout.write(phone.udid);
')"
if [[ -z "$device" ]]; then
  # A runner can have an iOS runtime but no registered iPhone. Use only
  # a device type supported by the installed runtime. Never install an SDK.
  pair="$(xcrun simctl list runtimes --json | node -e '
    const {runtimes} = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
    const match = runtimes
      .filter(r => r.isAvailable && r.identifier.includes(".SimRuntime.iOS-"))
      .sort((a, b) => b.identifier.localeCompare(a.identifier, "en", {numeric: true}))
      .map(r => [r.identifier, r.supportedDeviceTypes?.find(t => t.identifier?.includes(".iPhone-"))])
      .find(([, type]) => type);
    if (!match) throw Error("The selected Xcode needs an installed iOS runtime supporting an iPhone");
    process.stdout.write(match[1].identifier + " " + match[0]);
  ')"
  read -r type runtime <<< "$pair"
  device="$(xcrun simctl create "BilikaraFiles-$$" "$type" "$runtime")"
  # Set ownership only after create succeeds. Existing phones never enter
  # this branch, including when test execution fails.
  created="$device"
fi
mkdir -p "$work/tests/ios_local_video_simulator" "$work/src-tauri/src/ios_local_video"
cp project.yml Host.m FilesTests.m SettingsTests.m "$work/tests/ios_local_video_simulator/"
cp ../../src-tauri/src/ios_local_video/files.{h,m} "$work/src-tauri/src/ios_local_video/"
# Keep the page's real bridge in the test bundle. No network or generated
# app project is involved in this WKWebView.
node - "$work/tests/ios_local_video_simulator/Settings.html" <<'NODE'
const fs = require('node:fs');
const read = name => fs.readFileSync(name, 'utf8');
const scripts = [read('../../static/local-video-picker.js'), read('Settings.js')];
fs.writeFileSync(process.argv[2], '<!doctype html><meta charset="utf-8">' +
  '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'unsafe-inline\'">' +
  scripts.map(s => '<script>' + s + '</script>').join(''));
NODE
cd "$work/tests/ios_local_video_simulator"
xcodegen generate --spec project.yml
xcodebuild test -project BilikaraFiles.xcodeproj -scheme BilikaraFiles \
  -destination "platform=iOS Simulator,id=$device" -parallel-testing-enabled NO \
  -derivedDataPath "$work/derived"
