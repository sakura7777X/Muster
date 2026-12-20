use std::{
    path::Path as FsPath,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use axum::{
    Json,
    body::Body,
    extract::{Multipart, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use muster::{Attachment, MAX_FILE, Post};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempPath;
use tokio::{fs::File, io::AsyncWriteExt};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use super::{
    App,
    auth::{Actor, actor},
    db::*,
    feed::key,
};

fn validate(file: &Attachment) -> Result<()> {
    let name = &file.name;
    if !muster::safe_component(name) || file.sha256.len() != 64 {
        return Err(BAD);
    }
    if file.size > MAX_FILE {
        return Err(Error(StatusCode::PAYLOAD_TOO_LARGE, "file_too_large"));
    }
    Ok(())
}

// Reservations are only created inside Db::run. Drop releases them even on a
// cancelled HTTP body, without waiting for another database write.
struct Reservation(Arc<AtomicU64>, u64);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

async fn stage(
    form: &mut Multipart,
    root: &FsPath,
    file: &Attachment,
    replay: bool,
) -> Result<Option<TempPath>> {
    let mut field = form.next_field().await.map_err(|_| BAD)?.ok_or(BAD)?;
    if field.name() != Some("file") {
        return Err(BAD);
    }
    let mut out = if replay {
        None
    } else {
        let (fd, path) = tempfile::Builder::new()
            .prefix(".upload-")
            .tempfile_in(root)?
            .into_parts();
        Some((File::from_std(fd), path))
    };
    let mut count = 0;
    let mut sha = Sha256::new();
    while let Some(chunk) = field.chunk().await.map_err(|_| BAD)? {
        count += chunk.len() as u64;
        if count > file.size {
            return Err(BAD);
        }
        sha.update(&chunk);
        if let Some((writer, _)) = &mut out {
            writer.write_all(&chunk).await?;
        }
    }
    if count != file.size || hex::encode(sha.finalize()) != file.sha256 {
        return Err(Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "integrity_mismatch",
        ));
    }
    if let Some((mut writer, path)) = out {
        writer.flush().await?;
        writer.sync_all().await?;
        return Ok(Some(path));
    }
    Ok(None)
}

pub async fn publish(State(app): State<App>, h: HeaderMap, form: Multipart) -> Data {
    tokio::time::timeout(Duration::from_secs(900), receive(app, h, form))
        .await
        .map_err(|_| Error(StatusCode::REQUEST_TIMEOUT, "upload_timeout"))?
}

fn fingerprint<'a>(post: &'a Post, me: &Actor) -> (&'static str, Option<i64>, &'a Post) {
    ("post", post.action.as_ref().map(|_| me.device), post)
}

pub(super) fn capacity(db: &Connection, app: &App, size: u64) -> Result<()> {
    let (used, remaining) =
        db.query_row("SELECT used+reserved,remaining FROM disk_usage", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })?;
    let need = app.reserved.load(Ordering::Relaxed).saturating_add(size);
    if used.saturating_add(need) > app.quota
        || fs2::available_space(&app.root)?
            < need
                .saturating_add(remaining)
                .saturating_add(128 * 1024 * 1024)
    {
        return Err(FULL);
    }
    Ok(())
}

// Check before sending the body, so a full disk or a lost response does not
// require streaming the entire file. The actual upload must reserve again.
pub async fn check(State(app): State<App>, h: HeaderMap, Json(post): Json<Post>) -> Data {
    let file = post.file.as_ref().ok_or(BAD)?;
    validate(file)?;
    let size = file.size;
    app.db
        .clone()
        .run(move |db| {
            let me = actor(db, &h)?;
            in_space(db, post.space, &me.name)?;
            let hash = muster::digest(serde_json::to_vec(&fingerprint(&post, &me))?);
            let result = prior(db, &me.name, key(&h)?, &hash)?;
            if result.is_none() {
                capacity(db, &app, size)?;
            }
            Ok(Json(json!({"result":result})))
        })
        .await
}

