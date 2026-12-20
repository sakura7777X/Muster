use std::{collections::HashMap, time::Instant};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
};
use muster::{decode, desktop_input, digest, signing_input};
use ring::signature::{ED25519, UnparsedPublicKey};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{App, db::*};

pub fn secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub struct Actor {
    pub name: String,
    pub device: i64,
    pub owner: bool,
    pub role: String,
    pub desktop: bool,
    pub browser: bool,
    pub(super) hash: String,
}

pub fn actor(db: &Connection, h: &HeaderMap) -> Result<Actor> {
    resolve(db, h, false, true)
}

pub(super) fn passive_actor(db: &Connection, h: &HeaderMap) -> Result<Actor> {
    resolve(db, h, false, false)
}

pub(super) fn bound_browser(db: &Connection, h: &HeaderMap) -> Result<Actor> {
    let me = resolve(db, h, true, true)?;
    if !me.browser {
        return Err(AUTH);
    }
    Ok(me)
}

fn resolve(db: &Connection, h: &HeaderMap, allow_locked: bool, touch: bool) -> Result<Actor> {
    let (token, kind) = if let Some(bearer) = h.get(header::AUTHORIZATION) {
        (
            bearer.to_str().ok().and_then(|s| s.strip_prefix("Bearer ")),
            "cli",
        )
    } else {
        (
            h.get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.split(';').find_map(|c| c.trim().strip_prefix("muster="))),
            "web",
        )
    };
    // Desktop cookies are tied to CLI devices, but never accepted as bearer tokens.
    let token = token.ok_or(AUTH)?;
    let desktop = kind == "web" && token.starts_with("desktop.");
    let (hash, kind) = if desktop {
        (format!("desktop:{}", digest(token)), "cli")
    } else {
        (digest(token), kind)
    };
    let (name,device,owner,role,locked)=db.query_row(
        "SELECT m.name,d.id,m.owner,m.role,(s.unlocked_until<=unixepoch() OR d.pin_failures>=5) FROM sessions s JOIN devices d ON s.device=d.id JOIN members m ON m.name=d.member
         WHERE s.hash=? AND d.kind=? AND s.expires>unixepoch() AND (d.kind='web' OR s.seen>unixepoch()-1800) AND d.active=1 AND m.enabled=1",
        params![hash,kind], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get::<_,bool>(4)?))).optional()?.ok_or(AUTH)?;
    if kind == "web" && locked && !allow_locked {
        return Err(Error(axum::http::StatusCode::LOCKED, "pin_required"));
    }
    if touch {
        db.execute(
            "UPDATE sessions SET seen=unixepoch() WHERE hash=? AND seen<unixepoch()-10",
            [&hash],
        )?;
        db.execute(
            "UPDATE devices SET seen=unixepoch() WHERE id=? AND seen<unixepoch()-10",
            [device],
        )?;
    }
    Ok(Actor {
        name,
        device,
        owner,
        role,
        browser: kind == "web",
        desktop,
        hash,
    })
}

pub(super) enum Channel {
    Cli,
    Web,
    Desktop,
}

const BROWSER_TTL: i64 = 180 * 86400;

pub(super) fn session(db: &Connection, device: i64, channel: Channel) -> Result<String> {
    let ttl = match channel {
        Channel::Cli => 900,
        Channel::Desktop => 43200,
        Channel::Web => BROWSER_TTL,
    };
    let (token, hash) = if matches!(channel, Channel::Desktop) {
        let token = format!("desktop.{}", secret());
        let hash = format!("desktop:{}", digest(&token));
        (token, hash)
    } else {
        let token = secret();
        let hash = digest(&token);
        (token, hash)
    };
    db.execute(
        "DELETE FROM sessions WHERE expires<=unixepoch() OR (seen<=unixepoch()-1800 AND hash LIKE 'desktop:%')",
        [],
    )?;
    db.execute(
        "INSERT INTO sessions(hash,device,expires,unlocked_until) VALUES(?,?,unixepoch()+?,unixepoch()+1800)",
        params![hash, device, ttl],
    )?;
    db.execute("UPDATE devices SET seen=unixepoch() WHERE id=?", [device])?;
    Ok(token)
}

