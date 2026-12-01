"""Exercise the update handshake against both built daemons and a real unattended PTY."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import select
import socket
import shutil
import signal
import sqlite3
import subprocess
import tempfile
import time
import unittest
import urllib.error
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
    def test_packaged_run_keeps_updates_off_with_a_pinned_version(self):
        self.check_packaged_services(None, None)

    def test_packaged_server_and_client_opt_in_independently(self):
        self.check_packaged_services('--autoupdate', None)
        self.check_packaged_services(None, 'autoupdate')

    def test_packaged_run_manages_both_services_without_external_tools(self):
        self.check_packaged_services('autoupdate', '--autoupdate')

    def check_packaged_services(self, server_option, agent_option):
        binaries = Path(os.environ['ERGENT_TEST_BIN_DIR']).resolve()
        with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
            root = Path(tmp)
            package = binaries
            if not (binaries / 'manifest.json').is_file():
                package = root / 'installed bundle'
                (package / 'web').mkdir(parents=True)
                (package / 'web/index.html').write_text('bundled UI')
                (package / 'manifest.json').write_text(json.dumps(dict(
                    nativeUpdater=True, idleUpdateProtocol=1, version='2.1.0', platform='fixture',
                    target='fixture', dirty=False, files={})))
            env = {**os.environ, 'PATH': '', 'ERGENT_UPDATE_VERSION': 'v99.0.0'}
            with socket.socket() as s:
                s.bind(('127.0.0.1', 0))
                addr = f'127.0.0.1:{s.getsockname()[1]}'
            origin = 'http://' + addr
            env.update(ERGENT_LISTEN=addr, ERGENT_ORIGIN=origin)
            env.pop('ERGENT_WEB', None)
            env.pop('ERGENT_DATABASE', None)
            env.pop('ERGENT_UPDATE_SHA256', None)

            def start(name, data, option):
                exe = name + ('.exe' if os.name == 'nt' else '')
                if package != binaries:
                    shutil.copy2(binaries / exe, package / exe)
                log = stack.enter_context((root / (name + '.log')).open('w'))
                proxy = stack.enter_context(socket.socket())
                proxy.bind(('127.0.0.1', 0))
                proxy.listen()
                url = f'http://127.0.0.1:{proxy.getsockname()[1]}'
                service_env = {**env, 'HTTPS_PROXY': url, 'https_proxy': url,
                               'NO_PROXY': '127.0.0.1', 'no_proxy': '127.0.0.1'}
                args = [str(package / exe), 'run']
                if option:
                    args.append(option)
                outer = subprocess.Popen(args, env=service_env, cwd=root, stdout=log, stderr=log)
                state = Path(str(data) + '.updates')
                def cleanup():
                    if outer.poll() is None:
                        for marker in state.glob('run-*/ready'):
                            try:
                                os.kill(int(marker.read_text()), signal.SIGTERM)
                            except ProcessLookupError:
                                pass
                        outer.terminate()
                        outer.wait(10)
                stack.callback(cleanup)
                return outer, state, proxy

            db = root / '.local/server.db'
            server = start('ergent-server', db, server_option)
            def serves_bundled_ui():
                try:
                    with urllib.request.urlopen(origin, timeout=5) as r:
                        return r.read() == (package / 'web/index.html').read_bytes()
                except urllib.error.URLError:
                    return False
            eventually(serves_bundled_ui)
            # Use a different port so the database lock alone excludes a concurrent upgrade.
            competing = [server[0].args[0], 'run', '--listen', '127.0.0.1:0']
            if not server_option:
                competing.append('--autoupdate')
            other = subprocess.run(competing, env=env, cwd=root, capture_output=True, timeout=5)
            self.assertNotEqual(other.returncode, 0)
            self.assertIn(b'.launch.lock', other.stderr)
            token = uuid.uuid4().hex
            digest = hashlib.sha256(token.encode()).hexdigest()
            with contextlib.closing(sqlite3.connect(db)) as conn:
                conn.execute("INSERT INTO users VALUES('u','u','test')")
                conn.execute("INSERT INTO web_sessions VALUES(?,'u','csrf',?)", (digest, int(time.time()) + 300))
                conn.execute("INSERT INTO machines(id,owner_id,name,os,arch,credential_hash) VALUES('m','u','test','os','arch',?)",
                             (digest,))
                conn.commit()
            cfg = root / '.local/agent.json'
            cfg.write_text(json.dumps(dict(machineId='m', server=origin, secret=token)))
            agent = start('ergent-client', cfg, agent_option)
            def online():
                req = urllib.request.Request(origin + '/api/v1/machines', headers={'cookie': 'ergent_session=' + token})
                with urllib.request.urlopen(req, timeout=5) as response:
                    return json.load(response)['data']['items'][0]['online']
            eventually(online)
            for (process, state, proxy), option in [(agent, agent_option), (server, server_option)]:
                timeout = 10 if option else 1
                attempted_check = bool(select.select([proxy], [], [], timeout)[0])
                self.assertEqual(attempted_check, bool(option), process.args)
                self.assertIsNone(process.poll())
                if option:
                    marker, = state.glob('run-*/ready')
                    pid = marker.read_text()
                    self.assertNotEqual(str(process.pid), pid)
                    marker.with_name('request').write_text(pid)
                    self.assertEqual(process.wait(30), 0)
                else:
                    self.assertFalse(state.exists())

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
