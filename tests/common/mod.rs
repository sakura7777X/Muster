#![allow(dead_code)]
use std::{
    fs,
    io::Write,
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Output, Stdio},
    thread,
    time::Duration,
};

use serde_json::Value;

pub const SERVER: &str = env!("CARGO_BIN_EXE_muster-server");
pub const CLI: &str = env!("CARGO_BIN_EXE_muster");

pub struct Site {
    pub root: tempfile::TempDir,
    pub data: PathBuf,
    pub port: u16,
    pub child: Option<Child>,
}

pub fn success(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

impl Site {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        fs::create_dir(root.path().join("web")).unwrap();
        fs::write(root.path().join("web/index.html"), "test").unwrap();
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        Self {
            root,
            data,
            port,
            child: None,
        }
    }
    pub fn url(&self) -> String {
        format!("http://localhost:{}", self.port)
    }
    pub fn server(&self) -> Command {
        let mut c = Command::new(SERVER);
        c.current_dir(self.root.path())
            .arg("--data")
            .arg(&self.data);
        c
    }
    pub fn admin(&self, args: &[&str]) -> String {
        success(self.server().args(args).output().unwrap())
    }
    pub fn start(&mut self) {
        self.start_config(false);
    }
    pub fn start_config(&mut self, proxy: bool) {
        self.child = Some(
            self.server()
                .args([
                    "serve",
                    "--web",
                    "web",
                    "--port",
                    &self.port.to_string(),
                    "--origin",
                    &self.url(),
                    "--storage-mib",
                    "1",
                ])
                .args(proxy.then_some("--proxy-client-ip"))
                .spawn()
                .unwrap(),
        );
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("Server failed to start");
    }
    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            c.wait().unwrap();
        }
    }
    pub fn cli(&self, home: &str) -> Command {
        let mut c = Command::new(CLI);
        c.current_dir(self.root.path())
            .args(["--json", "--home", home])
            .env("NO_PROXY", "localhost");
        c
    }
    pub fn run(&self, home: &str, args: &[&str]) -> Value {
        let text = success(self.cli(home).args(args).output().unwrap());
        serde_json::from_str(&text).unwrap()
    }
    pub fn reject(&self, home: &str, args: &[&str], reason: &str) {
        let out = self.cli(home).args(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(reason), "{err}");
    }
    pub fn enroll(&self, home: &str, code: &str) -> Output {
        let mut child = self
            .cli(home)
            .args([
                "enroll",
                "--server",
                &self.url(),
                "--label",
                home,
                "--closed",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{code}").unwrap();
        child.wait_with_output().unwrap()
    }
    pub fn add(&self, member: &str) {
        success(self.enroll(member, &self.admin(&["add", member])));
    }
}

/// A machine's background service; stopped when dropped.
pub struct Daemon(pub Child, PathBuf);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        // A supervised service is a grandchild; end it by the process id it recorded.
        if let Ok(pid) = fs::read_to_string(&self.1) {
            let _ = if cfg!(windows) {
                Command::new("taskkill")
                    .args(["/F", "/PID", pid.trim()])
                    .output()
            } else {
                Command::new("kill").args(["-9", pid.trim()]).output()
            };
        }
    }
}

impl Site {
    pub fn add_as(&self, member: &str, role: &str, manager: Option<&str>) {
        let mut args = vec!["add", member, "--role", role];
        if let Some(manager) = manager {
            args.extend(["--manager", manager]);
        }
        success(self.enroll(member, &self.admin(&args)));
    }
    pub fn device(&self, home: &str) -> i64 {
        let id: Value = serde_json::from_slice(
            &fs::read(self.root.path().join(home).join("identity.json")).unwrap(),
        )
        .unwrap();
        id["device"].as_i64().unwrap()
    }
    pub fn daemon_with(&self, home: &str, managed: bool) -> Daemon {
        let log = fs::File::create(self.root.path().join(format!("{home}.log"))).unwrap();
        let mut cmd = self.cli(home);
        if managed {
            cmd.args(["managed", "--"]);
        }
        Daemon(
            cmd.arg("daemon")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log)
                .spawn()
                .unwrap(),
            self.root.path().join(home).join("daemon.pid"),
        )
    }
    /// Starts the service and waits until the workspace sees it connected.
    pub fn daemon(&self, home: &str) -> Daemon {
        let daemon = self.daemon_with(home, false);
        self.await_link(home);
        daemon
    }
    pub fn await_link(&self, home: &str) {
        let id = self.device(home);
        for _ in 0..150 {
            let fleet = self.run(home, &["fleet"]);
            if fleet["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["id"] == id && d["linked"] == true)
            {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("{home} never linked: {}", self.log(home));
    }
    pub fn log(&self, home: &str) -> String {
        fs::read_to_string(self.root.path().join(format!("{home}.log"))).unwrap_or_default()
    }
    /// Runs a command expected to fail and returns its stderr.
    pub fn fails(&self, home: &str, args: &[&str]) -> String {
        let out = self.cli(home).args(args).output().unwrap();
        assert!(
            !out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8_lossy(&out.stderr).into()
    }
    pub fn output(&self, home: &str, args: &[&str]) -> Output {
        self.cli(home).args(args).output().unwrap()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        // A failed assertion must not leave a server holding the test's pipes open.
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
