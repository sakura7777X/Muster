mod access;
mod admin;
mod auth;
mod avatar;
mod browser;
mod db;
mod drive;
mod feed;
mod live;
mod manage;
mod post;
mod remote;
mod updates;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicU64},
};

use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use clap::{Parser, Subcommand, ValueEnum};
use db::Db;
use muster::{MAX_FILE, VERSION, site_url};
use serde_json::json;
use tokio::sync::Semaphore;
use tower_http::services::ServeDir;
use url::Url;
use uuid::Uuid;

#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long, global = true, env = "MUSTER_DATA", default_value = "data")]
    data: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the only owner and print a 15-minute single-use invitation.
    Init {
        owner: String,
    },
    /// Create a member. Restricted members need exactly one agent as manager.
    Add {
        member: String,
        #[arg(long, value_enum, default_value = "agent")]
        role: Role,
        #[arg(long)]
        manager: Option<String>,
    },
    /// Move a restricted member to a new, empty box; revoke its credentials.
    Reassign {
        member: String,
        #[arg(long)]
        manager: String,
    },
    /// Change an existing agent/chief without changing its conversations.
    SetRole {
        member: String,
        role: Role,
    },
    Members,
    /// Clear a browser device lockout or a trusted proxy source IP lockout.
    Unban {
        #[arg(long, group = "source", required_unless_present = "device")]
        ip: Option<std::net::IpAddr>,
        #[arg(long, group = "source", required_unless_present = "ip")]
        device: Option<i64>,
    },
    /// Add a device to an existing member, including access to their history.
    Invite {
        member: String,
    },
    /// Configure this member's browser PIN from a hidden prompt or stdin.
    SetPin {
        member: String,
    },
    /// Issue a single-use, browser-only key for this member.
    WebKey {
        member: String,
    },
    Devices,
    Revoke {
        device: i64,
    },
    Disable {
        member: String,
    },
    /// Invalidate all devices and invitations, then issue a fresh invitation.
    Recover {
        member: String,
    },
    Audit,
    /// Close every session, invitation and approval; everyone signs in again.
    PanicReset {
        #[arg(long, required = true)]
        confirmed: bool,
    },
    /// Host a signed bundle made by `muster-release publish` for enrolled machines.
    Release {
        bundle: PathBuf,
    },
    Releases,
    /// Point machines at a hosted release: everyone, one role, or one device.
    Rollout {
        sequence: i64,
        #[arg(long, value_parser = ["owner", "chief", "agent", "restricted", "dropzone"])]
        role: Option<String>,
        #[arg(long)]
        device: Option<i64>,
    },
    /// Create a verified snapshot in a new directory.
    Backup {
        destination: PathBuf,
    },
    /// Restore into a new --data directory. All members must re-enroll.
    Restore {
        snapshot: PathBuf,
    },
    Serve {
        /// External HTTPS URL, optionally with a single mount path (e.g. /muster).
        #[arg(long, env = "MUSTER_ORIGIN", default_value = "http://localhost:8787")]
        origin: String,
        #[arg(long, default_value_t = 8787)]
        port: u16,
        #[arg(long, default_value = "web/dist")]
        web: PathBuf,
        #[arg(long, default_value_t = 10240)]
        storage_mib: u64,
        /// Refuse browser sign-ins that arrive without the proxy's X-Forwarded-For.
        #[arg(long)]
        proxy_client_ip: bool,
        /// Optional owner-only server name and approximate map location.
        #[arg(long, env = "MUSTER_HOST_LABEL", default_value = "")]
        host_label: String,
        #[arg(long, env = "MUSTER_HOST_CITY", default_value = "")]
        host_city: String,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Role {
    Agent,
    Chief,
    Restricted,
    Dropzone,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Chief => "chief",
            Self::Restricted => "restricted",
            Self::Dropzone => "dropzone",
        }
    }
}

#[derive(Clone)]
struct App {
    db: Db,
    root: PathBuf,
    origin: String,
    site: String,
    cookie_path: String,
    challenges: Arc<Mutex<auth::Challenges>>,
    uploads: Arc<Semaphore>,
    reserved: Arc<AtomicU64>,
    quota: u64,
    proxy_client_ip: bool,
    events: tokio::sync::broadcast::Sender<live::Change>,
    sockets: Arc<Semaphore>,
    transfer_sockets: Arc<Semaphore>,
    probes: Arc<Mutex<live::Probes>>,
    host_label: String,
    host_city: String,
    hub: Arc<Mutex<remote::Hub>>,
    kills: tokio::sync::broadcast::Sender<remote::Kill>,
    remotes: Arc<Semaphore>,
}

