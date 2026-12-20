#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The Muster desktop launcher requires Windows and WebView2.");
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

#[cfg(windows)]
mod desktop {
    use anyhow::{Context, Result, ensure};
    use muster::{Identity, desktop_input, private_dir, site_url};
    use reqwest::{
        Client,
        header::{AUTHORIZATION, HeaderMap, HeaderValue},
        redirect::Policy,
    };
    use serde_json::{Value, json};
    use std::{
        fs::File,
        path::{Path, PathBuf},
        time::Duration,
    };
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        platform::windows::{IconExtWindows, WindowBuilderExtWindows},
        window::{Icon, WindowBuilder},
    };
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    enum Frame {
        Minimize,
        Maximize,
        Close,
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
        const PAGE: &str = "http://muster-setup.localhost/";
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
        let icon =
            Icon::from_path(std::env::current_exe()?.with_file_name("Muster.ico"), None).ok();
        let window = WindowBuilder::new()
            .with_title("Muster")
            .with_window_icon(icon)
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_inner_size(LogicalSize::new(1160, 800))
            .with_min_inner_size(LogicalSize::new(360, 480))
            .build(&events)?;
        let root = format!("{site}/");
        let page = root.clone();
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_incognito(true)
            .with_devtools(false)
            .with_initialization_script("window.musterFrame=true")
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
            let _keep_alive = (&window, &webview, &context);
            *flow = ControlFlow::Wait;
            match event {
                Event::UserEvent(Frame::Minimize) => window.set_minimized(true),
                Event::UserEvent(Frame::Maximize) => window.set_maximized(!window.is_maximized()),
                Event::UserEvent(Frame::Close)
                | Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => *flow = ControlFlow::Exit,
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
}
