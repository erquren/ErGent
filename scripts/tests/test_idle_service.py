"""Exercise the update handshake against both built daemons and a real unattended PTY."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import unittest
import urllib.request
import uuid


def eventually(check, timeout=25):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if check():
            return
        time.sleep(0.1)
    raise AssertionError(f'timed out waiting for {check}')


@unittest.skipUnless(os.environ.get('ERGENT_TEST_BIN_DIR'), 'requires native test binaries')
class IdleServiceTests(unittest.TestCase):
    def test_unattended_terminal_survives_pending_server_and_agent_upgrades(self):
        binaries = Path(os.environ['ERGENT_TEST_BIN_DIR']).resolve()
        with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
            root = Path(tmp)
            db = root / 'test.db'
            with socket.socket() as s:
                s.bind(('127.0.0.1', 0))
                addr = f'127.0.0.1:{s.getsockname()[1]}'
            origin = 'http://' + addr

            def launch(name, args, label=None):
                control = root / (label or name)
                control.mkdir()
                exe = binaries / (name + ('.exe' if os.name == 'nt' else ''))
                log = stack.enter_context((control / 'service.log').open('w'))
                p = subprocess.Popen([str(exe), 'run', '--update-control', str(control), *args],
                                     cwd=root, stdout=log, stderr=log)
                def cleanup():
                    if p.poll() is None:
                        p.terminate()
                        p.wait(10)
                stack.callback(cleanup)
                eventually(lambda: (control / 'ready').is_file() or p.poll() is not None)
                self.assertIsNone(p.poll(), (control / 'service.log').read_text(errors='replace'))
                return p, control

            srv, sc = launch('ergent-server', ['--database', str(db), '--listen', addr, '--origin', origin])
            with contextlib.closing(sqlite3.connect(db)) as conn:
                token = uuid.uuid4().hex
                digest = hashlib.sha256(token.encode()).hexdigest()
                conn.execute("INSERT INTO users VALUES('u','u','test')")
                conn.execute("INSERT INTO web_sessions VALUES(?,'u','csrf',?)", (digest, int(time.time()) + 300))
                conn.execute("INSERT INTO machines(id,owner_id,name,os,arch,credential_hash) VALUES('m','u','test','os','arch',?)", (digest,))
                conn.commit()
                config = root / 'device.json'
                config.write_text(json.dumps({'machineId': 'm', 'server': origin, 'secret': token}))
                agent, ac = launch('ergent-client', ['--config', str(config)])

                def online():
                    req = urllib.request.Request(origin + '/api/v1/machines', headers={'cookie': 'ergent_session=' + token})
                    with urllib.request.urlopen(req, timeout=5) as response:
                        return json.load(response)['data']['items'][0]['online']
                eventually(online)

                def post(route, data):
                    req = urllib.request.Request(origin + '/api/v1/' + route, data=json.dumps(data).encode(),
                                                 headers={'cookie': 'ergent_session=' + token, 'origin': origin,
                                                          'x-csrf-token': 'csrf', 'content-type': 'application/json',
                                                          'idempotency-key': str(uuid.uuid4())})
                    with urllib.request.urlopen(req, timeout=5) as response:
                        return json.load(response)['data']

                def create():
                    return post('machines/m/sessions', {'title': 'unattended', 'cwd': tmp, 'rows': 24, 'cols': 80})['sessionId']

                def running(sid):
                    row = conn.execute('SELECT data FROM terminal_sessions WHERE id=?', (sid,)).fetchone()
                    return row and json.loads(row[0])['lifecycle'] == 'running'

                sid = create()
                eventually(lambda: running(sid))
                # A restarted launcher cannot replace the Agent that owns this PTY.
                duplicate = subprocess.run([agent.args[0], 'run', '--config', str(config)], cwd=root,
                                           capture_output=True, timeout=5)
                self.assertNotEqual(duplicate.returncode, 0)
                for p, control in [(srv, sc), (agent, ac)]:
                    (control / 'request').write_text(str(p.pid), encoding='ascii')
                # Exercise at least one Server inspection (5s) and one Agent tick (10s).
                time.sleep(11)
                self.assertIsNone(agent.poll())
                self.assertIsNone(srv.poll())
                self.assertTrue(running(sid))
                late = create()
                eventually(lambda: running(late))
                # Let the Agent take its turn first to verify both idle exits independently.
                (sc / 'request').unlink()
                post('sessions/' + sid + '/close', {})
                post('sessions/' + late + '/close', {})
                self.assertEqual(agent.wait(35), 0)
                self.assertEqual((ac / 'idle').read_text(), str(agent.pid))
                agent2, _ = launch('ergent-client', ['--config', str(config)], 'reconnected-agent')
                eventually(online)
                (sc / 'request').write_text(str(srv.pid))
                self.assertEqual(srv.wait(25), 0)
                self.assertEqual((sc / 'idle').read_text(), str(srv.pid))
                self.assertIsNone(agent2.poll())
