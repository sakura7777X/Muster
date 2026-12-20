//! Outbound links from each machine's background service, and the sessions the
//! server relays to them. Nothing here reaches into a machine: a machine opens
//! every socket itself and may refuse any request.
use std::{collections::HashMap, sync::MutexGuard, time::Duration};

use axum::{
    Json,
    extract::{
        Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use muster::{policy::scope_of, telemetry::Metrics};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
use uuid::Uuid;

use super::{
    App,
    access::{self, APPROVAL, Ask},
    auth::actor,
    db::*,
    live::Change,
    updates,
};

#[derive(Clone)]
pub enum Kill {
    Grant(i64),
    Device(i64),
    All,
}

struct Link {
    tx: mpsc::Sender<String>,
    epoch: u64,
    state: Value,
}
type Arrival = std::result::Result<WebSocket, String>;

#[derive(Default)]
pub struct Hub {
    links: HashMap<i64, Link>,
    waiting: HashMap<String, (i64, oneshot::Sender<Arrival>)>,
    epoch: u64,
}
impl Hub {
    /// What the machine last said about itself, or `None` when its service is not connected.
    pub fn state(&self, device: i64) -> Option<&Value> {
        self.links.get(&device).map(|l| &l.state)
    }
    pub fn states(&self) -> Vec<(i64, Value)> {
        self.links
            .iter()
            .map(|(id, l)| (*id, l.state.clone()))
            .collect()
    }
    /// Connected machines that report the unattended `managed` mode.
    pub fn unattended(&self) -> Vec<i64> {
        self.links
            .iter()
            .filter(|(_, l)| l.state["policy"]["remote"] == "managed")
            .map(|(id, _)| *id)
            .collect()
    }
}

impl App {
    pub fn hub(&self) -> MutexGuard<'_, Hub> {
        self.hub.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Best effort: an unreachable machine re-reads its instructions when it reconnects.
    pub fn tell(&self, device: i64, frame: Value) -> bool {
        self.hub()
            .links
            .get(&device)
            .is_some_and(|l| l.tx.try_send(frame.to_string()).is_ok())
    }
    /// How the server appears where a member's computer would be named.
    pub fn host_name(&self) -> String {
        match self.host_label.as_str() {
            "" => "Server".into(),
            label => label.into(),
        }
    }
    pub fn drop_sessions(&self, device: i64) {
        let _ = self.kills.send(Kill::Device(device));
        self.tell(device, json!({"t":"revoke","all":true}));
        let _ = self.events.send(Change::Device(device));
    }
    fn touch(&self, device: i64) {
        if let Ok(mut map) = self.probes.lock() {
            map.entry(device).or_default().pong = super::live::now();
        }
    }
}

pub type Who = (String, i64, String);
/// The name sessions opened from the server itself are recorded under. Member names
/// cannot contain `@`.
pub const HOST: &str = "@server";
pub fn host() -> Who {
    (HOST.into(), 0, "host".into())
}
async fn computer(app: &App, h: HeaderMap) -> Result<Who> {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            if me.browser || me.desktop {
                return Err(MISSING);
            }
            Ok((me.name, me.device, me.role))
        })
        .await
}

pub async fn link(
    State(app): State<App>,
    h: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    let (_, device, _) = computer(&app, h.clone()).await?;
    app.seen_from(device, &h);
    let slot = app.sockets.clone().try_acquire_owned().map_err(|_| BUSY)?;
    Ok(upgrade
        .max_frame_size(65536)
        .max_message_size(65536)
        .on_upgrade(move |ws| async move {
            let _slot = slot;
            serve(&app, device, ws).await;
            let _ = app.events.send(Change::Device(device));
        })
        .into_response())
}

