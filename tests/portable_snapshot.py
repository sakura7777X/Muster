"""Make/verify a synthetic recovery fixture on two hosts, without copying identities."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.request

# The workspace under test reports the version it was built as.
VERSION = __import__("tomllib").loads(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)),"..","Cargo.toml"),encoding="utf-8").read())["package"]["version"]


def exercise(action, fixture, binaries, web, lab):
    exe = ".exe" if os.name == "nt" else ""
    server, cli = (binaries / (name + exe) for name in ("muster-server", "muster"))
    data = lab / "data"
    env = {**os.environ, "NO_PROXY": "localhost,127.0.0.1"}
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    site = f"http://localhost:{port}/recovery"

    def run(argv, stdin="", reject=False):
        p = subprocess.run(argv, cwd=lab, env=env, input=stdin, text=True, encoding="utf8",
                           capture_output=True, timeout=30)
        if (p.returncode == 0) == reject:
            raise AssertionError(f"{Path(argv[0]).name}: unexpected exit {p.returncode}")
        return p.stdout.strip()

    def admin(*args):
        return run([server, "--data", data, *args])

    def client(member, *args, stdin="", reject=False):
        value = run([cli, "--home", lab/member, "--json", *args], stdin, reject)
        return None if reject else json.loads(value)

    def enroll(member, invite):
        client(member, "enroll", "--server", site, "--label", member, "--closed", stdin=invite)

    if action == "make":
        fixture.mkdir(mode=0o700, exist_ok=False)
        owner_invite = admin("init", "Owner")
    else:
        info = json.loads((fixture/"expected.json").read_text(encoding="ascii"))
        assert info["format"] == "muster-synthetic-recovery-v1"
        admin("restore", fixture/"snapshot")
        with contextlib.closing(sqlite3.connect(data/"muster.sqlite")) as db:
            assert db.execute("SELECT count(*) FROM devices WHERE active=1").fetchone() == (0,)
            assert db.execute("SELECT count(*) FROM sessions").fetchone() == (0,)
    proc = subprocess.Popen([server, "--data", data, "serve", "--web", web,
                             "--origin", site, "--port", str(port)], cwd=lab, env=env,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            assert proc.poll() is None, "Fixture server exited"
            try:
                with http.open(site+"/api/v1/health", timeout=2) as response:
                    assert json.load(response)["version"] == VERSION
                break
            except OSError:
                time.sleep(.05)
        else:
            raise AssertionError("Fixture server not ready")
        if action == "make":
            enroll("Owner", owner_invite)
            enroll("Worker", admin("add", "Worker"))
            enroll("Guest", admin("add", "Guest", "--role", "restricted", "--manager", "Worker"))
            payload = secrets.token_bytes(1024**2)
            sample = lab/"sample.bin"
            sample.write_bytes(payload)
            msg = client("Owner", "send", "--to", "Worker", "--file", sample, "--assign", "Worker")
            client("Worker", "cp", sample, "/mine/handoff/sample.bin")
            admin("backup", fixture/"snapshot")
            info = {"format": "muster-synthetic-recovery-v1", "task": msg["id"],
                    "sha256": hashlib.sha256(payload).hexdigest()}
            (fixture/"expected.json").write_text(json.dumps(info), encoding="ascii")
            print("PASS disposable snapshot produced; no local identity included")
        else:
            enroll("Worker", admin("invite","Worker"))
            assert client("Worker","show",str(info["task"]))["task"]["review"]
            client("Worker","get",str(info["task"]),"--out","chat.bin")
            client("Worker","pull","/mine/handoff/sample.bin",lab/"drive.bin")
            for n in ("chat.bin","drive.bin"):
                assert hashlib.sha256((lab/n).read_bytes()).hexdigest() == info["sha256"]
            enroll("Guest",admin("invite","Guest"))
            assert [s["kind"] for s in client("Guest","spaces")] == ["box"]
            client("Guest","show",str(info["task"]),reject=True)
            print("PASS fresh-host restore: new identities, pending review, matching chat/drive bytes, restricted box")
    finally:
        proc.terminate()
        proc.wait(timeout=10)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["make","verify"])
    p.add_argument("fixture", type=Path)
    p.add_argument("--bin",type=Path,required=True)
    p.add_argument("--web",type=Path,required=True)
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="muster-portable-") as tmp:
        exercise(args.action,args.fixture.resolve(),args.bin.resolve(),args.web.resolve(),Path(tmp))
