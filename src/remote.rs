//! The controlling side of a remote session: commands, terminals, SSH tunnels,
//! a read-only process list and the other machine's shared folder.
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::OnceLock,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use muster::{Identity, policy::scope_of, session_input};
use reqwest::{Client, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        protocol::{Role, WebSocketConfig},
    },
};
use uuid::Uuid;

use super::{Api, number, request};

pub type Socket = WebSocketStream<reqwest::Upgraded>;

/// Upgrades travel over the same HTTPS port and system proxy as every other request.
fn sockets() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .http1_only()
            .build()
            .expect("TLS backend")
    })
}

pub async fn dial(url: &str, token: &str) -> Result<Socket> {
    let key = STANDARD.encode(Uuid::new_v4().as_bytes());
    let res = tokio::time::timeout(
        Duration::from_secs(25),
        sockets()
            .get(url)
            .bearer_auth(token)
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", key)
            .send(),
    )
    .await
    .context("Server did not answer")??;
    if res.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS {
        let status = res.status();
        let error = res.json::<Value>().await.unwrap_or_default();
        bail!("{status}: {}", error["error"]);
    }
    // No frame in the protocol comes near this; a server cannot make a client buffer more.
    let limits = WebSocketConfig::default()
        .max_message_size(Some(2 << 20))
        .max_frame_size(Some(2 << 20));
    Ok(WebSocketStream::from_raw_socket(res.upgrade().await?, Role::Client, Some(limits)).await)
}

pub fn text(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

fn explain(reason: &str, device: i64, scope: &str) -> String {
    match reason {
        "approval_required" | "local_approval_required" => format!(
            "This machine's owner has to approve first: muster access request {device} --scope {scope} --reason \"...\""
        ),
        "offline" | "no_answer" => "The machine's background service is not connected".into(),
        "remote_off" => {
            "The machine does not accept commands or SSH (its local switch is off)".into()
        }
        "files_off" => "The machine's shared folder is switched off".into(),
        "sharing_off" => "The machine does not report resources or processes".into(),
        "not_listed" => "The machine only shares its folder with selected members".into(),
        "bad_signature" => "The approval belongs to another computer of yours".into(),
        "expired" => "The approval has expired".into(),
        "revoked" => "Access was withdrawn".into(),
        other => format!("Refused: {other}"),
    }
}

/// `muster-<name>`, a device id, a device name or a member with one connected computer.
pub async fn resolve(api: &Api, target: &str) -> Result<i64> {
    let target = target.strip_prefix("muster-").unwrap_or(target);
    if let Ok(id) = target.parse() {
        return Ok(id);
    }
    let slug = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect()
    };
    let wanted = slug(target);
    let me = request(api.get("me")).await?;
    let fleet = request(api.get("fleet")).await?;
    let linked = |id: i64| {
        fleet["items"]
            .as_array()
            .is_some_and(|f| f.iter().any(|d| d["id"] == id && d["linked"] == true))
    };
    let devices: Vec<&Value> = me["devices"]
        .as_array()
        .context("Missing devices")?
        .iter()
        .filter(|d| d["kind"] == "cli")
        .collect();
    let named = |keys: &[&str]| -> Vec<i64> {
        devices
            .iter()
            .filter(|d| {
                keys.iter()
                    .any(|k| d[*k].as_str().is_some_and(|s| slug(s) == wanted))
            })
            .filter_map(|d| d["id"].as_i64())
            .collect()
    };
    for keys in [&["label", "enrolled_label"][..], &["member"][..]] {
        let mut found = named(keys);
        if found.len() > 1 {
            found.retain(|id| linked(*id));
        }
        match found.len() {
            0 => continue,
            1 => return Ok(found[0]),
            _ => bail!("Several computers match {target}; use a device id from `muster devices`"),
        }
    }
    bail!("No computer named {target}; see `muster devices`")
}

