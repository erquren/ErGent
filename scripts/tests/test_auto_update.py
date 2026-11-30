import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'release'))
import auto_update as update


CHILD = """
import os, sqlite3, sys, time
from pathlib import Path
control = Path(os.environ['ERGENT_UPDATE_CONTROL'])
bundle, db, scenario = sys.argv[1:]
pid = str(os.getpid())
def mark(name): (control / name).write_text(pid)
if bundle == 'old':
    with sqlite3.connect(db) as c:
        c.execute('CREATE TABLE IF NOT EXISTS messages(message TEXT)')
    mark('ready')
    if Path(db + '.once').exists():
        sys.exit(0)
    Path(db + '.once').touch()
    until = time.monotonic() + 8
    while not (control / 'request').exists():
        if time.monotonic() > until: sys.exit(8)
        time.sleep(0.05)
    if scenario == 'crash': sys.exit(1)
    if scenario == 'unrelated': sys.exit(0)
    if scenario == 'stale': (control / 'idle').write_text('0')
    else: mark('idle')
else:
    with sqlite3.connect(db) as c:
        c.execute("INSERT INTO messages VALUES('candidate')")
    if scenario != 'bad': mark('ready')
    sys.exit(7)
"""


class SupervisorTests(unittest.TestCase):
    def test_handoff_rollback_and_unrelated_exits(self):
        for scenario in ['bad', 'good', 'crash', 'unrelated', 'stale']:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                old, new, state = (root / n for n in ('old', 'new', 'state'))
                for p in (old, new, state):
                    p.mkdir()
                (new / 'manifest.json').write_text('{"version":"2.2.0"}')
                db = root / 'data.db'
                runs = []
                launch = subprocess.Popen

                def spawn(args):
                    name = Path(args[0]).parent.name
                    runs.append(name)
                    env = dict(os.environ, ERGENT_UPDATE_CONTROL=args[args.index('--update-control') + 1])
                    return launch([sys.executable, '-c', CHILD, name, str(db), scenario], env=env)

                with mock.patch.object(update.subprocess, 'Popen', side_effect=spawn), mock.patch.object(
                        update, 'stage', side_effect=lambda active, _, rejected: new if active == old and not rejected else None):
                    code = update.supervise('server', [], db, state, old)
                with contextlib.closing(sqlite3.connect(db)) as c:
                    rows = c.execute('SELECT * FROM messages').fetchall()
                if scenario == 'good':
                    self.assertEqual((code, runs, rows), (7, ['old', 'new'], [('candidate',)]))
                    self.assertEqual(update.read_json(state / 'current.json')['active'], str(new))
                elif scenario == 'bad':
                    self.assertEqual((code, runs, rows), (0, ['old', 'new', 'old'], []))
                    self.assertEqual(update.read_json(state / 'current.json')['rejected'], '2.2.0')
                else:
                    self.assertEqual(runs, ['old'])
                    self.assertFalse((state / 'current.json').exists())

    def test_stage_checks_stable_version_digest_and_attestation_before_unpack(self):
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp)
            current = state / 'current'
            current.mkdir()
            meta = {'version': '2.1.0', 'platform': 'windows-x86_64', 'target': 'windows-triple'}
            (current / 'manifest.json').write_text(json.dumps(meta))
            root = 'ergent-2.2.0-windows-x86_64'
            members = {'ergent-server.exe': b'server', 'ergent-client.exe': b'agent', 'web/index.html': b'web'}
            manifest = dict(meta, version='2.2.0', idleUpdateProtocol=1, dirty=False,
                            files={k: hashlib.sha256(v).hexdigest() for k, v in members.items()})
            content = io.BytesIO()
            with zipfile.ZipFile(content, 'w') as archive:
                for name, value in {**members, 'manifest.json': json.dumps(manifest).encode()}.items():
                    archive.writestr(root + '/' + name, value)
            data = content.getvalue()
            asset = {'name': root + '.zip', 'state': 'uploaded', 'size': len(data),
                     'digest': 'sha256:' + hashlib.sha256(data).hexdigest()}
            release = {'draft': False, 'prerelease': False, 'tag_name': 'v2.2.0', 'assets': [asset]}
            def fetch(url):
                return io.BytesIO(json.dumps(release).encode() if url.endswith('/latest') else data)
            with mock.patch.object(update, 'fetch', side_effect=fetch), mock.patch.object(update.subprocess, 'run') as attest:
                for key in ['draft', 'prerelease']:
                    with mock.patch.dict(release, {key: True}):
                        self.assertIsNone(update.stage(current, state, None))
                with mock.patch.dict(asset, {'digest': 'sha256:invalid'}), self.assertRaises(ValueError):
                    update.stage(current, state, None)
                self.assertIsNone(update.stage(current, state, '2.2.0'))
                attest.assert_not_called()
                attest.side_effect = subprocess.CalledProcessError(1, 'gh')
                with self.assertRaises(subprocess.CalledProcessError):
                    update.stage(current, state, None)
                self.assertEqual(list(state.iterdir()), [current])
                attest.side_effect = None
                updated = update.stage(current, state, None)
                self.assertEqual((updated / 'web/index.html').read_bytes(), b'web')
                self.assertIn(f'{update.REPO}/.github/workflows/release.yml', attest.call_args.args[0])
                self.assertIn('refs/tags/v2.2.0', attest.call_args.args[0])
