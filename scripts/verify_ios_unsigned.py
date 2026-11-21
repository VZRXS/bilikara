"""Bounded, read-only IPA verification for release transport (not app code).

No extraction onto archive-controlled paths. The sole output is the original
IPA byte stream, written exclusively after all outer/inner entries pass.
"""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import plistlib
import re
import stat
import struct
import subprocess
import tempfile
import zipfile


CAST_FRAMEWORK = 'Frameworks/BilikaraMedia.framework/'
CAST_EXECUTABLE = 'BilikaraMedia'
CAST_EXPORTS = {
    '_bm_abi_version', '_bm_get_info', '_bm_probe_metadata', '_bm_release',
    '_bm_cast_info_v1', '_bm_cast_preflight_v1', '_bm_cast_mux_v1',
    '_bm_live_info_v1', '_bm_live_check_v1', '_bm_live_ts_v1',
    '_bm_l1_info_v1', '_bm_live_l1_v1',
    '_bm_stretch_new_v1', '_bm_stretch_free_v1', '_bm_stretch_latency_v1',
    '_bm_stretch_prime_v1', '_bm_stretch_process_v1',
}
CAST_SYSTEM_LIBRARIES = {'/usr/lib/libSystem.B.dylib', '/usr/lib/libc++.1.dylib'}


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


def macho(data, file_type=2):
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
        require(command != 0x1d, 'IPA executable has a code signature')
        load_commands.append((command, memoryview(data)[offset:offset + size]))
        if command == 0x32:
            require(size >= 24, 'Truncated build platform')
            platforms.append(struct.unpack_from('<I', data, offset + 8)[0])
        offset += size
    require(offset == 32 + length and platforms == [2], 'Expected iOS device platform, not Simulator')
    return load_commands


def dylib_name(command):
    require(len(command) >= 24, 'Truncated dylib load command')
    start, = struct.unpack_from('<I', command, 8)
    require(24 <= start < len(command), 'Invalid dylib name offset')
    name, terminator, _ = bytes(command[start:]).partition(b'\x00')
    require(terminator and name, 'Unterminated dylib name')
    return name.decode('ascii')


def verify_cast_companion(ipa, app, temporary, objdump):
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
    commands = macho(data, file_type=6)
    ids = [dylib_name(command) for kind, command in commands if kind == 0xd]
    require(ids == ['@rpath/BilikaraMedia.framework/BilikaraMedia'], 'Invalid cast companion install name')
    for kind, command in commands:
        require(kind not in (0xe, 0x8000001c, 0x8000001f, 0x20, 0x80000023),
                'Unexpected cast companion loader command')
        if kind in (0xc, 0x80000018):
            require(dylib_name(command) in CAST_SYSTEM_LIBRARIES, 'Unexpected cast companion dependency')
        if kind == 0x32:
            minimum, = struct.unpack_from('<I', command, 12)
            require(minimum == 0x000f0000, 'Expected iOS cast companion deployment target 15.0')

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
    return dict(architecture='arm64', platform='iOS', minimum_os='15.0',
                size=len(data), digest='sha256:' + hashlib.sha256(data).hexdigest())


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
        apps = {PurePosixPath(name).parts[1] for name in names
                if len(PurePosixPath(name).parts) >= 2 and name.startswith('Payload/')}
        require(len(apps) == 1 and next(iter(apps)).endswith('.app'), 'Expected exactly one Payload app')
        app = 'Payload/' + next(iter(apps)) + '/'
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
                          if cast_objdump is not None else None)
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


if __name__ == '__main__':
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
