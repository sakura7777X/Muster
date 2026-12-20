use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use muster::{
    encode, file_digest, private_dir,
    release::{MAX_BINARY, Manifest, new_file},
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{fs, path::PathBuf};

#[derive(Parser)]
struct Options {
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Create an offline signing identity in a new private directory.
    Keygen { directory: PathBuf },
    /// Sign a single CLI binary (not a script or an archive) into a new directory.
    Publish {
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        binary: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        sequence: u64,
        #[arg(long)]
        version: String,
        #[arg(long)]
        os: String,
        #[arg(long)]
        arch: String,
        /// `cli` (default) or `desktop`; machines refuse a bundle of the other kind.
        #[arg(long, default_value = "cli", value_parser = ["cli", "desktop"])]
        artifact: String,
    },
}
fn main() -> Result<()> {
    match Options::parse().action {
        Action::Keygen { directory } => {
            ensure!(!directory.exists(), "Choose a new private directory");
            private_dir(&directory)?;
            let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| anyhow::anyhow!("Cannot generate release key"))?;
            let key = Ed25519KeyPair::from_pkcs8(doc.as_ref())
                .map_err(|_| anyhow::anyhow!("Invalid generated key"))?;
            new_file(&directory.join("release.pk8"), doc.as_ref())?;
            new_file(
                &directory.join("release.pub"),
                encode(key.public_key()).as_bytes(),
            )?;
        }
        Action::Publish {
            key,
            binary,
            output,
            sequence,
            version,
            os,
            arch,
            artifact,
        } => {
            ensure!(
                !output.exists() && sequence > 0,
                "Use a new output directory and a positive sequence"
            );
            let key = Ed25519KeyPair::from_pkcs8(&muster::release::read_small(&key, 4096)?)
                .map_err(|_| anyhow::anyhow!("Invalid release signing key"))?;
            let parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let stage = tempfile::tempdir_in(parent)?;
            let payload = stage.path().join("muster.bin");
            let size = fs::copy(binary, &payload)?;
            ensure!(size > 0 && size <= MAX_BINARY, "Unexpected binary size");
            let bytes = serde_json::to_vec_pretty(&Manifest {
                format: 1,
                sequence,
                version,
                os,
                arch,
                size,
                sha256: file_digest(&payload)?,
                artifact: if artifact == "cli" {
                    String::new()
                } else {
                    artifact
                },
            })?;
            new_file(&stage.path().join("release.json"), &bytes)?;
            new_file(
                &stage.path().join("release.sig"),
                encode(key.sign(&bytes)).as_bytes(),
            )?;
            fs::rename(stage.path(), output)?;
        }
    }
    Ok(())
}
