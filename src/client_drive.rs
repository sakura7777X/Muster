use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use muster::{DRIVE_BLOCK, DRIVE_CHUNK, digest, file_digest, private_dir, safe_component};
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use tokio::task::JoinSet;

use super::{Api, number, request, response, text};

fn local_type(path: &Path) -> Result<fs::FileType> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Refusing a Windows reparse point"
        );
    }
    ensure!(!meta.file_type().is_symlink(), "Will not follow symlinks");
    Ok(meta.file_type())
}

impl Api {
    async fn location(&self, remote: &str) -> Result<(i64, String)> {
        let (root, path) = remote
            .strip_prefix('/')
            .context("Use /mine, /public, /dropzone or /space/ID")?
            .split_once('/')
            .unwrap_or((remote.trim_start_matches('/'), ""));
        let me = request(self.get("me")).await?;
        let spaces = me["spaces"].as_array().context("Missing spaces")?;
        let (id, path) = if root == "space" {
            let (id, rest) = path.split_once('/').unwrap_or((path, ""));
            let id = id.parse::<i64>()?;
            ensure!(spaces.iter().any(|s| s["id"] == id), "Space not visible");
            (id, rest)
        } else {
            let kind = match root {
                "mine" => "personal",
                "public" => "public",
                "dropzone" => "dropzone",
                _ => anyhow::bail!("Unknown drive root"),
            };
            (
                number(
                    spaces
                        .iter()
                        .find(|s| s["kind"] == kind)
                        .context("Space not visible")?,
                    "id",
                )?,
                path,
            )
        };
        let path = path.trim_end_matches('/');
        ensure!(
            path.is_empty() || path.split('/').all(safe_component),
            "Invalid path"
        );
        Ok((id, path.to_owned()))
    }
    pub(super) async fn entries(&self, space: i64, path: &str, trash: bool) -> Result<Vec<Value>> {
        let mut items = vec![];
        let mut after = 0;
        loop {
            let v = request(
                self.get("drive")
                    .query(&json!({"space":space,"path":path,"trash":trash,"after":after})),
            )
            .await?;
            items.extend(
                v["items"]
                    .as_array()
                    .context("Missing listing")?
                    .iter()
                    .cloned(),
            );
            let Some(next) = v["next"].as_i64() else {
                break;
            };
            ensure!(next > after, "Invalid cursor");
            after = next;
        }
        Ok(items)
    }
    pub(super) async fn ls(&self, remote: &str, trash: bool) -> Result<Value> {
        let (space, path) = self.location(remote).await?;
        Ok(json!({"items":self.entries(space,&path,trash).await?,"space":space,"path":path}))
    }
    async fn parents(&self, space: i64, path: &str) -> Result<()> {
        let mut dir = String::new();
        for segment in path.split('/').filter(|s| !s.is_empty()) {
            if !dir.is_empty() {
                dir.push('/');
            }
            dir.push_str(segment);
            request(
                self.post("drive/mkdir")
                    .json(&json!({"space":space,"path":dir})),
            )
            .await?;
        }
        Ok(())
    }
    pub(super) async fn make_dir(&self, remote: &str) -> Result<Value> {
        let (space, path) = self.location(remote).await?;
        self.parents(space, &path).await?;
        Ok(json!({"space":space,"path":path}))
    }
    pub(super) async fn copy_to(&self, src: &Path, remote: &str, recursive: bool) -> Result<Value> {
        let (space, path) = self.location(remote).await?;
        ensure!(
            !path.is_empty(),
            "Specify the destination path including its name"
        );
        self.parents(space, path.rsplit_once('/').map_or("", |(p, _)| p))
            .await?;
        let mut stack = vec![(src.to_owned(), path)];
        let mut count = 0;
        while let Some((local, path)) = stack.pop() {
            let ty = local_type(&local)?;
            if ty.is_dir() {
                ensure!(recursive, "Use -r to upload a directory");
                self.parents(space, &path).await?;
                for p in fs::read_dir(local)? {
                    let p = p?;
                    let name = p
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("Filename is not UTF-8"))?;
                    ensure!(safe_component(&name), "Invalid filename");
                    stack.push((p.path(), format!("{path}/{name}")));
                }
                continue;
            }
            ensure!(ty.is_file(), "Expected a regular file");
            let mut f = fs::File::open(&local)?;
            let size = f.metadata()?.len();
            let sha = file_digest(&local)?;
            let session = request(
                self.post("drive/uploads")
                    .json(&json!({"space":space,"path":path,"size":size,"sha":sha})),
            )
            .await?;
            if session["node"].is_null() {
                let id = text(&session, "upload")?;
                self.upload_blocks(&mut f, size, &session).await?;
                request(self.post(&format!("drive/uploads/{id}/finish"))).await?;
            }
            count += 1;
        }
        Ok(json!({"files":count,"space":space}))
    }
    async fn upload_blocks(&self, file: &mut fs::File, size: u64, session: &Value) -> Result<()> {
        let id = text(session, "upload")?;
        let mut prefix = number(session, "offset")? as u64;
        ensure!(prefix <= size, "Invalid server offset");
        let parallel = session["block"] == DRIVE_BLOCK;
        let block = if parallel { DRIVE_BLOCK } else { DRIVE_CHUNK } as u64;
        let saved = session["parts"].as_array();
        let mut next = prefix;
        let mut pending = JoinSet::new();
        while prefix < size || !pending.is_empty() {
            while next < size
                && pending.len() < if parallel { 4 } else { 1 }
                && next < prefix + 16 * block
            {
                let offset = next;
                next = size.min(next + block);
                if parallel && saved.is_some_and(|parts| parts.iter().any(|v| v == offset)) {
                    continue;
                }
                let mut chunk = vec![0; (next - offset) as usize];
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut chunk)?;
                let mut req = self
                    .http
                    .put(format!("{}/drive/uploads/{id}", self.base))
                    .bearer_auth(&self.token)
                    .query(&[("offset", offset)])
                    .body(chunk);
                if parallel {
                    req = req.query(&[("parallel", true)]);
                }
                pending.spawn(async move {
                    let ack = request(req).await?;
                    let at = number(&ack, "offset")? as u64;
                    ensure!(
                        at <= size
                            && if parallel {
                                ack["accepted"] == next
                            } else {
                                at == next
                            },
                        "Invalid confirmation"
                    );
                    Ok::<u64, anyhow::Error>(at)
                });
            }
            let ack = pending
                .join_next()
                .await
                .context("Missing block acknowledgement")???;
            prefix = prefix.max(ack);
        }
        Ok(())
    }
    pub(super) async fn find_node(&self, remote: &str) -> Result<(i64, Value)> {
        let (space, path) = self.location(remote).await?;
        if path.is_empty() {
            return Ok((space, json!({"path":"","directory":true})));
        }
        let dir = path.rsplit_once('/').map_or("", |(p, _)| p);
        let node = self
            .entries(space, dir, false)
            .await?
            .into_iter()
            .find(|n| n["path"] == path)
            .context("File not found")?;
        Ok((space, node))
    }
    pub(super) async fn move_node(&self, from: &str, to: &str) -> Result<Value> {
        let (space, node) = self.find_node(from).await?;
        let (target, path) = self.location(to).await?;
        ensure!(
            space == target,
            "Cannot move across space boundaries; explicitly copy instead"
        );
        request(
            self.post(&format!("drive/nodes/{}/move", number(&node, "id")?))
                .json(&json!({"path":path})),
        )
        .await
    }
    pub(super) async fn pull(&self, remote: &str, out: PathBuf, cache: &Path) -> Result<Value> {
        let (space, root) = self.find_node(remote).await?;
        self.pull_node(root, out, cache, Some(space)).await
    }
    pub(super) async fn pull_node(
        &self,
        root: Value,
        out: PathBuf,
        cache: &Path,
        space: Option<i64>,
    ) -> Result<Value> {
        private_dir(cache)?;
        let out = if space.is_some() && root["directory"] == false && out.is_dir() {
            ensure!(
                local_type(&out)?.is_dir(),
                "Destination must be a directory"
            );
            let name = text(&root, "path")?.rsplit('/').next().unwrap();
            ensure!(safe_component(name), "Invalid filename");
            out.join(name)
        } else {
            out
        };
        let mut pending = vec![(root, out)];
        let mut count = 0;
        while let Some((n, path)) = pending.pop() {
            if n["directory"] == true {
                if !path.try_exists()? {
                    fs::create_dir(&path)?;
                }
                ensure!(
                    local_type(&path)?.is_dir(),
                    "Destination must be a directory (not a link)"
                );
                for child in self
                    .entries(
                        space.context("Only individual files are permitted")?,
                        text(&n, "path")?,
                        false,
                    )
                    .await?
                {
                    let name = text(&child, "path")?.rsplit('/').next().unwrap();
                    ensure!(safe_component(name), "Invalid filename");
                    let dest = path.join(name);
                    pending.push((child, dest));
                }
                continue;
            }
            let name = text(&n, "path")?.rsplit('/').next().unwrap();
            ensure!(safe_component(name), "Invalid filename");
            let sha = text(&n, "sha")?;
            let size = number(&n, "size")? as u64;
            let id = number(&n, "id")?;
            if path.try_exists()? {
                ensure!(
                    local_type(&path)?.is_file() && file_digest(&path)? == sha,
                    "Destination exists with different content"
                );
                count += 1;
                continue;
            }
            let tmp = cache.join(digest(format!("{}:{id}:{sha}", self.base)));
            let mut file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&tmp)?;
            file.try_lock().context("Download already in progress")?;
            let mut offset = file.seek(SeekFrom::End(0))?;
            ensure!(offset <= size, "Invalid cached length");
            while offset < size {
                let end = (offset + DRIVE_CHUNK as u64).min(size) - 1;
                let res = response(
                    self.get(&format!("drive/nodes/{id}"))
                        .header("Range", format!("bytes={offset}-{end}")),
                )
                .await?;
                ensure!(
                    res.status() == 206 && res.content_length() == Some(end - offset + 1),
                    "Invalid range response"
                );
                let bytes = res.bytes().await?;
                ensure!(bytes.len() as u64 == end - offset + 1, "Truncated range");
                file.write_all(&bytes)?;
                offset = end + 1;
            }
            file.sync_all()?;
            file.rewind()?;
            if muster::reader_digest(&mut file)? != sha {
                file.set_len(0)?;
                anyhow::bail!("Checksum mismatch; temporary download reset");
            }
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut dest = NamedTempFile::new_in(parent)?;
            file.rewind()?;
            std::io::copy(&mut file, &mut dest)?;
            dest.as_file().sync_all()?;
            dest.persist_noclobber(&path)?;
            drop(file);
            fs::remove_file(tmp)?;
            count += 1;
        }
        Ok(json!({"files":count}))
    }
}