async fn serve(app: &App, device: i64, mut ws: WebSocket) {
    let (tx, mut rx) = mpsc::channel(64);
    let epoch = {
        let mut hub = app.hub();
        hub.epoch += 1;
        let epoch = hub.epoch;
        // A reconnect replaces the old link, whose loop ends when its sender is dropped.
        hub.links.insert(
            device,
            Link {
                tx,
                epoch,
                state: Value::Null,
            },
        );
        epoch
    };
    app.touch(device);
    let _ = app.events.send(Change::Device(device));
    let mut tick = tokio::time::interval(Duration::from_secs(20));
    loop {
        let out = tokio::select! {
            _ = tick.tick() => {
                let active = app.db.run(move |db| Ok(db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM devices d JOIN members m ON m.name=d.member
                     WHERE d.id=? AND d.active=1 AND m.enabled=1)", [device], |r| r.get::<_, bool>(0))?)).await;
                if !matches!(active, Ok(true)) { break }
                Message::Ping(Default::default())
            }
            text = rx.recv() => match text { Some(text) => Message::Text(text.into()), None => break },
            frame = ws.recv() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        app.touch(device);
                        if inbound(app, device, &text).await.is_err() { break }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => app.touch(device),
                    _ => break,
                }
                continue
            }
        };
        if !matches!(
            timeout(Duration::from_secs(5), ws.send(out)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
    let mut hub = app.hub();
    if hub.links.get(&device).is_some_and(|l| l.epoch == epoch) {
        hub.links.remove(&device);
        hub.waiting.retain(|_, (target, _)| *target != device);
    }
}

fn short(v: &Value, limit: usize) -> String {
    v.as_str()
        .filter(|s| s.len() <= limit && s.chars().all(|c| c.is_ascii_graphic()))
        .unwrap_or_default()
        .to_owned()
}

async fn inbound(app: &App, device: i64, text: &str) -> Result<()> {
    let v: Value = serde_json::from_str(text)?;
    match v["t"].as_str() {
        Some("state") => {
            let (version, platform) = (short(&v["version"], 40), short(&v["platform"], 40));
            let p = &v["policy"];
            let state = json!({
                "policy":{"metrics":p["metrics"]==true,"files":p["files"]==true,
                    "remote":p["remote"].as_str().filter(|s|matches!(*s,"approve"|"managed")).unwrap_or("off")},
                "managed":v["managed"]==true,"sessions":v["sessions"].as_u64().unwrap_or(0).min(999),
            });
            if let Some(link) = app.hub().links.get_mut(&device) {
                link.state = state;
            }
            let offer = app
                .db
                .run(move |db| {
                    if !version.is_empty() {
                        db.execute(
                            "UPDATE devices SET version=?,platform=? WHERE id=?",
                            params![version, platform, device],
                        )?;
                    }
                    updates::offer(db, device, "cli", &platform, &version)
                })
                .await?;
            if let Some(offer) = offer {
                app.tell(device, offer);
            }
            let _ = app.events.send(Change::Device(device));
        }
        Some("metrics") => {
            let m: Metrics = serde_json::from_value(v["sample"].clone())?;
            if !m.cpu.is_finite() || !(0.0..=100.0).contains(&m.cpu) || m.mem_used > m.mem_total {
                return Err(BAD);
            }
            let at = super::live::now();
            let mut map = app.probes.lock().map_err(|_| INTERNAL)?;
            let p = map.entry(device).or_default();
            if p.newest().is_none_or(|last| last + 5 <= at) {
                p.record(at, m);
            }
        }
        Some("reject") => {
            let mut hub = app.hub();
            let session = v["session"].as_str().unwrap_or_default();
            if hub.waiting.get(session).is_some_and(|w| w.0 == device)
                && let Some((_, tx)) = hub.waiting.remove(session)
            {
                let reason = short(&v["reason"], 40);
                let _ = tx.send(Err(if reason.is_empty() {
                    "refused".into()
                } else {
                    reason
                }));
            }
        }
        // The machine's own switch was thrown; mirror it for everyone watching.
        Some("cutoff") => {
            app.db
                .run(move |db| access::sever(db, "device", device))
                .await?;
            let _ = app.kills.send(Kill::Device(device));
            let _ = app.events.send(Change::Device(device));
        }
        _ => {}
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub session: String,
    device: i64,
    kind: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    grant: Option<i64>,
    #[serde(default)]
    signature: Option<String>,
}

pub struct Session {
    id: String,
    who: String,
    from: i64,
    device: i64,
    scope: &'static str,
    grant: Option<i64>,
    pub until: Option<i64>,
    host: bool,
}

fn reason(e: Error) -> String {
    match e {
        e if e.1 == APPROVAL.1 => "approval_required",
        e if e.0 == StatusCode::NOT_FOUND => "not_found",
        e if e.0 == StatusCode::CONFLICT || e.0 == StatusCode::BAD_REQUEST => "invalid_request",
        _ => "unavailable",
    }
    .into()
}

pub async fn begin(
    app: &App,
    who: &Who,
    req: Open,
) -> std::result::Result<(Session, WebSocket), String> {
    let scope = scope_of(&req.kind).ok_or("unsupported")?;
    if Uuid::parse_str(&req.session).is_err() || req.args.to_string().len() > 16384 {
        return Err("invalid_request".into());
    }
    let summary: String = ["command", "path"]
        .iter()
        .find_map(|k| req.args[k].as_str())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    let (name, from, role) = who.clone();
    let (site, id, kind, args, device) = (
        app.site.clone(),
        req.session.clone(),
        req.kind.clone(),
        req.args.clone(),
        req.device,
    );
    let (grant, signature) = (req.grant, req.signature.clone());
    let host = role == "host";
    let host_label = app.host_name();
    let (basis, label) = app
        .db
        .run(move |db| {
            let ask = Ask {
                session: &id,
                device,
                kind: &kind,
                scope,
                args: &args,
                grant,
                signature: signature.as_deref(),
            };
            // The server itself is not a member: it reaches every enrolled computer, and
            // each computer's own switches still decide whether it answers.
            let basis = if host {
                access::enrolled(db, device)?;
                access::Basis {
                    grant: None,
                    until: None,
                }
            } else {
                access::authorize(db, &site, &name, from, &ask)?
            };
            db.execute(
                "INSERT INTO remote_sessions(id,requester,requester_device,device,kind,basis,grant_id,summary)
                 VALUES(?,?,?,?,?,?,?,?)",
                params![id, name, from, device, kind, if basis.grant.is_some() { "grant" } else { "direct" },
                    basis.grant, summary],
            )?;
            audit(db, &name, &format!("remote_{kind}"), device)?;
            let label = access::label(db, from, &host_label)?;
            Ok((basis, label))
        })
        .await
        .map_err(reason)?;
    let session = Session {
        id: req.session,
        who: who.0.clone(),
        from,
        device,
        scope,
        grant: basis.grant,
        until: basis.until,
        host,
    };
    let (tx, rx) = oneshot::channel();
    let frame = json!({"t":"open","session":session.id,"kind":req.kind,"args":req.args,
        "from":{"member":session.who,"device":from,"label":label,"role":role},
        "grant":basis.grant,"signature":req.signature});
    let sent = {
        let mut hub = app.hub();
        let sent = hub
            .links
            .get(&device)
            .is_some_and(|l| l.tx.try_send(frame.to_string()).is_ok());
        if sent {
            hub.waiting.insert(session.id.clone(), (device, tx));
        }
        sent
    };
    let arrival = if sent {
        match timeout(Duration::from_secs(20), rx).await {
            Ok(Ok(arrival)) => arrival,
            _ => Err("no_answer".into()),
        }
    } else {
        Err("offline".into())
    };
    match arrival {
        Ok(ws) => Ok((session, ws)),
        Err(why) => {
            app.hub().waiting.remove(&session.id);
            finish(app, &session, &why).await;
            Err(why)
        }
    }
}

pub async fn finish(app: &App, s: &Session, outcome: &str) {
    let (id, outcome) = (s.id.clone(), outcome.to_owned());
    let _ = app
        .db
        .run(move |db| {
            db.execute(
                "UPDATE remote_sessions SET ended=unixepoch(),outcome=? WHERE id=? AND ended IS NULL",
                params![outcome, id],
            )?;
            Ok(())
        })
        .await;
    let _ = app.events.send(Change::Device(s.device));
}

/// The controlling side. Browsers are not accepted: sessions beyond looking are
/// signed by an enrolled computer's key.
pub async fn open(
    State(app): State<App>,
    h: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    let who = computer(&app, h).await?;
    let slot = app.remotes.clone().try_acquire_owned().map_err(|_| BUSY)?;
    Ok(upgrade
        .max_frame_size(1 << 20)
        .max_message_size(1 << 20)
        .on_upgrade(move |mut ws| async move {
            let _slot = slot;
            let Ok(Some(Ok(Message::Text(text)))) =
                timeout(Duration::from_secs(10), ws.recv()).await
            else {
                return;
            };
            let begun = match serde_json::from_str::<Open>(&text) {
                Ok(req) => begin(&app, &who, req).await,
                Err(_) => Err("invalid_request".into()),
            };
            match begun {
                Ok((session, peer)) => {
                    let ready = json!({"t":"ready","until":session.until}).to_string();
                    let outcome = if ws.send(Message::Text(ready.into())).await.is_ok() {
                        relay(&app, &session, ws, peer).await
                    } else {
                        "closed"
                    };
                    finish(&app, &session, outcome).await;
                }
                Err(why) => {
                    let text = json!({"t":"error","reason":why}).to_string();
                    let _ = ws.send(Message::Text(text.into())).await;
                }
            }
        })
        .into_response())
}

/// The controlled machine answers an `open` by dialing back for that one session.
pub async fn accept(
    State(app): State<App>,
    h: HeaderMap,
    Path(session): Path<String>,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    let (_, device, _) = computer(&app, h).await?;
    let tx = {
        let mut hub = app.hub();
        if hub.waiting.get(&session).is_none_or(|w| w.0 != device) {
            return Err(MISSING);
        }
        hub.waiting.remove(&session).ok_or(MISSING)?.1
    };
    Ok(upgrade
        .max_frame_size(1 << 20)
        .max_message_size(1 << 20)
        .on_upgrade(move |ws| async move {
            let _ = tx.send(Ok(ws));
        })
        .into_response())
}

pub async fn relay(app: &App, s: &Session, a: WebSocket, b: WebSocket) -> &'static str {
    let (mut atx, mut arx) = a.split();
    let (mut btx, mut brx) = b.split();
    let mut kills = app.kills.subscribe();
    let outcome = {
        // Two independent pumps: a stalled reader on one side must not stop the other direction.
        let forward = async {
            while let Some(Ok(m)) = arx.next().await {
                if matches!(m, Message::Close(_))
                    || (matches!(m, Message::Text(_) | Message::Binary(_))
                        && btx.send(m).await.is_err())
                {
                    break;
                }
            }
        };
        let backward = async {
            while let Some(Ok(m)) = brx.next().await {
                if matches!(m, Message::Close(_))
                    || (matches!(m, Message::Text(_) | Message::Binary(_))
                        && atx.send(m).await.is_err())
                {
                    break;
                }
            }
        };
        let guard = async {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            tick.tick().await;
            loop {
                tokio::select! {
                    kill = kills.recv() => match kill {
                        Ok(Kill::Grant(id)) if s.grant != Some(id) => {}
                        Ok(Kill::Device(id)) if s.device != id => {}
                        _ => return "revoked",
                    },
                    _ = tick.tick() => {
                        let (who, from, device, scope, grant, host) =
                            (s.who.clone(), s.from, s.device, s.scope, s.grant, s.host);
                        let allowed = app
                            .db
                            .run(move |db| match host {
                                true => Ok(access::enrolled(db, device).is_ok()),
                                false => access::still_allowed(db, &who, from, device, scope, grant),
                            })
                            .await;
                        if !matches!(allowed, Ok(true)) {
                            let expired = s.until.is_some_and(|t| t <= super::live::now() as i64);
                            return if expired { "expired" } else { "revoked" };
                        }
                    }
                }
            }
        };
        let limit = async {
            match s.until {
                Some(t) => {
                    let left = (t - super::live::now() as i64).max(0) as u64;
                    tokio::time::sleep(Duration::from_secs(left)).await
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = forward => "closed",
            _ = backward => "closed",
            why = guard => why,
            _ = limit => "expired",
        }
    };
    // The machine enforces the deadline itself and usually hangs up a moment before we do.
    let outcome = match s.until {
        Some(t) if outcome == "closed" && t <= super::live::now() as i64 + 1 => "expired",
        _ => outcome,
    };
    if outcome != "closed" {
        let text = json!({"muster":"closed","reason":outcome}).to_string();
        let _ = atx.send(Message::Text(text.clone().into())).await;
        let _ = btx.send(Message::Text(text.into())).await;
    }
    let _ = atx.close().await;
    let _ = btx.close().await;
    // Wait for both sides to acknowledge: dropping a socket with unread input resets it
    // and can discard the final frame that was just relayed.
    let drained = async {
        tokio::join!(
            async { while let Some(Ok(_)) = arx.next().await {} },
            async { while let Some(Ok(_)) = brx.next().await {} }
        )
    };
    let _ = timeout(Duration::from_secs(3), drained).await;
    outcome
}

/// A read-only look at the busiest processes, for the board. No shell is involved.
pub async fn processes(State(app): State<App>, h: HeaderMap, Path(id): Path<i64>) -> Data {
    // Reading wakes the machine and leaves a record, so another site must not be able to
    // trigger it with the visitor's cookie.
    if h.get("sec-fetch-site")
        .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return Err(MISSING);
    }
    let _slot = app.remotes.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let who = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            Ok((me.name, me.device, me.role))
        })
        .await?;
    let req = Open {
        session: Uuid::new_v4().to_string(),
        device: id,
        kind: "ps".into(),
        args: json!({}),
        grant: None,
        signature: None,
    };
    let (session, mut ws) = begin(&app, &who, req)
        .await
        .map_err(|why| match why.as_str() {
            "approval_required" => APPROVAL,
            "not_found" => MISSING,
            "offline" | "no_answer" => Error(StatusCode::SERVICE_UNAVAILABLE, "device_offline"),
            "sharing_off" => Error(StatusCode::FORBIDDEN, "sharing_off"),
            _ => Error(StatusCode::BAD_GATEWAY, "refused"),
        })?;
    let reply = timeout(Duration::from_secs(12), ws.recv()).await;
    finish(&app, &session, "closed").await;
    let _ = ws.send(Message::Close(None)).await;
    match reply {
        Ok(Some(Ok(Message::Text(text)))) => Ok(Json(serde_json::from_str(&text)?)),
        _ => Err(Error(StatusCode::BAD_GATEWAY, "refused")),
    }
}
