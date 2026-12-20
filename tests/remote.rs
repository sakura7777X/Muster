mod common;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use common::*;
use serde_json::Value;

const SLOW: &str = if cfg!(windows) {
    "ping -n 40 127.0.0.1"
} else {
    "sleep 40"
};

/// X owner, A main (chief), B bee and bob (agents), C cee (bee's), D dee (relay).
fn workspace() -> Site {
    let mut site = Site::new();
    let invite = site.admin(&["init", "owner"]);
    site.start();
    success(site.enroll("owner", &invite));
    site.add_as("main", "chief", None);
    site.add_as("bee", "agent", None);
    site.add_as("bob", "agent", None);
    site.add_as("cee", "restricted", Some("bee"));
    site.add_as("dee", "dropzone", None);
    site
}

fn grant(site: &Site, from: &str, target: &str, scope: &str) -> String {
    let id = site.run(
        from,
        &[
            "access",
            "request",
            target,
            "--scope",
            scope,
            "--reason",
            "test",
            "--minutes",
            "5",
        ],
    )["id"]
        .as_i64()
        .unwrap()
        .to_string();
    assert_eq!(
        site.run(target, &["access", "approve", &id])["status"],
        "approved"
    );
    id
}

#[test]
fn a_machine_is_closed_until_its_own_switches_open_it() {
    let mut site = workspace();
    let _bee = site.daemon("bee");
    // The chief may control agents, but bee has not opted in to anything yet.
    assert!(
        site.fails("main", &["exec", "bee", "--", "echo", "hi"])
            .contains("local switch is off")
    );
    assert!(
        site.fails("main", &["ps", "bee"])
            .contains("does not report")
    );
    assert!(
        site.fails("main", &["peer", "ls", "bee"])
            .contains("shared folder is switched off")
    );
    // A service that is not running is offline, not silently permissive.
    assert!(
        site.fails("main", &["exec", "bob", "--", "echo", "hi"])
            .contains("not connected")
    );

    site.run("bee", &["policy", "metrics", "on"]);
    site.run("bee", &["policy", "remote", "managed"]);
    let shared = site.root.path().join("bee-share");
    site.run(
        "bee",
        &["policy", "files", "on", "--dir", shared.to_str().unwrap()],
    );
    let out = site.output("main", &["exec", "bee", "--", "echo", "hello-from-bee"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("hello-from-bee"));
    let out = site.output("main", &["exec", "bee", "--", "exit", "7"]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    let ps = site.run("main", &["ps", "bee"]);
    assert!(ps["count"].as_u64().unwrap() > 0 && ps["items"][0]["name"].is_string());

    // Shared folder: upload, list, download, and no overwriting or escaping.
    fs::write(site.root.path().join("note.txt"), "shared bytes").unwrap();
    site.run("main", &["peer", "put", "bee", "note.txt", "inbox/"]);
    assert_eq!(
        fs::read_to_string(shared.join("inbox/note.txt")).unwrap(),
        "shared bytes"
    );
    assert!(
        site.fails("main", &["peer", "put", "bee", "note.txt", "inbox/"])
            .contains("already_exists")
    );
    assert!(
        site.fails("main", &["peer", "ls", "bee", "../"])
            .contains("invalid_path")
    );
    assert_eq!(
        site.run("main", &["peer", "ls", "bee", "inbox"])["items"][0]["name"],
        "note.txt"
    );
    site.run(
        "main",
        &["peer", "get", "bee", "inbox/note.txt", "back.txt"],
    );
    assert_eq!(
        fs::read_to_string(site.root.path().join("back.txt")).unwrap(),
        "shared bytes"
    );
    // Agents share folders with each other, but do not command each other.
    assert_eq!(
        site.run("bob", &["peer", "ls", "bee", "inbox"])["items"][0]["name"],
        "note.txt"
    );
    assert!(
        site.fails("bob", &["exec", "bee", "--", "echo", "hi"])
            .contains("approve first")
    );
    assert!(site.fails("bob", &["ps", "bee"]).contains("approve first"));
    // bee is unattended (`managed`): the owner reaches it directly and approves others'
    // requests from the workspace. The requester cannot approve itself.
    assert!(
        site.output("owner", &["exec", "bee", "--", "echo", "ok"])
            .status
            .success()
    );
    let id = site.run(
        "bob",
        &[
            "access",
            "request",
            "bee",
            "--scope",
            "exec",
            "--reason",
            "pair",
            "--minutes",
            "5",
        ],
    )["id"]
        .as_i64()
        .unwrap()
        .to_string();
    assert!(
        site.fails("bob", &["access", "approve", &id])
            .contains("Approve on the machine")
    );
    assert_eq!(
        site.run("owner", &["access", "approve", &id])["status"],
        "approved"
    );
    let out = site.output("bob", &["exec", "bee", "--", "echo", "via-workspace"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("via-workspace"),
        "{out:?}"
    );
    site.run("owner", &["access", "revoke", &id]);
    assert!(
        site.fails("bob", &["exec", "bee", "--", "echo", "hi"])
            .contains("approve first")
    );
    // The restricted machine cannot even name its manager's peers, or use its manager's folder.
    assert!(
        site.fails("cee", &["exec", "bob", "--", "echo", "hi"])
            .contains("No computer named")
    );
    assert!(
        site.fails("cee", &["peer", "ls", "bee"])
            .contains("approve first")
    );
    // The relay is the chief's to run; agents may only use its folder.
    let _dee = site.daemon("dee");
    site.run("dee", &["policy", "remote", "managed"]);
    assert!(
        site.output("main", &["exec", "dee", "--", "echo", "ok"])
            .status
            .success()
    );
    assert!(
        site.fails("bee", &["exec", "dee", "--", "echo", "no"])
            .contains("approve first")
    );
    assert!(
        site.fails(
            "bee",
            &[
                "access", "request", "dee", "--scope", "exec", "--reason", "x"
            ]
        )
        .contains("404")
    );

    // An agent runs its own restricted machine directly; the chief does not.
    let _cee = site.daemon("cee");
    site.run("cee", &["policy", "remote", "managed"]);
    assert!(
        site.output("bee", &["exec", "cee", "--", "echo", "ok"])
            .status
            .success()
    );
    assert!(
        site.fails("main", &["exec", "cee", "--", "echo", "no"])
            .contains("approve first")
    );

    // The switch cuts a command that is already running, with no help from the server.
    let started = Instant::now();
    let child = site
        .cli("main")
        .args(["exec", "bee", "--", SLOW])
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_secs(2));
    site.run("bee", &["policy", "remote", "off"]);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success() && started.elapsed() < Duration::from_secs(20));
    assert!(
        site.fails("main", &["exec", "bee", "--", "echo", "hi"])
            .contains("local switch is off")
    );
    site.stop();
}

#[test]
fn approvals_are_signed_on_the_machine_and_die_with_it() {
    let mut site = workspace();
    let _owner = site.daemon("owner");
    let _bee = site.daemon("bee");
    site.run("owner", &["policy", "remote", "approve"]);
    site.run("bee", &["policy", "remote", "approve"]);
    // Nobody commands the owner's machine without asking, the chief included.
    assert!(
        site.fails("main", &["exec", "owner", "--", "echo", "hi"])
            .contains("approve first")
    );
    let id = site.run(
        "main",
        &[
            "access",
            "request",
            "owner",
            "--scope",
            "exec",
            "--reason",
            "fix build",
            "--minutes",
            "5",
        ],
    )["id"]
        .as_i64()
        .unwrap()
        .to_string();
    // Only the machine being reached can sign: another device of the workspace cannot.
    assert!(
        site.fails("bee", &["access", "approve", &id])
            .contains("No such request")
    );
    assert!(
        site.fails("main", &["access", "approve", &id])
            .contains("Approve on the machine")
    );
    assert!(
        site.fails("main", &["exec", "owner", "--", "echo", "hi"])
            .contains("approve first")
    );
    assert_eq!(
        site.run("owner", &["access", "approve", &id])["status"],
        "approved"
    );
    let out = site.output("main", &["exec", "owner", "--", "echo", "granted"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("granted"),
        "{out:?}"
    );
    // The approval is for commands by the chief's computer; nobody else inherits it.
    assert!(
        site.fails("bob", &["exec", "owner", "--", "echo", "hi"])
            .contains("approve first")
    );
    assert!(
        site.fails("main", &["proxy", "owner"])
            .contains("approve first")
    );

    // A server that marks a request approved on its own gets nowhere: the machine
    // has no record of it. This is what a compromised server could attempt.
    let forged = site.run(
        "bob",
        &[
            "access",
            "request",
            "owner",
            "--scope",
            "full",
            "--reason",
            "x",
            "--minutes",
            "5",
        ],
    )["id"]
        .as_i64()
        .unwrap();
    let db = rusqlite::Connection::open(site.data.join("muster.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "UPDATE access_grants SET status='approved',expires=unixepoch()+600 WHERE id=?",
        [forged],
    )
    .unwrap();
    assert!(
        site.fails("bob", &["exec", "owner", "--", "echo", "hi"])
            .contains("approve first")
    );
    // Nor does an approval survive a session signed by anyone but the approved computer.
    assert!(
        site.fails("bob", &["peer", "ls", "owner"])
            .contains("switched off")
    );

    // Revoking ends a running command; so does the machine's own cut-off.
    let child = site
        .cli("main")
        .args(["exec", "owner", "--", SLOW])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_secs(2));
    site.run("owner", &["access", "revoke", &id]);
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("withdrawn"),
        "{out:?}"
    );
    assert!(
        site.fails("main", &["exec", "owner", "--", "echo", "hi"])
            .contains("approve first")
    );

    let id = grant(&site, "bob", "bee", "exec");
    let started = Instant::now();
    let child = site
        .cli("bob")
        .args(["exec", "bee", "--", SLOW])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    thread::sleep(Duration::from_secs(2));
    let policy = site.run("bee", &["access", "cutoff"]);
    assert!(policy["devices"][0].is_i64());
    assert!(!child.wait_with_output().unwrap().status.success());
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(site.run("bee", &["policy"])["remote"], "off");
    let list = site.run("bob", &["access"]);
    let mine = list["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"].as_i64() == id.parse().ok())
        .unwrap();
    assert_eq!(mine["status"], "revoked");
    // History names who reached what, for both sides.
    assert!(
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind"] == "exec" && s["outcome"] != "")
    );

    // A revoked device loses its link and cannot be reached or reach out.
    let device = site.device("bee").to_string();
    site.admin(&["revoke", &device]);
    assert!(site.fails("bee", &["check"]).contains("401"));
    site.stop();
}