async fn receive(app: App, h: HeaderMap, mut form: Multipart) -> Data {
    let headers = h.clone();
    app.db.run(move |db| actor(db, &headers)).await?;
    let mut meta = form.next_field().await.map_err(|_| BAD)?.ok_or(BAD)?;
    if meta.name() != Some("meta") {
        return Err(BAD);
    }
    let mut data = Vec::new();
    while let Some(chunk) = meta.chunk().await.map_err(|_| BAD)? {
        if data.len() + chunk.len() > 32768 {
            return Err(BAD);
        }
        data.extend_from_slice(&chunk);
    }
    drop(meta);
    let post: Post = serde_json::from_slice(&data)?;
    if post.text.len() > 16000 {
        return Err(BAD);
    }
    let space = post.space;
    let objects = app.root.join("objects");
    let _permit = if post.file.is_some() {
        Some(app.uploads.clone().try_acquire_owned().map_err(|_| BUSY)?)
    } else {
        None
    };
    let mut reservation = None;
    let staged = if let Some(file) = &post.file {
        validate(file)?;
        let size = file.size;
        let headers = h.clone();
        let state = app.clone();
        let admission = app
            .db
            .run(move |db| {
                let me = actor(db, &headers)?;
                in_space(db, space, &me.name)?;
                let replay: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM requests WHERE member=? AND key=?)",
                    params![me.name, key(&headers)?],
                    |r| r.get(0),
                )?;
                if replay {
                    return Ok(None);
                }
                capacity(db, &state, size)?;
                state.reserved.fetch_add(size, Ordering::Relaxed);
                Ok(Some(Reservation(state.reserved, size)))
            })
            .await;
        reservation = match admission {
            Ok(reservation) => reservation,
            Err(err) if err.0 == StatusCode::INSUFFICIENT_STORAGE => {
                // A concurrent upload won the last slot. Finish reading without
                // allocating disk so HTTP/1 clients still receive the 507.
                stage(&mut form, &objects, file, true).await?;
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        stage(&mut form, &objects, file, reservation.is_none()).await?
    } else {
        None
    };
    if form.next_field().await.map_err(|_| BAD)?.is_some() {
        return Err(BAD);
    }
    let events = app.events.clone();
    let result = app
        .db
        .run(move |db| {
            let _reservation = reservation;
            let me = actor(db, &h)?;
            in_space(db, space, &me.name)?;
            let result = once(db, &me.name, key(&h)?, fingerprint(&post, &me), || {
                if post.file.is_some() && staged.is_none() {
                    return Err(CONFLICT);
                }
                let (id, result) = apply(db, &me, &post)?;
                if let (Some(file), Some(path)) = (&post.file, staged) {
                    let object = Uuid::new_v4().to_string();
                    db.execute(
                        "INSERT INTO files(message,object,name,size,sha256) VALUES(?,?,?,?,?)",
                        params![id, object, file.name, file.size as i64, file.sha256],
                    )?;
                    path.persist_noclobber(objects.join(&object))
                        .map_err(|e| e.error)?;
                    #[cfg(unix)]
                    std::fs::File::open(&objects)?.sync_all()?;
                }
                Ok(result)
            })?;
            Ok(Json(result))
        })
        .await?;
    let _ = events.send(super::live::Change::Space(space));
    Ok(result)
}

fn insert(db: &Connection, me: &Actor, p: &Post) -> Result<i64> {
    if p.text.trim().is_empty() && p.file.is_none() {
        return Err(BAD);
    }
    if let Some(peer) = &p.assign {
        if me.role == "dropzone" && peer != &me.name {
            return Err(MISSING);
        }
        in_space(db, p.space, peer)?;
        db.query_row(
            "SELECT 1 FROM members WHERE name=? AND enabled=1",
            [peer],
            |_| Ok(()),
        )?;
    }
    if let Some(parent) = p.reply {
        db.query_row(
            "SELECT 1 FROM messages WHERE space=? AND id=?",
            params![p.space, parent],
            |_| Ok(()),
        )?;
    }
    db.execute("INSERT INTO messages(space,sender,device,body,reply,assignee,status) VALUES(?,?,?,?,?,?,?)",
        params![p.space,me.name,me.device,p.text,p.reply,p.assign,p.assign.as_ref().map(|_|"open")])?;
    Ok(db.last_insert_rowid())
}

