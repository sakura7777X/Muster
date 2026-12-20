use super::{
    App,
    auth::{Actor, actor},
    db::*,
    feed::key,
};
use axum::{
    Json,
    extract::{
        Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use muster::telemetry::{Metrics, Sampler};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::broadcast;

#[derive(Clone, Copy)]
pub enum Change {
    Space(i64),
    Device(i64),
    Drive(i64),
}
// SQLite assigns positive device IDs. The service itself is not an enrolled member.
const HOST: i64 = 0;
#[derive(Clone, Serialize)]
pub struct Sample {
    at: u64,
    #[serde(flatten)]
    value: Metrics,
}
#[derive(Default)]
pub struct Probe {
    last: Option<Sample>,
    history: VecDeque<Sample>,
    pong: u64,
}
impl Probe {
    fn record(&mut self, at: u64, value: Metrics) {
        let s = Sample { at, value };
        if self.history.back().is_some_and(|v| v.at / 60 == at / 60) {
            self.history.pop_back();
        }
        self.history.push_back(s.clone());
        while self.history.front().is_some_and(|v| v.at + 86400 <= at) || self.history.len() > 1440
        {
            self.history.pop_front();
        }
        self.last = Some(s);
    }
}
pub type Probes = HashMap<i64, Probe>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn presence(probes: &Probes, id: i64) -> Option<u64> {
    probes.get(&id)?.last.as_ref().map(|s| s.at)
}
fn visible(db: &Connection, who: &str, id: i64) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM devices d JOIN roster r ON d.member=r.member WHERE r.viewer=? AND d.id=? AND d.active=1)",params![who,id],|r|r.get(0))?)
}

