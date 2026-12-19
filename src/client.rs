use std::{
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use muster::{
    Attachment, MAX_FILE, Post, VERSION, decode, encode, file_digest, private_dir, signing_input,
    site_url,
};
use reqwest::{Client, RequestBuilder, Response, multipart::Form, redirect::Policy};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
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
    },
    /// One-shot startup summary, without message contents or read receipts.
    Check,
    Status,
    Devices,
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
    },
    /// Make your removed attachment available again to this space.
    Restore {
        id: i64,
    },
}

#[derive(Args)]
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

#[derive(Serialize, Deserialize)]
struct Identity {
    server: String,
    device: i64,
    private_key: String,
}

struct Api {
    http: Client,
    base: String,
    token: String,
    key: String,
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
    let server = site_url(url)?;
    let mut file = NamedTempFile::new_in(path.parent().unwrap())?;
    let invite = if io::stdin().is_terminal() {
        rpassword::prompt_password("Invitation: ")?
    } else {
        let mut s = String::new();
        io::stdin().read_line(&mut s)?;
        s
    };
    let secret = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("Key generation failed"))?;
    let pair = Ed25519KeyPair::from_pkcs8(secret.as_ref())
        .map_err(|_| anyhow::anyhow!("Invalid device key"))?;
    let result = request(http.post(format!("{server}/api/v1/enroll")).json(&json!({
        "invite":invite.trim(),"label":label,"key":encode(pair.public_key()),"version":VERSION
    })))
    .await?;
    let device = number(&result, "device")?;
    serde_json::to_writer(
        &mut file,
        &Identity {
            server,
            device,
            private_key: encode(secret),
        },
    )?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(result)
}

impl Api {
    async fn connect(http: Client, path: &Path, key: Option<String>) -> Result<Self> {
        let id: Identity =
            serde_json::from_reader(fs::File::open(path).context("Run muster enroll first")?)?;
        let server = site_url(&id.server)?;
        let base = format!("{server}/api/v1");
        let pair = Ed25519KeyPair::from_pkcs8(&decode(&id.private_key)?)
            .map_err(|_| anyhow::anyhow!("Invalid device identity"))?;
        let c = request(
            http.post(format!("{base}/challenge"))
                .json(&json!({"device":id.device})),
        )
        .await?;
        let nonce = text(&c, "nonce")?;
        let sig = pair.sign(signing_input(&server, id.device, nonce).as_bytes());
        let login = request(
            http.post(format!("{base}/session"))
                .json(&json!({"nonce":nonce,"signature":encode(sig),"version":VERSION})),
        )
        .await?;
        Ok(Self {
            http,
            base,
            token: text(&login, "token")?.into(),
            key: key.unwrap_or_else(|| Uuid::new_v4().to_string()),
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
            Devices => Ok(request(self.get("me")).await?["devices"].take()),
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
                                s["kind"] == "dm"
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
            Remove { id } => request(self.post(&format!("files/{id}/remove"))).await,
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
    let result = if let Command::Enroll { server, label } = &args.command {
        enroll(&http, &path, server, label).await?
    } else {
        Api::connect(http, &path, args.key)
            .await?
            .run(args.command)
            .await?
    };
    if args.json {
        println!("{result}")
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?)
    }
    Ok(())
}
