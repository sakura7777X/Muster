//! Who may reach which machine, and the approvals that widen it for a while.
//! The server only routes: the controlled machine checks its own switches and
//! its own record of approvals before it runs anything.
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use muster::{GrantTerms, policy::covers, session_input, verify};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    App,
    auth::actor,
    db::*,
    feed::key,
    live::Change,
    remote::{HOST, Kill},
};

pub const APPROVAL: Error = Error(StatusCode::FORBIDDEN, "approval_required");

#[derive(Clone, Copy, Default, Serialize)]
pub struct Rights {
    /// Resource history and the read-only process list.
    pub view: bool,
    /// The machine's shared folder.
    pub files: bool,
    /// Commands, terminals and SSH without asking first.
    pub control: bool,
    /// May ask the machine's owner for temporary access.
    pub request: bool,
}

impl Rights {
    pub fn direct(self, scope: &str) -> bool {
        match scope {
            "view" => self.view,
            "files" => self.files,
            _ => self.control,
        }
    }
}

/// `MISSING` when the device is not an enrolled computer on the caller's roster.
pub fn rights(db: &Connection, who: &str, device: i64) -> Result<Rights> {
    let (mine, owner, role, manager): (String, String, String, Option<String>) = db.query_row(
        "SELECT me.role,t.name,t.role,t.manager FROM devices d JOIN members t ON t.name=d.member
         JOIN roster r ON r.member=d.member AND r.viewer=?1 JOIN members me ON me.name=?1
         WHERE d.id=?2 AND d.active=1 AND d.kind='cli' AND me.enabled=1",
        params![who, device],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let same = owner == who;
    let peer = |role: &str| matches!(role, "owner" | "chief" | "agent");
    let manages = mine == "agent" && role == "restricted" && manager.as_deref() == Some(who);
    // The workspace owner reaches every machine that is not a person's own; whether an
    // unattended machine honours that is still its local `managed` setting.
    let control = same
        || manages
        || (mine == "owner" && role != "owner")
        || (mine == "chief" && matches!(role.as_str(), "chief" | "agent" | "dropzone"));
    Ok(Rights {
        view: control || mine == "owner",
        files: control || (peer(&mine) && (peer(&role) || role == "dropzone")),
        control,
        request: !same && peer(&mine) && peer(&role),
    })
}

/// An enrolled, active computer (not a browser).
pub fn enrolled(db: &Connection, device: i64) -> Result<()> {
    Ok(db.query_row(
        "SELECT 1 FROM devices d JOIN members m ON m.name=d.member
         WHERE d.id=? AND d.active=1 AND d.kind='cli' AND m.enabled=1",
        [device],
        |_| Ok(()),
    )?)
}

pub struct Basis {
    pub grant: Option<i64>,
    pub until: Option<i64>,
}

/// An approved, unexpired grant of this member that covers `scope` on `device`.
/// Anything beyond looking is tied to the one requesting computer that signs sessions.
pub fn usable_grant(
    db: &Connection,
    who: &str,
    from: i64,
    device: i64,
    scope: &str,
) -> Result<Option<(i64, i64)>> {
    Ok(rows(
        db,
        "SELECT id,expires,scope,requester_device FROM access_grants WHERE requester=? AND device=?
         AND status='approved' AND expires>unixepoch() ORDER BY expires DESC",
        params![who, device],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        },
    )?
    .into_iter()
    .find(|g| covers(&g.2, scope) && (scope == "view" || g.3 == from))
    .map(|g| (g.0, g.1)))
}

pub struct Ask<'a> {
    pub session: &'a str,
    pub device: i64,
    pub kind: &'a str,
    pub scope: &'a str,
    pub args: &'a Value,
    pub grant: Option<i64>,
    pub signature: Option<&'a str>,
}

