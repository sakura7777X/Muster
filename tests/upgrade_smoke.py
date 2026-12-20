"""Exercise a real alpha.4 -> 0.3.0 upgrade without opening an installed workspace."""

import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

# The workspace under test reports the version it was built as.
VERSION = __import__("tomllib").loads(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)),"..","Cargo.toml"),encoding="utf-8").read())["package"]["version"]


def exercise(old, new, web, lab):
    binary = old
    data = lab / "workspace"
    env = {**os.environ, "NO_PROXY": "localhost,127.0.0.1"}
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"http://localhost:{port}"
    url = origin + "/muster"

    def run(name, args, stdin=None, reject=False):
        proc = subprocess.run([binary / name, *args], cwd=lab, env=env, text=True,
                              input=stdin or "", capture_output=True, timeout=40)
        # Do not print command outputs: some successful admin operations issue credentials.
        if (proc.returncode == 0) == reject:
            raise RuntimeError(f"Unexpected exit status from {name}: {proc.returncode}")
        return proc.stdout.strip()

    def admin(*args, stdin=None):
        return run("muster-server", ["--data", data, *args], stdin)

    def cli(member, *args, stdin=None, reject=False):
        out = run("muster", ["--home", lab / member, "--json", *args], stdin, reject)
        return None if reject else json.loads(out)

    def enroll(home, invite):
        cli(home, "enroll", "--server", url, "--label", home, "--closed", stdin=invite)

    def api(route, payload=None, cookie=None, expected=200):
        headers = {"Origin": origin, "Content-Type": "application/json"}
        if cookie:
            headers["Cookie"] = cookie
        req = urllib.request.Request(url + "/api/v1/" + route, headers=headers,
                                     data=None if payload is None else json.dumps(payload).encode())
        try:
            response = http.open(req, timeout=5)
        except urllib.error.HTTPError as exc:
            response = exc
        with response:
            assert response.status == expected, (route, response.status)
            return json.load(response), response.headers

    @contextlib.contextmanager
    def serving(version):
        proc = subprocess.Popen([binary / "muster-server", "--data", data, "serve", "--web", web,
                                 "--origin", url, "--port", str(port)], env=env, cwd=lab,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                if proc.poll() is not None:
                    raise RuntimeError("Isolated server failed to start")
                try:
                    assert api("health")[0]["version"] == version
                    break
                except urllib.error.URLError:
                    time.sleep(0.05)
            else:
                raise RuntimeError("Isolated server did not become ready")
            yield
        finally:
            proc.terminate()
            proc.wait(timeout=10)

    invite = admin("init", "Owner")
    pin = str(100000 + secrets.randbelow(900000))
    attachment = lab / "sample.bin"
    attachment.write_bytes(secrets.token_bytes(1024 * 1024))
    expected_digest = hashlib.sha256(attachment.read_bytes()).digest()
    with serving("0.1.0-alpha.4"):
        enroll("owner-pc", invite)
        enroll("worker", admin("add", "Worker"))
        admin("set-pin", "Owner", stdin=pin)
        _, headers = api("web/bind", {"key": admin("web-key", "Owner"), "pin": pin, "label": "lab"})
        cookie = headers["Set-Cookie"].split(";", 1)[0]
        msg = cli("owner-pc", "send", "--to", "Worker", "--file", attachment, "--assign", "Worker")
        assert cli("worker", "check")["pending"] == 1
        admin("backup", lab / "old-snapshot")
        # Even a new admin's read command must not migrate a live alpha server.
        attempt = subprocess.run([new / "muster-server", "--data", data, "members"], capture_output=True)
        assert attempt.returncode and b"Server already running" in attempt.stderr
    binary = new
    with serving(VERSION):
        api("me", cookie=cookie, expected=423)
        api("web/unlock", {"pin": pin}, cookie)
        assert api("me", cookie=cookie)[0]["name"] == "Owner"
        cli("worker", "get", str(msg["id"]), "--out", "after.bin")
        assert hashlib.sha256((lab / "after.bin").read_bytes()).digest() == expected_digest
        assert cli("worker", "check")["pending"] == 1
        enroll("guest", admin("add", "Guest", "--role", "restricted", "--manager", "Worker"))
        assert [s["kind"] for s in cli("guest", "spaces")] == ["box"]
        cli("guest", "show", str(msg["id"]), reject=True)
        box = cli("guest", "send", "--to", "Worker", "--text", "handoff")
        assert cli("worker", "show", str(box["id"]))["text"] == "handoff"
        with http.open(url + "/manifest.webmanifest", timeout=5) as res:
            assert json.load(res)["scope"] == "./"
        admin("backup", lab / "new-snapshot")
    data = lab / "restored"
    admin("restore", lab / "new-snapshot")
    with serving(VERSION):
        cli("worker", "check", reject=True)
        enroll("fresh", admin("invite", "Worker"))
        assert cli("fresh", "show", str(msg["id"]))["task"]["review"]
        cli("fresh", "get", str(msg["id"]), "--out", "restored.bin")
        assert hashlib.sha256((lab / "restored.bin").read_bytes()).digest() == expected_digest
    print("PASS alpha.4 -> 0.3.0: existing device, PIN-only unlock, scoped box, "
          "pending task, 1 MiB attachment before/after restore, revoked old identity")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("previous", "current", "web"):
        parser.add_argument("--" + option, type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="muster-upgrade-") as tmp:
        exercise(args.previous.resolve(), args.current.resolve(), args.web.resolve(), Path(tmp))
