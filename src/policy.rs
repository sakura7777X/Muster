use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalPolicy {
    pub share_metrics: bool,
}

impl LocalPolicy {
    pub fn read(home: &Path) -> Result<Self> {
        match fs::File::open(home.join("local_policy.json")) {
            Ok(file) => Ok(serde_json::from_reader(file)?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self, home: &Path) -> Result<()> {
        let mut temp = NamedTempFile::new_in(home)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.write_all(b"\n")?;
        temp.as_file().sync_all()?;
        temp.persist(home.join("local_policy.json"))?;
        Ok(())
    }
}