pub fn authorize(db: &Connection, site: &str, who: &str, from: i64, ask: &Ask) -> Result<Basis> {
    let rights = rights(db, who, ask.device)?;
    let Some(id) = ask.grant else {
        if rights.direct(ask.scope) {
            return Ok(Basis {
                grant: None,
                until: None,
            });
        }
        // Looking needs no signature, so an approved grant can be picked up implicitly.
        return match usable_grant(db, who, from, ask.device, "view")? {
            Some((id, until)) if ask.scope == "view" => Ok(Basis {
                grant: Some(id),
                until: Some(until),
            }),
            _ => Err(APPROVAL),
        };
    };
    let (scope, until, bound, key): (String, i64, i64, String) = db
        .query_row(
            "SELECT scope,expires,requester_device,requester_key FROM access_grants
             WHERE id=? AND requester=? AND device=? AND status='approved' AND expires>unixepoch()",
            params![id, who, ask.device],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(APPROVAL)?;
    if !covers(&scope, ask.scope) {
        return Err(APPROVAL);
    }
    if ask.scope != "view"
        && (bound != from
            || !ask.signature.is_some_and(|s| {
                let input = session_input(site, ask.session, id, ask.device, ask.kind, ask.args);
                verify(&key, &input, s)
            }))
    {
        return Err(APPROVAL);
    }
    Ok(Basis {
        grant: Some(id),
        until: Some(until),
    })
}

/// Re-evaluated while a session is open, so revocations do not wait for it to end.
pub fn still_allowed(
    db: &Connection,
    who: &str,
    from: i64,
    device: i64,
    scope: &str,
    grant: Option<i64>,
) -> Result<bool> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM devices d JOIN members m ON m.name=d.member
         WHERE d.id=? AND d.active=1 AND d.member=? AND m.enabled=1)",
        params![from, who],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(false);
    }
    let Ok(rights) = rights(db, who, device) else {
        return Ok(false);
    };
    Ok(match grant {
        None => rights.direct(scope),
        Some(id) => db.query_row(
            "SELECT EXISTS(SELECT 1 FROM access_grants WHERE id=? AND status='approved'
             AND expires>unixepoch())",
            [id],
            |r| r.get(0),
        )?,
    })
}

#[derive(Deserialize)]
pub struct Route {
    device: i64,
    kind: String,
}
/// Tells a client how it would be let in, before it signs and opens a session.
pub async fn route(State(app): State<App>, h: HeaderMap, Query(q): Query<Route>) -> Data {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            let scope = muster::policy::scope_of(&q.kind).ok_or(BAD)?;
            if let Some((id, until)) = usable_grant(db, &me.name, me.device, q.device, scope)? {
                return Ok(Json(json!({"basis":"grant","grant":id,"until":until})));
            }
            if rights(db, &me.name, q.device)?.direct(scope) {
                return Ok(Json(json!({"basis":"direct"})));
            }
            Err(APPROVAL)
        })
        .await
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    device: i64,
    scope: String,
    reason: String,
    minutes: u32,
    /// Which of the requester's own computers will use the access.
    #[serde(default)]
    from: Option<i64>,
}

