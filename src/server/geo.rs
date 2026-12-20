//! Approximate places for the board, resolved from the address a computer connects
//! from. Nothing is asked of the computer and nobody types a city in.
use std::{net::IpAddr, time::Duration};

use axum::http::HeaderMap;
use rusqlite::params;
use serde_json::{Value, json};

use super::{App, live::Change};

/// The address the local reverse proxy saw. Private and loopback addresses say nothing
/// about where a machine is.
fn public(h: &HeaderMap) -> Option<IpAddr> {
    let ip = h
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse::<IpAddr>().ok())?
        .to_canonical();
    let global = match ip {
        IpAddr::V4(v) => {
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || (v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64))
        }
        IpAddr::V6(v) => {
            !(v.is_loopback() || v.is_unspecified() || v.segments()[0] & 0xfe00 == 0xfc00)
                && v.segments()[0] & 0xffc0 != 0xfe80
        }
    };
    global.then_some(ip)
}

fn place(name: &Value, country: &Value, lat: &Value, lon: &Value) -> Option<Value> {
    let (lat, lon) = (lat.as_f64()?, lon.as_f64()?);
    let clean = |v: &Value| -> String {
        v.as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect()
    };
    let (city, country) = (clean(name), clean(country));
    let name = if city.is_empty() {
        country.clone()
    } else {
        city
    };
    if name.is_empty() || !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    // City level is all the board needs; do not keep anything finer.
    let round = |v: f64| (v * 10.0).round() / 10.0;
    Some(json!({"name":name,"country":country,"lat":round(lat),"lon":round(lon)}))
}

/// `None` asks about the address this server itself reaches the Internet from.
async fn lookup(app: &App, ip: Option<IpAddr>) -> Option<Value> {
    let ip = ip.map(|i| i.to_string()).unwrap_or_default();
    let get = async |url: String| -> Option<Value> {
        let res = app.geo.as_ref()?.get(url).send().await.ok()?;
        res.status().is_success().then_some(())?;
        serde_json::from_slice(&res.bytes().await.ok().filter(|b| b.len() < 8192)?).ok()
    };
    if let Some(v) = get(format!(
        "http://ip-api.com/json/{ip}?lang=zh-CN&fields=status,country,city,lat,lon"
    ))
    .await
        && let Some(p) = place(&v["city"], &v["country"], &v["lat"], &v["lon"])
    {
        return Some(p);
    }
    let v = get(format!("https://ipwho.is/{ip}")).await?;
    place(&v["city"], &v["country"], &v["latitude"], &v["longitude"])
}

pub fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

impl App {
    /// Called when a computer signs in or links. Looks the address up once per change.
    pub fn seen_from(&self, device: i64, h: &HeaderMap) {
        let Some(ip) = public(h).filter(|_| self.geo.is_some()) else {
            return;
        };
        let text = ip.to_string();
        {
            let Ok(mut known) = self.addresses.lock() else {
                return;
            };
            if known.get(&device) == Some(&text) {
                return;
            }
            known.insert(device, text.clone());
        }
        let app = self.clone();
        tokio::spawn(async move {
            let ip_text = text.clone();
            let settled = app
                .db
                .run(move |db| {
                    Ok(db.query_row(
                        "SELECT ip=?1 AND place<>'' FROM devices WHERE id=?2",
                        params![ip_text, device],
                        |r| r.get::<_, bool>(0),
                    )?)
                })
                .await;
            if !matches!(settled, Ok(false)) {
                return;
            }
            let Some(place) = lookup(&app, Some(ip)).await else {
                // Ask again the next time this computer connects.
                if let Ok(mut known) = app.addresses.lock() {
                    known.remove(&device);
                }
                return;
            };
            let stored = app
                .db
                .run(move |db| {
                    db.execute(
                        "UPDATE devices SET ip=?,place=? WHERE id=?",
                        params![text, place.to_string(), device],
                    )?;
                    Ok(())
                })
                .await;
            if stored.is_ok() {
                let _ = app.events.send(Change::Device(device));
            }
        });
    }
}

pub async fn locate_host(app: App) {
    for wait in [0, 60, 600] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if let Some(place) = lookup(&app, None).await {
            if let Ok(mut slot) = app.host_place.lock() {
                *slot = Some(place);
            }
            return;
        }
    }
}