/// Ask how we would be let in, sign if an approval is involved, and wait for the machine.
pub async fn open(api: &Api, device: i64, kind: &str, args: Value) -> Result<Socket> {
    let scope = scope_of(kind).context("Unsupported session")?;
    let route = request(
        api.get("access/route")
            .query(&[("device", device.to_string()), ("kind", kind.into())]),
    )
    .await
    .map_err(|e| {
        if e.to_string().contains("approval_required") {
            anyhow::anyhow!(explain("approval_required", device, scope))
        } else {
            e
        }
    })?;
    let session = Uuid::new_v4().to_string();
    let grant = route["grant"].as_i64();
    let signature = match grant {
        Some(id) if scope != "view" => Some(
            Identity::read(&api.home)?
                .sign(&session_input(&api.site, &session, id, device, kind, &args))?,
        ),
        _ => None,
    };
    let mut ws = dial(&format!("{}/remote/open", api.base), &api.token).await?;
    ws.send(text(
        json!({"session":session,"device":device,"kind":kind,"args":args,
        "grant":grant,"signature":signature}),
    ))
    .await?;
    match ws.next().await {
        Some(Ok(Message::Text(t))) => {
            let v: Value = serde_json::from_str(&t)?;
            ensure!(
                v["t"] == "ready",
                "{}",
                explain(v["reason"].as_str().unwrap_or("refused"), device, scope)
            );
            Ok(ws)
        }
        _ => bail!("Connection closed before the machine answered"),
    }
}

fn ended(v: &Value, device: i64) -> Result<()> {
    if let Some(reason) = v["muster"].as_str().and(v["reason"].as_str()) {
        bail!("{}", explain(reason, device, "exec"));
    }
    if let Some(error) = v["error"].as_str() {
        bail!("{}", explain(error, device, "exec"));
    }
    Ok(())
}

/// Raw bytes both ways until either side ends; returns the closing JSON frame, if any.
pub async fn pump<R, W>(ws: Socket, mut rd: R, mut wr: W) -> Result<Option<Value>>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (mut tx, mut rx) = ws.split();
    let up = async {
        let mut buf = vec![0u8; 32768];
        let mut beat = tokio::time::interval(Duration::from_secs(25));
        loop {
            tokio::select! {
                n = rd.read(&mut buf) => {
                    let n = n?;
                    if n == 0 { break }
                    tx.send(Message::Binary(buf[..n].to_vec().into())).await?;
                }
                _ = beat.tick() => tx.send(Message::Ping(Default::default())).await?,
            }
        }
        anyhow::Ok(())
    };
    let down = async {
        while let Some(m) = rx.next().await {
            match m? {
                Message::Binary(b) => {
                    wr.write_all(&b).await?;
                    wr.flush().await?;
                }
                Message::Text(t) => return Ok(Some(serde_json::from_str(&t)?)),
                Message::Close(_) => break,
                _ => {}
            }
        }
        anyhow::Ok(None)
    };
    tokio::select! {
        r = up => r.map(|_| None),
        r = down => r,
    }
}

/// SSH `ProxyCommand`: nothing but tunnel bytes may reach stdout.
pub async fn proxy(api: &Api, device: i64) -> Result<()> {
    let ws = open(api, device, "tcp", json!({})).await?;
    if let Some(v) = pump(ws, tokio::io::stdin(), tokio::io::stdout()).await? {
        ended(&v, device)?;
    }
    Ok(())
}

pub async fn ask(api: &Api, device: i64, kind: &str, args: Value) -> Result<Value> {
    let mut ws = open(api, device, kind, args).await?;
    while let Some(m) = ws.next().await {
        if let Message::Text(t) = m? {
            let v: Value = serde_json::from_str(&t)?;
            ended(&v, device)?;
            return Ok(v);
        }
    }
    bail!("The machine closed the session without an answer")
}

pub struct Outcome {
    pub exit: Option<i64>,
    pub timed_out: bool,
    pub replayed: bool,
}

