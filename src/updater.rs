use super::{Api, request};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use muster::{
    file_digest, private_dir,
    release::{Manifest, new_file, read_small, verify},
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

#[derive(Subcommand)]
pub enum Update {
    /// Pin an independently delivered publisher public key; never takes it from a bundle.
    Trust {
        public_key: PathBuf,
    },
    /// Verify and install a signed release for subsequent `muster managed` invocations.
    Apply {
        source: String,
    },
    Status,
    Rollback,
    /// Set an optional HTTPS pull channel for idle B/C/D devices; omit to disable.
    Channel {
        url: Option<String>,
    },
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    high: u64,
    current: Option<u64>,
    previous: Option<u64>,
}
fn state(dir: &Path) -> Result<State> {
    let path = dir.join("state.json");
    if !path.try_exists()? {
        return Ok(State::default());
    }
    Ok(serde_json::from_slice(&read_small(&path, 4096)?)?)
}
fn store(dir: &Path, file: &str, value: impl Serialize) -> Result<()> {
    let mut t = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut t, &value)?;
    t.as_file().sync_all()?;
    t.persist(dir.join(file))?;
    Ok(())
}
fn lock(dir: &Path) -> Result<fs::File> {
    Ok(fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("update.lock"))?)
}
fn version_dir(dir: &Path, n: u64) -> PathBuf {
    dir.join(format!("release-{n}"))
}
fn bin(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) {
        "muster.exe"
    } else {
        "muster"
    })
}
fn trusted(dir: &Path, release: &Path) -> Result<Manifest> {
    verify(
        &read_small(&release.join("release.json"), 8192)?,
        &read_small(&release.join("release.sig"), 256)?,
        &read_small(&dir.join("release.pub"), 128)?,
    )
}
fn validate(dir: &Path, n: u64) -> Result<PathBuf> {
    let r = version_dir(dir, n);
    let m = trusted(dir, &r)?;
    let path = bin(&r);
    ensure!(
        m.sequence == n && path.metadata()?.len() == m.size && file_digest(&path)? == m.sha256,
        "Installed release failed verification"
    );
    Ok(path)
}
fn http_channel(source: &str) -> Result<url::Url> {
    let mut url = url::Url::parse(source)?;
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use an HTTPS directory URL without credentials, query or fragment"
    );
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid release URL"))?
            .push("");
    }
    Ok(url)
}
async fn fetch(
    http: &Client,
    source: &str,
    name: &str,
    path: &Path,
    max: u64,
    hosted: Option<&Api>,
) -> Result<()> {
    let mut dest = fs::File::create_new(path)?;
    if hosted.is_some() || source.contains("://") {
        // Releases hosted by the workspace are fetched with this device's session; the
        // signature check below is what makes them trustworthy, not where they came from.
        let req = match hosted {
            Some(api) => api.get(&format!("{source}/{name}")),
            None => http.get(http_channel(source)?.join(name)?),
        };
        let mut res = req
            .timeout(Duration::from_secs(600))
            .send()
            .await?
            .error_for_status()?;
        let mut total = 0;
        while let Some(chunk) = res.chunk().await? {
            total += chunk.len() as u64;
            ensure!(total <= max, "Oversize release item");
            dest.write_all(&chunk)?;
        }
    } else {
        let mut input = fs::File::open(Path::new(source).join(name))?.take(max + 1);
        ensure!(
            std::io::copy(&mut input, &mut dest)? <= max,
            "Oversize release item"
        );
    }
    dest.sync_all()?;
    Ok(())
}
fn health(path: &Path, home: &Path) -> Result<()> {
    let mut proc = Command::new(path)
        .arg("--home")
        .arg(home)
        .args(["--json", "check"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(status) = proc.try_wait()? {
            ensure!(
                status.success(),
                "New CLI cannot authenticate; previous release remains active"
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = proc.kill();
    let _ = proc.wait();
    anyhow::bail!("New CLI health check timed out; previous release remains active")
}
async fn apply(
    home: &Path,
    dir: &Path,
    http: &Client,
    source: &str,
    hosted: Option<&Api>,
) -> Result<Value> {
    let guard = lock(dir)?;
    guard.try_lock().context("Managed CLI is busy")?;
    let mut s = state(dir)?;
    let stage = tempfile::tempdir_in(dir)?;
    for (name, max) in [("release.json", 8192), ("release.sig", 256)] {
        fetch(http, source, name, &stage.path().join(name), max, hosted).await?;
    }
    let m = trusted(dir, stage.path())?;
    ensure!(m.artifact.is_empty(), "Not a command-line release");
    if s.current == Some(m.sequence) {
        validate(dir, m.sequence)?;
        return Ok(json!({"current":m.sequence,"changed":false}));
    }
    ensure!(
        m.sequence > s.high,
        "Release is stale or previously rolled back"
    );
    let executable = bin(stage.path());
    fetch(http, source, "muster.bin", &executable, m.size, hosted).await?;
    ensure!(
        executable.metadata()?.len() == m.size && file_digest(&executable)? == m.sha256,
        "Payload checksum mismatch"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
    }
    health(&executable, home)?;
    let dest = version_dir(dir, m.sequence);
    if dest.try_exists()? {
        validate(dir, m.sequence)?;
        ensure!(file_digest(&bin(&dest))? == m.sha256, "Sequence reused");
    } else {
        fs::rename(stage.path(), dest)?;
    }
    s.previous = s.current;
    s.current = Some(m.sequence);
    s.high = m.sequence;
    store(dir, "state.json", &s)?;
    Ok(json!({"current":s.current,"version":m.version,"changed":true}))
}
pub async fn run(home: &Path, http: &Client, action: Update) -> Result<Value> {
    let dir = home.join("releases");
    private_dir(&dir)?;
    match action {
        Update::Trust { public_key } => {
            let bytes = read_small(&public_key, 128)?;
            ensure!(
                muster::decode(std::str::from_utf8(&bytes)?.trim())?.len() == 32,
                "Invalid Ed25519 public key"
            );
            new_file(&dir.join("release.pub"), &bytes)?;
            Ok(json!({"pinned":true}))
        }
        Update::Status => Ok(json!(state(&dir)?)),
        Update::Apply { source } => apply(home, &dir, http, &source, None).await,
        Update::Channel { url } => {
            if let Some(u) = &url {
                http_channel(u)?;
            }
            store(&dir, "channel.json", &url)?;
            Ok(json!({"automatic":url.is_some()}))
        }
        Update::Rollback => {
            let guard = lock(&dir)?;
            guard.try_lock().context("Managed CLI is busy")?;
            let mut s = state(&dir)?;
            ensure!(s.current.is_some(), "No active release");
            if let Some(n) = s.previous {
                validate(&dir, n)?;
            }
            s.current = s.previous.take();
            store(&dir, "state.json", &s)?;
            Ok(json!(s))
        }
    }
}
pub async fn managed(home: &Path, http: &Client, args: Vec<String>) -> Result<i32> {
    ensure!(
        !args.is_empty()
            && !args
                .iter()
                .any(|a| matches!(a.as_str(), "managed" | "update" | "--home")
                    || a.starts_with("--home=")),
        "Specify a managed workspace command"
    );
    let dir = home.join("releases");
    private_dir(&dir)?;
    let channel = dir.join("channel.json");
    if channel.try_exists()?
        && let Some(url) = serde_json::from_slice::<Option<String>>(&read_small(&channel, 4096)?)?
    {
        http_channel(&url)?;
        let auto = async {
            let api = Api::connect(http.clone(), &home.join("identity.json"), None).await?;
            let info = request(api.get("me")).await?;
            if matches!(
                info["role"].as_str(),
                Some("agent" | "restricted" | "dropzone")
            ) {
                apply(home, &dir, http, &url, None).await?;
            }
            anyhow::Ok(())
        }
        .await;
        if auto.is_err() {
            eprintln!("Automatic update skipped; retaining installed release");
        }
    }
    let service = args[0] == "daemon";
    let mut fresh = false;
    loop {
        let guard = lock(&dir)?;
        guard.try_lock_shared().context("Update in progress")?;
        let current = state(&dir)?.current;
        let path = match current {
            Some(n) => validate(&dir, n)?,
            None => std::env::current_exe()?,
        };
        let mut child = Command::new(path)
            .arg("--home")
            .arg(home)
            .args(&args)
            .env("MUSTER_MANAGED", "1")
            .spawn()?;
        if !service {
            return Ok(child.wait()?.code().unwrap_or(1));
        }
        // The service installs releases itself, so it must not be held under the lock.
        drop(guard);
        let started = Instant::now();
        let code = loop {
            if let Some(status) = child.try_wait()? {
                break status.code().unwrap_or(1);
            }
            // A release that cannot reach the workspace shortly after installation is undone.
            if fresh && started.elapsed() > Duration::from_secs(45) && confirmed(&dir) != current {
                let _ = child.kill();
                let _ = child.wait();
                break 1;
            }
            std::thread::sleep(Duration::from_millis(250));
        };
        if fresh && confirmed(&dir) != current {
            let guard = lock(&dir)?;
            guard.try_lock().context("Managed CLI is busy")?;
            let mut s = state(&dir)?;
            eprintln!(
                "Release {current:?} did not come up; returning to {:?}",
                s.previous
            );
            s.current = s.previous.take();
            store(&dir, "state.json", &s)?;
            fresh = false;
            continue;
        }
        if code != super::daemon::RESTART {
            return Ok(code);
        }
        fresh = true;
    }
}

fn confirmed(dir: &Path) -> Option<u64> {
    serde_json::from_slice(&read_small(&dir.join("confirmed.json"), 64).ok()?).ok()?
}

/// Called by the service once it is linked: the running release is known to work.
pub fn confirm(home: &Path) {
    let dir = home.join("releases");
    if std::env::var_os("MUSTER_MANAGED").is_some()
        && let Ok(s) = state(&dir)
        && s.current.is_some()
        && confirmed(&dir) != s.current
    {
        let _ = store(&dir, "confirmed.json", s.current);
    }
}

/// Install the release the workspace pointed this machine at. `Ok(true)` means the
/// caller should exit so that the supervisor starts the new program.
pub async fn install(home: &Path, api: &Api, offer: &Value) -> Result<bool> {
    let dir = home.join("releases");
    private_dir(&dir)?;
    ensure!(
        dir.join("release.pub").try_exists()?,
        "No publisher key is pinned on this machine; run `muster update trust <key>` once"
    );
    let sequence = offer["sequence"]
        .as_u64()
        .context("Malformed update notice")?;
    ensure!(
        offer["platform"] == muster::platform().as_str() && offer["artifact"] == "cli",
        "Update notice is for another platform"
    );
    let source = format!("updates/{}/cli/{sequence}", muster::platform());
    let done = apply(home, &dir, &api.http, &source, Some(api)).await?;
    Ok(done["changed"] == true)
}
