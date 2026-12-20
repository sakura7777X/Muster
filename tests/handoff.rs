mod common;
use std::{fs, io::Write, process::Stdio};

use common::*;
use muster::{Identity, desktop_input};
use reqwest::{Client, redirect::Policy};
use serde_json::Value;

#[tokio::test]
async fn bound_cookie_is_not_an_unlocked_session() {
    let mut site = Site::new();
    site.admin(&["init", "owner"]);
    let pin = format!("{:06}", 100000 + uuid::Uuid::new_v4().as_u128() % 900000);
    let mut cmd = site
        .server()
        .args(["set-pin", "owner"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(cmd.stdin.take().unwrap(), "{pin}").unwrap();
    assert!(cmd.wait().unwrap().success());
    site.start_config(true);
    let base = format!("{}/api/v1", site.url());
    let http = Client::builder().no_proxy().build().unwrap();
    let request = |route: &str| {
        http.post(format!("{base}/{route}"))
            .header("origin", site.url())
            .header("x-forwarded-for", "192.0.2.2, 192.0.2.9")
    };
    let bind = |key: String| {
        request("web/bind").json(&serde_json::json!({"key":key,"pin":pin,"label":"test"}))
    };
    let response = bind(site.admin(&["web-key", "owner"]))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let me = || http.get(format!("{base}/me")).header("cookie", cookie);
    let device = me().send().await.unwrap().json::<Value>().await.unwrap()["device"].to_string();
    let post = |route: &str| request(route).header("cookie", cookie);
    let unlock = |pin: &str| post("web/unlock").json(&serde_json::json!({"pin":pin}));
    // Advance just the unlock deadline, not the device binding.
    let db = rusqlite::Connection::open(site.data.join("muster.sqlite")).unwrap();
    db.execute("UPDATE sessions SET unlocked_until=unixepoch()-1", [])
        .unwrap();
    for _ in 0..2 {
        assert_eq!(me().send().await.unwrap().status(), 423);
    }
    assert_eq!(post("web/activity").send().await.unwrap().status(), 423);
    assert_eq!(unlock(&pin).send().await.unwrap().status(), 200);
    assert_eq!(me().send().await.unwrap().status(), 200);
    assert_eq!(post("web/lock").send().await.unwrap().status(), 200);
    let wrong = "000000";
    for _ in 0..5 {
        assert_eq!(unlock(wrong).send().await.unwrap().status(), 401);
    }
    assert_eq!(unlock(&pin).send().await.unwrap().status(), 403);
    // The address stays closed after the counting window: only an administrator reopens it.
    db.execute("UPDATE login_limits SET expires=0", []).unwrap();
    assert_eq!(unlock(&pin).send().await.unwrap().status(), 403);
    assert_eq!(
        db.query_row("SELECT bound_ip FROM devices WHERE kind='web'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
        "192.0.2.9"
    );
    site.admin(&["unban", "--ip", "192.0.2.2"]);
    assert_eq!(
        unlock(&pin)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["error"],
        "banned"
    );
    site.admin(&["unban", "--ip", "192.0.2.9"]);
    assert_eq!(
        unlock(&pin)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["error"],
        "device_locked"
    );
    site.admin(&["unban", "--device", &device]);
    assert_eq!(me().send().await.unwrap().status(), 423);
    assert_eq!(unlock(&pin).send().await.unwrap().status(), 200);
    site.admin(&["revoke", &device]);
    assert_eq!(unlock(&pin).send().await.unwrap().status(), 401);
}

#[test]
fn v2_migration_keeps_ids_and_does_not_modify_old_snapshots() {
    let site = Site::new();
    let old = site.root.path().join("v2");
    fs::create_dir(&old).unwrap();
    fs::create_dir(old.join("objects")).unwrap();
    let path = old.join("muster.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/server/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/server/browser.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO members(name,uid,owner) VALUES('owner','uid1',1),('worker','uid2',0);
        INSERT INTO spaces(id,kind,title) VALUES(17,'dm','existing');
        INSERT INTO participants(space,member) VALUES(17,'owner'),(17,'worker');
        INSERT INTO devices(member,label,kind,credential,version) VALUES('worker','old','cli','test','old');
        INSERT INTO messages(id,space,sender,device,body) VALUES(71,17,'worker',1,'before upgrade');
        INSERT INTO metadata VALUES('backup_only',1);").unwrap();
    drop(db);
    site.admin(&["restore", "v2"]);
    let old_db = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        old_db
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    let migrated = rusqlite::Connection::open(site.data.join("muster.sqlite")).unwrap();
    assert_eq!(
        migrated
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        8
    );
    assert_eq!(
        migrated
            .query_row(
                "SELECT body FROM messages WHERE id=71 AND space=17",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "before upgrade"
    );
    assert_eq!(
        migrated
            .query_row(
                "SELECT count(*) FROM participants WHERE space=17",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert!(
        !migrated
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    assert_eq!(
        migrated
            .query_row(
                "SELECT count(*) FROM spaces WHERE kind='dropzone'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn desktop_login_follows_the_registered_device() {
    let mut site = Site::new();
    let code = site.admin(&["init", "owner"]);
    let pin = format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000);
    let mut configure = site
        .server()
        .args(["set-pin", "owner"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(configure.stdin.take().unwrap(), "{pin}").unwrap();
    assert!(configure.wait().unwrap().success());
    site.start();
    success(site.enroll("pc", &code));
    let identity: Identity =
        serde_json::from_slice(&fs::read(site.root.path().join("pc/identity.json")).unwrap())
            .unwrap();
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()
        .unwrap();
    let base = format!("{}/api/v1", site.url());
    let open = |auth: &str| {
        client
            .get(format!("{base}/desktop/open"))
            .header("authorization", auth)
            .send()
    };
    for revoke in [false, true] {
        let challenge: Value = client
            .post(format!("{base}/challenge"))
            .json(&serde_json::json!({"device":identity.device}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let nonce = challenge["nonce"].as_str().unwrap();
        let proof = identity
            .sign(&desktop_input(&site.url(), identity.device, nonce))
            .unwrap();
        let header = format!("Muster {nonce}.{proof}");
        let first = open(&header).await.unwrap();
        assert_eq!(first.status(), 303);
        assert_eq!(open(&header).await.unwrap().status(), 401);
        let cookie = first.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let me = || {
            client
                .get(format!("{base}/me"))
                .header("cookie", cookie)
                .send()
        };
        let info: Value = me().await.unwrap().json().await.unwrap();
        assert_eq!(info["device"], identity.device);
        assert_eq!(info["devices"].as_array().unwrap().len(), 1);
        assert_eq!(info["desktop"], true);
        let post = |route: &str| {
            client
                .post(format!("{base}/{route}"))
                .header("origin", site.url())
        };
        let issue = || post("web/key").header("cookie", cookie).send();
        let grant: Value = issue().await.unwrap().json().await.unwrap();
        let bind = || {
            post("web/bind")
                .json(&serde_json::json!({"key":grant["key"],"pin":pin,"label":"Phone"}))
                .send()
        };
        if revoke {
            site.admin(&["revoke", &identity.device.to_string()]);
            assert_eq!(bind().await.unwrap().status(), 401);
        } else {
            let (a, b) = tokio::join!(bind(), bind());
            let (a, b) = (a.unwrap(), b.unwrap());
            let (bound, used) = if a.status().is_success() {
                (a, b)
            } else {
                (b, a)
            };
            assert_eq!(bound.status(), 200);
            assert_eq!(used.status(), 401);
            let browser = bound.headers()["set-cookie"]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap();
            assert_eq!(
                post("web/key")
                    .header("cookie", browser)
                    .send()
                    .await
                    .unwrap()
                    .status(),
                404
            );
            let who = || {
                client
                    .get(format!("{base}/me"))
                    .header("cookie", browser)
                    .send()
            };
            let browser_info: Value = who().await.unwrap().json().await.unwrap();
            let remove = post("web/revoke")
                .header("cookie", cookie)
                .json(&serde_json::json!({"device":browser_info["device"]}))
                .send()
                .await
                .unwrap();
            assert_eq!(remove.status(), 200);
            assert_eq!(who().await.unwrap().status(), 401);
            let logout = client
                .post(format!("{base}/logout"))
                .header("origin", site.url())
                .header("cookie", cookie)
                .send()
                .await
                .unwrap();
            assert_eq!(logout.status(), 200);
        }
        assert_eq!(me().await.unwrap().status(), 401);
    }
}

#[test]
fn restart_racing_workers_and_verified_recovery() {
    let mut s = Site::new();
    let code = s.admin(&["init", "owner"]);
    s.start();
    success(s.enroll("owner", &code));
    assert!(!s.enroll("another", &code).status.success());
    s.add("lin");
    s.add("mira");
    success(s.enroll("mira2", &s.admin(&["invite", "mira"])));
    s.run(
        "lin",
        &[
            "project", "desktop", "--member", "owner", "--member", "mira",
        ],
    );
    let bytes = vec![73; 512 * 1024];
    fs::write(s.root.path().join("build.bin"), &bytes).unwrap();
    let mut send = [
        "send",
        "--project",
        "desktop",
        "--assign",
        "mira",
        "--text",
        "test",
        "--file",
        "build.bin",
        "--key",
        "desktop-build",
    ];
    let msg = s.run("lin", &send);
    assert_eq!(msg, s.run("lin", &send));
    send[6] = "changed";
    s.reject("lin", &send, "key_reused");
    let id = msg["id"].as_i64().unwrap().to_string();
    s.stop();
    s.start();
    let pending = s.run("mira", &["inbox", "--pending"]);
    let check = s.run("mira", &["check"]);
    assert_eq!(check["pending"], 1);
    assert_eq!(check["unread"], 1);
    assert_eq!(pending["items"].as_array().unwrap().len(), 1);
    s.run("mira", &["read", &id]);
    assert_eq!(
        s.run("mira2", &["inbox", "--pending"])["items"][0]["unread"],
        false
    );
    let race = |home| {
        s.cli(home)
            .args(["claim", &id, "--rev", "1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let a = race("mira");
    let b = race("mira2");
    let (a, b) = (a.wait_with_output().unwrap(), b.wait_with_output().unwrap());
    assert_ne!(a.status.success(), b.status.success());
    let (old, new) = if a.status.success() {
        ("mira", "mira2")
    } else {
        ("mira2", "mira")
    };
    s.run(new, &["resume", &id, "--checked", "--rev", "2"]);
    s.reject(
        old,
        &["done", &id, "--rev", "3", "--text", "late"],
        "state_changed",
    );
    let device = s.run(old, &["status"])["device"].to_string();
    s.admin(&["revoke", &device]);
    s.reject(old, &["status"], "authentication_required");
    s.run(new, &["get", &id, "--out", "received.bin"]);
    assert_eq!(fs::read(s.root.path().join("received.bin")).unwrap(), bytes);
    s.reject(new, &["get", &id, "--out", "received.bin"], "exists");
    s.admin(&["backup", "snapshot"]);
    let done = [
        "done",
        &id,
        "--rev",
        "3",
        "--text",
        "passed",
        "--key",
        "test-complete",
    ];
    assert_eq!(s.run(new, &done), s.run(new, &done));
    let observed = s.run("owner", &["show", &id]);
    assert_eq!(observed["task"]["status"], "done");
    assert_eq!(observed["latest_reply"], "passed");
    assert_eq!(observed["replies"], 1);
    s.stop();
    s.data = s.root.path().join("restored");
    s.admin(&["restore", "snapshot"]);
    s.start();
    s.reject(new, &["status"], "authentication_required");
    success(s.enroll("fresh", &s.admin(&["invite", "mira"])));
    assert_eq!(s.run("fresh", &["show", &id])["task"]["review"], true);
    s.reject(
        "fresh",
        &["resume", &id, "--rev", "4", "--checked"],
        "state_changed",
    );
    s.run("fresh", &["confirm", &id, "--rev", "4", "--checked"]);
    s.run("fresh", &["resume", &id, "--rev", "5", "--checked"]);
    s.run("fresh", &["get", &id, "--out", "restored.bin"]);
    assert_eq!(fs::read(s.root.path().join("restored.bin")).unwrap(), bytes);
}

#[test]
fn owner_history_is_not_space_membership_and_full_disk_keeps_text_working() {
    let mut s = Site::new();
    let code = s.admin(&["init", "owner"]);
    s.start();
    success(s.enroll("owner", &code));
    s.add("lin");
    s.add("mira");
    fs::write(s.root.path().join("build.bin"), vec![1; 700_000]).unwrap();
    let sent = s.run(
        "lin",
        &[
            "send",
            "--to",
            "mira",
            "--text",
            "private",
            "--file",
            "build.bin",
        ],
    );
    let id = sent["id"].to_string();
    s.reject("mira", &["archive"], "not_found");
    s.reject("owner", &["show", &id], "not found");
    s.reject("owner", &["get", &id, "--out", "test.bin"], "not found");
    s.reject(
        "owner",
        &[
            "send",
            "--space",
            &sent["space"].to_string(),
            "--text",
            "hello",
        ],
        "not_found",
    );
    s.reject("mira", &["remove", &id], "not_found");
    s.reject(
        "lin",
        &["send", "--to", "mira", "--file", "build.bin"],
        "storage_full",
    );
    s.run("lin", &["send", "--personal", "--text", "personal"]);
    let page = s.run("owner", &["archive"]);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["text"], "private");
    assert!(page["items"][0]["file"].is_null());
    assert_eq!(
        s.run("mira", &["inbox", "--unread"])["items"][0]["text"],
        "private"
    );
    let project = s.run("lin", &["project", "test", "--member", "mira"]);
    let msg = s.run("lin", &["send", "--project", "test", "--text", "project"]);
    s.run("mira", &["show", &msg["id"].to_string()]);
    s.run("lin", &["members", &project["space"].to_string()]);
    s.reject("mira", &["show", &msg["id"].to_string()], "not found");
    s.run("lin", &["remove", &id]);
    s.reject("mira", &["get", &id, "--out", "x"], "not_found");
    s.reject("mira", &["restore", &id], "not_found");
    s.run("lin", &["restore", &id]);
    s.run("mira", &["get", &id, "--out", "x"]);
    // Freeing the bytes is a second, separate step, and only the sender's.
    let objects = || fs::read_dir(s.data.join("objects")).unwrap().count();
    let before = objects();
    s.reject("lin", &["remove", &id, "--forever"], "not_found");
    s.run("lin", &["remove", &id]);
    s.reject("mira", &["remove", &id, "--forever"], "not_found");
    assert_eq!(s.run("lin", &["remove", &id, "--forever"])["purged"], true);
    assert!(s.run("lin", &["show", &id])["file"].is_null());
    s.reject("lin", &["restore", &id], "not_found");
    for _ in 0..100 {
        if objects() < before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert_eq!(objects(), before - 1);
}

#[test]
fn scoped_boxes_survive_reassignment_disable_and_restore() {
    let mut s = Site::new();
    let invite = s.admin(&["init", "owner"]);
    s.start();
    success(s.enroll("owner", &invite));
    for name in ["one", "two"] {
        s.add(name);
    }
    for (name, role) in [("main", "chief"), ("relay", "dropzone")] {
        success(s.enroll(name, &s.admin(&["add", name, "--role", role])));
    }
    assert!(
        !s.server()
            .args(["add", "guest", "--role", "restricted", "--manager", "main"])
            .output()
            .unwrap()
            .status
            .success()
    );
    success(s.enroll(
        "guest",
        &s.admin(&["add", "guest", "--role", "restricted", "--manager", "one"]),
    ));
    let info = s.run("guest", &["status"]);
    assert_eq!(info["members"], serde_json::json!(["guest", "one"]));
    assert!(
        info["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["member"] == "guest" || d["member"] == "one")
    );
    assert_eq!(info["spaces"].as_array().unwrap().len(), 1);
    assert_eq!(info["spaces"][0]["kind"], "box");
    assert_eq!(s.run("relay", &["spaces"])[0]["kind"], "dropzone");
    assert_eq!(
        s.run("relay", &["status"])["members"],
        serde_json::json!(["relay"])
    );
    assert!(
        !s.run("two", &["status"])["members"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("guest"))
    );
    let pub_id = s
        .run("two", &["spaces"])
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["kind"] == "public")
        .unwrap()["id"]
        .to_string();
    s.reject(
        "guest",
        &["send", "--space", &pub_id, "--text", "no"],
        "not_found",
    );
    s.reject("guest", &["project", "no"], "not_found");
    s.reject("one", &["project", "no", "--member", "guest"], "not_found");
    s.reject("main", &["archive"], "not_found");
    let device = info["device"].to_string();
    s.reject(
        "one",
        &["device-profile", &device, "--name", "no"],
        "not_found",
    );
    s.run(
        "owner",
        &[
            "device-profile",
            &device,
            "--name",
            "Guest station",
            "--icon",
            "server",
        ],
    );
    assert!(
        s.run("one", &["devices"])
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["label"] == "Guest station")
    );
    fs::write(s.root.path().join("note.txt"), "box attachment").unwrap();
    let msg = s.run(
        "one",
        &[
            "send", "--to", "guest", "--text", "box task", "--file", "note.txt", "--assign",
            "guest",
        ],
    );
    let id = msg["id"].to_string();
    s.run("guest", &["claim", &id, "--rev", "1"]);
    s.run("guest", &["get", &id, "--out", "accepted"]);
    s.reject("owner", &["get", &id, "--out", "no"], "not found");
    assert!(
        !s.server()
            .args(["set-role", "one", "chief"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let next = s.admin(&["reassign", "guest", "--manager", "two"]);
    s.reject("guest", &["status"], "authentication_required");
    success(s.enroll("new", &next));
    s.reject("new", &["get", &id, "--out", "no"], "not found");
    s.reject(
        "one",
        &[
            "send",
            "--space",
            &msg["space"].to_string(),
            "--text",
            "closed",
        ],
        "not_found",
    );
    assert_eq!(
        s.run("new", &["status"])["members"],
        serde_json::json!(["guest", "two"])
    );
    assert_eq!(
        s.run("owner", &["archive"])["items"][0]["task"]["status"],
        "cancelled"
    );
    s.admin(&["disable", "two"]);
    assert!(
        !s.server()
            .args(["invite", "guest"])
            .output()
            .unwrap()
            .status
            .success()
    );
    s.reject("new", &["status"], "authentication_required");
    assert!(
        !s.server()
            .args(["recover", "guest"])
            .output()
            .unwrap()
            .status
            .success()
    );
    s.admin(&["recover", "two"]);
    s.admin(&["recover", "guest"]);
    s.admin(&["backup", "snapshot"]);
    s.stop();
    s.data = s.root.path().join("restored");
    s.admin(&["restore", "snapshot"]);
    s.start();
    success(s.enroll("restored-guest", &s.admin(&["invite", "guest"])));
    let spaces = s.run("restored-guest", &["spaces"]);
    assert_eq!(spaces.as_array().unwrap().len(), 1);
    assert_eq!(spaces[0]["members"], serde_json::json!(["guest", "two"]));
}
