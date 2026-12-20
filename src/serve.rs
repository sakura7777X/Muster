//! What a machine does once it has let a session in.
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use muster::policy::LocalPolicy;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};
use tokio_tungstenite::tungstenite::Message;

use super::{
    daemon::Shared,
    remote::{Socket, pump, text},
};

pub async fn session(
    shared: &Shared,
    policy: &LocalPolicy,
    kind: &str,
    args: Value,
    member: &str,
    mut ws: Socket,
) -> Result<()> {
    let result = match kind {
        "ps" => {
            let list = tokio::task::spawn_blocking(processes).await?;
            ws.send(text(list)).await?;
            Ok(())
        }
        "tcp" => {
            // Only this machine's own SSH service; never another host or an arbitrary port.
            let port = policy.ssh_port.unwrap_or(22);
            match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                Ok(stream) => {
                    let (rd, wr) = stream.into_split();
                    return pump(ws, rd, wr).await.map(|_| ());
                }
                Err(_) => Err(anyhow::anyhow!("ssh_unavailable")),
            }
        }
        "exec" => return exec(shared, args, member, ws).await,
        "shell" => return shell(args, ws).await,
        "ls" | "get" | "put" => {
            let root = policy.shared().context("no_shared_folder")?;
            std::fs::create_dir_all(&root)?;
            match kind {
                "ls" => match list(&root, args["path"].as_str().unwrap_or_default()) {
                    Ok(v) => {
                        ws.send(text(v)).await?;
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
                "get" => send_file(&root, &args, &mut ws).await,
                _ => receive_file(&root, &args, &mut ws).await,
            }
        }
        _ => bail!("unsupported"),
    };
    if let Err(e) = &result {
        // Short machine-readable reasons; local paths never leave the machine.
        let reason = e.to_string();
        let reason = if reason.len() <= 40 && !reason.contains(['/', '\u{5c}', ' ']) {
            reason
        } else {
            "failed".into()
        };
        let _ = ws.send(text(json!({"error":reason}))).await;
    }
    let (mut tx, mut rx) = ws.split();
    hang_up(&mut tx, &mut rx).await;
    result
}

type Tx = futures_util::stream::SplitSink<Socket, Message>;
type Rx = futures_util::stream::SplitStream<Socket>;
/// Close and wait for the other side to acknowledge. Dropping a socket that still has
/// unread input resets the connection, which can discard the last frame we just sent.
async fn hang_up(tx: &mut Tx, rx: &mut Rx) {
    let _ = tx.close().await;
    let drained = async { while let Some(Ok(_)) = rx.next().await {} };
    let _ = tokio::time::timeout(Duration::from_secs(3), drained).await;
}

fn processes() -> Value {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut sys) = System::new() else {
        return json!({"error":"unavailable"});
    };
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(400)));
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    sys.refresh_memory();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    // Names and totals only: no command lines, paths or users.
    let mut all: Vec<_> = sys
        .processes()
        .values()
        .map(|p| {
            (
                p.pid().as_u32(),
                p.name().to_string_lossy().into_owned(),
                p.cpu_usage() / cores,
                p.memory(),
            )
        })
        .collect();
    let total = all.len();
    all.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.3.cmp(&a.3)));
    let mut top: Vec<_> = all.iter().take(20).cloned().collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.3));
    for p in all.into_iter().take(20) {
        if !top.iter().any(|t| t.0 == p.0) {
            top.push(p);
        }
    }
    top.truncate(30);
    let items: Vec<_> = top
        .into_iter()
        .map(|(pid, name, cpu, mem)| json!({"pid":pid,"name":name,"cpu":(cpu as f64*10.).round()/10.,"mem":mem}))
        .collect();
    json!({"at":muster::policy::now(),"count":total,"mem_total":sys.total_memory(),"items":items})
}

/// Resolve a path inside the shared folder. Links are never followed out of it.
fn locate(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut path = root.canonicalize()?;
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        ensure!(muster::safe_component(part), "invalid_path");
        path.push(part);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            ensure!(!meta.file_type().is_symlink(), "invalid_path");
        }
    }
    Ok(path)
}

