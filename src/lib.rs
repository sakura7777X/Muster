use std::{fs, io::Read, path::Path};

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::Ed25519KeyPair;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

mod enrollment;
pub mod policy;
pub mod release;
pub mod telemetry;
pub use enrollment::enroll_device;

pub const MAX_FILE: u64 = 100 * 1024 * 1024;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DRIVE_CHUNK: usize = 4 * 1024 * 1024;
pub const DRIVE_BLOCK: usize = 256 * 1024;

pub fn safe_component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 240
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Canonical external URL without a trailing slash, also bound to device logins.
pub fn site_url(input: &str) -> Result<String> {
    let url = Url::parse(input)?;
    let prefix = url.path().strip_suffix('/').unwrap_or(url.path());
    let slug = prefix.strip_prefix('/').unwrap_or(prefix);
    ensure!(
        url.domain().is_some()
            && (url.scheme() == "https"
                || (url.scheme() == "http" && url.domain() == Some("localhost")))
            && url.username().is_empty()
            && url.password().is_none()
            && (prefix.is_empty()
                || (!slug.is_empty()
                    && slug.len() <= 64
                    && slug
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))))
            && url.query().is_none()
            && url.fragment().is_none(),
        "Use HTTPS (or http://localhost:PORT for development) with an optional /mount path"
    );
    Ok(format!("{}{prefix}", url.origin().ascii_serialization()))
}

pub fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            path.metadata()?.permissions().mode() & 0o077 == 0,
            "Directory must be private (chmod 700): {}",
            path.display()
        );
    }
    Ok(())
}

pub fn encode(data: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

pub fn decode(text: &str) -> Result<Vec<u8>> {
    Ok(URL_SAFE_NO_PAD.decode(text)?)
}

pub fn digest(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn file_digest(path: &Path) -> std::io::Result<String> {
    reader_digest(fs::File::open(path)?)
}

pub fn reader_digest(mut source: impl Read) -> std::io::Result<String> {
    let mut bytes = [0; 65536];
    let mut sha = Sha256::new();
    loop {
        let n = source.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        sha.update(&bytes[..n]);
    }
    Ok(hex::encode(sha.finalize()))
}

pub fn signing_input(site: &str, device: i64, nonce: &str) -> String {
    format!("Muster device login v1\n{site}\n{device}\n{nonce}")
}

pub fn desktop_input(site: &str, device: i64, nonce: &str) -> String {
    format!("Muster desktop login v1\n{site}\n{device}\n{nonce}")
}

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub server: String,
    pub device: i64,
    pub private_key: String,
}

impl Identity {
    pub fn sign(&self, input: &str) -> Result<String> {
        let key = Ed25519KeyPair::from_pkcs8(&decode(&self.private_key)?)
            .map_err(|_| anyhow::anyhow!("Invalid device identity"))?;
        Ok(encode(key.sign(input.as_bytes())))
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Post {
    pub space: i64,
    pub text: String,
    pub assign: Option<String>,
    pub reply: Option<i64>,
    pub action: Option<String>,
    pub version: Option<i64>,
    pub file: Option<Attachment>,
}