fn invited(db: &Connection, hash: &str) -> Result<String> {
    db.query_row(
        "SELECT m.name FROM invitations i JOIN members m ON i.member=m.name
        WHERE i.hash=? AND i.expires>unixepoch() AND m.enabled=1",
        [hash],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(AUTH)
}

fn register(db: &Connection, hash: &str, label: &str, key: &str, version: &str) -> Result<i64> {
    if label.trim().is_empty()
        || label.len() > 100
        || label.chars().any(char::is_control)
        || version.len() > 40
    {
        return Err(BAD);
    }
    let name = invited(db, hash)?;
    db.execute("DELETE FROM invitations WHERE hash=?", [hash])?;
    db.execute(
        "INSERT INTO devices(member,label,kind,credential,version) VALUES(?,?,'cli',?,?)",
        params![name, label, key, version],
    )?;
    let id = db.last_insert_rowid();
    audit(db, &name, "enroll", id)?;
    Ok(id)
}

#[derive(Deserialize)]
pub struct Enrollment {
    invite: String,
    label: String,
    key: String,
    version: String,
}

pub async fn enroll(State(app): State<App>, Json(req): Json<Enrollment>) -> Data {
    if !decode(&req.key).is_ok_and(|v| v.len() == 32) {
        return Err(BAD);
    }
    app.db
        .run(move |db| {
            let id = register(db, &digest(req.invite), &req.label, &req.key, &req.version)?;
            let role: String = db.query_row(
                "SELECT role FROM members m JOIN devices d ON d.member=m.name WHERE d.id=?",
                [id],
                |r| r.get(0),
            )?;
            Ok(Json(json!({"device":id,"role":role})))
        })
        .await
}

#[derive(Default)]
pub struct Challenges(HashMap<String, (Instant, i64)>);

impl App {
    fn challenge(&self, state: i64) -> Result<String> {
        let mut map = self.challenges.lock().map_err(|_| INTERNAL)?;
        map.0.retain(|_, (at, _)| at.elapsed().as_secs() < 60);
        if map.0.len() >= 512 {
            return Err(BUSY);
        }
        let nonce = secret();
        map.0.insert(nonce.clone(), (Instant::now(), state));
        Ok(nonce)
    }
    fn consume(&self, nonce: &str) -> Result<i64> {
        let (at, state) = self
            .challenges
            .lock()
            .map_err(|_| INTERNAL)?
            .0
            .remove(nonce)
            .ok_or(AUTH)?;
        if at.elapsed().as_secs() >= 60 {
            return Err(AUTH);
        }
        Ok(state)
    }
}

#[derive(Deserialize)]
pub struct Device {
    device: i64,
}
pub async fn challenge(State(app): State<App>, Json(req): Json<Device>) -> Data {
    Ok(Json(json!({"nonce":app.challenge(req.device)?})))
}

#[derive(Deserialize)]
pub struct Login {
    nonce: String,
    signature: String,
    version: String,
}
pub async fn login(State(app): State<App>, h: HeaderMap, Json(req): Json<Login>) -> Data {
    let device = app.consume(&req.nonce)?;
    app.seen_from(device, &h);
    if req.version.len() > 40 {
        return Err(BAD);
    }
    app.db
        .run(move |db| {
            verify_device(
                db,
                device,
                &signing_input(&app.site, device, &req.nonce),
                &req.signature,
            )?;
            db.execute(
                "UPDATE devices SET version=? WHERE id=?",
                params![req.version, device],
            )?;
            Ok(Json(json!({"token":session(db,device,Channel::Cli)?})))
        })
        .await
}

fn verify_device(db: &Connection, device: i64, input: &str, signature: &str) -> Result<()> {
    let key: String = db
        .query_row(
            "SELECT credential FROM devices JOIN members ON name=member
            WHERE devices.id=? AND devices.kind='cli' AND devices.active=1 AND members.enabled=1",
            [device],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(AUTH)?;
    UnparsedPublicKey::new(&ED25519, decode(&key).map_err(|_| AUTH)?)
        .verify(input.as_bytes(), &decode(signature).map_err(|_| AUTH)?)
        .map_err(|_| AUTH)
}

pub async fn desktop_open(State(app): State<App>, headers: HeaderMap) -> Response {
    match desktop_session(&app, &headers).await {
        Ok(token) => {
            let mut response = Redirect::to(&app.cookie_path).into_response();
            response
                .headers_mut()
                .insert(header::SET_COOKIE, cookie_value(&token, &app));
            response
        }
        Err(error) => (
            error.0,
            "无法验证这台电脑。请关闭窗口后重新打开；如果设备已被撤销，请重新登记。",
        )
            .into_response(),
    }
}

async fn desktop_session(app: &App, headers: &HeaderMap) -> Result<String> {
    let (nonce, signature) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Muster "))
        .and_then(|h| h.split_once('.'))
        .ok_or(AUTH)?;
    let device = app.consume(nonce)?;
    app.seen_from(device, headers);
    let input = desktop_input(&app.site, device, nonce);
    let signature = signature.to_owned();
    app.db
        .run(move |db| {
            verify_device(db, device, &input, &signature)?;
            audit(db, "device", "desktop_login", device)?;
            session(db, device, Channel::Desktop)
        })
        .await
}

fn cookie_value(token: &str, app: &App) -> axum::http::HeaderValue {
    let path = &app.cookie_path;
    let flag = if app.origin.starts_with("https:") {
        "; Secure"
    } else {
        ""
    };
    let age = if token.is_empty() {
        0
    } else if token.starts_with("desktop.") {
        43200
    } else {
        BROWSER_TTL
    };
    format!("muster={token}; Path={path}; SameSite=Strict; Max-Age={age}; HttpOnly{flag}")
        .parse()
        .expect("validated cookie path")
}

pub(super) fn cookie(token: &str, app: &App) -> Response {
    (
        [(header::SET_COOKIE, cookie_value(token, app))],
        Json(json!({"ok":true})),
    )
        .into_response()
}

pub async fn logout(State(app): State<App>, h: HeaderMap) -> Result<Response> {
    app.db
        .run(move |db| {
            let me = resolve(db, &h, true, false)?;
            db.execute("DELETE FROM sessions WHERE hash=?", [me.hash])?;
            db.execute(
                "UPDATE devices SET active=0 WHERE id=? AND kind='web'",
                [me.device],
            )?;
            Ok(())
        })
        .await?;
    Ok(cookie("", &app))
}
