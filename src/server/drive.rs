use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::Path as FsPath,
    time::Duration,
};

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use muster::{DRIVE_BLOCK, DRIVE_CHUNK, safe_component};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use super::{
    App,
    auth::{Actor, actor},
    db::*,
    post::capacity,
};

#[derive(Deserialize, Serialize)]
pub struct Location {
    space: i64,
    #[serde(default)]
    path: String,
}
#[derive(Deserialize)]
pub struct Listing {
    space: i64,
    #[serde(default)]
    path: String,
    #[serde(default)]
    trash: bool,
    #[serde(default)]
    after: i64,
}
#[derive(Deserialize)]
pub struct Upload {
    space: i64,
    path: String,
    size: u64,
    sha: String,
}
#[derive(Deserialize)]
pub struct Offset {
    offset: u64,
    #[serde(default)]
    parallel: bool,
}

fn validate(path: &str, allow_root: bool) -> Result<()> {
    if path.is_empty() && allow_root {
        return Ok(());
    }
    if path.len() > 2048 || path.split('/').count() > 32 || !path.split('/').all(safe_component) {
        return Err(BAD);
    }
    Ok(())
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}
fn writable(path: &str) -> Result<()> {
    validate(path, false)?;
    if path.split('/').next() == Some(".chat-uploads") {
        return Err(Error(StatusCode::CONFLICT, "chat_readonly"));
    }
    Ok(())
}
fn directory(db: &Connection, space: i64, path: &str) -> Result<()> {
    validate(path, true)?;
    if !path.is_empty() {
        db.query_row("SELECT 1 FROM drive_nodes WHERE space=? AND path=? AND hidden=0 AND trashed IS NULL AND object IS NULL",params![space,path],|_|Ok(()))?;
    }
    Ok(())
}
fn can_manage(db: &Connection, me: &Actor, space: i64, owner: &str) -> Result<bool> {
    Ok(owner==me.name || db.query_row("SELECT (kind IN ('public','dropzone') AND ? IN ('owner','chief')) OR (kind='box' AND creator=?) FROM spaces WHERE id=?",params![me.role,me.name,space],|r|r.get::<_,Option<bool>>(0))?.unwrap_or(false))
}
pub async fn list(State(app): State<App>, h: HeaderMap, Query(q): Query<Listing>) -> Data {
    app.db.run(move|db|{
        let me=actor(db,&h)?; in_space(db,q.space,&me.name)?;
        directory(db,q.space,&q.path)?;
        let prefix=if q.path.is_empty(){String::new()}else{format!("{}/",q.path)};
        let mut items=rows(db,"SELECT id,path,uploader,object IS NULL,size,sha,trashed FROM drive_nodes
            WHERE space=?1 AND id>?2 AND hidden=0 AND ((?3 AND trashed IS NOT NULL) OR (NOT ?3 AND trashed IS NULL AND substr(path,1,length(?4))=?4 AND instr(substr(path,length(?4)+1),'/')=0))
            ORDER BY id LIMIT 201",params![q.space,q.after,q.trash,prefix],|r|Ok(json!({
                "id":r.get::<_,i64>(0)?,"path":r.get::<_,String>(1)?,"uploader":r.get::<_,String>(2)?,"directory":r.get::<_,bool>(3)?,"size":r.get::<_,i64>(4)?,"sha":r.get::<_,String>(5)?,"trashed":r.get::<_,Option<i64>>(6)?
            })))?;
        let next=if items.len()>200{items.pop();Some(items[199]["id"].clone())}else{None};
        Ok(Json(json!({"items":items,"next":next})))
    }).await
}
pub async fn mkdir(State(app): State<App>, h: HeaderMap, Json(q): Json<Location>) -> Data {
    writable(&q.path)?;
    let space = q.space;
    let (v,created)=app.db.run(move|db|{
        let me=actor(db,&h)?;in_space(db,q.space,&me.name)?;
        directory(db,q.space,parent(&q.path))?;
        let created=db.execute("INSERT OR IGNORE INTO drive_nodes(space,path,uploader) SELECT ?,?,? WHERE NOT EXISTS(SELECT 1 FROM drive_uploads WHERE space=?1 AND path=?2)",params![q.space,q.path,me.name])?;
        directory(db,q.space,&q.path)?;
        Ok((Json(json!({"path":q.path})),created))
    }).await?;
    if created != 0 {
        let _ = app.events.send(super::live::Change::Drive(space));
    }
    Ok(v)
}
pub async fn start(State(app): State<App>, h: HeaderMap, Json(u): Json<Upload>) -> Data {
    writable(&u.path)?;
    if u.size > i64::MAX as u64
        || u.sha.len() != 64
        || !u
            .sha
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return Err(BAD);
    }
    app.db.clone().run(move|db|{
        let me=actor(db,&h)?;in_space(db,u.space,&me.name)?;
        directory(db,u.space,parent(&u.path))?;
        if let Some((id,owner,size,sha))=db.query_row("SELECT id,uploader,size,sha FROM drive_nodes WHERE space=? AND path=? AND trashed IS NULL",params![u.space,u.path],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?))).optional()?{
            if owner!=me.name || size!=u.size as i64 || sha!=u.sha{return Err(CONFLICT);}
            return Ok(Json(json!({"node":id,"offset":size})));
        }
        if let Some((id,offset))=db.query_row("SELECT id,received FROM drive_uploads WHERE space=? AND path=? AND uploader=? AND size=? AND sha=? AND expires>unixepoch()",params![u.space,u.path,me.name,u.size as i64,u.sha],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).optional()?{
            return offer(db,id,offset);
        }
        capacity(db,&app,u.size)?;
        if db.query_row("SELECT count(*) FROM drive_uploads WHERE uploader=?",[&me.name],|r|r.get::<_,u32>(0))?>=16{return Err(BUSY);}
        let id=Uuid::new_v4().to_string();
        db.execute("INSERT INTO drive_uploads(id,space,path,uploader,size,sha,expires) VALUES(?,?,?,?,?,?,unixepoch()+86400)",params![id,u.space,u.path,me.name,u.size as i64,u.sha])?;
        File::create_new(app.root.join("objects").join(&id))?.sync_all()?;
        #[cfg(unix)] File::open(app.root.join("objects"))?.sync_all()?;
        offer(db,id,0)
    }).await
}
const WINDOW: usize = 16;
fn offer(db: &Connection, id: String, offset: i64) -> Data {
    let parts = rows(
        db,
        "SELECT start FROM drive_parts WHERE upload=? ORDER BY start",
        [&id],
        |r| r.get::<_, i64>(0),
    )?;
    Ok(Json(
        json!({"upload":id,"offset":offset,"chunk":DRIVE_CHUNK,"block":DRIVE_BLOCK,"window":WINDOW,"parts":parts}),
    ))
}
struct Session {
    space: i64,
    path: String,
    size: u64,
    offset: u64,
    sha: String,
}
fn session(db: &Connection, h: &HeaderMap, id: &str) -> Result<(Actor, Session)> {
    let me = actor(db, h)?;
    let s=db.query_row("SELECT space,path,size,received,sha FROM drive_uploads WHERE id=? AND uploader=? AND expires>unixepoch()",params![id,me.name],|r|Ok(Session{space:r.get(0)?,path:r.get(1)?,size:r.get::<_,i64>(2)? as u64,offset:r.get::<_,i64>(3)? as u64,sha:r.get(4)?}))?;
    in_space(db, s.space, &me.name)?;
    Ok((me, s))
}
pub async fn part(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    Query(q): Query<Offset>,
    body: axum::extract::Request,
) -> Data {
    let id = id.to_string();
    let headers = h.clone();
    let probe = id.clone();
    let _permit = app.uploads.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let limit = if q.parallel { DRIVE_BLOCK } else { DRIVE_CHUNK };
    app.db
        .run(move |db| session(db, &headers, &probe).map(|_| ()))
        .await?;
    let bytes: Bytes = tokio::time::timeout(
        Duration::from_secs(120),
        axum::body::to_bytes(body.into_body(), limit),
    )
    .await
    .map_err(|_| BUSY)?
    .map_err(|_| BAD)?;
    store(&app, h, id, q, bytes).await
}

