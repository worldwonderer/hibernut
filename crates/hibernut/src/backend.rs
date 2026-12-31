//! Where encrypted objects are kept: a folder on this computer, or a cloud
//! (WebDAV / S3-compatible / Google Drive via OpenDAL). Objects are immutable
//! and addressed by key, so syncing two places is a simple set difference.

use crate::config::{Destination, DestinationKind};
use anyhow::{Context, Result};
use std::path::PathBuf;

pub trait Backend: Send + Sync {
    /// Short human label ("本机", "Google Drive").
    fn label(&self) -> String;
    fn put(&self, key: &str, data: &[u8]) -> Result<()>;
    fn get(&self, key: &str) -> Result<Vec<u8>>;
    fn exists(&self, key: &str) -> Result<bool>;
    /// All keys under `prefix` (recursive).
    fn list(&self, prefix: &str) -> Result<Vec<String>>;
    fn delete(&self, key: &str) -> Result<()>;
    /// Wait until an object is on the disk itself, so that it survives a power
    /// cut. A cloud has it for good once it says so.
    fn persist(&self, _key: &str) -> Result<()> {
        Ok(())
    }
    /// The same with their sizes, where the listing has them.
    fn sizes(&self, prefix: &str) -> Result<Vec<(String, Option<u64>)>> {
        Ok(self.list(prefix)?.into_iter().map(|k| (k, None)).collect())
    }
    /// Total bytes stored (best effort).
    fn usage(&self) -> Result<u64> {
        Ok(0)
    }
}

pub struct LocalBackend {
    pub root: PathBuf,
    pub name: String,
}

impl LocalBackend {
    pub fn new(root: PathBuf, name: &str) -> Self {
        LocalBackend { root, name: name.to_string() }
    }
    fn path(&self, key: &str) -> PathBuf {
        self.root.join(key)
    }
}

impl Backend for LocalBackend {
    fn label(&self) -> String {
        self.name.clone()
    }
    fn put(&self, key: &str, data: &[u8]) -> Result<()> {
        crate::util::write_atomic(&self.path(key), data).with_context(|| crate::t!("无法写入 {key}，请检查权限和磁盘空间", "Couldn't write {key} — check permissions and space"))
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        std::fs::read(self.path(key)).with_context(|| crate::t!("无法读取 {key}，请检查连接和权限", "Couldn't read {key} — check connection and permissions"))
    }
    fn exists(&self, key: &str) -> Result<bool> {
        self.path(key).try_exists().with_context(|| crate::t!("无法读取 {key}，请检查连接和权限", "Couldn't read {key} — check connection and permissions"))
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let base = self.root.join(prefix);
        let mut out = vec![];
        if !base.try_exists().with_context(|| crate::t!("无法读取 {prefix}，请检查连接和权限", "Couldn't read {prefix} — check connection and permissions"))? {
            return Ok(out);
        }
        for e in walkdir::WalkDir::new(&base) {
            // A list with holes would make backups look deleted. Only what went
            // away meanwhile may be missing.
            let e = match e {
                Ok(e) => e,
                Err(e) if e.io_error().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => continue,
                Err(e) => return Err(e).with_context(|| crate::t!("无法读取 {prefix}，请检查连接和权限", "Couldn't read {prefix} — check connection and permissions")),
            };
            if e.file_type().is_file() {
                let name = e.file_name().to_string_lossy();
                if name.contains(".tmp-") {
                    continue;
                }
                if let Ok(rel) = e.path().strip_prefix(&self.root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        out.sort();
        Ok(out)
    }
    fn sizes(&self, prefix: &str) -> Result<Vec<(String, Option<u64>)>> {
        let size = |k: &String| std::fs::metadata(self.path(k)).ok().map(|m| m.len());
        Ok(self.list(prefix)?.into_iter().map(|k| { let n = size(&k); (k, n) }).collect())
    }
    fn delete(&self, key: &str) -> Result<()> {
        match std::fs::remove_file(self.path(key)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    fn persist(&self, key: &str) -> Result<()> {
        crate::util::sync_file(&self.path(key)).with_context(|| crate::t!("无法写入 {key}，请检查权限和磁盘空间", "Couldn't write {key} — check permissions and space"))
    }
    fn usage(&self) -> Result<u64> {
        Ok(walkdir::WalkDir::new(&self.root)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum())
    }
}

/// Build the backend for a configured destination.
pub fn open_destination(d: &Destination) -> Result<Box<dyn Backend>> {
    match &d.kind {
        DestinationKind::Folder { path } => Ok(Box::new(LocalBackend::new(path.join("hibernut-store"), &d.name))),
        #[cfg(feature = "remote")]
        other => Ok(Box::new(remote::OpendalBackend::new(&d.name, other)?)),
        #[cfg(not(feature = "remote"))]
        _ => anyhow::bail!("{}", crate::t!("这个版本没有开启云端支持，请带上 feature \"remote\" 重新编译", "This build has no cloud support — rebuild with feature \"remote\"")),
    }
}

/// What to say about a destination that doesn't answer.
pub fn unreachable_text(name: &str, cloud: bool) -> String {
    if cloud {
        crate::t!("连不上 {name}，请检查地址、代理和权限", "Couldn't connect to {name} (check address, proxy and access)")
    } else {
        crate::t!("连不上 {name}，请检查地址和权限", "Couldn't connect to {name} (check address and access)")
    }
}

/// Display name for a destination type.
pub fn kind_label(k: &DestinationKind) -> &'static str {
    match k {
        DestinationKind::Folder { .. } => crate::i18n::s("文件夹", "Folder"),
        DestinationKind::Webdav { .. } => "WebDAV",
        DestinationKind::S3 { .. } => crate::i18n::s("对象存储", "Object storage"),
        DestinationKind::Gdrive { .. } => "Google Drive",
    }
}

#[cfg(feature = "remote")]
pub mod remote {
    use super::Backend;
    use crate::config::DestinationKind;
    use anyhow::{Context, Result};
    use opendal::raw::HttpClient;
    use opendal::Operator;
    use std::sync::OnceLock;

    fn runtime() -> &'static tokio::runtime::Runtime {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("tokio runtime")
        })
    }

    /// Run an async OpenDAL call from sync code, even when called from inside
    /// another runtime (the web server): we hop to a plain thread first.
    fn block<T: Send + 'static>(fut: impl std::future::Future<Output = T> + Send + 'static) -> T {
        std::thread::spawn(move || runtime().block_on(fut)).join().expect("remote worker panicked")
    }

