//! `muster-server exec|shell|proxy|ps|…`: the administrator of this host working on
//! enrolled computers through the running service. The session code is the same one
//! members' computers use; only the way in differs.
#![allow(dead_code)]
#[path = "../remote.rs"]
mod remote;
#[path = "../terminal.rs"]
mod terminal;

use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use reqwest::{Client, RequestBuilder, redirect::Policy};
use serde_json::{Value, json};

use super::{Command, host};

pub struct Api {
    http: Client,
    site: String,
    device: i64,
    base: String,
    token: String,
    home: PathBuf,
}

impl Api {
    fn get(&self, route: &str) -> RequestBuilder {
        self.http
            .get(format!("{}/{route}", self.base))
            .bearer_auth(&self.token)
    }
    fn post(&self, route: &str) -> RequestBuilder {
        self.http
            .post(format!("{}/{route}", self.base))
            .bearer_auth(&self.token)
    }
}

async fn request(req: RequestBuilder) -> Result<Value> {
    let res = req
        .send()
        .await
        .context("The Muster service on this host is not answering")?;
    if !res.status().is_success() {
        let status = res.status();
        let error = res.json::<Value>().await.unwrap_or_default();
        bail!("{status}: {}", error["error"]);
    }
    Ok(res.json().await?)
}
fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name].as_str().context("Missing text in server response")
}
fn number(v: &Value, name: &str) -> Result<i64> {
    v[name]
        .as_i64()
        .context("Missing number in server response")
}

fn print(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

/// Hands back every command that is not about reaching a computer.
pub async fn run(data: &Path, command: Command) -> Result<Option<Command>> {
    use Command::*;
    if !matches!(
        command,
        Computers
            | Exec { .. }
            | Shell { .. }
            | Proxy { .. }
            | Ps { .. }
            | Get { .. }
            | Put { .. }
            | Access { .. }
    ) {
        return Ok(Some(command));
    }
    let (base, token) = host::door(data)?;
    let api = Api {
        // The service is on this machine: never send its key through a configured proxy.
        http: Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()?,
        site: String::new(),
        device: 0,
        base,
        token,
        home: data.to_owned(),
    };
    match command {
        Computers => print(&request(api.get("me")).await?["devices"])?,
        Access { action, id } => match (action.as_str(), id) {
            ("list", _) => print(&request(api.get("access")).await?)?,
            (op, Some(id)) => print(
                &request(api.post(&format!("access/grants/{id}/{op}")))
                    .await
                    .with_context(|| match op {
                        "approve" => "Only requests for a connected computer in managed mode are approved here; others are approved on that computer",
                        _ => "No such request",
                    })?,
            )?,
            _ => bail!("Give the request number: muster-server access {action} <id>"),
        },
        Ps { target } => {
            let device = remote::resolve(&api, &target).await?;
            print(&remote::ask(&api, device, "ps", json!({})).await?)?
        }
        Get { target, path, out } => {
            let device = remote::resolve(&api, &target).await?;
            print(&remote::get(&api, device, &path, out).await?)?
        }
        Put { target, file, path } => {
            let device = remote::resolve(&api, &target).await?;
            print(&remote::put(&api, device, file, &path).await?)?
        }
        // These own the terminal: nothing but the session may reach stdout.
        Proxy { target } => {
            let device = remote::resolve(&api, &target).await?;
            remote::proxy(&api, device).await?;
            std::process::exit(0);
        }
        Shell { target } => {
            let device = remote::resolve(&api, &target).await?;
            std::process::exit(terminal::shell(&api, device).await?);
        }
        Exec {
            target,
            timeout,
            cwd,
            json,
            command,
        } => {
            let device = remote::resolve(&api, &target).await?;
            let call = json!({"command":command.join(" "),"cwd":cwd,"timeout":timeout,"key":null});
            if json {
                let result = remote::capture(&api, device, call).await?;
                println!("{result}");
                std::process::exit(result["exit"].as_i64().unwrap_or(1) as i32);
            }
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
                eprintln!("muster-server: the command exceeded {timeout}s and was stopped");
            }
            std::process::exit(outcome.code());
        }
        _ => unreachable!(),
    }
    Ok(None)
}
