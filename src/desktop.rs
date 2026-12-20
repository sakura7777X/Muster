#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!("Muster desktop supports Windows and macOS; use the web workspace or CLI here.");
}

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    desktop::run()
}

#[cfg(windows)]
fn main() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    if let Err(error) = desktop::run() {
        let message: Vec<_> = format!("无法打开工作区：{error}\0")
            .encode_utf16()
            .collect();
        let title: Vec<_> = "Muster\0".encode_utf16().collect();
        // Both strings are null-terminated and live throughout the modal call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_ICONERROR,
            );
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod desktop {
    use anyhow::{Context, Result, ensure};
    use muster::policy::{Approvals, LocalPolicy, Remote};
    use muster::{Identity, desktop_input, private_dir, site_url};
    use reqwest::{
        Client,
        header::{AUTHORIZATION, HeaderMap, HeaderValue},
        redirect::Policy,
    };
    use serde_json::{Value, json};
    use std::process::{Command, Stdio};
    use std::{
        fs::File,
        path::{Path, PathBuf},
        time::Duration,
    };
    use tao::{
        dpi::{LogicalSize, PhysicalPosition},
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
        window::{Window, WindowBuilder},
    };
    #[cfg(windows)]
    use tao::{
        platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows},
        window::Icon,
    };
    use tray_icon::{
        TrayIconBuilder,
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
    };

    /// The machine's background service is a separate single-instance process. This
    /// shell starts it and, when asked, stops it; closing the window never does.
    fn service_exe() -> Result<PathBuf> {
        Ok(std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "muster.exe"
        } else {
            "muster"
        }))
    }
    fn quiet(cmd: &mut Command) -> &mut Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null())
    }
    fn service_running(home: &Path) -> bool {
        File::options()
            .write(true)
            .open(home.join("daemon.lock"))
            .is_ok_and(|f| f.try_lock().is_err())
    }
    fn start_service(home: &Path) {
        if service_running(home) {
            return;
        }
        let log = File::options()
            .create(true)
            .append(true)
            .open(home.join("daemon.log"))
            .map_or(Stdio::null(), Stdio::from);
        if let Ok(exe) = service_exe() {
            // A second copy exits at once: the first holds the lock.
            let _ = quiet(Command::new(exe).arg("--home").arg(home).arg("daemon"))
                .stderr(log)
                .spawn();
        }
    }
    fn stop_service(home: &Path) {
        // Only trust the recorded process id while the service lock is actually held.
        if !service_running(home) {
            return;
        }
        if let Ok(pid) = std::fs::read_to_string(home.join("daemon.pid")) {
            let pid = pid.trim();
            let _ = if cfg!(windows) {
                quiet(Command::new("taskkill").args(["/F", "/PID", pid])).status()
            } else {
                Command::new("kill").arg(pid).status()
            };
        }
    }

    fn local_state(home: &Path, device: i64) -> Value {
        let policy = LocalPolicy::read(home).unwrap_or_default();
        json!({"device":device,"version":muster::VERSION,"platform":muster::platform(),
            "policy":{"metrics":policy.share_metrics,"files":policy.files,"remote":policy.remote,
                "members":policy.files_members.len(),
                "folder":policy.shared().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))},
            "service":service_running(home),
            "trusted":home.join("releases").join("release.pub").exists()})
    }

    fn switch(home: &Path, key: &str, on: bool) -> Result<()> {
        let mut policy = LocalPolicy::read(home).unwrap_or_default();
        match key {
            "metrics" => policy.share_metrics = on,
            "files" => policy.files = on,
            // A stricter or wider mode chosen on the command line is kept when already on.
            "remote" if on && policy.remote != Remote::Off => {}
            "remote" => policy.remote = if on { Remote::Approve } else { Remote::Off },
            _ => anyhow::bail!("unknown switch"),
        }
        policy.save(home)
    }

    fn scope_text(scope: &str) -> &'static str {
        match scope {
            "view" => "查看本机的资源占用和进程列表",
            "files" => "读写本机的共享文件夹",
            "exec" => "在本机执行命令、打开终端",
            "ssh" => "通过 SSH 登录本机",
            _ => "完全访问本机（命令、终端、SSH 与共享文件夹）",
        }
    }

    /// A request as this computer itself read it from the workspace.
    struct Review {
        terms: muster::GrantTerms,
        seconds: u64,
    }

    /// The page only names a request. What is shown and later signed is read here, with
    /// this computer's own session, so a tampered page cannot swap the requester or terms.
    fn review(home: &Path, site: &str, grant: i64) -> Result<(Value, Review)> {
        let id = Identity::read(home)?;
        let list: Value = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let http = Client::builder()
                    .redirect(Policy::none())
                    .timeout(Duration::from_secs(15))
                    .build()?;
                let token = cli_token(&http, site, &id).await?;
                anyhow::Ok(
                    http.get(format!("{site}/api/v1/access"))
                        .bearer_auth(token)
                        .send()
                        .await?
                        .error_for_status()?
                        .json()
                        .await?,
                )
            })
            .context("无法向工作区核对这项申请")?;
        let g = list["grants"]
            .as_array()
            .and_then(|a| a.iter().find(|g| g["id"] == grant))
            .filter(|g| g["status"] == "pending" && g["incoming"] == true)
            .context("这项申请不存在或已经处理")?;
        let field = |k: &str| g[k].as_str().context("申请内容不完整").map(str::to_owned);
        let number = |k: &str| g[k].as_i64().context("申请内容不完整");
        ensure!(number("device")? == id.device, "请在被访问的那台电脑上批准");
        let seconds = number("seconds")?;
        ensure!((60..=86400).contains(&seconds), "申请时长无效");
        let terms = muster::GrantTerms {
            id: number("id")?,
            target: id.device,
            requester: field("requester")?,
            requester_device: number("from")?,
            key: field("key")?,
            scope: field("scope")?,
            expires: 0,
        };
        let policy = LocalPolicy::read(home).unwrap_or_default();
        let opens = match terms.scope.as_str() {
            "view" => !policy.share_metrics,
            "files" => !policy.files,
            _ => policy.remote == Remote::Off,
        };
        let span = if seconds >= 3600 {
            format!("{} 小时", (seconds as f64 / 360.0).round() / 10.0)
        } else {
            format!("{} 分钟", seconds / 60)
        };
        let card = json!({
            "title":format!("{} 申请访问这台电脑", terms.requester),
            "rows":[
                ["来自", format!("{} 的电脑「{}」（设备 #{}）", terms.requester,
                    g["from_label"].as_str().unwrap_or("未命名"), terms.requester_device)],
                ["想做什么", scope_text(&terms.scope)],
                ["时长", format!("{span}，到期自动断开")],
                ["事由", g["reason"].as_str().unwrap_or_default()],
            ],
            "warn":opens.then_some("批准会同时打开本机对应的开关。"),
            "foot":"批准后可随时在「访问管理」撤销。",
            "yes":"批准",
        });
        Ok((
            card,
            Review {
                terms,
                seconds: seconds as u64,
            },
        ))
    }

    /// Sign with this machine's key and remember the approval locally. The background
    /// service honours this local record, never the server's word.
    fn sign(home: &Path, site: &str, review: Review) -> Result<Value> {
        let id = Identity::read(home)?;
        let mut terms = review.terms;
        terms.expires = muster::policy::now() + review.seconds;
        let signature = id.sign(&terms.input(site))?;
        let (grant, expires, scope) = (terms.id, terms.expires, terms.scope.clone());
        let mut policy = LocalPolicy::read(home).unwrap_or_default();
        let mut local = Approvals::read(home).unwrap_or_default();
        local.0.retain(|a| a.id != grant);
        local.0.push(muster::policy::Approval {
            id: grant,
            requester: terms.requester,
            device: terms.requester_device,
            key: terms.key,
            scope: terms.scope,
            expires,
        });
        local.save(home)?;
        match scope.as_str() {
            "view" => policy.share_metrics = true,
            "files" => policy.files = true,
            "full" => {
                policy.files = true;
                policy.remote = if policy.remote == Remote::Off {
                    Remote::Approve
                } else {
                    policy.remote
                };
            }
            _ if policy.remote == Remote::Off => policy.remote = Remote::Approve,
            _ => {}
        }
        policy.save(home)?;
        Ok(json!({"id":grant,"expires":expires,"signature":signature}))
    }

    /// What a confirmed question goes on to do.
    enum Then {
        Switch(&'static str),
        Mode(Remote),
        Approve(Box<Review>),
        Update(u64),
    }

    /// A question in a small window of its own, drawn by this program and never by the
    /// workspace page. Everything that opens this machine to others passes through here,
    /// so a tampered page cannot answer for the user.
    fn ask(
        target: &EventLoopWindowTarget<Frame>,
        proxy: EventLoopProxy<Frame>,
        parent: &Window,
        card: &Value,
    ) -> Result<(Window, wry::WebView)> {
        #[cfg(windows)]
        const PAGE: &str = "http://muster-ask.localhost/";
        #[cfg(target_os = "macos")]
        const PAGE: &str = "muster-ask://localhost/";
        // `<` never reaches the markup: the card cannot close the script it is embedded in.
        let html = include_str!("desktop-ask.html")
            .replace("/*CARD*/{}", &card.to_string().replace('<', "\\u003c"))
            .into_bytes();
        let window = WindowBuilder::new()
            .with_title("Muster · 本机确认")
            .with_inner_size(LogicalSize::new(460, 300))
            .with_resizable(false)
            .with_visible(false);
        #[cfg(windows)]
        let window = window
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_skip_taskbar(true)
            .with_owner_window(parent.hwnd());
        #[cfg(target_os = "macos")]
        let window = window.with_always_on_top(true);
        #[cfg(target_os = "macos")]
        let _ = parent;
        let window = window.build(target)?;
        let view = WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_custom_protocol("muster-ask".into(), move |_, _| {
                wry::http::Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(html.clone().into())
                    .expect("static question response")
            })
            .with_navigation_handler(|url| url == PAGE)
            .with_ipc_handler(move |msg| {
                if msg.uri() != PAGE {
                    return;
                }
                let event = match msg.body().as_str() {
                    "yes" => Frame::Answer(true),
                    "no" => Frame::Answer(false),
                    body => match body.strip_prefix("h:").and_then(|h| h.parse::<f64>().ok()) {
                        Some(h) => Frame::AskHeight(h.clamp(160.0, 680.0)),
                        None => return,
                    },
                };
                let _ = proxy.send_event(event);
            })
            .with_url("muster-ask://localhost/")
            .build(&window)?;
        Ok((window, view))
    }

    /// Over the middle of the workspace window.
    fn centre(prompt: &Window, parent: &Window) {
        if let Ok(at) = parent.outer_position() {
            let (outer, own) = (parent.outer_size(), prompt.outer_size());
            prompt.set_outer_position(PhysicalPosition::new(
                at.x + (outer.width as i32 - own.width as i32) / 2,
                at.y + (outer.height as i32 - own.height as i32) / 2,
            ));
        }
    }

    async fn cli_token(http: &Client, site: &str, id: &Identity) -> Result<String> {
        let base = format!("{site}/api/v1");
        let challenge: Value = http
            .post(format!("{base}/challenge"))
            .json(&json!({"device":id.device}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let nonce = challenge["nonce"]
            .as_str()
            .context("服务器未返回设备验证请求")?;
        let signature = id.sign(&muster::signing_input(site, id.device, nonce))?;
        let login: Value = http
            .post(format!("{base}/session"))
            .json(&json!({"nonce":nonce,"signature":signature,"version":muster::VERSION}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(login["token"].as_str().context("登录失败")?.to_owned())
    }

    /// Download, verify against the pinned publisher key, prove the new client can
    /// sign in, then swap both programs. The previous pair stays beside them as `.old`.
    #[cfg(windows)]
    fn install_update(home: &Path, site: &str, sequence: u64) -> Result<()> {
        const PROGRAMS: [(&str, &str); 2] =
            [("desktop", "muster-desktop.exe"), ("cli", "muster.exe")];
        let key = muster::release::read_small(&home.join("releases").join("release.pub"), 128)
            .context("这台电脑还没有登记发布公钥，无法验证更新")?;
        // A validly signed but older release must not be installable again.
        let mark = home.join("releases").join("desktop.json");
        let installed: u64 = std::fs::read(&mark)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        ensure!(sequence > installed, "这个版本不比已安装的新");
        let id = Identity::read(home)?;
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("无法确定程序目录")?;
        let stage = dir.join(".update");
        let _ = std::fs::remove_dir_all(&stage);
        std::fs::create_dir_all(&stage)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            let http = Client::builder()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(900))
                .build()?;
            let token = cli_token(&http, site, &id).await?;
            for (artifact, name) in PROGRAMS {
                let base = format!(
                    "{site}/api/v1/updates/{}/{artifact}/{sequence}",
                    muster::platform()
                );
                let get = async |file: &str| {
                    anyhow::Ok(
                        http.get(format!("{base}/{file}"))
                            .bearer_auth(&token)
                            .send()
                            .await?
                            .error_for_status()
                            .context("服务器上没有这个版本的完整安装内容")?
                            .bytes()
                            .await?,
                    )
                };
                let m = muster::release::verify(
                    &get("release.json").await?,
                    &get("release.sig").await?,
                    &key,
                )
                .context("更新签名无效，已放弃")?;
                let kind = if m.artifact.is_empty() {
                    "cli"
                } else {
                    m.artifact.as_str()
                };
                ensure!(
                    m.sequence == sequence && kind == artifact,
                    "更新内容与通知不符"
                );
                let bin = get("muster.bin").await?;
                ensure!(
                    bin.len() as u64 == m.size && muster::digest(&bin) == m.sha256,
                    "下载内容校验失败"
                );
                std::fs::write(stage.join(name), &bin)?;
            }
            anyhow::Ok(())
        })?;
        let healthy = quiet(
            Command::new(stage.join("muster.exe"))
                .arg("--home")
                .arg(home)
                .args(["--json", "check"]),
        )
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
        ensure!(healthy, "新版本无法连接工作区，已保留当前版本");
        stop_service(home);
        std::thread::sleep(Duration::from_millis(600));
        for (i, (_, name)) in PROGRAMS.iter().enumerate() {
            let (current, old) = (dir.join(name), dir.join(format!("{name}.old")));
            let _ = std::fs::remove_file(&old);
            let swapped = std::fs::rename(&current, &old)
                .and_then(|_| std::fs::rename(stage.join(name), &current));
            if let Err(e) = swapped {
                // Put back whatever was already moved, so the installed pair still matches.
                for (_, name) in &PROGRAMS[..=i] {
                    let old = dir.join(format!("{name}.old"));
                    if old.exists() {
                        let _ = std::fs::remove_file(dir.join(name));
                        let _ = std::fs::rename(old, dir.join(name));
                    }
                }
                start_service(home);
                return Err(e).context("无法替换程序文件，已保留当前版本");
            }
        }
        let _ = std::fs::remove_dir_all(&stage);
        std::fs::write(mark, sequence.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    fn install_update(_: &Path, _: &str, _: u64) -> Result<()> {
        anyhow::bail!("请下载新版 Muster.app 并替换当前应用")
    }

    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    enum Frame {
        Minimize,
        Maximize,
        Close,
        Show,
        /// A tray checkbox: the switch name and its new state.
        Switch(&'static str),
        CutOff,
        /// A request from the workspace page, as JSON.
        Local(String),
        Updated(Option<String>),
        /// The confirmation window measured itself and is ready to be shown.
        AskHeight(f64),
        Answer(bool),
        Quit,
        QuitAll,
        #[cfg(windows)]
        ToggleStartup,
    }

    #[derive(serde::Deserialize)]
    struct Setup {
        site: String,
        label: String,
        invite: String,
    }
    enum SetupEvent {
        Attempt(Setup),
        Finished(bool),
    }

    fn enroll_from_form(path: &Path, setup: Setup) -> Result<()> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let http = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .build()?;
        rt.block_on(muster::enroll_device(
            &http,
            path,
            &setup.site,
            &setup.label,
            &setup.invite,
        ))?;
        Ok(())
    }

    fn first_run(home: PathBuf) -> Result<()> {
        #[cfg(windows)]
        const PAGE: &str = "http://muster-setup.localhost/";
        #[cfg(target_os = "macos")]
        const PAGE: &str = "muster-setup://localhost/";
        private_dir(&home)?;
        let events = EventLoopBuilder::<SetupEvent>::with_user_event().build();
        let proxy = events.create_proxy();
        let input = proxy.clone();
        let window = WindowBuilder::new()
            .with_title("Muster · 登记电脑")
            .with_inner_size(LogicalSize::new(510, 540))
            .build(&events)?;
        let view = WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_custom_protocol("muster-setup".into(), |_, _| {
                wry::http::Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(include_bytes!("desktop-enroll.html").as_slice().into())
                    .expect("static setup response")
            })
            .with_navigation_handler(|url| url == PAGE)
            .with_ipc_handler(move |msg| {
                if msg.uri() == PAGE
                    && msg.body().len() <= 2048
                    && let Ok(setup) = serde_json::from_str(msg.body())
                {
                    let _ = input.send_event(SetupEvent::Attempt(setup));
                }
            })
            .with_url("muster-setup://localhost/")
            .build(&window)?;
        let mut busy = false;
        events.run(move |event, _, flow| {
            let _keep = &window;
            *flow = ControlFlow::Wait;
            match event {
                Event::UserEvent(SetupEvent::Attempt(setup)) if !busy => {
                    busy = true;
                    let path = home.join("identity.json");
                    let done = proxy.clone();
                    std::thread::spawn(move || {
                        let ok = enroll_from_form(&path, setup).is_ok();
                        let _ = done.send_event(SetupEvent::Finished(ok));
                    });
                }
                Event::UserEvent(SetupEvent::Finished(ok)) => {
                    busy = false;
                    if ok {
                        if std::env::current_exe().and_then(|exe|std::process::Command::new(exe).spawn()).is_ok() {
                            *flow = ControlFlow::Exit;
                        } else {
                            let _=view.evaluate_script("document.querySelector('#status').textContent='登记已完成，请关闭并重新打开 Muster。'");
                        }
                    } else {
                        let _ = view.evaluate_script("window.enrollmentFailed()");
                    }
                }
                Event::WindowEvent{event:WindowEvent::CloseRequested,..}=>*flow=ControlFlow::Exit,
                _=>{}
            }
        })
    }

    async fn authorize(site: &str, id: &Identity) -> Result<HeaderMap> {
        let challenge: Value = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?
            .post(format!("{site}/api/v1/challenge"))
            .json(&json!({"device":id.device}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let nonce = challenge["nonce"]
            .as_str()
            .context("服务器未返回设备验证请求")?;
        ensure!(
            nonce.len() == 64 && nonce.bytes().all(|c| c.is_ascii_hexdigit()),
            "设备验证请求无效"
        );
        let signature = id.sign(&desktop_input(site, id.device, nonce))?;
        let mut value = HeaderValue::from_str(&format!("Muster {nonce}.{signature}"))?;
        value.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, value);
        Ok(headers)
    }

    pub fn run() -> Result<()> {
        let home = std::env::var_os("MUSTER_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|p| p.join(".muster")))
            .context("无法确定用户目录")?;
        if !home.join("identity.json").try_exists()? {
            return first_run(home);
        }
        // Started at sign-in: stay in the tray and keep trying while the network comes up.
        let background = std::env::args().any(|a| a == "--background");
        let id = Identity::read(&home).context("这台电脑尚未登记，请先运行 muster enroll")?;
        let site = site_url(&id.server)?;
        let device = id.device;
        start_service(&home);
        if let Ok(exe) = std::env::current_exe() {
            for name in ["muster-desktop.exe.old", "muster.exe.old"] {
                let _ = std::fs::remove_file(exe.with_file_name(name));
            }
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let headers = loop {
            match rt.block_on(authorize(&site, &id)) {
                Ok(headers) => break headers,
                Err(_) if background => std::thread::sleep(Duration::from_secs(10)),
                Err(e) => return Err(e).context("连接服务器失败，请检查网络后重新打开"),
            }
        };
        drop(id);
        drop(rt);
        let data = home.join("desktop");
        private_dir(&data)?;
        let mut context = WebContext::new(Some(data));
        let events = EventLoopBuilder::<Frame>::with_user_event().build();
        let proxy = events.create_proxy();
        #[cfg(windows)]
        let icon =
            Icon::from_path(std::env::current_exe()?.with_file_name("Muster.ico"), None).ok();
        let window = WindowBuilder::new().with_title("Muster");
        #[cfg(windows)]
        let window = window
            .with_window_icon(icon)
            .with_decorations(false)
            .with_undecorated_shadow(true);
        let window = window
            .with_inner_size(LogicalSize::new(1160, 800))
            .with_min_inner_size(LogicalSize::new(360, 480))
            .with_visible(!background)
            .build(&events)?;
        let root = format!("{site}/");
        let page = root.clone();
        let policy = LocalPolicy::read(&home).unwrap_or_default();
        let menu = Menu::new();
        let show = MenuItem::with_id("show", "打开工作区", true, None);
        let metrics = CheckMenuItem::with_id(
            "metrics",
            "允许上报设备资源",
            true,
            policy.share_metrics,
            None,
        );
        let files =
            CheckMenuItem::with_id("files", "允许成员读写本机共享夹", true, policy.files, None);
        let remote = CheckMenuItem::with_id(
            "remote",
            "允许其他设备申请访问本机（命令 / SSH）",
            true,
            policy.remote != Remote::Off,
            None,
        );
        let cutoff = MenuItem::with_id("cutoff", "立即切断全部远程访问", true, None);
        let quit = MenuItem::with_id("quit", "退出界面（后台服务继续运行）", true, None);
        let quit_all = MenuItem::with_id("quit_all", "退出并停止后台服务", true, None);
        menu.append_items(&[&show, &metrics, &files, &remote, &cutoff])?;
        #[cfg(windows)]
        let startup = CheckMenuItem::with_id(
            "startup",
            "登录 Windows 后启动",
            true,
            startup_enabled(),
            None,
        );
        #[cfg(windows)]
        menu.append(&startup)?;
        menu.append_items(&[&quit, &quit_all])?;
        let mut pixels = Vec::with_capacity(32 * 32 * 4);
        for y in 0i32..32 {
            for x in 0i32..32 {
                let on = (7..=24).contains(&y)
                    && (x == 7
                        || x == 8
                        || x == 23
                        || x == 24
                        || ((8..=23).contains(&x) && (y - 7 - (x - 8).min(23 - x)).abs() <= 1));
                pixels.extend(if on {
                    [232, 208, 169, 255]
                } else {
                    [44, 41, 38, 255]
                });
            }
        }
        let _tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Muster")
            .with_icon(tray_icon::Icon::from_rgba(pixels, 32, 32)?)
            .build()?;
        let tray_proxy = events.create_proxy();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let action = match e.id.as_ref() {
                "show" => Frame::Show,
                "metrics" => Frame::Switch("metrics"),
                "files" => Frame::Switch("files"),
                "remote" => Frame::Switch("remote"),
                "cutoff" => Frame::CutOff,
                "quit" => Frame::Quit,
                "quit_all" => Frame::QuitAll,
                #[cfg(windows)]
                "startup" => Frame::ToggleStartup,
                _ => return,
            };
            let _ = tray_proxy.send_event(action);
        })));
        let ipc_root = root.clone();
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_incognito(true)
            .with_devtools(false)
            .with_initialization_script(format!(
                "window.musterFrame={};window.musterDesktop={}",
                cfg!(windows),
                json!({"version":muster::VERSION,"platform":muster::platform(),"device":device})
            ))
            .with_ipc_handler(move |request| {
                if request.uri().to_string() != page
                    && !request.uri().to_string().starts_with(&ipc_root)
                {
                    return;
                }
                let command = match request.body().as_str() {
                    "minimize" => Frame::Minimize,
                    "maximize" => Frame::Maximize,
                    "close" => Frame::Close,
                    body if body.starts_with('{') && body.len() <= 4096 => {
                        Frame::Local(body.to_owned())
                    }
                    _ => return,
                };
                let _ = proxy.send_event(command);
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_navigation_handler(move |url| url.starts_with(&root))
            .with_url_and_headers(format!("{site}/api/v1/desktop/open"), headers)
            .build(&window)?;
        let worker = events.create_proxy();
        let emit = |webview: &wry::WebView, name: &str, detail: &Value| {
            let _ = webview.evaluate_script(&format!(
                "window.dispatchEvent(new CustomEvent('{name}',{{detail:{detail}}}))"
            ));
        };
        let mut prompt: Option<(Window, wry::WebView, Then)> = None;
        events.run(move |event, target, flow| {
            let _keep_alive = (&window, &webview, &context, &_tray);
            *flow = ControlFlow::Wait;
            // After any local change: the tray and the page both show what is on disk.
            let sync = || {
                let policy = LocalPolicy::read(&home).unwrap_or_default();
                metrics.set_checked(policy.share_metrics);
                files.set_checked(policy.files);
                remote.set_checked(policy.remote != Remote::Off);
                if !service_running(&home) {
                    start_service(&home);
                }
                emit(&webview, "muster-local", &local_state(&home, device));
            };
            match event {
                Event::UserEvent(Frame::Minimize) => window.set_minimized(true),
                Event::UserEvent(Frame::Maximize) => window.set_maximized(!window.is_maximized()),
                Event::UserEvent(Frame::Show) => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                }
                // The tray is native: the click itself is the owner's decision.
                Event::UserEvent(Frame::Switch(key)) => {
                    let on = match key {
                        "metrics" => metrics.is_checked(),
                        "files" => files.is_checked(),
                        _ => remote.is_checked(),
                    };
                    let _ = switch(&home, key, on);
                    sync();
                }
                Event::UserEvent(Frame::CutOff) => {
                    let _ = LocalPolicy::cut_off(&home);
                    sync();
                }
                Event::UserEvent(Frame::Local(body)) => {
                    let v: Value = serde_json::from_str(&body).unwrap_or_default();
                    let mut question: Option<(Value, Then)> = None;
                    match v["local"].as_str() {
                        // One question at a time; the open one comes back to the front.
                        Some("set" | "approve" | "update") if prompt.is_some() => {
                            if let Some((w, ..)) = &prompt {
                                w.set_focus();
                            }
                        }
                        Some("set") => {
                            let policy = LocalPolicy::read(&home).unwrap_or_default();
                            let key = match v["key"].as_str() {
                                Some("metrics") => "metrics",
                                Some("files") => "files",
                                Some("remote") => "remote",
                                _ => "",
                            };
                            // Closing or narrowing is immediate; opening is confirmed outside the page.
                            match (key, &v["value"]) {
                                ("", _) => {}
                                (_, Value::Bool(false)) => {
                                    let _ = switch(&home, key, false);
                                }
                                ("remote", Value::String(mode)) if mode == "approve" => {
                                    if policy.remote == Remote::Managed {
                                        let mut policy = policy;
                                        policy.remote = Remote::Approve;
                                        let _ = policy.save(&home);
                                    }
                                }
                                ("remote", Value::String(mode)) if mode == "managed" => {
                                    question = Some((
                                        json!({
                                            "title":"把这台电脑设为托管（无人值守）？",
                                            "lines":["适合没有人看着的云电脑。工作区的主人和这台电脑的管理者可以直接执行命令、打开终端和 SSH；其他成员的申请由主人在工作区批准，不再需要在这台电脑上确认。"],
                                            "warn":"不要在你自己日常使用的电脑上打开。",
                                            "yes":"设为托管"}),
                                        Then::Mode(Remote::Managed),
                                    ));
                                }
                                ("metrics", Value::Bool(true)) => {
                                    question = Some((
                                        json!({
                                            "title":"允许上报这台电脑的资源？",
                                            "lines":["CPU、内存、磁盘和网速会显示在看板上，有权限的成员可以查看进程列表。"],
                                            "yes":"允许上报"}),
                                        Then::Switch("metrics"),
                                    ));
                                }
                                ("files", Value::Bool(true)) => {
                                    let folder = policy
                                        .shared()
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default();
                                    question = Some((
                                        json!({
                                            "title":"允许成员读写本机的共享文件夹？",
                                            "lines":["只开放下面这个文件夹，其他位置的文件不会被访问。"],
                                            "rows":[["共享文件夹", folder]],
                                            "yes":"允许"}),
                                        Then::Switch("files"),
                                    ));
                                }
                                ("remote", Value::Bool(true)) => {
                                    question = Some((
                                        json!({
                                            "title":"允许其他设备申请访问这台电脑？",
                                            "lines":["包括执行命令、终端和 SSH。打开后，每一次访问仍然要在这台电脑上逐个批准。"],
                                            "yes":"允许申请"}),
                                        Then::Switch("remote"),
                                    ));
                                }
                                _ => {}
                            }
                        }
                        Some("cutoff") => {
                            let _ = LocalPolicy::cut_off(&home);
                        }
                        Some("approve") => {
                            let id = v["id"].as_i64().unwrap_or_default();
                            match review(&home, &site, id) {
                                Ok((card, review)) => {
                                    question = Some((card, Then::Approve(Box::new(review))))
                                }
                                Err(e) => emit(
                                    &webview,
                                    "muster-approved",
                                    &json!({"id":id,"error":format!("{e:#}")}),
                                ),
                            }
                        }
                        Some("forget") => {
                            if let (Ok(mut local), Some(id)) =
                                (Approvals::read(&home), v["id"].as_i64())
                            {
                                local.0.retain(|a| a.id != id);
                                let _ = local.save(&home);
                            }
                        }
                        Some("update") => {
                            let version = v["version"]
                                .as_str()
                                .unwrap_or("新版本")
                                .chars()
                                .take(40)
                                .collect::<String>();
                            if let Some(sequence) = v["sequence"].as_u64() {
                                question = Some((
                                    json!({
                                        "title":format!("安装 Muster {version}？"),
                                        "lines":["会先验证发布签名，安装完成后自动重新打开。"],
                                        "yes":"安装"}),
                                    Then::Update(sequence),
                                ));
                            }
                        }
                        _ => {}
                    }
                    if let Some((mut card, then)) = question {
                        if v["theme"] == "light" {
                            card["theme"] = json!("light");
                        }
                        window.set_visible(true);
                        window.set_minimized(false);
                        match ask(target, worker.clone(), &window, &card) {
                            Ok((w, view)) => prompt = Some((w, view, then)),
                            Err(e) => {
                                if let Then::Approve(r) = then {
                                    emit(
                                        &webview,
                                        "muster-approved",
                                        &json!({"id":r.terms.id,"error":format!("{e:#}")}),
                                    );
                                }
                            }
                        }
                    }
                    sync();
                }
                Event::UserEvent(Frame::AskHeight(height)) => {
                    if let Some((w, ..)) = &prompt {
                        w.set_inner_size(LogicalSize::new(460.0, height));
                        centre(w, &window);
                        w.set_visible(true);
                        w.set_focus();
                    }
                }
                Event::UserEvent(Frame::Answer(yes)) => {
                    if let Some((w, view, then)) = prompt.take() {
                        drop(view);
                        drop(w);
                        window.set_focus();
                        match then {
                            Then::Switch(key) if yes => {
                                let _ = switch(&home, key, true);
                            }
                            Then::Mode(mode) if yes => {
                                let mut policy = LocalPolicy::read(&home).unwrap_or_default();
                                policy.remote = mode;
                                let _ = policy.save(&home);
                            }
                            Then::Approve(review) => {
                                let id = review.terms.id;
                                let detail = if yes {
                                    sign(&home, &site, *review).unwrap_or_else(
                                        |e| json!({"id":id,"error":format!("{e:#}")}),
                                    )
                                } else {
                                    json!({"id":id,"declined":true})
                                };
                                emit(&webview, "muster-approved", &detail);
                            }
                            Then::Update(sequence) if yes => {
                                let (home, site, done) =
                                    (home.clone(), site.clone(), worker.clone());
                                std::thread::spawn(move || {
                                    let error = install_update(&home, &site, sequence)
                                        .err()
                                        .map(|e| format!("{e:#}"));
                                    let _ = done.send_event(Frame::Updated(error));
                                });
                            }
                            _ => {}
                        }
                        sync();
                    }
                }
                Event::UserEvent(Frame::Updated(None)) => {
                    if std::env::current_exe().and_then(|exe| Command::new(exe).spawn()).is_ok() {
                        *flow = ControlFlow::Exit;
                    }
                }
                Event::UserEvent(Frame::Updated(Some(error))) => {
                    emit(&webview, "muster-update", &json!({"error":error}));
                }
                #[cfg(windows)]
                Event::UserEvent(Frame::ToggleStartup) => {
                    let _ = set_startup(startup.is_checked());
                    startup.set_checked(startup_enabled());
                }
                Event::UserEvent(Frame::Quit) => {
                    // With every switch off there is nothing for the service to do.
                    let policy = LocalPolicy::read(&home).unwrap_or_default();
                    if !policy.share_metrics && !policy.files && policy.remote == Remote::Off {
                        stop_service(&home);
                    }
                    *flow = ControlFlow::Exit;
                }
                Event::UserEvent(Frame::QuitAll) => {
                    stop_service(&home);
                    *flow = ControlFlow::Exit;
                }
                Event::UserEvent(Frame::Close) => window.set_visible(false),
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    window_id,
                    ..
                } => {
                    if window_id == window.id() {
                        window.set_visible(false);
                    } else {
                        let _ = worker.send_event(Frame::Answer(false));
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(_),
                    window_id,
                    ..
                } if window_id == window.id() => {
                    let _ = webview.evaluate_script(&format!(
                        "window.dispatchEvent(new CustomEvent('muster-resize',{{detail:{}}}))",
                        window.is_maximized()
                    ));
                }
                _ => {}
            }
        })
    }
    #[cfg(windows)]
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    #[cfg(windows)]
    fn startup_enabled() -> bool {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .and_then(|k| k.get_value::<String, _>("Muster"))
            .is_ok()
    }
    #[cfg(windows)]
    fn set_startup(on: bool) -> Result<()> {
        let (k, _) =
            winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
        if on {
            k.set_value(
                "Muster",
                &format!("\"{}\" --background", std::env::current_exe()?.display()),
            )?;
        } else if startup_enabled() {
            k.delete_value("Muster")?;
        }
        Ok(())
    }
}
