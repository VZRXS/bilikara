"""Bounded, read-only IPA verification for release transport (not app code).

No extraction onto archive-controlled paths. The sole output is the original
IPA byte stream, written exclusively after all outer/inner entries pass.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import plistlib
import re
import stat
import struct
import subprocess
import sys
import tempfile
import zipfile


CAST_FRAMEWORK = 'Frameworks/BilikaraMedia.framework/'
CAST_EXECUTABLE = 'BilikaraMedia'
CAST_SOURCE_SHA = 'cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635'
CAST_SOURCE_KIT = 'BilikaraMedia-source-kit.zip'
CAST_EXPORTS = {'_' + name for name in
                (Path(__file__).resolve().parents[1] / 'media-libav/cast-exports.txt').read_text().splitlines()}
CAST_SYSTEM_LIBRARIES = {
    '/usr/lib/libSystem.B.dylib', '/usr/lib/libc++.1.dylib', '/usr/lib/libobjc.A.dylib',
    '/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation',
    '/System/Library/Frameworks/CoreMedia.framework/CoreMedia',
    '/System/Library/Frameworks/CoreVideo.framework/CoreVideo',
    '/System/Library/Frameworks/Foundation.framework/Foundation',
    '/System/Library/Frameworks/Metal.framework/Metal',
    '/System/Library/Frameworks/VideoToolbox.framework/VideoToolbox',
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def checked_zip(source, limit, count):
    archive = zipfile.ZipFile(source)
    entries = archive.infolist()
    require(0 < len(entries) <= count, 'Unexpected ZIP entry count')
    names = set()
    total = 0
    for entry in entries:
        name = entry.filename
        require(name and name == entry.orig_filename and '\\' not in name
                and not re.search(r'[\x00-\x1f\x7f:]', name)
                and not name.startswith('/')
                and all(part not in ('', '.', '..') for part in name.rstrip('/').split('/')),
                'Unsafe ZIP path')
        require(name.casefold() not in names, 'Duplicate ZIP path')
        names.add(name.casefold())
        mode = entry.external_attr >> 16
        require(stat.S_IFMT(mode) in (0, stat.S_IFREG, stat.S_IFDIR), 'Unsafe ZIP entry type')
        require(not entry.flag_bits & 1 and entry.compress_type in (0, 8), 'Unsupported ZIP entry')
        total += entry.file_size
        require(total <= limit and entry.file_size <= limit, 'ZIP expansion limit')
        require(entry.file_size <= max(1024 * 1024, entry.compress_size * 1000), 'ZIP expansion ratio')
        # Reading every member also verifies CRCs and local/central-name agreement.
        with archive.open(entry) as stream:
            size = 0
            while block := stream.read(1024 * 1024):
                size += len(block)
                require(size <= entry.file_size, 'ZIP entry size overflow')
            require(size == entry.file_size, 'ZIP entry size mismatch')
    return archive


def macho(data, file_type=2, signed=False):
    require(len(data) >= 32, 'Truncated Mach-O')
    magic, cpu, _, filetype, commands, length, _, _ = struct.unpack_from('<8I', data)
    require(magic == 0xfeedfacf and cpu == 0x100000c and filetype == file_type,
            'Expected thin ARM64 Mach-O ' + ('executable' if file_type == 2 else 'dynamic library'))
    require(commands <= 1000 and 32 + length <= len(data), 'Invalid Mach-O commands')
    offset = 32
    platforms = []
    load_commands = []
    for _ in range(commands):
        require(offset + 8 <= 32 + length, 'Truncated Mach-O command')
        command, size = struct.unpack_from('<2I', data, offset)
        require(size >= 8 and offset + size <= 32 + length, 'Invalid Mach-O command size')
        require(signed or command != 0x1d, 'IPA executable has a code signature')
        load_commands.append((command, memoryview(data)[offset:offset + size]))
        if command == 0x32:
            require(size >= 24, 'Truncated build platform')
            platforms.append(struct.unpack_from('<I', data, offset + 8)[0])
        offset += size
    require(offset == 32 + length and platforms == [2], 'Expected iOS device platform, not Simulator')
    require(not signed or sum(kind == 0x1d for kind, _ in load_commands) == 1,
            'Signed framework lacks a code signature')
    return load_commands


def dylib_name(command):
    require(len(command) >= 24, 'Truncated dylib load command')
    start, = struct.unpack_from('<I', command, 8)
    require(24 <= start < len(command), 'Invalid dylib name offset')
    name, terminator, _ = bytes(command[start:]).partition(b'\x00')
    require(terminator and name, 'Unterminated dylib name')
    return name.decode('ascii')


def verify_cast_source(ipa, licenses):
    files = {'COPYING.LGPLv2.1', 'LICENSE.md', 'Signalsmith-Stretch.txt',
             'Signalsmith-Linear.txt', 'libav-source.txt', CAST_SOURCE_KIT}
    require({licenses + name for name in files} <= set(ipa.namelist()),
            'Incomplete iOS cast companion licenses/source')
    for name in files - {CAST_SOURCE_KIT}:
        require(0 < ipa.getinfo(licenses + name).file_size <= 65536, 'Invalid companion license size')
    require(0 < ipa.getinfo(licenses + CAST_SOURCE_KIT).file_size <= 32 * 1024 ** 2, 'Invalid source kit size')
    blob = ipa.read(licenses + CAST_SOURCE_KIT)
    digest = hashlib.sha256(blob).hexdigest()
    notice = ipa.read(licenses + 'libav-source.txt').decode('utf-8').splitlines()
    require(f'Source kit SHA-256: {digest}' in notice and
            f'Original FFmpeg source SHA-256: {CAST_SOURCE_SHA}' in notice, 'iOS cast source kit binding mismatch')
    with checked_zip(io.BytesIO(blob), 64 * 1024 ** 2, 4000) as kit:
        archive = 'source/ffmpeg-9.0.1.tar.xz'
        required = {archive, archive + '.asc', 'source/ffmpeg-devel.asc', 'records/config.h',
                    'records/config_components.h', 'media-libav/probe.c', 'media-libav/cast_mux.c',
                    'media-libav/live_audio.c', 'media-libav/stretch.cpp', 'media-libav/signalsmith/sources.json',
                    'media-libav/build-ios-cast.sh', 'media-libav/cast-exports.txt', 'xtask/src/ios_libav.rs', 'xtask/src/mobile_libav.rs',
                    'xtask/Cargo.lock', 'REBUILD-IOS.md'}
        require(required <= set(kit.namelist()) and all(kit.getinfo(name).file_size > 0 for name in required),
                'Incomplete iOS cast rebuild kit')
        require(hashlib.sha256(kit.read(archive)).hexdigest() == CAST_SOURCE_SHA, 'Unexpected FFmpeg source archive')
        for feature in ('AAC_ENCODER', 'H264_VIDEOTOOLBOX_ENCODER', 'MPEG2VIDEO_ENCODER',
                        'H264_DECODER', 'MOV_DEMUXER', 'MPEGTS_MUXER', 'FLAC_DECODER'):
            require(f'#define CONFIG_{feature} 1'.encode() in kit.read('records/config_components.h').splitlines(),
                    f'Missing native iOS cast build capability: {feature}')
    return digest


def verify_cast_companion(ipa, app, temporary, objdump=None, signed=False):
    framework = app + CAST_FRAMEWORK
    binary = framework + CAST_EXECUTABLE
    plist_path = framework + 'Info.plist'
    names = set(ipa.namelist())
    require({binary, plist_path} <= names, 'Missing iOS cast companion framework')
    require(ipa.getinfo(plist_path).file_size <= 1024 * 1024, 'Oversized companion plist')
    require(ipa.getinfo(binary).file_size <= 32 * 1024 ** 2, 'Oversized companion binary')
    plist = plistlib.loads(ipa.read(plist_path))
    require(plist.get('CFBundleExecutable') == CAST_EXECUTABLE
            and plist.get('CFBundlePackageType') == 'FMWK'
            and plist.get('CFBundleSupportedPlatforms') == ['iPhoneOS'], 'Invalid cast companion plist')
    data = ipa.read(binary)
    commands = macho(data, file_type=6, signed=signed)
    ids = [dylib_name(command) for kind, command in commands if kind == 0xd]
    require(ids == ['@rpath/BilikaraMedia.framework/BilikaraMedia'], 'Invalid cast companion install name')
    for kind, command in commands:
        require(kind not in (0xe, 0x8000001c, 0x8000001f, 0x20, 0x80000023),
                'Unexpected cast companion loader command')
        if kind in (0xc, 0x80000018):
            name = dylib_name(command)
            require(name in CAST_SYSTEM_LIBRARIES, f'Unexpected cast companion dependency: {name}')
        if kind == 0x32:
            minimum, = struct.unpack_from('<I', command, 12)
            require(minimum == 0x000f0000, 'Expected iOS cast companion deployment target 15.0')

    if objdump is not None:
        # Read dyld's actual exports. A symbol-table T entry need not be exported.
        require(Path(objdump).is_absolute(), 'An absolute llvm-objdump path is required')
        with tempfile.TemporaryFile(dir=temporary) as output:
            local = Path(temporary) / CAST_EXECUTABLE
            local.write_bytes(data)
            result = subprocess.run([objdump, '--macho', '--exports-trie', local],
                                    stdout=output, stderr=subprocess.DEVNULL, timeout=30, check=False)
            require(result.returncode == 0 and output.tell() <= 1024 * 1024,
                    'Unable to inspect cast companion exports')
            output.seek(0)
            symbols = set(re.findall(rb'^0x[0-9a-fA-F]+[ \t]+(_bm_\w+)[ \t]*$', output.read(), re.MULTILINE))
        require({symbol.encode('ascii') for symbol in CAST_EXPORTS} <= symbols,
                'Missing L0/L1 cast companion exports')
    kit_digest = verify_cast_source(ipa, framework + 'Licenses/')
    return dict(architecture='arm64', platform='iOS', minimum_os='15.0',
                size=len(data), digest='sha256:' + hashlib.sha256(data).hexdigest(),
                source_kit_digest='sha256:' + kit_digest, exports_checked=objdump is not None)


def payload_app(names):
    apps = {PurePosixPath(name).parts[1] for name in names
            if len(PurePosixPath(name).parts) >= 2 and name.startswith('Payload/')}
    require(len(apps) == 1 and next(iter(apps)).endswith('.app'), 'Expected exactly one Payload app')
    return 'Payload/' + next(iter(apps)) + '/'


def verify_cast_ipa(source, objdump, signed=False):
    with tempfile.TemporaryDirectory(prefix='bilikara-cast-verify-') as temporary:
        with checked_zip(source, 2 * 1024 ** 3, 20000) as ipa:
            app = payload_app(ipa.namelist())
            if not signed:
                require(not any(name.endswith('embedded.mobileprovision') or '_CodeSignature' in PurePosixPath(name).parts
                                for name in ipa.namelist()), 'IPA contains signing/provisioning material')
            return verify_cast_companion(ipa, app, temporary, objdump, signed)


def verify(source, sha, run_id, version, identifier, output=None, envelope=True, cast_objdump=None):
    require(re.fullmatch('[a-f0-9]{40}', sha) and str(run_id).isdigit() and int(run_id) > 0, 'Invalid provenance')
    with tempfile.TemporaryDirectory(prefix='bilikara-ipa-verify-') as temporary:
        ipa = Path(source)
        if envelope:
            outer = checked_zip(source, 1024 ** 3, 16)
            expected = {'bilikara-ios-device-arm64-unsigned.ipa', 'build-info.txt',
                        'SHA256SUMS', 'system-frameworks.txt', 'build-platform.txt'}
            require(set(outer.namelist()) == expected, 'Unexpected iOS artifact contents')
            info = outer.read('build-info.txt').decode('utf-8')
            for field in (f'commit={sha}', f'run_id={run_id}', 'rust_target=aarch64-apple-ios',
                          'artifact_kind=device-arm64-unsigned', 'signing=unsigned'):
                require(info.splitlines().count(field) == 1, 'iOS build provenance mismatch: ' + field)
            ipa = Path(temporary) / 'original.ipa'
            with outer.open('bilikara-ios-device-arm64-unsigned.ipa') as stream, ipa.open('xb') as dest:
                while block := stream.read(1024 * 1024):
                    dest.write(block)
            with ipa.open('rb') as stream:
                digest = hashlib.file_digest(stream, 'sha256').hexdigest()
            require(outer.read('SHA256SUMS').decode('ascii') ==
                    f'{digest}  bilikara-ios-device-arm64-unsigned.ipa\n', 'IPA checksum mismatch')
            outer.close()
        inner = checked_zip(ipa, 2 * 1024 ** 3, 20000)
        names = inner.namelist()
        app = payload_app(names)
        require(all(name == 'Payload/' or name.startswith(app) for name in names), 'Unexpected IPA payload')
        require(not any(name.endswith('embedded.mobileprovision') or '_CodeSignature' in PurePosixPath(name).parts
                        for name in names), 'IPA contains signing/provisioning material')
        plist_bytes = inner.read(app + 'Info.plist')
        require(len(plist_bytes) <= 1024 * 1024, 'Oversized application plist')
        plist = plistlib.loads(plist_bytes)
        require(plist.get('CFBundleIdentifier') == identifier and plist.get('CFBundleShortVersionString') == version,
                'IPA version/package identity mismatch')
        require(plist.get('CFBundlePackageType') == 'APPL' and plist.get('CFBundleSupportedPlatforms') == ['iPhoneOS'],
                'IPA is not an iPhoneOS application')
        executable = plist.get('CFBundleExecutable', '')
        require(re.fullmatch(r'[A-Za-z0-9_.-]+', executable) and executable not in ('.', '..'), 'Unsafe executable name')
        macho(inner.read(app + executable))
        require(app + 'Assets.car' in names, 'Missing compiled icon assets')
        require(any(name.startswith(app + 'AppIcon') and name.endswith('.png') for name in names), 'Missing icon PNG')
        cast_companion = (verify_cast_companion(inner, app, temporary, cast_objdump)
                          if cast_objdump is not None or any(name.startswith(app + CAST_FRAMEWORK) for name in names) else None)
        inner.close()
        size = ipa.stat().st_size
        with ipa.open('rb') as stream:
            digest = hashlib.file_digest(stream, 'sha256').hexdigest()
        receipt = dict(sha=sha, run_id=int(run_id), identifier=identifier, version=version,
                       architecture='arm64', platform='iOS', signing='unsigned', size=size, digest='sha256:' + digest)
        if cast_companion is not None:
            receipt['cast_companion'] = cast_companion
        if output:
            with ipa.open('rb') as stream, Path(output).open('xb') as dest:
                while block := stream.read(1024 * 1024):
                    dest.write(block)
        return receipt


if __name__ == '__main__' and sys.argv[1:2] == ['cast']:
    cast_parser = argparse.ArgumentParser(description='Verify the packaged ARM64 iOS L0/L1 framework')
    cast_parser.add_argument('ipa')
    cast_parser.add_argument('--objdump', required=True)
    cast_parser.add_argument('--signed', action='store_true', help='Requires separate codesign verification')
    cast_args = cast_parser.parse_args(sys.argv[2:])
    print(json.dumps(verify_cast_ipa(cast_args.ipa, cast_args.objdump, cast_args.signed)))
elif __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source')
    parser.add_argument('--sha', required=True)
    parser.add_argument('--run-id', required=True)
    parser.add_argument('--version', required=True)
    parser.add_argument('--identifier', required=True)
    parser.add_argument('--output')
    parser.add_argument('--ipa', action='store_true', help='Verify a direct IPA instead of its Actions envelope')
    parser.add_argument('--require-cast-companion', metavar='LLVM_OBJDUMP',
                        help='Require the L0/L1 framework and inspect its exports with this tool')
    args = parser.parse_args()
    print(json.dumps(verify(args.source, args.sha, args.run_id, args.version, args.identifier,
                            args.output, not args.ipa, args.require_cast_companion)))
