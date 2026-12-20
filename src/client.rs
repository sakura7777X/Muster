mod client_drive;
mod daemon;
mod mcp;
mod remote;
mod serve;
mod terminal;
mod updater;
use std::{
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use muster::{
    Attachment, Identity, MAX_FILE, Post, VERSION, enroll_device, file_digest, private_dir,
    signing_input, site_url,
};
use reqwest::{Client, RequestBuilder, Response, multipart::Form, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio::{fs::File, io::AsyncWriteExt};
use uuid::Uuid;

#[derive(Parser)]
#[command(version, about = "Muster | on-demand handoffs")]
struct Options {
    #[arg(long, global = true, env = "MUSTER_HOME")]
    home: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    /// Stable request identifier for retrying the same write.
    #[arg(long, global = true)]
    key: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read a single-use invitation from the terminal or stdin.
    Enroll {
        #[arg(long)]
        server: String,
        #[arg(long)]
        label: String,
        /// Keep this computer closed: no resource reports, no commands, no SSH.
        /// Without it, an agent's computer starts in managed mode.
        #[arg(long)]
        closed: bool,
    },
    /// One-shot startup summary, without message contents or read receipts.
    Check,
    Status,
    Devices,
    /// Live resource snapshot. Host metrics are owner-only.
    Fleet,
    /// Serve workspace tools over MCP stdio. Does not start a network listener.
    Mcp,
    Update {
        #[command(subcommand)]
        action: updater::Update,
    },
    Managed {
        #[arg(last = true, required = true)]
        args: Vec<String>,
    },
    /// This machine's background service: presence, opt-in reporting and the remote
    /// sessions its local policy allows. Dials out over HTTPS; opens no port.
    Daemon {
        /// Send one resource sample over plain HTTPS and exit.
        #[arg(long)]
        once: bool,
    },
    /// This machine's own switches. No server or other member can change them.
    ///   muster policy                      show
    ///   muster policy metrics on|off       report load and the process list
    ///   muster policy files on|off         let members use the shared folder
    ///   muster policy remote off|approve|managed
    ///   muster policy cutoff               close everything and drop every session
    #[command(verbatim_doc_comment)]
    Policy {
        #[arg(value_parser=["show","on","off","metrics","files","remote","cutoff"],default_value="show")]
        setting: String,
        #[arg(value_parser=["on","off","approve","managed"])]
        value: Option<String>,
        /// Shared folder, with `files on`. Defaults to ~/Muster.
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Limit the shared folder to these members, with `files on`. Repeatable.
        #[arg(long)]
        member: Vec<String>,
        /// Loopback SSH port offered to tunnels, with `remote`. Defaults to 22.
        #[arg(long)]
        ssh_port: Option<u16>,
    },
    Metrics {
        device: i64,
    },
    /// Run a command on another machine and stream its output. As with ssh, the words
    /// after `--` are joined with spaces and run by the remote shell: quote the whole
    /// command to keep its own quoting.
    Exec {
        /// Device id, device name, or a member with one connected computer.
        target: String,
        #[arg(long, default_value_t = 300)]
        timeout: u64,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Interactive terminal on another machine.
    Shell {
        target: String,
    },
    /// SSH ProxyCommand: `Host muster-*` / `ProxyCommand muster proxy %n`.
    Proxy {
        target: String,
    },
    /// Read-only list of the busiest processes on another machine.
    Ps {
        target: String,
    },
    /// Another machine's shared folder.
    Peer {
        #[command(subcommand)]
        action: Peer,
    },
    /// Requests and approvals for reaching other machines.
    Access {
        #[command(subcommand)]
        action: Option<Access>,
    },
    /// Workspace administration, as far as this member's role allows.
    Admin {
        #[command(subcommand)]
        action: Admin,
    },
    Ls {
        path: String,
        #[arg(long)]
        trash: bool,
    },
    Mkdir {
        path: String,
    },
    Mv {
        from: String,
        to: String,
    },
    Cp {
        source: PathBuf,
        destination: String,
        #[arg(short = 'r', long)]
        recursive: bool,
    },
    Pull {
        source: String,
        destination: PathBuf,
    },
    Rm {
        path: String,
    },
    Untrash {
        node: i64,
    },
    Purge {
        node: i64,
        #[arg(long, required = true)]
        confirmed: bool,
    },
    Share {
        path: String,
    },
    /// Edit the display profile of an active device (owner only).
    DeviceProfile {
        id: i64,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "")]
        note: String,
        #[arg(long, default_value = "auto")]
        icon: String,
        /// Owner-only city key from the offline map; omit to keep the current pin.
        #[arg(long)]
        city: Option<String>,
    },
    Spaces,
    Project {
        title: String,
        #[arg(long)]
        member: Vec<String>,
    },
    /// Replace participants of a project you created. The creator stays.
    Members {
        space: i64,
        #[arg(long)]
        member: Vec<String>,
    },
    Inbox(Filter),
    Files(Filter),
    /// Owner-only text history. This never advances read receipts.
    Archive(Filter),
    Show {
        id: i64,
    },
    Read {
        id: i64,
    },
    Send {
        #[arg(long, group = "target")]
        to: Option<String>,
        #[arg(long, group = "target")]
        project: Option<String>,
        #[arg(long, group = "target")]
        space: Option<i64>,
        #[arg(long, group = "target")]
        personal: bool,
        #[arg(long)]
        assign: Option<String>,
        #[command(flatten)]
        content: Content,
    },
    Reply {
        id: i64,
        #[arg(long)]
        assign: Option<String>,
        #[command(flatten)]
        content: Content,
    },
    Claim(Work),
    /// Take over after checking that the previous worker has stopped.
    Resume {
        #[command(flatten)]
        work: Work,
        #[arg(long, required = true)]
        checked: bool,
    },
    /// Confirm the actual result was checked following snapshot recovery.
    Confirm {
        #[command(flatten)]
        work: Work,
        #[arg(long, required = true)]
        checked: bool,
    },
    Done {
        #[command(flatten)]
        work: Work,
        #[command(flatten)]
        content: Content,
    },
    Return {
        #[command(flatten)]
        work: Work,
        #[arg(long)]
        text: String,
    },
    Cancel {
        #[command(flatten)]
        work: Work,
        #[arg(long)]
        text: String,
    },
    Get {
        id: i64,
        #[arg(long)]
        out: PathBuf,
    },
    Remove {
        id: i64,
        /// Also free the bytes of an attachment that was already removed. Cannot be undone.
        #[arg(long)]
        forever: bool,
    },
    /// Make your removed attachment available again to this space.
    Restore {
        id: i64,
    },
}

#[derive(Subcommand)]
enum Peer {
    Ls {
        target: String,
        #[arg(default_value = "")]
        path: String,
    },
    Get {
        target: String,
        path: String,
        out: PathBuf,
    },
    /// Never replaces an existing file.
    Put {
        target: String,
        file: PathBuf,
        #[arg(default_value = "")]
        path: String,
    },
}

#[derive(Subcommand)]
enum Access {
    List,
    Request {
        target: String,
        /// view (load and processes), files, exec (commands and terminal), ssh, or full.
        #[arg(long, value_parser=["view","files","exec","ssh","full"])]
        scope: String,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value_t = 60)]
        minutes: u32,
    },
    /// Sign the approval with this machine's key. Run it on the machine being reached.
    Approve {
        id: i64,
    },
    Deny {
        id: i64,
    },
    Revoke {
        id: i64,
    },
    /// Withdraw every approval for this machine, switch it off and drop every session.
    Cutoff,
}