/// Runs one command. `sink` receives stdout (1) and stderr (2) as they arrive.
pub async fn exec(
    api: &Api,
    device: i64,
    args: Value,
    forward_stdin: bool,
    mut sink: impl FnMut(u8, &[u8]) -> Result<()>,
) -> Result<Outcome> {
    let ws = open(api, device, "exec", args).await?;
    let (mut tx, mut rx) = ws.split();
    let (input, mut typed) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
    if forward_stdin {
        std::thread::spawn(move || {
            let mut buf = [0u8; 16384];
            let mut stdin = std::io::stdin().lock();
            while let Ok(n) = stdin.read(&mut buf) {
                // An empty chunk tells the other side that input has ended.
                if input.blocking_send(buf[..n].to_vec()).is_err() || n == 0 {
                    break;
                }
            }
        });
    } else {
        tx.send(text(json!({"eof":true}))).await?;
    }
    let mut beat = tokio::time::interval(Duration::from_secs(25));
    let mut interrupts = 0;
    loop {
        tokio::select! {
            m = rx.next() => match m.context("The machine or the workspace closed the session before the command finished")?? {
                Message::Binary(b) if b.len() > 1 => sink(b[0], &b[1..])?,
                Message::Text(t) => {
                    let v: Value = serde_json::from_str(&t)?;
                    ended(&v, device)?;
                    return Ok(Outcome {
                        exit: v["exit"].as_i64(),
                        timed_out: v["timeout"] == true,
                        replayed: v["replayed"] == true,
                    });
                }
                Message::Close(_) => bail!("The machine or the workspace closed the session before the command finished"),
                _ => {}
            },
            Some(data) = typed.recv() => {
                if data.is_empty() {
                    tx.send(text(json!({"eof":true}))).await?;
                } else {
                    let mut frame = vec![0u8];
                    frame.extend(data);
                    tx.send(Message::Binary(frame.into())).await?;
                }
            }
            _ = tokio::signal::ctrl_c() => {
                interrupts += 1;
                ensure!(interrupts < 2, "Interrupted; the command may still be stopping");
                tx.send(text(json!({"signal":"int"}))).await?;
            }
            _ = beat.tick() => tx.send(Message::Ping(Default::default())).await?,
        }
    }
}

pub async fn ls(api: &Api, device: i64, path: &str) -> Result<Value> {
    ask(api, device, "ls", json!({"path":path})).await
}

pub async fn get(api: &Api, device: i64, path: &str, out: PathBuf) -> Result<Value> {
    let name = path.rsplit('/').next().unwrap_or_default();
    ensure!(muster::safe_component(name), "Name the file to fetch");
    let dest = if out.is_dir() { out.join(name) } else { out };
    ensure!(!dest.exists(), "Destination exists: {}", dest.display());
    let folder = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    let mut ws = open(api, device, "get", json!({"path":path})).await?;
    let (mut sha, mut size) = (Sha256::new(), 0u64);
    while let Some(m) = ws.next().await {
        match m? {
            Message::Binary(b) => {
                size += b.len() as u64;
                sha.update(&b);
                temp.write_all(&b)?;
            }
            Message::Text(t) => {
                let v: Value = serde_json::from_str(&t)?;
                ended(&v, device)?;
                if v["done"] != true {
                    continue;
                }
                let digest = hex::encode(sha.finalize());
                ensure!(
                    v["size"].as_u64() == Some(size) && v["sha256"] == digest.as_str(),
                    "Transfer does not match what the machine sent"
                );
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&dest)?;
                return Ok(json!({"path":dest,"size":size,"sha256":digest}));
            }
            _ => {}
        }
    }
    bail!("Transfer interrupted")
}

