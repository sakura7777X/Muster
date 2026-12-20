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
    use muster::policy::LocalPolicy;
    use muster::{Identity, desktop_input, private_dir, site_url};
    use reqwest::{
        Client,
        header::{AUTHORIZATION, HeaderMap, HeaderValue},
        redirect::Policy,
    };
    use serde_json::{Value, json};
    use std::process::{Child, Command, Stdio};
    use std::{
        fs::File,
        path::{Path, PathBuf},
        time::Duration,
    };
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        window::WindowBuilder,
    };
    #[cfg(windows)]
    use tao::{
        platform::windows::{IconExtWindows, WindowBuilderExtWindows},
        window::Icon,
    };
    use tray_icon::{
        TrayIconBuilder,
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
    };

    struct Companion(Option<Child>);
    impl Companion {
        fn stop(&mut self) {
            if let Some(mut p) = self.0.take() {
                let _ = p.kill();
                let _ = p.wait();
            }
        }
        fn start(&mut self, home: &Path) -> Result<()> {
            self.stop();
            let exe = std::env::current_exe()?.with_file_name(if cfg!(windows) {
                "muster.exe"
            } else {
                "muster"
            });
            let mut cmd = Command::new(exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            self.0 = Some(
                cmd.arg("--home")
                    .arg(home)
                    .arg("daemon")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
            Ok(())
        }
    }
    impl Drop for Companion {
        fn drop(&mut self) {
            self.stop();
        }
    }
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    enum Frame {
        Minimize,
        Maximize,
        Close,
        Show,
        ToggleProbe,
        Quit,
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
        let id: Identity = serde_json::from_reader(
            File::open(home.join("identity.json"))
                .context("这台电脑尚未登记，请先运行 muster enroll")?,
        )?;
        let site = site_url(&id.server)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let headers = rt
            .block_on(authorize(&site, &id))
            .context("连接服务器失败，请检查网络后重新打开")?;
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
            .build(&events)?;
        let root = format!("{site}/");
        let page = root.clone();
        let menu = Menu::new();
        let show = MenuItem::with_id("show", "打开工作区", true, None);
        let probe = CheckMenuItem::with_id(
            "probe",
            "允许本机上报资源",
            true,
            LocalPolicy::read(&home).is_ok_and(|p| p.share_metrics),
            None,
        );
        let quit = MenuItem::with_id("quit", "退出 Muster", true, None);
        menu.append_items(&[&show, &probe])?;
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
        menu.append(&quit)?;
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
        let mut companion = Companion(None);
        if probe.is_checked() && companion.start(&home).is_err() {
            probe.set_checked(false);
        }
        let tray_proxy = events.create_proxy();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let action = match e.id.as_ref() {
                "show" => Frame::Show,
                "probe" => Frame::ToggleProbe,
                "quit" => Frame::Quit,
                #[cfg(windows)]
                "startup" => Frame::ToggleStartup,
                _ => return,
            };
            let _ = tray_proxy.send_event(action);
        })));
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_incognito(true)
            .with_devtools(false)
            .with_initialization_script(if cfg!(windows) {
                "window.musterFrame=true"
            } else {
                "window.musterFrame=false"
            })
            .with_ipc_handler(move |request| {
                if request.uri().to_string() != page {
                    return;
                }
                let command = match request.body().as_str() {
                    "minimize" => Frame::Minimize,
                    "maximize" => Frame::Maximize,
                    "close" => Frame::Close,
                    _ => return,
                };
                let _ = proxy.send_event(command);
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_navigation_handler(move |url| url.starts_with(&root))
            .with_url_and_headers(format!("{site}/api/v1/desktop/open"), headers)
            .build(&window)?;
        events.run(move |event, _, flow| {
            let _keep_alive = (&window, &webview, &context, &_tray);
            *flow = ControlFlow::Wait;
            match event {
                Event::UserEvent(Frame::Minimize) => window.set_minimized(true),
                Event::UserEvent(Frame::Maximize) => window.set_maximized(!window.is_maximized()),
                Event::UserEvent(Frame::Show) => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                }
                Event::UserEvent(Frame::ToggleProbe) => {
                    let enabled = probe.is_checked() && companion.start(&home).is_ok();
                    if (LocalPolicy {
                        share_metrics: enabled,
                    })
                    .save(&home)
                    .is_err()
                        || !enabled
                    {
                        companion.stop();
                        probe.set_checked(false);
                    }
                }
                #[cfg(windows)]
                Event::UserEvent(Frame::ToggleStartup) => {
                    let _ = set_startup(startup.is_checked());
                    startup.set_checked(startup_enabled());
                }
                Event::UserEvent(Frame::Quit) => {
                    companion.stop();
                    *flow = ControlFlow::Exit;
                }
                Event::UserEvent(Frame::Close)
                | Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => window.set_visible(false),
                Event::WindowEvent {
                    event: WindowEvent::Resized(_),
                    ..
                } => {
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
                &format!("\"{}\"", std::env::current_exe()?.display()),
            )?;
        } else if startup_enabled() {
            k.delete_value("Muster")?;
        }
        Ok(())
    }
}