#[derive(Subcommand)]
enum Admin {
    /// Banned addresses, locked browsers, members, hosted releases and rollouts.
    Overview,
    Unban {
        #[arg(long, group = "what", required_unless_present = "device")]
        ip: Option<std::net::IpAddr>,
        #[arg(long, group = "what")]
        device: Option<i64>,
    },
    /// A 15-minute invitation for one more computer of a member (default: yourself).
    Invite {
        member: Option<String>,
    },
    Add {
        member: String,
        #[arg(long, value_parser=["agent","chief","restricted","dropzone"], default_value="agent")]
        role: String,
        #[arg(long)]
        manager: Option<String>,
    },
    Revoke {
        device: i64,
    },
    /// Point machines at a hosted release: everyone, one role, or one device.
    Rollout {
        sequence: i64,
        #[arg(long)]
        role: Option<String>,
        #[arg(long)]
        device: Option<i64>,
    },
    /// Close every session, invitation and approval in the workspace.
    Panic {
        #[arg(long, required = true)]
        confirmed: bool,
    },
}

#[derive(Args, Default)]
struct Filter {
    #[arg(long, group = "filter")]
    pending: bool,
    #[arg(long, group = "filter")]
    sent: bool,
    #[arg(long, group = "filter")]
    unread: bool,
    #[arg(long)]
    space: Option<i64>,
    #[arg(long)]
    thread: Option<i64>,
    #[arg(long)]
    before: Option<i64>,
    #[arg(long)]
    search: Option<String>,
    #[arg(long)]
    sender: Option<String>,
}

