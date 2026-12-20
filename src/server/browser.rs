use std::{
    io::{self, IsTerminal},
    net::IpAddr,
    num::NonZeroU32,
};

use anyhow::ensure;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use muster::{VERSION, digest};
use ring::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::json;

use super::{
    App,
    auth::{self, Channel},
    db::*,
};

const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
const DENIED: Error = Error(StatusCode::UNAUTHORIZED, "binding_denied");

fn valid_pin(pin: &str) -> bool {
    (6..=12).contains(&pin.len()) && pin.bytes().all(|c| c.is_ascii_digit())
}

pub fn set_pin(db: &mut Connection, member: &str) -> anyhow::Result<()> {
    let input = if io::stdin().is_terminal() {
        rpassword::prompt_password("Browser PIN (6-12 digits): ")?
    } else {
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        input
    };
    let pin = input.trim();
    ensure!(valid_pin(pin), "Use 6-12 digits");
    let mut salt = [0; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| anyhow::anyhow!("Random generator unavailable"))?;
    let mut verifier = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ROUNDS,
        &salt,
        pin.as_bytes(),
        &mut verifier,
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure!(tx.execute(
        "INSERT INTO browser_pins(member,salt,verifier) SELECT name,?,? FROM members WHERE name=? AND enabled=1
         ON CONFLICT(member) DO UPDATE SET salt=excluded.salt,verifier=excluded.verifier",
        params![salt,verifier,member])? == 1, "No enabled member");
    tx.execute("DELETE FROM browser_keys WHERE member=?", [member])?;
    tx.execute("UPDATE sessions SET unlocked_until=0 WHERE device IN (SELECT id FROM devices WHERE member=? AND kind='web')",[member])?;
    audit(&tx, "local", "set_browser_pin", member)?;
    tx.commit()?;
    Ok(())
}

pub fn new_key(db: &Connection, member: &str, issuer: Option<i64>) -> Result<String> {
    let mut bytes = [0; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| INTERNAL)?;
    let key = hex::encode(bytes);
    let inserted=db.execute(
        "INSERT INTO browser_keys(member,hash,expires,issuer)
         SELECT name,?,unixepoch()+86400,? FROM members JOIN browser_pins ON member=name WHERE name=? AND enabled=1
         ON CONFLICT(member) DO UPDATE SET hash=excluded.hash,expires=excluded.expires,issuer=excluded.issuer,failures=0",
        params![digest(&key),issuer,member])?;
    if inserted != 1 {
        return Err(Error(StatusCode::CONFLICT, "pin_not_set"));
    }
    audit(db, member, "issue_browser_key", issuer.unwrap_or_default())?;
    Ok(key)
}

pub async fn issue(State(app): State<App>, h: HeaderMap) -> Data {
    app.db
        .run(move |db| {
            let me = auth::actor(db, &h)?;
            if !me.desktop {
                return Err(MISSING);
            }
            Ok(Json(json!({"key":new_key(db,&me.name,Some(me.device))?})))
        })
        .await
}

#[derive(Deserialize)]
pub struct Bind {
    key: String,
    pin: String,
    label: String,
}

// The server listens on loopback. Only trust the rightmost address written by an
// explicitly configured reverse proxy, never a client-supplied leftmost hop.
// The listener is loopback-only, so the rightmost hop is always written by the local
// proxy. Without a proxy (development) there is no address to limit.
fn source(app: &App, h: &HeaderMap) -> Result<Option<String>> {
    let ip = h
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse::<IpAddr>().ok());
    match ip {
        Some(ip) => Ok(Some(ip.to_canonical().to_string())),
        None if app.proxy_client_ip => Err(BAD),
        None => Ok(None),
    }
}

fn admission(db: &Connection, ip: Option<&str>) -> Result<()> {
    if let Some(ip) = ip
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM ip_bans WHERE ip=?)",
            [ip],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error(StatusCode::FORBIDDEN, "banned"));
    }
    Ok(())
}

fn failed(db: &Connection, ip: Option<&str>) -> Result<()> {
    if let Some(ip) = ip {
        db.execute("DELETE FROM login_limits WHERE expires<=unixepoch()", [])?;
        db.execute("INSERT INTO login_limits(ip,failures,expires) VALUES(?,1,unixepoch()+86400) ON CONFLICT(ip) DO UPDATE SET failures=failures+1,expires=unixepoch()+86400",[ip])?;
        // Five wrong attempts within a day close the address until an administrator reopens it.
        if db.execute(
            "INSERT OR IGNORE INTO ip_bans(ip,reason) SELECT ip,'login' FROM login_limits WHERE ip=? AND failures>=5",
            [ip],
        )? == 1
        {
            audit(db, "server", "ban_ip", ip)?;
        }
    }
    Ok(())
}

