use std::{
    fs::{self, File},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use muster::{digest, private_dir};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde_json::json;
use uuid::Uuid;

use super::{
    Command, Role,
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

fn manager_ok(db: &Connection, manager: &str) -> Result<()> {
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM members WHERE name=? AND role='agent' AND enabled=1)",
            [manager],
            |r| r.get::<_, bool>(0)
        )?,
        "Manager must be an enabled standard agent"
    );
    Ok(())
}

fn new_box(db: &Connection, name: &str, manager: &str) -> Result<()> {
    db.execute(
        "INSERT INTO spaces(kind,title,creator) VALUES('box',?,?)",
        params![format!("{manager} / {name}"), manager],
    )?;
    db.execute(
        "INSERT INTO participants(space,member) VALUES(?1,?2),(?1,?3)",
        params![db.last_insert_rowid(), name, manager],
    )?;
    Ok(())
}

pub(super) fn revoke_member(db: &Connection, member: &str) -> Result<()> {
    db.execute("UPDATE access_grants SET status='revoked',decided=unixepoch() WHERE status IN ('pending','approved') AND (requester=?1 OR device IN(SELECT id FROM devices WHERE member=?1))",[member])?;
    db.execute("UPDATE devices SET active=0 WHERE member=?", [member])?;
    db.execute(
        "DELETE FROM sessions WHERE device IN (SELECT id FROM devices WHERE member=?)",
        [member],
    )?;
    db.execute("DELETE FROM invitations WHERE member=?", [member])?;
    db.execute("DELETE FROM browser_keys WHERE member=?", [member])?;
    Ok(())
}

/// A single-use, 15-minute invitation for one more computer of an existing member.
pub(super) fn invitation(db: &Connection, name: &str, actor: &str) -> Result<String> {
    let code = secret();
    db.execute("DELETE FROM invitations WHERE expires<=unixepoch()", [])?;
    ensure!(
        db.execute(
            "INSERT INTO invitations SELECT ?,name,unixepoch()+900 FROM members WHERE name=? AND enabled=1",
            params![digest(&code), name]
        )? == 1,
        "Unknown or disabled member"
    );
    audit(db, actor, "invite", name)?;
    Ok(code)
}

/// Close every session and pending credential. Enrolled computers sign in again
/// with their keys; browsers must be bound again with a new key.
pub(super) fn panic_reset(db: &Connection, actor: &str) -> Result<()> {
    db.execute_batch(
        "DELETE FROM sessions; DELETE FROM invitations; DELETE FROM browser_keys;
         UPDATE devices SET active=0 WHERE kind='web';
         UPDATE access_grants SET status='revoked',decided=unixepoch() WHERE status IN ('pending','approved');",
    )?;
    audit(db, actor, "panic_reset", "all sessions")?;
    Ok(())
}

