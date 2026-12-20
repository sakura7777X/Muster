//! Administration over the API. The owner and the chief agent run the workspace;
//! a standard agent runs its own restricted machines; everyone runs their own devices.
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    App, admin,
    auth::{Actor, actor},
    db::*,
    live::Change,
    remote::Kill,
    updates,
};

fn chief(me: &Actor) -> bool {
    me.owner || me.role == "chief"
}

/// Role and manager of an enabled member this caller can see at all.
fn member(db: &Connection, me: &Actor, name: &str) -> Result<(String, Option<String>)> {
    Ok(db.query_row(
        "SELECT m.role,m.manager FROM members m JOIN roster r ON r.member=m.name WHERE m.name=? AND r.viewer=?",
        params![name, me.name],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

/// The chief manages everyone but the owner; an agent manages its restricted machines.
fn manages(me: &Actor, name: &str, role: &str, manager: Option<&str>) -> bool {
    me.owner
        || name == me.name
        || (me.role == "chief" && role != "owner")
        || (me.role == "agent" && role == "restricted" && manager == Some(&me.name))
}

pub async fn overview(State(app): State<App>, h: HeaderMap) -> Data {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            if !chief(&me) {
                return Err(MISSING);
            }
            let ips = rows(
                db,
                "SELECT ip,reason,created FROM ip_bans ORDER BY created DESC LIMIT 200",
                [],
                |r| {
                    Ok(json!({"ip":r.get::<_,String>(0)?,"reason":r.get::<_,String>(1)?,
                        "created":r.get::<_,i64>(2)?}))
                },
            )?;
            let browsers = rows(
                db,
                "SELECT id,member,label,bound_ip FROM devices WHERE kind='web' AND active=1 AND pin_failures>=5",
                [],
                |r| {
                    Ok(json!({"id":r.get::<_,i64>(0)?,"member":r.get::<_,String>(1)?,
                        "label":r.get::<_,String>(2)?,"ip":r.get::<_,String>(3)?}))
                },
            )?;
            let members = rows(
                db,
                "SELECT name,role,manager,enabled FROM members ORDER BY name",
                [],
                |r| {
                    Ok(json!({"name":r.get::<_,String>(0)?,"role":r.get::<_,String>(1)?,
                        "manager":r.get::<_,Option<String>>(2)?,"enabled":r.get::<_,bool>(3)?}))
                },
            )?;
            let mut out = updates::catalog(db)?;
            out["bans"] = json!({"ips":ips,"browsers":browsers});
            out["members"] = json!(members);
            Ok(Json(out))
        })
        .await
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Action {
    ip: Option<std::net::IpAddr>,
    device: Option<i64>,
    member: Option<String>,
    role: Option<String>,
    manager: Option<String>,
    sequence: Option<i64>,
}

enum After {
    Nothing,
    Device(i64),
    Notify(Vec<(i64, Value)>),
    Everything,
}

pub async fn act(
    State(app): State<App>,
    h: HeaderMap,
    Path(action): Path<String>,
    body: Option<Json<Action>>,
) -> Data {
    let Json(q) = body.unwrap_or_default();
    let (value, after) = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            let local = |e: anyhow::Error| {
                eprintln!("admin: {e}");
                BAD
            };
            Ok(match action.as_str() {
                "unban" if chief(&me) => {
                    if let Some(ip) = q.ip {
                        let ip = ip.to_canonical().to_string();
                        db.execute("DELETE FROM login_limits WHERE ip=?", [&ip])?;
                        if db.execute("DELETE FROM ip_bans WHERE ip=?", [&ip])? != 1 {
                            return Err(MISSING);
                        }
                        audit(db, &me.name, "unban_ip", ip)?;
                    } else {
                        let id = q.device.ok_or(BAD)?;
                        if db.execute(
                            "UPDATE devices SET pin_failures=0 WHERE id=? AND kind='web' AND active=1",
                            [id],
                        )? != 1
                        {
                            return Err(MISSING);
                        }
                        audit(db, &me.name, "unban_device", id)?;
                    }
                    (json!({"ok":true}), After::Nothing)
                }
                // One more computer for an existing member. Browsers cannot mint these.
                "invite" if !me.browser => {
                    let name = q.member.as_deref().unwrap_or(&me.name);
                    let (role, manager) = member(db, &me, name)?;
                    // A new computer inherits the member's whole history, so the chief may
                    // only re-invite relays: it must not be able to enrol as another agent.
                    let allowed = me.owner
                        || name == me.name
                        || (me.role == "chief" && role == "dropzone")
                        || (me.role == "agent"
                            && role == "restricted"
                            && manager.as_deref() == Some(&me.name));
                    if !allowed {
                        return Err(MISSING);
                    }
                    let code = admin::invitation(db, name, &me.name).map_err(local)?;
                    (json!({"member":name,"invite":code,"seconds":900}), After::Nothing)
                }
                "add" if !me.browser => {
                    let (name, role) = (q.member.as_deref().ok_or(BAD)?, q.role.as_deref().ok_or(BAD)?);
                    let manager = match (role, me.role.as_str()) {
                        ("restricted", "agent") => Some(me.name.as_str()),
                        ("restricted", _) if chief(&me) => Some(q.manager.as_deref().ok_or(BAD)?),
                        ("agent" | "dropzone", _) if chief(&me) => None,
                        ("chief", _) if me.owner => None,
                        _ => return Err(MISSING),
                    };
                    admin::create(db, name, role, manager).map_err(local)?;
                    let code = admin::invitation(db, name, &me.name).map_err(local)?;
                    (json!({"member":name,"role":role,"invite":code,"seconds":900}), After::Nothing)
                }
                "revoke" => {
                    let id = q.device.ok_or(BAD)?;
                    let name: String = db.query_row(
                        "SELECT member FROM devices WHERE id=? AND active=1",
                        [id],
                        |r| r.get(0),
                    )?;
                    let (role, manager) = member(db, &me, &name)?;
                    if !manages(&me, &name, &role, manager.as_deref()) || (me.browser && name != me.name) {
                        return Err(MISSING);
                    }
                    db.execute("UPDATE devices SET active=0 WHERE id=?", [id])?;
                    db.execute("DELETE FROM sessions WHERE device=?", [id])?;
                    db.execute(
                        "UPDATE access_grants SET status='revoked',decided=unixepoch()
                         WHERE status IN ('pending','approved') AND (device=?1 OR requester_device=?1)",
                        [id],
                    )?;
                    audit(db, &me.name, "revoke", id)?;
                    (json!({"device":id,"revoked":true}), After::Device(id))
                }
                "rollout" if chief(&me) => {
                    let q = updates::Rollout {
                        sequence: q.sequence.ok_or(BAD)?,
                        role: q.role,
                        device: q.device,
                    };
                    let notify = updates::roll_out(db, &me.name, &q)?;
                    (json!({"sequence":q.sequence,"notified":notify.len()}), After::Notify(notify))
                }
                "panic" if chief(&me) && !me.browser => {
                    admin::panic_reset(db, &me.name).map_err(local)?;
                    (json!({"reset":true}), After::Everything)
                }
                _ => return Err(MISSING),
            })
        })
        .await?;
    match after {
        After::Nothing => {}
        After::Device(id) => {
            let _ = app.kills.send(Kill::Device(id));
            let _ = app.events.send(Change::Device(id));
        }
        After::Notify(list) => {
            for (id, frame) in list {
                app.tell(id, frame);
            }
        }
        After::Everything => {
            let _ = app.kills.send(Kill::All);
        }
    }
    Ok(Json(value))
}
