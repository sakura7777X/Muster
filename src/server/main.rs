mod admin;
mod auth;
mod db;
mod feed;
mod post;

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
    routing::{get, post},
};
use clap::{Parser, Subcommand};
use db::Db;
use muster::{MAX_FILE, VERSION, site_url};
use serde_json::json;
use tokio::sync::Semaphore;
use tower_http::services::ServeDir;
use uuid::Uuid;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder};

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
    /// Create an ordinary member and issue its first invitation.
    Add {
        member: String,
    },
    /// Add a device to an existing member, including access to their history.
    Invite {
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
    },
}

#[derive(Clone)]
struct App {
    db: Db,
    root: PathBuf,
    origin: String,
    site: String,
    cookie_path: String,
    webauthn: Arc<Webauthn>,
    challenges: Arc<Mutex<auth::Challenges>>,
    uploads: Arc<Semaphore>,
    reserved: Arc<AtomicU64>,
    quota: u64,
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
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert("x-request-id", Uuid::new_v4().to_string().parse().unwrap());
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
    } = command
    else {
        return admin::execute(&data, command);
    };
    let site = site_url(&site)?;
    let mut url = Url::parse(&site)?;
    let prefix = url.path().trim_end_matches('/').to_owned();
    // WebAuthn checks the browser origin; device signatures also include the mount.
    url.set_path("/");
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
    let conn = db::open(&data, false)?;
    ensure!(
        !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM metadata WHERE key='backup_only')",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "Use restore to open a backup in a fresh data directory"
    );
    let app = App {
        db: Db(Arc::new(Mutex::new(conn))),
        root: data,
        origin,
        site: site.clone(),
        cookie_path: format!("{prefix}/"),
        webauthn: Arc::new(
            WebauthnBuilder::new(url.domain().unwrap(), &url)?
                .rp_name("Muster")
                .build()?,
        ),
        challenges: Default::default(),
        uploads: Arc::new(Semaphore::new(6)),
        reserved: Default::default(),
        quota: storage_mib.saturating_mul(1024 * 1024),
    };
    let api = Router::new()
        .route("/health", get(async || Json(json!({"version":VERSION}))))
        .route("/enroll", post(auth::enroll))
        .route("/challenge", post(auth::challenge))
        .route("/session", post(auth::login))
        .route("/desktop/open", get(auth::desktop_open))
        .route("/web/start", post(auth::web_start))
        .route("/web/finish", post(auth::web_finish))
        .route("/logout", post(auth::logout))
        .route("/me", get(feed::overview))
        .route("/messages", get(feed::messages))
        .route("/projects", post(feed::project))
        .route("/read", post(feed::read))
        .route("/uploads/check", post(post::check))
        .route("/files/{id}", get(post::download))
        .route("/files/{id}/{operation}", post(post::visibility))
        .layer(DefaultBodyLimit::max(65536))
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
