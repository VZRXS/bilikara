"""Parse the actual packaged iOS overrides, independently of YAML/source checks."""
import hashlib
import io
import plistlib
import re
import struct
import tempfile
import zipfile
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import verify_ios_unsigned as ipa_verifier


class IosManifestTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.manifest = plistlib.loads(
            (Path(__file__).resolve().parents[1] / "src-tauri/Info.ios.plist").read_bytes()
        )

    def test_phone_declares_fullscreen_landscape_while_ipad_retains_multitasking_orientations(self):
        self.assertEqual(self.manifest["UISupportedInterfaceOrientations"], [
            "UIInterfaceOrientationPortrait",
            "UIInterfaceOrientationLandscapeLeft",
            "UIInterfaceOrientationLandscapeRight",
        ])
        tablet = self.manifest["UISupportedInterfaceOrientations~ipad"]
        self.assertEqual(len(tablet), 4)
        self.assertEqual(set(tablet), {
            "UIInterfaceOrientationPortrait", "UIInterfaceOrientationPortraitUpsideDown",
            "UIInterfaceOrientationLandscapeLeft", "UIInterfaceOrientationLandscapeRight",
        })
        self.assertFalse(self.manifest.get("UIRequiresFullScreen", False))

    def test_single_host_and_external_scenes_have_explicit_native_delegates(self):
        manifest = self.manifest["UIApplicationSceneManifest"]
        self.assertIs(manifest["UIApplicationSupportsMultipleScenes"], False)
        configs = manifest["UISceneConfigurations"]
        expected = {
            "UIWindowSceneSessionRoleApplication": "Host",
            "UIWindowSceneSessionRoleExternalDisplayNonInteractive": "Audience",
            "UIWindowSceneSessionRoleExternalDisplay": "Audience",
        }
        self.assertEqual(set(configs), set(expected))
        for role, name in expected.items():
            self.assertEqual(configs[role], [{
                "UISceneConfigurationName": name,
                "UISceneDelegateClassName": "TaoSceneDelegate",
            }])

    def test_scanning_requests_camera_without_recording_and_only_sound_runs_in_the_background(self):
        self.assertTrue(self.manifest["NSCameraUsageDescription"].strip())
        self.assertNotIn("NSMicrophoneUsageDescription", self.manifest)
        # A locked phone plays its song on; nothing else runs in the background.
        self.assertEqual(self.manifest["UIBackgroundModes"], ["audio"])
        self.assertEqual(self.manifest["CFBundleDisplayName"], "bilikara")


