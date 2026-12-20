use super::{Api, request};
use anyhow::{Result, ensure};
use muster::policy::LocalPolicy;
use reqwest::Client;
use serde_json::json;
use std::{path::Path, time::Duration};
use sysinfo::System;

pub async fn run(home: &Path, http: Client, once: bool) -> Result<()> {
    let mut sys = System::new()?;
    let mut api = None;
    let mut backoff = 5u64;
    loop {
        if !LocalPolicy::read(home).is_ok_and(|p| p.share_metrics) {
            ensure!(
                !once,
                "Resource sharing is off; enable locally with `muster policy on`"
            );
            api = None;
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        }
        let send=async{
            if api.is_none(){api=Some(Api::connect(http.clone(),&home.join("identity.json"),None).await?);sys.refresh_cpu_usage();tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;}
            sys.refresh_cpu_usage();sys.refresh_memory();
            let metrics=json!({"cpu":sys.global_cpu_usage().clamp(0.,100.),"mem_used":sys.used_memory(),"mem_total":sys.total_memory(),"disk_free":fs2::available_space(home)?,"uptime":System::uptime().unwrap_or_default()});
            ensure!(LocalPolicy::read(home)?.share_metrics,"Resource sharing is off");
            request(api.as_ref().unwrap().post("probe").timeout(Duration::from_secs(8)).json(&metrics)).await?;
            anyhow::Ok(())
        }.await;
        if once {
            return send;
        }
        let delay = if send.is_ok() {
            backoff = 5;
            15
        } else {
            api = None;
            eprintln!("Probe not delivered; retrying in {backoff}s");
            let n = backoff;
            backoff = (backoff * 2).min(120);
            n
        };
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}
