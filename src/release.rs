use anyhow::{Result, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

pub const MAX_BINARY: u64 = 96 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u8,
    pub sequence: u64,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub size: u64,
    pub sha256: String,
    /// Empty for the command-line client; `desktop` for the window shell.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artifact: String,
}

pub fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Release metadata too large");
    Ok(bytes)
}
pub fn verify(manifest: &[u8], sig: &[u8], public: &[u8]) -> Result<Manifest> {
    let sig = super::decode(std::str::from_utf8(sig)?.trim())?;
    let public = super::decode(std::str::from_utf8(public)?.trim())?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(manifest, &sig)
        .map_err(|_| anyhow::anyhow!("Invalid release signature"))?;
    let m: Manifest = serde_json::from_slice(manifest)?;
    ensure!(
        m.format == 1
            && m.sequence > 0
            && m.size > 0
            && m.size <= MAX_BINARY
            && m.sha256.len() == 64
            && m.sha256.bytes().all(|c| c.is_ascii_hexdigit())
            && m.version.len() <= 64,
        "Invalid signed manifest"
    );
    ensure!(
        m.os == std::env::consts::OS && m.arch == std::env::consts::ARCH,
        "Release targets a different platform"
    );
    Ok(m)
}
pub fn new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
