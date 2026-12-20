use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
};
use muster::{MAX_FILE, VERSION};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{App, auth::actor, db::*};

pub fn key(h: &HeaderMap) -> Result<&str> {
    h.get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .ok_or(BAD)
}

pub async fn overview(State(app): State<App>, h: HeaderMap) -> Data {
    app.db.run(move|db|{
        let me=actor(db,&h)?;
        let members=rows(db,"SELECT member FROM roster WHERE viewer=? ORDER BY member",[&me.name],|r|r.get::<_,String>(0))?;
        let avatars=rows(db,"SELECT a.member,a.revision FROM avatars a JOIN roster r ON a.member=r.member WHERE r.viewer=?",[&me.name],|r|{
            Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))
        })?.into_iter().collect::<std::collections::BTreeMap<_,_>>();
        let projects=matches!(me.role.as_str(),"owner"|"chief"|"agent");
        let project_members=if projects { rows(db,"SELECT name FROM members WHERE enabled=1 AND role IN ('owner','chief','agent') ORDER BY name",[],|r|r.get::<_,String>(0))? } else {vec![]};
        let spaces=rows(db,"SELECT s.id,s.kind,s.title,s.creator,
              (SELECT count(*) FROM messages m WHERE m.space=s.id AND m.id>p.last_read AND m.sender<>p.member),
              (SELECT max(id) FROM messages m WHERE m.space=s.id)
            FROM participants p JOIN spaces s ON s.id=p.space WHERE p.member=? ORDER BY 6 DESC,s.id", [&me.name], |r|{
            let id:i64=r.get(0)?;
            let participants=rows(db,"SELECT p.member FROM participants p JOIN roster r ON r.member=p.member WHERE p.space=? AND r.viewer=? ORDER BY p.member",params![id,me.name],|r|r.get::<_,String>(0))?;
            Ok(json!({"id":id,"kind":r.get::<_,String>(1)?,"title":r.get::<_,String>(2)?,"creator":r.get::<_,Option<String>>(3)?,
                "unread":r.get::<_,i64>(4)?,"latest":r.get::<_,Option<i64>>(5)?,"members":participants}))
        })?;
        let probes=app.probes.lock().map_err(|_|INTERNAL)?;
        let devices=rows(db,"SELECT id,d.member,coalesce(nullif(display_name,''),label),kind,seen,version,label,note,icon,city,(SELECT revision FROM device_avatars a WHERE a.device=d.id),place,ip FROM devices d JOIN roster r ON r.member=d.member WHERE r.viewer=? AND active=1 ORDER BY seen DESC,id",params![me.name], |r|{
            Ok(json!({"id":r.get::<_,i64>(0)?,"member":r.get::<_,String>(1)?,"label":r.get::<_,String>(2)?,
                "kind":r.get::<_,String>(3)?,"seen":r.get::<_,i64>(4)?,"version":r.get::<_,String>(5)?,
                "enrolled_label":r.get::<_,String>(6)?,"note":r.get::<_,String>(7)?,"icon":r.get::<_,String>(8)?,"probe_at":super::live::presence(&probes,r.get(0)?),
                "city":if me.owner {r.get::<_,String>(9)?} else {String::new()},"avatar":r.get::<_,Option<String>>(10)?,
                "place":if me.owner {serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(11)?).ok()} else {None},
                "ip":if me.owner {r.get::<_,String>(12)?} else {String::new()}}))
        })?;
        let pending:i64=db.query_row("SELECT count(*) FROM messages m JOIN participants p ON p.space=m.space AND p.member=m.assignee
            WHERE assignee=? AND status IN ('open','claimed')",[&me.name],|r|r.get(0))?;
        let storage=if me.owner{
            let used:i64=db.query_row("SELECT used+reserved FROM disk_usage",[],|r|r.get(0))?;
            Some(json!({"used":used,"quota":app.quota}))
        }else{None};
        let recovery:Option<i64>=db.query_row("SELECT value FROM metadata WHERE key='restored'",[],|r|r.get(0)).optional()?;
        let snapshot:Option<i64>=db.query_row("SELECT value FROM metadata WHERE key='snapshot'",[],|r|r.get(0)).optional()?;
        Ok(Json(json!({"name":me.name,"owner":me.owner,"role":me.role,"can_project":projects,"project_members":project_members,"device":me.device,"desktop":me.desktop,"members":members,"devices":devices,
            "spaces":spaces,"pending":pending,"max_file":MAX_FILE,"version":VERSION,"storage":storage,
            "restored":recovery,"snapshot":snapshot,"avatars":avatars})))
    }).await
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    view: String,
    space: Option<i64>,
    id: Option<i64>,
    thread: Option<i64>,
    before: Option<i64>,
    q: String,
    sender: Option<String>,
}

