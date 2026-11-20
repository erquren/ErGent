#!/usr/bin/env python3
"""Test the built ErGent server against a disposable, RS256-signing OIDC provider.

From the repository root, with Python 3.10+ on Windows, macOS, or Linux:
    python -m pip install "requests>=2.32,<3" "joserfc>=1.2,<2"
    cargo build --locked -p ergent-server
    python scripts/test-oidc.py

Use --server PATH for a different build. Both HTTP servers listen only on
loopback. Two synthetic accounts and offline devices live in a temporary SQLite
database. No frontend build, Pocket ID account, or running agent is required.
"""

import argparse
import base64
from contextlib import ExitStack, closing, contextmanager
from dataclasses import dataclass
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
import time
from urllib.parse import parse_qs, urlencode, urlsplit
from uuid import uuid4

from joserfc import jwt
from joserfc.jwk import RSAKey
import requests


ROOT = Path(__file__).resolve().parents[1]
ERROR_REDIRECT = "/?oidc_error=1"
CALLBACK_PATH = "/api/auth/oidc/callback"


class SmokeFailure(Exception):
    """A diagnostic safe to print without exposing a callback URL or cookie."""


def check(condition, message):
    if not condition:
        raise SmokeFailure(message)


@dataclass(frozen=True)
class Grant:
    subject: str
    nonce: str
    challenge: str
    invalid_claim: str


class Issuer(HTTPServer):
    def __init__(self, callback):
        super().__init__(("127.0.0.1", 0), IssuerHandler)
        # Browsers scope cookies by hostname, even between different ports.
        self.url = f"http://localhost:{self.server_port}"
        self.callback = callback
        self.client = "fixture-client"
        self.secret = secrets.token_urlsafe(32)
        self.key = RSAKey.generate_key(parameters={"kid": "fixture"})
        self.other_key = RSAKey.generate_key(parameters={"kid": "fixture"})
        self.codes: dict[str, Grant] = {}

    def metadata(self):
        return {
            "issuer": self.url,
            "authorization_endpoint": self.url + "/authorize",
            "token_endpoint": self.url + "/token",
            "jwks_uri": self.url + "/keys",
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["RS256"],
            "token_endpoint_auth_methods_supported": ["client_secret_basic"],
            "code_challenge_methods_supported": ["S256"],
            "scopes_supported": ["openid"],
        }

    def id_token(self, grant):
        now = int(time.time())
        claims = {
            "sub": grant.subject, "aud": self.client, "iss": self.url,
            "iat": now, "exp": now + 300, "nonce": grant.nonce,
        }
        overrides = {
            "nonce": {"nonce": "other-nonce"},
            "expired": {"iat": now - 7200, "exp": now - 3600},
            "aud": {"aud": "other-client"},
            "iss": {"iss": self.url + "/other"},
            "azp": {"azp": "other-client"},
        }
        claims.update(overrides.get(grant.invalid_claim, {}))
        key = self.other_key if grant.invalid_claim == "signature" else self.key
        return jwt.encode({"alg": "RS256", "kid": "fixture"}, claims, key)


