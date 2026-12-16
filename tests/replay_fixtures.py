#!/usr/bin/env python3
"""Replay every committed product recording through a built simulator, in both modes.

The simulator owns parsing, controlled bootstrap, recorded ingress, and every frame grade.
Every replay runs with networking denied: sandbox-exec on macOS, a network namespace of its own on
Linux (`offline`). Evidence roots are retained.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

DIFFS = ('diverged', 'present_diffs', 'input_diffs', 'result_diffs', 'land_diffs',
         'effect_diffs', 'focus_diffs', 'hit_diffs')


def discover(fixtures):
    recordings = []
    for path in sorted(fixtures.iterdir()):
        if not path.is_dir():
            continue
        if not (path / 'manifest.json').is_file():
            raise ValueError(f'{path.name}: recording directory has no manifest')
        expected_counts(path)
        recordings.append(path)
    if not recordings:
        raise ValueError('no committed recordings found')
    return recordings


def expected_counts(fixture):
    ticks, grades = set(), set()
    segments = sorted(fixture.glob('rec-*.jsonl'))
    if not segments:
        raise ValueError(f'{fixture.name}: no recording segments')
    for segment in segments:
        for line in segment.read_text().splitlines():
            row = json.loads(line)
            if row.get('t') == 'tick':
                ticks.add(row['f'])
            elif row.get('t') == 'st':
                grades.add(row['f'])
    if not ticks or not grades:
        raise ValueError(f'{fixture.name}: empty frame/grade ledger')
    return len(ticks), len(grades)


def verdict(log, returncode, counts):
    lines = log.splitlines()
    summaries = [line for line in lines if line.startswith('replay: done ')]
    if len(summaries) != 1:
        raise ValueError('simulator did not complete exactly one replay')
    if returncode != 0:
        raise ValueError(f'simulator exited with status {returncode}: {summaries[0]}')
    if any(line.startswith(('replay: REFUSED', 'rec: REFUSED')) for line in lines):
        raise ValueError('simulator refused controlled replay')
    pairs = re.findall(r'(\w+)=(\w+)', summaries[0])
    fields = dict(pairs)
    if len(fields) != len(pairs) or fields.get('verdict') != 'SAME':
        raise ValueError('replay summary is ambiguous or diverged')
    if any(fields.get(field) != '0' for field in DIFFS):
        raise ValueError('replay summary has a missing or nonzero difference counter')
    if (fields.get('frames'), fields.get('graded')) != tuple(map(str, counts)):
        raise ValueError('replay did not grade the complete committed recording')
    return summaries[0]


# Linux has no per-process sandbox profile like macOS's sandbox-exec; a new network namespace (only
# a loopback, down) is how a process is kept off the network there. Unprivileged, that is a user
# namespace as well (`unshare --user --map-current-user --net`). Ubuntu 24.04 restricts those
# (`kernel.apparmor_restrict_unprivileged_userns`), which is what GitHub's runners are, so the
# fallback creates the namespace with sudo and drops straight back to the caller's own user and
# groups before the simulator starts. The X display stays reachable: Xvfb's socket is a file under
# /tmp/.X11-unix, which a network namespace does not hide. A process that already has no route
# but loopback (a container started with `--network none`) needs neither: interface names cannot
# say so, since such a container still lists an unconfigured `sit0`, but its routing tables can.
UNPRIVILEGED = ['unshare', '--user', '--map-current-user', '--net', '--']
OFFLINE_HELP = ('replay needs networking denied, as on macOS, and this Linux host allows neither '
                'an unprivileged network namespace (`unshare --user --map-current-user --net`) nor '
                '`sudo -n unshare --net`: allow unprivileged user namespaces, give this user '
                'passwordless sudo, or run the replay in a container started with `--network none`')


def offline(command, platform, isolated, unprivileged_ok, sudo_ok, uid, gid):
    """`command` with networking denied on `platform`, by the first method available: macOS's
    sandbox profile; on Linux, nothing when this process has no network already (`isolated`),
    else an unprivileged namespace (`unprivileged_ok`), else one made with sudo (`sudo_ok`) that
    drops back to `uid`/`gid` and the caller's groups. Raises when none is available: a replay
    never runs with networking allowed."""
    if platform == 'darwin':
        return ['/usr/bin/sandbox-exec', '-p', '(version 1)(allow default)(deny network-outbound)'] + command
    if isolated:
        return command
    if unprivileged_ok:
        return UNPRIVILEGED + command
    if sudo_ok:
        return (['sudo', '-n', '--preserve-env', 'unshare', '--net', '--', 'setpriv',
                 f'--reuid={uid}', f'--regid={gid}', '--init-groups', '--'] + command)
    raise ValueError(OFFLINE_HELP)


def routes_only_loopback(ipv4, ipv6):
    """Do `/proc/net/route` (`ipv4`) and `/proc/net/ipv6_route` (`ipv6`) route nothing but
    loopback? The IPv4 table lists no row at all then, and every IPv6 row's device is `lo`."""
    ipv4_rows = [line for line in ipv4.splitlines()[1:] if line.strip()]
    ipv6_devices = {line.split()[-1] for line in ipv6.splitlines() if line.strip()}
    return not ipv4_rows and ipv6_devices <= {'lo'}


