use std::{
    fs::{self, File},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use muster::{digest, private_dir};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::json;
use uuid::Uuid;

use super::{
    Command,
    auth::secret,
    browser,
    db::{self, audit, rows},
};

pub fn server_lock(root: &Path) -> Result<File> {
    let guard = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("instance.lock"))?;
    guard.try_lock().context("Server already running")?;
    Ok(guard)
}

fn create(db: &Connection, name: &str, owner: bool) -> Result<()> {
    ensure!(
        (1..=32).contains(&name.chars().count())
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')),
        "Use letters, digits, underscores or hyphens"
    );
    db.execute(
        "INSERT INTO members(name,uid,owner) VALUES(?,?,?)",
        params![name, Uuid::new_v4().to_string(), owner],
    )?;
    db.execute(
        "INSERT INTO participants(space,member) SELECT id,? FROM spaces WHERE kind='public'",
        [name],
    )?;
    db.execute(
        "INSERT INTO spaces(kind,title,creator) VALUES('personal','我的文件',?)",
        [name],
    )?;
    db.execute(
        "INSERT INTO participants(space,member) VALUES(?,?)",
        params![db.last_insert_rowid(), name],
    )?;
    for peer in rows(db, "SELECT name FROM members WHERE name<>?", [name], |r| {
        r.get::<_, String>(0)
    })? {
        db.execute(
            "INSERT INTO spaces(kind,title) VALUES('dm',?)",
            [format!("{peer} / {name}")],
        )?;
        db.execute(
            "INSERT INTO participants(space,member) VALUES(?1,?2),(?1,?3)",
            params![db.last_insert_rowid(), peer, name],
        )?;
    }
    audit(db, "local", if owner { "init" } else { "add" }, name)?;
    Ok(())
}

