"""Run a native ErGent service and switch verified releases only after its own idle exit."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import uuid
import zipfile

REPO = 'erquren/ErGent'
INTERVAL = 3600
MAX_ARCHIVE = 512 * 1024 * 1024
MAX_UNPACKED = 1024 * 1024 * 1024


def log(message):
    print(f'[ErGent update] {message}', file=sys.stderr, flush=True)


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def write_state(path, value):
    tmp = path.with_suffix('.tmp')
    with tmp.open('w', encoding='utf-8') as f:
        json.dump(value, f)
        f.flush()
        os.fsync(f.fileno())
    tmp.replace(path)


def version(value):
    if not re.fullmatch(r'(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)', value, re.ASCII):
        raise ValueError(f'invalid stable version {value!r}')
    return tuple(map(int, value.split('.')))


def fetch(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'ErGent-native-updater/1'})
    return urllib.request.urlopen(request, timeout=30)


def unpack(archive, bundle, root):
    """Copy regular files into a fresh private directory; never follow archive links."""
    total = 0
    seen = set()

    def copy(name, size, stream):
        nonlocal total
        parts = name.split('/')
        if (len(parts) < 2 or parts[0] != root or any(
                not re.fullmatch(r'[A-Za-z0-9_.@-]+', p) or p in ('.', '..')
                or p.endswith('.') or PureWindowsPath(p).is_reserved() for p in parts)):
            raise ValueError(f'invalid archive path {name!r}')
        total += size
        if total > MAX_UNPACKED or name.casefold() in seen:
            raise ValueError('oversized or duplicate release entry')
        seen.add(name.casefold())
        dest = bundle.joinpath(*parts[1:])
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open('xb') as f:
            shutil.copyfileobj(stream, f)
        if dest.parent == bundle and dest.name in ('ergent-server', 'ergent-client', 'start-server.sh'):
            dest.chmod(0o755)

    if archive.suffix == '.zip':
        with zipfile.ZipFile(archive) as z:
            for item in z.infolist():
                if item.is_dir():
                    continue
                if stat.S_ISLNK(item.external_attr >> 16):
                    raise ValueError('release contains a link')
                with z.open(item) as stream:
                    copy(item.filename, item.file_size, stream)
    else:
        with tarfile.open(archive, 'r:gz') as tar:
            for item in tar:
                if item.isdir():
                    continue
                if not item.isfile():
                    raise ValueError('release contains a special file')
                with tar.extractfile(item) as stream:
                    copy(item.name, item.size, stream)


def stage(current, state, rejected):
    manifest = read_json(current / 'manifest.json')
    with fetch(f'https://api.github.com/repos/{REPO}/releases/latest') as r:
        release = json.loads(r.read(4 * 1024 * 1024))
    tag = release['tag_name']
    if release['draft'] or release['prerelease'] or not tag.startswith('v'):
        return None
    target = tag[1:]
    if version(target) <= version(manifest['version']) or target == rejected:
        return None
    platform = manifest['platform']
    root = f'ergent-{target}-{platform}'
    name = root + ('.zip' if platform.startswith('windows-') else '.tar.gz')
    asset, = [a for a in release['assets'] if a['name'] == name and a['state'] == 'uploaded']
    if not 0 < asset['size'] <= MAX_ARCHIVE:
        raise ValueError('unexpected archive size')
    with tempfile.TemporaryDirectory(dir=state) as tmp:
        archive = Path(tmp) / name
        digest = hashlib.sha256()
        with fetch(f'https://github.com/{REPO}/releases/download/{tag}/{name}') as r, archive.open('xb') as f:
            while block := r.read(1024 * 1024):
                if f.tell() + len(block) > asset['size']:
                    raise ValueError('download exceeds release size')
                digest.update(block)
                f.write(block)
        if archive.stat().st_size != asset['size'] or asset.get('digest') != 'sha256:' + digest.hexdigest():
            raise ValueError('release digest mismatch')
        subprocess.run(['gh', 'attestation', 'verify', str(archive), '--repo', REPO,
                        '--signer-workflow', f'{REPO}/.github/workflows/release.yml',
                        '--source-ref', f'refs/tags/{tag}', '--deny-self-hosted-runners'],
                       env={**os.environ, 'GH_HOST': 'github.com', 'GH_PROMPT_DISABLED': '1'},
                       check=True, stdin=subprocess.DEVNULL, timeout=120)
        bundle = Path(tmp) / 'bundle'
        bundle.mkdir()
        unpack(archive, bundle, root)
        info = read_json(bundle / 'manifest.json')
        if (info.get('idleUpdateProtocol') != 1 or info['dirty'] or info['version'] != target
                or info['platform'] != platform or info['target'] != manifest['target']):
            raise ValueError('incompatible release manifest')
        actual = {}
        for file in bundle.rglob('*'):
            if file.is_file() and file != bundle / 'manifest.json':
                with file.open('rb') as f:
                    actual[file.relative_to(bundle).as_posix()] = hashlib.file_digest(f, 'sha256').hexdigest()
        if actual != info['files']:
            raise ValueError('manifest file digest mismatch')
        suffix = '.exe' if platform.startswith('windows-') else ''
        if not {'web/index.html', 'ergent-server' + suffix, 'ergent-client' + suffix} <= actual.keys():
            raise ValueError('incomplete release')
        dest = state / f'{root}-{uuid.uuid4().hex[:8]}'
        bundle.rename(dest)
        return dest


@contextlib.contextmanager
def exclusive(path):
    with path.open('a+b') as lock:
        if os.name == 'nt':
            import msvcrt
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def backup(source, destination):
    with contextlib.closing(sqlite3.connect(source.as_uri() + '?mode=ro', uri=True)) as src:
        with contextlib.closing(sqlite3.connect(destination)) as dst:
            src.backup(dst)
            if dst.execute('PRAGMA quick_check').fetchone() != ('ok',):
                raise ValueError('SQLite backup failed its integrity check')


def marked(control, name, pid):
    path = control / name
    return path.exists() and path.read_text(encoding='ascii') == str(pid)


def supervise(role, args, data, state, initial):
    record = state / 'current.json'
    saved = read_json(record) if record.exists() else {'active': str(initial)}
    active = Path(saved['active'])
    rejected = saved.get('rejected')
    # A restart after a supervisor crash always launches the persisted selection.
    # Never roll back data from an earlier process whose admission history is unknown.
    previous = None
    snapshot = state / 'before-update.db'
    while True:
        control = Path(tempfile.mkdtemp(prefix='run-', dir=state))
        if previous:
            (control / 'trial').touch()
        binary = 'ergent-server' if role == 'server' else 'ergent-client'
        binary += '.exe' if os.name == 'nt' else ''
        cmd = [str(active / binary), 'run', '--update-control', str(control), *args]
        if role == 'server':
            cmd.extend(['--web', str(active / 'web'), '--database', str(data)])
        else:
            cmd.extend(['--config', str(data)])
        pending = None
        try:
            child = subprocess.Popen(cmd)
        except OSError:
            if previous is None:
                raise
            log('candidate could not start')
            child = None
        next_check = 0
        while child and child.poll() is None:
            if marked(control, 'ready', child.pid):
                previous = None
                if pending is None and time.monotonic() >= next_check:
                    next_check = time.monotonic() + INTERVAL
                    try:
                        candidate = stage(active, state, rejected)
                        if candidate:
                            (control / 'request').write_text(str(child.pid), encoding='ascii')
                            pending = candidate
                            log(f'{candidate.name} verified; waiting for all tasks to finish')
                    except Exception as error:
                        log(f'update check deferred: {error}')
            time.sleep(0.25)
        if child and marked(control, 'ready', child.pid):
            previous = None
        if previous:
            rejected = read_json(active / 'manifest.json')['version']
            if role == 'server':
                # Refuse restoration if another Server now owns the database.
                with exclusive(Path(str(data) + '.run.lock')):
                    backup(snapshot, data)
            active, previous = previous, None
            write_state(record, {'active': str(active), 'rejected': rejected})
            log(f'{rejected} failed before admitting work; restarting the previous version')
        elif child and child.returncode == 0 and pending and marked(control, 'idle', child.pid):
            try:
                if role == 'server':
                    backup(data, snapshot)
                write_state(record, {'active': str(pending)})
            except (OSError, sqlite3.Error, ValueError) as error:
                rejected = read_json(pending / 'manifest.json')['version']
                log(f'could not prepare switch; restarting current service: {error}')
            else:
                previous, active = active, pending
                log(f'idle exit confirmed; starting {active.name}')
        else:
            shutil.rmtree(control)
            return child.returncode if child else 1
        shutil.rmtree(control)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('role', choices=['server', 'agent'])
    parser.add_argument('--database', default=os.environ.get('ERGENT_DATABASE', '.local/server.db'))
    parser.add_argument('--config', default='.local/agent.json')
    opts, args = parser.parse_known_args()
    if any(arg == '--web' or arg.startswith('--web=') for arg in args):
        parser.error('managed Server uses the web directory from the selected release')
    data = Path(opts.database if opts.role == 'server' else opts.config).resolve()
    state = Path(str(data) + '.updates')
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    with exclusive(state / 'supervisor.lock'):
        return supervise(opts.role, args, data, state, Path(__file__).resolve().parent)


if __name__ == '__main__':
    raise SystemExit(main())
