//! Signed releases hosted for enrolled machines, and the rollouts that point
//! machines at them. The server cannot forge a release: every machine verifies
//! the publisher's signature against a key it pinned out of band.
use std::path::{Path as FsPath, PathBuf};

use anyhow::{Context, ensure};
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use muster::release::{MAX_BINARY, Manifest, read_small};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::io::ReaderStream;

use super::{App, auth::actor, db::*};

fn payload(root: &FsPath, platform: &str, artifact: &str, sequence: i64) -> PathBuf {
    root.join("releases")
        .join(format!("{platform}-{artifact}-{sequence}.bin"))
}
fn word(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

/// The newest rolled-out release that exists for this machine's platform.
pub fn desired(
    db: &Connection,
    device: i64,
    artifact: &str,
    platform: &str,
) -> Result<Option<(i64, String, bool)>> {
    Ok(db
        .query_row(
            "SELECT r.sequence,r.version,m.role<>'owner' FROM devices d JOIN members m ON m.name=d.member
             JOIN releases r ON r.platform=?2 AND r.artifact=?3
             JOIN rollouts o ON o.sequence=r.sequence AND (o.device=d.id OR (o.device IS NULL
                AND (o.role IS NULL OR o.role=m.role)))
             WHERE d.id=?1 AND d.active=1 ORDER BY r.sequence DESC LIMIT 1",
            params![device, platform, artifact],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

/// `auto` is false on the owner's machines: they only ever update after a local confirmation.
pub fn offer(
    db: &Connection,
    device: i64,
    artifact: &str,
    platform: &str,
    version: &str,
) -> Result<Option<Value>> {
    Ok(desired(db, device, artifact, platform)?
        .filter(|(_, wanted, _)| wanted != version)
        .map(|(sequence, version, auto)| {
            json!({"t":"update","sequence":sequence,"version":version,"auto":auto,
                "artifact":artifact,"platform":platform})
        }))
}

#[derive(Deserialize)]
pub struct Probe {
    artifact: String,
    platform: String,
    version: String,
}
pub async fn check(State(app): State<App>, h: HeaderMap, Query(q): Query<Probe>) -> Data {
    app.db
        .run(move |db| {
            let me = actor(db, &h)?;
            let offer = offer(db, me.device, &q.artifact, &q.platform, &q.version)?;
            Ok(Json(json!({"update":offer})))
        })
        .await
}

pub async fn fetch(
    State(app): State<App>,
    h: HeaderMap,
    Path((platform, artifact, sequence, file)): Path<(String, String, i64, String)>,
) -> Result<Response> {
    if !word(&platform) || !word(&artifact) {
        return Err(MISSING);
    }
    let (p, a) = (platform.clone(), artifact.clone());
    let (manifest, signature, size): (Vec<u8>, Vec<u8>, i64) = app
        .db
        .run(move |db| {
            actor(db, &h)?;
            Ok(db.query_row(
                "SELECT manifest,signature,size FROM releases WHERE platform=? AND artifact=? AND sequence=?",
                params![p, a, sequence],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .await?;
    Ok(match file.as_str() {
        "release.json" => manifest.into_response(),
        "release.sig" => signature.into_response(),
        "muster.bin" => {
            let file =
                tokio::fs::File::open(payload(&app.root, &platform, &artifact, sequence)).await?;
            (
                [(header::CONTENT_LENGTH, size.to_string())],
                Body::from_stream(ReaderStream::new(file)),
            )
                .into_response()
        }
        _ => return Err(MISSING),
    })
}

pub fn catalog(db: &Connection) -> Result<Value> {
    let releases = rows(
        db,
        "SELECT platform,artifact,sequence,version,size,added FROM releases ORDER BY sequence DESC,platform LIMIT 60",
        [],
        |r| {
            Ok(
                json!({"platform":r.get::<_,String>(0)?,"artifact":r.get::<_,String>(1)?,
                "sequence":r.get::<_,i64>(2)?,"version":r.get::<_,String>(3)?,
                "size":r.get::<_,i64>(4)?,"added":r.get::<_,i64>(5)?}),
            )
        },
    )?;
    let rollouts = rows(
        db,
        "SELECT sequence,role,device,actor,at FROM rollouts ORDER BY id DESC LIMIT 40",
        [],
        |r| {
            Ok(
                json!({"sequence":r.get::<_,i64>(0)?,"role":r.get::<_,Option<String>>(1)?,
                "device":r.get::<_,Option<i64>>(2)?,"actor":r.get::<_,String>(3)?,"at":r.get::<_,i64>(4)?}),
            )
        },
    )?;
    Ok(json!({"releases":releases,"rollouts":rollouts}))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rollout {
    pub sequence: i64,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub device: Option<i64>,
}

/// Returns the machines to notify now; the rest learn when they next connect.
pub fn roll_out(db: &Connection, actor: &str, q: &Rollout) -> Result<Vec<(i64, Value)>> {
    if q.role
        .as_deref()
        .is_some_and(|r| !matches!(r, "owner" | "chief" | "agent" | "restricted" | "dropzone"))
        || (q.role.is_some() && q.device.is_some())
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM releases WHERE sequence=?)",
            [q.sequence],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(BAD);
    }
    db.execute(
        "INSERT INTO rollouts(sequence,role,device,actor) VALUES(?,?,?,?)",
        params![q.sequence, q.role, q.device, actor],
    )?;
    audit(
        db,
        actor,
        "rollout",
        format!("{}:{}", q.sequence, q.role.as_deref().unwrap_or("all")),
    )?;
    let mut notify = vec![];
    for (id, platform, version) in rows(
        db,
        "SELECT id,platform,version FROM devices WHERE active=1 AND kind='cli' AND platform<>''",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )? {
        if let Some(frame) = offer(db, id, "cli", &platform, &version)? {
            notify.push((id, frame));
        }
    }
    Ok(notify)
}

/// Host a bundle produced by `muster-release publish`. Run on the server itself.
pub fn add(db: &Connection, root: &FsPath, bundle: &FsPath) -> anyhow::Result<()> {
    let manifest = read_small(&bundle.join("release.json"), 8192)?;
    let signature = read_small(&bundle.join("release.sig"), 256)?;
    let m: Manifest = serde_json::from_slice(&manifest).context("Invalid release.json")?;
    let (platform, artifact) = (format!("{}-{}", m.os, m.arch), m.artifact.as_str());
    let artifact = if artifact.is_empty() { "cli" } else { artifact };
    let source = bundle.join("muster.bin");
    ensure!(
        word(&platform)
            && matches!(artifact, "cli" | "desktop")
            && m.sequence > 0
            && m.size <= MAX_BINARY
            && source.metadata()?.len() == m.size
            && muster::file_digest(&source)? == m.sha256,
        "Bundle does not match its manifest"
    );
    muster::private_dir(&root.join("releases"))?;
    let dest = payload(root, &platform, artifact, m.sequence as i64);
    ensure!(
        !dest.exists(),
        "This sequence is already hosted for {platform}"
    );
    std::fs::copy(&source, &dest)?;
    db.execute(
        "INSERT INTO releases(platform,artifact,sequence,version,size,sha256,manifest,signature)
         VALUES(?,?,?,?,?,?,?,?)",
        params![
            platform,
            artifact,
            m.sequence as i64,
            m.version,
            m.size as i64,
            m.sha256,
            manifest,
            signature
        ],
    )?;
    audit(
        db,
        "local",
        "host_release",
        format!("{platform}:{artifact}:{}", m.sequence),
    )?;
    println!(
        "Hosted {artifact} {} (sequence {}) for {platform}",
        m.version, m.sequence
    );
    Ok(())
}