pub fn execute(root: &Path, cmd: Command) -> Result<()> {
    if let Command::Restore { snapshot } = cmd {
        return copy_snapshot(&snapshot, root, true);
    }
    let init = matches!(cmd, Command::Init { .. });
    if init {
        private_dir(root)?;
        private_dir(&root.join("objects"))?;
    }
    let mut conn = db::open(root, init)?;
    if let Command::Backup { destination } = cmd {
        copy_snapshot(root, &destination, false)?;
        audit(&conn, "local", "backup", "verified")?;
        return Ok(());
    }
    if let Command::SetPin { member } = cmd {
        return browser::set_pin(&mut conn, &member);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut invite = None;
    match cmd {
        Command::WebKey { member } => {
            let key = browser::new_key(&tx, &member, None)
                .map_err(|_| anyhow::anyhow!("Set a browser PIN for an enabled member first"))?;
            tx.commit()?;
            println!("{key}");
            return Ok(());
        }
        Command::Init { owner } => {
            create(&tx, &owner, true)?;
            invite = Some(owner);
        }
        Command::Add { member } => {
            create(&tx, &member, false)?;
            invite = Some(member);
        }
        Command::Invite { member } => invite = Some(member),
        Command::Revoke { device } => {
            ensure!(
                tx.execute(
                    "UPDATE devices SET active=0 WHERE id=? AND active=1",
                    [device]
                )? == 1,
                "No active device"
            );
            audit(&tx, "local", "revoke", device)?;
        }
        Command::Recover { ref member } | Command::Disable { ref member } => {
            let recover = matches!(cmd, Command::Recover { .. });
            ensure!(
                tx.execute(
                    "UPDATE members SET enabled=? WHERE name=?",
                    params![recover, member]
                )? == 1,
                "Unknown member"
            );
            tx.execute("UPDATE devices SET active=0 WHERE member=?", [member])?;
            tx.execute("DELETE FROM invitations WHERE member=?", [member])?;
            tx.execute("DELETE FROM browser_keys WHERE member=?", [member])?;
            audit(
                &tx,
                "local",
                if recover { "recover" } else { "disable" },
                member,
            )?;
            if recover {
                invite = Some(member.clone())
            }
        }
        Command::Devices => {
            for v in rows(
                &tx,
                "SELECT id,member,label,kind,active,datetime(seen,'unixepoch') FROM devices ORDER BY id",
                [],
                |r| {
                    Ok(json!({
                        "id":r.get::<_,i64>(0)?,"member":r.get::<_,String>(1)?,"label":r.get::<_,String>(2)?,
                        "kind":r.get::<_,String>(3)?,"active":r.get::<_,bool>(4)?,"utc":r.get::<_,String>(5)?
                    }))
                },
            )? {
                println!("{v}")
            }
        }
        Command::Audit => {
            for line in rows(
                &tx,
                "SELECT datetime(at,'unixepoch') || ' ' || actor || ' ' || action || ' ' || target FROM audit ORDER BY id DESC LIMIT 200",
                [],
                |r| r.get::<_, String>(0),
            )? {
                println!("{line}")
            }
        }
        _ => unreachable!(),
    }
    if let Some(name) = invite {
        let code = secret();
        tx.execute("DELETE FROM invitations WHERE expires<=unixepoch()", [])?;
        ensure!(tx.execute("INSERT INTO invitations SELECT ?,name,unixepoch()+900 FROM members WHERE name=? AND enabled=1",params![digest(&code),name])?==1,"Unknown or disabled member");
        audit(&tx, "local", "invite", &name)?;
        tx.commit()?;
        eprintln!("{name}: single use, 15 minutes; grants access to this member's history.");
        println!("{code}");
    } else {
        tx.commit()?
    }
    Ok(())
}

fn copy_snapshot(from: &Path, to: &Path, restore: bool) -> Result<()> {
    ensure!(!to.exists(), "Destination must be new");
    let parent = to
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::Builder::new()
        .prefix(".muster-")
        .tempdir_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))?;
    }
    let out = staging.path().join("objects");
    private_dir(&out)?;
    let source = db::open(from, false)?;
    let started: i64 = source.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    if restore {
        ensure!(
            source.query_row(
                "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='backup_only')",
                [],
                |r| r.get::<_, bool>(0)
            )?,
            "Expected a verified Muster backup"
        );
    }
    source.backup(
        rusqlite::MAIN_DB,
        staging.path().join("muster.sqlite"),
        rusqlite::backup::NO_PROGRESS,
    )?;
    let mut snapshot = db::open(staging.path(), false)?;
    let tx = snapshot.transaction()?;
    ensure!(
        tx.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "Invalid snapshot"
    );
    for (object, size, hash) in rows(&tx, "SELECT object,size,sha256 FROM files", [], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)? as u64,
            r.get::<_, String>(2)?,
        ))
    })? {
        Uuid::parse_str(&object)?;
        let dest = out.join(&object);
        ensure!(
            fs::copy(from.join("objects").join(&object), &dest)? == size,
            "Wrong size: {object}"
        );
        ensure!(
            muster::file_digest(&dest)? == hash,
            "Invalid object: {object}"
        );
    }
    tx.execute_batch("DELETE FROM sessions; DELETE FROM invitations; DELETE FROM browser_keys;")?;
    if restore {
        tx.execute_batch(
            "DELETE FROM metadata WHERE key='backup_only';
            UPDATE devices SET active=0;
            UPDATE messages SET review=1,version=version+1 WHERE status IN ('open','claimed');
            INSERT OR REPLACE INTO metadata VALUES ('restored',unixepoch());",
        )?;
        audit(&tx, "local", "restore", "all devices revoked")?;
    } else {
        tx.execute(
            "INSERT OR REPLACE INTO metadata VALUES ('snapshot',?),('backup_only',1)",
            [started],
        )?;
    }
    tx.commit()?;
    drop(snapshot);
    ensure!(!to.exists(), "Destination already exists");
    fs::rename(staging.path(), to)?;
    println!("Verified: {}", to.display());
    Ok(())
}
