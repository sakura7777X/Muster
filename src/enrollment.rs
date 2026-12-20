use std::path::Path;

use anyhow::{Context, Result, ensure};
use reqwest::Client;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::{Identity, VERSION, encode, site_url};

pub async fn enroll_device(
    http: &Client,
    path: &Path,
    url: &str,
    label: &str,
    invite: &str,
) -> Result<Value> {
    ensure!(
        !path.try_exists()?,
        "Already enrolled; choose a new --home to add a different device"
    );
    let server = site_url(url)?;
    let mut file = NamedTempFile::new_in(path.parent().context("Missing identity directory")?)?;
    let secret = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("Key generation failed"))?;
    let pair = Ed25519KeyPair::from_pkcs8(secret.as_ref())
        .map_err(|_| anyhow::anyhow!("Invalid device key"))?;
    let response = http
        .post(format!("{server}/api/v1/enroll"))
        .json(&json!({
            "invite":invite.trim(),"label":label,"key":encode(pair.public_key()),"version":VERSION
        }))
        .send()
        .await?
        .error_for_status()?;
    let result: Value = response.json().await?;
    let device = result["device"]
        .as_i64()
        .context("Missing device in enrollment response")?;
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
    Ok(json!({"device":device,"role":result["role"]}))
}
