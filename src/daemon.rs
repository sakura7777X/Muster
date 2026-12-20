//! The background service of one machine. It dials out to the workspace over
//! HTTPS, reports that it is alive, and serves remote sessions only as far as
//! this machine's own switches and locally recorded approvals allow.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use muster::{
    Identity, VERSION,
    policy::{Approvals, LocalPolicy, Remote, covers, now, scope_of},
    session_input,
    telemetry::Sampler,
    verify,
};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

use super::{
    Api,
    remote::{dial, text},
    request, serve, updater,
};

/// Exit status that asks the `muster managed` supervisor to start the new release.
pub const RESTART: i32 = 75;

#[derive(Deserialize)]
struct From {
    member: String,
    device: i64,
    #[serde(default)]
    label: String,
}
#[derive(Deserialize)]
struct Open {
    session: String,
    kind: String,
    #[serde(default)]
    args: Value,
    from: From,
    #[serde(default)]
    grant: Option<i64>,
    #[serde(default)]
    signature: Option<String>,
}

struct Live {
    scope: &'static str,
    member: String,
    grant: Option<i64>,
    stop: oneshot::Sender<()>,
}

pub struct Shared {
    pub home: PathBuf,
    http: Client,
    site: String,
    device: i64,
    sessions: Mutex<HashMap<String, Live>>,
    pub runs: Mutex<HashMap<String, serve::Run>>,
    api: tokio::sync::Mutex<Option<(Arc<Api>, Instant)>>,
}

impl Shared {
    /// CLI sessions last 15 minutes; long-lived sockets only need one at their handshake.
    pub async fn api(&self) -> Result<Arc<Api>> {
        let mut slot = self.api.lock().await;
        if let Some((api, at)) = slot.as_ref()
            && at.elapsed() < Duration::from_secs(600)
        {
            return Ok(api.clone());
        }
        let api = Arc::new(
            Api::connect(self.http.clone(), &self.home.join("identity.json"), None).await?,
        );
        *slot = Some((api.clone(), Instant::now()));
        Ok(api)
    }
    fn count(&self) -> usize {
        self.sessions.lock().map(|s| s.len()).unwrap_or_default()
    }
}

/// The last word on every session. `Err` carries the reason shown to the requester.
fn permit(
    policy: &LocalPolicy,
    approvals: &Approvals,
    site: &str,
    device: i64,
    o: &Open,
) -> std::result::Result<&'static str, &'static str> {
    let scope = scope_of(&o.kind).ok_or("unsupported")?;
    match scope {
        "view" if policy.share_metrics => Ok(scope),
        "view" => Err("sharing_off"),
        "files" if !policy.files => Err("files_off"),
        "files"
            if !policy.files_members.is_empty()
                && !policy.files_members.contains(&o.from.member) =>
        {
            Err("not_listed")
        }
        "files" => Ok(scope),
        _ if policy.remote == Remote::Off => Err("remote_off"),
        _ => match o.grant {
            // An approval counts only if this machine recorded it, for this member and this
            // requesting computer, and that computer signed exactly this session.
            Some(id) => match approvals.find(id) {
                Some(g) => {
                    let input = session_input(site, &o.session, id, device, &o.kind, &o.args);
                    if g.requester == o.from.member
                        && covers(&g.scope, scope)
                        && g.expires > now()
                        && g.device == o.from.device
                        && o.signature
                            .as_deref()
                            .is_some_and(|s| verify(&g.key, &input, s))
                    {
                        Ok(scope)
                    } else {
                        Err("bad_signature")
                    }
                }
                // An unattended machine takes approvals given in the workspace.
                None if policy.remote == Remote::Managed => Ok(scope),
                None => Err("local_approval_required"),
            },
            None if policy.remote == Remote::Managed => Ok(scope),
            None => Err("local_approval_required"),
        },
    }
}