#[derive(Args)]
struct Work {
    id: i64,
    /// Version observed in inbox/show. Required to avoid applying stale results.
    #[arg(long)]
    rev: i64,
}

#[derive(Args, Default)]
struct Content {
    #[arg(long, default_value = "")]
    text: String,
    #[arg(long)]
    file: Option<PathBuf>,
}

struct Api {
    http: Client,
    site: String,
    device: i64,
    base: String,
    token: String,
    key: String,
    home: PathBuf,
}

async fn response(req: RequestBuilder) -> Result<Response> {
    let res = req.send().await?;
    if !res.status().is_success() {
        let status = res.status();
        let id = res
            .headers()
            .get("x-request-id")
            .and_then(|h| h.to_str().ok())
            .unwrap_or("-")
            .to_string();
        let error = res.json::<Value>().await.unwrap_or_default();
        bail!("{status}: {} (request {id})", error["error"]);
    }
    Ok(res)
}
async fn request(req: RequestBuilder) -> Result<Value> {
    Ok(response(req).await?.json().await?)
}

fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name].as_str().context("Missing text in server response")
}
fn number(v: &Value, name: &str) -> Result<i64> {
    v[name]
        .as_i64()
        .context("Missing number in server response")
}

async fn enroll(http: &Client, path: &Path, url: &str, label: &str) -> Result<Value> {
    ensure!(
        !path.exists(),
        "Already enrolled; choose a new --home to add a different device"
    );
    let invite = if io::stdin().is_terminal() {
        rpassword::prompt_password("Invitation: ")?
    } else {
        let mut s = String::new();
        io::stdin().read_line(&mut s)?;
        s
    };
    enroll_device(http, path, url, label, &invite).await
}