// Independent WebSockets avoid multiplexing all upload traffic over a single
// lossy HTTP/2 connection. The cookie never appears in a URL or a frame.
pub async fn stream(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<Uuid>,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if h.get(header::ORIGIN)
        .is_none_or(|v| v != app.origin.as_str())
        || !h.contains_key(header::COOKIE)
    {
        return Err(AUTH);
    }
    let id = id.to_string();
    let key = id.clone();
    let headers = h.clone();
    app.db
        .run(move |db| session(db, &headers, &key).map(|_| ()))
        .await?;
    let permit = app
        .transfer_sockets
        .clone()
        .try_acquire_owned()
        .map_err(|_| BUSY)?;
    Ok(ws
        .max_frame_size(DRIVE_BLOCK + 8)
        .max_message_size(DRIVE_BLOCK + 8)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            receive_blocks(app, h, id, socket).await;
        })
        .into_response())
}

async fn receive_blocks(app: App, h: HeaderMap, id: String, mut ws: WebSocket) {
    while let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(90), ws.recv()).await {
        let mut data = match msg {
            Message::Binary(data) if data.len() > 8 => data,
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => break,
        };
        let offset = u64::from_le_bytes(data.split_to(8)[..].try_into().unwrap());
        let result = match app.uploads.try_acquire() {
            Ok(_permit) => {
                store(
                    &app,
                    h.clone(),
                    id.clone(),
                    Offset {
                        offset,
                        parallel: true,
                    },
                    data,
                )
                .await
            }
            Err(_) => Err(BUSY),
        };
        let (reply, done) = match result {
            Ok(Json(ack)) => (ack, false),
            Err(e) => (json!({"error":e.1,"status":e.0.as_u16()}), true),
        };
        if !matches!(
            tokio::time::timeout(
                Duration::from_secs(10),
                ws.send(Message::Text(reply.to_string().into()))
            )
            .await,
            Ok(Ok(()))
        ) || done
        {
            break;
        }
    }
}