/// Applied every second, so a switch thrown on this machine cuts sessions already open.
fn enforce(shared: &Shared, policy: &LocalPolicy, approvals: &Approvals) {
    let Ok(mut sessions) = shared.sessions.lock() else {
        return;
    };
    let doomed: Vec<String> = sessions
        .iter()
        .filter(|(_, s)| match s.scope {
            "view" => !policy.share_metrics,
            "files" => {
                !policy.files
                    || (!policy.files_members.is_empty()
                        && !policy.files_members.contains(&s.member))
            }
            _ => match s.grant {
                _ if policy.remote == Remote::Off => true,
                _ if policy.remote == Remote::Managed => false,
                Some(id) => approvals.find(id).is_none(),
                None => true,
            },
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in doomed {
        if let Some(s) = sessions.remove(&id) {
            let _ = s.stop.send(());
        }
    }
}

fn begin(shared: &Arc<Shared>, o: Open, scope: &'static str, policy: LocalPolicy) {
    let (stop, stopped) = oneshot::channel();
    let id = o.session.clone();
    if let Ok(mut sessions) = shared.sessions.lock() {
        sessions.insert(
            id.clone(),
            Live {
                scope,
                member: o.from.member.clone(),
                grant: o.grant,
                stop,
            },
        );
    }
    let shared = shared.clone();
    tokio::spawn(async move {
        let work = async {
            let api = shared.api().await?;
            let ws = dial(
                &format!("{}/remote/accept/{}", api.base, o.session),
                &api.token,
            )
            .await?;
            eprintln!(
                "{} session for {} ({})",
                o.kind, o.from.member, o.from.label
            );
            serve::session(&shared, &policy, &o.kind, o.args, &o.from.member, ws).await
        };
        tokio::select! {
            r = work => if let Err(e) = r { eprintln!("Session ended: {e:#}") },
            _ = stopped => eprintln!("Session cut by this machine's policy"),
        }
        if let Ok(mut sessions) = shared.sessions.lock() {
            sessions.remove(&id);
        }
    });
}

async fn link(shared: &Arc<Shared>, pending: &mut Option<Value>) -> Result<()> {
    let api = shared.api().await?;
    let ws = dial(&format!("{}/link", api.base), &api.token).await?;
    let (mut tx, mut rx) = ws.split();
    let managed = std::env::var_os("MUSTER_MANAGED").is_some();
    // Reaching the workspace is what proves a freshly installed release works.
    updater::confirm(&shared.home);
    eprintln!("Linked to {}", shared.site);
    let mut sampler: Option<Sampler> = None;
    let mut reported = Value::Null;
    let mut every = tokio::time::interval(Duration::from_secs(1));
    let (mut n, mut heard) = (0u64, Instant::now());
    loop {
        tokio::select! {
            _ = every.tick() => {
                n += 1;
                ensure!(heard.elapsed() < Duration::from_secs(75), "The server went quiet");
                // An unreadable policy file means everything is off.
                let policy = LocalPolicy::read(&shared.home).unwrap_or_default();
                let state = json!({"t":"state","version":VERSION,"platform":muster::platform(),
                    "policy":policy.summary(),"managed":managed,"sessions":shared.count()});
                if state != reported {
                    tx.send(text(state.clone())).await?;
                    reported = state;
                }
                let flag = shared.home.join("cutoff.pending");
                if flag.exists() {
                    tx.send(text(json!({"t":"cutoff"}))).await?;
                    let _ = std::fs::remove_file(flag);
                }
                if !policy.share_metrics {
                    sampler = None;
                } else if n % 15 == 1 {
                    sampler = sampler.or(Sampler::new().ok());
                } else if n % 15 == 2 && let Some(s) = sampler.as_mut() && let Ok(sample) = s.sample(&shared.home) {
                    tx.send(text(json!({"t":"metrics","sample":sample}))).await?;
                }
                if n.is_multiple_of(25) {
                    tx.send(Message::Ping(Default::default())).await?;
                }
                // Never replace the program under a running command, terminal or tunnel.
                if managed && shared.count() == 0 && pending.as_ref().is_some_and(|o| o["auto"] == true) {
                    let offer = pending.take().unwrap_or_default();
                    match updater::install(&shared.home, &*shared.api().await?, &offer).await {
                        Ok(true) => return Ok(()),
                        Ok(false) => {}
                        Err(e) => eprintln!("Update not installed: {e:#}"),
                    }
                }
            }
            frame = rx.next() => {
                heard = Instant::now();
                let t = match frame {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | None => bail!("The server closed the link"),
                    Some(Err(e)) => return Err(e.into()),
                    _ => continue,
                };
                let v: Value = serde_json::from_str(&t)?;
                match v["t"].as_str() {
                    Some("open") => {
                        let Ok(o) = serde_json::from_value::<Open>(v) else { continue };
                        let policy = LocalPolicy::read(&shared.home).unwrap_or_default();
                        let approvals = Approvals::read(&shared.home).unwrap_or_default();
                        match permit(&policy, &approvals, &shared.site, shared.device, &o) {
                            Ok(scope) => begin(shared, o, scope, policy),
                            Err(reason) => {
                                eprintln!("Refused {} from {}: {reason}", o.kind, o.from.member);
                                tx.send(text(json!({"t":"reject","session":o.session,"reason":reason}))).await?;
                            }
                        }
                    }
                    Some("revoke") => {
                        let mut approvals = Approvals::read(&shared.home).unwrap_or_default();
                        match v["grant"].as_i64() {
                            Some(id) => approvals.0.retain(|g| g.id != id),
                            None => approvals.0.clear(),
                        }
                        approvals.save(&shared.home)?;
                        if v["all"] == true {
                            // The owner closed this machine from elsewhere: drop everything open.
                            enforce(shared, &LocalPolicy::default(), &approvals);
                        }
                    }
                    Some("update") => *pending = Some(v),
                    _ => {}
                }
            }
        }
    }
}

async fn report_once(home: &Path, http: Client) -> Result<()> {
    ensure!(
        LocalPolicy::read(home)?.share_metrics,
        "Resource sharing is off; enable locally with `muster policy metrics on`"
    );
    let api = Api::connect(http, &home.join("identity.json"), None).await?;
    let mut sampler = Sampler::new()?;
    tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
    let metrics = sampler.sample(home)?;
    request(
        api.post("probe")
            .timeout(Duration::from_secs(8))
            .json(&metrics),
    )
    .await?;
    Ok(())
}

/// Returns the process exit status: `RESTART` after installing a new release.
pub async fn run(home: &Path, http: Client, once: bool) -> Result<i32> {
    if once {
        report_once(home, http).await?;
        return Ok(0);
    }
    let id = Identity::read(home).context("Run muster enroll first")?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("daemon.lock"))?;
    lock.try_lock()
        .context("The background service is already running for this identity")?;
    std::fs::write(home.join("daemon.pid"), std::process::id().to_string())?;
    let shared = Arc::new(Shared {
        home: home.to_owned(),
        http,
        site: muster::site_url(&id.server)?,
        device: id.device,
        sessions: Default::default(),
        runs: Default::default(),
        api: Default::default(),
    });
    drop(id);
    // Independent of the link: a switch thrown here cuts sessions even while offline.
    let watch = shared.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let policy = LocalPolicy::read(&watch.home).unwrap_or_default();
            enforce(
                &watch,
                &policy,
                &Approvals::read(&watch.home).unwrap_or_default(),
            );
        }
    });
    let (mut backoff, mut pending) = (2u64, None);
    loop {
        let started = Instant::now();
        match link(&shared, &mut pending).await {
            Ok(()) => return Ok(RESTART),
            Err(e) => eprintln!("Not linked: {e:#}"),
        }
        // Sessions outlive a dropped link only as long as the switches still allow them.
        if started.elapsed() > Duration::from_secs(30) {
            backoff = 2;
        }
        let jitter = uuid::Uuid::new_v4().as_u128() % 1000;
        tokio::time::sleep(Duration::from_millis(backoff * 1000 + jitter as u64)).await;
        backoff = (backoff * 2).min(60);
    }
}
