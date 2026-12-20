"""Exercise the shipped CLI, server, signer and stdio MCP against disposable data."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

# The workspace under test reports the version it was built as.
VERSION = __import__("tomllib").loads(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)),"..","Cargo.toml"),encoding="utf-8").read())["package"]["version"]


def exercise(bindir, web, root, large):
    suffix = ".exe" if os.name == "nt" else ""
    cli, srv, signer = [bindir / (n + suffix) for n in ("muster", "muster-server", "muster-release")]
    db = root / "workspace"
    env = {**os.environ, "NO_PROXY": "localhost,127.0.0.1"}
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    origin = f"http://localhost:{port}"
    url = origin + "/muster"
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def run(exe, *args, stdin="", fail=False):
        p = subprocess.run([exe, *map(str, args)], cwd=root, env=env, input=stdin,
                           text=True, encoding="utf8", capture_output=True, timeout=240)
        if (p.returncode == 0) == fail:
            raise AssertionError(f"{exe.name} returned {p.returncode}: {p.stderr[:250]}")
        return p.stdout.strip()

    def admin(*args, **kw):
        return run(srv, "--data", db, *args, **kw)

    def client(home, *args, fail=False, stdin=""):
        v = run(cli, "--home", root / home, "--json", *args, fail=fail, stdin=stdin)
        return None if fail else json.loads(v)

    def api(route, body=None, method=None, cookie=None):
        headers = {"Origin": origin}
        if cookie:
            headers["Cookie"] = cookie
        if body is not None and not isinstance(body, bytes):
            headers["Content-Type"] = "application/json"
            body = json.dumps(body).encode()
        return http.open(urllib.request.Request(url + "/api/v1/" + route, data=body,
                                                method=method, headers=headers), timeout=30)

    @contextlib.contextmanager
    def serve():
        p = subprocess.Popen([srv, "--data", db, "serve", "--origin", url, "--port", str(port),
                              "--web", web, "--storage-mib", "4096"], cwd=root, env=env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                assert p.poll() is None, "Server exited"
                try:
                    with api("health") as r:
                        assert json.load(r)["version"] == VERSION
                    break
                except urllib.error.URLError:
                    time.sleep(.05)
            else:
                raise AssertionError("Server not ready")
            yield
        finally:
            p.terminate()
            p.wait(timeout=10)

    def enroll(home, code):
        client(home, "enroll", "--server", url, "--label", home, "--closed", stdin=code)

    def mcp(home, name, args):
        frames = [{"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
                  {"method": "notifications/initialized"},
                  {"id": 2, "method": "tools/call", "params": {"name": name, "arguments": args}}]
        raw = run(cli, "--home", root/home, "mcp",
                  stdin="".join(json.dumps({"jsonrpc": "2.0", **f})+"\n" for f in frames))
        handshake, result = map(json.loads, raw.splitlines())
        assert handshake["result"]["protocolVersion"] == "2025-06-18"
        assert not result["result"]["isError"], result["result"]["content"]
        return json.loads(result["result"]["content"][0]["text"])

    chunk = 4 * 1024**2
    size = 1536 * 1024**2 if large else chunk * 2 + 19
    if shutil.disk_usage(root).free < size * 5 + 512 * 1024**2:
        raise RuntimeError("Insufficient spare disk for an isolated exercise")
    source = root / "sample.bin"
    first = secrets.token_bytes(chunk)
    with source.open("wb") as f:
        f.write(first)
        f.seek(size-1)
        f.write(b"!")
    with source.open("rb") as f:
        sha = hashlib.file_digest(f, "sha256").hexdigest()
    code = admin("init", "Owner")
    with serve():
        enroll("owner", code)
        enroll("worker", admin("add", "Worker"))
        enroll("peer", admin("add", "Peer"))
        enroll("guest", admin("add", "Guest", "--role", "restricted", "--manager", "Worker"))
        pin = str(100000+secrets.randbelow(900000))
        admin("set-pin", "Worker", stdin=pin)
        with api("web/bind", {"key": admin("web-key", "Worker"), "pin": pin, "label": "lab"}) as r:
            cookie = r.headers["Set-Cookie"].split(";")[0]
        public = next(s["id"] for s in client("worker", "spaces") if s["kind"] == "public")
        client("worker", "mkdir", "/public/daily")
        damaged = {"space":public,"path":"retry.txt","size":3,"sha":hashlib.sha256(b"yes").hexdigest()}
        with api("drive/uploads",damaged,cookie=cookie) as r:
            broken = json.load(r)["upload"]
        with api(f"drive/uploads/{broken}?offset=0",b"bad","PUT",cookie) as r:
            assert json.load(r)["offset"] == 3
        try:
            api(f"drive/uploads/{broken}/finish",{},cookie=cookie).close()
        except urllib.error.HTTPError as e:
            with e:
                assert e.code == 422
        else:
            raise AssertionError("Published damaged bytes")
        with api("drive/uploads",damaged,cookie=cookie) as r:
            fresh = json.load(r)
            assert fresh["upload"] != broken and fresh["offset"] == 0
        with api("drive/uploads/"+fresh["upload"]+"/cancel",{},cookie=cookie):
            pass
        upload = {"space": public, "path": "daily/report.bin", "size": size, "sha": sha}
        with api("drive/uploads", upload, cookie=cookie) as r:
            session = json.load(r)["upload"]
        with api(f"drive/uploads/{session}?offset=0", first, "PUT", cookie) as r:
            assert json.load(r)["offset"] == chunk
        block = 256 * 1024
        for index in (3, 1, 3):
            start = chunk + block * index
            with api(f"drive/uploads/{session}?parallel=true&offset={start}", bytes(block), "PUT", cookie) as r:
                ack = json.load(r)
                assert ack["offset"] == chunk and ack["accepted"] == start + block
        try:
            api(f"drive/uploads/{session}/finish", {}, cookie=cookie).close()
        except urllib.error.HTTPError as e:
            assert e.code == 409
        else:
            raise AssertionError("Published a sparse upload with holes")
        assert client("worker", "ls", "/public/daily")["items"] == []
    with serve():
        with api("drive/uploads", upload, cookie=cookie) as r:
            resumed = json.load(r)
            assert resumed["upload"] == session and resumed["offset"] == chunk
            assert resumed["parts"] == [chunk+block,chunk+3*block]
        client("worker", "cp", source, "/public/daily/report.bin")
        entry, = client("peer", "ls", "/public/daily")["items"]
        assert entry["size"] == size and entry["sha"] == sha
        client("worker", "mv", "/public/daily", "/public/renamed")
        assert client("peer", "ls", "/public/renamed")["items"][0]["id"] == entry["id"]
        client("worker", "mv", "/public/renamed", "/public/daily")
        client("guest", "ls", f"/space/{public}/daily", fail=True)
        client("peer", "rm", "/public/daily/report.bin", fail=True)
        client("peer", "pull", "/public/daily", root/"received")
        with (root/"received/report.bin").open("rb") as f:
            assert hashlib.file_digest(f, "sha256").hexdigest() == sha
        collision = root/"collision"
        (collision/"report.bin").mkdir(parents=True)
        client("peer", "pull", "/public/daily", collision, fail=True)
        assert list((collision/"report.bin").iterdir()) == []
        print(f"PASS {size} bytes: legacy prefix {chunk}, sparse restart, duplicate ACK, range download, SHA-256, ACL", flush=True)
        task = mcp("worker", "send", {"space": public, "text": "QA", "assignee": "Peer", "key": "workbench-mcp-send"})
        claimed = mcp("peer", "claim", {"id": task["id"], "version": 1, "key": "workbench-mcp-claim"})
        mcp("peer", "done", {"id": task["id"], "version": claimed["version"], "text": "done", "key": "workbench-mcp-done"})
        outbox = root/"worker/exchange/outbox"
        outbox.mkdir(parents=True, mode=0o700)
        os.chmod(outbox.parent, 0o700)
        (outbox/"notes.txt").write_bytes(b"handoff")
        mcp("worker", "drive_put", {"name": "notes.txt", "path": "/public/notes.txt"})
        mcp("peer", "drive_get", {"path": "/public/notes.txt"})
        note, = (root/"peer/exchange/inbox").glob("*-notes.txt")
        assert note.read_bytes() == b"handoff"
        client("worker", "rm", "/public/notes.txt")
        trash, = client("worker", "ls", "/public", "--trash")["items"]
        client("worker", "untrash", trash["id"])
        client("worker", "rm", "/public/notes.txt")
        worker = client("worker", "status")["device"]
        client("worker", "daemon", "--once", fail=True)
        client("worker", "policy", "on")
        client("worker", "daemon", "--once")
        def reading(viewer):
            status = client(viewer, "fleet")
            assert bool(status["host"]) == (viewer == "owner")
            return next(item["last"] for item in status["items"] if item["id"] == worker)

        assert reading("owner")["mem_total"] > 0
        assert reading("peer") is None
        assert reading("guest") is None
        client("peer", "metrics", worker, fail=True)
        grant = client("peer", "access", "request", worker, "--scope", "view", "--reason", "QA")["id"]
        client("peer", "access", "approve", grant, fail=True)
        client("worker", "access", "approve", grant)
        assert client("peer", "metrics", worker)["last"]["mem_total"] > 0
        assert reading("peer")["mem_total"] > 0
        client("worker", "access", "revoke", grant)
        assert reading("peer") is None
        client("peer", "metrics", worker, fail=True)
        print("PASS MCP handoff and scoped exchange; trash/restore; local probe opt-in and signed access approval and revocation", flush=True)
        keys = root/"test-keys"
        run(signer, "keygen", keys)
        bundle = root/"bundle"
        run(signer, "publish", "--key", keys/"release.pk8", "--binary", cli, "--output", bundle,
            "--sequence", 42, "--version", "0.3.0", "--os", {"win32":"windows","darwin":"macos"}.get(os.sys.platform,"linux"),
            "--arch", {"amd64":"x86_64","arm64":"aarch64"}.get(platform.machine().lower(),platform.machine().lower()))
        client("worker", "update", "trust", keys/"release.pub")
        sig = bundle/"release.sig"
        good = sig.read_bytes()
        sig.write_bytes(b"invalid")
        client("worker", "update", "apply", bundle, fail=True)
        sig.write_bytes(good)
        assert client("worker", "update", "apply", bundle)["current"] == 42
        assert client("worker", "managed", "--", "--json", "check")["pending"] == 0
        client("worker", "update", "rollback")
        client("worker", "update", "apply", bundle, fail=True)
        print("PASS offline release signature, healthy activation, rollback and stale-sequence rejection", flush=True)
        admin("backup", root/"snapshot")
        client("worker", "purge", trash["id"], "--confirmed")
    original = db
    db = root/"restored"
    admin("restore", root/"snapshot")
    with serve():
        client("worker", "check", fail=True)
        enroll("fresh", admin("invite", "Worker"))
        assert client("fresh", "ls", "/public/daily")["items"][0]["sha"] == sha
        restored_trash, = client("fresh","ls","/public","--trash")["items"]
        assert restored_trash["id"] == trash["id"]
        client("fresh","untrash",restored_trash["id"])
        client("fresh","pull","/public/notes.txt",root/"recovered-notes.txt")
        assert (root/"recovered-notes.txt").read_bytes() == b"handoff"
        with (db/"objects"/session).open("rb") as f:
            assert hashlib.file_digest(f,"sha256").hexdigest() == sha
    db = original
    with serve():
        # Startup sweep completes committed tombstones, including a prior process's purge.
        with contextlib.closing(sqlite3.connect(db/"muster.sqlite")) as conn:
            for _ in range(50):
                if conn.execute("SELECT count(*) FROM drive_garbage").fetchone()[0] == 0:
                    break
                time.sleep(.1)
            assert not conn.execute("SELECT count(*) FROM drive_garbage").fetchone()[0]
        assert [p.name for p in (db/"objects").iterdir()] == [session]
    print("PASS verified new-directory restore, old device invalidation, physical garbage collection",flush=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bin", type=Path, required=True)
    p.add_argument("--web", type=Path, required=True)
    p.add_argument("--large", action="store_true", help="Exercise a real 1.5 GiB upload/download")
    opts = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="muster-workbench-") as tmp:
        exercise(opts.bin.resolve(), opts.web.resolve(), Path(tmp), opts.large)