async fn store(app: &App, h: HeaderMap, id: String, q: Offset, bytes: Bytes) -> Data {
    let object = app.root.join("objects").join(&id);
    app.db
        .run(move |db| {
            // Recheck the session, lock state and membership for every block,
            // including frames from sockets opened before a revocation.
            let (_, s) = session(db, &h, &id)?;
            let block = DRIVE_BLOCK as u64;
            let unit = if q.parallel {
                block
            } else {
                DRIVE_CHUNK as u64
            };
            if q.offset >= s.size
                || !q.offset.is_multiple_of(block)
                || bytes.len() as u64 != (s.size - q.offset).min(unit)
            {
                return Err(BAD);
            }
            if !q.parallel && q.offset != s.offset || q.offset >= s.offset + WINDOW as u64 * block {
                return Err(CONFLICT);
            }
            let end = q.offset + bytes.len() as u64;
            if q.parallel
                && (q.offset < s.offset
                    || db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM drive_parts WHERE upload=? AND start=?)",
                        params![id, q.offset as i64],
                        |r| r.get::<_, bool>(0),
                    )?)
            {
                return Ok(Json(json!({"offset":s.offset,"accepted":end})));
            }
            let mut file = OpenOptions::new().write(true).open(object)?;
            if file.metadata()?.len() < s.offset {
                return Err(INTERNAL);
            }
            file.seek(SeekFrom::Start(q.offset))?;
            file.write_all(&bytes)?;
            file.sync_data()?;
            // Never advertise a hole as a resumable prefix. The file is durable
            // before any receipt, and the receipts advance in the same transaction.
            let mut offset = s.offset;
            if q.offset == s.offset {
                offset = end;
                if q.parallel {
                    for start in rows(
                        db,
                        "SELECT start FROM drive_parts WHERE upload=? ORDER BY start",
                        [&id],
                        |r| r.get::<_, i64>(0),
                    )? {
                        if start as u64 != offset {
                            break;
                        }
                        offset = s.size.min(offset + block);
                    }
                    db.execute(
                        "DELETE FROM drive_parts WHERE upload=? AND start<?",
                        params![id, offset as i64],
                    )?;
                } else {
                    // A legacy writer resumes sequentially at the first gap.
                    db.execute("DELETE FROM drive_parts WHERE upload=?", [&id])?;
                }
            } else {
                db.execute(
                    "INSERT INTO drive_parts(upload,start) VALUES(?,?)",
                    params![id, q.offset as i64],
                )?;
            }
            db.execute(
                "UPDATE drive_uploads SET received=?,expires=unixepoch()+86400 WHERE id=?",
                params![offset as i64, id],
            )?;
            Ok(Json(json!({"offset":offset,"accepted":end})))
        })
        .await
}
pub async fn finish(State(app): State<App>, h: HeaderMap, Path(id): Path<Uuid>) -> Data {
    let id = id.to_string();
    let check = id.clone();
    let headers = h.clone();
    let _permit = app.uploads.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let expected = app
        .db
        .run(move |db| {
            let (_, s) = session(db, &headers, &check)?;
            if s.offset != s.size {
                return Err(CONFLICT);
            }
            Ok(s.sha)
        })
        .await?;
    let object = app.root.join("objects").join(&id);
    let actual = tokio::task::spawn_blocking(move || muster::file_digest(&object))
        .await
        .map_err(|_| INTERNAL)??;
    if expected != actual {
        // A completed but corrupt session cannot be resumed from its final offset.
        // Retire its reservation atomically so a retry can start a fresh object.
        app.db.run(move |db| discard(db, &h, &id)).await?;
        return Err(Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "integrity_mismatch",
        ));
    }
    let (space, v) = app
        .db
        .run(move |db| {
            let (me, s) = session(db, &h, &id)?;
            directory(db, s.space, parent(&s.path))?;
            db.execute(
                "INSERT INTO drive_nodes(space,path,uploader,object,size,sha) VALUES(?,?,?,?,?,?)",
                params![s.space, s.path, me.name, id, s.size as i64, s.sha],
            )?;
            let node = db.last_insert_rowid();
            db.execute("DELETE FROM drive_uploads WHERE id=?", [id])?;
            audit(db, &me.name, "drive_publish", node)?;
            Ok((s.space, Json(json!({"node":node,"size":s.size}))))
        })
        .await?;
    let _ = app.events.send(super::live::Change::Drive(space));
    Ok(v)
}
fn discard(db: &Connection, h: &HeaderMap, id: &str) -> Result<()> {
    session(db, h, id)?;
    db.execute("INSERT INTO drive_garbage VALUES(?)", [id])?;
    db.execute("DELETE FROM drive_uploads WHERE id=?", [id])?;
    Ok(())
}
pub async fn abort(State(app): State<App>, h: HeaderMap, Path(id): Path<Uuid>) -> Data {
    let id = id.to_string();
    app.db
        .run(move |db| {
            discard(db, &h, &id)?;
            Ok(Json(json!({"cancelled":true})))
        })
        .await
}
#[derive(Deserialize)]
pub struct Destination {
    path: String,
}
pub async fn relocate(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(to): Json<Destination>,
) -> Data {
    writable(&to.path)?;
    let space=app.db.run(move|db|{
        let me=actor(db,&h)?;
        let (space,old,owner,dir):(i64,String,String,bool)=db.query_row("SELECT n.space,n.path,n.uploader,object IS NULL FROM drive_nodes n JOIN participants p ON p.space=n.space WHERE n.id=? AND p.member=? AND n.trashed IS NULL",params![id,me.name],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        writable(&old)?;if !can_manage(db,&me,space,&owner)?{return Err(MISSING);}
        directory(db,space,parent(&to.path))?;
        if to.path==old{return Ok(space);}
        let prefix=format!("{old}/");
        if to.path.starts_with(&prefix)||db.query_row("SELECT EXISTS(SELECT 1 FROM drive_uploads WHERE space=?1 AND (path=?2 OR instr(path,?3)=1))",params![space,to.path,prefix],|r|r.get::<_,bool>(0))?{return Err(CONFLICT);}
        if dir{
            for (other,sub) in rows(db,"SELECT DISTINCT uploader,path FROM drive_nodes WHERE space=? AND instr(path,?)=1",params![space,prefix],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?{
                if !can_manage(db,&me,space,&other)?{return Err(MISSING);}
                validate(&format!("{}{}",to.path,&sub[old.len()..]),false)?;
            }
            db.execute("UPDATE drive_nodes SET path=?1||substr(path,length(?2)+1) WHERE space=?3 AND instr(path,?4)=1",params![to.path,old,space,prefix])?;
        }
        db.execute("UPDATE drive_nodes SET path=? WHERE id=?",params![to.path,id])?;
        audit(db,&me.name,"drive_move",id)?;Ok(space)
    }).await?;
    let _ = app.events.send(super::live::Change::Drive(space));
    Ok(Json(json!({"id":id})))
}
pub async fn change(
    State(app): State<App>,
    h: HeaderMap,
    Path((id, op)): Path<(i64, String)>,
) -> Data {
    let (space,v)=app.db.run(move|db|{
        let me=actor(db,&h)?;
        let (space,path,owner,trashed,object):(i64,String,String,bool,Option<String>)=db.query_row("SELECT n.space,n.path,n.uploader,n.trashed IS NOT NULL,n.object FROM drive_nodes n JOIN participants p ON n.space=p.space WHERE n.id=? AND p.member=?",params![id,me.name],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        if !can_manage(db,&me,space,&owner)?{return Err(MISSING);}
        writable(&path)?;
        match op.as_str(){
            "trash" if !trashed=>{
                let prefix=format!("{path}/");
                if object.is_none() && db.query_row("SELECT EXISTS(SELECT 1 FROM drive_nodes WHERE space=?1 AND trashed IS NULL AND instr(path,?2)=1 UNION ALL SELECT 1 FROM drive_uploads WHERE space=?1 AND instr(path,?2)=1)",params![space,prefix],|r|r.get::<_,bool>(0))?{return Err(Error(StatusCode::CONFLICT,"directory_not_empty"));}
                db.execute("UPDATE drive_nodes SET trashed=unixepoch() WHERE id=?",[id])?;
            }
            "restore" if trashed=>{ directory(db,space,parent(&path))?;
                if db.query_row("SELECT EXISTS(SELECT 1 FROM drive_uploads WHERE space=? AND path=?)",params![space,path],|r|r.get::<_,bool>(0))?{return Err(CONFLICT);}
                db.execute("UPDATE drive_nodes SET trashed=NULL WHERE id=?",[id])?;
            }
            "purge" if trashed=>{if let Some(obj)=object{db.execute("INSERT INTO drive_garbage VALUES(?)",[obj])?;}db.execute("DELETE FROM drive_nodes WHERE id=?",[id])?;}
            _=>return Err(CONFLICT)
        }
        audit(db,&me.name,&format!("drive_{op}"),id)?;
        Ok((space,Json(json!({"id":id}))))
    }).await?;
    let _ = app.events.send(super::live::Change::Drive(space));
    Ok(v)
}
pub async fn download(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response> {
    let headers = h.clone();
    let (obj,path,size,sha)=app.db.run(move|db|{
        let me=actor(db,&headers)?;
        Ok(db.query_row("SELECT object,path,size,sha FROM drive_nodes n JOIN participants p ON p.space=n.space WHERE p.member=? AND n.id=? AND hidden=0 AND object IS NOT NULL AND trashed IS NULL",params![me.name,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)? as u64,r.get::<_,String>(3)?)))?)
    }).await?;
    let mut file = tokio::fs::File::open(app.root.join("objects").join(obj)).await?;
    if file.metadata().await?.len() != size {
        return Err(INTERNAL);
    }
    let mut res = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header("x-sha256", &sha)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!(
                "attachment; filename*=UTF-8''{}",
                utf8_percent_encode(path.rsplit('/').next().unwrap(), NON_ALPHANUMERIC)
            ),
        );
    let len = if let Some(range) = h.get(header::RANGE) {
        let span = range
            .to_str()
            .ok()
            .and_then(|s| s.strip_prefix("bytes="))
            .and_then(|s| s.split_once('-'))
            .and_then(|(a, b)| {
                if size == 0 {
                    return None;
                }
                if a.is_empty() {
                    let n = b.parse::<u64>().ok()?;
                    return (n > 0).then_some((size.saturating_sub(n), size - 1));
                }
                let a = a.parse::<u64>().ok()?;
                let b = if b.is_empty() {
                    size - 1
                } else {
                    b.parse::<u64>().ok()?.min(size - 1)
                };
                (a <= b).then_some((a, b))
            });
        let Some((a, b)) = span else {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
            )
                .into_response());
        };
        file.seek(SeekFrom::Start(a)).await?;
        res = res
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {a}-{b}/{size}"));
        b - a + 1
    } else {
        size
    };
    res.header(header::CONTENT_LENGTH, len)
        .body(Body::from_stream(ReaderStream::new(file.take(len))))
        .map_err(|_| INTERNAL)
}
pub fn backup_guard(root: &FsPath) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("snapshot.lock"))
}
pub(super) fn collect(db: &Connection, root: &FsPath) -> Result<()> {
    let guard = backup_guard(root)?;
    if guard.try_lock().is_err() {
        return Ok(());
    }
    for id in rows(db, "SELECT object FROM drive_garbage LIMIT 64", [], |r| {
        r.get::<_, String>(0)
    })? {
        Uuid::parse_str(&id).map_err(|_| INTERNAL)?;
        // Only committed tombstones may be unlinked: rolling back a newly created
        // tombstone must never resurrect metadata after its bytes are gone.
        let live:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM drive_nodes WHERE object=?1 UNION ALL SELECT 1 FROM drive_uploads WHERE id=?1 UNION ALL SELECT 1 FROM files WHERE object=?1)",[&id],|r|r.get(0))?;
        if live {
            return Err(INTERNAL);
        }
        match fs::remove_file(root.join("objects").join(&id)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => continue,
        }
        db.execute("DELETE FROM drive_garbage WHERE object=?", [id])?;
    }
    Ok(())
}
pub async fn janitor(app: App) {
    loop {
        let root = app.root.clone();
        let result=app.db.run(|db|{
            db.execute_batch("INSERT OR IGNORE INTO drive_garbage SELECT id FROM drive_uploads WHERE expires<=unixepoch();
            DELETE FROM drive_uploads WHERE expires<=unixepoch();
            INSERT OR IGNORE INTO drive_garbage SELECT object FROM drive_nodes WHERE object IS NOT NULL AND trashed<=unixepoch()-604800;
            DELETE FROM drive_nodes WHERE trashed<=unixepoch()-604800;")?;Ok(())
        }).await;
        if result.is_ok() {
            let _ = app.db.run(move |db| collect(db, &root)).await;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}