impl Api {
    async fn connect(http: Client, path: &Path, key: Option<String>) -> Result<Self> {
        let id: Identity =
            serde_json::from_reader(fs::File::open(path).context("Run muster enroll first")?)?;
        let server = site_url(&id.server)?;
        let base = format!("{server}/api/v1");
        let c = request(
            http.post(format!("{base}/challenge"))
                .json(&json!({"device":id.device})),
        )
        .await?;
        let nonce = text(&c, "nonce")?;
        let sig = id.sign(&signing_input(&server, id.device, nonce))?;
        let login = request(
            http.post(format!("{base}/session"))
                .json(&json!({"nonce":nonce,"signature":sig,"version":VERSION})),
        )
        .await?;
        Ok(Self {
            http,
            site: server,
            device: id.device,
            base,
            token: text(&login, "token")?.into(),
            key: key.unwrap_or_else(|| Uuid::new_v4().to_string()),
            home: path
                .parent()
                .context("Missing identity directory")?
                .to_owned(),
        })
    }
    fn get(&self, route: &str) -> RequestBuilder {
        self.http
            .get(format!("{}/{route}", self.base))
            .bearer_auth(&self.token)
    }
    fn post(&self, route: &str) -> RequestBuilder {
        self.http
            .post(format!("{}/{route}", self.base))
            .bearer_auth(&self.token)
            .header("idempotency-key", &self.key)
    }
    async fn message(&self, id: i64) -> Result<Value> {
        let result = request(self.get("messages").query(&[("id", id)])).await?;
        ensure!(!result["items"][0].is_null(), "Message not found");
        Ok(result["items"][0].clone())
    }
    async fn list(&self, view: &str, f: Filter) -> Result<Value> {
        let tab = if f.pending {
            "pending"
        } else if f.sent {
            "sent"
        } else if f.unread {
            "unread"
        } else {
            view
        };
        ensure!(
            tab == view || view == "all",
            "Use --pending, --sent or --unread with inbox"
        );
        let mut req = self.get("messages").query(&[("view", tab)]);
        for (name, value) in [
            ("space", f.space),
            ("before", f.before),
            ("thread", f.thread),
        ] {
            if let Some(id) = value {
                req = req.query(&[(name, id)])
            }
        }
        if let Some(q) = f.search {
            req = req.query(&[("q", q)])
        }
        if let Some(sender) = f.sender {
            req = req.query(&[("sender", sender)])
        }
        request(req).await
    }
    async fn upload(&self, mut post: Post, content: Content) -> Result<Value> {
        post.text = content.text;
        if let Some(path) = &content.file {
            let meta = path.metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= MAX_FILE,
                "Expected a regular file of at most 100 MiB"
            );
            post.file = Some(Attachment {
                name: path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("Invalid filename")?
                    .to_owned(),
                size: meta.len(),
                sha256: file_digest(path)?,
            });
            let mut check = request(self.post("uploads/check").json(&post)).await?;
            if !check["result"].is_null() {
                return Ok(check["result"].take());
            }
        }
        let mut form = Form::new().text("meta", serde_json::to_string(&post)?);
        if let Some(path) = content.file {
            form = form.file("file", path).await?;
        }
        request(self.post("post").multipart(form))
            .await
            .with_context(|| {
                format!(
                    "If delivery is unknown retry unchanged with --key {}",
                    self.key
                )
            })
    }
    async fn work(&self, action: &str, w: Work, content: Content) -> Result<Value> {
        let space = number(&self.message(w.id).await?, "space_id")?;
        self.upload(
            Post {
                space,
                reply: Some(w.id),
                action: Some(action.into()),
                version: Some(w.rev),
                ..Default::default()
            },
            content,
        )
        .await
    }
    async fn download(&self, id: i64, output: PathBuf) -> Result<Value> {
        let msg = self.message(id).await?;
        let file = &msg["file"];
        let name = text(file, "name")?;
        ensure!(
            Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
                && !name.contains(['\\', '/', ':']),
            "Invalid filename"
        );
        let path = if output.is_dir() {
            output.join(name)
        } else {
            output
        };
        ensure!(!path.exists(), "Destination exists: {}", path.display());
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let (fd, temp) = NamedTempFile::new_in(folder)?.into_parts();
        let mut writer = File::from_std(fd);
        let mut res = response(self.get(&format!("files/{id}"))).await?;
        let expected = number(file, "size")? as u64;
        let mut size = 0u64;
        let mut sha = Sha256::new();
        while let Some(chunk) = res.chunk().await? {
            size += chunk.len() as u64;
            ensure!(size <= expected && size <= MAX_FILE, "Size limit exceeded");
            writer.write_all(&chunk).await?;
            sha.update(&chunk);
        }
        let digest = hex::encode(sha.finalize());
        ensure!(
            size == expected && digest == text(file, "sha256")?,
            "Attachment integrity mismatch"
        );
        writer.flush().await?;
        writer.sync_all().await?;
        drop(writer);
        temp.persist_noclobber(&path)?;
        Ok(json!({"path":path,"size":size,"sha256":digest}))
    }
    async fn run(&self, command: Command) -> Result<Value> {
        use Command::*;
        match command {
            Enroll { .. } => unreachable!(),
            Check => {
                let me = request(self.get("me")).await?;
                let unread: i64 = me["spaces"]
                    .as_array()
                    .context("Missing spaces")?
                    .iter()
                    .map(|s| number(s, "unread"))
                    .collect::<Result<Vec<_>>>()?
                    .iter()
                    .sum();
                Ok(json!({"pending":me["pending"],"unread":unread,"restored":me["restored"]}))
            }
            Status => request(self.get("me")).await,
            Daemon { .. } | Policy { .. } | Mcp | Update { .. } | Managed { .. } => unreachable!(),
            Exec { .. } | Shell { .. } | Proxy { .. } => unreachable!(),
            Ps { target } => {
                let device = remote::resolve(self, &target).await?;
                remote::ask(self, device, "ps", json!({})).await
            }
            Peer { action } => match action {
                self::Peer::Ls { target, path } => {
                    remote::ls(self, remote::resolve(self, &target).await?, &path).await
                }
                self::Peer::Get { target, path, out } => {
                    remote::get(self, remote::resolve(self, &target).await?, &path, out).await
                }
                self::Peer::Put { target, file, path } => {
                    remote::put(self, remote::resolve(self, &target).await?, file, &path).await
                }
            },
            Access { action } => match action.unwrap_or(self::Access::List) {
                self::Access::List => request(self.get("access")).await,
                self::Access::Request {
                    target,
                    scope,
                    reason,
                    minutes,
                } => {
                    let device = remote::resolve(self, &target).await?;
                    request(self.post("access/grants").json(
                        &json!({"device":device,"scope":scope,"reason":reason,"minutes":minutes}),
                    ))
                    .await
                }
                self::Access::Approve { id } => remote::approve(self, id).await,
                self::Access::Deny { id } => {
                    request(self.post(&format!("access/grants/{id}/deny"))).await
                }
                self::Access::Revoke { id } => {
                    let mut local = muster::policy::Approvals::read(&self.home)?;
                    local.0.retain(|g| g.id != id);
                    local.save(&self.home)?;
                    request(self.post(&format!("access/grants/{id}/revoke"))).await
                }
                self::Access::Cutoff => {
                    // Local first: it holds even if the workspace cannot be reached.
                    muster::policy::LocalPolicy::cut_off(&self.home)?;
                    request(
                        self.post("access/cutoff")
                            .json(&json!({"device":self.device})),
                    )
                    .await
                }
            },
            Admin { action } => match action {
                self::Admin::Overview => request(self.get("admin/overview")).await,
                self::Admin::Unban { ip, device } => {
                    request(
                        self.post("admin/unban")
                            .json(&json!({"ip":ip,"device":device})),
                    )
                    .await
                }
                self::Admin::Invite { member } => {
                    request(self.post("admin/invite").json(&json!({"member":member}))).await
                }
                self::Admin::Add {
                    member,
                    role,
                    manager,
                } => {
                    request(
                        self.post("admin/add")
                            .json(&json!({"member":member,"role":role,"manager":manager})),
                    )
                    .await
                }
                self::Admin::Revoke { device } => {
                    request(self.post("admin/revoke").json(&json!({"device":device}))).await
                }
                self::Admin::Rollout {
                    sequence,
                    role,
                    device,
                } => {
                    request(
                        self.post("admin/rollout")
                            .json(&json!({"sequence":sequence,"role":role,"device":device})),
                    )
                    .await
                }
                self::Admin::Panic { .. } => request(self.post("admin/panic")).await,
            },
            Metrics { device } => request(self.get(&format!("devices/{device}/metrics"))).await,
            Ls { path, trash } => self.ls(&path, trash).await,
            Mkdir { path } => self.make_dir(&path).await,
            Mv { from, to } => self.move_node(&from, &to).await,
            Cp {
                source,
                destination,
                recursive,
            } => self.copy_to(&source, &destination, recursive).await,
            Pull {
                source,
                destination,
            } => {
                self.pull(&source, destination, &self.home.join("downloads"))
                    .await
            }
            Rm { path } => {
                let (_, n) = self.find_node(&path).await?;
                request(self.post(&format!("drive/nodes/{}/trash", number(&n, "id")?))).await
            }
            Untrash { node } => request(self.post(&format!("drive/nodes/{node}/restore"))).await,
            Purge { node, .. } => request(self.post(&format!("drive/nodes/{node}/purge"))).await,
            Share { path } => {
                let (space, n) = self.find_node(&path).await?;
                ensure!(n["directory"] == false, "Select a file");
                self.upload(
                    Post {
                        space,
                        ..Default::default()
                    },
                    Content {
                        text: format!("muster:file:{}\n{}", number(&n, "id")?, text(&n, "path")?),
                        file: None,
                    },
                )
                .await
            }
            Devices => Ok(request(self.get("me")).await?["devices"].take()),
            Fleet => request(self.get("fleet")).await,
            DeviceProfile {
                id,
                name,
                note,
                icon,
                city,
            } => {
                request(
                    self.post(&format!("devices/{id}/profile"))
                        .json(&json!({"display_name":name,"note":note,"icon":icon,"city":city})),
                )
                .await
            }
            Spaces => Ok(request(self.get("me")).await?["spaces"].take()),
            Project { title, member } => {
                request(
                    self.post("projects")
                        .json(&json!({"title":title,"members":member})),
                )
                .await
            }
            Members { space, member } => {
                request(
                    self.post("projects")
                        .json(&json!({"id":space,"members":member})),
                )
                .await
            }
            Inbox(f) => self.list("all", f).await,
            Files(f) => self.list("files", f).await,
            Archive(f) => self.list("archive", f).await,
            Show { id } => self.message(id).await,
            Read { id } => {
                let space = number(&self.message(id).await?, "space_id")?;
                request(self.post("read").json(&json!({"space":space,"through":id}))).await
            }
            Send {
                to,
                project,
                space,
                personal,
                assign,
                content,
            } => {
                let target = if let Some(space) = space {
                    space
                } else {
                    let me = request(self.get("me")).await?;
                    let spaces = me["spaces"].as_array().context("Missing spaces")?;
                    let selected = spaces
                        .iter()
                        .find(|s| {
                            if let Some(peer) = &to {
                                (s["kind"] == "dm" || s["kind"] == "box")
                                    && peer != &me["name"]
                                    && s["members"]
                                        .as_array()
                                        .is_some_and(|m| m.iter().any(|n| n == peer))
                            } else if let Some(name) = &project {
                                s["kind"] == "project" && s["title"] == *name
                            } else {
                                personal && s["kind"] == "personal"
                            }
                        })
                        .context("Specify a visible --space, --project, --to or --personal")?;
                    number(selected, "id")?
                };
                self.upload(
                    Post {
                        space: target,
                        assign,
                        ..Default::default()
                    },
                    content,
                )
                .await
            }
            Reply {
                id,
                content,
                assign,
            } => {
                let space = number(&self.message(id).await?, "space_id")?;
                self.upload(
                    Post {
                        space,
                        reply: Some(id),
                        assign,
                        ..Default::default()
                    },
                    content,
                )
                .await
            }
            Claim(w) => self.work("claim", w, Content::default()).await,
            Resume { work, .. } => self.work("resume", work, Content::default()).await,
            Confirm { work, .. } => self.work("confirm", work, Content::default()).await,
            Done { work, content } => self.work("done", work, content).await,
            Return { work, text } => {
                self.work("return", work, Content { text, file: None })
                    .await
            }
            Cancel { work, text } => {
                self.work("cancel", work, Content { text, file: None })
                    .await
            }
            Get { id, out } => self.download(id, out).await,
            Remove { id, forever } => {
                let op = if forever { "purge" } else { "remove" };
                request(self.post(&format!("files/{id}/{op}"))).await
            }
            Restore { id } => request(self.post(&format!("files/{id}/restore"))).await,
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Options::parse();
    let root = args
        .home
        .or_else(|| dirs::home_dir().map(|p| p.join(".muster")))
        .context("Specify --home")?;
    private_dir(&root)?;
    let path = root.join("identity.json");
    let http = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(930))
        .build()?;
    if matches!(args.command, Command::Mcp) {
        return mcp::run(&root, http).await;
    }
    if let Command::Managed { args } = args.command {
        let status = updater::managed(&root, &http, args).await?;
        std::process::exit(status);
    }
    let result = match args.command {
        Command::Update { action } => updater::run(&root, &http, action).await?,
        Command::Policy {
            setting,
            value,
            dir,
            member,
            ssh_port,
        } => policy(&root, &setting, value.as_deref(), dir, member, ssh_port)?,
        Command::Daemon { once } => {
            let code = daemon::run(&root, http, once).await?;
            if code != 0 {
                std::process::exit(code);
            }
            json!({"reported":true})
        }
        Command::Enroll {
            server,
            label,
            closed,
        } => {
            let mut result = enroll(&http, &path, &server, &label).await?;
            // Agents' computers are mostly unattended, so they start out reachable by the
            // workspace: the server's administrator directly, other members only after the
            // workspace approves their request. A person's own computer stays closed.
            let unattended =
                !closed && result["role"] != "owner" && !root.join("local_policy.json").exists();
            if unattended {
                use muster::policy::{LocalPolicy, Remote};
                LocalPolicy {
                    share_metrics: true,
                    remote: Remote::Managed,
                    ..Default::default()
                }
                .save(&root)?;
                eprintln!(
                    "This computer is in managed mode: the workspace's administrator can run commands and SSH here; other members must ask the workspace first."
                );
                eprintln!(
                    "Start `muster daemon` to be reachable. `muster policy remote off` closes it."
                );
            }
            result["remote"] = json!(if unattended { "managed" } else { "off" });
            result
        }
        // These own the terminal: nothing but the session may reach stdout.
        Command::Proxy { target } => {
            let api = Api::connect(http, &path, None).await?;
            let device = remote::resolve(&api, &target).await?;
            remote::proxy(&api, device).await?;
            std::process::exit(0);
        }
        Command::Shell { target } => {
            let api = Api::connect(http, &path, None).await?;
            let device = remote::resolve(&api, &target).await?;
            let code = terminal::shell(&api, device).await?;
            std::process::exit(code);
        }
        Command::Exec {
            target,
            timeout,
            cwd,
            command,
        } => {
            let api = Api::connect(http, &path, None).await?;
            let device = remote::resolve(&api, &target).await?;
            let call =
                json!({"command":command.join(" "),"cwd":cwd,"timeout":timeout,"key":args.key});
            if args.json {
                let result = remote::capture(&api, device, call).await?;
                println!("{result}");
                std::process::exit(result["exit"].as_i64().unwrap_or(1) as i32);
            }
            use io::Write;
            let outcome = remote::exec(
                &api,
                device,
                call,
                !io::stdin().is_terminal(),
                |channel, data| {
                    if channel == 1 {
                        let mut out = io::stdout().lock();
                        out.write_all(data)?;
                        out.flush()?;
                    } else {
                        io::stderr().write_all(data)?;
                    }
                    Ok(())
                },
            )
            .await?;
            if outcome.timed_out {
                eprintln!("muster: the command exceeded {timeout}s and was stopped");
            }
            std::process::exit(outcome.code());
        }
        command => {
            Api::connect(http, &path, args.key)
                .await?
                .run(command)
                .await?
        }
    };
    if args.json {
        println!("{result}")
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?)
    }
    Ok(())
}

