#!/usr/bin/env python3
"""Host checks for the strict result/accounting boundary of the real simulator replay gate."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('replay_fixtures', Path(__file__).with_name('replay_fixtures.py'))
replay = importlib.util.module_from_spec(spec)
spec.loader.exec_module(replay)


class ReplayGateTests(unittest.TestCase):
    def setUp(self):
        self.summary = ('replay: done frames=7 graded=5 ' +
                        ' '.join(field + '=0' for field in replay.DIFFS) + ' verdict=SAME')

    def test_complete_clean_summary_and_successful_exit_are_required(self):
        self.assertEqual(replay.verdict(self.summary, 0, (7, 5)), self.summary)
        for log, code, counts in [('', 0, (7, 5)), (self.summary, 1, (7, 5)),
                                  (self.summary, 0, (8, 5)), (self.summary, 0, (7, 6)),
                                  (self.summary + '\n' + self.summary, 0, (7, 5)),
                                  (self.summary + ' frames=7', 0, (7, 5)),
                                  ('replay: REFUSED invalid\n' + self.summary, 0, (7, 5)),
                                  (self.summary.replace('SAME', 'DIVERGED'), 0, (7, 5))]:
            with self.subTest(log=log, code=code, counts=counts), self.assertRaises(ValueError):
                replay.verdict(log, code, counts)

    def test_every_difference_counter_is_mandatory_and_zero(self):
        for field in replay.DIFFS:
            for bad in (self.summary.replace(field + '=0', field + '=1'),
                        self.summary.replace(field + '=0', '')):
                with self.subTest(field=field), self.assertRaises(ValueError):
                    replay.verdict(bad, 0, (7, 5))

    def test_every_platform_denies_networking_or_refuses_to_run(self):
        sim = ['sim', '127.0.0.1', '9']
        mac = replay.offline(sim, 'darwin', False, False, False, 1000, 1000)
        self.assertEqual(mac[0], '/usr/bin/sandbox-exec')
        self.assertIn('(deny network-outbound)', mac[2])
        self.assertEqual(mac[-3:], sim)
        self.assertEqual(replay.offline(sim, 'linux', True, False, False, 1000, 1000), sim,
                         'already without a network (a --network none container): as it is')
        self.assertEqual(replay.offline(sim, 'linux', False, True, True, 1000, 1000),
                         ['unshare', '--user', '--map-current-user', '--net', '--'] + sim,
                         'unprivileged first, even where sudo would work')
        root = replay.offline(sim, 'linux', False, False, True, 1001, 118)
        self.assertEqual(root[:6], ['sudo', '-n', '--preserve-env', 'unshare', '--net', '--'])
        self.assertEqual(root[6:11], ['setpriv', '--reuid=1001', '--regid=118', '--init-groups', '--'],
                         'back to the caller before the simulator starts')
        self.assertEqual(root[-3:], sim)
        with self.assertRaises(ValueError) as refused:
            replay.offline(sim, 'linux', False, False, False, 1000, 1000)
        self.assertIn('--network none', str(refused.exception), 'the refusal says how to fix it')

    def test_only_a_process_routed_to_loopback_alone_counts_as_offline(self):
        header = 'Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n'
        lo6 = ('00000000000000000000000000000001 80 00000000000000000000000000000000 00 '
               '00000000000000000000000000000000 00000000 00000002 00000000 80200001       lo\n')
        self.assertTrue(replay.routes_only_loopback(header, lo6), 'a --network none container')
        self.assertFalse(replay.routes_only_loopback(
            header + 'eth0\t00000000\t0100A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n', lo6))
        self.assertFalse(replay.routes_only_loopback(header, lo6 + lo6.replace(' lo', ' eth0')))

    def test_fixture_discovery_never_silently_skips_a_missing_manifest_or_segment(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with self.assertRaises(ValueError):
                replay.discover(root)
            fixture = root / 'new-recording'
            fixture.mkdir()
            with self.assertRaisesRegex(ValueError, 'no manifest'):
                replay.discover(root)
            (fixture / 'manifest.json').write_text('{}')
            with self.assertRaisesRegex(ValueError, 'no recording segments'):
                replay.discover(root)
            (fixture / 'rec-0000.jsonl').write_text('')
            with self.assertRaisesRegex(ValueError, 'empty frame/grade'):
                replay.discover(root)
            rows = [{'f': 0, 't': 'tick'}, {'f': 0, 't': 'st', 'hash': 1},
                    {'f': 1, 't': 'tick'}]
            (fixture / 'rec-0000.jsonl').write_text('\n'.join(map(json.dumps, rows)))
            self.assertEqual(replay.discover(root), [fixture])
            self.assertEqual(replay.expected_counts(fixture), (2, 1))


if __name__ == '__main__':
    unittest.main()