const FEED:&str="
SELECT m.id,m.space,s.kind,s.title,m.sender,m.body,m.created,m.reply,m.assignee,m.status,m.version,
 m.claimant,d.label,m.claimed_at,m.review,
 (d.active=0 OR m.progress<=unixepoch()-86400),m.outcome,m.id>p.last_read AND m.sender<>?1,
 f.name,f.size,f.sha256,f.removed,orig.body,
 (SELECT body FROM messages WHERE reply=m.id ORDER BY id DESC LIMIT 1),d.seen,
 EXISTS(SELECT 1 FROM participants WHERE member=m.assignee AND space=m.space),
 (SELECT count(*) FROM messages WHERE reply=m.id)
FROM messages m JOIN spaces s ON m.space=s.id
LEFT JOIN participants p ON p.space=m.space AND p.member=?1
LEFT JOIN devices d ON d.id=m.claimant
LEFT JOIN files f ON f.message=m.id
LEFT JOIN messages orig ON orig.id=m.reply
WHERE ((?2='archive' AND s.kind<>'personal') OR (?2<>'archive' AND p.member IS NOT NULL))
AND (?3 IS NULL OR m.space=?3) AND (?4 IS NULL OR m.id<?4)
AND (?5 IS NULL OR m.id=?5) AND (?6 IS NULL OR m.id=?6 OR m.reply=?6)
AND (?7='' OR instr(lower(m.body),lower(?7)) OR (?2<>'archive' AND instr(lower(f.name),lower(?7))) OR instr(lower(s.title),lower(?7)))
AND (?8 IS NULL OR m.sender=?8)
AND CASE ?2
    WHEN 'pending' THEN m.assignee=?1 AND m.status IN ('open','claimed')
    WHEN 'sent' THEN m.sender=?1
    WHEN 'unread' THEN m.id>p.last_read AND m.sender<>?1
    WHEN 'files' THEN f.message IS NOT NULL
    WHEN 'received' THEN f.message IS NOT NULL AND m.sender<>?1
    ELSE 1 END
ORDER BY m.id DESC LIMIT 41";

pub async fn messages(State(app): State<App>, h: HeaderMap, Query(q): Query<Filter>) -> Data {
    app.db.run(move|db|{
        let me=actor(db,&h)?;
        let archive=q.view=="archive";
        if archive {
            if !me.owner{return Err(MISSING)}
            audit(db,&me.name,"view_messages",me.device)?;
        }else if let Some(id)=q.space{in_space(db,id,&me.name)?}
        if !matches!(q.view.as_str(),""|"all"|"pending"|"unread"|"files"|"sent"|"received"|"archive") || q.q.len()>256{return Err(BAD)}
        let mut items=rows(db,FEED,params![me.name,q.view,q.space,q.before,q.id,q.thread,q.q,q.sender],|r|{
            let num=|i:usize|r.get::<_,Option<i64>>(i);
            let boolean=|i:usize|r.get::<_,Option<bool>>(i).map(|x|x.unwrap_or_default());
            let text=|i:usize|r.get::<_,Option<String>>(i);
            let id:i64=r.get(0)?;
            let file=if text(18)?.is_some() && !archive {
                Some(json!({"id":id,"name":text(18)?,"size":num(19)?,"sha256":text(20)?,"removed":boolean(21)?}))
            }else{None};
            let task=if text(8)?.is_some(){
                Some(json!({"assignee":text(8)?,"status":text(9)?,"version":num(10)?,"device":num(11)?,
                    "label":if archive {None}else{text(12)?},"claimed_at":num(13)?,"review":boolean(14)?,
                    "stale":boolean(15)?,"outcome":num(16)?,"seen":num(24)?,"present":boolean(25)?}))
            }else{None};
            Ok(json!({"id":id,"space_id":num(1)?,"source_kind":text(2)?,"title":text(3)?,"sender_id":text(4)?,
                "text":text(5)?,"created":num(6)?,"reply":num(7)?,"task":task,"unread":!archive && boolean(17)?,
                "file":file,"quoted":text(22)?,"latest_reply":text(23)?,"replies":num(26)?}))
        })?;
        let next=if items.len()>40{items.pop();Some(items[39]["id"].clone())}else{None};
        Ok(Json(json!({"items":items,"before":next,"readonly":archive})))
    }).await
}