pub(super) fn create(db: &Connection, name: &str, role: &str, manager: Option<&str>) -> Result<()> {
    ensure!(
        (1..=32).contains(&name.chars().count())
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')),
        "Use letters, digits, underscores or hyphens"
    );
    ensure!(
        (role == "restricted") == manager.is_some(),
        "Only restricted members must specify --manager"
    );
    if let Some(peer) = manager {
        manager_ok(db, peer)?;
    }
    db.execute(
        "INSERT INTO members(name,uid,owner,role,manager) VALUES(?,?,?,?,?)",
        params![
            name,
            Uuid::new_v4().to_string(),
            role == "owner",
            role,
            manager
        ],
    )?;
    audit(
        db,
        "local",
        if role == "owner" { "init" } else { "add" },
        format!("{name}:{role}"),
    )?;
    if let Some(peer) = manager {
        return new_box(db, name, peer);
    }
    db.execute(
        "INSERT INTO participants(space,member) SELECT id,? FROM spaces WHERE kind='dropzone'",
        [name],
    )?;
    if role == "dropzone" {
        return Ok(());
    }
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
    for peer in rows(
        db,
        "SELECT name FROM members WHERE name<>? AND role IN ('owner','chief','agent')",
        [name],
        |r| r.get::<_, String>(0),
    )? {
        db.execute(
            "INSERT INTO spaces(kind,title) VALUES('dm',?)",
            [format!("{peer} / {name}")],
        )?;
        db.execute(
            "INSERT INTO participants(space,member) VALUES(?1,?2),(?1,?3)",
            params![db.last_insert_rowid(), peer, name],
        )?;
    }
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
    let mut conn = db::open(root, init, false)?;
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
            create(&tx, &owner, "owner", None)?;
            invite = Some(owner);
        }
        Command::Add {
            member,
            role,
            manager,
        } => {
            create(&tx, &member, role.name(), manager.as_deref())?;
            invite = Some(member);
        }
        Command::Reassign { member, manager } => {
            manager_ok(&tx, &manager)?;
            let (old, enabled): (String, bool) = tx
                .query_row(
                    "SELECT manager,enabled FROM members WHERE name=? AND role='restricted'",
                    [&member],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .context("Expected a restricted member")?;
            ensure!(old != manager, "Manager has not changed");
            let space:i64=tx.query_row("SELECT s.id FROM participants p JOIN spaces s ON s.id=p.space WHERE p.member=? AND s.kind='box'",[&member],|r|r.get(0))?;
            tx.execute("UPDATE messages SET status='cancelled',version=version+1 WHERE space=? AND status IN ('open','claimed')",[space])?;
            tx.execute("DELETE FROM participants WHERE space=?", [space])?;
            revoke_member(&tx, &member)?;
            tx.execute(
                "UPDATE members SET manager=? WHERE name=?",
                params![manager, member],
            )?;
            new_box(&tx, &member, &manager)?;
            audit(
                &tx,
                "local",
                "reassign",
                format!("{member}:{old}->{manager}"),
            )?;
            if enabled {
                invite = Some(member);
            }
        }
        Command::SetRole { member, role } => {
            ensure!(
                matches!(role, Role::Agent | Role::Chief),
                "Use a separate identity for restricted or dropzone members"
            );
            ensure!(tx.execute("UPDATE members SET role=?1 WHERE name=?2 AND role IN ('agent','chief') AND (role=?1 OR NOT EXISTS(SELECT 1 FROM members WHERE manager=?2))",params![role.name(),member])?==1,"Expected an agent or chief without dependent boxes");
            audit(
                &tx,
                "local",
                "set_role",
                format!("{member}:{}", role.name()),
            )?;
        }
        Command::Members => {
            for row in rows(
                &tx,
                "SELECT name,role,manager,enabled FROM members ORDER BY name",
                [],
                |r| {
                    Ok(json!({
                        "name":r.get::<_,String>(0)?,"role":r.get::<_,String>(1)?,"manager":r.get::<_,Option<String>>(2)?,"enabled":r.get::<_,bool>(3)?
                    }))
                },
            )? {
                println!("{row}");
            }
        }
        Command::Unban { ip, device } => {
            if let Some(ip) = ip {
                let ip = ip.to_canonical().to_string();
                tx.execute("DELETE FROM login_limits WHERE ip=?", [&ip])?;
                tx.execute("DELETE FROM ip_bans WHERE ip=?", [&ip])?;
                audit(&tx, "local", "unban_ip", ip)?;
            } else if let Some(device) = device {
                ensure!(
                    tx.execute(
                        "UPDATE devices SET pin_failures=0 WHERE id=? AND kind='web' AND active=1",
                        [device]
                    )? == 1,
                    "No active browser device"
                );
                audit(&tx, "local", "unban_device", device)?;
            }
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
            if recover {
                let manager: Option<String> =
                    tx.query_row("SELECT manager FROM members WHERE name=?", [member], |r| {
                        r.get(0)
                    })?;
                if let Some(manager) = manager {
                    manager_ok(&tx, &manager)?;
                }
            } else {
                for child in rows(
                    &tx,
                    "SELECT name FROM members WHERE manager=?",
                    [member],
                    |r| r.get::<_, String>(0),
                )? {
                    revoke_member(&tx, &child)?;
                    tx.execute("UPDATE members SET enabled=0 WHERE name=?", [&child])?;
                    audit(&tx, "local", "disable_dependent", child)?;
                }
            }
            ensure!(
                tx.execute(
                    "UPDATE members SET enabled=? WHERE name=?",
                    params![recover, member]
                )? == 1,
                "Unknown member"
            );
            revoke_member(&tx, member)?;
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
        Command::PanicReset { confirmed: _ } => {
            panic_reset(&tx, "local")?;
            eprintln!(
                "All sessions closed. Browsers need a new key; computers reconnect on their own."
            );
        }
        Command::Release { bundle } => super::updates::add(&tx, root, &bundle)?,
        Command::Releases => println!(
            "{}",
            super::updates::catalog(&tx).map_err(|e| anyhow::anyhow!(e.1))?
        ),
        Command::Rollout {
            sequence,
            role,
            device,
        } => {
            let q = super::updates::Rollout {
                sequence,
                role,
                device,
            };
            super::updates::roll_out(&tx, "local", &q).map_err(|_| {
                anyhow::anyhow!("Host that sequence first; use --role or --device, not both")
            })?;
            eprintln!("Recorded. Connected machines are told when they next report in.");
        }
        _ => unreachable!(),
    }
    if let Some(name) = invite {
        let code = invitation(&tx, &name, "local")?;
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
    // Migrate the *copy*, never the historical recovery source.
    let source =
        Connection::open_with_flags(from.join("muster.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.busy_timeout(std::time::Duration::from_secs(5))?;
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
    let _backup_guard = if restore {
        None
    } else {
        let guard = super::drive::backup_guard(from)?;
        guard.lock_shared()?;
        Some(guard)
    };
    source.backup(
        rusqlite::MAIN_DB,
        staging.path().join("muster.sqlite"),
        rusqlite::backup::NO_PROGRESS,
    )?;
    let mut snapshot = db::open(staging.path(), false, false)?;
    let tx = snapshot.transaction()?;
    ensure!(
        tx.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "Invalid snapshot"
    );
    for (object, size, hash) in rows(
        &tx,
        "SELECT object,size,sha256 FROM files UNION SELECT object,size,sha FROM drive_nodes WHERE object IS NOT NULL",
        [],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, String>(2)?,
            ))
        },
    )? {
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
    tx.execute_batch("DELETE FROM sessions; DELETE FROM invitations; DELETE FROM browser_keys; DELETE FROM login_limits;")?;
    tx.execute_batch(
        "DELETE FROM drive_uploads; DELETE FROM drive_garbage; DELETE FROM login_limits;
         UPDATE access_grants SET status='revoked' WHERE status IN ('pending','approved');
         UPDATE remote_sessions SET ended=coalesce(ended,unixepoch());
         DELETE FROM rollouts; DELETE FROM releases;",
    )?;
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
