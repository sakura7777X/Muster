//! `muster shell`: this terminal in raw mode, attached to a remote pseudo-terminal.
use std::{io::Read, io::Write, time::Duration};

use anyhow::{Context, Result, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::{
    Api,
    remote::{open, text},
};

#[cfg(unix)]
mod raw {
    pub struct Raw(libc::termios);
    impl Raw {
        pub fn enter() -> std::io::Result<Self> {
            // SAFETY: termios is plain data and fd 0 was checked to be a terminal.
            unsafe {
                let mut saved = std::mem::zeroed();
                if libc::tcgetattr(0, &mut saved) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let mut raw = saved;
                libc::cfmakeraw(&mut raw);
                if libc::tcsetattr(0, libc::TCSANOW, &raw) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(Self(saved))
            }
        }
    }
    impl Drop for Raw {
        fn drop(&mut self) {
            // SAFETY: restores the attributes read in `enter`.
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, &self.0);
            }
        }
    }
    pub fn size() -> (u16, u16) {
        // SAFETY: winsize is plain data; a failed ioctl leaves the zeroed default.
        let ws: libc::winsize = unsafe {
            let mut ws = std::mem::zeroed();
            libc::ioctl(1, libc::TIOCGWINSZ, &mut ws);
            ws
        };
        if ws.ws_col == 0 {
            (80, 24)
        } else {
            (ws.ws_col, ws.ws_row)
        }
    }
}

#[cfg(windows)]
mod raw {
    use windows_sys::Win32::System::Console::*;
    pub struct Raw(u32, u32);
    impl Raw {
        pub fn enter() -> std::io::Result<Self> {
            // SAFETY: standard handles of this process; modes are plain integers.
            unsafe {
                let (input, output) = (
                    GetStdHandle(STD_INPUT_HANDLE),
                    GetStdHandle(STD_OUTPUT_HANDLE),
                );
                let (mut i, mut o) = (0, 0);
                if GetConsoleMode(input, &mut i) == 0 || GetConsoleMode(output, &mut o) == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let keys = (i & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
                    | ENABLE_VIRTUAL_TERMINAL_INPUT;
                if SetConsoleMode(input, keys) == 0
                    || SetConsoleMode(
                        output,
                        o | ENABLE_VIRTUAL_TERMINAL_PROCESSING | ENABLE_PROCESSED_OUTPUT,
                    ) == 0
                {
                    let error = std::io::Error::last_os_error();
                    SetConsoleMode(input, i);
                    return Err(error);
                }
                Ok(Self(i, o))
            }
        }
    }
    impl Drop for Raw {
        fn drop(&mut self) {
            // SAFETY: restores the modes read in `enter`.
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.0);
                SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), self.1);
            }
        }
    }
    pub fn size() -> (u16, u16) {
        // SAFETY: the buffer info struct is plain data, read only on success.
        unsafe {
            let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
            if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) == 0 {
                return (80, 24);
            }
            let w = info.srWindow;
            (
                (w.Right - w.Left + 1).max(20) as u16,
                (w.Bottom - w.Top + 1).max(5) as u16,
            )
        }
    }
}

pub async fn shell(api: &Api, device: i64) -> Result<i32> {
    use std::io::IsTerminal;
    ensure!(
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        "muster shell needs an interactive terminal; use muster exec for scripts"
    );
    let mut size = raw::size();
    let ws = open(api, device, "shell", json!({"cols":size.0,"rows":size.1})).await?;
    let (mut tx, mut rx) = ws.split();
    let _raw = raw::Raw::enter().context("Cannot switch this terminal to raw mode")?;
    let (keys, mut typed) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut stdin = std::io::stdin();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || keys.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout();
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    let mut beats = 0u32;
    loop {
        tokio::select! {
            m = rx.next() => match m {
                Some(Ok(Message::Binary(b))) => {
                    out.write_all(&b)?;
                    out.flush()?;
                }
                Some(Ok(Message::Text(t))) => {
                    let v: Value = serde_json::from_str(&t)?;
                    drop(_raw);
                    if let Some(reason) = v["reason"].as_str().or(v["error"].as_str()) {
                        anyhow::bail!("Session ended: {reason}");
                    }
                    return Ok(v["exit"].as_i64().unwrap_or(1) as i32);
                }
                Some(Ok(Message::Close(_))) | None => return Ok(1),
                Some(Err(e)) => return Err(e.into()),
                _ => {}
            },
            Some(data) = typed.recv() => tx.send(Message::Binary(data.into())).await?,
            _ = tick.tick() => {
                let now = raw::size();
                if now != size {
                    size = now;
                    tx.send(text(json!({"resize":[size.0,size.1]}))).await?;
                }
                beats += 1;
                if beats.is_multiple_of(50) {
                    tx.send(Message::Ping(Default::default())).await?;
                }
            }
        }
    }
}
