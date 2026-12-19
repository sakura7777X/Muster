use std::{collections::HashMap, time::Instant};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
};
use muster::{VERSION, decode, desktop_input, digest, encode, signing_input};
use ring::signature::{ED25519, UnparsedPublicKey};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use webauthn_rs::prelude::*;

use super::{App, db::*};

pub fn secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub struct Actor {
    pub name: String,
    pub device: i64,
    pub owner: bool,
    hash: String,
}

pub fn actor(db: &Connection, h: &HeaderMap) -> Result<Actor> {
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
    let (hash, kind) = if kind == "web" && token.starts_with("desktop.") {
        (format!("desktop:{}", digest(token)), "cli")
    } else {
        (digest(token), kind)
    };
    let (name,device,owner)=db.query_row(
        "SELECT m.name,d.id,m.owner FROM sessions s JOIN devices d ON s.device=d.id JOIN members m ON m.name=d.member
         WHERE s.hash=? AND d.kind=? AND s.expires>unixepoch() AND s.seen>unixepoch()-1800 AND d.active=1 AND m.enabled=1",
        params![hash,kind], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(AUTH)?;
    db.execute(
        "UPDATE sessions SET seen=unixepoch() WHERE hash=? AND seen<unixepoch()-10",
        [&hash],
    )?;
    db.execute(
        "UPDATE devices SET seen=unixepoch() WHERE id=? AND seen<unixepoch()-10",
        [device],
    )?;
    Ok(Actor {
        name,
        device,
        owner,
        hash,
    })
}

enum Channel {
    Cli,
    Web,
    Desktop,
}

fn session(db: &Connection, device: i64, channel: Channel) -> Result<String> {
    let ttl = if matches!(channel, Channel::Cli) {
        900
    } else {
        43200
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
        "DELETE FROM sessions WHERE expires<=unixepoch() OR seen<=unixepoch()-1800",
        [],
    )?;
    db.execute(
        "INSERT INTO sessions(hash,device,expires) VALUES(?,?,unixepoch()+?)",
        params![hash, device, ttl],
    )?;
    db.execute("UPDATE devices SET seen=unixepoch() WHERE id=?", [device])?;
    Ok(token)
}

fn invited(db: &Connection, hash: &str) -> Result<(String, String)> {
    db.query_row(
        "SELECT m.name,m.uid FROM invitations i JOIN members m ON i.member=m.name
        WHERE i.hash=? AND i.expires>unixepoch() AND m.enabled=1",
        [hash],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or(AUTH)
}

fn register(
    db: &Connection,
    hash: &str,
    label: &str,
    key: &str,
    passkey: Option<String>,
    version: &str,
) -> Result<i64> {
    if label.trim().is_empty()
        || label.len() > 100
        || label.chars().any(char::is_control)
        || version.len() > 40
    {
        return Err(BAD);
    }
    let (name, _) = invited(db, hash)?;
    db.execute("DELETE FROM invitations WHERE hash=?", [hash])?;
    db.execute(
        "INSERT INTO devices(member,label,kind,credential,passkey,version) VALUES(?,?,?,?,?,?)",
        params![
            name,
            label,
            if passkey.is_some() { "web" } else { "cli" },
            key,
            passkey,
            version
        ],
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
            let id = register(
                db,
                &digest(req.invite),
                &req.label,
                &req.key,
                None,
                &req.version,
            )?;
            Ok(Json(json!({"device":id})))
        })
        .await
}

enum Pending {
    Device(i64),
    Register(String, String, PasskeyRegistration),
    Login(String, PasskeyAuthentication),
}
#[derive(Default)]
pub struct Challenges(HashMap<String, (Instant, Pending)>);

impl App {
    fn challenge(&self, state: Pending) -> Result<String> {
        let mut map = self.challenges.lock().map_err(|_| INTERNAL)?;
        map.0.retain(|_, (at, _)| at.elapsed().as_secs() < 180);
        if map.0.len() >= 512 {
            return Err(BUSY);
        }
        let nonce = secret();
        map.0.insert(nonce.clone(), (Instant::now(), state));
        Ok(nonce)
    }
    fn consume(&self, nonce: &str) -> Result<Pending> {
        let (at, state) = self
            .challenges
            .lock()
            .map_err(|_| INTERNAL)?
            .0
            .remove(nonce)
            .ok_or(AUTH)?;
        let ttl = if matches!(state, Pending::Device(_)) {
            60
        } else {
            180
        };
        if at.elapsed().as_secs() >= ttl {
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
    Ok(Json(
        json!({"nonce":app.challenge(Pending::Device(req.device))?}),
    ))
}

#[derive(Deserialize)]
pub struct Login {
    nonce: String,
    signature: String,
    version: String,
}
pub async fn login(State(app): State<App>, Json(req): Json<Login>) -> Data {
    let Pending::Device(device) = app.consume(&req.nonce)? else {
        return Err(AUTH);
    };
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
    let Pending::Device(device) = app.consume(nonce)? else {
        return Err(AUTH);
    };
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

#[derive(Deserialize)]
pub struct WebStart {
    member: Option<String>,
    invite: Option<String>,
    label: Option<String>,
}

pub async fn web_start(State(app): State<App>, Json(req): Json<WebStart>) -> Data {
    app.db
        .clone()
        .run(move |db| {
            if let Some(code) = req.invite {
                let hash = digest(code);
                let (member, uid) = invited(db, &hash)?;
                let (options, state) = app
                    .webauthn
                    .start_passkey_registration(
                        Uuid::parse_str(&uid).map_err(|_| INTERNAL)?,
                        &member,
                        &member,
                        None,
                    )
                    .map_err(|_| BAD)?;
                let nonce = app.challenge(Pending::Register(hash, req.label.ok_or(BAD)?, state))?;
                Ok(Json(json!({"nonce":nonce,"options":options})))
            } else {
                let member = req.member.ok_or(BAD)?;
                let creds = rows(
                    db,
                    "SELECT passkey FROM devices JOIN members ON member=name
                WHERE member=? AND active=1 AND enabled=1 AND kind='web'",
                    [&member],
                    |r| r.get::<_, String>(0),
                )?
                .iter()
                .map(|s| serde_json::from_str::<Passkey>(s))
                .collect::<std::result::Result<Vec<_>, _>>()?;
                if creds.is_empty() {
                    return Err(AUTH);
                }
                let (options, state) = app
                    .webauthn
                    .start_passkey_authentication(&creds)
                    .map_err(|_| AUTH)?;
                let nonce = app.challenge(Pending::Login(member, state))?;
                Ok(Json(json!({"nonce":nonce,"options":options})))
            }
        })
        .await
}

#[derive(Deserialize)]
pub struct WebFinish {
    nonce: String,
    credential: Value,
}
pub async fn web_finish(State(app): State<App>, Json(req): Json<WebFinish>) -> Result<Response> {
    let pending = app.consume(&req.nonce)?;
    let webauthn = app.webauthn.clone();
    let token = app
        .db
        .run(move |db| {
            let device = match pending {
                Pending::Register(hash, label, state) => {
                    let cred = serde_json::from_value(req.credential)?;
                    let key = webauthn
                        .finish_passkey_registration(&cred, &state)
                        .map_err(|_| AUTH)?;
                    register(
                        db,
                        &hash,
                        &label,
                        &encode(key.cred_id()),
                        Some(serde_json::to_string(&key)?),
                        VERSION,
                    )?
                }
                Pending::Login(name, state) => {
                    let cred = serde_json::from_value(req.credential)?;
                    let res = webauthn
                        .finish_passkey_authentication(&cred, &state)
                        .map_err(|_| AUTH)?;
                    let (id, data): (i64, String) = db
                        .query_row(
                            "SELECT id,passkey FROM devices JOIN members ON name=member
                    WHERE member=? AND credential=? AND kind='web' AND active=1 AND enabled=1",
                            params![name, encode(res.cred_id())],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?
                        .ok_or(AUTH)?;
                    let mut key: Passkey = serde_json::from_str(&data)?;
                    key.update_credential(&res).ok_or(AUTH)?;
                    db.execute(
                        "UPDATE devices SET passkey=?,version=? WHERE id=?",
                        params![serde_json::to_string(&key)?, VERSION, id],
                    )?;
                    id
                }
                Pending::Device(_) => return Err(AUTH),
            };
            session(db, device, Channel::Web)
        })
        .await?;
    Ok(cookie(&token, &app))
}

fn cookie_value(token: &str, app: &App) -> axum::http::HeaderValue {
    let path = &app.cookie_path;
    let flag = if app.origin.starts_with("https:") {
        "; Secure"
    } else {
        ""
    };
    let age = if token.is_empty() { 0 } else { 43200 };
    format!("muster={token}; Path={path}; SameSite=Strict; Max-Age={age}; HttpOnly{flag}")
        .parse()
        .expect("validated cookie path")
}

fn cookie(token: &str, app: &App) -> Response {
    (
        [(header::SET_COOKIE, cookie_value(token, app))],
        Json(json!({"ok":true})),
    )
        .into_response()
}

pub async fn logout(State(app): State<App>, h: HeaderMap) -> Result<Response> {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            db.execute("DELETE FROM sessions WHERE hash=?", [me.hash])?;
            Ok(())
        })
        .await?;
    Ok(cookie("", &app))
}
