#!/usr/bin/env python3
"""`make setup-env` on a host that downloads the NDK: fetch it only when no whole, relocated SDK
is at WEBOS_SDK. Runs against a fake SDK tarball and a `curl` that copies it; no network.
"""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
SDK = 'arm-webos-linux-gnueabi_sdk-buildroot'


def script(path: Path, body: str):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text('#!/bin/sh\n' + body + '\n')
    path.chmod(0o755)


class SetupEnv(unittest.TestCase):
    def test_the_sdk_is_downloaded_only_when_it_is_not_whole_and_relocated(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d).resolve()
            src, sdk = d / 'src' / SDK, d / 'install' / SDK
            script(src / 'bin/arm-webos-linux-gnueabi-gcc', 'echo fake-gcc')
            script(src / 'relocate-sdk.sh', 'pwd -P > share/buildroot/sdk-location')
            (src / 'share/buildroot').mkdir(parents=True)
            (src / 'share/buildroot/sdk-location').write_text('/where/it/was/built\n')
            subprocess.run(['tar', 'cjf', str(d / 'ndk.tar.bz2'), '-C', str(src.parent), SDK], check=True)
            fetched = d / 'fetched'
            script(d / 'bin/curl', f'echo >> "{fetched}"\n'
                   'while [ "$1" != -o ]; do shift; done\n'
                   f'cp "{d}/ndk.tar.bz2" "$2"')
            env = {k: v for k, v in os.environ.items() if k not in ('MAKEFLAGS', 'MFLAGS', 'MAKELEVEL')}
            env['PATH'] = f'{d / "bin"}:{env["PATH"]}'

            def downloads() -> int:
                fetched.write_text('')
                subprocess.run(['make', 'setup-env', f'WEBOS_SDK={sdk}', 'NDK_PLAT=linux-aarch64',
                                'NDK_SHA256='], cwd=ROOT, env=env, check=True, capture_output=True)
                return len(fetched.read_text().splitlines())

            self.assertEqual(downloads(), 1, 'absent')
            self.assertEqual(downloads(), 0, 'present')
            # Interrupted: unpacked, compiler and all, but never relocated.
            (sdk / 'share/buildroot/sdk-location').write_text('/where/it/was/built\n')
            self.assertEqual(downloads(), 1, 'interrupted')
            # Interrupted while relocating, after sdk-location was rewritten: the tarball is left.
            (sdk.parent / 'ndk.tar.bz2').write_text('')
            self.assertEqual(downloads(), 1, 'interrupted during relocation')
            (sdk / 'bin/arm-webos-linux-gnueabi-gcc').unlink()
            self.assertEqual(downloads(), 1, 'compiler missing')


if __name__ == '__main__':
    unittest.main()