class IosCastPackagingTests(unittest.TestCase):
    # Synthetic Mach-O and source bytes exercise the package gate. Apple CI
    # still supplies a real binary, objdump, original source and signature.
    def verify_fixture(self, *, signed=False, expects_signed=False, dependency=None,
                       omit_export=False, tamper_kit=False, omit_encoder=False):
        def load_command(kind, name):
            body = name.encode() + b"\0"
            body += b"\0" * ((-len(body)) % 8)
            return struct.pack("<6I", kind, len(body) + 24, 24, 0, 0, 0) + body

        commands = [
            struct.pack("<6I", 0x32, 24, 2, 0x000f0000, 0x001b0000, 0),
            load_command(0xd, "@rpath/BilikaraMedia.framework/BilikaraMedia"),
            load_command(0xc, dependency or "/usr/lib/libSystem.B.dylib"),
        ]
        if signed:
            commands.append(struct.pack("<4I", 0x1d, 16, 0, 0))
        binary = struct.pack("<8I", 0xfeedfacf, 0x100000c, 0, 6, len(commands),
                             sum(map(len, commands)), 0, 0) + b"".join(commands)
        source = b"fixture original source"
        source_sha = hashlib.sha256(source).hexdigest()
        kit = io.BytesIO()
        with zipfile.ZipFile(kit, 'w') as archive:
            archive.writestr('source/ffmpeg-9.0.1.tar.xz', source)
            for name in ('source/ffmpeg-9.0.1.tar.xz.asc', 'source/ffmpeg-devel.asc', 'records/config.h',
                         'media-libav/probe.c', 'media-libav/cast_mux.c', 'media-libav/live_audio.c',
                         'media-libav/stretch.cpp', 'media-libav/signalsmith/sources.json',
                         'media-libav/build-ios-cast.sh', 'media-libav/cast-exports.txt', 'xtask/src/ios_libav.rs',
                         'xtask/src/mobile_libav.rs', 'xtask/Cargo.lock', 'REBUILD-IOS.md'):
                archive.writestr(name, 'fixture')
            features = ['H264_DECODER', 'MOV_DEMUXER', 'MPEGTS_MUXER', 'FLAC_DECODER',
                        'H264_VIDEOTOOLBOX_ENCODER', 'MPEG2VIDEO_ENCODER']
            if not omit_encoder:
                features.append('AAC_ENCODER')
            archive.writestr('records/config_components.h', '\n'.join(f'#define CONFIG_{name} 1' for name in features))
        framework = 'Payload/bilikara.app/' + ipa_verifier.CAST_FRAMEWORK
        symbols = sorted(ipa_verifier.CAST_EXPORTS - ({'_bm_live_l1_v1'} if omit_export else set()))

        def objdump(*args, stdout, **kwargs):
            stdout.write(''.join(f'0x00000001 {symbol}\n' for symbol in symbols).encode())
            return ipa_verifier.subprocess.CompletedProcess(args, 0)

        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / 'app.ipa'
            with zipfile.ZipFile(path, 'w') as ipa:
                ipa.writestr(framework + 'BilikaraMedia', binary)
                ipa.writestr(framework + 'Info.plist', plistlib.dumps(dict(
                    CFBundleExecutable='BilikaraMedia', CFBundlePackageType='FMWK',
                    CFBundleSupportedPlatforms=['iPhoneOS'])))
                for name in ('COPYING.LGPLv2.1', 'LICENSE.md', 'Signalsmith-Stretch.txt', 'Signalsmith-Linear.txt'):
                    ipa.writestr(framework + 'Licenses/' + name, 'fixture')
                kit_digest = '0' * 64 if tamper_kit else hashlib.sha256(kit.getvalue()).hexdigest()
                ipa.writestr(framework + 'Licenses/libav-source.txt',
                             f'Original FFmpeg source SHA-256: {source_sha}\nSource kit SHA-256: {kit_digest}\n')
                ipa.writestr(framework + 'Licenses/' + ipa_verifier.CAST_SOURCE_KIT, kit.getvalue())
            with patch.object(ipa_verifier, 'CAST_SOURCE_SHA', source_sha), patch.object(
                ipa_verifier.subprocess, 'run', side_effect=objdump
            ):
                # Native absolute path: '/fixture/...' is drive-relative on Windows.
                objdump_path = Path(temporary) / 'llvm-objdump'
                return ipa_verifier.verify_cast_ipa(path, str(objdump_path), expects_signed)

    def test_signed_and_unsigned_share_the_framework_gate(self):
        self.assertTrue(self.verify_fixture()['exports_checked'])
        self.assertTrue(self.verify_fixture(signed=True, expects_signed=True)['exports_checked'])
        with self.assertRaisesRegex(ValueError, 'has a code signature'):
            self.verify_fixture(signed=True)
        with self.assertRaisesRegex(ValueError, 'lacks a code signature'):
            self.verify_fixture(expects_signed=True)

    def test_the_gate_admits_exactly_the_frameworks_that_the_build_links(self):
        recipe = (Path(__file__).resolve().parents[1] / 'media-libav/build-ios-cast.sh').read_text(encoding='utf-8')
        linked = {f'/System/Library/Frameworks/{name}.framework/{name}'
                  for name in re.findall(r'-framework (\w+)', recipe)}
        self.assertEqual(linked, {name for name in ipa_verifier.CAST_SYSTEM_LIBRARIES if '.framework/' in name})
        for name in ipa_verifier.CAST_SYSTEM_LIBRARIES:
            self.assertTrue(self.verify_fixture(dependency=name)['exports_checked'])

    def test_missing_codec_export_wrong_dependency_and_tampered_kit_fail_closed(self):
        for arguments, message in (
            ({'omit_export': True}, 'Missing L0/L1'),
            ({'dependency': '@rpath/libavcodec.dylib'}, 'Unexpected cast companion dependency: @rpath/libavcodec.dylib'),
            ({'tamper_kit': True}, 'source kit binding mismatch'),
            ({'omit_encoder': True}, 'AAC_ENCODER'),
        ):
            with self.subTest(arguments), self.assertRaisesRegex(ValueError, message):
                self.verify_fixture(**arguments)


if __name__ == "__main__":
    unittest.main()