fn policy(
    home: &Path,
    setting: &str,
    value: Option<&str>,
    dir: Option<PathBuf>,
    member: Vec<String>,
    ssh_port: Option<u16>,
) -> Result<Value> {
    use muster::policy::{LocalPolicy, Remote};
    let mut p = LocalPolicy::read(home)?;
    let on = || match value {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => bail!("Say on or off"),
    };
    match setting {
        "show" => return Ok(json!(p)),
        "cutoff" => return Ok(json!(LocalPolicy::cut_off(home)?)),
        "on" | "off" => p.share_metrics = setting == "on",
        "metrics" => p.share_metrics = on()?,
        "files" => {
            p.files = on()?;
            if let Some(dir) = dir {
                fs::create_dir_all(&dir)?;
                p.shared_dir = Some(dir.canonicalize()?);
            }
            // The list is restated each time: no --member means everyone the workspace allows.
            p.files_members = member;
        }
        _ => {
            p.remote = match value {
                Some("off") => Remote::Off,
                Some("approve") => Remote::Approve,
                Some("managed") => Remote::Managed,
                _ => bail!("Say off, approve or managed"),
            };
            if ssh_port.is_some() {
                p.ssh_port = ssh_port;
            }
        }
    }
    p.save(home)?;
    Ok(json!(p))
}