pub async fn request(State(app): State<App>, h: HeaderMap, Json(q): Json<Request>) -> Data {
    if q.reason.trim().is_empty()
        || q.reason.len() > 500
        || !(1..=1440).contains(&q.minutes)
        || !matches!(q.scope.as_str(), "view" | "files" | "exec" | "ssh" | "full")
    {
        return Err(BAD);
    }
    let device = q.device;
    let result = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            if !rights(db, &me.name, q.device)?.request {
                return Err(MISSING);
            }
            // Never disclose a requester to a target whose own roster excludes it.
            db.query_row(
                "SELECT 1 FROM devices d JOIN roster r ON d.member=r.viewer WHERE d.id=? AND r.member=?",
                params![q.device, me.name],
                |_| Ok(()),
            )?;
            let from = q.from.unwrap_or(me.device);
            let credential: Option<String> = db
                .query_row(
                    "SELECT credential FROM devices WHERE id=? AND member=? AND active=1 AND kind='cli'",
                    params![from, me.name],
                    |r| r.get(0),
                )
                .optional()?;
            // Commands and tunnels are signed per session by one enrolled computer.
            let key = match (credential, q.scope.as_str()) {
                (Some(key), _) => key,
                (None, "view") if q.from.is_none() => String::new(),
                _ => return Err(Error(StatusCode::BAD_REQUEST, "choose_computer")),
            };
            let value = once(db, &me.name, key_of(&h)?, ("access", &q), || {
                if db.query_row(
                    "SELECT count(*) FROM access_grants WHERE requester=? AND status='pending'
                     AND expires>unixepoch()",
                    [&me.name],
                    |r| r.get::<_, i64>(0),
                )? >= 12
                {
                    return Err(BUSY);
                }
                db.execute(
                    "INSERT INTO access_grants(requester,requester_device,requester_key,device,scope,
                     reason,seconds,expires) VALUES(?,?,?,?,?,?,?,unixepoch()+86400)",
                    params![
                        me.name,
                        from,
                        key,
                        q.device,
                        q.scope,
                        q.reason.trim(),
                        q.minutes * 60
                    ],
                )?;
                let id = db.last_insert_rowid();
                audit(
                    db,
                    &me.name,
                    "request_access",
                    format!("{id}:{}:{}", q.device, q.scope),
                )?;
                Ok(json!({"id":id,"status":"pending"}))
            })?;
            Ok(Json(value))
        })
        .await?;
    let _ = app.events.send(Change::Device(device));
    Ok(result)
}
fn key_of(h: &HeaderMap) -> Result<&str> {
    key(h)
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Decision {
    expires: Option<u64>,
    signature: Option<String>,
}

struct Pending {
    terms: GrantTerms,
    seconds: i64,
    status: String,
    owner: String,
    credential: String,
}

pub async fn decide(
    State(app): State<App>,
    h: HeaderMap,
    Path((id, op)): Path<(i64, String)>,
    body: Option<Json<Decision>>,
) -> Data {
    settle(app, Some(h), id, op, body.unwrap_or_default().0).await
}

/// `who` is a member's request, or `None` when the decision is made on the server itself.
pub async fn settle(app: App, who: Option<HeaderMap>, id: i64, op: String, body: Decision) -> Data {
    let site = app.site.clone();
    // Unattended machines in `managed` mode take the workspace's word, so their requests
    // can be decided from any session of someone who already administers them.
    let unattended = app.hub().unattended();
    let (device, status) = app
        .db
        .run(move |db| {
            let (name, owner, host) = match &who {
                Some(h) => {
                    let me = actor(db, h)?;
                    (me.name, me.owner, false)
                }
                None => (HOST.to_owned(), true, true),
            };
            let mut g = db.query_row(
                "SELECT g.requester,g.requester_device,g.requester_key,g.device,g.scope,g.seconds,
                 g.status,d.member,d.credential FROM access_grants g JOIN devices d ON d.id=g.device
                 WHERE g.id=? AND g.expires>unixepoch() AND d.active=1",
                [id],
                |r| {
                    Ok(Pending {
                        terms: GrantTerms {
                            id,
                            requester: r.get(0)?,
                            requester_device: r.get(1)?,
                            key: r.get(2)?,
                            target: r.get(3)?,
                            scope: r.get(4)?,
                            expires: 0,
                        },
                        seconds: r.get(5)?,
                        status: r.get(6)?,
                        owner: r.get(7)?,
                        credential: r.get(8)?,
                    })
                },
            )?;
            let target = g.owner == name;
            let device = g.terms.target;
            let steward = host || target || rights(db, &name, device).is_ok_and(|r| r.control);
            let status = match (op.as_str(), g.status.as_str()) {
                ("approve", "pending") if steward => {
                    let at: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
                    let expires = match (body.signature, body.expires) {
                        // Looking at load and processes may be approved from any of the
                        // owner's sessions. The machine still decides whether it reports.
                        (None, None) if g.terms.scope == "view" && target => at + g.seconds,
                        (None, None) if unattended.contains(&device) => at + g.seconds,
                        (Some(signature), Some(expires))
                            if target
                                && (at as u64..=(at + g.seconds + 300) as u64)
                                    .contains(&expires) =>
                        {
                            g.terms.expires = expires;
                            if !verify(&g.credential, &g.terms.input(&site), &signature) {
                                return Err(Error(StatusCode::FORBIDDEN, "approve_on_device"));
                            }
                            db.execute(
                                "UPDATE access_grants SET signature=? WHERE id=?",
                                params![signature, id],
                            )?;
                            expires as i64
                        }
                        _ => return Err(Error(StatusCode::FORBIDDEN, "approve_on_device")),
                    };
                    db.execute(
                        "UPDATE access_grants SET expires=? WHERE id=?",
                        params![expires, id],
                    )?;
                    "approved"
                }
                ("deny", "pending") if steward => "denied",
                ("revoke", "pending" | "approved")
                    if steward || g.terms.requester == name || owner =>
                {
                    "revoked"
                }
                _ => return Err(MISSING),
            };
            db.execute(
                "UPDATE access_grants SET status=?,decided=unixepoch() WHERE id=?",
                params![status, id],
            )?;
            audit(db, &name, &format!("access_{status}"), id)?;
            Ok((device, status))
        })
        .await?;
    if status != "approved" {
        let _ = app.kills.send(Kill::Grant(id));
        app.tell(device, json!({"t":"revoke","grant":id}));
    }
    let _ = app.events.send(Change::Device(device));
    Ok(Json(json!({"id":id,"status":status})))
}

/// Withdraw every approval that targets `device`. The caller drops its sessions.
pub fn sever(db: &Connection, actor: &str, device: i64) -> Result<()> {
    db.execute(
        "UPDATE access_grants SET status='revoked',decided=unixepoch()
         WHERE device=? AND status IN ('pending','approved')",
        [device],
    )?;
    audit(db, actor, "access_cutoff", device)?;
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Cutoff {
    device: Option<i64>,
}
/// The owner of a machine closes it from anywhere. The machine's own switch is
/// separate and stronger: it works even when this server cannot be trusted.
pub async fn cutoff(State(app): State<App>, h: HeaderMap, body: Option<Json<Cutoff>>) -> Data {
    let Json(q) = body.unwrap_or_default();
    let devices = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            let devices = rows(
                db,
                "SELECT id FROM devices WHERE member=?1 AND active=1 AND kind='cli'
                 AND (?2 IS NULL OR id=?2)",
                params![me.name, q.device],
                |r| r.get::<_, i64>(0),
            )?;
            if devices.is_empty() {
                return Err(MISSING);
            }
            for id in &devices {
                sever(db, &me.name, *id)?;
            }
            Ok(devices)
        })
        .await?;
    for id in &devices {
        app.drop_sessions(*id);
    }
    Ok(Json(json!({"devices":devices})))
}

