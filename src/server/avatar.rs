use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{App, auth::actor, db::*, feed::key, live::Change};

const SIDE: u32 = 160;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Edit {
    Pixels(String),
    Reset,
}

// Accept only a fixed-size raster. The server never decodes uploaded image
// formats, stores EXIF data or serves the original file to another client.
fn encode(pixels: &str) -> Result<Vec<u8>> {
    let rgba = STANDARD.decode(pixels).map_err(|_| BAD)?;
    if rgba.len() != (SIDE * SIDE * 4) as usize {
        return Err(BAD);
    }
    let mut image = Vec::new();
    let mut encoder = png::Encoder::new(&mut image, SIDE, SIDE);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|_| INTERNAL)?;
    writer.write_image_data(&rgba).map_err(|_| INTERNAL)?;
    writer.finish().map_err(|_| INTERNAL)?;
    Ok(image)
}

pub async fn save(State(app): State<App>, h: HeaderMap, Json(edit): Json<Edit>) -> Data {
    let (device, result) = app.db.run(move |db| {
        let me = actor(db, &h)?;
        let pixels = match edit {
            Edit::Pixels(p) => Some(p),
            Edit::Reset => None,
        };
        let result = once(db, &me.name, key(&h)?, ("avatar", &pixels), || {
            let revision = if let Some(raw) = &pixels {
                let image = encode(raw)?;
                let rev = Uuid::new_v4().to_string();
                db.execute(
                    "INSERT INTO avatars(member,revision,image) VALUES(?,?,?)
                     ON CONFLICT(member) DO UPDATE SET revision=excluded.revision,image=excluded.image",
                    params![me.name, rev, image],
                )?;
                Some(rev)
            } else {
                db.execute("DELETE FROM avatars WHERE member=?", [&me.name])?;
                None
            };
            audit(db, &me.name, "avatar", me.device)?;
            Ok(json!({"revision":revision}))
        })?;
        Ok((me.device, result))
    }).await?;
    let _ = app.events.send(Change::Device(device));
    Ok(Json(result))
}

/// The owner dresses any computer of the workspace, as with its name and note.
pub async fn device(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(edit): Json<Edit>,
) -> Data {
    let result = app
        .db
        .run(move |db| {
            let me = actor(db, &h)?;
            if !me.owner {
                return Err(MISSING);
            }
            let pixels = match edit {
                Edit::Pixels(p) => Some(p),
                Edit::Reset => None,
            };
            once(db, &me.name, key(&h)?, ("device_avatar", id, &pixels), || {
                db.query_row("SELECT 1 FROM devices WHERE id=? AND active=1", [id], |_| {
                    Ok(())
                })?;
                let revision = if let Some(raw) = &pixels {
                    let image = encode(raw)?;
                    let rev = Uuid::new_v4().to_string();
                    db.execute(
                        "INSERT INTO device_avatars(device,revision,image) VALUES(?,?,?)
                         ON CONFLICT(device) DO UPDATE SET revision=excluded.revision,image=excluded.image",
                        params![id, rev, image],
                    )?;
                    Some(rev)
                } else {
                    db.execute("DELETE FROM device_avatars WHERE device=?", [id])?;
                    None
                };
                audit(db, &me.name, "device_avatar", id)?;
                Ok(json!({"revision":revision}))
            })
        })
        .await?;
    let _ = app.events.send(Change::Device(id));
    Ok(Json(result))
}

pub async fn read(
    State(app): State<App>,
    h: HeaderMap,
    Path(revision): Path<Uuid>,
) -> Result<Response> {
    let image = app
        .db
        .run(move |db| {
            let me = super::auth::passive_actor(db, &h)?;
            Ok(db.query_row(
                "SELECT a.image FROM avatars a JOIN roster r ON a.member=r.member
                 WHERE r.viewer=?1 AND a.revision=?2
                 UNION ALL SELECT a.image FROM device_avatars a JOIN devices d ON d.id=a.device
                 JOIN roster r ON d.member=r.member WHERE r.viewer=?1 AND a.revision=?2",
                params![me.name, revision.to_string()],
                |r| r.get::<_, Vec<u8>>(0),
            )?)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], image).into_response())
}