pub async fn bind(State(app): State<App>, h: HeaderMap, Json(req): Json<Bind>) -> Result<Response> {
    let ip = source(&app, &h)?;
    let valid = req.key.len() == 64
        && req.key.bytes().all(|c| c.is_ascii_hexdigit())
        && valid_pin(&req.pin);
    if req.label.trim().is_empty()
        || req.label.len() > 100
        || req.label.chars().any(char::is_control)
    {
        return Err(BAD);
    }
    let hash = digest(req.key.to_ascii_lowercase());
    // Kept for the owner's device list: where and with what a browser was first bound.
    let agent: String = h
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let token = app
        .db
        .run(move |db| {
            admission(db, ip.as_deref())?;
            // The key is browser-only, not a device invitation. Verify it before doing costly PIN work.
            let record:Option<(String,Vec<u8>,Vec<u8>)>=db.query_row(
            "SELECT k.member,p.salt,p.verifier FROM browser_keys k JOIN browser_pins p USING(member)
             JOIN members m ON m.name=k.member LEFT JOIN devices d ON d.id=k.issuer
             WHERE k.hash=? AND m.enabled=1 AND k.expires>unixepoch() AND k.failures<5
             AND (k.issuer IS NULL OR (d.active=1 AND d.member=k.member))",
            [&hash],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).optional()?;
            let Some((member, salt, verifier)) = record else {
                failed(db, ip.as_deref())?;
                return Ok(None);
            };
            if !valid
                || pbkdf2::verify(
                    pbkdf2::PBKDF2_HMAC_SHA256,
                    ROUNDS,
                    &salt,
                    req.pin.as_bytes(),
                    &verifier,
                )
                .is_err()
            {
                db.execute(
                    "UPDATE browser_keys SET failures=failures+1 WHERE hash=?",
                    [hash],
                )?;
                failed(db, ip.as_deref())?;
                // Commit the failed attempt before returning the generic authentication error.
                return Ok(None);
            }
            db.execute("DELETE FROM browser_keys WHERE hash=?", [hash])?;
            db.execute("DELETE FROM login_limits WHERE ip=?", [&ip])?;
            db.execute(
                "INSERT INTO devices(member,label,kind,credential,version,bound_ip,bound_agent) VALUES(?,?,'web',?,?,?,?)",
                params![member, req.label, auth::secret(), VERSION, ip.as_deref().unwrap_or_default(), agent],
            )?;
            let device = db.last_insert_rowid();
            audit(db, &member, "bind_browser", device)?;
            Ok(Some(auth::session(db, device, Channel::Web)?))
        })
        .await?
        .ok_or(DENIED)?;
    Ok(auth::cookie(&token, &app))
}

#[derive(Deserialize)]
pub struct Unlock {
    pin: String,
}

pub async fn unlock(State(app): State<App>, h: HeaderMap, Json(req): Json<Unlock>) -> Data {
    let ip = source(&app, &h)?;
    let allowed=app.db.run(move|db|{
        admission(db,ip.as_deref())?;
        let me=auth::bound_browser(db,&h)?;
        let (n,salt,verifier):(i64,Vec<u8>,Vec<u8>)=db.query_row("SELECT d.pin_failures,p.salt,p.verifier FROM devices d JOIN browser_pins p USING(member) WHERE d.id=?",[me.device],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if n>=5 {return Err(Error(StatusCode::TOO_MANY_REQUESTS,"device_locked"));}
        if !valid_pin(&req.pin) || pbkdf2::verify(pbkdf2::PBKDF2_HMAC_SHA256,ROUNDS,&salt,req.pin.as_bytes(),&verifier).is_err(){
            db.execute("UPDATE devices SET pin_failures=pin_failures+1 WHERE id=?",[me.device])?;
            db.execute("UPDATE sessions SET unlocked_until=0 WHERE hash=?",[&me.hash])?;
            if n==4 {audit(db,&me.name,"lock_browser",me.device)?;}
            failed(db,ip.as_deref())?;
            return Ok(false);
        }
        db.execute("UPDATE devices SET pin_failures=0 WHERE id=?",[me.device])?;
        db.execute("UPDATE sessions SET unlocked_until=unixepoch()+1800 WHERE hash=?",[me.hash])?;
        db.execute("DELETE FROM login_limits WHERE ip=?",[ip])?;
        Ok(true)
    }).await?;
    if !allowed {
        return Err(DENIED);
    }
    Ok(Json(json!({"ok":true})))
}

pub async fn lock(State(app): State<App>, h: HeaderMap) -> Data {
    app.db
        .run(move |db| {
            let me = auth::bound_browser(db, &h)?;
            db.execute(
                "UPDATE sessions SET unlocked_until=0 WHERE hash=?",
                [me.hash],
            )?;
            Ok(Json(json!({"ok":true})))
        })
        .await
}

pub async fn activity(State(app): State<App>, h: HeaderMap) -> Data {
    app.db
        .run(move |db| {
            let me = auth::actor(db, &h)?;
            if !me.browser {
                return Err(MISSING);
            }
            db.execute(
                "UPDATE sessions SET unlocked_until=unixepoch()+1800 WHERE hash=?",
                [me.hash],
            )?;
            Ok(Json(json!({"ok":true})))
        })
        .await
}

#[derive(Deserialize)]
pub struct Revoke {
    device: i64,
}

pub async fn revoke(State(app): State<App>, h: HeaderMap, Json(req): Json<Revoke>) -> Data {
    app.db
        .run(move |db| {
            let me = auth::actor(db, &h)?;
            if !me.desktop || db.execute(
            "UPDATE devices SET active=0 WHERE id=? AND member=? AND kind='web' AND active=1",
            params![req.device,me.name])?!=1 {return Err(MISSING);}
            audit(db, &me.name, "unbind_browser", req.device)?;
            Ok(Json(json!({"ok":true})))
        })
        .await
}