fn list(root: &Path, rel: &str) -> Result<Value> {
    let dir = locate(root, rel)?;
    ensure!(dir.is_dir(), "not_found");
    let mut items = vec![];
    for entry in std::fs::read_dir(dir)?.take(2000) {
        let entry = entry?;
        let meta = entry.metadata()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".part-") || !(meta.is_dir() || meta.is_file()) {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        items.push(
            json!({"name":name,"directory":meta.is_dir(),"size":meta.len(),"modified":modified}),
        );
    }
    items.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"path":rel,"items":items}))
}

async fn send_file(root: &Path, args: &Value, ws: &mut Socket) -> Result<()> {
    let path = locate(root, args["path"].as_str().unwrap_or_default())?;
    ensure!(
        std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()),
        "not_found"
    );
    let mut file = tokio::fs::File::open(path).await?;
    let (mut sha, mut size) = (Sha256::new(), 0u64);
    let mut buf = vec![0u8; 65536];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        size += n as u64;
        ws.send(Message::Binary(buf[..n].to_vec().into())).await?;
    }
    ws.send(text(
        json!({"done":true,"size":size,"sha256":hex::encode(sha.finalize())}),
    ))
    .await?;
    Ok(())
}

async fn receive_file(root: &Path, args: &Value, ws: &mut Socket) -> Result<()> {
    let rel = args["path"].as_str().unwrap_or_default();
    let size = args["size"].as_u64().context("invalid_request")?;
    let dest = locate(root, rel)?;
    let folder = dest.parent().context("invalid_path")?;
    ensure!(
        dest != root.canonicalize()? && !dest.exists(),
        "already_exists"
    );
    std::fs::create_dir_all(folder)?;
    // Uploads never replace a file, and never fill the last gigabyte of the disk.
    ensure!(
        fs2::available_space(folder)?.saturating_sub(1 << 30) >= size,
        "disk_full"
    );
    let mut temp = tempfile::Builder::new()
        .prefix(".part-")
        .tempfile_in(folder)?;
    let (mut sha, mut got) = (Sha256::new(), 0u64);
    while let Some(m) = ws.next().await {
        match m? {
            Message::Binary(b) => {
                got += b.len() as u64;
                ensure!(got <= size, "size_mismatch");
                sha.update(&b);
                temp.write_all(&b)?;
            }
            Message::Text(t) => {
                let v: Value = serde_json::from_str(&t)?;
                ensure!(
                    v["eof"] == true
                        && got == size
                        && v["sha256"] == hex::encode(sha.finalize()).as_str(),
                    "integrity_mismatch"
                );
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&dest)
                    .map_err(|_| anyhow::anyhow!("already_exists"))?;
                ws.send(text(json!({"done":true}))).await?;
                return Ok(());
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    bail!("interrupted")
}

/// A finished or running command, kept so that a retry with the same key after a
/// dropped connection reports the first run instead of starting a second one.
pub enum Run {
    Running,
    Done {
        digest: String,
        exit: Value,
        output: Vec<(u8, Vec<u8>)>,
        at: Instant,
    },
}
const REPLAY: usize = 256 * 1024;

#[cfg(unix)]
struct Group(i32);
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: signals the process group this session created for its command.
        unsafe {
            libc::kill(-self.0, libc::SIGKILL);
        }
    }
}

fn command(line: &str) -> tokio::process::Command {
    #[cfg(unix)]
    {
        let mut cmd = tokio::process::Command::new("/bin/sh");
        cmd.arg("-c").arg(line).process_group(0);
        cmd
    }
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new("cmd.exe");
        cmd.args(["/D", "/S", "/C"])
            .raw_arg(format!("\"{line}\""))
            .creation_flags(0x08000000);
        cmd
    }
}