pub async fn sample_host(app: App) {
    let mut sampler = match Sampler::new() {
        Ok(sampler) => sampler,
        Err(_) => {
            eprintln!("Host metrics unavailable");
            return;
        }
    };
    tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
    loop {
        let root = app.root.clone();
        let Ok((next, result)) = tokio::task::spawn_blocking(move || {
            let result = sampler.sample(&root);
            (sampler, result)
        })
        .await
        else {
            return;
        };
        sampler = next;
        let at = now();
        if let Ok(mut map) = app.probes.lock() {
            map.retain(|_, p| {
                p.pong + 45 > at || p.last.as_ref().is_some_and(|s| s.at + 86400 > at)
            });
            if let Ok(m) = result {
                map.entry(HOST).or_default().record(at, m);
            }
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

// One roster-scoped snapshot for the entire board. The detailed 24h histories
// are served separately, only when the user actually opens a machine.
pub async fn fleet(State(app): State<App>, h: HeaderMap) -> Data {
    app.db.run(move|db|{
        let me=super::auth::passive_actor(db,&h)?;
        let at=now();
        let map=app.probes.lock().map_err(|_|INTERNAL)?;
        let snapshot=|id:i64,allowed:bool|{
            let p=map.get(&id);
            let last=p.and_then(|p|p.last.as_ref()).filter(|s|allowed && s.at+86400>at);
            json!({"id":id,"connected":p.is_some_and(|p|p.pong+45>at),
                "readable":allowed,"last":last})
        };
        let items=rows(db,"SELECT d.id, d.member=?1 OR ?2 OR EXISTS(
            SELECT 1 FROM metric_grants g WHERE g.device=d.id AND g.requester=?1
            AND g.status='approved' AND g.expires>unixepoch())
            FROM devices d JOIN roster r ON d.member=r.member WHERE r.viewer=?1 AND d.active=1",
            params![me.name,me.owner],|r|Ok(snapshot(r.get(0)?,r.get(1)?)))?;
        let host=me.owner.then(||json!({"label":app.host_label,"city":app.host_city,"sample":snapshot(HOST,true)}));
        Ok(Json(json!({"at":at,"host":host,"items":items})))
    }).await
}
pub async fn socket(
    State(app): State<App>,
    h: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    if h.contains_key("cookie") && h.get("origin").is_none_or(|o| o != app.origin.as_str()) {
        return Err(AUTH);
    }
    let headers = h.clone();
    let id = app
        .db
        .run(move |db| Ok(actor(db, &headers)?.device))
        .await?;
    let slot = app.sockets.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let rx = app.events.subscribe();
    Ok(upgrade
        .max_frame_size(512)
        .max_message_size(512)
        .on_upgrade(move |ws| async move {
            let _slot = slot;
            listen(app, h, rx, ws, id).await;
        })
        .into_response())
}
async fn listen(
    app: App,
    h: HeaderMap,
    mut events: broadcast::Receiver<Change>,
    mut ws: WebSocket,
    id: i64,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(20));
    loop {
        let event = tokio::select! {
            _=tick.tick()=>None,
            evt=events.recv()=>match evt{Ok(e)=>Some(e),Err(_)=>break},
            frame=ws.recv()=>match frame{
                Some(Ok(Message::Pong(_)))=>{
                    if let Ok(mut map)=app.probes.lock(){map.entry(id).or_default().pong=now();}
                    continue
                },
                Some(Ok(Message::Ping(_)))=>continue,
                _=>break
            },
        };
        let headers = h.clone();
        let ok = app
            .db
            .run(move |db| {
                let me = super::auth::passive_actor(db, &headers)?;
                match event {
                    Some(Change::Space(id) | Change::Drive(id)) => Ok(db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM participants WHERE space=? AND member=?)",
                        params![id, me.name],
                        |r| r.get(0),
                    )?),
                    Some(Change::Device(id)) => visible(db, &me.name, id),
                    None => Ok(true),
                }
            })
            .await;
        match ok {
            Ok(false) => continue,
            Err(_) => break,
            _ => {}
        }
        let msg = match event {
            None => Message::Ping(Default::default()),
            Some(Change::Space(_)) => Message::Text("workspace".into()),
            Some(Change::Device(_)) => Message::Text("devices".into()),
            Some(Change::Drive(_)) => Message::Text("drive".into()),
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), ws.send(msg)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
}
pub async fn report(State(app): State<App>, h: HeaderMap, Json(m): Json<Metrics>) -> Data {
    if !m.cpu.is_finite() || !(0.0..=100.0).contains(&m.cpu) || m.mem_used > m.mem_total {
        return Err(BAD);
    }
    let device = app
        .db
        .run(move |db| {
            let me = super::auth::passive_actor(db, &h)?;
            if me.browser || me.desktop {
                return Err(MISSING);
            }
            Ok(me.device)
        })
        .await?;
    let at = now();
    let mut map = app.probes.lock().map_err(|_| INTERNAL)?;
    let p = map.entry(device).or_default();
    if p.last.as_ref().is_some_and(|s| s.at + 5 > at) {
        return Err(BUSY);
    }
    p.record(at, m);
    Ok(Json(json!({"accepted":true})))
}
pub async fn metrics(State(app): State<App>, h: HeaderMap, Path(id): Path<i64>) -> Data {
    app.db.clone().run(move|db|{
        let me=actor(db,&h)?;
        if id==HOST {
            if !me.owner{return Err(MISSING);}
        } else {
            if !visible(db,&me.name,id)?{return Err(MISSING);}
            let allowed:bool=db.query_row("SELECT d.member=?1 OR ?3 OR EXISTS(SELECT 1 FROM metric_grants WHERE device=?2 AND requester=?1 AND status='approved' AND expires>unixepoch()) FROM devices d WHERE id=?2",params![me.name,id,me.owner],|r|r.get(0))?;
            if !allowed{return Err(MISSING);}
        }
        let map=app.probes.lock().map_err(|_|INTERNAL)?;
        let p=map.get(&id).filter(|p|p.last.as_ref().is_some_and(|s|s.at+86400>now()));
        Ok(Json(json!({"last":p.and_then(|p|p.last.as_ref()),"history":p.map(|p|p.history.iter().filter(|s|s.at+86400>now()).collect::<Vec<_>>()).unwrap_or_default()})))
    }).await
}
#[derive(Serialize, Deserialize)]
pub struct RequestGrant {
    device: i64,
    reason: String,
    minutes: u32,
}
pub async fn request_grant(
    State(app): State<App>,
    h: HeaderMap,
    Json(q): Json<RequestGrant>,
) -> Data {
    if q.reason.trim().is_empty() || q.reason.len() > 500 || !(1..=1440).contains(&q.minutes) {
        return Err(BAD);
    }
    let device = q.device;
    let v=app.db.run(move|db|{
        let me=actor(db,&h)?;
        if matches!(me.role.as_str(),"restricted"|"dropzone")||!visible(db,&me.name,q.device)?{return Err(MISSING);}
        // Do not disclose a requester to a target whose own roster excludes it.
        db.query_row("SELECT 1 FROM devices d JOIN roster r ON d.member=r.viewer WHERE d.id=? AND r.member=? AND d.member<>r.member",params![q.device,me.name],|_|Ok(()))?;
        let result=once(db,&me.name,key(&h)?,("metrics",&q),||{
            if db.query_row("SELECT count(*) FROM metric_grants WHERE requester=? AND status='pending' AND expires>unixepoch()",[&me.name],|r|r.get::<_,i64>(0))?>=12{return Err(BUSY);}
            db.execute("INSERT INTO metric_grants(requester,device,reason,expires) VALUES(?,?,?,unixepoch()+?)",params![me.name,q.device,q.reason,q.minutes*60])?;
            let id=db.last_insert_rowid();audit(db,&me.name,"request_metrics",id)?;Ok(json!({"id":id}))
        })?;Ok(Json(result))
    }).await?;
    let _ = app.events.send(Change::Device(device));
    Ok(v)
}
pub async fn grants(State(app): State<App>, h: HeaderMap) -> Data {
    app.db.run(move|db|{let me=actor(db,&h)?;
        let items=rows(db,"SELECT g.id,g.requester,g.device,g.reason,g.status,g.expires,d.member FROM metric_grants g JOIN devices d ON d.id=g.device JOIN roster r ON r.viewer=?1 AND r.member=CASE WHEN g.requester=?1 THEN d.member ELSE g.requester END WHERE (g.requester=?1 OR d.member=?1) AND d.active=1 AND g.expires>unixepoch() ORDER BY g.id DESC LIMIT 100",[me.name],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"requester":r.get::<_,String>(1)?,"device":r.get::<_,i64>(2)?,"reason":r.get::<_,String>(3)?,"status":r.get::<_,String>(4)?,"expires":r.get::<_,i64>(5)?,"target":r.get::<_,String>(6)?})))?;
        Ok(Json(json!({"items":items})))
    }).await
}
pub async fn decide(
    State(app): State<App>,
    h: HeaderMap,
    Path((id, op)): Path<(i64, String)>,
) -> Data {
    let status = match op.as_str() {
        "approve" => "approved",
        "deny" => "denied",
        "revoke" => "revoked",
        _ => return Err(BAD),
    };
    let device=app.db.run(move|db|{
        let Actor{name,..}=actor(db,&h)?;
        let device=db.query_row("SELECT d.id FROM devices d JOIN metric_grants g ON d.id=g.device JOIN roster r ON r.viewer=d.member AND r.member=g.requester WHERE g.id=? AND d.member=? AND d.active=1 AND g.expires>unixepoch() AND (g.status='pending' OR (g.status='approved' AND ?='revoked'))",params![id,name,status],|r|r.get::<_,i64>(0))?;
        db.execute("UPDATE metric_grants SET status=? WHERE id=?",params![status,id])?;audit(db,&name,status,id)?;Ok(device)
    }).await?;
    let _ = app.events.send(Change::Device(device));
    Ok(Json(json!({"id":id,"status":status})))
}
