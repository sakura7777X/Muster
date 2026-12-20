//! The server's own door to enrolled computers. Whoever administers this host can
//! run commands, open terminals and SSH on unattended machines and settle requests
//! between members, without enrolling the server as a member of its own workspace.
//!
//! Only local processes that can read the data directory hold the key, and requests
//! relayed by the public reverse proxy are refused even with it.
use std::{fs, io::Write, path::Path, time::Duration};

use axum::{
    Json,
    extract::{Path as Segment, Query, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{
    App,
    access::{self, Decision},
    auth::secret,
    db::*,
    remote::{self, Open},
};

/// Written at every start: where the running service listens and the key for this run.
pub fn announce(data: &Path, port: u16, prefix: &str) -> anyhow::Result<String> {
    let key = secret();
    let mut temp = tempfile::NamedTempFile::new_in(data)?;
    let url = format!("http://127.0.0.1:{port}{prefix}/api/v1/host");
    temp.write_all(json!({"url":url,"key":key}).to_string().as_bytes())?;
    temp.persist(data.join("host.json"))?;
    Ok(key)
}

pub fn door(data: &Path) -> anyhow::Result<(String, String)> {
    use anyhow::Context;
    let v: Value = serde_json::from_slice(
        &fs::read(data.join("host.json")).context("The server is not running from this --data")?,
    )?;
    let text = |k: &str| {
        v[k].as_str()
            .map(str::to_owned)
            .context("Damaged host.json")
    };
    Ok((text("url")?, text("key")?))
}

fn admit(app: &App, h: &HeaderMap) -> Result<()> {
    let given = h
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(MISSING)?;
    let relayed = h.contains_key("x-forwarded-for") || h.contains_key("forwarded");
    if relayed || muster::digest(given) != muster::digest(app.host_key.as_bytes()) {
        return Err(MISSING);
    }
    Ok(())
}

/// Shaped like a member's `me`, so the same commands resolve names against it.
pub async fn computers(State(app): State<App>, h: HeaderMap) -> Data {
    admit(&app, &h)?;
    let states: Vec<(i64, Value)> = app.hub().states();
    app.db
        .run(move |db| {
            let devices = rows(
                db,
                "SELECT d.id,d.member,coalesce(nullif(display_name,''),label),label,m.role,d.version
                 FROM devices d JOIN members m ON m.name=d.member
                 WHERE d.active=1 AND d.kind='cli' AND m.enabled=1 ORDER BY d.id",
                [],
                |r| {
                    let id: i64 = r.get(0)?;
                    let state = states.iter().find(|s| s.0 == id).map(|s| &s.1);
                    Ok(json!({"id":id,"kind":"cli","member":r.get::<_,String>(1)?,
                        "label":r.get::<_,String>(2)?,"enrolled_label":r.get::<_,String>(3)?,
                        "role":r.get::<_,String>(4)?,"version":r.get::<_,String>(5)?,
                        "connected":state.is_some(),
                        "remote":state.map(|s|s["policy"]["remote"].clone()),
                        "sessions":state.map(|s|s["sessions"].clone())}))
                },
            )?;
            Ok(Json(json!({"devices":devices})))
        })
        .await
}

pub async fn fleet(State(app): State<App>, h: HeaderMap) -> Data {
    admit(&app, &h)?;
    let items: Vec<Value> = app
        .hub()
        .states()
        .into_iter()
        .map(|(id, _)| json!({"id":id,"linked":true}))
        .collect();
    Ok(Json(json!({"items":items})))
}

#[derive(Deserialize)]
pub struct Route {
    device: i64,
}
pub async fn route(State(app): State<App>, h: HeaderMap, Query(q): Query<Route>) -> Data {
    admit(&app, &h)?;
    app.db
        .run(move |db| {
            access::enrolled(db, q.device)?;
            Ok(Json(json!({"basis":"direct"})))
        })
        .await
}

pub async fn list(State(app): State<App>, h: HeaderMap) -> Data {
    admit(&app, &h)?;
    let host = app.host_name();
    app.db
        .run(move |db| Ok(Json(access::overview(db, remote::HOST, true, &host)?)))
        .await
}

pub async fn decide(
    State(app): State<App>,
    h: HeaderMap,
    Segment((id, op)): Segment<(i64, String)>,
) -> Data {
    admit(&app, &h)?;
    access::settle(app, None, id, op, Decision::default()).await
}

pub async fn open(
    State(app): State<App>,
    h: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    admit(&app, &h)?;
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
                Ok(req) => remote::begin(&app, &remote::host(), req).await,
                Err(_) => Err("invalid_request".into()),
            };
            match begun {
                Ok((session, peer)) => {
                    let ready = json!({"t":"ready","until":session.until}).to_string();
                    let outcome = if ws.send(Message::Text(ready.into())).await.is_ok() {
                        remote::relay(&app, &session, ws, peer).await
                    } else {
                        "closed"
                    };
                    remote::finish(&app, &session, outcome).await;
                }
                Err(why) => {
                    let text = json!({"t":"error","reason":why}).to_string();
                    let _ = ws.send(Message::Text(text.into())).await;
                }
            }
        })
        .into_response())
}