async fn exec(shared: &Shared, args: Value, member: &str, ws: Socket) -> Result<()> {
    let (mut tx, mut rx) = ws.split();
    let line = args["command"].as_str().unwrap_or_default();
    let digest = muster::digest(args.to_string());
    let slot = args["key"].as_str().map(|k| format!("{member}\n{k}"));
    if line.trim().is_empty() {
        tx.send(text(json!({"error":"invalid_request"}))).await?;
        hang_up(&mut tx, &mut rx).await;
        return Ok(());
    }
    if let Some(slot) = &slot {
        let prior = {
            let mut runs = shared.runs.lock().unwrap_or_else(|e| e.into_inner());
            runs.retain(|_, r| !matches!(r, Run::Done { at, .. } if at.elapsed() > Duration::from_secs(3600)));
            match runs.get(slot) {
                Some(Run::Running) => Some(Err("still_running")),
                Some(Run::Done { digest: d, .. }) if *d != digest => Some(Err("key_reused")),
                Some(Run::Done { exit, output, .. }) => Some(Ok((exit.clone(), output.clone()))),
                None if runs.len() >= 128 => Some(Err("busy")),
                None => {
                    runs.insert(slot.clone(), Run::Running);
                    None
                }
            }
        };
        match prior {
            Some(Err(reason)) => {
                tx.send(text(json!({"error":reason}))).await?;
                hang_up(&mut tx, &mut rx).await;
                return Ok(());
            }
            Some(Ok((mut exit, output))) => {
                for (channel, data) in output {
                    let mut frame = vec![channel];
                    frame.extend(data);
                    tx.send(Message::Binary(frame.into())).await?;
                }
                exit["replayed"] = json!(true);
                tx.send(text(exit)).await?;
                hang_up(&mut tx, &mut rx).await;
                return Ok(());
            }
            None => {}
        }
    }
    // From here the slot must be settled on every path, including a cut session.
    struct Settle<'a>(&'a Shared, Option<String>, Option<Run>);
    impl Drop for Settle<'_> {
        fn drop(&mut self) {
            if let Some(slot) = self.1.take() {
                let mut runs = self.0.runs.lock().unwrap_or_else(|e| e.into_inner());
                match self.2.take() {
                    Some(done) => runs.insert(slot, done),
                    None => runs.remove(&slot),
                };
            }
        }
    }
    let mut settle = Settle(shared, slot.clone(), None);
    let mut cmd = command(line);
    if let Some(dir) = args["cwd"].as_str() {
        cmd.current_dir(dir);
    } else if let Some(home) = dirs::home_dir() {
        cmd.current_dir(home);
    }
    let spawned = cmd
        .env("MUSTER_REMOTE_MEMBER", member)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(_) => {
            tx.send(text(json!({"error":"cannot_start"}))).await?;
            hang_up(&mut tx, &mut rx).await;
            return Ok(());
        }
    };
    #[cfg(unix)]
    let _group = child.id().map(|pid| Group(pid as i32));
    let mut stdin = child.stdin.take();
    let (events, mut output) = mpsc::channel::<(u8, Vec<u8>)>(16);
    fn follow(
        channel: u8,
        mut pipe: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        to: mpsc::Sender<(u8, Vec<u8>)>,
    ) {
        tokio::spawn(async move {
            let mut buf = vec![0u8; 16384];
            while let Ok(n) = pipe.read(&mut buf).await {
                if n == 0 || to.send((channel, buf[..n].to_vec())).await.is_err() {
                    break;
                }
            }
        });
    }
    follow(1, child.stdout.take().context("stdout")?, events.clone());
    follow(2, child.stderr.take().context("stderr")?, events);
    let limit = args["timeout"].as_u64().unwrap_or(300).clamp(1, 86400);
    let deadline = tokio::time::sleep(Duration::from_secs(limit));
    tokio::pin!(deadline);
    let (mut live, mut timed_out, mut kept, mut kept_bytes) = (true, false, vec![], 0usize);
    loop {
        tokio::select! {
            chunk = output.recv() => {
                let Some((channel, data)) = chunk else { break };
                if slot.is_some() && kept_bytes < REPLAY {
                    kept_bytes += data.len();
                    kept.push((channel, data.clone()));
                }
                let mut frame = vec![channel];
                frame.extend(data);
                if live && tx.send(Message::Binary(frame.into())).await.is_err() {
                    live = false;
                }
            }
            m = rx.next(), if live => match m {
                Some(Ok(Message::Binary(b))) if b.first() == Some(&0) => {
                    if let Some(pipe) = stdin.as_mut() && pipe.write_all(&b[1..]).await.is_err() {
                        stdin = None;
                    }
                }
                Some(Ok(Message::Text(t))) => {
                    if t.contains("\"eof\"") {
                        stdin = None;
                    } else if t.contains("\"signal\"") {
                        let _ = child.start_kill();
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => live = false,
                _ => {}
            },
            _ = &mut deadline, if !timed_out => {
                timed_out = true;
                let _ = child.start_kill();
            }
        }
        // Without a retry key nobody can collect the result of an abandoned command.
        if !live && slot.is_none() {
            return Ok(());
        }
    }
    let status = child.wait().await?;
    // A command stopped at its deadline has no exit status of its own.
    let exit = json!({"exit":status.code().filter(|_| !timed_out),"timeout":timed_out});
    settle.2 = Some(Run::Done {
        digest,
        exit: exit.clone(),
        output: kept,
        at: Instant::now(),
    });
    if live {
        tx.send(text(exit)).await?;
        hang_up(&mut tx, &mut rx).await;
    }
    Ok(())
}

async fn shell(args: Value, ws: Socket) -> Result<()> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    let size = |cols: &Value, rows: &Value| PtySize {
        cols: cols.as_u64().unwrap_or(80).clamp(20, 500) as u16,
        rows: rows.as_u64().unwrap_or(24).clamp(5, 300) as u16,
        pixel_width: 0,
        pixel_height: 0,
    };
    let (mut tx, mut rx) = ws.split();
    let pair = native_pty_system().openpty(size(&args["cols"], &args["rows"]))?;
    let mut cmd = CommandBuilder::new_default_prog();
    #[cfg(unix)]
    cmd.env("TERM", "xterm-256color");
    if let Some(home) = dirs::home_dir() {
        cmd.cwd(home);
    }
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    struct Kill(Box<dyn portable_pty::ChildKiller + Send + Sync>);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }
    let _kill = Kill(child.clone_killer());
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let (screen, mut shown) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 16384];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || screen.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let (keys, typed) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(data) = typed.recv() {
            if writer
                .write_all(&data)
                .and_then(|_| writer.flush())
                .is_err()
            {
                break;
            }
        }
    });
    let (done, mut exited) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = done.send(child.wait().map(|s| s.exit_code()).unwrap_or(1));
    });
    let master = pair.master;
    let (mut answered, mut status) = (false, None);
    loop {
        tokio::select! {
            data = shown.recv() => match data {
                Some(mut data) => {
                    // The Windows console opens by asking the terminal where its cursor is and
                    // prints nothing until told. Answer here, once, so the session does not
                    // depend on what kind of terminal the other side happens to have.
                    if cfg!(windows)
                        && !answered
                        && let Some(at) = data.windows(4).position(|w| w == b"\x1b[6n")
                    {
                        answered = true;
                        data.drain(at..at + 4);
                        let _ = keys.send(b"\x1b[1;1R".to_vec());
                    }
                    tx.send(Message::Binary(data.into())).await?
                }
                None => break,
            },
            m = rx.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    if keys.send(b.to_vec()).is_err() { break }
                }
                Some(Ok(Message::Text(t))) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) && v["resize"].is_array() {
                        let _ = master.resize(size(&v["resize"][0], &v["resize"][1]));
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Ok(()),
                _ => {}
            },
            code = &mut exited => {
                // Let the last screenful through before reporting the exit.
                while let Ok(Some(data)) = tokio::time::timeout(Duration::from_millis(150), shown.recv()).await {
                    tx.send(Message::Binary(data.into())).await?;
                }
                status = Some(code.unwrap_or(1));
                break;
            }
        }
    }
    // On Unix the terminal closes as the shell exits, often before its status is collected.
    let status = match status {
        Some(code) => code,
        None => tokio::time::timeout(Duration::from_secs(3), exited)
            .await
            .ok()
            .and_then(|code| code.ok())
            .unwrap_or(1),
    };
    tx.send(text(json!({"exit":status}))).await?;
    hang_up(&mut tx, &mut rx).await;
    Ok(())
}