#[derive(Deserialize)]
pub struct Read {
    space: i64,
    through: i64,
}
pub async fn read(State(app): State<App>, h: HeaderMap, Json(req): Json<Read>) -> Data {
    app.db.run(move|db|{
        let me=actor(db,&h)?;
        if db.execute("UPDATE participants SET last_read=max(last_read,?1) WHERE member=?2 AND space=?3 AND
           EXISTS(SELECT 1 FROM messages WHERE id=?1 AND space=?3)",params![req.through,me.name,req.space])?==0{return Err(MISSING)}
        Ok(Json(json!({"read":req.through})))
    }).await
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    id: Option<i64>,
    title: Option<String>,
    members: Vec<String>,
}

fn creator(db: &Connection, id: i64, name: &str) -> Result<()> {
    Ok(db.query_row(
        "SELECT 1 FROM spaces WHERE id=? AND creator=? AND kind='project'",
        params![id, name],
        |_| Ok(()),
    )?)
}

pub async fn project(State(app): State<App>, h: HeaderMap, Json(req): Json<Project>) -> Data {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            if matches!(me.role.as_str(),"restricted"|"dropzone") {return Err(MISSING);}
            if let Some(id) = req.id {
                creator(db, id, &me.name)?
            }
            let result = once(db, &me.name, key(&h)?, ("project", &req), || {
                let id = if let Some(id) = req.id {
                    if req.title.is_some() {
                        return Err(BAD);
                    }
                    let existing = rows(
                        db,
                        "SELECT member FROM participants WHERE space=?",
                        [id],
                        |r| r.get::<_, String>(0),
                    )?;
                    for name in existing {
                        if name != me.name && !req.members.contains(&name) {
                            db.execute(
                                "DELETE FROM participants WHERE space=? AND member=?",
                                params![id, name],
                            )?;
                        }
                    }
                    id
                } else {
                    let title = req.title.as_deref().ok_or(BAD)?.trim();
                    if title.is_empty() || title.len() > 100 || title.chars().any(char::is_control)
                    {
                        return Err(BAD);
                    }
                    db.execute(
                        "INSERT INTO spaces(kind,title,creator) VALUES('project',?,?)",
                        [title, &me.name],
                    )?;
                    db.last_insert_rowid()
                };
                for member in req.members.iter().chain([&me.name]) {
                    db.query_row(
                        "SELECT 1 FROM members WHERE name=? AND enabled=1 AND role IN ('owner','chief','agent')",
                        [member],
                        |_| Ok(()),
                    )?;
                    db.execute(
                        "INSERT OR IGNORE INTO participants(space,member) VALUES(?,?)",
                        params![id, member],
                    )?;
                }
                audit(db, &me.name, "project", id)?;
                Ok(json!({"space":id}))
            })?;
            Ok(Json(result))
        })
        .await
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    display_name: String,
    note: String,
    icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    city: Option<String>,
}

pub async fn profile(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(p): Json<Profile>,
) -> Data {
    let result = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            if !me.owner {
                return Err(MISSING);
            }
            if p.display_name.chars().count() > 64
                || p.city.as_ref().is_some_and(|v| v.len()>32 || !v.bytes().all(|c| c.is_ascii_lowercase() || c==b'-'))
                || p.note.chars().count() > 200
                || p.display_name
                    .chars()
                    .chain(p.note.chars())
                    .any(char::is_control)
                || !matches!(
                    p.icon.as_str(),
                    "auto" | "server" | "laptop" | "phone" | "globe"
                )
            {
                return Err(BAD);
            }
            let v = once(db, &me.name, key(&h)?, ("device_profile", id, &p), || {
                if db.execute(
                    "UPDATE devices SET display_name=?,note=?,icon=?,city=coalesce(?,city) WHERE id=? AND active=1",
                    params![p.display_name.trim(), p.note.trim(), p.icon, p.city, id],
                )? != 1
                {
                    return Err(MISSING);
                }
                audit(db, &me.name, "device_profile", id)?;
                Ok(json!({"id":id}))
            })?;
            Ok(Json(v))
        })
        .await?;
    // Everyone looking at the board sees the new name without reloading.
    let _ = app.events.send(super::live::Change::Device(id));
    Ok(result)
}