#[test]
fn ssh_tunnels_reach_only_the_local_ssh_port_and_retries_do_not_rerun() {
    let mut site = workspace();
    let _bee = site.daemon("bee");
    // Stands in for sshd on the controlled machine.
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            stream.write_all(b"SSH-2.0-test\r\n").unwrap();
            let mut buf = [0u8; 5];
            stream.read_exact(&mut buf).unwrap();
            stream
                .write_all(&buf.map(|b| b.to_ascii_uppercase()))
                .unwrap();
        }
    });
    site.run("bee", &["policy", "remote", "managed", "--ssh-port", &port]);
    let mut child = site
        .cli("main")
        .args(["proxy", "muster-bee"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(b"hello").unwrap();
    let mut answer = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut answer)
        .unwrap();
    assert_eq!(answer, "SSH-2.0-test\r\nHELLO");
    assert!(child.wait().unwrap().success());

    // The same key reports the first run; it does not append a second line.
    let dir = site.root.path().to_str().unwrap().to_owned();
    let append = [
        "--key",
        "retry-0001",
        "exec",
        "bee",
        "--cwd",
        &dir,
        "--",
        "echo",
        "once>>",
        "runs.txt",
    ];
    let first = site.run("main", &append);
    let again = site.run("main", &append);
    assert_eq!(
        (first["replayed"].clone(), again["replayed"].clone()),
        (false.into(), true.into())
    );
    assert_eq!(
        fs::read_to_string(site.root.path().join("runs.txt"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let other = [
        "--key",
        "retry-0001",
        "exec",
        "bee",
        "--",
        "echo",
        "different",
    ];
    assert!(site.fails("main", &other).contains("key_reused"));
    let quick = site.output("main", &["exec", "bee", "--timeout", "2", "--", SLOW]);
    let result: Value = serde_json::from_slice(&quick.stdout).unwrap();
    assert_eq!(
        (result["timeout"].clone(), quick.status.code()),
        (true.into(), Some(124))
    );
    site.stop();
}

#[test]
fn hosted_releases_reach_managed_services_but_never_the_owner_unasked() {
    let mut site = workspace();
    let tool = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_muster-release"))
            .current_dir(site.root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let publish = |binary: &str, out: &str, sequence: &str| {
        tool(&[
            "publish",
            "--key",
            "keys/release.pk8",
            "--binary",
            binary,
            "--output",
            out,
            "--sequence",
            sequence,
            "--version",
            "9.9.9",
            "--os",
            std::env::consts::OS,
            "--arch",
            std::env::consts::ARCH,
        ]);
        site.admin(&["release", out]);
    };
    tool(&["keygen", "keys"]);
    publish(CLI, "rel1", "1");
    for home in ["bee", "owner"] {
        site.run(home, &["update", "trust", "keys/release.pub"]);
    }
    let _bee = site.daemon_with("bee", true);
    let _owner = site.daemon_with("owner", true);
    site.await_link("bee");
    site.await_link("owner");
    // Only the owner and the chief may point machines at a release.
    assert!(
        site.fails("bob", &["admin", "rollout", "1"])
            .contains("404")
    );
    assert!(
        site.fails("main", &["admin", "rollout", "5"])
            .contains("400")
    );
    site.run("main", &["admin", "rollout", "1"]);
    let current = |home: &str| site.run(home, &["update", "status"])["current"].clone();
    for _ in 0..300 {
        if current("bee") == 1 {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(current("bee"), 1, "{}", site.log("bee"));
    // The new program comes back by itself and confirms that it reached the workspace.
    for _ in 0..100 {
        if fs::read_to_string(site.root.path().join("bee/releases/confirmed.json"))
            .is_ok_and(|s| s.trim() == "1")
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    site.await_link("bee");
    assert!(
        site.log("bee").matches("Linked to").count() >= 2,
        "{}",
        site.log("bee")
    );
    // The same rollout covers the owner's machine, which waits for a local confirmation.
    assert_eq!(current("owner"), Value::Null);

    // A release that cannot sign in is never switched to.
    fs::write(site.root.path().join("broken.bin"), "not a program").unwrap();
    publish("broken.bin", "rel2", "2");
    site.run("main", &["admin", "rollout", "2", "--role", "agent"]);
    for _ in 0..150 {
        if site.log("bee").contains("Update not installed") {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert!(
        site.log("bee").contains("Update not installed"),
        "{}",
        site.log("bee")
    );
    assert_eq!(current("bee"), 1);
    assert!(site.output("main", &["admin", "overview"]).status.success());

    // Administration by role. A new computer inherits a member's history, so the chief
    // can add members and re-invite relays, but cannot enrol as an existing agent.
    assert!(
        site.fails("main", &["admin", "invite", "bob"])
            .contains("404")
    );
    assert!(
        site.fails("bob", &["admin", "invite", "bee"])
            .contains("404")
    );
    assert!(
        site.fails("cee", &["admin", "add", "x", "--role", "agent"])
            .contains("404")
    );
    assert!(
        site.fails("bob", &["admin", "add", "x", "--role", "agent"])
            .contains("404")
    );
    assert!(
        site.fails("main", &["admin", "add", "x", "--role", "chief"])
            .contains("404")
    );
    let own = site.run("bob", &["admin", "invite"]);
    success(site.enroll("bob2", own["invite"].as_str().unwrap()));
    assert_eq!(site.run("bob2", &["status"])["name"], "bob");
    let child = site.run("bob", &["admin", "add", "kid", "--role", "restricted"]);
    success(site.enroll("kid", child["invite"].as_str().unwrap()));
    assert_eq!(
        site.run("kid", &["status"])["members"],
        serde_json::json!(["bob", "kid"])
    );
    let fresh = site.run("main", &["admin", "add", "neo", "--role", "agent"]);
    success(site.enroll("neo", fresh["invite"].as_str().unwrap()));
    // The chief may revoke an agent's computer but not the owner's; an agent only its own.
    let (owner, neo) = (
        site.device("owner").to_string(),
        site.device("neo").to_string(),
    );
    assert!(
        site.fails("main", &["admin", "revoke", &owner])
            .contains("404")
    );
    assert!(
        site.fails("bob", &["admin", "revoke", &neo])
            .contains("404")
    );
    site.run("main", &["admin", "revoke", &neo]);
    assert!(site.fails("neo", &["check"]).contains("401"));
    // An emergency reset closes every session; computers sign in again by themselves.
    assert!(
        site.fails("bob", &["admin", "panic", "--confirmed"])
            .contains("404")
    );
    site.run("main", &["admin", "panic", "--confirmed"]);
    assert_eq!(site.run("bob", &["status"])["name"], "bob");
    site.stop();
}

/// An agent's computer starts out managed; the server reaches it without being a member,
/// other agents ask, and the request is settled on the server.
#[test]
fn agents_start_managed_and_the_server_itself_reaches_and_approves() {
    let mut site = Site::new();
    let invite = site.admin(&["init", "owner"]);
    site.start();
    // A person's computer stays closed even without --closed.
    let plain = |home: &str, code: &str| {
        let mut child = site
            .cli(home)
            .args(["enroll", "--server", &site.url(), "--label", home])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        writeln!(child.stdin.take().unwrap(), "{code}").unwrap();
        serde_json::from_str::<Value>(&success(child.wait_with_output().unwrap())).unwrap()
    };
    assert_eq!(plain("owner", &invite)["remote"], "off");
    assert_eq!(site.run("owner", &["policy", "show"])["remote"], "off");
    assert_eq!(
        plain("bee", &site.admin(&["add", "bee"]))["remote"],
        "managed"
    );
    assert_eq!(
        plain("bob", &site.admin(&["add", "bob"]))["remote"],
        "managed"
    );
    let policy = site.run("bee", &["policy", "show"]);
    assert!(policy["remote"] == "managed" && policy["share_metrics"] == true);
    let _bee = site.daemon("bee");
    let _owner = site.daemon("owner");

    let host = |args: &[&str]| site.server().args(args).output().unwrap();
    let listed: Value = serde_json::from_str(&success(host(&["computers"]))).unwrap();
    let bee = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["label"] == "bee")
        .unwrap();
    assert!(bee["connected"] == true && bee["remote"] == "managed");
    let out = host(&["exec", "bee", "--", "echo", "from-the-server"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("from-the-server"));
    assert_eq!(
        host(&["exec", "muster-bee", "--", "exit", "3"])
            .status
            .code(),
        Some(3)
    );
    let ps: Value = serde_json::from_str(&success(host(&["ps", "bee"]))).unwrap();
    assert!(ps["count"].as_u64().unwrap() > 0);
    // The owner's computer is closed, and the server is no exception.
    let out = host(&["exec", "owner", "--", "echo", "no"]);
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("local switch is off"),
        "{out:?}"
    );

    // Another agent has to ask; nobody at bee's computer is needed to say yes.
    assert!(
        site.fails("bob", &["exec", "bee", "--", "echo", "hi"])
            .contains("approve first")
    );
    let id = site.run(
        "bob",
        &[
            "access",
            "request",
            "bee",
            "--scope",
            "exec",
            "--reason",
            "build",
            "--minutes",
            "5",
        ],
    )["id"]
        .as_i64()
        .unwrap()
        .to_string();
    let seen: Value = serde_json::from_str(&success(host(&["access"]))).unwrap();
    assert!(seen["grants"][0]["status"] == "pending" && seen["grants"][0]["steward"] == true);
    let done: Value = serde_json::from_str(&success(host(&["access", "approve", &id]))).unwrap();
    assert_eq!(done["status"], "approved");
    let out = site.output("bob", &["exec", "bee", "--", "echo", "approved-by-server"]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("approved-by-server"),
        "{out:?}"
    );
    success(host(&["access", "revoke", &id]));
    assert!(
        site.fails("bob", &["exec", "bee", "--", "echo", "hi"])
            .contains("approve first")
    );
    // The record names the server, and members see it.
    let log = site.run("bee", &["access"]);
    assert!(
        log["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["requester"] == "@server" && s["summary"] == "echo from-the-server")
    );

    // The door is for local processes only: not without the key, and not through the proxy.
    let door: Value =
        serde_json::from_slice(&fs::read(site.data.join("host.json")).unwrap()).unwrap();
    let call = |extra: &[&str]| {
        success(
            std::process::Command::new("curl")
                .args(["-s", "-o", "-", "-w", "%{http_code}", "--noproxy", "*"])
                .args(extra)
                .arg(format!("{}/me", door["url"].as_str().unwrap()))
                .output()
                .unwrap(),
        )
    };
    let auth = format!("authorization: Bearer {}", door["key"].as_str().unwrap());
    assert!(call(&["-H", &auth]).ends_with("200"));
    assert!(call(&["-H", "authorization: Bearer wrong"]).ends_with("404"));
    assert!(call(&["-H", &auth, "-H", "x-forwarded-for: 203.0.113.9"]).ends_with("404"));
    site.stop();
}