    pub struct OpendalBackend {
        op: Operator,
        name: String,
    }

    impl OpendalBackend {
        pub fn new(name: &str, kind: &DestinationKind) -> Result<Self> {
            let root = |r: &str| if r.is_empty() { "/hibernut-store/".to_string() } else { format!("/{}/", r.trim_matches('/')) };
            let http = |url: &str| -> Result<HttpClient> { Ok(HttpClient::with(crate::net::client(url)?.build()?)) };
            let op = match kind {
                DestinationKind::Webdav { endpoint, username, password, root: r } => {
                    let b = opendal::services::Webdav::default()
                        .endpoint(endpoint)
                        .username(username)
                        .password(password)
                        .root(&root(r))
                        .http_client(http(endpoint)?);
                    Operator::new(b)?.finish()
                }
                DestinationKind::S3 { endpoint, bucket, region, access_key_id, secret_access_key, root: r } => {
                    let b = opendal::services::S3::default()
                        .endpoint(endpoint)
                        .bucket(bucket)
                        .region(if region.is_empty() { "auto" } else { region })
                        .access_key_id(access_key_id)
                        .secret_access_key(secret_access_key)
                        .root(&root(r))
                        .http_client(http(endpoint)?);
                    Operator::new(b)?.finish()
                }
                DestinationKind::Gdrive { refresh_token, client_id, client_secret, root: r } => {
                    let b = opendal::services::Gdrive::default()
                        .refresh_token(refresh_token)
                        .client_id(client_id)
                        .client_secret(client_secret)
                        .root(&root(r))
                        .http_client(http("https://www.googleapis.com")?);
                    Operator::new(b)?.finish()
                }
                DestinationKind::Folder { .. } => anyhow::bail!("folder is not remote"),
            };
            Ok(OpendalBackend { op, name: name.to_string() })
        }
    }

    impl Backend for OpendalBackend {
        fn label(&self) -> String {
            self.name.clone()
        }
        fn put(&self, key: &str, data: &[u8]) -> Result<()> {
            let (op, key2, data) = (self.op.clone(), key.to_string(), data.to_vec());
            block(async move { op.write(&key2, data).await.map(|_| ()) }).with_context(|| crate::t!("上传 {key} 失败，请检查网络、代理和凭证", "Upload failed for {key} — check network, proxy and credentials"))
        }
        fn get(&self, key: &str) -> Result<Vec<u8>> {
            let (op, key2) = (self.op.clone(), key.to_string());
            block(async move { op.read(&key2).await.map(|b| b.to_vec()) }).with_context(|| crate::t!("下载 {key} 失败，请检查网络、代理和凭证", "Download failed for {key} — check network, proxy and credentials"))
        }
        fn exists(&self, key: &str) -> Result<bool> {
            let (op, key) = (self.op.clone(), key.to_string());
            block(async move {
                match op.stat(&key).await {
                    Ok(_) => Ok(true),
                    Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(false),
                    Err(e) => Err(anyhow::Error::from(e)),
                }
            })
        }
        fn list(&self, prefix: &str) -> Result<Vec<String>> {
            Ok(self.sizes(prefix)?.into_iter().map(|(k, _)| k).collect())
        }
        fn sizes(&self, prefix: &str) -> Result<Vec<(String, Option<u64>)>> {
            let (op, prefix) = (self.op.clone(), prefix.trim_end_matches('/').to_string() + "/");
            block(async move {
                match op.list_with(&prefix).recursive(true).await {
                    Ok(entries) => Ok(entries
                        .into_iter()
                        .filter(|e| e.metadata().mode().is_file())
                        .map(|e| {
                            let size = e.metadata().metakey().contains(opendal::Metakey::ContentLength).then(|| e.metadata().content_length());
                            (e.path().trim_start_matches('/').to_string(), size)
                        })
                        .collect()),
                    Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(vec![]),
                    Err(e) => Err(anyhow::Error::from(e)),
                }
            })
        }
        fn delete(&self, key: &str) -> Result<()> {
            let (op, key) = (self.op.clone(), key.to_string());
            block(async move { op.delete(&key).await.map_err(anyhow::Error::from) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_proxy_may_be_in_the_way_of_a_cloud() {
        assert!(unreachable_text("dav", true).contains("代理") && !unreachable_text("disk", false).contains("代理"));
    }

    #[test]
    fn local_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let b = LocalBackend::new(dir.path().to_path_buf(), "本机");
        b.put("packs/ab/x", b"1").unwrap();
        b.put("index/x", b"2").unwrap();
        assert_eq!(b.get("packs/ab/x").unwrap(), b"1");
        assert_eq!(b.list("packs").unwrap(), vec!["packs/ab/x".to_string()]);
        assert!(b.exists("index/x").unwrap());
        b.delete("index/x").unwrap();
        b.delete("index/x").unwrap();
        assert!(!b.exists("index/x").unwrap());
    }
}