/// Device 0 is the server itself.
pub fn label(db: &Connection, id: i64, host: &str) -> rusqlite::Result<String> {
    if id == 0 {
        return Ok(host.to_owned());
    }
    db.query_row(
        "SELECT coalesce(nullif(display_name,''),label) FROM devices WHERE id=?",
        [id],
        |r| r.get(0),
    )
}

/// What `name` may see; `all` for the owner and for the server itself.
pub fn overview(db: &Connection, name: &str, all: bool, host: &str) -> Result<Value> {
    let grants = rows(
        db,
        "SELECT g.id,g.requester,g.requester_device,g.requester_key,g.device,d.member,g.scope,g.reason,
         g.seconds,g.status,g.created,g.expires,g.decided FROM access_grants g JOIN devices d ON d.id=g.device
         WHERE (g.requester=?1 OR d.member=?1 OR ?2) AND d.active=1
         AND (g.status IN ('pending','approved') AND g.expires>unixepoch() OR g.created>unixepoch()-7*86400)
         ORDER BY g.id DESC LIMIT 120",
        params![name, all],
        |r| {
            let (from, device): (i64, i64) = (r.get(2)?, r.get(4)?);
            let target: String = r.get(5)?;
            Ok(json!({"id":r.get::<_,i64>(0)?,"requester":r.get::<_,String>(1)?,"from":from,
                "from_label":label(db,from,host)?,"key":r.get::<_,String>(3)?,"device":device,
                "device_label":label(db,device,host)?,"incoming":target==name,"target":target,
                "steward":name==HOST||target==name||rights(db,name,device).is_ok_and(|r|r.control),
                "scope":r.get::<_,String>(6)?,"reason":r.get::<_,String>(7)?,"seconds":r.get::<_,i64>(8)?,
                "status":r.get::<_,String>(9)?,"created":r.get::<_,i64>(10)?,"expires":r.get::<_,i64>(11)?,
                "decided":r.get::<_,Option<i64>>(12)?}))
        },
    )?;
    let sessions = rows(
        db,
        "SELECT s.id,s.requester,s.requester_device,s.device,d.member,s.kind,s.basis,s.grant_id,s.summary,
         s.started,s.ended,s.outcome FROM remote_sessions s JOIN devices d ON d.id=s.device
         WHERE s.requester=?1 OR d.member=?1 OR ?2 ORDER BY s.started DESC,s.rowid DESC LIMIT 80",
        params![name, all],
        |r| {
            let (from, device): (i64, i64) = (r.get(2)?, r.get(3)?);
            let target: String = r.get(4)?;
            Ok(json!({"id":r.get::<_,String>(0)?,"requester":r.get::<_,String>(1)?,
                "from_label":label(db,from,host)?,"device":device,"device_label":label(db,device,host)?,
                "incoming":target==name,"target":target,"kind":r.get::<_,String>(5)?,
                "basis":r.get::<_,String>(6)?,"grant":r.get::<_,Option<i64>>(7)?,
                "summary":r.get::<_,String>(8)?,"started":r.get::<_,i64>(9)?,
                "ended":r.get::<_,Option<i64>>(10)?,"outcome":r.get::<_,String>(11)?}))
        },
    )?;
    let at: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    Ok(json!({"at":at,"grants":grants,"sessions":sessions}))
}

pub async fn list(State(app): State<App>, h: HeaderMap) -> Data {
    let host = app.host_name();
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            Ok(Json(overview(db, &me.name, me.owner, &host)?))
        })
        .await
}
