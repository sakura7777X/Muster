use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tempfile::NamedTempFile;

/// Whether this machine accepts commands, terminals and SSH tunnels at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Remote {
    /// Nothing is accepted, whatever the server says.
    #[default]
    Off,
    /// Only requests approved on this machine and signed with its key.
    Approve,
    /// Additionally accept the administrators the server authenticates
    /// (chief on agents and relays, an agent on its own restricted machines).
    Managed,
}

/// The owner's switches. Only local processes write this file; no server API can.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalPolicy {
    pub share_metrics: bool,
    pub files: bool,
    /// Empty means every member the server authorizes for the shared folder.
    pub files_members: Vec<String>,
    pub shared_dir: Option<PathBuf>,
    pub remote: Remote,
    /// Loopback port offered to SSH tunnels. Never another host.
    pub ssh_port: Option<u16>,
}

fn load<T: DeserializeOwned + Default>(path: PathBuf) -> Result<T> {
    match fs::File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
fn store(home: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut temp = NamedTempFile::new_in(home)?;
    serde_json::to_writer(&mut temp, value)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(home.join(name))?;
    Ok(())
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl LocalPolicy {
    pub fn read(home: &Path) -> Result<Self> {
        load(home.join("local_policy.json"))
    }
    pub fn save(&self, home: &Path) -> Result<()> {
        store(home, "local_policy.json", self)
    }
    pub fn shared(&self) -> Option<PathBuf> {
        self.shared_dir
            .clone()
            .or_else(|| dirs::home_dir().map(|p| p.join("Muster")))
    }
    /// What peers may know: the switches, never paths or member lists.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({"metrics":self.share_metrics,"files":self.files,"remote":self.remote})
    }
    /// Refuse everything again and forget every approval given on this machine.
    pub fn cut_off(home: &Path) -> Result<Self> {
        let mut policy = Self::read(home).unwrap_or_default();
        policy.files = false;
        policy.remote = Remote::Off;
        policy.save(home)?;
        Approvals::default().save(home)?;
        // Picked up by the background service, which tells the workspace once.
        fs::write(home.join("cutoff.pending"), b"")?;
        Ok(policy)
    }
}

/// An approval given on this machine. The daemon trusts this file, not the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub id: i64,
    pub requester: String,
    pub device: i64,
    pub key: String,
    pub scope: String,
    pub expires: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Approvals(pub Vec<Approval>);

impl Approvals {
    pub fn read(home: &Path) -> Result<Self> {
        let mut list: Self = load(home.join("access.json"))?;
        let at = now();
        list.0.retain(|g| g.expires > at);
        Ok(list)
    }
    pub fn save(&self, home: &Path) -> Result<()> {
        store(home, "access.json", self)
    }
    pub fn find(&self, id: i64) -> Option<&Approval> {
        self.0.iter().find(|g| g.id == id)
    }
}

/// `full` covers every operation; any control scope also allows looking.
pub fn covers(granted: &str, needed: &str) -> bool {
    granted == needed || granted == "full" || (needed == "view" && granted != "view")
}

pub fn scope_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "ps" => "view",
        "ls" | "get" | "put" => "files",
        "exec" | "shell" => "exec",
        "tcp" => "ssh",
        _ => return None,
    })
}