def offline_methods():
    """What this Linux host offers: (no network already, unprivileged namespace, sudo namespace)."""
    def works(probe):
        try:
            return subprocess.run(probe, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  timeout=30, check=False).returncode == 0
        except (OSError, subprocess.TimeoutExpired):
            return False
    if sys.platform == 'darwin':
        return False, False, False
    try:
        if routes_only_loopback(Path('/proc/net/route').read_text(), Path('/proc/net/ipv6_route').read_text()):
            return True, False, False
    except OSError:
        pass
    if works(UNPRIVILEGED + ['true']):
        return False, True, False
    return False, False, works(['sudo', '-n', 'unshare', '--net', '--', 'true'])


def run_fixture(binary, assets, fixture, mode, output, timeout, methods=(False, False, False)):
    runtime = Path(tempfile.mkdtemp(prefix=fixture.name + '-' + mode + '-', dir=output))
    (runtime / 'nativejelly-recplay').write_text('v1\n' + mode + '\n' + str(fixture))
    env = dict(os.environ, NJ_RUNTIME_DIR=str(runtime), NJ_APP_DIR=str(assets),
               NJ_WIN='1920x1080')
    command = offline([str(binary), '127.0.0.1', '9'], sys.platform, *methods, os.getuid(), os.getgid())
    with (runtime / 'sim.out').open('wb') as out:
        try:
            process = subprocess.run(command, env=env, stdout=out, stderr=subprocess.STDOUT,
                                     timeout=timeout, check=False)
        except subprocess.TimeoutExpired as error:
            raise ValueError(f'{fixture.name}/{mode}: timeout; evidence {runtime}') from error
    log = runtime / 'nativejelly-events.log'
    try:
        summary = verdict(log.read_text() if log.exists() else '', process.returncode,
                          expected_counts(fixture))
    except ValueError as error:
        raise ValueError(f'{fixture.name}/{mode}: {error}; evidence {runtime}') from error
    print(f'{fixture.name}/{mode}: {summary}', flush=True)


def main():
    repo = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sim', type=Path, required=True)
    parser.add_argument('--fixtures', type=Path, default=repo / 'tests/fixtures/replay')
    parser.add_argument('--assets', type=Path, default=repo / 'pkg')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--timeout', type=float, default=300)
    args = parser.parse_args()
    try:
        fixtures = discover(args.fixtures.resolve())
    except (ValueError, OSError) as error:
        parser.error(str(error))
    if args.timeout <= 0:
        parser.error('--timeout must be positive')
    methods = offline_methods()
    try:
        offline([], sys.platform, *methods, 0, 0)
    except ValueError as error:
        parser.error(str(error))
    output = args.output or Path(tempfile.mkdtemp(prefix='nativejelly-replay-gate-'))
    output.mkdir(parents=True, exist_ok=True)
    failures = []
    for fixture in fixtures:
        for mode in ('targets', 'resolve'):
            try:
                run_fixture(args.sim.resolve(), args.assets.resolve(), fixture, mode,
                            output.resolve(), args.timeout, methods)
            except (ValueError, OSError) as error:
                print(f'FAIL: {error}', file=sys.stderr, flush=True)
                failures.append(error)
    print(f'{len(fixtures)} fixtures, {len(fixtures) * 2} replays, {len(failures)} failures; '
          f'evidence {output}', flush=True)
    return bool(failures)


if __name__ == '__main__':
    sys.exit(main())
