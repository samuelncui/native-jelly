#!/usr/bin/env python3
"""Print a sha256 manifest of a webOS SDK's target side; the last line is its digest.

`ci/build-webos-ndk.sh` compares the digest with the Makefile's NDK_TARGET_DIGEST after building
the toolchain from source. It covers what ends up in, or decides, target code: the sysroot, GCC's
target runtime and headers, and the C++ library. Host-side files (the compiler binaries, GCC
plugins) are left out; the source build verifies its inputs by sha256 instead.

Two things vary between correct installs and are normalised away:
- archives are hashed member by member, because ar headers carry dates and uids;
- relocate-sdk.sh writes the install path into text files (.la, .pc, ldscripts), so the path in
  share/buildroot/sdk-location is replaced by @SDK@ before hashing.

usage: ndk-target-manifest.py <sdk-dir> | --selftest
"""
import hashlib
import io
import os
import sys
import tempfile
from contextlib import redirect_stdout

TRIPLE = 'arm-webos-linux-gnueabi'
ROOTS = [f'{TRIPLE}/sysroot', f'lib/gcc/{TRIPLE}/12.2.0', f'{TRIPLE}/lib', f'{TRIPLE}/include']
SKIP = (f'lib/gcc/{TRIPLE}/12.2.0/plugin/',)


def ar_digest(data):
    h = hashlib.sha256()
    i = 8
    while i < len(data):
        hdr = data[i:i + 60]
        size = int(hdr[48:58])
        h.update(hdr[:16])  # member name
        h.update(data[i + 60:i + 60 + size])
        i += 60 + size + (size & 1)
    return h.hexdigest()


def digest(sdk):
    out = io.StringIO()
    with redirect_stdout(out):
        main(sdk)
    return out.getvalue().splitlines()[-1]


def selftest():
    """The digest ignores ar header dates and the install location, and sees content changes."""
    def ar(members, date):
        out = b'!<arch>\n'
        for name, data in members:
            out += f'{name:<16}{date:<12}{0:<6}{0:<6}{644:<8}{len(data):<10}`\n'.encode() + data
            out += b'\n' if len(data) & 1 else b''
        return out

    def sdk(base, date, member):
        loc = os.path.join(base, 'arm-webos-linux-gnueabi_sdk-buildroot')
        lib = os.path.join(loc, TRIPLE, 'lib')
        os.makedirs(lib)
        os.makedirs(os.path.join(loc, 'share/buildroot'))
        with open(os.path.join(loc, 'share/buildroot/sdk-location'), 'w') as f:
            f.write(loc + '\n')
        with open(os.path.join(lib, 'libfoo.la'), 'w') as f:
            f.write(f"libdir='{loc}/{TRIPLE}/lib'\n")
        with open(os.path.join(lib, 'libfoo.a'), 'wb') as f:
            f.write(ar([('a.o/', b'odd'), ('b.o/', member)], date))
        return loc

    with tempfile.TemporaryDirectory() as t:
        one = digest(sdk(os.path.join(t, '1'), 1700000000, b'even'))
        moved = digest(sdk(os.path.join(t, 'elsewhere/2'), 1800000000, b'even'))
        changed = digest(sdk(os.path.join(t, '3'), 1700000000, b'EVEN'))
    assert one == moved, 'install location or ar dates changed the digest'
    assert one != changed, 'an archive member change did not change the digest'
    print('ndk-target-manifest selftest: ok')


def main(sdk):
    with open(os.path.join(sdk, 'share/buildroot/sdk-location'), 'rb') as f:
        location = f.read().strip()
    lines = []
    for root in ROOTS:
        for dirpath, dirnames, filenames in os.walk(os.path.join(sdk, root)):
            dirnames.sort()
            for name in sorted(filenames):
                path = os.path.join(dirpath, name)
                rel = os.path.relpath(path, sdk)
                if rel.startswith(SKIP) or os.path.islink(path) or not os.path.isfile(path):
                    continue
                with open(path, 'rb') as f:
                    data = f.read().replace(location, b'@SDK@')
                if data.startswith(b'!<arch>\n'):
                    digest = ar_digest(data)
                else:
                    digest = hashlib.sha256(data).hexdigest()
                lines.append(f'{digest}  {rel}\n')
    body = ''.join(lines)
    sys.stdout.write(body)
    print('DIGEST', hashlib.sha256(body.encode()).hexdigest())


if __name__ == '__main__':
    if len(sys.argv) != 2:
        sys.exit(__doc__.strip().splitlines()[-1])
    selftest() if sys.argv[1] == '--selftest' else main(sys.argv[1])