pub async fn put(api: &Api, device: i64, source: PathBuf, path: &str) -> Result<Value> {
    let meta = source.metadata()?;
    ensure!(meta.is_file(), "Expected a regular file");
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid filename")?;
    let path = if path.is_empty() || path.ends_with('/') {
        format!("{path}{name}")
    } else {
        path.to_owned()
    };
    let mut ws = open(api, device, "put", json!({"path":path,"size":meta.len()})).await?;
    let mut file = tokio::fs::File::open(&source).await?;
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 65536];
    let mut sent = 0u64;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        sent += n as u64;
        ws.send(Message::Binary(buf[..n].to_vec().into())).await?;
    }
    let digest = hex::encode(sha.finalize());
    ws.send(text(json!({"eof":true,"sha256":digest}))).await?;
    while let Some(m) = ws.next().await {
        if let Message::Text(t) = m? {
            let v: Value = serde_json::from_str(&t)?;
            ended(&v, device)?;
            ensure!(v["done"] == true, "The machine did not confirm the file");
            return Ok(json!({"path":path,"size":sent,"sha256":digest}));
        }
    }
    bail!("Transfer interrupted")
}

/// Sign an approval on the machine it concerns and remember it locally. The
/// background service honours the local record, not the server's word.
pub async fn approve(api: &Api, id: i64) -> Result<Value> {
    let list = request(api.get("access")).await?;
    let g = list["grants"]
        .as_array()
        .and_then(|a| a.iter().find(|g| g["id"] == id))
        .context("No such request")?;
    ensure!(g["status"] == "pending", "No such request");
    if g["device"] != api.device {
        ensure!(
            g["steward"] == true,
            "Approve on the machine the request is for: {}",
            g["device_label"]
        );
        // An unattended machine in `managed` mode is approved here, in the workspace.
        return request(api.post(&format!("access/grants/{id}/approve")))
            .await
            .with_context(|| {
                format!(
                    "{} is not in managed mode: approve on that machine",
                    g["device_label"]
                )
            });
    }
    let terms = muster::GrantTerms {
        id,
        target: api.device,
        requester: super::text(g, "requester")?.into(),
        requester_device: number(g, "from")?,
        key: super::text(g, "key")?.into(),
        scope: super::text(g, "scope")?.into(),
        expires: muster::policy::now() + number(g, "seconds")? as u64,
    };
    let signature = Identity::read(&api.home)?.sign(&terms.input(&api.site))?;
    let mut local = muster::policy::Approvals::read(&api.home)?;
    local.0.retain(|a| a.id != id);
    local.0.push(muster::policy::Approval {
        id,
        requester: terms.requester.clone(),
        device: terms.requester_device,
        key: terms.key.clone(),
        scope: terms.scope.clone(),
        expires: terms.expires,
    });
    local.save(&api.home)?;
    request(
        api.post(&format!("access/grants/{id}/approve"))
            .json(&json!({"expires":terms.expires,"signature":signature})),
    )
    .await
}

impl Outcome {
    /// Process exit status for `muster exec`: 124 after a timeout, as `timeout(1)` does.
    pub fn code(&self) -> i32 {
        match self.exit {
            Some(code) => code as i32,
            None if self.timed_out => 124,
            None => 1,
        }
    }
}

/// For scripts and agents: the whole result as one JSON value, output capped.
pub async fn capture(api: &Api, device: i64, call: Value) -> Result<Value> {
    const CAP: usize = 256 * 1024;
    let (mut out, mut err, mut truncated) = (Vec::new(), Vec::new(), false);
    let outcome = exec(api, device, call, false, |channel, data| {
        let buf = if channel == 1 { &mut out } else { &mut err };
        let room = CAP.saturating_sub(buf.len());
        truncated |= data.len() > room;
        buf.extend_from_slice(&data[..data.len().min(room)]);
        Ok(())
    })
    .await?;
    Ok(
        json!({"exit":outcome.code(),"timeout":outcome.timed_out,"replayed":outcome.replayed,
        "stdout":String::from_utf8_lossy(&out),"stderr":String::from_utf8_lossy(&err),
        "truncated":truncated}),
    )
}