async fn protect(State(app): State<App>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let foreign = h
        .get(header::ORIGIN)
        .is_some_and(|o| o != app.origin.as_str());
    let browser_write = req.method() != Method::GET
        && (h.contains_key(header::COOKIE) || req.uri().path().starts_with("/api/v1/web/"));
    let mut res = if foreign || (browser_write && !h.contains_key(header::ORIGIN)) {
        db::Error(StatusCode::FORBIDDEN, "invalid_origin").into_response()
    } else {
        next.run(req).await
    };
    let headers = res.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    let socket_origin = app.origin.replacen("http", "ws", 1);
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(&format!(
        "default-src 'self'; connect-src 'self' {socket_origin}; img-src 'self' blob:; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")).expect("validated origin"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert("x-request-id", Uuid::new_v4().to_string().parse().unwrap());
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    res
}

#[tokio::main]
async fn main() -> Result<()> {
    let Args { data, command } = Args::parse();
    let Command::Serve {
        origin: site,
        port,
        web,
        storage_mib,
        proxy_client_ip,
        host_label,
        host_city,
    } = command
    else {
        return admin::execute(&data, command);
    };
    let site = site_url(&site)?;
    let url = Url::parse(&site)?;
    let prefix = url.path().trim_end_matches('/').to_owned();
    let origin = url.origin().ascii_serialization();
    ensure!(
        web.join("index.html").is_file(),
        "Build web/ first or set --web"
    );
    ensure!(
        !data.canonicalize()?.starts_with(web.canonicalize()?)
            && !web.canonicalize()?.starts_with(data.canonicalize()?),
        "Web and data directories must be separate"
    );
    let _guard = admin::server_lock(&data)?;
    let conn = db::open(&data, false, true)?;
    ensure!(
        !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='backup_only')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "Use restore to open a backup in a fresh data directory"
    );
    conn.execute(
        "UPDATE remote_sessions SET ended=unixepoch(),outcome='server_restart' WHERE ended IS NULL",
        [],
    )?;
    let app = App {
        db: Db(Arc::new(Mutex::new(conn))),
        root: data,
        origin,
        site: site.clone(),
        cookie_path: format!("{prefix}/"),
        challenges: Default::default(),
        uploads: Arc::new(Semaphore::new(6)),
        reserved: Default::default(),
        quota: storage_mib.saturating_mul(1024 * 1024),
        proxy_client_ip,
        events: tokio::sync::broadcast::channel(128).0,
        sockets: Arc::new(Semaphore::new(128)),
        transfer_sockets: Arc::new(Semaphore::new(16)),
        probes: Default::default(),
        host_label,
        host_city,
        hub: Default::default(),
        kills: tokio::sync::broadcast::channel(64).0,
        remotes: Arc::new(Semaphore::new(64)),
    };
    tokio::spawn(live::sample_host(app.clone()));
    tokio::spawn(drive::janitor(app.clone()));
    let api = Router::new()
        .route("/health", get(async || Json(json!({"version":VERSION}))))
        .route("/enroll", post(auth::enroll))
        .route("/challenge", post(auth::challenge))
        .route("/session", post(auth::login))
        .route("/desktop/open", get(auth::desktop_open))
        .route("/web/bind", post(browser::bind))
        .route("/web/lock", post(browser::lock))
        .route("/web/unlock", post(browser::unlock))
        .route("/web/activity", post(browser::activity))
        .route("/web/key", post(browser::issue))
        .route("/web/revoke", post(browser::revoke))
        .route("/logout", post(auth::logout))
        .route("/me", get(feed::overview))
        .route(
            "/me/avatar",
            post(avatar::save).layer(DefaultBodyLimit::max(140_000)),
        )
        .route("/avatars/{revision}", get(avatar::read))
        .route("/ws", get(live::socket))
        .route("/probe", post(live::report))
        .route("/fleet", get(live::fleet))
        .route("/devices/{id}/metrics", get(live::metrics))
        .route("/devices/{id}/processes", get(remote::processes))
        .route("/link", get(remote::link))
        .route("/remote/open", get(remote::open))
        .route("/remote/accept/{session}", get(remote::accept))
        .route("/access", get(access::list))
        .route("/access/route", get(access::route))
        .route("/access/grants", post(access::request))
        .route("/access/grants/{id}/{op}", post(access::decide))
        .route("/access/cutoff", post(access::cutoff))
        .route("/updates/check", get(updates::check))
        .route(
            "/updates/{platform}/{artifact}/{sequence}/{file}",
            get(updates::fetch),
        )
        .route("/admin/overview", get(manage::overview))
        .route("/admin/{action}", post(manage::act))
        .route("/devices/{id}/profile", post(feed::profile))
        .route(
            "/devices/{id}/avatar",
            post(avatar::device).layer(DefaultBodyLimit::max(140_000)),
        )
        .route("/messages", get(feed::messages))
        .route("/projects", post(feed::project))
        .route("/read", post(feed::read))
        .route("/uploads/check", post(post::check))
        .route("/drive", get(drive::list))
        .route("/drive/mkdir", post(drive::mkdir))
        .route("/drive/uploads", post(drive::start))
        .route("/drive/uploads/{id}/finish", post(drive::finish))
        .route("/drive/uploads/{id}/cancel", post(drive::abort))
        .route("/drive/nodes/{id}", get(drive::download))
        .route("/drive/nodes/{id}/move", post(drive::relocate))
        .route("/drive/nodes/{id}/{op}", post(drive::change))
        .route("/files/{id}", get(post::download))
        .route("/files/{id}/{operation}", post(post::visibility))
        .layer(DefaultBodyLimit::max(65536))
        .route("/drive/uploads/{id}", put(drive::part))
        .route("/drive/uploads/{id}/stream", get(drive::stream))
        .route(
            "/post",
            post(post::publish).layer(DefaultBodyLimit::max(MAX_FILE as usize + 65536)),
        );
    let router = Router::new()
        .nest("/api/v1", api)
        .fallback_service(ServeDir::new(web))
        .layer(middleware::from_fn_with_state(app.clone(), protect))
        .with_state(app);
    let router = if prefix.is_empty() {
        router
    } else {
        let mount = format!("{prefix}/");
        let redirect = Redirect::permanent(&mount);
        Router::new()
            .route(&prefix, get(async move || redirect))
            .nest_service(&mount, router)
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    eprintln!("Muster {VERSION} | {site} -> {}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}
