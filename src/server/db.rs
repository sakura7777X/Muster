use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, Params, Row, TransactionBehavior, params};
use serde_json::{Value, json};

pub type Result<T> = std::result::Result<T, Error>;
pub type Data = Result<Json<Value>>;

#[derive(Debug)]
pub struct Error(pub StatusCode, pub &'static str);

pub const AUTH: Error = Error(StatusCode::UNAUTHORIZED, "authentication_required");
pub const MISSING: Error = Error(StatusCode::NOT_FOUND, "not_found");
pub const BAD: Error = Error(StatusCode::BAD_REQUEST, "invalid_input");
pub const CONFLICT: Error = Error(StatusCode::CONFLICT, "state_changed");
pub const FULL: Error = Error(StatusCode::INSUFFICIENT_STORAGE, "storage_full");
pub const BUSY: Error = Error(StatusCode::TOO_MANY_REQUESTS, "busy");
pub const INTERNAL: Error = Error(StatusCode::INTERNAL_SERVER_ERROR, "internal_error");

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        match e.sqlite_error_code() {
            Some(ConstraintViolation) => CONFLICT,
            Some(DiskFull) => FULL,
            Some(DatabaseBusy | DatabaseLocked) => BUSY,
            _ if matches!(e, rusqlite::Error::QueryReturnedNoRows) => MISSING,
            _ => {
                eprintln!("database: {e}");
                INTERNAL
            }
        }
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::StorageFull {
            return FULL;
        }
        eprintln!("storage: {e}");
        INTERNAL
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        BAD
    }
}

pub fn open(root: &Path, init: bool, serve_lock_held: bool) -> anyhow::Result<Connection> {
    let path = root.join("muster.sqlite");
    anyhow::ensure!(
        init || path.is_file(),
        "No database here; run muster-server init first"
    );
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA foreign_keys=OFF; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
    )?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version = tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
    let _migration_guard = if version < 9 && !serve_lock_held {
        Some(super::admin::server_lock(root)?)
    } else {
        None
    };
    match version {
        0 if init => tx.execute_batch(include_str!("schema.sql"))?,
        1..=9 => {}
        _ => anyhow::bail!("Unsupported database version"),
    }
    if version < 2 {
        tx.execute_batch(include_str!("browser.sql"))?;
    }
    if version < 3 {
        // SQLite cannot widen spaces.kind's CHECK in place. Preserve every space ID
        // while replacing the parent table, then validate its existing children.
        tx.execute_batch(include_str!("workspace.sql"))?;
        anyhow::ensure!(
            !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "Migration would leave invalid foreign keys"
        );
    }
    if version < 4 {
        tx.execute_batch(include_str!("drive.sql"))?;
    }
    if version < 5 {
        tx.execute_batch(include_str!("fleet.sql"))?;
    }
    if version < 6 {
        tx.execute_batch(include_str!("avatars.sql"))?;
    }
    if version < 7 {
        tx.execute_batch(include_str!("access.sql"))?;
    }
    if version < 8 {
        tx.execute_batch(include_str!("portraits.sql"))?;
    }
    if version < 9 {
        tx.execute_batch(include_str!("host.sql"))?;
    }
    tx.commit()?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(conn)
}

#[derive(Clone)]
pub struct Db(pub Arc<Mutex<Connection>>);

impl Db {
    // Never hold a SQLite transaction over network or streaming I/O.
    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = db.lock().map_err(|_| INTERNAL)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let result = f(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await
        .map_err(|_| INTERNAL)?
    }
}

pub fn rows<T>(
    db: &Connection,
    sql: &str,
    args: impl Params,
    f: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    db.prepare(sql)?.query_map(args, f)?.collect()
}

pub fn audit(
    db: &Connection,
    actor: &str,
    action: &str,
    target: impl ToString,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO audit(actor,action,target) VALUES(?,?,?)",
        params![actor, action, target.to_string()],
    )?;
    Ok(())
}

pub fn in_space(db: &Connection, space: i64, member: &str) -> Result<()> {
    Ok(db.query_row(
        "SELECT 1 FROM participants WHERE space=? AND member=?",
        params![space, member],
        |_| Ok(()),
    )?)
}

pub fn prior(db: &Connection, member: &str, key: &str, hash: &str) -> Result<Option<Value>> {
    if !(8..=100).contains(&key.len()) {
        return Err(BAD);
    }
    let prior = db
        .query_row(
            "SELECT fingerprint,response FROM requests WHERE member=? AND key=?",
            [member, key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((old, response)) = prior {
        if old != hash {
            return Err(Error(StatusCode::CONFLICT, "key_reused"));
        }
        return Ok(Some(serde_json::from_str(&response)?));
    }
    Ok(None)
}

pub fn once(
    db: &Connection,
    member: &str,
    key: &str,
    data: impl serde::Serialize,
    apply: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    let hash = muster::digest(serde_json::to_vec(&data)?);
    if let Some(result) = prior(db, member, key, &hash)? {
        return Ok(result);
    }
    let result = apply()?;
    db.execute(
        "INSERT INTO requests VALUES(?,?,?,?)",
        params![member, key, hash, result.to_string()],
    )?;
    Ok(result)
}