fn apply(db: &Connection, me: &Actor, p: &Post) -> Result<(i64, Value)> {
    let Some(action) = p.action.as_deref() else {
        if p.version.is_some() {
            return Err(BAD);
        }
        let id = insert(db, me, p)?;
        if let Some(parent) = p.reply {
            db.execute("UPDATE messages SET progress=unixepoch() WHERE id=? AND claimant=? AND status='claimed' AND review=0",
                params![parent,me.device])?;
        }
        return Ok((id, json!({"id":id,"space":p.space})));
    };
    let id = p.reply.ok_or(BAD)?;
    let version = p.version.ok_or(BAD)?;
    let (sender,assignee,status,device,review,actual)=db.query_row(
        "SELECT sender,assignee,status,claimant,review,version FROM messages WHERE space=? AND id=? AND status IS NOT NULL",
        params![p.space,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,Option<i64>>(3)?,r.get::<_,bool>(4)?,r.get::<_,i64>(5)?)))?;
    if version != actual
        || !matches!(status.as_str(), "open" | "claimed")
        || review != (action == "confirm")
    {
        return Err(CONFLICT);
    }
    if p.assign.is_some() {
        return Err(BAD);
    }
    let mine = assignee == me.name;
    let terminal = match action {
        "confirm" if mine || sender == me.name => None,
        "claim" if mine && status == "open" => None,
        "resume" if mine && status == "claimed" && device != Some(me.device) => None,
        "done" if mine && device == Some(me.device) => Some("done"),
        "return" if mine && (device.is_none() || device == Some(me.device)) => Some("returned"),
        "cancel" if sender == me.name => Some("cancelled"),
        _ => return Err(CONFLICT),
    };
    let mut reply = None;
    if let Some(state) = terminal {
        if p.text.trim().is_empty() {
            return Err(BAD);
        }
        reply = Some(insert(db, me, p)?);
        db.execute(
            "UPDATE messages SET status=?,outcome=?,version=version+1 WHERE id=? AND version=?",
            params![state, reply, id, version],
        )?;
    } else {
        if !p.text.is_empty() || p.file.is_some() {
            return Err(BAD);
        }
        if action == "confirm" {
            db.execute(
                "UPDATE messages SET review=0,version=version+1 WHERE id=? AND version=?",
                params![id, version],
            )?;
        } else {
            db.execute("UPDATE messages SET claimant=?,claimed_at=unixepoch(),progress=unixepoch(),status='claimed',version=version+1
                WHERE id=? AND version=?",params![me.device,id,version])?;
        }
    }
    audit(db, &me.name, action, format!("{id}@{}", me.device))?;
    Ok((
        reply.unwrap_or(id),
        json!({"id":id,"version":version+1,"action":action,"reply":reply}),
    ))
}

pub async fn download(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response> {
    let (object,name,size,sha)=app.db.run(move|db|{
        let me=actor(db,&h)?;
        Ok(db.query_row("SELECT f.object,f.name,f.size,f.sha256 FROM files f JOIN messages m ON m.id=f.message
            JOIN participants p ON p.space=m.space WHERE p.member=? AND m.id=? AND f.removed=0",
            params![me.name,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)? as u64,r.get::<_,String>(3)?)))?)
    }).await?;
    let file = File::open(app.root.join("objects").join(object)).await?;
    if file.metadata().await?.len() != size {
        return Err(INTERNAL);
    }
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        utf8_percent_encode(&name, NON_ALPHANUMERIC)
    );
    Ok((
        [
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::HeaderName::from_static("x-sha256"), sha),
        ],
        Body::from_stream(ReaderStream::new(file)),
    )
        .into_response())
}

pub async fn visibility(
    State(app): State<App>,
    h: HeaderMap,
    Path((id, operation)): Path<(i64, String)>,
) -> Data {
    let remove = match operation.as_str() {
        "remove" | "purge" => true,
        "restore" => false,
        _ => return Err(MISSING),
    };
    let purge = operation == "purge";
    let result = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            db.query_row(
            "SELECT 1 FROM messages m JOIN participants p ON m.space=p.space AND m.sender=p.member
             JOIN files f ON f.message=m.id WHERE m.id=? AND m.sender=?",
            params![id,me.name], |_|Ok(())
        )?;
            let result = once(db, &me.name, key(&h)?, ("file", &operation, id), || {
                if purge {
                    // Frees the bytes for good. Only something already removed can be purged,
                    // so one click never both hides and destroys.
                    let object: String = db.query_row(
                        "SELECT object FROM files WHERE message=? AND removed=1",
                        [id],
                        |r| r.get(0),
                    )?;
                    db.execute("INSERT OR IGNORE INTO drive_garbage VALUES(?)", [&object])?;
                    db.execute(
                        "DELETE FROM drive_nodes WHERE object=?1 OR (path='.chat-uploads/'||?2
                         AND space=(SELECT space FROM messages WHERE id=?2))",
                        params![object, id],
                    )?;
                    db.execute("DELETE FROM files WHERE message=?", [id])?;
                    db.execute(
                        "UPDATE messages SET body='（附件已彻底删除）' WHERE id=? AND body=''",
                        [id],
                    )?;
                    audit(db, &me.name, "purge_file", id)?;
                    return Ok(json!({"id":id,"purged":true}));
                }
                db.execute(
                    "UPDATE files SET removed=? WHERE message=?",
                    params![remove, id],
                )?;
                audit(db, &me.name, &operation, id)?;
                Ok(json!({"id":id,"removed":remove}))
            })?;
            Ok(Json(result))
        })
        .await?;
    if purge {
        // Free the bytes now rather than at the janitor's next round.
        let root = app.root.clone();
        let _ = app.db.run(move |db| super::drive::collect(db, &root)).await;
    }
    Ok(result)
}
