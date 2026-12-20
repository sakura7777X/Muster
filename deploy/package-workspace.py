"""Pack a previously built Windows/Linux workspace (not a signed CLI update)."""
import argparse
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[1]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("platform", choices=("windows-x64", "linux-x64"))
    p.add_argument("--bin", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True, help="New .zip or .tar.gz file")
    args = p.parse_args()
    windows = args.platform == "windows-x64"
    if not args.out.name.endswith(".zip" if windows else ".tar.gz"):
        p.error("Use .zip for Windows or .tar.gz for Linux")
    git = ["git", "-C", str(ROOT)]
    subprocess.run([*git, "diff", "--quiet", "HEAD", "--", "src", "Cargo.lock", "Cargo.toml", "web", "deploy", "docs", "README.md"], check=True)
    rev = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    with (ROOT / "Cargo.toml").open("rb") as f:
        version = tomllib.load(f)["package"]["version"]
    manifest = json.dumps({"product":"Muster","version":version,"platform":args.platform,
                           "git":rev,"database_schema":7}, indent=2).encode() + b"\n"
    files = {"README.md": ROOT/"README.md"}
    files.update({path.relative_to(ROOT).as_posix():path for path in (ROOT/"web/dist").rglob("*")
                  if path.is_file() and not path.is_symlink()})
    # Only committed documents may travel with a workspace. Never glob the workspace root.
    names = subprocess.check_output([*git,"ls-files","-z","--","docs"]).decode().split("\0")
    files.update({name:ROOT/name for name in names if name})
    binaries = ["muster", "muster-server", "muster-release"]
    if windows:
        binaries.append("muster-desktop")
        binaries = [name+".exe" for name in binaries]
        files.update({name:ROOT/"deploy"/name for name in ("Start-Muster.cmd","Muster.ico")})
    else:
        files.update({"deploy/"+name:ROOT/"deploy"/name for name in
                      ("muster.service","muster-daemon.service","Caddyfile","Caddyfile.subpath","Caddyfile.hidden","front/index.html")})
    files.update({name:args.bin/name for name in binaries})
    if "web/dist/index.html" not in files or not all(path.is_file() for path in files.values()):
        p.error("Missing release binary, documentation, or built web assets")
    if windows:
        with zipfile.ZipFile(args.out,"x",zipfile.ZIP_DEFLATED) as z:
            z.writestr("BUILD.json",manifest)
            for name,path in sorted(files.items()):
                z.write(path,name)
    else:
        with tarfile.open(args.out,"x:gz",format=tarfile.PAX_FORMAT) as t:
            info=tarfile.TarInfo("BUILD.json")
            info.size=len(manifest)
            t.addfile(info,io.BytesIO(manifest))
            for name,path in sorted(files.items()):
                info=t.gettarinfo(str(path),name)
                info.mode=0o755 if name in binaries else 0o644
                info.uid=info.gid=0
                info.uname=info.gname=""
                with path.open("rb") as f:
                    t.addfile(info,f)
    print(f"{args.out.name}: {args.platform} {version} {rev[:12]}")


if __name__ == "__main__":
    main()