class IssuerHandler(BaseHTTPRequestHandler):
    server: Issuer

    def log_message(self, format, *args):
        # A default access log includes authorization codes and state.
        pass

    def json(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        parsed = urlsplit(self.path)
        if parsed.path == "/.well-known/openid-configuration":
            self.json(self.server.metadata())
        elif parsed.path == "/keys":
            self.json({"keys": [self.server.key.as_dict(private=False)]})
        elif parsed.path == "/authorize":
            try:
                self.authorize(parse_qs(parsed.query))
            except (KeyError, SmokeFailure):
                self.send_error(400, "Invalid authorization request")
        else:
            self.send_error(404)

    def authorize(self, query):
        expected = {
            "client_id": self.server.client, "redirect_uri": self.server.callback,
            "response_type": "code", "code_challenge_method": "S256",
        }
        check(all(query.get(k) == [v] for k, v in expected.items()), "Invalid parameters")
        check("openid" in query["scope"][0].split(), "Missing openid scope")
        code = secrets.token_urlsafe(32)
        grant = Grant(
            self.headers["X-Fixture-Subject"], query["nonce"][0],
            query["code_challenge"][0], self.headers.get("X-Fixture-Invalid", ""),
        )
        check(grant.subject and query.get("state"), "Missing subject or state")
        self.server.codes[code] = grant
        query_string = urlencode({"code": code, "state": query["state"][0]})
        self.send_response(302)
        self.send_header("Location", self.server.callback + "?" + query_string)
        self.end_headers()

    def do_POST(self):
        if self.path != "/token":
            self.send_error(404)
            return
        try:
            credentials = f"{self.server.client}:{self.server.secret}".encode()
            basic = "Basic " + base64.b64encode(credentials).decode()
            check(self.headers.get("Authorization") == basic, "Invalid client credentials")
            body = self.rfile.read(int(self.headers["Content-Length"]))
            form = parse_qs(body.decode())
            check(form["grant_type"] == ["authorization_code"], "Invalid grant type")
            check(form["redirect_uri"] == [self.server.callback], "Invalid redirect URI")
            grant = self.server.codes.pop(form["code"][0])
            digest = hashlib.sha256(form["code_verifier"][0].encode()).digest()
            challenge = base64.urlsafe_b64encode(digest).decode().rstrip("=")
            check(grant.challenge == challenge, "S256 verification failed")
        except (KeyError, ValueError, SmokeFailure):
            self.send_error(400, "Invalid token request")
            return
        self.json({
            "access_token": secrets.token_urlsafe(32), "token_type": "Bearer",
            "expires_in": 300, "id_token": self.server.id_token(grant),
        })


@dataclass(frozen=True)
class Member:
    subject: str
    user_id: str
    machine_id: str


def seed(database, members):
    schema = (ROOT / "migrations" / "0001_initial.sql").read_text(encoding="utf-8")
    with closing(sqlite3.connect(database)) as connection, connection:
        connection.executescript(schema)
        for member in members:
            connection.execute(
                "INSERT INTO users (id, username, password_hash) VALUES (?, ?, ?)",
                (member.user_id, member.subject, "unused-local-password-hash"),
            )
            connection.execute(
                "INSERT INTO machines (id, owner_id, name, os, arch, credential_hash) "
                "VALUES (?, ?, ?, ?, ?, ?)",
                (member.machine_id, member.user_id, "offline-" + member.subject,
                 "test-os", "test-arch", secrets.token_hex(32)),
            )


def browser():
    session = requests.Session()
    session.trust_env = False
    return session


def get(session, url, **kwargs):
    return session.get(url, timeout=5, allow_redirects=False, **kwargs)


def start_login(session, origin, issuer, subject, invalid=""):
    start = get(session, origin + "/api/auth/oidc/start")
    check(start.is_redirect, "ErGent did not redirect to the issuer")
    target = start.headers["Location"]
    check(target.startswith(issuer.url + "/authorize?"), "Unexpected authorization endpoint")
    headers = {"X-Fixture-Subject": subject, "X-Fixture-Invalid": invalid}
    consent = get(session, target, headers=headers)
    check(consent.status_code == 302, "The issuer rejected ErGent's authorization request")
    callback = consent.headers["Location"]
    check(callback.startswith(issuer.callback + "?"), "Unexpected callback endpoint")
    return callback


def finish_login(session, callback, destination):
    result = get(session, callback)
    check(result.is_redirect and result.headers["Location"] == destination,
          "Unexpected login callback result")


def check_guest(session, origin):
    for path in ("/api/v1/auth/me", "/api/v1/machines"):
        check(get(session, origin + path).status_code == 401, "Anonymous access allowed at " + path)


def check_member(origin, issuer, member):
    with browser() as session:
        csrf = get(session, origin + "/api/v1/auth/csrf")
        old_cookie = session.cookies.get("ergent_session")
        check(csrf.status_code == 200 and old_cookie, "Could not obtain an anonymous session")
        callback = start_login(session, origin, issuer, member.subject)
        finish_login(session, callback, "/")
        cookie = session.cookies.get("ergent_session")
        check(cookie and cookie != old_cookie, "Login did not rotate the session cookie")
        me = get(session, origin + "/api/v1/auth/me")
        expected_user = {"id": member.user_id, "username": member.subject}
        check(me.status_code == 200 and me.json()["data"] == expected_user,
              "OIDC identity was not linked to the expected local user")
        inventory = get(session, origin + "/api/v1/machines")
        check(inventory.status_code == 200, "Device inventory failed")
        machines = inventory.json()["data"]["items"]
        check([machine["id"] for machine in machines] == [member.machine_id],
              "Device inventory did not contain exactly the current member's device")
        check(machines[0]["online"] is False, "Synthetic device unexpectedly online")

        finish_login(session, callback, ERROR_REDIRECT)
        csrf = get(session, origin + "/api/v1/auth/csrf").json()["data"]["csrfToken"]
        logout = session.post(origin + "/api/v1/auth/logout", timeout=5, allow_redirects=False,
                              headers={"Origin": origin, "X-CSRF-Token": csrf})
        check(logout.status_code == 204, "Local logout failed")
        check_guest(session, origin)
    print(f"PASS {member.subject}: signed login, user ID, device isolation, replay and logout")


def run_cases(origin, issuer, members):
    with browser() as session:
        check_guest(session, origin)
    print("PASS anonymous inventory and profile protection")
    for member in members:
        check_member(origin, issuer, member)

    subject = members[0].subject
    for invalid in ("unbound", "signature", "nonce", "expired", "aud", "iss", "azp"):
        with browser() as session:
            principal = "unbound-member" if invalid == "unbound" else subject
            callback = start_login(session, origin, issuer, principal, invalid)
            finish_login(session, callback, ERROR_REDIRECT)
            check_guest(session, origin)
        print(f"PASS denied {invalid} fixture")

    with browser() as first, browser() as second:
        callback = start_login(first, origin, issuer, subject)
        finish_login(second, callback, ERROR_REDIRECT)
        check_guest(second, origin)
        finish_login(first, callback, "/")
    print("PASS callback bound to the initiating browser")


@contextmanager
def serving_issuer(callback):
    with Issuer(callback) as issuer:
        worker = threading.Thread(target=issuer.serve_forever, daemon=True)
        worker.start()
        try:
            yield issuer
        finally:
            issuer.shutdown()
            worker.join()


def wait_ready(process, origin):
    deadline = time.monotonic() + 15
    with browser() as session:
        while time.monotonic() < deadline:
            check(process.poll() is None, "ErGent exited during startup")
            try:
                response = get(session, origin + "/api/auth/oidc/status")
            except requests.ConnectionError:
                time.sleep(0.1)
                continue
            check(response.status_code == 200 and response.json()["data"]["enabled"] is True,
                  "The server must be built with OIDC support")
            return
    raise SmokeFailure("Timed out waiting for ErGent")


def smoke(binary):
    members = [Member(name, str(uuid4()), str(uuid4())) for name in ("member-a", "member-b")]
    with TemporaryDirectory(prefix="ergent-oidc-") as temp, ExitStack() as resources:
        port = resources.enter_context(socket.socket())
        port.bind(("127.0.0.1", 0))
        address = f"127.0.0.1:{port.getsockname()[1]}"
        origin = "http://" + address
        issuer = resources.enter_context(serving_issuer(origin + CALLBACK_PATH))
        database = Path(temp) / "test.sqlite"
        seed(database, members)
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith("ERGENT_")}
        env.update(
            ERGENT_OIDC_ISSUER=issuer.url, ERGENT_OIDC_CLIENT_ID=issuer.client,
            ERGENT_OIDC_CLIENT_SECRET=issuer.secret, NO_PROXY="localhost,127.0.0.1",
            ERGENT_OIDC_BINDINGS=json.dumps({m.subject: m.user_id for m in members}),
        )
        env["no_proxy"] = env["NO_PROXY"]
        args = [str(binary), "--database", str(database), "run", "--tls-mode", "dev-http",
                "--origin", origin, "--listen", address, "--web", str(Path(temp) / "web")]
        # Keep ErGent's port reserved while the issuer obtains its own listener.
        port.close()
        process = subprocess.Popen(
            args, cwd=temp, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        try:
            wait_ready(process, origin)
            run_cases(origin, issuer, members)
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    executable = "ergent-server.exe" if os.name == "nt" else "ergent-server"
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--server", type=Path, default=ROOT / "target" / "debug" / executable)
    binary = parser.parse_args().server.resolve()
    if not binary.is_file():
        parser.error("Server binary not found; build with cargo build --locked -p ergent-server")
    try:
        smoke(binary)
    except SmokeFailure as exc:
        sys.exit(f"FAIL {exc}")
    except (requests.RequestException, ValueError, KeyError):
        sys.exit("FAIL HTTP request or response was invalid; credential-bearing details omitted")
